//! Moving the caret and the selection: by character, word, line, paragraph
//! and to the ends of the writing.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum By {
    Character,
    Word,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Caret {
    Move,
    Extend,
}

impl EditorView {
    pub(super) fn select(&mut self, anchor: Position, head: Position, cx: &mut Context<Self>) {
        self.apply(
            EditorCommand::SetSelection(SelectionRange::new(anchor, head)),
            cx,
        );
    }

    pub(super) fn collapse_to(&mut self, at: Position, cx: &mut Context<Self>) {
        self.select(at, at, cx);
    }

    pub(super) fn step(&self, at: Position, direction: Direction, by: By) -> Position {
        let (forward, by_word) = (direction == Direction::Forward, by == By::Word);
        let text = self.engine_text(at.block);
        let len = text.chars().count();
        let order = text_blocks(self.editor.document());
        let index = order.iter().position(|id| *id == at.block);
        if forward {
            if at.offset >= len {
                return match index.and_then(|i| order.get(i + 1)) {
                    Some(next) => Position::new(*next, 0),
                    None => at,
                };
            }
            let offset = if by_word {
                text::next_word(&text, at.offset)
            } else {
                text::next_grapheme(&text, at.offset)
            };
            Position::new(at.block, offset)
        } else {
            if at.offset == 0 {
                return match index.filter(|i| *i > 0).map(|i| order[i - 1]) {
                    Some(prev) => Position::new(prev, self.engine_text(prev).chars().count()),
                    None => at,
                };
            }
            let offset = if by_word {
                text::previous_word(&text, at.offset)
            } else {
                text::previous_grapheme(&text, at.offset)
            };
            Position::new(at.block, offset)
        }
    }

    pub(super) fn horizontal(
        &mut self,
        direction: Direction,
        by: By,
        caret: Caret,
        cx: &mut Context<Self>,
    ) {
        let (forward, extend) = (direction == Direction::Forward, caret == Caret::Extend);
        self.goal_x = None;
        let selection = self.editor.selection();
        if !extend && !selection.is_collapsed() {
            let (start, end) = selection.ordered(self.editor.document());
            return self.collapse_to(if forward { end } else { start }, cx);
        }
        let head = self.step(selection.head, direction, by);
        if head == selection.head && !extend {
            cx.emit(Edge { forward, x: None });
        }
        if extend {
            self.select(selection.anchor, head, cx);
        } else {
            self.collapse_to(head, cx);
        }
    }

    pub(super) fn caret_point(&self, at: Position) -> Option<(Point<Pixels>, Pixels)> {
        let layouts = self.layouts.borrow();
        let layout = match layouts.get(&at.block)? {
            figure::Laid::Text(layout) => layout,
            figure::Laid::Figure(bounds) => {
                let x = if at.offset == 0 {
                    bounds.left()
                } else {
                    bounds.right()
                };
                return Some((point(x, bounds.top()), bounds.size.height));
            }
        };
        let display = self.display_of(at.block)?;
        let byte = text::char_to_byte(&display.text, display.display_offset(at.offset));
        let origin = caret_origin(layout, byte).unwrap_or(layout.bounds().origin);
        Some((origin, layout.line_height()))
    }

