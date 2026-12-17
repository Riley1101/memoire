//! A one-line text field: GPUI has none. Typing goes through the platform
//! input method, as in the editor, so composed scripts work in it too.
//!
//! The field draws only its text, caret and selection; the caller wraps it in
//! whatever box it sits in and inherits its font from there. It tells its
//! owner what happened through [`FieldEvent`]s.

use std::ops::Range;

use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, KeyBinding,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point,
    ShapedLine, SharedString, Style, StyledText, TextLayout, TextRun, UTF16Selection,
    UnderlineStyle, Window, actions, canvas, div, fill, point, prelude::*, px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::theme;
use crate::ui::text_layout;

actions!(
    field,
    [
        Backspace,
        Delete,
        DeleteWordBackward,
        Left,
        Right,
        WordLeft,
        WordRight,
        SelectLeft,
        SelectRight,
        SelectAll,
        Home,
        End,
        Paste,
        Cut,
        Copy,
        Submit,
        Cancel,
        Up,
        Down,
        Next,
        Newline,
        LineUp,
        LineDown,
    ]
);

pub fn bind_keys(cx: &mut App) {
    let os = |mac: &'static str, other: &'static str| {
        if cfg!(target_os = "macos") {
            mac
        } else {
            other
        }
    };
    // Editing keys, the same in one line and several.
    for context in ["TextField", "TextArea"] {
        let context = Some(context);
        cx.bind_keys([
            KeyBinding::new("backspace", Backspace, context),
            KeyBinding::new("delete", Delete, context),
            KeyBinding::new(
                os("alt-backspace", "ctrl-backspace"),
                DeleteWordBackward,
                context,
            ),
            KeyBinding::new("left", Left, context),
            KeyBinding::new("right", Right, context),
            KeyBinding::new(os("alt-left", "ctrl-left"), WordLeft, context),
            KeyBinding::new(os("alt-right", "ctrl-right"), WordRight, context),
            KeyBinding::new("shift-left", SelectLeft, context),
            KeyBinding::new("shift-right", SelectRight, context),
            KeyBinding::new(os("cmd-a", "ctrl-a"), SelectAll, context),
            KeyBinding::new("home", Home, context),
            KeyBinding::new("end", End, context),
            KeyBinding::new(os("cmd-v", "ctrl-v"), Paste, context),
            KeyBinding::new(os("cmd-x", "ctrl-x"), Cut, context),
            KeyBinding::new(os("cmd-c", "ctrl-c"), Copy, context),
            KeyBinding::new("escape", Cancel, context),
            KeyBinding::new("tab", Next, context),
        ]);
    }
    let line = Some("TextField");
    cx.bind_keys([
        KeyBinding::new("enter", Submit, line),
        KeyBinding::new("up", Up, line),
        KeyBinding::new("down", Down, line),
    ]);
    // Several lines: Enter breaks the line and the arrows move between rows;
    // ⌘/Ctrl+Enter submits, as a form's text area does.
    let area = Some("TextArea");
    cx.bind_keys([
        KeyBinding::new("enter", Newline, area),
        KeyBinding::new("shift-enter", Newline, area),
        KeyBinding::new(os("cmd-enter", "ctrl-enter"), Submit, area),
        KeyBinding::new("up", LineUp, area),
        KeyBinding::new("down", LineDown, area),
    ]);
}

/// What a field tells its owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldEvent {
    Changed,
    /// Enter.
    Submit,
    /// Escape.
    Cancel,
    /// ↑, ↓ and Tab, for an owner with a list or more fields.
    Up,
    Down,
    Next,
}

pub struct TextField {
    focus: FocusHandle,
    content: String,
    placeholder: SharedString,
    /// Byte offsets into `content`.
    selected: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    last_line: Option<ShapedLine>,
    /// Where the text was drawn last frame: the field's box moved left by
    /// how far the text is scrolled, so offsets map to and from points directly.
    last_bounds: Option<Bounds<Pixels>>,
    /// How far a line longer than the field is scrolled to keep the caret in.
    scroll_x: Pixels,
    selecting: bool,
    /// Several lines, wrapped, at least this many tall: a text area.
    rows: Option<usize>,
    /// A text area's text as last laid out, for clicks and the caret.
    layout: Option<TextLayout>,
}

