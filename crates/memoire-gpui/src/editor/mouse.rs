//! The pointer: placing the caret, dragging a selection (scrolling at the
//! edges), and the right-click menu's spelling.

use super::*;

impl EditorView {
    pub(crate) fn mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hover = None;
        self.link = None;
        self.spelling = None;
        window.focus(&self.focus, cx);
        self.commit_composition(cx);
        self.goal_x = None;
        self.alt = None;
        let Some(at) = self.position_at(event.position, None) else {
            return;
        };
        let on_picture = matches!(
            self.layouts.borrow().get(&at.block),
            Some(figure::Laid::Figure(bounds)) if bounds.contains(&event.position)
        );
        if on_picture && !event.modifiers.shift {
            self.select(Position::new(at.block, 0), Position::new(at.block, 1), cx);
            if event.click_count == 2 {
                let block = at.block;
                cx.defer_in(window, move |view, window, cx| {
                    view.edit_description(block, window, cx);
                });
            }
            return;
        }
        if event.modifiers.secondary(cx)
            && let Some(link) = self
                .block(at.block)
                .and_then(|b| links::link_at(b, at.offset))
        {
            Self::open_link(&link.href, cx);
            return;
        }
        if event.modifiers.secondary(cx)
            && cx
                .global::<crate::store::Store>()
                .writing_flag("codexHighlight", false)
            && let Some(path) = self
                .block(at.block)
                .and_then(|b| self.mention_at(b, at.offset))
                .map(|entity| entity.path.clone())
        {
            cx.emit(OpenCodexEntry(path));
            return;
        }
        if event.click_count == 2 {
            let word = text::word_at(&self.engine_text(at.block), at.offset);
            self.select(
                Position::new(at.block, word.start),
                Position::new(at.block, word.end),
                cx,
            );
        } else if event.click_count >= 3 {
            let len = self.engine_text(at.block).chars().count();
            self.select(Position::new(at.block, 0), Position::new(at.block, len), cx);
        } else if event.modifiers.shift {
            let anchor = self.editor.selection().anchor;
            self.select(anchor, at, cx);
        } else {
            self.collapse_to(at, cx);
        }
        self.selecting = true;
        if self.focus_mode {
            self.reveal_caret = false;
        }
    }

    pub(super) fn tick(&mut self, list: BlockId, item: usize, cx: &mut Context<Self>) {
        self.commit_composition(cx);
        self.apply(EditorCommand::ToggleTaskAt { list, item }, cx);
        self.reveal_caret = false;
    }

    pub(super) fn mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.resize.is_some() {
            return self.resize_move(event, cx);
        }
        if !self.selecting || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        self.drag_point = Some(event.position);
        self.extend_drag(cx);
        if self.autoscroll.is_none() && self.edge_overshoot() != 0. {
            self.autoscroll = Some(cx.spawn(async move |editor, cx| {
                loop {
                    cx.background_executor().timer(AUTOSCROLL_TICK).await;
                    let going = editor.update(cx, EditorView::autoscroll_step);
                    if !matches!(going, Ok(true)) {
                        break;
                    }
                }
            }));
        }
    }

    pub(super) fn edge_overshoot(&self) -> f32 {
        let Some(at) = self.drag_point else { return 0. };
        let view = self.list.viewport_bounds();
        let (top, bottom) = (
            view.top() + AUTOSCROLL_EDGE,
            view.bottom() - AUTOSCROLL_EDGE,
        );
        if at.y > bottom {
            f32::from(at.y - bottom)
        } else if at.y < top {
            f32::from(at.y - top)
        } else {
            0.
        }
    }

    pub(super) fn autoscroll_step(&mut self, cx: &mut Context<Self>) -> bool {
        let overshoot = self.edge_overshoot();
        if !self.selecting || overshoot == 0. {
            self.autoscroll = None;
            return false;
        }
        let step = (overshoot.abs() * 0.4).clamp(2., 48.);
        self.list.scroll_by(px(step.copysign(overshoot)));
        self.extend_drag(cx);
        cx.notify();
        true
    }

    pub(super) fn extend_drag(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.drag_point else { return };
        let view = self.list.viewport_bounds();
        let at = point(
            at.x,
            at.y.clamp(view.top() + px(1.), view.bottom() - px(1.)),
        );
        if let Some(at) = self.position_at(at, None) {
            let anchor = self.editor.selection().anchor;
            if at != self.editor.selection().head {
                self.select(anchor, at, cx);
                self.reveal_caret = false;
            }
        }
    }

    pub(crate) fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.finish_resize(cx);
        if self.selecting {
            self.selecting = false;
            self.drag_point = None;
            self.autoscroll = None;
            self.hit_mark(cx);
            cx.notify();
        }
    }

    pub(crate) fn right_click(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.link = None;
        self.spelling = None;
        window.focus(&self.focus, cx);
        self.commit_composition(cx);
        let Some(checker) = crate::spell::checker(cx) else {
            return;
        };
        let Some(at) = self.position_at(event.position, None) else {
            return;
        };
        let Some(block) = self.block(at.block).cloned() else {
            return;
        };
        let Some(range) = self
            .misspelled_in(&block, &checker)
            .into_iter()
            .find(|word| word.start <= at.offset && at.offset <= word.end)
        else {
            return;
        };
        let word: String = self
            .engine_text(at.block)
            .chars()
            .skip(range.start)
            .take(range.len())
            .collect();
        self.spelling = Some(Spelling {
            block: at.block,
            range: range.clone(),
            suggestions: checker.suggest(&word),
            word,
        });
        self.select(
            Position::new(at.block, range.start),
            Position::new(at.block, range.end),
            cx,
        );
        cx.stop_propagation();
    }

    pub(super) fn misspelled_in(
        &self,
        block: &Block,
        checker: &crate::spell::Checker,
    ) -> Vec<Range<usize>> {
        let text = text::engine_text(block).unwrap_or_default();
        if let Some((version, seen, found)) = self.spelled.borrow().get(&block.id)
            && *version == checker.version
            && *seen == text
        {
            return found.clone();
        }
        let found = checker.misspelled(&text, &text::unchecked(block));
        self.spelled
            .borrow_mut()
            .insert(block.id, (checker.version, text, found.clone()));
        found
    }

    pub(super) fn correct_spelling(&mut self, with: String, cx: &mut Context<Self>) {
        if self.spelling.take().is_some() {
            self.apply(EditorCommand::InsertText(with), cx);
        }
    }

    pub(super) fn learn_spelling(&mut self, cx: &mut Context<Self>) {
        if let Some(spelling) = self.spelling.take() {
            crate::spell::add_word(&spelling.word, cx);
            let end = Position::new(spelling.block, spelling.range.end);
            self.collapse_to(end, cx);
        }
    }
}
