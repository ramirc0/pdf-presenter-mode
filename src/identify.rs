//! Identify: each monitor's name, shown big on that monitor for a few seconds.

use std::time::Duration;

use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui::{
    App, AppContext as _, Bounds, Context, IntoElement, ParentElement, Pixels, Render, Styled,
    Window, WindowBounds, WindowKind, WindowOptions, div, point, px, rgb,
};

use crate::monitors::Monitor;
use crate::{fonts, look, outputs};

/// How long each name shows.
const SHOWN: Duration = Duration::from_secs(3);

/// Shows each monitor's name and size on it for 3 seconds, except on the monitor `here`,
/// whose page would be covered. The names sit on overlays above every window, which take no
/// keyboard focus, so the page keeps it.
pub fn identify(monitors: &[Monitor], here: Option<&str>, cx: &mut App) {
    for monitor in monitors {
        if monitor.name.is_empty() || Some(monitor.name.as_str()) == here {
            continue;
        }
        let Some(display) = outputs::display_named(&monitor.name, cx) else {
            continue;
        };
        let [width, height] = monitor.pixels;
        let lines = [monitor.name.clone(), format!("{width}×{height}")];
        let options = WindowOptions {
            titlebar: None,
            app_id: Some(String::from("ppm")),
            // Anchored to every edge at the monitor's size, the overlay covers it.
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(0.0), px(0.0)),
                monitor.area.size,
            ))),
            display_id: Some(display.id()),
            kind: WindowKind::LayerShell(LayerShellOptions {
                namespace: String::from("ppm identify"),
                layer: Layer::Overlay,
                anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
                keyboard_interactivity: KeyboardInteractivity::None,
                ..Default::default()
            }),
            ..Default::default()
        };
        let text_size = monitor.area.size.height / 8.0;
        let opened = cx.open_window(options, |window, cx| {
            cx.new(|cx| Name::new(lines, text_size, window, cx))
        });
        if let Err(err) = opened {
            log::warn!("cannot show {}'s name on it: {err:#}", monitor.name);
        }
    }
}

/// A monitor's name and size, which close after [`SHOWN`].
struct Name {
    lines: [String; 2],
    text_size: Pixels,
}

impl Name {
    fn new(lines: [String; 2], text_size: Pixels, window: &Window, cx: &mut Context<Self>) -> Self {
        cx.spawn_in(window, async move |_, cx| {
            cx.background_executor().timer(SHOWN).await;
            let _ = cx.update(|window, _| window.remove_window());
        })
        .detach();
        Self { lines, text_size }
    }
}

impl Render for Name {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(rgb(0x000000))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .font_family(fonts::FAMILY)
            .text_size(self.text_size)
            .text_color(look::strong())
            .children(self.lines.clone())
    }
}
