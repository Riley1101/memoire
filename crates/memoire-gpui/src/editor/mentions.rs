//! Codex names in the writing: each name or alias of an entry in the
//! binder's codex (and the shared one) gets a light wash and an underline,
//! when "Highlight codex names" is on.
//! ⌘-click (Ctrl elsewhere) on one opens its entry; resting the pointer on
//! one shows a card about it.
//!
//! The matching is `memoire_core::codex::Matcher`'s: whole words, each
//! entry's own case mode, the longest name winning where two overlap. A
//! mention isn't in the document; it is worked out from each block's text
//! and kept until that text changes.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use editor_core::{Block, BlockId, BlockKind};
use gpui::{
    Anchor, AnyElement, Bounds, Context, Hsla, InteractiveElement, IntoElement, ParentElement,
    Pixels, Point, StatefulInteractiveElement, Styled, Task, Window, anchored, deferred, div, fill,
    point, prelude::*, px, size,
};
use memoire_core::codex::{self, Entity, Matcher, SnippetPart};

use super::{EditorView, Placed, figure, range_rects, text, text_block_refs};

pub(super) struct Codex {
    pub(super) entities: Vec<Entity>,
    matcher: Matcher,
}

impl Codex {
    pub(super) fn new(entities: Vec<Entity>) -> Self {
        let matcher = Matcher::new(&entities);
        Self { entities, matcher }
    }
}

pub struct Mention {
    pub block: BlockId,
    pub end: usize,
    pub excerpt: Vec<SnippetPart>,
}

pub(super) type Mentioned = (Block, Vec<(Range<usize>, usize)>);

impl EditorView {
    pub fn set_codex(&mut self, entities: Vec<Entity>, cx: &mut gpui::Context<Self>) {
        self.codex = Some(Rc::new(Codex::new(entities)));
        self.mentioned.borrow_mut().clear();
        self.named.borrow_mut().take();
        cx.notify();
    }

    pub fn share_codex(&mut self, with: &Self, cx: &mut gpui::Context<Self>) {
        let same = match (&self.codex, &with.codex) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.codex.clone_from(&with.codex);
            self.mentioned.borrow_mut().clear();
            self.named.borrow_mut().take();
            cx.notify();
        }
    }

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

    pub(super) fn mention_at(&self, block: &Block, offset: usize) -> Option<&Entity> {
        let codex = self.codex.as_ref()?;
        self.mentions_in(block)
            .into_iter()
            .find(|(range, _)| range.start <= offset && offset <= range.end)
            .and_then(|(_, entity)| codex.entities.get(entity))
    }
}

pub(super) fn paint(
    window: &mut Window,
    layout: &Placed,
    range: Range<usize>,
    bounds: Bounds<Pixels>,
    font_size: f32,
    color: Hsla,
) {
    let line_height = layout.line_height();
    for rect in range_rects(layout, range, bounds, line_height) {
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

const HOVER_DELAY: Duration = Duration::from_millis(350);

pub(super) struct Hover {
    entity: usize,
    rect: Bounds<Pixels>,
    shown: bool,
    on_card: bool,
    _timer: Task<()>,
}

impl Hover {
    pub(super) fn on_card(&self) -> bool {
        self.on_card
    }
}

impl EditorView {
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

    pub fn entry(&self, path: &str) -> Option<&Entity> {
        self.codex
            .as_ref()?
            .entities
            .iter()
            .find(|entity| entity.path == path)
    }

    pub fn mentions_of(&self, path: &str) -> Vec<Mention> {
        let Some(target) = self
            .codex
            .as_ref()
            .and_then(|codex| codex.entities.iter().position(|e| e.path == path))
        else {
            return Vec::new();
        };
        let mut mentions = Vec::new();
        for block in text_block_refs(self.editor.document()) {
            let mut here = self.mentions_in(block);
            here.retain(|(_, entity)| *entity == target);
            if here.is_empty() {
                continue;
            }
            let text = text::engine_text(block).unwrap_or_default();
            mentions.extend(here.into_iter().map(|(range, _)| {
                let bytes =
                    text::char_to_byte(&text, range.start)..text::char_to_byte(&text, range.end);
                Mention {
                    block: block.id,
                    end: range.end,
                    excerpt: codex::excerpt(&text, bytes),
                }
            }));
        }
        mentions
    }

    pub fn paragraphs(&self) -> Vec<BlockId> {
        text_block_refs(self.editor.document())
            .into_iter()
            .flat_map(|block| {
                let text = text::engine_text(block).unwrap_or_default();
                let count = text.split("\n\n").filter(|p| !p.trim().is_empty()).count();
                std::iter::repeat_n(block.id, count)
            })
            .collect()
    }

    pub fn named_entries(&self) -> Rc<[(Entity, usize)]> {
        let Some(codex) = &self.codex else {
            return Rc::default();
        };
        let revision = self.editor.revision();
        if let Some((at, named)) = &*self.named.borrow()
            && *at == revision
        {
            return named.clone();
        }
        let mut counts: HashMap<usize, usize> = HashMap::new();
        for block in text_block_refs(self.editor.document()) {
            for (_, entity) in self.mentions_in(block) {
                *counts.entry(entity).or_default() += 1;
            }
        }
        let mut named: Vec<(Entity, usize)> = counts
            .into_iter()
            .filter_map(|(i, n)| Some((codex.entities.get(i)?.clone(), n)))
            .collect();
        named.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.name.cmp(&b.0.name)));
        let named: Rc<[(Entity, usize)]> = named.into();
        *self.named.borrow_mut() = Some((revision, named.clone()));
        named
    }

    pub fn plain_text(&self) -> Rc<str> {
        let revision = self.editor.revision();
        if let Some((at, text)) = &*self.plain.borrow()
            && *at == revision
        {
            return text.clone();
        }
        let text: Rc<str> = text_block_refs(self.editor.document())
            .into_iter()
            .filter_map(text::engine_text)
            .collect::<Vec<_>>()
            .join("\n\n")
            .into();
        *self.plain.borrow_mut() = Some((revision, text.clone()));
        text
    }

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

    pub(crate) fn hover_mentions(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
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

    pub(crate) fn pointer_left(&mut self, cx: &mut Context<Self>) {
        if self.hover.as_ref().is_some_and(|h| !h.on_card()) {
            self.clear_hover(cx);
        }
    }

    pub(crate) fn clear_hover(&mut self, cx: &mut Context<Self>) {
        if self.hover.take().is_some() {
            cx.notify();
        }
    }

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
                assert_eq!(view.named_entries().len(), named.len());
                named
                    .iter()
                    .map(|(entity, n)| (entity.name.clone(), *n))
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
            assert!(view.hover.as_ref().is_some_and(|h| h.shown));
        });

        cx.simulate_mouse_move(off_name, None, Modifiers::none());
        view.update(cx, |view, _| assert!(view.hover.is_none()));
    }
}
