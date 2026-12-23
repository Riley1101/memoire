//! The platform text input: typed characters, and input-method compositions.
//!
//! The platform addresses text in UTF-16 units. Here that text is the caret's
//! block as drawn, composition included, so ranges the input method hands
//! back line up with what it was shown. Typed and committed text reaches the
//! engine as `InsertText`, the same command a keystroke is; a composition in
//! progress stays in the view (see [`Composition`]).

use super::EditorView;
use super::text::{self, Composition};
use editor_core::{Direction, EditorCommand, Position};
use gpui::{
    Bounds, Context, EntityInputHandler, Pixels, Point, UTF16Selection, Window, point, px, size,
};
use std::ops::Range;

impl EditorView {
    /// The caret block's text as the input method sees it.
    fn input_text(&self) -> String {
        self.display_of(self.editor.selection().head.block)
            .map(|d| d.text)
            .unwrap_or_default()
    }

    /// A UTF-16 range of `input_text` as display chars.
    fn chars_of(&self, range: &Range<usize>) -> Range<usize> {
        let text = self.input_text();
        text::utf16_to_char(&text, range.start)..text::utf16_to_char(&text, range.end)
    }

    fn utf16_of(&self, range: Range<usize>) -> Range<usize> {
        let text = self.input_text();
        text::char_to_utf16(&text, range.start)..text::char_to_utf16(&text, range.end)
    }

    /// Selects a display-char range of the caret block in the engine, ignoring
    /// any composition, which isn't in the engine.
    fn select_display(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let head = self.editor.selection().head;
        let Some(display) = self.display_of(head.block) else {
            return;
        };
        let start = Position::new(head.block, display.engine_offset(range.start));
        let end = Position::new(head.block, display.engine_offset(range.end));
        if self.editor.selection() != editor_core::SelectionRange::new(start, end) {
            self.select(start, end, cx);
        }
    }

    /// Clears the selection ahead of new text replacing it.
    fn delete_selection(&mut self, cx: &mut Context<Self>) {
        if !self.editor.selection().is_collapsed() {
            self.apply(EditorCommand::Delete(Direction::Backward), cx);
        }
    }
}

impl EntityInputHandler for EditorView {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text = self.input_text();
        let chars = self.chars_of(&range);
        adjusted_range.replace(self.utf16_of(chars.clone()));
        Some(
            text[text::char_to_byte(&text, chars.start)..text::char_to_byte(&text, chars.end)]
                .to_string(),
        )
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let selection = self.editor.selection();
        let display = self.display_of(selection.head.block)?;
        let chars = match (&display.composition, &self.composition) {
            (Some(range), Some(composition)) => {
                let inner = composition
                    .selected
                    .clone()
                    .unwrap_or(range.len()..range.len());
                range.start + inner.start.min(range.len())..range.start + inner.end.min(range.len())
            }
            _ if selection.anchor.block == selection.head.block => {
                let (a, h) = (selection.anchor.offset, selection.head.offset);
                display.display_offset(a.min(h))..display.display_offset(a.max(h))
            }
            // A selection across blocks: the input method only sees this block.
            _ => {
                let head = display.display_offset(selection.head.offset);
                head..head
            }
        };
        Some(UTF16Selection {
            range: self.utf16_of(chars),
            reversed: selection.head.block == selection.anchor.block
                && selection.head.offset < selection.anchor.offset,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let display = self.display_of(self.editor.selection().head.block)?;
        display.composition.map(|range| self.utf16_of(range))
    }

    /// A paste the platform hands over itself, as the browser's paste event:
    /// the same as ⌘V. (The web build leaves ⌘V to the browser, as only the
    /// event can read the clipboard there.)
    fn paste(&mut self, item: gpui::ClipboardItem, _: &mut Window, cx: &mut Context<Self>) {
        self.paste_item(Some(item), cx);
    }

    /// The input method is done composing: what it has becomes text.
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.commit_composition(cx);
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let marked = self.marked_text_range_chars();
        // Replacing the composition is committing it; anything else first
        // selects what it replaces.
        let target = range.map(|r| self.chars_of(&r));
        self.composition = None;
        if let Some(target) = target.filter(|t| Some(t) != marked.as_ref()) {
            self.select_display(target, cx);
        }
        let mut typed = text.chars();
        let rule = match (typed.next(), typed.next(), &marked) {
            // One keystroke, not an input method's commit: it may be a rule.
            (Some(character), None, None) => self.typing_rule(character, cx),
            _ => None,
        };
        if let Some(commands) = rule {
            self.apply_all(commands, cx);
        } else if text.is_empty() {
            self.delete_selection(cx);
        } else {
            self.apply(EditorCommand::InsertText(text.to_string()), cx);
        }
        self.goal_x = None;
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.composition.is_none() {
            // A composition starting over existing text (a selection, or text
            // the input method is reconverting) replaces it.
            if let Some(range) = range {
                let target = self.chars_of(&range);
                self.select_display(target, cx);
            }
            self.delete_selection(cx);
        }
        self.composition = (!new_text.is_empty()).then(|| Composition {
            text: new_text.to_string(),
            selected: new_selected_range.map(|r| {
                text::utf16_to_char(new_text, r.start)..text::utf16_to_char(new_text, r.end)
            }),
        });
        self.goal_x = None;
        self.reveal_caret = true;
        cx.notify();
    }