    pub(super) fn position_at(
        &self,
        at: Point<Pixels>,
        towards: Option<(BlockId, bool)>,
    ) -> Option<Position> {
        let layouts = self.layouts.borrow();
        let order = text_blocks(self.editor.document());
        let laid_out = order
            .iter()
            .enumerate()
            .filter_map(|(i, id)| Some((i, *id, layouts.get(id)?)));
        let candidates = laid_out.clone().map(|(_, id, layout)| (id, layout));
        let (id, layout) = match towards {
            Some((from, down)) => {
                let from_index = order.iter().position(|id| *id == from)?;
                let mut ahead: Vec<_> = laid_out
                    .filter(|(i, _, _)| {
                        if down {
                            *i > from_index
                        } else {
                            *i < from_index
                        }
                    })
                    .map(|(_, id, layout)| (id, layout))
                    .collect();
                if !down {
                    ahead.reverse();
                }
                let across = |l: &figure::Laid| {
                    let b = l.bounds();
                    f32::from((b.left() - at.x).max(at.x - b.right()).max(px(0.)))
                };
                let away = |l: &figure::Laid| {
                    let b = l.bounds();
                    f32::from((b.top() - at.y).max(at.y - b.bottom()).max(px(0.)))
                };
                let nearest = ahead
                    .iter()
                    .filter(|(_, l)| {
                        let b = l.bounds();
                        if down {
                            b.bottom() > at.y
                        } else {
                            b.top() < at.y
                        }
                    })
                    .min_by(|(_, a), (_, b)| {
                        away(a)
                            .total_cmp(&away(b))
                            .then(across(a).total_cmp(&across(b)))
                    });
                *nearest.or(ahead.first())?
            }
            None => candidates.min_by(|(_, a), (_, b)| {
                let distance = |l: &figure::Laid| {
                    let b = l.bounds();
                    if at.y < b.top() {
                        b.top() - at.y
                    } else if at.y > b.bottom() {
                        at.y - b.bottom()
                    } else {
                        px(0.)
                    }
                };
                let across = |l: &figure::Laid| {
                    let b = l.bounds();
                    (b.left() - at.x).max(at.x - b.right()).max(px(0.))
                };
                f32::from(distance(a))
                    .total_cmp(&f32::from(distance(b)))
                    .then(f32::from(across(a)).total_cmp(&f32::from(across(b))))
            })?,
        };
        let layout = match layout {
            figure::Laid::Text(layout) => layout,
            figure::Laid::Figure(bounds) => {
                return Some(Position::new(id, usize::from(at.x > bounds.center().x)));
            }
        };
        let display = self.display_of(id)?;
        let byte = closest_index(layout, at);
        let offset = display.engine_offset(text::byte_to_char(&display.text, byte));
        let len = self.engine_text(id).chars().count();
        Some(Position::new(id, offset.min(len)))
    }

    pub(super) fn vertical(&mut self, direction: Direction, caret: Caret, cx: &mut Context<Self>) {
        let (down, extend) = (direction == Direction::Forward, caret == Caret::Extend);
        let selection = self.editor.selection();
        if !extend && !selection.is_collapsed() {
            let (start, end) = selection.ordered(self.editor.document());
            self.goal_x = None;
            return self.collapse_to(if down { end } else { start }, cx);
        }
        let head = selection.head;
        let Some((caret, line_height)) = self.caret_point(head) else {
            return;
        };
        let x = *self.goal_x.get_or_insert(caret.x);
        let figure = match self.layouts.borrow().get(&head.block) {
            Some(figure::Laid::Figure(bounds)) => Some(*bounds),
            _ => None,
        };
        let target = point(
            x,
            match (figure, down) {
                (Some(b), true) => b.bottom() + px(1.),
                (Some(b), false) => b.top() - px(1.),
                (None, true) => caret.y + line_height * 1.5,
                (None, false) => caret.y - line_height * 0.5,
            },
        );
        let in_block = figure.is_none()
            && self.layouts.borrow().get(&head.block).is_some_and(|l| {
                let b = l.bounds();
                target.y >= b.top() && target.y < b.bottom()
            });
        let next = if in_block {
            self.position_at(target, None)
        } else {
            self.position_at(target, Some((head.block, down)))
        };
        let end = if down {
            self.engine_text(head.block).chars().count()
        } else {
            0
        };
        let edge = Position::new(head.block, end);
        if next.is_none() && !extend && self.step(edge, direction, By::Character) == edge {
            cx.emit(Edge {
                forward: down,
                x: Some(x),
            });
        }
        let next = next.unwrap_or_else(|| {
            let step = self.step(edge, direction, By::Character);
            if step.block != head.block {
                step
            } else if down {
                self.document_end()
            } else {
                self.document_start()
            }
        });
        if extend {
            self.select(selection.anchor, next, cx);
        } else {
            self.collapse_to(next, cx);
        }
        self.goal_x = Some(x);
    }