impl EventEmitter<FieldEvent> for TextField {}

impl TextField {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            content: String::new(),
            placeholder: placeholder.into(),
            selected: 0..0,
            reversed: false,
            marked: None,
            last_line: None,
            last_bounds: None,
            scroll_x: px(0.),
            selecting: false,
            rows: None,
            layout: None,
        }
    }

    /// A text area: several lines, wrapped to the field's width, and at least
    /// `rows` lines tall.
    pub fn multiline(
        placeholder: impl Into<SharedString>,
        rows: usize,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            rows: Some(rows),
            ..Self::new(placeholder, cx)
        }
    }

    /// Text as this field holds it: one line, or line breaks as `\n`.
    fn clean(&self, text: &str) -> String {
        if self.rows.is_some() {
            text.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            one_line(text)
        }
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    /// Replaces the text, selecting all of it, as a form opening on a value does.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.content = self.clean(text);
        self.selected = 0..self.content.len();
        self.reversed = false;
        self.marked = None;
        cx.notify();
    }

    fn cursor(&self) -> usize {
        if self.reversed {
            self.selected.start
        } else {
            self.selected.end
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.selected = offset..offset;
        self.reversed = false;
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        if self.reversed {
            self.selected.start = offset;
        } else {
            self.selected.end = offset;
        }
        if self.selected.end < self.selected.start {
            self.reversed = !self.reversed;
            self.selected = self.selected.end..self.selected.start;
        }
        cx.notify();
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(ix, _)| (ix < offset).then_some(ix))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(ix, _)| (ix > offset).then_some(ix))
            .unwrap_or(self.content.len())
    }

    fn previous_word(&self, offset: usize) -> usize {
        self.content
            .split_word_bound_indices()
            .rev()
            .find_map(|(ix, word)| (ix < offset && !word.trim().is_empty()).then_some(ix))
            .unwrap_or(0)
    }

    fn next_word(&self, offset: usize) -> usize {
        self.content
            .split_word_bound_indices()
            .find_map(|(ix, word)| {
                let end = ix + word.len();
                (end > offset && !word.trim().is_empty()).then_some(end)
            })
            .unwrap_or(self.content.len())
    }

    fn replace(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        self.content.replace_range(range.clone(), text);
        let at = range.start + text.len();
        self.selected = at..at;
        self.reversed = false;
        self.marked = None;
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            let at = self.cursor();
            self.select_to(self.previous_boundary(at), cx);
        }
        self.replace(self.selected.clone(), "", cx);
    }
    fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            let at = self.cursor();
            self.select_to(self.next_boundary(at), cx);
        }
        self.replace(self.selected.clone(), "", cx);
    }
    fn delete_word_backward(
        &mut self,
        _: &DeleteWordBackward,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected.is_empty() {
            let at = self.cursor();
            self.select_to(self.previous_word(at), cx);
        }
        self.replace(self.selected.clone(), "", cx);
    }
    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selected.is_empty() {
            self.previous_boundary(self.cursor())
        } else {
            self.selected.start
        };
        self.move_to(to, cx);
    }
    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selected.is_empty() {
            self.next_boundary(self.cursor())
        } else {
            self.selected.end
        };
        self.move_to(to, cx);
    }
    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.previous_word(self.cursor()), cx);
    }
    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.next_word(self.cursor()), cx);
    }
    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor()), cx);
    }
    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor()), cx);
    }
    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.select_all_text(cx);
    }
    /// Selects all of it, so typing replaces it.
    pub fn select_all_text(&mut self, cx: &mut Context<Self>) {
        self.selected = 0..self.content.len();
        self.reversed = false;
        cx.notify();
    }
    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
    }
    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), cx);
    }
    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let text = if self.rows.is_some() {
                self.clean(&text)
            } else {
                one_line(text.trim())
            };
            self.replace(self.selected.clone(), &text, cx);
        }
    }
    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected.clone()].to_string(),
            ));
        }
    }
    fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected.clone()].to_string(),
            ));
            self.replace(self.selected.clone(), "", cx);
        }
    }

    fn index_at(&self, position: Point<Pixels>) -> usize {
        if self.rows.is_some() {
            return match &self.layout {
                Some(layout) if !self.content.is_empty() => {
                    text_layout::closest_index(layout, position).min(self.content.len())
                }
                _ => 0,
            };
        }
        let (Some(bounds), Some(line)) = (self.last_bounds, self.last_line.as_ref()) else {
            return 0;
        };
        if self.content.is_empty() {
            return 0;
        }
        line.closest_index_for_x(position.x - bounds.left())
            .min(self.content.len())
    }

    fn newline(&mut self, _: &Newline, _: &mut Window, cx: &mut Context<Self>) {
        self.replace(self.selected.clone(), "\n", cx);
    }

    /// The byte a row above (`rows` < 0) or below the caret holds at the
    /// caret's x: the text's start or end past the first or last row.
    fn vertical(&self, rows: f32) -> usize {
        let Some(layout) = self.layout.as_ref().filter(|_| !self.content.is_empty()) else {
            return 0;
        };
        let Some(origin) = text_layout::caret_origin(layout, self.cursor()) else {
            return self.cursor();
        };
        let line_height = layout.line_height();
        let y = origin.y + line_height * rows + line_height / 2.;
        let bounds = layout.bounds();
        if y < bounds.top() {
            0
        } else if y > bounds.bottom() {
            self.content.len()
        } else {
            self.index_at(point(origin.x, y))
        }
    }
    fn line_up(&mut self, _: &LineUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.vertical(-1.), cx);
    }
    fn line_down(&mut self, _: &LineDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.vertical(1.), cx);
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.selecting = true;
        let at = self.index_at(event.position);
        if event.modifiers.shift {
            self.select_to(at, cx);
        } else {
            self.move_to(at, cx);
        }
    }
    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            self.select_to(self.index_at(event.position), cx);
        }
    }
    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }

    fn utf16_to_byte(&self, utf16: usize) -> usize {
        let mut count = 0;
        for (ix, ch) in self.content.char_indices() {
            if count >= utf16 {
                return ix;
            }
            count += ch.len_utf16();
        }
        self.content.len()
    }
    fn byte_to_utf16(&self, byte: usize) -> usize {
        self.content[..byte.min(self.content.len())]
            .chars()
            .map(char::len_utf16)
            .sum()
    }
    fn bytes_of_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.utf16_to_byte(range.start)..self.utf16_to_byte(range.end)
    }
    fn utf16_of_bytes(&self, range: &Range<usize>) -> Range<usize> {
        self.byte_to_utf16(range.start)..self.byte_to_utf16(range.end)
    }
}

