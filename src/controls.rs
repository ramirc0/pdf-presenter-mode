//! Controls drawn in egui's dark look, which ppm had before gpui: buttons and tooltips.

use gpui::{
    AnyView, App, AppContext as _, ClickEvent, Context, Div, ElementId, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled, Window, div, px,
};

use crate::look;

/// A button that runs `on_click` when clicked, or when Enter or Space is pressed while it has
/// the keyboard focus. A disabled button is faded and ignores both. Its content is up to the caller.
pub fn button(
    id: impl Into<ElementId>,
    enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let button = div()
        .id(id)
        .flex()
        .flex_row()
        .justify_center()
        .px(px(8.0))
        .bg(look::control())
        .border_1()
        .border_color(look::control())
        .text_color(look::control_text())
        .whitespace_nowrap();
    if enabled {
        button
            .tab_index(0)
            .hover(|style| {
                style
                    .bg(look::hovered())
                    .border_color(look::hovered_edge())
                    .text_color(look::strong())
            })
            .active(|style| style.border_color(look::strong()))
            .focus_visible(|style| style.border_color(look::focus()))
            .on_click(on_click)
    } else {
        button.opacity(0.5)
    }
}

/// A tooltip that says `text`.
pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

/// The text of a tooltip.
struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .bg(look::panel())
            .border_1()
            .border_color(look::seam())
            .px(px(6.0))
            .py(px(2.0))
            .text_color(look::strong())
            .child(self.0.clone())
    }
}
