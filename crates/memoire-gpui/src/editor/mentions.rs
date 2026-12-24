//! Codex names in the writing: each name or alias of an entry in the
//! binder's codex (and the shared one) gets a light wash and an underline,
//! as the web app's `deco-mention` does, when "Highlight codex names" is on.
//! ⌘-click (Ctrl elsewhere) on one opens its entry; resting the pointer on
//! one shows a card about it.
//!
//! The matching is `memoire_core::codex::Matcher`'s: whole words, each
//! entry's own case mode, the longest name winning where two overlap. A
//! mention isn't in the document; it is worked out from each block's text
//! and kept until that text changes.

use std::collections::HashMap;
use std::ops::Range;
use std::time::Duration;

use editor_core::{Block, BlockKind};
use gpui::{
    Anchor, AnyElement, Bounds, Context, Hsla, InteractiveElement, IntoElement, ParentElement,
    Pixels, Point, StatefulInteractiveElement, Styled, Task, TextLayout, Window, anchored,
    deferred, div, fill, point, prelude::*, px, size,
};
use memoire_core::codex::{Entity, Matcher};

use super::{EditorView, figure, range_rects, text};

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

/// A block's mentions: the block as they were found in it, and each one's
/// char range in its text with the entry's index. Comparing the block costs
/// less than building its text again to compare that.
pub(super) type Mentioned = (Block, Vec<(Range<usize>, usize)>);

impl EditorView {
    /// The codex entries this writing's names are looked up in.
    pub fn set_codex(&mut self, entities: Vec<Entity>, cx: &mut gpui::Context<Self>) {
        self.codex = Some(std::rc::Rc::new(Codex::new(entities)));
        self.mentioned.borrow_mut().clear();
        self.named.borrow_mut().take();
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
        if let Some((seen, found)) = self.mentioned.borrow().get(&block.id)
            && seen == block
        {
            return found.clone();
        }
        let text = text::engine_text(block).unwrap_or_default();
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
            .insert(block.id, (block.clone(), found.clone()));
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

/// How long the pointer rests on a name before its card shows.
const HOVER_DELAY: Duration = Duration::from_millis(350);

/// A name under the pointer, and the card about its entry.
pub(super) struct Hover {
    entity: usize,
    /// The name's line as drawn, in window coordinates: the card hangs under it.
    rect: Bounds<Pixels>,
    /// The pointer has rested on the name long enough.
    shown: bool,
    /// The pointer is on the card, which keeps it open.
    on_card: bool,
    _timer: Task<()>,
}

impl Hover {
    pub(super) fn on_card(&self) -> bool {
        self.on_card
    }
}

impl EditorView {
    /// The entries the writing's names are looked up in.
    /// Whether there is a codex with anything in it.
    pub fn has_codex_entries(&self) -> bool {
        self.codex
            .as_ref()
            .is_some_and(|codex| !codex.entities.is_empty())
    }

    pub fn codex_entries(&self) -> Vec<Entity> {
        self.codex
            .as_ref()
            .map_or_else(Vec::new, |codex| codex.entities.clone())
    }

    /// Each entry the writing names, with how often, most named first.
    /// Counted once per revision: the scene panel asks on every frame.
    pub fn named_entries(&self) -> Vec<(Entity, usize)> {
        let Some(codex) = &self.codex else {
            return Vec::new();
        };
        let revision = self.editor.revision();
        if let Some((at, named)) = &*self.named.borrow()
            && *at == revision
        {
            return named.clone();
        }
        let mut counts: HashMap<usize, usize> = HashMap::new();
        for block in self.editor.document().blocks() {
            for (_, entity) in self.mentions_in(block) {
                *counts.entry(entity).or_default() += 1;
            }
        }
        let mut named: Vec<(Entity, usize)> = counts
            .into_iter()
            .filter_map(|(i, n)| Some((codex.entities.get(i)?.clone(), n)))
            .collect();
        named.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.name.cmp(&b.0.name)));
        *self.named.borrow_mut() = Some((revision, named.clone()));
        named
    }

    /// The writing's text as it stands, a paragraph to a block. Kept for the
    /// revision it was taken at.
    pub fn plain_text(&self) -> std::rc::Rc<str> {
        let revision = self.editor.revision();
        if let Some((at, text)) = &*self.plain.borrow()
            && *at == revision
        {
            return text.clone();
        }
        let text: std::rc::Rc<str> = self
            .editor
            .document()
            .blocks()
            .iter()
            .filter_map(text::engine_text)
            .collect::<Vec<_>>()
            .join("\n\n")
            .into();
        *self.plain.borrow_mut() = Some((revision, text.clone()));
        text
    }