impl EntityInputHandler for TextField {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.bytes_of_utf16(&range);
        actual.replace(self.utf16_of_bytes(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.utf16_of_bytes(&self.selected),
            reversed: self.reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected = self.bytes_of_utf16(&range);
        self.reversed = false;
        cx.notify();
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.utf16_of_bytes(range))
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
            .map(|r| self.bytes_of_utf16(&r))
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        let text = self.clean(text);
        self.replace(range, &text, cx);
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
            .map(|r| self.bytes_of_utf16(&r))
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        self.content.replace_range(range.clone(), text);
        self.marked = (!text.is_empty()).then(|| range.start..range.start + text.len());
        let start16 = self.byte_to_utf16(range.start);
        let len16 = text.encode_utf16().count();
        self.selected = selected
            .map(|s| {
                self.bytes_of_utf16(&(start16 + s.start.min(len16)..start16 + s.end.min(len16)))
            })
            .unwrap_or_else(|| {
                let at = range.start + text.len();
                at..at
            });
        self.reversed = false;
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.bytes_of_utf16(&range);
        if self.rows.is_some() {
            let layout = self.layout.as_ref()?;
            let start = text_layout::caret_origin(layout, range.start)?;
            return Some(Bounds::new(start, size(px(1.), layout.line_height())));
        }
        let line = self.last_line.as_ref()?;
        Some(Bounds::from_corners(
            point(bounds.left() + line.x_for_index(range.start), bounds.top()),
            point(bounds.left() + line.x_for_index(range.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        at: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        if self.rows.is_some() {
            let byte = self.index_at(at);
            return Some(self.byte_to_utf16(byte));
        }
        let local = self.last_bounds?.localize(&at)?;
        let byte = self.last_line.as_ref()?.closest_index_for_x(local.x);
        Some(self.byte_to_utf16(byte))
    }
}

impl Focusable for TextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.rows {
            Some(rows) => self.render_area(rows, window, cx),
            None => Line { field: cx.entity() }.into_any_element(),
        };
        div()
            .id("field")
            .key_context(if self.rows.is_some() {
                "TextArea"
            } else {
                "TextField"
            })
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .w_full()
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_backward))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(|_, _: &Submit, _, cx| cx.emit(FieldEvent::Submit)))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(FieldEvent::Cancel)))
            .on_action(cx.listener(|_, _: &Up, _, cx| cx.emit(FieldEvent::Up)))
            .on_action(cx.listener(|_, _: &Down, _, cx| cx.emit(FieldEvent::Down)))
            .on_action(cx.listener(|_, _: &Next, _, cx| cx.emit(FieldEvent::Next)))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::line_up))
            .on_action(cx.listener(Self::line_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .child(body)
    }
}

