//! Marks on the writing: the words a margin note is about, underlined, and
//! kept on those words as the writing changes around them.
//!
//! After an edit a mark moves with the text before it and stretches with an
//! edit inside it. When its words leave the block (cut, split off, joined to
//! another) it looks for them in the rest of the writing. If they are nowhere
//! the mark is gone, but remembered: undoing the edit brings it back.

use super::*;
use gpui::TextLayout;

const ATOM: char = '\u{FFFC}';

pub struct MarkHit(pub u64);

impl EventEmitter<MarkHit> for EditorView {}

struct Mark {
    id: u64,
    words: String,
    block: BlockId,
    range: Range<usize>,
    gone: bool,
}

struct Replacement {
    id: u64,
    block: BlockId,
    words: Range<usize>,
    from: usize,
    to: usize,
    insert: String,
}

fn shifted(mark: &Mark, edits: &[Replacement]) -> Option<Range<usize>> {
    let here: Vec<_> = edits.iter().filter(|e| e.block == mark.block).collect();
    let apart = |edit: &&Replacement| edit.to <= mark.range.start || edit.from >= mark.range.end;
    if here.is_empty() || !here.iter().all(apart) {
        return None;
    }
    let mut start = mark.range.start;
    for edit in here.iter().filter(|edit| edit.to <= mark.range.start) {
        start = start + edit.insert.chars().count() - (edit.to - edit.from);
    }
    Some(start..start + mark.range.len())
}

type Laid = Rc<RefCell<HashMap<u64, (TextLayout, Range<usize>, Bounds<Pixels>)>>>;

#[derive(Default)]
pub(super) struct Marks {
    marks: Vec<Mark>,
    texts: HashMap<BlockId, String>,
    next: u64,
    lit: Option<u64>,
    revision: Option<u64>,
    laid: Laid,
}

impl Marks {
    pub(super) fn laid(&self) -> Laid {
        self.laid.clone()
    }

    fn find(&self, id: u64) -> Option<&Mark> {
        self.marks.iter().find(|mark| mark.id == id)
    }
}

fn slice(text: &str, range: &Range<usize>) -> String {
    text.chars().skip(range.start).take(range.len()).collect()
}

fn occurrences(text: &str, words: &str) -> Vec<Range<usize>> {
    if words.is_empty() {
        return Vec::new();
    }
    let len = words.chars().count();
    text.match_indices(words)
        .map(|(byte, _)| {
            let start = text[..byte].chars().count();
            start..start + len
        })
        .collect()
}

