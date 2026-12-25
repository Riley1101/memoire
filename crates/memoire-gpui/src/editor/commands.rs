//! The editing commands the keys and menus run: deleting, formatting,
//! history and the clipboard.

use super::motion::By;
use super::*;

impl EditorView {
    pub(super) fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(commands) = self.with_typing_context(cx, typing::backspace_through_pair) {
            return self.apply_all(commands, cx);
        }
        let selection = self.editor.selection();
        if selection.is_collapsed() && selection.head.offset > 0 {
            let previous = self.step(selection.head, Direction::Backward, By::Character);
            if selection.head.offset - previous.offset > 1 {
                self.select(previous, selection.head, cx);
            }
        }
        self.apply(EditorCommand::Delete(Direction::Backward), cx);
    }

    pub(super) fn delete_forward(
        &mut self,
        _: &DeleteForward,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selection = self.editor.selection();
        let len = self.engine_text(selection.head.block).chars().count();
        if selection.is_collapsed() && selection.head.offset < len {
            let next = self.step(selection.head, Direction::Forward, By::Character);
            if next.offset - selection.head.offset > 1 {
                self.select(selection.head, next, cx);
            }
        }
        self.apply(EditorCommand::Delete(Direction::Forward), cx);
    }

    pub(super) fn delete_word_backward(
        &mut self,
        _: &DeleteWordBackward,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selection = self.editor.selection();
        if selection.is_collapsed() {
            let start = self.step(selection.head, Direction::Backward, By::Word);
            if start.block == selection.head.block {
                self.select(start, selection.head, cx);
            }
        }
        self.apply(EditorCommand::Delete(Direction::Backward), cx);
    }

    pub(super) fn enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        if !self.pick(window, cx) {
            self.apply(EditorCommand::SplitBlock, cx);
        }
    }

    pub(super) fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        self.step_history(false, cx);
    }

    pub(super) fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        self.step_history(true, cx);
    }

    pub fn step_history(&mut self, redo: bool, cx: &mut Context<Self>) {
        let command = if redo {
            EditorCommand::Redo
        } else {
            EditorCommand::Undo
        };
        self.apply(command, cx);
    }

    pub(super) fn bold(&mut self, _: &Bold, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(EditorCommand::ToggleMark(MarkSet::BOLD), cx);
    }

    pub(super) fn italic(&mut self, _: &Italic, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(EditorCommand::ToggleMark(MarkSet::ITALIC), cx);
    }

    pub(super) fn inline_code(&mut self, _: &InlineCode, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(EditorCommand::ToggleMark(MarkSet::CODE), cx);
    }

    pub(super) fn script_scene_heading(
        &mut self,
        _: &SceneHeading,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_script_element(ScriptElement::SceneHeading, cx);
    }

    pub(super) fn script_action(&mut self, _: &ActionLine, _: &mut Window, cx: &mut Context<Self>) {
        self.set_script_element(ScriptElement::Action, cx);
    }

    pub(super) fn script_character(
        &mut self,
        _: &CharacterCue,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_script_element(ScriptElement::Character, cx);
    }

    pub(super) fn script_parenthetical(
        &mut self,
        _: &Parenthetical,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_script_element(ScriptElement::Parenthetical, cx);
    }

    pub(super) fn script_dialogue(
        &mut self,
        _: &DialogueLine,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_script_element(ScriptElement::Dialogue, cx);
    }

    pub(super) fn script_transition(
        &mut self,
        _: &TransitionLine,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_script_element(ScriptElement::Transition, cx);
    }

    pub(super) fn script_centered(
        &mut self,
        _: &CenteredLine,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_script_element(ScriptElement::Centered, cx);
    }

    pub(super) fn heading_1(&mut self, _: &Heading1, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(EditorCommand::SetHeadingLevel(1), cx);
    }

    pub(super) fn heading_2(&mut self, _: &Heading2, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(EditorCommand::SetHeadingLevel(2), cx);
    }

    pub(super) fn heading_3(&mut self, _: &Heading3, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(EditorCommand::SetHeadingLevel(3), cx);
    }

    pub(super) fn body_text(&mut self, _: &BodyText, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(EditorCommand::SetHeadingLevel(0), cx);
    }

    pub(super) fn bulleted_list(
        &mut self,
        _: &BulletedList,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply(EditorCommand::ToggleList { ordered: false }, cx);
    }

    pub(super) fn numbered_list(
        &mut self,
        _: &NumberedList,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply(EditorCommand::ToggleList { ordered: true }, cx);
    }

    pub(super) fn indent(&mut self, _: &Indent, window: &mut Window, cx: &mut Context<Self>) {
        if self.pick(window, cx) {
            return;
        }
        if self.format_choice(cx) == Some(false) {
            cx.emit(PickFormat(true));
            return;
        }
        if let Some(element) = self.script_element() {
            self.apply(EditorCommand::SetScriptElement(element.tab()), cx);
            return;
        }
        self.apply(EditorCommand::IndentListItem, cx);
    }

    pub fn script_element(&self) -> Option<ScriptElement> {
        let head = self.editor.selection().head.block;
        self.editor.document().block(head)?.kind.script_element()
    }

    pub fn set_script_element(&mut self, element: ScriptElement, cx: &mut Context<Self>) {
        if self.is_screenplay() {
            self.apply(EditorCommand::SetScriptElement(element), cx);
        }
    }

    pub(super) fn toggle_mark(&mut self, mark: MarkSet, cx: &mut Context<Self>) {
        self.apply(EditorCommand::ToggleMark(mark), cx);
    }

    pub(super) fn outdent(&mut self, _: &Outdent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(element) = self.script_element() {
            self.apply(EditorCommand::SetScriptElement(element.back_tab()), cx);
            return;
        }
        self.apply(EditorCommand::OutdentListItem, cx);
    }

    pub(super) fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if let Ok(fragment) = self.editor.copy() {
            let text = if self.is_screenplay() {
                fragment.to_fountain()
            } else {
                fragment.to_markdown()
            };
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub(super) fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.selection().is_collapsed() {
            return;
        }
        self.copy(&Copy, window, cx);
        self.apply(EditorCommand::Delete(Direction::Backward), cx);
    }

    pub(super) fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        let item = cx.read_from_clipboard();
        self.paste_item(item, cx);
    }

    pub(super) fn paste_item(&mut self, item: Option<ClipboardItem>, cx: &mut Context<Self>) {
        let picture = item.as_ref().and_then(|item| {
            item.entries().iter().find_map(|entry| match entry {
                gpui::ClipboardEntry::Image(image) => Some(image.bytes.clone()),
                _ => None,
            })
        });
        if let Some(bytes) = picture {
            return self.paste_image(&bytes, cx);
        }
        let plain = item.and_then(|item| item.text()).unwrap_or_default();
        cx.spawn(async move |editor, cx| {
            #[cfg(feature = "desktop")]
            let html = cx
                .background_executor()
                .spawn(async { arboard::Clipboard::new().ok()?.get().html().ok() })
                .await;
            #[cfg(not(feature = "desktop"))]
            let html: Option<String> = None;
            let markdown = html_paste::pasted_markdown(&plain, html.as_deref());
            if !markdown.is_empty() {
                editor
                    .update(cx, |editor, cx| {
                        editor.apply(EditorCommand::InsertMarkdown(markdown), cx);
                    })
                    .ok();
            }
        })
        .detach();
    }

    pub(super) fn paste_plain(&mut self, _: &PastePlain, _: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let head = self.editor.selection().head.block;
        let in_code = self
            .editor
            .document()
            .block(head)
            .is_some_and(|block| block.kind.code().is_some());
        let mut commands = Vec::new();
        let lines = text
            .lines()
            .filter(|line| in_code || !line.trim().is_empty());
        for (ix, line) in lines.enumerate() {
            if ix > 0 {
                commands.push(EditorCommand::SplitBlock);
            }
            if !line.is_empty() {
                commands.push(EditorCommand::InsertText(line.to_string()));
            }
        }
        if !commands.is_empty() {
            self.apply_all(commands, cx);
        }
    }
}
