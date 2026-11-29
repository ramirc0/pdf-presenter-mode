//! A one-line text field: typing, the cursor and selection, the clipboard, and input methods.

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    GlobalElementId, InspectorElementId, InteractiveElement, IntoElement, KeyBinding, LayoutId,
    MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Point, Render, ShapedLine,
    SharedString, Style, Styled, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window,
    actions, div, fill, point, px, relative, size,
};

use crate::look;

actions!(
    field,
    [
        /// Deletes the selection, or the character before the cursor.
        Backspace,
        /// Deletes the selection, or the character after the cursor.
        Delete,
        /// Moves the cursor a character left, or to the selection's start.
        Left,
        /// Moves the cursor a character right, or to the selection's end.
        Right,
        /// Extends the selection a character left.
        SelectLeft,
        /// Extends the selection a character right.
        SelectRight,
        /// Moves the cursor to the start.
        Home,
        /// Moves the cursor to the end.
        End,
        /// Extends the selection to the start.
        SelectToHome,
        /// Extends the selection to the end.
        SelectToEnd,
        /// Selects all the text.
        SelectAll,
        /// Copies the selection.
        Copy,
        /// Copies the selection and deletes it.
        Cut,
        /// Puts the clipboard's text in place of the selection.
        Paste,
        /// Tells the page the speaker pressed Enter.
        Submit,
    ]
);

/// The key context the field's bindings apply in.
const CONTEXT: &str = "Field";

/// The width of the text cursor.
const CURSOR: Pixels = px(2.0);

/// Binds the field's keys, for every field in the app.
pub fn bind_keys(cx: &mut App) {
    let context = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("shift-home", SelectToHome, context),
        KeyBinding::new("shift-end", SelectToEnd, context),
        // gpui's `cmd` is Super on Linux.
        KeyBinding::new("ctrl-a", SelectAll, context),
        KeyBinding::new("ctrl-c", Copy, context),
        KeyBinding::new("ctrl-x", Cut, context),
        KeyBinding::new("ctrl-v", Paste, context),
        KeyBinding::new("enter", Submit, context),
    ]);
}

/// What a field tells the page it is on.
pub enum FieldEvent {
    /// The speaker changed the text.
    Edited,
    /// The speaker pressed Enter.
    Submitted,
    /// The field lost the keyboard focus.
    Left,
}

/// A one-line text field.
pub struct Field {
    focus: FocusHandle,
    text: String,
    /// What shows, weak, while the field is empty.
    hint: SharedString,
    /// The selected bytes of `text`. Empty, it is where the cursor is.
    selection: Range<usize>,
    /// Whether the cursor is at the selection's start rather than its end.
    reversed: bool,
    /// The part of `text` an input method is composing.
    marked: Option<Range<usize>>,
    /// How far the text is scrolled to the left, so the cursor shows.
    scroll: Pixels,
    /// The text as last drawn, and where, for the mouse and input methods.
    drawn: Option<(ShapedLine, Bounds<Pixels>)>,
    /// Whether a drag with the mouse is selecting.
    selecting: bool,
}

impl EventEmitter<FieldEvent> for Field {}

impl Focusable for Field {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Field {
    /// A field in `window` that holds `text`, with the cursor at its end, and shows `hint` while empty.
    pub fn new(
        text: &str,
        hint: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        cx.on_blur(&focus, window, |_, _, cx| cx.emit(FieldEvent::Left))
            .detach();
        Self {
            focus,
            text: text.to_owned(),
            hint: hint.into(),
            selection: text.len()..text.len(),
            reversed: false,
            marked: None,
            scroll: px(0.0),
            drawn: None,
            selecting: false,
        }
    }

    /// The text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Replaces the text with `text`, as the page does when the choices it shows change.
    /// The speaker did not type it, so the field reports no edit.
    pub fn fill(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.text != text {
            self.text = text.to_owned();
            self.selection = text.len()..text.len();
            self.reversed = false;
            self.marked = None;
            cx.notify();
        }
    }

    /// Where the cursor is: the selection's moving end.
    fn cursor(&self) -> usize {
        if self.reversed {
            self.selection.start
        } else {
            self.selection.end
        }
    }

    /// The start of the character before `offset`.
    fn before(&self, offset: usize) -> usize {
        self.text[..offset]
            .char_indices()
            .next_back()
            .map_or(0, |(index, _)| index)
    }

    /// The end of the character after `offset`.
    fn after(&self, offset: usize) -> usize {
        self.text[offset..]
            .chars()
            .next()
            .map_or(self.text.len(), |next| offset + next.len_utf8())
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.selection = offset..offset;
        self.reversed = false;
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        if self.reversed {
            self.selection.start = offset;
        } else {
            self.selection.end = offset;
        }
        if self.selection.end < self.selection.start {
            self.reversed = !self.reversed;
            self.selection = self.selection.end..self.selection.start;
        }
        cx.notify();
    }