    /// The entry named under `at`, and where that line of the name is drawn.
    fn mention_hit(&self, at: Point<Pixels>) -> Option<(usize, Bounds<Pixels>)> {
        self.codex.as_ref()?;
        let position = self.position_at(at, None)?;
        let block = self.block(position.block)?;
        let display = self.display_of(block.id)?;
        let layouts = self.layouts.borrow();
        let Some(figure::Laid::Text(layout)) = layouts.get(&block.id) else {
            return None;
        };
        self.mentions_in(block)
            .into_iter()
            .filter(|(range, _)| range.start <= position.offset && position.offset <= range.end)
            .find_map(|(range, entity)| {
                let bytes = text::char_to_byte(&display.text, display.display_offset(range.start))
                    ..text::char_to_byte(&display.text, display.display_offset(range.end));
                range_rects(layout, bytes, layout.bounds(), layout.line_height())
                    .into_iter()
                    .find(|rect| rect.contains(&at))
                    .map(|rect| (entity, rect))
            })
    }

    /// Follows the pointer over the writing: resting on a codex name shows
    /// its card, leaving it (and the card) puts the card away.
    pub(super) fn hover_mentions(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let on = cx
            .global::<crate::store::Store>()
            .writing_flag("codexHighlight", false);
        let hit = on.then(|| self.mention_hit(at)).flatten();
        match hit {
            Some((entity, rect)) => {
                if self
                    .hover
                    .as_ref()
                    .is_some_and(|h| h.entity == entity && h.rect == rect)
                {
                    return;
                }
                let timer = cx.spawn(async move |view, cx| {
                    cx.background_executor().timer(HOVER_DELAY).await;
                    let _ = view.update(cx, |view, cx| {
                        if let Some(hover) = &mut view.hover {
                            hover.shown = true;
                            cx.notify();
                        }
                    });
                });
                let shown = self
                    .hover
                    .as_ref()
                    .is_some_and(|h| h.shown && h.entity == entity);
                self.hover = Some(Hover {
                    entity,
                    rect,
                    shown,
                    on_card: false,
                    _timer: timer,
                });
                cx.notify();
            }
            None => {
                if self.hover.as_ref().is_some_and(|h| !h.on_card) {
                    self.clear_hover(cx);
                }
            }
        }
    }

    pub(super) fn clear_hover(&mut self, cx: &mut Context<Self>) {
        if self.hover.take().is_some() {
            cx.notify();
        }
    }