    pub(super) fn line_edge(&mut self, direction: Direction, caret: Caret, cx: &mut Context<Self>) {
        let (end, extend) = (direction == Direction::Forward, caret == Caret::Extend);
        self.goal_x = None;
        let selection = self.editor.selection();
        let head = selection.head;
        let edge = (|| {
            let (caret, line_height) = self.caret_point(head)?;
            let bounds = self.layouts.borrow().get(&head.block)?.bounds();
            let x = if end {
                bounds.right() + px(1000.)
            } else {
                bounds.left() - px(1000.)
            };
            let mut at = self.position_at(point(x, caret.y + line_height / 2.), None)?;
            at.block = head.block;
            Some(at)
        })()
        .unwrap_or(head);
        if extend {
            self.select(selection.anchor, edge, cx);
        } else {
            self.collapse_to(edge, cx);
        }
    }

    pub(super) fn document_start(&self) -> Position {
        let first = text_blocks(self.editor.document()).first().copied();
        first.map_or(self.editor.selection().head, |id| Position::new(id, 0))
    }

    pub(super) fn document_end(&self) -> Position {
        let last = text_blocks(self.editor.document()).last().copied();
        last.map_or(self.editor.selection().head, |id| {
            Position::new(id, self.engine_text(id).chars().count())
        })
    }

    fn shown_end(&self) -> Position {
        let shown = self.list.fold().and_then(|last| {
            let mut blocks = Vec::new();
            for block in self.editor.document().blocks().iter().take(last) {
                text_blocks_in(block, &mut blocks);
            }
            blocks.last().map(|block| block.id)
        });
        shown.map_or_else(
            || self.document_end(),
            |id| Position::new(id, self.engine_text(id).chars().count()),
        )
    }

    pub fn come_in(&mut self, forward: bool, x: Option<Pixels>, cx: &mut Context<Self>) {
        let edge = if forward {
            self.document_start()
        } else {
            self.shown_end()
        };
        let beside = x
            .zip(self.caret_point(edge))
            .and_then(|(x, (at, line))| self.position_at(point(x, at.y + line * 0.5), None))
            .filter(|at| at.block == edge.block);
        self.collapse_to(beside.unwrap_or(edge), cx);
        self.goal_x = x;
    }

    pub fn deselect(&mut self, cx: &mut Context<Self>) {
        self.commit_composition(cx);
        self.selecting = false;
        self.drag_point = None;
        self.autoscroll = None;
        self.goal_x = None;
        self.hover = None;
        self.link = None;
        self.alt = None;
        self.spelling = None;
        let head = self.editor.selection().head;
        if !self.editor.selection().is_collapsed() {
            self.collapse_to(head, cx);
        }
        self.reveal_caret = false;
        cx.notify();
    }