    /// Puts `new` in place of `range`, and the cursor after it.
    fn replace(&mut self, range: Range<usize>, new: &str, cx: &mut Context<Self>) {
        self.text.replace_range(range.clone(), new);
        let end = range.start + new.len();
        self.selection = end..end;
        self.reversed = false;
        self.marked = None;
        cx.emit(FieldEvent::Edited);
        cx.notify();
    }

    /// Deletes the selection, or else the text between the cursor and `to`.
    fn delete_to(&mut self, to: usize, cx: &mut Context<Self>) {
        let range = if self.selection.is_empty() {
            let cursor = self.cursor();
            cursor.min(to)..cursor.max(to)
        } else {
            self.selection.clone()
        };
        if !range.is_empty() {
            self.replace(range, "", cx);
        }
    }

    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        self.delete_to(self.before(self.cursor()), cx);
    }

    fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        self.delete_to(self.after(self.cursor()), cx);
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selection.is_empty() {
            self.before(self.cursor())
        } else {
            self.selection.start
        };
        self.move_to(to, cx);
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selection.is_empty() {
            self.after(self.cursor())
        } else {
            self.selection.end
        };
        self.move_to(to, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.before(self.cursor()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.after(self.cursor()), cx);
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.text.len(), cx);
    }

    fn select_to_home(&mut self, _: &SelectToHome, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(0, cx);
    }

    fn select_to_end(&mut self, _: &SelectToEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.text.len(), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.selection = 0..self.text.len();
        self.reversed = false;
        cx.notify();
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selection.is_empty() {
            let selected = self.text[self.selection.clone()].to_owned();
            cx.write_to_clipboard(ClipboardItem::new_string(selected));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selection.is_empty() {
            self.copy(&Copy, window, cx);
            self.replace(self.selection.clone(), "", cx);
        }
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            // One line: a copied path can end in a newline.
            let line = text
                .trim_end_matches(['\n', '\r'])
                .replace(['\n', '\r'], " ");
            self.replace(self.selection.clone(), &line, cx);
        }
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(FieldEvent::Submitted);
    }

    /// The byte offset nearest the mouse at `position`.
    fn offset_at(&self, position: Point<Pixels>) -> usize {
        match &self.drawn {
            Some((line, bounds)) if !self.text.is_empty() => {
                line.closest_index_for_x(position.x - bounds.left() + self.scroll)
            }
            _ => 0,
        }
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.selecting = true;
        let offset = self.offset_at(event.position);
        if event.modifiers.shift {
            self.select_to(offset, cx);
        } else {
            self.move_to(offset, cx);
        }
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            self.select_to(self.offset_at(event.position), cx);
        }
    }

    /// The byte range of `text` that the UTF-16 range `range` covers.
    fn bytes(&self, range: &Range<usize>) -> Range<usize> {
        from_utf16(&self.text, range.start)..from_utf16(&self.text, range.end)
    }

    /// The UTF-16 range of `text` that the byte range `range` covers.
    fn utf16(&self, range: &Range<usize>) -> Range<usize> {
        to_utf16(&self.text, range.start)..to_utf16(&self.text, range.end)
    }
}

/// The byte offset in `text` of the UTF-16 offset `utf16`, which input methods count in.
fn from_utf16(text: &str, utf16: usize) -> usize {
    let mut units = 0;
    for (offset, character) in text.char_indices() {
        if units >= utf16 {
            return offset;
        }
        units += character.len_utf16();
    }
    text.len()
}

/// The UTF-16 offset in `text` of the byte offset `offset`.
fn to_utf16(text: &str, offset: usize) -> usize {
    text[..offset].encode_utf16().count()
}

/// How far to scroll a line `line` wide in a field `width` wide, from `scroll`, so the cursor
/// at `cursor` shows and no space shows after the line's end.
fn scroll_to_show(scroll: Pixels, cursor: Pixels, line: Pixels, width: Pixels) -> Pixels {
    let most = (line + CURSOR - width).max(px(0.0));
    scroll
        .min(cursor)
        .max(cursor + CURSOR - width)
        .min(most)
        .max(px(0.0))
}