    /// The card about the name the pointer rests on: who or what it is, a
    /// line or two from its entry, and the way to the whole of it.
    pub(super) fn render_hover_card(
        &self,
        theme: &crate::theme::Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        use crate::ui::Chrome;
        let hover = self.hover.as_ref().filter(|h| h.shown && !self.selecting)?;
        let entity = self.codex.as_ref()?.entities.get(hover.entity)?;
        let c = theme.colors();
        let field = |key: &str| {
            entity
                .fields
                .iter()
                .find(|f| f.key.trim().eq_ignore_ascii_case(key))
                .map(|f| f.value.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let mut kind = crate::kinds::kind_info(entity.kind).0.to_string();
        if let Some(role) = field("role") {
            kind.push_str(" · ");
            kind.push_str(&role);
        }
        let path = entity.path.clone();
        let card = div()
            .id("codex-card")
            .occlude()
            .flex()
            .flex_col()
            .gap(px(8.))
            .w(px(300.))
            .p(px(14.))
            .rounded(px(12.))
            .glass(theme)
            .font_family(crate::theme::system_ui())
            .text_size(px(13.))
            .line_height(px(19.))
            .text_color(c.foreground)
            .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
                if let Some(hover) = &mut view.hover {
                    hover.on_card = *hovered;
                    if !*hovered {
                        view.clear_hover(cx);
                    }
                }
            }))
            // A click opens its sheet, as a ⌘/Ctrl-click on the name does.
            .cursor_pointer()
            .on_click(cx.listener(move |view, _, _, cx| {
                view.hover = None;
                cx.emit(super::OpenCodexEntry(path.clone()));
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .font_family(crate::theme::SERIF)
                            .text_size(px(16.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(entity.name.clone()),
                    )
                    .child(div().truncate().meta(theme).child(kind)),
            )
            .when(!entity.summary.trim().is_empty(), |card| {
                card.child(
                    div()
                        .line_clamp(3)
                        .text_ellipsis()
                        .font_family(crate::theme::SERIF)
                        .text_size(px(14.))
                        .line_height(px(21.))
                        .text_color(c.reading_foreground)
                        .child(entity.summary.trim().to_string()),
                )
            });
        Some(
            deferred(
                anchored()
                    .attach(hover.rect, Anchor::BottomLeft)
                    .snap_to_window_with_margin(px(8.))
                    // The gap is the card's, so the pointer crosses into it.
                    .child(div().pt(px(4.)).child(card)),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Modifiers, TestAppContext};
    use memoire_core::codex::{EntityKind, MatchMode};

    fn aria() -> Entity {
        Entity {
            path: "Codex/Characters/Aria.md".into(),
            scope: None,
            name: "Aria".into(),
            kind: EntityKind::Character,
            aliases: Vec::new(),
            summary: "The keeper's daughter.".into(),
            fields: Vec::new(),
            relationships: Vec::new(),
            match_mode: MatchMode::CaseSensitive,
            pinned: false,
            notes: String::new(),
        }
    }

    #[gpui::test]
    fn the_names_counted_follow_edits_and_the_codex(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(crate::store::Store::default()));
        let document = editor_core::parse("test.md", "Aria and Aria.\n\nThen Aria.\n");
        let (view, cx) = cx.add_window_view(|_, cx| EditorView::new(document, None, cx));
        let counts = |cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |view, _| {
                let named = view.named_entries();
                // Asked again unchanged, the same answer.
                assert_eq!(view.named_entries().len(), named.len());
                named
                    .into_iter()
                    .map(|(entity, n)| (entity.name, n))
                    .collect::<Vec<_>>()
            })
        };
        assert!(counts(cx).is_empty());
        view.update(cx, |view, cx| view.set_codex(vec![aria()], cx));
        assert_eq!(counts(cx), vec![("Aria".to_string(), 3)]);
        assert_eq!(
            &*view.read_with(cx, |v, _| v.plain_text()),
            "Aria and Aria.\n\nThen Aria."
        );

        // A name typed in a block already counted.
        let first = view.read_with(cx, |v, _| v.editor.document().blocks()[0].id);
        let end = editor_core::Position::new(first, 14);
        view.update(cx, |view, cx| {
            view.apply(
                editor_core::EditorCommand::SetSelection(editor_core::SelectionRange::new(
                    end, end,
                )),
                cx,
            );
            view.apply(editor_core::EditorCommand::InsertText(" Aria".into()), cx);
        });
        assert_eq!(counts(cx), vec![("Aria".to_string(), 4)]);
        assert_eq!(
            &*view.read_with(cx, |v, _| v.plain_text()),
            "Aria and Aria. Aria\n\nThen Aria."
        );

        // A new codex, with nothing else changed.
        let mut bren = aria();
        bren.name = "Then".into();
        bren.path = "Codex/Characters/Then.md".into();
        view.update(cx, |view, cx| view.set_codex(vec![bren], cx));
        assert_eq!(counts(cx), vec![("Then".to_string(), 1)]);
    }

    #[gpui::test]
    fn resting_on_a_name_shows_its_card(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let mut store = crate::store::Store::default();
            store.set_in("writing", "codexHighlight", true.into());
            cx.set_global(store);
        });
        let document = editor_core::parse("test.md", "Then Aria went home.\n");
        let (view, cx) = cx.add_window_view(|_, cx| EditorView::new(document, None, cx));
        view.update(cx, |view, cx| view.set_codex(vec![aria()], cx));
        cx.run_until_parked();

        // The middle of "Aria", and of "home", as drawn.
        let (on_name, off_name) = view.update(cx, |view, _| {
            let block = view.editor.document().blocks()[0].id;
            let layouts = view.layouts.borrow();
            let Some(figure::Laid::Text(layout)) = layouts.get(&block) else {
                panic!("the paragraph wasn't laid out");
            };
            let middle = |index: usize| {
                let at = layout.position_for_index(index).expect("drawn");
                point(at.x + px(2.), at.y + layout.line_height() / 2.)
            };
            (middle("Then A".len()), middle("Then Aria went ho".len()))
        });

        cx.simulate_mouse_move(on_name, None, Modifiers::none());
        view.update(cx, |view, _| {
            let hover = view.hover.as_ref().expect("the name is under the pointer");
            assert_eq!(hover.entity, 0);
            assert!(!hover.shown, "not until the pointer rests");
        });
        cx.executor().advance_clock(HOVER_DELAY * 2);
        cx.run_until_parked();
        view.update(cx, |view, _| {
            assert!(view.hover.as_ref().is_some_and(|h| h.shown))
        });

        cx.simulate_mouse_move(off_name, None, Modifiers::none());
        view.update(cx, |view, _| assert!(view.hover.is_none()));
    }
}
