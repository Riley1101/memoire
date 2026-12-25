use gpui::{FontWeight, HighlightStyle, StyledText};
use memoire_core::codex::SnippetPart;
use std::ops::Range;

use super::*;
use crate::editor::Mention;
use crate::kinds::kind_info;
use crate::ui::{ButtonKind, button};

pub(super) struct OpenEntry {
    pub(super) path: String,
    pub(super) mentions: Vec<Mention>,
    revision: u64,
}

impl OpenEntry {
    fn new(path: String, editor: &EditorView) -> Self {
        Self {
            mentions: editor.mentions_of(&path),
            revision: editor.revision(),
            path,
        }
    }
}

impl ScenePanel {
    pub fn open_entry(&mut self, path: String, cx: &mut Context<Self>) {
        let open = OpenEntry::new(path, self.editor.read(cx));
        self.show(View::Entry(open), cx);
    }

    pub(super) fn refresh_mentions(&mut self, cx: &App) {
        let editor = self.editor.read(cx);
        if let View::Entry(open) = &mut self.view
            && open.revision != editor.revision()
        {
            *open = OpenEntry::new(std::mem::take(&mut open.path), editor);
        }
    }

    pub(super) fn render_entry(
        &self,
        open: &OpenEntry,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let entry = self.editor.read(cx).entry(&open.path)?;
        let pad = px(theme.layout().row_pad_x);
        let kind = kind_info(entry.kind).0;
        let named = match open.mentions.len() {
            0 => format!("{kind}, not named here"),
            1 => format!("{kind}, named once here"),
            n => format!("{kind}, named {n} times here"),
        };
        let summary = entry.summary.trim();
        let fields = entry
            .fields
            .iter()
            .map(|field| (field.key.as_str(), field.value.trim()))
            .chain(
                entry
                    .relationships
                    .iter()
                    .map(|to| (to.kind.as_str(), to.to.trim())),
            )
            .filter(|(_, value)| !value.is_empty())
            .map(|(label, value)| labelled(label, value, theme));
        let mentions = open.mentions.iter().enumerate().map(|(i, mention)| {
            let (block, end) = (mention.block, mention.end);
            row(("mention", i), theme)
                .py(px(6.))
                .font_family(theme::SERIF)
                .text_size(px(14.))
                .line_height(px(20.))
                .child(div().min_w_0().child(excerpt(&mention.excerpt, theme)))
                .on_click(cx.listener(move |panel, _, window, cx| {
                    panel.jump(block, end, window, cx);
                }))
        });
        Some(
            div()
                .child(title(entry.name.clone(), theme))
                .child(note(named, theme))
                .when(!summary.is_empty(), |body| {
                    body.child(div().px(pad).pt(px(10.)).child(summary.to_string()))
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .px(pad)
                        .pt(px(12.))
                        .children(fields),
                )
                .when(!open.mentions.is_empty(), |body| {
                    body.child(head(theme, "Mentions")).children(mentions)
                })
                .into_any_element(),
        )
    }

    pub(super) fn render_entry_footer(
        open: &OpenEntry,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let path = open.path.clone();
        button(
            "full-entry",
            None,
            "Open full entry",
            ButtonKind::Secondary,
            true,
            theme,
        )
        .on_click(cx.listener(move |_, _, _, cx| {
            cx.emit(SceneEvent::OpenEntry(path.clone()));
        }))
        .into_any_element()
    }
}

pub(super) fn title(text: impl Into<SharedString>, theme: &Theme) -> impl IntoElement {
    div()
        .px(px(theme.layout().row_pad_x))
        .pt(px(10.))
        .font_family(theme::SERIF)
        .text_size(px(21.))
        .line_height(px(27.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}

pub(super) fn labelled(label: &str, value: &str, theme: &Theme) -> impl IntoElement + use<> {
    let mut letters = label.trim().chars();
    let label: String = letters
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .chain(letters)
        .collect();
    div()
        .flex()
        .gap(px(8.))
        .child(
            div()
                .flex_none()
                .w(px(84.))
                .text_color(theme.colors().muted_foreground)
                .child(label),
        )
        .child(div().flex_1().min_w_0().child(value.to_string()))
}

fn excerpt(parts: &[SnippetPart], theme: &Theme) -> StyledText {
    let mut text = String::new();
    let mut hits: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    for part in parts {
        let start = text.len();
        text.push_str(&part.text);
        if part.hit {
            let style = HighlightStyle {
                background_color: Some(theme.colors().selection.into()),
                ..HighlightStyle::default()
            };
            hits.push((start..text.len(), style));
        }
    }
    StyledText::new(text).with_highlights(hits)
}