impl EntityInputHandler for Field {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.bytes(&range);
        adjusted.replace(self.utf16(&range));
        Some(self.text[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.utf16(&self.selection),
            reversed: self.reversed,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|range| self.bytes(&range))
            .or(self.marked.clone())
            .unwrap_or(self.selection.clone());
        self.replace(range, text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|range| self.bytes(&range))
            .or(self.marked.clone())
            .unwrap_or(self.selection.clone());
        let start = range.start;
        self.replace(range, text, cx);
        if !text.is_empty() {
            self.marked = Some(start..start + text.len());
        }
        // The selection the input method asks for counts from the start of its text.
        if let Some(selected) = selected {
            let inserted = &self.text[start..start + text.len()];
            self.selection = start + from_utf16(inserted, selected.start)
                ..start + from_utf16(inserted, selected.end);
        }
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (line, _) = self.drawn.as_ref()?;
        let range = self.bytes(&range);
        let left = bounds.left() - self.scroll;
        Some(Bounds::from_corners(
            point(left + line.x_for_index(range.start), bounds.top()),
            point(left + line.x_for_index(range.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        at: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let (line, bounds) = self.drawn.as_ref()?;
        let offset = line.closest_index_for_x(at.x - bounds.left() + self.scroll);
        Some(to_utf16(&self.text, offset))
    }
}

impl Render for Field {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_to_home))
            .on_action(cx.listener(Self::select_to_end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::submit))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|field, _, _, _| field.selecting = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|field, _, _, _| field.selecting = false),
            )
            .cursor(CursorStyle::IBeam)
            .w_full()
            .px(px(4.0))
            .py(px(2.0))
            .bg(look::field())
            .border_1()
            .border_color(look::field())
            .focus(|style| style.border_color(look::focus()))
            .text_color(look::control_text())
            .child(Text { field: cx.entity() })
    }
}

/// The field's text, selection and cursor, which also takes the keyboard's text.
struct Text {
    field: Entity<Field>,
}

/// What [`Text`] paints.
struct Painted {
    line: ShapedLine,
    /// Where the line starts, scrolled.
    origin: Point<Pixels>,
    selection: Option<gpui::PaintQuad>,
    cursor: Option<gpui::PaintQuad>,
    scroll: Pixels,
}

impl Element for Text {
    type RequestLayoutState = ();
    type PrepaintState = Painted;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let field = self.field.read(cx);
        let style = window.text_style();
        let (shown, color) = if field.text.is_empty() {
            (field.hint.clone(), look::weak().into())
        } else {
            (SharedString::from(field.text.clone()), style.color)
        };
        let run = TextRun {
            len: shown.len(),
            font: style.font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        // Text an input method is composing is underlined.
        let runs = match &field.marked {
            Some(marked) if !field.text.is_empty() => [
                (0..marked.start, None),
                (
                    marked.clone(),
                    Some(UnderlineStyle {
                        color: Some(color),
                        thickness: px(1.0),
                        wavy: false,
                    }),
                ),
                (marked.end..shown.len(), None),
            ]
            .into_iter()
            .filter(|(range, _)| !range.is_empty())
            .map(|(range, underline)| TextRun {
                len: range.len(),
                underline,
                ..run.clone()
            })
            .collect(),
            _ => vec![run],
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(shown, font_size, &runs, None);
        let x = |offset: usize| {
            if field.text.is_empty() {
                px(0.0)
            } else {
                line.x_for_index(offset)
            }
        };
        let scroll = scroll_to_show(
            field.scroll,
            x(field.cursor()),
            x(field.text.len()),
            bounds.size.width,
        );
        let left = bounds.left() - scroll;
        let (selection, cursor) = if field.selection.is_empty() {
            let at = point(left + x(field.cursor()), bounds.top());
            (
                None,
                Some(fill(
                    Bounds::new(at, size(CURSOR, bounds.size.height)),
                    look::focus(),
                )),
            )
        } else {
            let selected = Bounds::from_corners(
                point(left + x(field.selection.start), bounds.top()),
                point(left + x(field.selection.end), bounds.bottom()),
            );
            (Some(fill(selected, look::selection())), None)
        };
        Painted {
            line,
            origin: point(left, bounds.top()),
            selection,
            cursor,
            scroll,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        painted: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.field.read(cx).focus.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.field.clone()),
            cx,
        );
        let line_height = window.line_height();
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(selection) = painted.selection.take() {
                window.paint_quad(selection);
            }
            let _ = painted.line.paint(
                painted.origin,
                line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
            if focus.is_focused(window)
                && let Some(cursor) = painted.cursor.take()
            {
                window.paint_quad(cursor);
            }
        });
        let line = painted.line.clone();
        let scroll = painted.scroll;
        self.field.update(cx, |field, _| {
            field.drawn = Some((line, bounds));
            field.scroll = scroll;
        });
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{TestAppContext, VisualTestContext};

    use super::*;

