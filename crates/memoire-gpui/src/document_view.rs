//! Draws an `editor-core` [`Document`], read-only.
//!
//! Each block becomes one element, and a block's flat inline runs become one
//! `StyledText` with a highlight per marked run. That mirrors the engine's
//! model: marks belong to runs of characters, not to a tree.

use editor_core::{Block, BlockKind, Document, Inline, InlineContent, MarkSet};
use gpui::{
    AnyElement, Context, FontStyle, FontWeight, HighlightStyle, IntoElement, Render, SharedString,
    StrikethroughStyle, StyledText, Window, div, prelude::*, px, rgb,
};
use std::ops::Range;

/// Loaded from the binary in `main::load_fonts`.
const WRITING_FONT: &str = "Source Serif 4";

pub struct DocumentView {
    document: Document,
}

impl DocumentView {
    pub fn new(document: Document) -> Self {
        Self { document }
    }
}

impl Render for DocumentView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("document")
            .size_full()
            .overflow_y_scroll()
            .bg(rgb(0xfbf8f3))
            .text_color(rgb(0x2b2622))
            .font_family(WRITING_FONT)
            .child(
                div()
                    .mx_auto()
                    .max_w(px(680.))
                    .py(px(64.))
                    .px(px(24.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .text_size(px(18.))
                    .line_height(px(29.))
                    .children(self.document.blocks().iter().map(render_block)),
            )
    }
}

fn render_block(block: &Block) -> AnyElement {
    match &block.kind {
        BlockKind::Paragraph { content } => div().child(inline_text(content)).into_any_element(),
        BlockKind::Heading { level, content } => {
            let size = match level {
                1 => 32.,
                2 => 26.,
                3 => 22.,
                _ => 19.,
            };
            div()
                .pt(px(12.))
                .text_size(px(size))
                .line_height(px(size * 1.3))
                .font_weight(FontWeight::SEMIBOLD)
                .child(inline_text(content))
                .into_any_element()
        }
        BlockKind::CodeBlock { code, .. } => div()
            .p(px(12.))
            .rounded(px(8.))
            .bg(rgb(0xefe9e1))
            .text_size(px(14.))
            .line_height(px(21.))
            .child(SharedString::from(code.clone()))
            .into_any_element(),
        BlockKind::Quote { blocks } => div()
            .pl(px(16.))
            .border_l_2()
            .border_color(rgb(0xc9b8a3))
            .text_color(rgb(0x6b5f55))
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(blocks.iter().map(render_block))
            .into_any_element(),
        BlockKind::List {
            ordered,
            start,
            items,
            ..
        } => {
            let first = start.unwrap_or(1);
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .children(items.iter().enumerate().map(|(index, item)| {
                    let marker = if *ordered {
                        format!("{}.", first + index as u64)
                    } else {
                        "•".to_string()
                    };
                    div()
                        .flex()
                        .gap(px(10.))
                        .child(div().w(px(22.)).flex_none().child(marker))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .children(item.blocks.iter().map(render_block)),
                        )
                }))
                .into_any_element()
        }
        BlockKind::ThematicBreak => div()
            .my(px(12.))
            .h(px(1.))
            .bg(rgb(0xd8cdbf))
            .into_any_element(),
        // Tables, images and raw HTML are drawn as placeholders until the
        // editing surface gives them real views.
        other => div()
            .text_color(rgb(0x9a8d80))
            .child(format!("[{}]", other.name()))
            .into_any_element(),
    }
}

/// One block's runs as a single `StyledText`. Highlights use byte ranges, so
/// they are measured on the concatenated string as it is built.
fn inline_text(content: &InlineContent) -> StyledText {
    let mut text = String::new();
    let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    for piece in content.pieces() {
        match piece {
            Inline::Text {
                text: run,
                marks,
                link,
            } => {
                let start = text.len();
                text.push_str(run);
                let style = highlight_for(*marks, link.is_some());
                if style != HighlightStyle::default() {
                    highlights.push((start..text.len(), style));
                }
            }
            Inline::HardBreak => text.push('\n'),
            Inline::Image(_) => text.push('\u{fffc}'),
            Inline::Html(html) => text.push_str(html),
        }
    }
    StyledText::new(text).with_highlights(highlights)
}

fn highlight_for(marks: MarkSet, is_link: bool) -> HighlightStyle {
    let mut style = HighlightStyle::default();
    if marks.contains(MarkSet::BOLD) {
        style.font_weight = Some(FontWeight::BOLD);
    }
    if marks.contains(MarkSet::ITALIC) {
        style.font_style = Some(FontStyle::Italic);
    }
    if marks.contains(MarkSet::CODE) {
        style.background_color = Some(rgb(0xefe9e1).into());
    }
    if marks.contains(MarkSet::STRIKE) {
        style.strikethrough = Some(StrikethroughStyle {
            thickness: px(1.),
            ..Default::default()
        });
    }
    if is_link {
        style.color = Some(rgb(0x7d5129).into());
    }
    style
}
