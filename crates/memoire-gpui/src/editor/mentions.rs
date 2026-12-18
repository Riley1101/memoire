//! Codex names in the writing: each name or alias of an entry in the
//! binder's codex (and the shared one) gets a light wash and an underline,
//! as the web app's `deco-mention` does, when "Highlight codex names" is on.
//! ⌘-click (Ctrl elsewhere) on one opens its entry.
//!
//! The matching is `memoire_core::codex::Matcher`'s: whole words, each
//! entry's own case mode, the longest name winning where two overlap. A
//! mention isn't in the document; it is worked out from each block's text
//! and kept until that text changes.

use std::ops::Range;

use editor_core::{Block, BlockKind};
use gpui::{Bounds, Hsla, Pixels, TextLayout, Window, fill, point, px, size};
use memoire_core::codex::{Entity, Matcher};

use super::{EditorView, range_rects, text};

/// The entries a writing can mention, and what finds them.
pub(super) struct Codex {
    entities: Vec<Entity>,
    matcher: Matcher,
}

impl Codex {
    pub(super) fn new(entities: Vec<Entity>) -> Self {
        let matcher = Matcher::new(&entities);
        Self { entities, matcher }
    }
}

/// A block's mentions: the text they were found in, and each one's char
/// range in it with the entry's index.
pub(super) type Mentioned = (String, Vec<(Range<usize>, usize)>);

impl EditorView {
    /// The codex entries this writing's names are looked up in.
    pub fn set_codex(&mut self, entities: Vec<Entity>, cx: &mut gpui::Context<Self>) {
        self.codex = Some(std::rc::Rc::new(Codex::new(entities)));
        self.mentioned.borrow_mut().clear();
        cx.notify();
    }

    /// The block's mentions, as char ranges in its engine text with the
    /// entry's index. None in code, which names nothing.
    pub(super) fn mentions_in(&self, block: &Block) -> Vec<(Range<usize>, usize)> {
        let Some(codex) = &self.codex else {
            return Vec::new();
        };
        if matches!(block.kind, BlockKind::CodeBlock { .. }) {
            return Vec::new();
        }
        let text = text::engine_text(block).unwrap_or_default();
        if let Some((seen, found)) = self.mentioned.borrow().get(&block.id)
            && *seen == text
        {
            return found.clone();
        }
        let found: Vec<(Range<usize>, usize)> = codex
            .matcher
            .find(&text)
            .into_iter()
            .map(|hit| {
                let start = text[..hit.start].chars().count();
                let end = start + text[hit.start..hit.end].chars().count();
                (start..end, hit.entity)
            })
            .collect();
        self.mentioned
            .borrow_mut()
            .insert(block.id, (text, found.clone()));
        found
    }

    /// The entry named at `offset` in `block`, if one is.
    pub(super) fn mention_at(&self, block: &Block, offset: usize) -> Option<&Entity> {
        let codex = self.codex.as_ref()?;
        self.mentions_in(block)
            .into_iter()
            .find(|(range, _)| range.start <= offset && offset <= range.end)
            .and_then(|(_, entity)| codex.entities.get(entity))
    }
}

/// A mention drawn under its text: a wash over the letters and a thin
/// line under them, in the text's own colour.
pub(super) fn paint(
    window: &mut Window,
    layout: &TextLayout,
    range: Range<usize>,
    bounds: Bounds<Pixels>,
    font_size: f32,
    color: Hsla,
) {
    let line_height = layout.line_height();
    for rect in range_rects(layout, range, bounds, line_height) {
        // The letters' box, not the whole line: what CSS gives a span.
        let top = rect.center().y - px(font_size * 0.62);
        let letters = Bounds::new(
            point(rect.left(), top),
            size(rect.size.width, px(font_size * 1.24)),
        );
        window.paint_quad(fill(letters, color.opacity(0.08)).corner_radii(px(2.)));
        let line = Bounds::new(
            point(letters.left(), letters.bottom() - px(1.)),
            size(letters.size.width, px(1.)),
        );
        window.paint_quad(fill(line, color.opacity(0.35)));
    }
}