    /// A field holding `text`, focused, in a window of its own, and the events it sends.
    fn field(
        text: &str,
        cx: &mut TestAppContext,
    ) -> (
        Entity<Field>,
        VisualTestContext,
        Rc<RefCell<Vec<&'static str>>>,
    ) {
        cx.update(bind_keys);
        let (field, cx) = cx.add_window_view(|window, cx| {
            let field = Field::new(text, "", window, cx);
            window.focus(&field.focus, cx);
            field
        });
        // gpui reports a lost focus only in the active window.
        cx.update(|window, _| window.activate_window());
        let events = Rc::new(RefCell::new(Vec::new()));
        cx.update(|_, cx| {
            let events = events.clone();
            cx.subscribe(&field, move |_, event: &FieldEvent, _| {
                events.borrow_mut().push(match event {
                    FieldEvent::Edited => "edited",
                    FieldEvent::Submitted => "submitted",
                    FieldEvent::Left => "left",
                });
            })
            .detach();
        });
        cx.run_until_parked();
        (field, cx.clone(), events)
    }

    fn text(field: &Entity<Field>, cx: &mut VisualTestContext) -> String {
        field.read_with(cx, |field, _| field.text.clone())
    }

    #[gpui::test]
    fn typing_goes_in_at_the_cursor(cx: &mut TestAppContext) {
        let (field, mut cx, events) = field("talk.pdf", cx);
        cx.simulate_keystrokes("left left left left");
        cx.simulate_input("s");
        assert_eq!(text(&field, &mut cx), "talks.pdf");
        assert_eq!(*events.borrow(), ["edited"]);
    }

    #[gpui::test]
    fn ctrl_a_and_typing_replace_everything(cx: &mut TestAppContext) {
        let (field, mut cx, _) = field("broken.pdf", cx);
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input("good.pdf");
        assert_eq!(text(&field, &mut cx), "good.pdf");
    }

    #[gpui::test]
    fn backspace_and_delete_take_one_character(cx: &mut TestAppContext) {
        let (field, mut cx, _) = field("añb", cx);
        cx.simulate_keystrokes("backspace left delete");
        assert_eq!(text(&field, &mut cx), "a");
    }

    #[gpui::test]
    fn ctrl_v_pastes_one_line(cx: &mut TestAppContext) {
        let (field, mut cx, _) = field("", cx);
        cx.write_to_clipboard(ClipboardItem::new_string("~/talks/tides.pdf\n".into()));
        cx.simulate_keystrokes("ctrl-v");
        assert_eq!(text(&field, &mut cx), "~/talks/tides.pdf");
    }

    #[gpui::test]
    fn shift_selects_and_typing_replaces_the_selection(cx: &mut TestAppContext) {
        let (field, mut cx, _) = field("20", cx);
        cx.simulate_keystrokes("shift-home");
        cx.simulate_input("45");
        assert_eq!(text(&field, &mut cx), "45");
    }

    #[gpui::test]
    fn enter_submits_and_filling_is_no_edit(cx: &mut TestAppContext) {
        let (field, mut cx, events) = field("", cx);
        field.update(&mut cx, |field, cx| field.fill("20", cx));
        cx.simulate_keystrokes("enter");
        assert_eq!(text(&field, &mut cx), "20");
        assert_eq!(*events.borrow(), ["submitted"]);
    }

    #[gpui::test]
    fn losing_the_focus_tells_the_page(cx: &mut TestAppContext) {
        let (_, mut cx, events) = field("talk.pdf", cx);
        cx.update(|window, cx| window.blur(cx));
        cx.run_until_parked();
        assert_eq!(*events.borrow(), ["left"]);
    }

    #[test]
    fn utf16_offsets_map_to_bytes_and_back() {
        let text = "a🙂ñ";
        assert_eq!(from_utf16(text, 1), 1);
        assert_eq!(from_utf16(text, 3), 5);
        assert_eq!(from_utf16(text, 9), text.len());
        assert_eq!(to_utf16(text, 5), 3);
    }

    #[test]
    fn the_text_scrolls_to_keep_the_cursor_in_view() {
        let width = px(100.0);
        // A short line never scrolls.
        assert_eq!(scroll_to_show(px(0.0), px(40.0), px(50.0), width), px(0.0));
        // The cursor past the right edge pulls the text left.
        assert_eq!(
            scroll_to_show(px(0.0), px(150.0), px(200.0), width),
            px(52.0)
        );
        // The cursor left of the view pulls the text right.
        assert_eq!(
            scroll_to_show(px(80.0), px(30.0), px(200.0), width),
            px(30.0)
        );
        // Deleting the end of a scrolled line scrolls back, so no space shows after it.
        assert_eq!(
            scroll_to_show(px(100.0), px(120.0), px(120.0), width),
            px(22.0)
        );
    }
}