    /// Where a range is on screen, for the candidate window. Approximate once
    /// the range wraps: the platform only needs somewhere to put the window.
    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let head = self.editor.selection().head;
        let layouts = self.layouts.borrow();
        let layout = match layouts.get(&head.block)? {
            super::figure::Laid::Text(layout) => layout,
            super::figure::Laid::Figure(bounds) => return Some(*bounds),
        };
        let text = self.input_text();
        let chars = self.chars_of(&range_utf16);
        let line_height = layout.line_height();
        let start = layout
            .position_for_index(text::char_to_byte(&text, chars.start))
            .unwrap_or(element_bounds.origin);
        let end = layout
            .position_for_index(text::char_to_byte(&text, chars.end))
            .filter(|end| end.y == start.y)
            .unwrap_or(point(start.x + px(1.), start.y));
        Some(Bounds::new(start, size(end.x - start.x, line_height)))
    }

    fn character_index_for_point(
        &mut self,
        at: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let head = self.editor.selection().head;
        let byte = match self.layouts.borrow().get(&head.block)? {
            super::figure::Laid::Text(layout) => super::closest_index(layout, at),
            super::figure::Laid::Figure(_) => return Some(0),
        };
        let text = self.input_text();
        Some(text::char_to_utf16(&text, text::byte_to_char(&text, byte)))
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.chars_of(&range_utf16);
        self.select_display(target, cx);
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.input_text().encode_utf16().count())
    }
}

impl EditorView {
    fn marked_text_range_chars(&self) -> Option<Range<usize>> {
        self.display_of(self.editor.selection().head.block)?
            .composition
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Entity, TestAppContext, VisualTestContext};

    fn open<'a>(
        cx: &'a mut TestAppContext,
        markdown: &str,
    ) -> (Entity<EditorView>, &'a mut VisualTestContext) {
        let document = editor_core::parse("test.md", markdown);
        cx.add_window_view(|_, cx| EditorView::new(document, None, cx))
    }

    /// The first block's text as the engine has it.
    fn text(view: &EditorView) -> String {
        let first = view.editor.document().blocks()[0].id;
        view.engine_text(first)
    }

    #[gpui::test]
    fn a_composition_stays_out_of_the_document_until_committed(cx: &mut TestAppContext) {
        let (view, cx) = open(cx, "Hello\n");
        view.update_in(cx, |view, window, cx| {
            let end = view.document_end();
            view.collapse_to(end, cx);
            let revision = view.editor.revision();

            view.replace_and_mark_text_in_range(None, "ni", Some(2..2), window, cx);
            view.replace_and_mark_text_in_range(None, "nihao", Some(5..5), window, cx);
            assert_eq!(view.input_text(), "Hellonihao");
            assert_eq!(view.marked_text_range(window, cx), Some(5..10));
            assert_eq!(
                view.selected_text_range(false, window, cx).unwrap().range,
                10..10
            );
            assert_eq!(text(view), "Hello");
            assert_eq!(view.editor.revision(), revision, "composing is not an edit");

            view.replace_text_in_range(None, "你好", window, cx);
            assert_eq!(text(view), "Hello你好");
            assert_eq!(view.marked_text_range(window, cx), None);
            assert_eq!(
                view.selected_text_range(false, window, cx).unwrap().range,
                7..7
            );
        });
    }

    #[gpui::test]
    fn a_composition_replaces_the_selection(cx: &mut TestAppContext) {
        let (view, cx) = open(cx, "Hello world\n");
        view.update_in(cx, |view, window, cx| {
            let block = view.editor.document().blocks()[0].id;
            view.select(Position::new(block, 6), Position::new(block, 11), cx);
            view.replace_and_mark_text_in_range(None, "세", None, window, cx);
            assert_eq!(text(view), "Hello ");
            assert_eq!(view.input_text(), "Hello 세");
            view.replace_and_mark_text_in_range(None, "세계", None, window, cx);
            view.unmark_text(window, cx);
            assert_eq!(text(view), "Hello 세계");
        });
    }

    #[gpui::test]
    fn platform_ranges_are_utf16(cx: &mut TestAppContext) {
        let (view, cx) = open(cx, "a😀b\n");
        view.update_in(cx, |view, window, cx| {
            // 😀 is two UTF-16 units: "b" is 3..4, and engine offset 2..3.
            view.set_selected_text_range(3..4, window, cx);
            let selection = view.editor.selection();
            assert_eq!((selection.anchor.offset, selection.head.offset), (2, 3));
            assert_eq!(view.text_length_utf16(window, cx), Some(4));
            let mut adjusted = None;
            assert_eq!(
                view.text_for_range(1..3, &mut adjusted, window, cx)
                    .as_deref(),
                Some("😀")
            );
            view.replace_text_in_range(Some(1..3), "é", window, cx);
            assert_eq!(text(view), "aéb");
        });
    }

    #[gpui::test]
    fn typing_is_one_insert_per_character_and_one_undo(cx: &mut TestAppContext) {
        let (view, cx) = open(cx, "\n");
        view.update_in(cx, |view, window, cx| {
            for ch in ["W", "o", "r", "d"] {
                view.replace_text_in_range(None, ch, window, cx);
            }
            assert_eq!(text(view), "Word");
            view.apply(EditorCommand::Undo, cx);
            assert_eq!(text(view), "");
        });
    }
}