impl TextField {
    /// A text area: the text wrapped by GPUI's own layout, with the
    /// selection and caret painted under and over it from that layout.
    fn render_area(
        &mut self,
        rows: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = theme::theme(cx).colors();
        let empty = self.content.is_empty();
        let style = window.text_style();
        let text: SharedString = if empty {
            self.placeholder.clone()
        } else {
            self.content.clone().into()
        };
        let run = |len: usize, underline: bool| TextRun {
            len,
            font: style.font(),
            color: if empty {
                colors.muted_foreground.into()
            } else {
                style.color
            },
            background_color: None,
            underline: underline.then(|| UnderlineStyle {
                color: Some(style.color),
                thickness: px(1.),
                wavy: false,
            }),
            strikethrough: None,
        };
        // What an input method is composing shows underlined.
        let runs = match (&self.marked, empty) {
            (Some(marked), false) => [
                run(marked.start, false),
                run(marked.len(), true),
                run(text.len() - marked.end, false),
            ]
            .into_iter()
            .filter(|r| r.len > 0)
            .collect(),
            _ => vec![run(text.len(), false)],
        };
        let styled = StyledText::new(text).with_runs(runs);
        let layout = styled.layout().clone();
        self.layout = Some(layout.clone());

        let focus = self.focus.clone();
        let focused = focus.is_focused(window);
        let entity = cx.entity();
        let (selected, cursor) = if empty {
            (0..0, 0)
        } else {
            (self.selected.clone(), self.cursor())
        };
        let (selection, caret) = (colors.selection, colors.primary);
        let overlay = canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
                if !focused {
                    return;
                }
                let line_height = layout.line_height();
                if !selected.is_empty() {
                    for rect in text_layout::range_rects(&layout, selected, bounds, line_height) {
                        window.paint_quad(fill(rect, selection));
                    }
                    return;
                }
                let origin = text_layout::caret_origin(&layout, cursor).unwrap_or(bounds.origin);
                window.paint_quad(fill(
                    Bounds::new(
                        point(origin.x - px(0.75), origin.y),
                        size(px(1.5), line_height),
                    ),
                    caret,
                ));
            },
        )
        .absolute()
        .inset_0();
        div()
            .relative()
            .w_full()
            .min_h(window.line_height() * rows as f32)
            .child(overlay)
            .child(styled)
            .into_any_element()
    }
}

/// The field's text, caret and selection, shaped as one line.
struct Line {
    field: Entity<TextField>,
}

struct Shaped {
    line: ShapedLine,
    scroll: Pixels,
    caret: Option<PaintQuad>,
    selection: Option<PaintQuad>,
}

