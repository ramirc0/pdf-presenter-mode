//! The presenter view: the current and next slides and the notes, or the overview,
//! with the status bar below and the shortcut hint over them.

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, AppContext, Bounds, ClipboardItem, Context, CursorStyle, Entity,
    InteractiveElement, IntoElement, MouseButton, MouseMoveEvent, PaintQuad, ParentElement, Pixels,
    Render, SharedString, StatefulInteractiveElement, Styled, Window, div, point, px, rgb, size,
};

use crate::console::Console;
use crate::links::{Destination, browsable};
use crate::picture::{self, Picture, seam};
use crate::screen::Screen;
use crate::settings::Layout;
use crate::stage::{Seam, Stage};
use crate::talk::Action;
use crate::timer::{Urgency, clock_face};
use crate::{keys, logging, look, overview, xdg};

/// The gap between a panel's edge and its content.
const MARGIN: Pixels = px(8.0);

/// The presenter view of `screen`'s window.
pub fn view(screen: &mut Screen, window: &mut Window, cx: &mut Context<Screen>) -> AnyElement {
    // Reading the clock repaints this window as it ticks, for the clock and the timers.
    screen.clock.read(cx);
    let handle = screen.stage.clone();
    let stage = handle.read(cx);
    let viewport = window.viewport_size();
    let scale = window.scale_factor();
    let warnings = stage.warnings();
    let status = status_bar(stage, &handle, &warnings);
    let body = Bounds::new(
        point(px(0.0), px(0.0)),
        size(viewport.width, viewport.height - status.height),
    );
    let mut pictures = Vec::new();
    let mut lines = Vec::new();
    let mut overlays = Vec::new();
    let mut thumbnails = Vec::new();
    let mut current = None;
    if let Some(selected) = stage.talk().overview() {
        let grid = overview::grid(stage, &handle, body, scale, selected, MARGIN);
        thumbnails = grid.pictures.iter().map(|picture| picture.target).collect();
        pictures = grid.pictures;
        lines = grid.outlines;
        overlays = grid.spots;
    } else {
        let panels = Panels::of(stage, body);
        let splits = stage.talk().settings().splits();
        for (seam, across, side_by_side) in panels.handles {
            let share = match seam {
                Seam::Columns => splits.columns,
                Seam::Rows => splits.rows,
            };
            overlays.push(handle_of(seam, across, share, side_by_side, cx).into_any_element());
        }
        lines.extend(panels.seams);
        let talk = stage.talk();
        let now = Picture::of(stage, Some(talk.slide()), panels.current, scale, true);
        let next = Picture::of(stage, talk.next_slide(), panels.next, scale, false);
        if let Some(now) = &now {
            overlays.push(current_slide(stage, &handle, now.rect).into_any_element());
            current = Some(now.rect);
        }
        overlays.push(notes(stage, panels.notes).into_any_element());
        pictures.extend(now);
        pictures.extend(next);
    }
    lines.push(seam(body.bottom_left(), viewport.width, false));
    let help = stage.talk().help();
    let shown = pictures
        .iter()
        .map(|picture| picture.target)
        .filter(|target| !thumbnails.contains(target))
        .collect();
    let role = screen.window;
    handle.update(cx, |stage, cx| stage.show(role, shown, thumbnails, cx));
    div()
        .size_full()
        .relative()
        .on_mouse_move(cx.listener(move |screen, event: &MouseMoveEvent, _, cx| {
            if event.pressed_button != Some(MouseButton::Left) {
                return;
            }
            if let Some((seam, across)) = screen.dragging {
                let share = match seam {
                    Seam::Columns => (event.position.x - across.origin.x) / across.size.width,
                    Seam::Rows => (event.position.y - across.origin.y) / across.size.height,
                };
                screen
                    .stage
                    .update(cx, |stage, cx| stage.resize(seam, share, cx));
            } else if let Some(rect) = current {
                let at = Picture::fraction(rect, event.position);
                screen
                    .stage
                    .update(cx, |stage, cx| stage.extend_stroke(at, cx));
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|screen, _, _, cx| {
                screen.stage.update(cx, |stage, cx| {
                    stage.end_stroke();
                    if screen.dragging.take().is_some() {
                        stage.settle(cx);
                    }
                });
            }),
        )
        .child(picture::paint(pictures, lines))
        .children(overlays)
        .child(status.element)
        .children(help.then(shortcuts))
        .into_any_element()
}

/// Where the current slide, the next slide and the notes go, and the seams between them.
struct Panels {
    current: Bounds<Pixels>,
    next: Bounds<Pixels>,
    notes: Bounds<Pixels>,
    seams: Vec<PaintQuad>,
    /// Each seam, the space it divides, and whether it divides it side by side.
    handles: [(Seam, Bounds<Pixels>, bool); 2],
}

impl Panels {
    /// The panels of `stage`'s layout over `body`, at its saved shares.
    fn of(stage: &Stage, body: Bounds<Pixels>) -> Self {
        let settings = stage.talk().settings();
        let splits = settings.splits();
        let (left, right, columns) = split(body, splits.columns, true);
        let side = match settings.layout {
            Layout::SlidesFirst => right,
            Layout::NotesFirst => left,
        };
        let (top, bottom, rows) = split(side, splits.rows, false);
        let [current, next, notes] = match settings.layout {
            Layout::SlidesFirst => [left, top, bottom],
            Layout::NotesFirst => [top, bottom, right],
        }
        .map(|rect| rect.dilate(-MARGIN));
        Self {
            current,
            next,
            notes,
            seams: vec![columns, rows],
            handles: [(Seam::Columns, body, true), (Seam::Rows, side, false)],
        }
    }
}

/// The strip over `seam`, at `share` of the space `across`, where a drag moves it.
fn handle_of(
    seam: Seam,
    across: Bounds<Pixels>,
    share: f32,
    side_by_side: bool,
    cx: &Context<Screen>,
) -> impl IntoElement {
    let Bounds {
        origin,
        size: extent,
    } = across;
    let strip = if side_by_side {
        Bounds::new(
            point(origin.x + extent.width * share - MARGIN, origin.y),
            size(MARGIN * 2.0, extent.height),
        )
    } else {
        Bounds::new(
            point(origin.x, origin.y + extent.height * share - MARGIN),
            size(extent.width, MARGIN * 2.0),
        )
    };
    div()
        .absolute()
        .left(strip.origin.x)
        .top(strip.origin.y)
        .w(strip.size.width)
        .h(strip.size.height)
        .cursor(if side_by_side {
            CursorStyle::ResizeLeftRight
        } else {
            CursorStyle::ResizeUpDown
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |screen, _, _, _| screen.dragging = Some((seam, across))),
        )
}

/// Splits `rect` side by side or top to bottom, giving the first part `share` of it,
/// and the seam between the two.
fn split(
    rect: Bounds<Pixels>,
    share: f32,
    side_by_side: bool,
) -> (Bounds<Pixels>, Bounds<Pixels>, PaintQuad) {
    let Bounds {
        origin,
        size: extent,
    } = rect;
    if side_by_side {
        let width = extent.width * share;
        let first = Bounds::new(origin, size(width, extent.height));
        let second = Bounds::new(
            point(origin.x + width, origin.y),
            size(extent.width - width, extent.height),
        );
        (first, second, seam(second.origin, extent.height, true))
    } else {
        let height = extent.height * share;
        let first = Bounds::new(origin, size(extent.width, height));
        let second = Bounds::new(
            point(origin.x, origin.y + height),
            size(extent.width, extent.height - height),
        );
        (first, second, seam(second.origin, extent.width, false))
    }
}

/// A spot over the current slide at `rect`: the laser follows the mouse there, a drag draws ink,
/// and with the laser off, its links can be clicked.
fn current_slide(stage: &Stage, handle: &Entity<Stage>, rect: Bounds<Pixels>) -> impl IntoElement {
    let laser = stage.talk().laser();
    let links = if laser {
        Vec::new()
    } else {
        let slide = stage.talk().slide();
        stage
            .links_on(slide)
            .iter()
            .enumerate()
            .map(|(index, link)| link_spot(handle, rect, index, link).into_any_element())
            .collect()
    };
    div()
        .id("current slide")
        .absolute()
        .left(rect.origin.x)
        .top(rect.origin.y)
        .w(rect.size.width)
        .h(rect.size.height)
        .on_mouse_move({
            let stage = handle.clone();
            move |event: &MouseMoveEvent, window, cx| {
                let at = Picture::fraction(rect, event.position);
                let aiming = stage.update(cx, |stage, cx| {
                    stage.aim(Some(at), cx);
                    stage.laser().is_some()
                });
                gpui_linux::set_pointer_hidden(&*window, aiming);
            }
        })
        .on_hover({
            let stage = handle.clone();
            move |hovered, window, cx| {
                if !hovered {
                    stage.update(cx, |stage, cx| stage.aim(None, cx));
                    gpui_linux::set_pointer_hidden(&*window, false);
                }
            }
        })
        .on_mouse_down(MouseButton::Left, {
            let stage = handle.clone();
            move |event, _, cx| {
                let at = Picture::fraction(rect, event.position);
                stage.update(cx, |stage, cx| stage.start_stroke(at, cx));
            }
        })
        .children(links)
}

/// A clickable spot over link `index` of the current slide at `rect`. A link to a slide goes there,
/// and a web link opens in the browser.
fn link_spot(
    handle: &Entity<Stage>,
    rect: Bounds<Pixels>,
    index: usize,
    link: &crate::links::Link,
) -> impl IntoElement {
    let area = link.area;
    let spot = div()
        .id(("link", index))
        .absolute()
        .left(rect.size.width * area.x0 as f32)
        .top(rect.size.height * area.y0 as f32)
        .w(rect.size.width * (area.x1 - area.x0) as f32)
        .h(rect.size.height * (area.y1 - area.y0) as f32);
    let stage = handle.clone();
    match &link.to {
        Destination::Slide(slide) => {
            let slide = *slide;
            spot.cursor_pointer()
                .tooltip(tip(format!("slide {}", slide + 1)))
                .on_click(move |_, _, cx| {
                    stage.update(cx, |stage, cx| stage.apply(Action::Pick(slide), cx));
                })
        }
        Destination::Web(uri) => match browsable(uri) {
            Some(url) => spot
                .cursor_pointer()
                .tooltip(tip(url.clone()))
                .on_click(move |_, _, cx| Console::open_url(&url, &stage, cx)),
            None => spot.tooltip(tip(format!(
                "{uri}, not opened: ppm opens only web and mail links"
            ))),
        },
    }
}

/// A tooltip that says `text`.
fn tip(text: String) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView {
    let text = SharedString::from(text);
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

/// The text of a tooltip.
struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .bg(rgb(0x1b1b1b))
            .border_1()
            .border_color(look::seam())
            .px(px(6.0))
            .py(px(2.0))
            .text_color(look::strong())
            .child(self.0.clone())
    }
}

/// The notes of the current slide, over `rect`.
fn notes(stage: &Stage, rect: Bounds<Pixels>) -> impl IntoElement {
    let note = stage
        .notes()
        .on_page(stage.talk().slide())
        .unwrap_or_default();
    let text_size = look::BODY * stage.talk().settings().notes_scale;
    div()
        .absolute()
        .left(rect.origin.x)
        .top(rect.origin.y)
        .w(rect.size.width)
        .h(rect.size.height)
        .overflow_hidden()
        .text_size(text_size)
        .line_height(text_size * look::LINE_HEIGHT)
        .text_color(look::notes())
        .child(SharedString::from(note.to_string()))
}

/// The status bar and its height. Its height comes from its line count, so the slides above it
/// can be placed in the same frame.
struct StatusBar {
    height: Pixels,
    element: AnyElement,
}

/// The status bar of `stage`: the `warnings` in red, where the log file is, and the status line.
fn status_bar(stage: &Stage, handle: &Entity<Stage>, warnings: &[String]) -> StatusBar {
    let text_size = look::BODY * look::STATUS_SCALE;
    let line = text_size * look::LINE_HEIGHT;
    let mut rows: Vec<AnyElement> = Vec::new();
    for (index, warning) in warnings.iter().enumerate() {
        rows.push(
            copyable(
                ("warning", index),
                format!("! {warning}"),
                warning.clone(),
                handle,
            )
            .text_color(look::error())
            .into_any_element(),
        );
    }
    if !warnings.is_empty()
        && let Some(file) = logging::file()
    {
        rows.push(
            copyable(
                ("log", 0),
                format!("Full log: {}", xdg::tilde_home(file)),
                file.display().to_string(),
                handle,
            )
            .text_color(look::weak())
            .into_any_element(),
        );
    }
    rows.push(status_row(stage).into_any_element());
    let height = MARGIN * 2.0 + line * rows.len() as f32;
    let element = div()
        .absolute()
        .left_0()
        .bottom_0()
        .w_full()
        .h(height)
        .p(MARGIN)
        .flex()
        .flex_col()
        .text_size(text_size)
        .line_height(line)
        .children(rows)
        .into_any_element();
    StatusBar { height, element }
}

/// A line that a click copies, cut short to fit, with a hand over it. It shows `shown` and copies `copied`.
fn copyable(
    id: (&'static str, usize),
    shown: String,
    copied: String,
    handle: &Entity<Stage>,
) -> gpui::Stateful<gpui::Div> {
    let stage = handle.clone();
    div()
        .id(id)
        .w_full()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .cursor_pointer()
        .child(shown)
        .on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
            stage.update(cx, |stage, cx| stage.show_notice("copied".into(), cx));
        })
}