    pub(super) fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        self.horizontal(Direction::Backward, By::Character, Caret::Move, cx);
    }

    pub(super) fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        self.horizontal(Direction::Forward, By::Character, Caret::Move, cx);
    }

    pub(super) fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.horizontal(Direction::Backward, By::Word, Caret::Move, cx);
    }

    pub(super) fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.horizontal(Direction::Forward, By::Word, Caret::Move, cx);
    }

    pub(super) fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.horizontal(Direction::Backward, By::Character, Caret::Extend, cx);
    }

    pub(super) fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.horizontal(Direction::Forward, By::Character, Caret::Extend, cx);
    }

    pub(super) fn select_word_left(
        &mut self,
        _: &SelectWordLeft,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.horizontal(Direction::Backward, By::Word, Caret::Extend, cx);
    }

    pub(super) fn select_word_right(
        &mut self,
        _: &SelectWordRight,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.horizontal(Direction::Forward, By::Word, Caret::Extend, cx);
    }

    pub(super) fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        if !self.step_menu(false, cx) {
            self.vertical(Direction::Backward, Caret::Move, cx);
        }
    }

    pub(super) fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        if !self.step_menu(true, cx) {
            self.vertical(Direction::Forward, Caret::Move, cx);
        }
    }

    pub(super) fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(Direction::Backward, Caret::Extend, cx);
    }

    pub(super) fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(Direction::Forward, Caret::Extend, cx);
    }

    pub(super) fn line_start(&mut self, _: &LineStart, _: &mut Window, cx: &mut Context<Self>) {
        self.line_edge(Direction::Backward, Caret::Move, cx);
    }

    pub(super) fn line_end(&mut self, _: &LineEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.line_edge(Direction::Forward, Caret::Move, cx);
    }

    pub(super) fn select_line_start(
        &mut self,
        _: &SelectLineStart,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.line_edge(Direction::Backward, Caret::Extend, cx);
    }

    pub(super) fn select_line_end(
        &mut self,
        _: &SelectLineEnd,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.line_edge(Direction::Forward, Caret::Extend, cx);
    }

    pub(super) fn document_start_action(
        &mut self,
        _: &DocumentStart,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.goal_x = None;
        let at = self.document_start();
        self.collapse_to(at, cx);
    }

    pub fn caret_to_end(&mut self, cx: &mut Context<Self>) {
        let at = self.document_end();
        self.collapse_to(at, cx);
        self.reveal_caret = false;
    }

    pub(super) fn document_end_action(
        &mut self,
        _: &DocumentEnd,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.goal_x = None;
        let at = self.document_end();
        self.collapse_to(at, cx);
    }

    pub(super) fn select_document_start(
        &mut self,
        _: &SelectDocumentStart,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.goal_x = None;
        let (anchor, at) = (self.editor.selection().anchor, self.document_start());
        self.select(anchor, at, cx);
    }

    pub(super) fn select_document_end(
        &mut self,
        _: &SelectDocumentEnd,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.goal_x = None;
        let (anchor, at) = (self.editor.selection().anchor, self.document_end());
        self.select(anchor, at, cx);
    }

    pub(super) fn paragraph_up(&mut self, _: &ParagraphUp, _: &mut Window, cx: &mut Context<Self>) {
        self.paragraph(Direction::Backward, Caret::Move, cx);
    }

    pub(super) fn paragraph_down(
        &mut self,
        _: &ParagraphDown,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.paragraph(Direction::Forward, Caret::Move, cx);
    }

    pub(super) fn select_paragraph_up(
        &mut self,
        _: &SelectParagraphUp,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.paragraph(Direction::Backward, Caret::Extend, cx);
    }

    pub(super) fn select_paragraph_down(
        &mut self,
        _: &SelectParagraphDown,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.paragraph(Direction::Forward, Caret::Extend, cx);
    }

    pub(super) fn paragraph(&mut self, direction: Direction, caret: Caret, cx: &mut Context<Self>) {
        let (down, extend) = (direction == Direction::Forward, caret == Caret::Extend);
        self.goal_x = None;
        let selection = self.editor.selection();
        let head = selection.head;
        let blocks = text_blocks(self.editor.document());
        let Some(ix) = blocks.iter().position(|id| *id == head.block) else {
            return;
        };
        let at = if down {
            match blocks.get(ix + 1) {
                Some(next) => Position::new(*next, 0),
                None => self.document_end(),
            }
        } else if head.offset > 0 || ix == 0 {
            Position::new(head.block, 0)
        } else {
            Position::new(blocks[ix - 1], 0)
        };
        if extend {
            self.select(selection.anchor, at, cx);
        } else {
            self.collapse_to(at, cx);
        }
    }

    pub(super) fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        let (start, end) = (self.document_start(), self.document_end());
        self.select(start, end, cx);
    }
}