impl Element for Line {
    type RequestLayoutState = ();
    type PrepaintState = Shaped;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Shaped {
        let colors = theme::theme(cx).colors();
        let field = self.field.read(cx);
        let style = window.text_style();
        let empty = field.content.is_empty();
        let (text, color): (SharedString, gpui::Hsla) = if empty {
            (field.placeholder.clone(), colors.muted_foreground.into())
        } else {
            (field.content.clone().into(), style.color)
        };
        let run = TextRun {
            len: text.len(),
            font: style.font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = match (&field.marked, empty) {
            (Some(marked), false) => [
                TextRun {
                    len: marked.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked.len(),
                    underline: Some(UnderlineStyle {
                        color: Some(color),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: text.len() - marked.end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|r| r.len > 0)
            .collect(),
            _ => vec![run],
        };
        let size_px = style.font_size.to_pixels(window.rem_size());
        let line = window.text_system().shape_line(text, size_px, &runs, None);
        let (selected, cursor) = if empty {
            (0..0, 0)
        } else {
            (field.selected.clone(), field.cursor())
        };
        // Scroll a long line just enough to keep the caret in the field.
        let width = bounds.size.width;
        let caret_x = line.x_for_index(cursor);
        let mut scroll = field.scroll_x;
        if caret_x - scroll > width - px(2.) {
            scroll = caret_x - width + px(2.);
        }
        if caret_x < scroll {
            scroll = caret_x;
        }
        let scroll = scroll
            .min((line.width - width + px(2.)).max(px(0.)))
            .max(px(0.));
        let bounds = Bounds::new(point(bounds.left() - scroll, bounds.top()), bounds.size);
        let height = bounds.size.height;
        let (selection, caret) = if selected.is_empty() {
            let x = bounds.left() + line.x_for_index(cursor);
            (
                None,
                Some(fill(
                    Bounds::new(point(x, bounds.top()), size(px(1.5), height)),
                    colors.primary,
                )),
            )
        } else {
            (
                Some(fill(
                    Bounds::from_corners(
                        point(
                            bounds.left() + line.x_for_index(selected.start),
                            bounds.top(),
                        ),
                        point(
                            bounds.left() + line.x_for_index(selected.end),
                            bounds.bottom(),
                        ),
                    ),
                    colors.selection,
                )),
                None,
            )
        };
        Shaped {
            line,
            caret,
            selection,
            scroll,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        shaped: &mut Shaped,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.field.read(cx).focus.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.field.clone()),
            cx,
        );
        let scroll = shaped.scroll;
        let text_bounds = Bounds::new(point(bounds.left() - scroll, bounds.top()), bounds.size);
        // A scrolled line is clipped to the field; the caret may sit on its edge.
        let clip = Bounds::new(
            point(bounds.left() - px(1.), bounds.top()),
            size(bounds.size.width + px(2.), bounds.size.height),
        );
        let focused = focus.is_focused(window);
        window.with_content_mask(Some(gpui::ContentMask { bounds: clip }), |window| {
            // As an input, the selection shows only while the field has focus.
            if focused && let Some(selection) = shaped.selection.take() {
                window.paint_quad(selection);
            }
            let _ = shaped.line.paint(
                text_bounds.origin,
                window.line_height(),
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            );
            if focused && let Some(caret) = shaped.caret.take() {
                window.paint_quad(caret);
            }
        });
        let line = shaped.line.clone();
        self.field.update(cx, |field, _| {
            field.last_line = Some(line);
            field.scroll_x = scroll;
            field.last_bounds = Some(text_bounds);
        });
    }
}

/// Text for a one-line field: every line break, whatever the platform's, a space.
fn one_line(text: &str) -> String {
    text.replace("\r\n", " ").replace(['\r', '\n'], " ")
}

#[cfg(test)]
mod tests {
    use super::one_line;

    #[test]
    fn line_breaks_of_any_platform_become_spaces() {
        assert_eq!(one_line("a\r\nb\nc\rd"), "a b c d");
    }
}