/// The clock, the timers, the slide number, the audience's monitor and the badges, in one line.
fn status_row(stage: &Stage) -> impl IntoElement {
    let talk = stage.talk();
    let wall = jiff::Zoned::now();
    // Whole seconds, so elapsed and left always add up to the goal.
    let elapsed = Duration::from_secs(talk.timer().elapsed(Instant::now()).as_secs());
    let schedule = stage.notes().schedule;
    let paused = if talk.timer().paused() {
        " (paused)"
    } else {
        ""
    };
    let mut items: Vec<AnyElement> = vec![
        div()
            .text_color(look::strong())
            .child(wall.strftime("%H:%M").to_string())
            .into_any_element(),
        div()
            .child(format!(
                "elapsed {}{paused}",
                clock_face(elapsed.try_into().unwrap_or_default())
            ))
            .into_any_element(),
    ];
    if let Some(left) = schedule.remaining(elapsed, wall.time()) {
        let color = match schedule.urgency(left) {
            Urgency::Calm => look::text(),
            Urgency::Closing => look::warn(),
            Urgency::Over => look::error(),
        };
        items.push(
            div()
                .text_color(color)
                .child(format!("left {}", clock_face(left)))
                .into_any_element(),
        );
    }
    items.push(
        div()
            .child(format!("slide {} / {}", talk.slide() + 1, talk.slides()))
            .into_any_element(),
    );
    if let Some(monitor) = stage.audience_monitor() {
        items.push(
            div()
                .child(format!("audience {monitor}"))
                .into_any_element(),
        );
    }
    if let Some(typed) = talk.goto() {
        let typed = if typed == 0 {
            String::new()
        } else {
            typed.to_string()
        };
        items.push(
            div()
                .text_color(look::strong())
                .child(format!("go to slide: {typed}_"))
                .into_any_element(),
        );
    }
    for (on, text) in [
        (talk.blanked(), " BLANK "),
        (talk.frozen(), " FROZEN "),
        (talk.laser(), " LASER "),
    ] {
        if on {
            items.push(
                div()
                    .bg(look::warn())
                    .text_color(rgb(0x000000))
                    .child(text)
                    .into_any_element(),
            );
        }
    }
    if talk.quit_armed() {
        items.push(
            div()
                .text_color(look::warn())
                .child("Press q again to quit")
                .into_any_element(),
        );
    }
    if let Some(notice) = stage.notice() {
        items.push(div().child(notice.to_string()).into_any_element());
    }
    div()
        .flex()
        .flex_row()
        .gap(px(16.0))
        .whitespace_nowrap()
        .overflow_hidden()
        .children(items)
}

/// The shortcut hint, built from the key table: keys without a modifier, then the Alt layer.
fn shortcuts() -> impl IntoElement {
    let mut table = div()
        .p(px(12.0))
        .bg(rgb(0x1b1b1b))
        .border_1()
        .border_color(look::seam())
        .flex()
        .flex_col()
        .text_size(look::BODY * look::STATUS_SCALE);
    for alt in [false, true] {
        table = table.child(div().text_color(look::strong()).child(if alt {
            "With Alt held"
        } else {
            "Keys"
        }));
        // Two columns, each as wide as its widest line. Every line is one line high, so rows align.
        let column = || div().flex().flex_col().gap_y(px(4.0)).whitespace_nowrap();
        let (mut pressed, mut does) = (column(), column());
        for binding in keys::BINDINGS.iter().filter(|binding| binding.alt == alt) {
            let keys: Vec<&str> = binding.keys.iter().map(|&key| keys::label(key)).collect();
            pressed = pressed.child(keys.join(", "));
            does = does.child(binding.does);
        }
        let rows = div()
            .flex()
            .flex_row()
            .gap_x(px(24.0))
            .mb(px(8.0))
            .child(pressed)
            .child(does);
        table = table.child(rows);
    }
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(table)
}