fn changed_span(old: &str, new: &str) -> (usize, usize, usize) {
    let (a, b): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suffix = a[prefix..]
        .iter()
        .rev()
        .zip(b[prefix..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    (prefix, a.len() - suffix, b.len() - suffix)
}

fn follow(range: &Range<usize>, old: &str, new: &str) -> Range<usize> {
    let (from, old_end, new_end) = changed_span(old, new);
    let after = |at: usize| at + new_end - old_end;
    let start = if range.start >= old_end {
        after(range.start)
    } else {
        range.start.min(from)
    };
    let end = if range.end <= from {
        range.end
    } else if range.end >= old_end {
        after(range.end)
    } else {
        new_end
    };
    start..end.max(start)
}

impl EditorView {
    fn marked_texts(&self) -> Vec<(BlockId, String)> {
        text_block_refs(self.editor.document())
            .into_iter()
            .map(|block| (block.id, text::engine_text(block).unwrap_or_default()))
            .collect()
    }

    fn marked_text(&self, id: BlockId) -> Option<String> {
        let block = self.block(id).filter(|block| block.kind.holds_text())?;
        Some(text::engine_text(block).unwrap_or_default())
    }

    fn put_mark(&mut self, words: String, block: BlockId, range: Range<usize>) -> u64 {
        self.follow_marks();
        self.marks.next += 1;
        let id = self.marks.next;
        self.marks.texts.insert(block, self.engine_text(block));
        self.marks.marks.push(Mark {
            id,
            words,
            block,
            range,
            gone: false,
        });
        id
    }

    pub fn mark_after(&mut self, words: &str, from: Position, untaken: bool) -> Option<u64> {
        let texts = self.marked_texts();
        let from_rank = texts
            .iter()
            .position(|(id, _)| *id == from.block)
            .unwrap_or(0);
        let places: Vec<_> = texts
            .iter()
            .enumerate()
            .flat_map(|(rank, (block, text))| {
                occurrences(text, words)
                    .into_iter()
                    .map(move |range| (rank, *block, range))
            })
            .filter(|(_, block, range)| {
                !untaken
                    || !self
                        .marks
                        .marks
                        .iter()
                        .any(|m| m.block == *block && m.range == *range && !m.gone)
            })
            .collect();
        let (_, block, range) = places
            .iter()
            .find(|(rank, _, range)| (*rank, range.start) >= (from_rank, from.offset))
            .or_else(|| places.first())?
            .clone();
        Some(self.put_mark(words.to_string(), block, range))
    }

    pub fn mark_near(&mut self, words: &str, rank: usize, offset: usize) -> Option<u64> {
        let texts = self.marked_texts();
        if words.is_empty() {
            let (block, _) = texts.get(rank).or(texts.last())?;
            return Some(self.put_mark(String::new(), *block, 0..0));
        }
        let (_, block, range) = texts
            .iter()
            .enumerate()
            .flat_map(|(at, (block, text))| {
                occurrences(text, words)
                    .into_iter()
                    .map(move |range| (at, *block, range))
            })
            .min_by_key(|(at, _, range)| (at.abs_diff(rank), range.start.abs_diff(offset)))?;
        Some(self.put_mark(words.to_string(), block, range))
    }

    pub fn mark_lost(&mut self, words: &str) -> Option<u64> {
        let block = *text_blocks(self.editor.document()).first()?;
        let id = self.put_mark(words.to_string(), block, 0..0);
        if let Some(mark) = self.marks.marks.iter_mut().find(|mark| mark.id == id) {
            mark.gone = true;
        }
        Some(id)
    }

    pub fn lost_words(&self, id: u64) -> Option<String> {
        let mark = self.marks.find(id).filter(|mark| mark.gone)?;
        Some(mark.words.clone())
    }

    pub fn mark_block(&mut self, block: BlockId) -> Option<u64> {
        self.block(block)?;
        Some(self.put_mark(String::new(), block, 0..0))
    }

    pub fn unmark(&mut self, id: u64) {
        self.marks.marks.retain(|mark| mark.id != id);
        if self.marks.lit == Some(id) {
            self.marks.lit = None;
        }
    }

    pub fn light_mark(&mut self, id: Option<u64>, cx: &mut Context<Self>) {
        if self.marks.lit != id {
            self.marks.lit = id;
            cx.notify();
        }
    }

    pub fn mark_words(&self, id: u64) -> Option<String> {
        let mark = self.marks.find(id).filter(|mark| !mark.gone)?;
        Some(slice(&self.engine_text(mark.block), &mark.range))
    }

    pub fn mark_place(&self, id: u64) -> Option<(usize, usize)> {
        let mark = self.marks.find(id).filter(|mark| !mark.gone)?;
        let rank = text_blocks(self.editor.document())
            .iter()
            .position(|block| *block == mark.block)?;
        Some((rank, mark.range.start))
    }

    pub fn marks_in_order(&self) -> Vec<u64> {
        if self.marks.marks.is_empty() {
            return Vec::new();
        }
        let rank: HashMap<BlockId, usize> = text_blocks(self.editor.document())
            .into_iter()
            .enumerate()
            .map(|(rank, block)| (block, rank))
            .collect();
        let mut placed: Vec<_> = self
            .marks
            .marks
            .iter()
            .filter(|mark| !mark.gone)
            .filter_map(|mark| Some((*rank.get(&mark.block)?, mark.range.start, mark.id)))
            .collect();
        placed.sort_unstable();
        placed.into_iter().map(|(.., id)| id).collect()
    }

    pub fn mark_bounds(&self, id: u64) -> Option<Bounds<Pixels>> {
        let laid = self.marks.laid.borrow();
        let (layout, range, bounds) = laid.get(&id)?;
        let line = layout.line_height();
        range_rects(layout, range.clone(), *bounds, line)
            .into_iter()
            .reduce(|a, b| a.union(&b))
    }

    pub fn reveal_mark(&mut self, id: u64, cx: &mut Context<Self>) {
        let view = self.list.viewport_bounds();
        let shown = self
            .mark_bounds(id)
            .is_some_and(|at| at.top() >= view.top() && at.bottom() <= view.bottom() - px(120.));
        if shown {
            return;
        }
        if let Some(item) = self
            .marks
            .find(id)
            .filter(|mark| !mark.gone)
            .and_then(|mark| self.item_of(mark.block))
        {
            self.list.scroll_to(ListOffset {
                item_ix: item,
                offset_in_item: px(-80.),
            });
            self.reveal_caret = false;
            cx.notify();
        }
    }

    pub fn replace_marks(&mut self, fixes: &[(u64, String)], cx: &mut Context<Self>) -> Vec<u64> {
        self.commit_composition(cx);
        let mut edits: Vec<Replacement> = fixes
            .iter()
            .filter_map(|(id, with)| self.replacement(*id, with))
            .collect();
        edits.sort_by_key(|edit| (edit.block, edit.words.start));
        edits.dedup_by(|next, kept| next.block == kept.block && next.words.start < kept.words.end);
        if edits.is_empty() {
            return Vec::new();
        }
        let done: Vec<u64> = edits.iter().map(|edit| edit.id).collect();
        let kept: Vec<(u64, BlockId, Range<usize>)> = self
            .marks
            .marks
            .iter()
            .filter(|mark| !mark.gone && !done.contains(&mark.id))
            .filter_map(|mark| Some((mark.id, mark.block, shifted(mark, &edits)?)))
            .collect();
        let commands = edits
            .iter()
            .rev()
            .flat_map(|edit| {
                [
                    select(edit.block, edit.from, edit.to),
                    if edit.insert.is_empty() {
                        EditorCommand::Delete(Direction::Forward)
                    } else {
                        EditorCommand::InsertText(edit.insert.clone())
                    },
                ]
            })
            .collect();
        self.apply_all(commands, cx);
        for id in &done {
            self.unmark(*id);
        }
        for (id, block, range) in kept {
            if let Some(mark) = self.marks.marks.iter_mut().find(|mark| mark.id == id) {
                mark.block = block;
                mark.range = range;
                mark.gone = false;
            }
        }
        done
    }

    fn replacement(&self, id: u64, with: &str) -> Option<Replacement> {
        let mark = self.marks.find(id).filter(|mark| !mark.gone)?;
        let words = slice(&self.engine_text(mark.block), &mark.range);
        if words != mark.words || words == with {
            return None;
        }
        let (from, old_end, new_end) = changed_span(&words, with);
        if slice(&words, &(from..old_end)).contains(ATOM) {
            return None;
        }
        let start = mark.range.start;
        Some(Replacement {
            id,
            block: mark.block,
            words: mark.range.clone(),
            from: start + from,
            to: start + old_end,
            insert: slice(with, &(from..new_end)),
        })
    }

    pub(super) fn follow_marks(&mut self) {
        let revision = self.editor.revision();
        if self.marks.revision == Some(revision) {
            return;
        }
        self.marks.revision = Some(revision);
        if self.marks.marks.is_empty() {
            self.marks.texts.clear();
            return;
        }
        let mut marks = std::mem::take(&mut self.marks.marks);
        let before = std::mem::take(&mut self.marks.texts);
        let mut now: HashMap<BlockId, String> = HashMap::new();
        for mark in &marks {
            if !now.contains_key(&mark.block)
                && let Some(text) = self.marked_text(mark.block)
            {
                now.insert(mark.block, text);
            }
        }
        let mut everywhere: Option<Vec<(BlockId, String)>> = None;
        for mark in &mut marks {
            let here = now.get(&mark.block);
            if mark.words.is_empty() {
                if here.is_none()
                    && let Some(first) = text_blocks(self.editor.document()).first()
                {
                    mark.block = *first;
                }
                continue;
            }
            if let (Some(old), Some(new), false) = (before.get(&mark.block), here, mark.gone) {
                if old == new {
                    continue;
                }
                let moved = follow(&mark.range, old, new);
                if slice(new, &moved).trim().chars().count() * 2 >= mark.words.chars().count() {
                    mark.range = moved;
                    continue;
                }
            }
            let found = everywhere
                .get_or_insert_with(|| self.marked_texts())
                .iter()
                .find_map(|(block, text)| Some((*block, occurrences(text, &mark.words).pop()?)));
            mark.gone = found.is_none();
            if let Some((block, range)) = found {
                mark.block = block;
                mark.range = range;
            }
        }
        let texts = marks
            .iter()
            .filter_map(|mark| {
                let text = now.get(&mark.block).cloned().or_else(|| {
                    let (_, text) = everywhere
                        .as_ref()?
                        .iter()
                        .find(|(block, _)| *block == mark.block)?;
                    Some(text.clone())
                })?;
                Some((mark.block, text))
            })
            .collect();
        self.marks.texts = texts;
        self.marks.marks = marks;
    }

    pub(super) fn marks_in(
        &self,
        block: BlockId,
    ) -> impl Iterator<Item = (u64, Range<usize>, bool)> + '_ {
        self.marks
            .marks
            .iter()
            .filter(move |mark| mark.block == block && !mark.gone && !self.focus_mode)
            .map(|mark| (mark.id, mark.range.clone(), self.marks.lit == Some(mark.id)))
    }

    pub(super) fn hit_mark(&self, cx: &mut Context<Self>) {
        let selection = self.editor.selection();
        if !selection.is_collapsed() {
            return;
        }
        let at = selection.head;
        let hit = self
            .marks_in(at.block)
            .filter(|(_, range, _)| range.contains(&at.offset))
            .min_by_key(|(_, range, _)| range.len());
        if let Some((id, ..)) = hit {
            cx.emit(MarkHit(id));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    fn open(text: &str, cx: &mut TestAppContext) -> Entity<EditorView> {
        let document = editor_core::parse("a", text);
        cx.new(|cx| EditorView::new(document, None, cx))
    }

    fn type_at(
        view: &mut EditorView,
        block: BlockId,
        at: Range<usize>,
        text: &str,
        cx: &mut Context<EditorView>,
    ) {
        let edit = if text.is_empty() {
            EditorCommand::Delete(Direction::Forward)
        } else {
            EditorCommand::InsertText(text.into())
        };
        view.apply_all(vec![select(block, at.start, at.end), edit], cx);
    }

    #[test]
    fn a_range_follows_the_text_around_it() {
        let old = "one two three";
        assert_eq!(follow(&(4..7), old, "oh one two three"), 7..10);
        assert_eq!(follow(&(4..7), old, "one two three four"), 4..7);
        assert_eq!(follow(&(4..7), old, "one twenty three"), 4..10);
        assert_eq!(follow(&(4..7), old, "one three"), 4..5);
        assert_eq!(follow(&(0..3), old, "Xone two three"), 1..4);
    }

    #[gpui::test]
    fn marks_stay_on_their_words_through_edits(cx: &mut TestAppContext) {
        let view = open("Their was a map.\n\nNobody read it.", cx);
        view.update(cx, |view, cx| {
            let blocks = text_blocks(view.editor.document());
            let id = view
                .mark_after("a map", Position::new(blocks[0], 0), false)
                .unwrap();
            type_at(view, blocks[0], 0..5, "Once there", cx);
            assert_eq!(view.mark_words(id).as_deref(), Some("a map"));
            type_at(view, blocks[0], 17..17, "torn ", cx);
            assert_eq!(view.mark_words(id).as_deref(), Some("a torn map"));
            view.collapse_to(Position::new(blocks[0], 15), cx);
            view.apply(EditorCommand::SplitBlock, cx);
            assert!(
                view.mark_words(id).is_some_and(|w| !w.is_empty()) || view.mark_place(id).is_none()
            );
        });
    }

    #[gpui::test]
    fn a_split_carries_the_mark_and_undo_brings_back_a_lost_one(cx: &mut TestAppContext) {
        let view = open("One here. Two there.", cx);
        view.update(cx, |view, cx| {
            let block = text_blocks(view.editor.document())[0];
            let id = view
                .mark_after("Two there.", Position::new(block, 0), false)
                .unwrap();
            view.collapse_to(Position::new(block, 10), cx);
            view.apply(EditorCommand::SplitBlock, cx);
            assert_eq!(view.mark_place(id), Some((1, 0)));
            let second = text_blocks(view.editor.document())[1];
            type_at(view, second, 0..10, "", cx);
            assert_eq!(view.mark_place(id), None);
            view.step_history(false, cx);
            assert_eq!(view.mark_words(id).as_deref(), Some("Two there."));
        });
    }

    #[gpui::test]
    fn a_fix_is_one_undo_step_and_keeps_formatting(cx: &mut TestAppContext) {
        let view = open("*Their* was a map. Their was a bell.", cx);
        view.update(cx, |view, cx| {
            let block = text_blocks(view.editor.document())[0];
            let start = Position::new(block, 0);
            let first = view.mark_after("Their was", start, true).unwrap();
            let second = view.mark_after("Their was", start, true).unwrap();
            assert_eq!(view.mark_place(second), Some((0, 17)));
            type_at(view, block, 35..35, "!", cx);
            assert!(view.replace_marks(&[(first, "There was".into())], cx) == [first]);
            assert_eq!(view.mark_words(second).as_deref(), Some("Their was"));
            let fixed = view.file_text();
            assert!(fixed.starts_with("_There_ was a map."), "{fixed}");
            view.step_history(false, cx);
            let text = view.file_text();
            assert!(
                text[1..].starts_with("Their")
                    && text.contains(" was a map.")
                    && text.contains('!'),
                "{text}"
            );
        });
    }

    #[gpui::test]
    fn a_fix_whose_words_changed_is_refused(cx: &mut TestAppContext) {
        let view = open("Their was a map.", cx);
        view.update(cx, |view, cx| {
            let block = text_blocks(view.editor.document())[0];
            let id = view
                .mark_after("Their was a map", Position::new(block, 0), false)
                .unwrap();
            type_at(view, block, 12..15, "bell", cx);
            assert!(
                view.replace_marks(&[(id, "There was a map".into())], cx)
                    .is_empty()
            );
            assert_eq!(view.mark_words(id).as_deref(), Some("Their was a bell"));
        });
    }

    #[gpui::test]
    fn a_saved_mark_is_found_nearest_to_where_it_was(cx: &mut TestAppContext) {
        let view = open("The bell.\n\nQuiet.\n\nThe bell.", cx);
        view.update(cx, |view, _| {
            let id = view.mark_near("The bell.", 3, 0).unwrap();
            assert_eq!(view.mark_place(id), Some((2, 0)));
            assert!(view.mark_near("The gong.", 0, 0).is_none());
            let loose = view.mark_near("", 1, 0).unwrap();
            assert_eq!(view.mark_place(loose), Some((1, 0)));
        });
    }

    #[gpui::test]
    fn several_fixes_are_one_undo_step_and_leave_other_marks_alone(cx: &mut TestAppContext) {
        let text = "Their was a map. Teh bell. Their was a rope.";
        let view = open(text, cx);
        view.update(cx, |view, cx| {
            let start = Position::new(text_blocks(view.editor.document())[0], 0);
            let first = view.mark_after("Their was", start, true).unwrap();
            let bell = view.mark_after("bell", start, false).unwrap();
            let teh = view.mark_after("Teh", start, false).unwrap();
            let second = view.mark_after("Their was", start, true).unwrap();
            let fixes = [
                (second, "There was".to_string()),
                (first, "It was".to_string()),
                (teh, "The".to_string()),
            ];
            assert_eq!(view.replace_marks(&fixes, cx).len(), 3);
            assert_eq!(
                &*view.plain_text(),
                "It was a map. The bell. There was a rope."
            );
            assert_eq!(view.mark_words(bell).as_deref(), Some("bell"));
            view.step_history(false, cx);
            assert_eq!(&*view.plain_text(), text);
        });
    }
}
