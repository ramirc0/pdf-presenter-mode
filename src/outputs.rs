//! The compositor's outputs, read on ppm's own Wayland connection.
//!
//! gpui exposes a display's connector name only as a hash, and divides its size by the integer
//! output scale. `xdg_output` gives the names and the true layout.

use std::rc::Rc;

use gpui::{App, Bounds, PlatformDisplay, point, px, size};
use uuid::Uuid;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_manager_v1::ZxdgOutputManagerV1;
use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_v1::{self, ZxdgOutputV1};

use crate::monitors::Monitor;

/// A Wayland connection that keeps the list of outputs current.
pub struct Outputs {
    queue: EventQueue<State>,
    state: State,
    _connection: Connection,
}

#[derive(Default)]
struct State {
    xdg: Option<ZxdgOutputManagerV1>,
    entries: Vec<Entry>,
}

/// One output, by its registry name, which orders outputs as the compositor announced them.
struct Entry {
    global: u32,
    output: WlOutput,
    _xdg: Option<ZxdgOutputV1>,
    monitor: Monitor,
}

impl Outputs {
    /// Connects to the compositor of `WAYLAND_DISPLAY` and reads every output.
    ///
    /// # Errors
    ///
    /// Fails if there is no Wayland compositor to connect to.
    pub fn connect() -> anyhow::Result<Self> {
        let connection = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
        let handle = queue.handle();
        let mut state = State {
            xdg: globals.bind(&handle, 1..=3, ()).ok(),
            ..Default::default()
        };
        globals.contents().with_list(|list| {
            for global in list {
                if global.interface == WlOutput::interface().name {
                    state.add(globals.registry(), &handle, global.name, global.version);
                }
            }
        });
        queue.roundtrip(&mut state)?;
        Ok(Self {
            queue,
            state,
            _connection: connection,
        })
    }

    /// Reads the outputs added or removed since the last call, and returns them all in the
    /// compositor's order. Outputs whose name has not arrived yet have an empty name.
    ///
    /// # Errors
    ///
    /// Fails if the connection to the compositor broke.
    pub fn refresh(&mut self) -> anyhow::Result<Vec<Monitor>> {
        // The first roundtrip brings the registry's events, the second the new outputs' own.
        self.queue.roundtrip(&mut self.state)?;
        self.queue.roundtrip(&mut self.state)?;
        Ok(self.monitors())
    }

    /// The outputs in the compositor's order.
    pub fn monitors(&self) -> Vec<Monitor> {
        let mut entries: Vec<&Entry> = self.state.entries.iter().collect();
        entries.sort_by_key(|entry| entry.global);
        entries.iter().map(|entry| entry.monitor.clone()).collect()
    }
}

/// The hash gpui's Wayland displays report as their `uuid` for the connector `name`.
fn display_uuid(name: &str) -> Uuid {
    Uuid::new_v5(&Uuid::NAMESPACE_DNS, name.as_bytes())
}

/// gpui's display for the monitor called `name`, matched by the hash gpui reports.
pub fn display_named(name: &str, cx: &App) -> Option<Rc<dyn PlatformDisplay>> {
    let uuid = display_uuid(name);
    cx.displays()
        .into_iter()
        .find(|display| display.uuid().ok() == Some(uuid))
}

/// The name of the monitor among `monitors` behind gpui's `display`.
pub fn name_of(display: &dyn PlatformDisplay, monitors: &[Monitor]) -> Option<String> {
    let uuid = display.uuid().ok()?;
    monitors
        .iter()
        .find(|monitor| display_uuid(&monitor.name) == uuid)
        .map(|monitor| monitor.name.clone())
}

impl State {
    fn add(
        &mut self,
        registry: &WlRegistry,
        handle: &QueueHandle<State>,
        global: u32,
        version: u32,
    ) {
        let output: WlOutput = registry.bind(global, version.min(4), handle, global);
        let xdg = self
            .xdg
            .as_ref()
            .map(|manager| manager.get_xdg_output(&output, handle, global));
        self.entries.push(Entry {
            global,
            output,
            _xdg: xdg,
            monitor: Monitor {
                name: String::new(),
                pixels: [0, 0],
                area: Bounds::default(),
            },
        });
    }

    fn monitor(&mut self, global: u32) -> Option<&mut Monitor> {
        self.entries
            .iter_mut()
            .find(|entry| entry.global == global)
            .map(|entry| &mut entry.monitor)
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } if interface == WlOutput::interface().name => {
                state.add(registry, handle, name, version);
            }
            wl_registry::Event::GlobalRemove { name } => {
                state.entries.retain(|entry| {
                    let gone = entry.global == name;
                    if gone && entry.output.version() >= 3 {
                        entry.output.release();
                    }
                    !gone
                });
            }
            _ => {}
        }
    }
}

impl Dispatch<WlOutput, u32> for State {
    fn event(
        state: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        global: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(monitor) = state.monitor(*global) else {
            return;
        };
        match event {
            wl_output::Event::Name { name } => monitor.name = name,
            wl_output::Event::Mode {
                flags: WEnum::Value(flags),
                width,
                height,
                ..
            } if flags.contains(wl_output::Mode::Current) => {
                monitor.pixels = [width.unsigned_abs(), height.unsigned_abs()];
            }
            _ => {}
        }
    }
}

impl Dispatch<ZxdgOutputV1, u32> for State {
    fn event(
        state: &mut Self,
        _: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        global: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(monitor) = state.monitor(*global) else {
            return;
        };
        let area = &mut monitor.area;
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => {
                area.origin = point(px(x as f32), px(y as f32));
            }
            zxdg_output_v1::Event::LogicalSize { width, height } => {
                area.size = size(px(width as f32), px(height as f32));
            }
            _ => {}
        }
    }
}

delegate_noop!(State: ignore ZxdgOutputManagerV1);
