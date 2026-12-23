//! What floats over the writing: the slash menu at a `/`, and the formatting
//! pill under a selection. Both hang from what the caret's block last painted
//! (`EditorView::anchor`) and flip above it when there is no room below.

use editor_core::MarkSet;
use gpui::{
    Anchor, AnyElement, BoxShadow, Context, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, anchored, black, deferred,
    div, point, prelude::*, px,
};

use super::{EditorView, Popover};
use crate::icons::{IconName, icon};
use crate::theme::{self, Theme};
use crate::ui::{ButtonKind, Chrome, Tooltip, mix, shadow, tb_btn};

/// `--radius-group`: the corners of a floating group.
const GROUP_RADIUS: f32 = 12.;

impl EditorView {
    pub(super) fn render_popover(
        &self,
        popover: Option<Popover>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let target = self.anchor.get()?;
        let (body, gap) = match popover? {
            Popover::Spelling(spelling) => (self.spelling_menu(spelling, theme, cx), 6.),
            Popover::Slash(_, items) => (self.slash_menu(&items, theme, cx), 6.),
            Popover::Selection => (self.selection_pill(theme, cx), 8.),
            Popover::Link(link) => (self.link_bar(link, theme, cx), 6.),
            Popover::LinkForm => (self.link_form(theme)?, 6.),
            Popover::Image(block) => (self.image_bar(block, theme, cx), 8.),
            Popover::AltForm => (self.alt_form(theme)?, 8.),
        };
        Some(
            deferred(
                anchored()
                    .attach(target, Anchor::BottomLeft)
                    .offset(point(px(0.), px(gap)))
                    .snap_to_window_with_margin(px(8.))
                    .child(body),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// What a right-clicked misspelled word might be, and learning it as
    /// it is: the menu a webview's spellcheck gives.
    fn spelling_menu(
        &self,
        spelling: super::Spelling,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors();
        let row = |id: SharedString| {
            div()
                .id(id)
                .px(px(10.))
                .py(px(5.))
                .rounded(px(6.))
                .text_color(c.foreground)
                .hover(|row| row.bg(c.fill))
        };
        let suggestions = spelling.suggestions.into_iter().map(|word| {
            row(format!("suggest-{word}").into())
                .font_weight(FontWeight::MEDIUM)
                .child(word.clone())
                .on_click(
                    cx.listener(move |view, _, _, cx| view.correct_spelling(word.clone(), cx)),
                )
        });
        div()
            .id("spelling-menu")
            .occlude()
            .flex()
            .flex_col()
            .min_w(px(180.))
            .max_w(px(280.))
            .p(px(4.))
            .rounded(px(GROUP_RADIUS))
            .glass(theme)
            .font_family(theme::system_ui())
            .text_size(px(14.))
            .line_height(px(20.))
            .children(suggestions)
            .when(self.spelling_suggestions_empty(), |menu| {
                menu.child(
                    div()
                        .px(px(10.))
                        .py(px(5.))
                        .text_color(c.muted_foreground)
                        .child("No suggestions"),
                )
            })
            .child(div().my(px(4.)).h(px(1.)).bg(c.border))
            .child(
                row("learn".into())
                    .child(format!(
                        "Add \u{201c}{}\u{201d} to dictionary",
                        spelling.word
                    ))
                    .on_click(cx.listener(|view, _, _, cx| view.learn_spelling(cx))),
            )
            .into_any_element()
    }

    fn spelling_suggestions_empty(&self) -> bool {
        self.spelling
            .as_ref()
            .is_some_and(|s| s.suggestions.is_empty())
    }

    /// `SlashMenu.svelte`: a glass list of label and description rows.
    fn slash_menu(
        &self,
        items: &[&'static super::slash::Item],
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors();
        let selected = self.menu.selected.min(items.len() - 1);
        let rows = items.iter().enumerate().map(|(ix, item)| {
            div()
                .id(ix)
                .flex()
                .flex_col()
                .px(px(12.))
                .py(px(8.))
                .rounded(px(6.))
                .when(ix == selected, |row| row.bg(c.selection))
                .when(ix != selected, |row| row.hover(|row| row.bg(c.fill)))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c.foreground)
                        .child(item.label),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(mix(c.muted_foreground.into(), 70.))
                        .child(item.description(cx)),
                )
                .on_click(cx.listener(move |view, _, window, cx| view.run_item(ix, window, cx)))
        });
        div()
            .id("slash-menu")
            .occlude()
            .w(px(256.))
            .max_h(px(288.))
            .overflow_y_scroll()
            .track_scroll(&self.menu.scroll)
            .p(px(4.))
            .rounded(px(GROUP_RADIUS))
            .glass(theme)
            .font_family(theme::system_ui())
            .text_size(px(14.))
            .line_height(px(20.))
            .children(rows)
            .into_any_element()
    }

    /// `GrammarBox.svelte`'s pill: Bold and Italic, lit when the selection
    /// already carries them, and Link. Note and the AI wait for their features.
    fn selection_pill(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let active = self.editor.active_marks();
        let button = |id: &'static str, glyph: IconName, tip: String, mark: MarkSet| {
            tb_btn(id, glyph, tip)
                .quiet()
                .pressed(active.contains(mark))
                .on_click(cx.listener(move |view, _, _, cx| view.toggle_mark(mark, cx)))
        };
        let shadows: Vec<BoxShadow> = vec![
            shadow(0., 1., 0., 0., c.glass_rim, true),
            shadow(0., 1., 2., 0., mix(black(), 8.), false),
            shadow(0., 12., 32., -12., mix(black(), 30.), false),
        ];
        div()
            .id("selection-pill")
            .occlude()
            .flex()
            .items_center()
            .gap(px(2.))
            .p(px(4.))
            .rounded(px(GROUP_RADIUS))
            .bg(c.glass_solid)
            .border_1()
            .border_color(c.hair)
            .shadow(shadows)
            .child(button(
                "bold",
                IconName::Bold,
                crate::keymap::with_hint("Bold", &super::Bold, cx),
                MarkSet::BOLD,
            ))
            .child(button(
                "italic",
                IconName::Italic,
                crate::keymap::with_hint("Italic", &super::Italic, cx),
                MarkSet::ITALIC,
            ))
            .child(
                tb_btn(
                    "link",
                    IconName::Link,
                    crate::keymap::with_hint("Link", &super::EditLink, cx),
                )
                .quiet()
                .on_click(cx.listener(|view, _, window, cx| {
                    view.edit_link(false, window, cx);
                })),
            )
            .into_any_element()
    }

    /// `LinkPopover.svelte`'s toolbar: where the link goes, then edit and
    /// remove. Clicking the address follows it, as ⌘-click does.
    fn link_bar(
        &self,
        link: super::links::LinkRange,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors();
        let doc = link.href.starts_with(super::links::DOC_REF_PREFIX);
        let label = super::links::label(&link.href);
        let label = if label.is_empty() {
            "Empty link".to_string()
        } else {
            label
        };
        let modifier = if crate::keymap::is_mac() {
            "⌘"
        } else {
            "Ctrl"
        };
        // Only writings and web or mail addresses open; anything else just shows.
        let openable = doc || super::links::is_web_or_mail(&link.href);
        let tip: SharedString = if doc {
            "Open writing".into()
        } else if openable {
            format!("Open link ({modifier}-click)").into()
        } else {
            "Only web, mail and writing links open from here".into()
        };
        let square = |id: &'static str, glyph: IconName, tip: &'static str| {
            tb_btn(id, glyph, tip).small().quiet()
        };
        let href = link.href.clone();
        div()
            .id("link-bar")
            .occlude()
            .flex()
            .items_center()
            .gap(px(4.))
            .max_w(px(384.))
            .p(px(4.))
            .rounded(px(GROUP_RADIUS))
            .glass(theme)
            .font_family(theme::system_ui())
            .child({
                let open = div()
                    .id("open")
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap(px(8.))
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .text_size(px(12.))
                    .text_color(c.muted_foreground);
                if openable {
                    crate::ui::quiet(open.cursor_pointer(), false, theme)
                } else {
                    open
                }
                .child(
                    icon(
                        if doc {
                            IconName::FileText
                        } else if openable {
                            IconName::ExternalLink
                        } else {
                            IconName::Link
                        },
                        14.,
                        2.,
                    )
                    .text_color(c.muted_foreground),
                )
                .child(div().min_w_0().truncate().child(label))
                .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
                .when(openable, |b| {
                    b.on_click(cx.listener(move |view, _, _, cx| view.open_link(&href, cx)))
                })
            })
            .child(
                square("edit", IconName::Pencil, "Edit link").on_click(cx.listener(
                    |view, _, window, cx| {
                        view.edit_link(false, window, cx);
                    },
                )),
            )
            .child(
                square("remove", IconName::Unlink, "Remove link").on_click(
                    cx.listener(move |view, _, _, cx| view.remove_link(link.clone(), cx)),
                ),
            )
            .into_any_element()
    }

    /// A selected figure's toolbar: describe it, put another picture in its
    /// place, find its file, take it out.
    fn image_bar(
        &self,
        block: editor_core::BlockId,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors();
        let button = |id: &'static str, glyph: IconName, label: &'static str| {
            crate::ui::button(id, Some(glyph), label, ButtonKind::Ghost, true, theme).px(px(8.))
        };
        div()
            .id("image-bar")
            .occlude()
            .flex()
            .items_center()
            .gap(px(2.))
            .p(px(4.))
            .rounded(px(GROUP_RADIUS))
            .glass(theme)
            .font_family(theme::system_ui())
            .child(
                button("describe", IconName::Pencil, "Description").on_click(
                    cx.listener(move |view, _, window, cx| {
                        view.edit_description(block, window, cx)
                    }),
                ),
            )
            .child(div().w(px(1.)).h(px(18.)).mx(px(4.)).bg(c.border))
            .child(self.size_buttons(block, theme, cx))
            .child(div().w(px(1.)).h(px(18.)).mx(px(4.)).bg(c.border))
            .child(
                button("replace", IconName::Replace, "Replace…")
                    .on_click(cx.listener(move |view, _, _, cx| view.ask_replace_image(block, cx))),
            )
            .children({
                // A picture on the web opens in the browser; one on disk shows
                // in the file manager, which a browser hasn't got.
                let web = self.figure_in(block).is_some_and(|image| {
                    memoire_core::images::web_address(&image.source).is_some()
                });
                let (glyph, label) = if web {
                    (IconName::ExternalLink, "Open in browser")
                } else {
                    (IconName::Folder, "Show file")
                };
                (web || crate::files::CAN_REVEAL).then(|| {
                    button("reveal", glyph, label)
                        .on_click(cx.listener(move |view, _, _, cx| view.reveal_image(block, cx)))
                })
            })
            .child(
                button("remove", IconName::Trash2, "Remove")
                    .on_click(cx.listener(move |view, _, _, cx| view.remove_image(block, cx))),
            )
            .into_any_element()
    }

    /// Preset widths for a figure, the one it's at lit. "Auto" is its own
    /// size; a width dragged to that isn't a preset lights none.
    fn size_buttons(
        &self,
        block: editor_core::BlockId,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let current = self.figure_in(block).and_then(|image| image.width);
        crate::ui::segmented(theme)
            .children(super::figure::SIZES.iter().map(|&(label, width)| {
                crate::ui::seg_button(label, current == width, theme)
                    .px(px(10.))
                    .child(label)
                    .on_click(
                        cx.listener(move |view, _, _, cx| view.set_image_width(block, width, cx)),
                    )
            }))
            .into_any_element()
    }

    /// The description form: what the picture shows, said for anyone who
    /// can't see it, and shown under it as its caption.
    fn alt_form(&self, theme: &Theme) -> Option<AnyElement> {
        let form = self.alt.as_ref()?;
        let c = theme.colors();
        Some(
            div()
                .id("alt-form")
                .occlude()
                .flex()
                .flex_col()
                .gap(px(4.))
                .w(px(320.))
                .p(px(6.))
                .rounded(px(GROUP_RADIUS))
                .glass(theme)
                .font_family(theme::system_ui())
                .text_size(px(14.))
                .line_height(px(20.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h(px(32.))
                        .px(px(8.))
                        .rounded(px(6.))
                        .bg(c.fill)
                        .text_color(c.foreground)
                        .child(form.field.clone()),
                )
                .child(
                    div()
                        .px(px(8.))
                        .pb(px(2.))
                        .meta(theme)
                        .child("Shown as its caption · Enter to apply · Esc to cancel"),
                )
                .into_any_element(),
        )
    }

    /// The link form: the new link's text, if it needs one, and its address.
    fn link_form(&self, theme: &Theme) -> Option<AnyElement> {
        let form = self.link.as_ref()?;
        let c = theme.colors();
        let well = |field: &gpui::Entity<crate::ui::field::TextField>| {
            div()
                .flex()
                .items_center()
                .h(px(32.))
                .px(px(8.))
                .rounded(px(6.))
                .bg(c.fill)
                .text_color(c.foreground)
                .child(field.clone())
        };
        let hint = if form.text.is_some() {
            "Enter to apply · Esc to cancel"
        } else {
            "Enter to apply, empty to remove · Esc to cancel"
        };
        Some(
            div()
                .id("link-form")
                .occlude()
                .flex()
                .flex_col()
                .gap(px(4.))
                .w(px(320.))
                .p(px(6.))
                .rounded(px(GROUP_RADIUS))
                .glass(theme)
                .font_family(theme::system_ui())
                .text_size(px(14.))
                .line_height(px(20.))
                .children(form.text.as_ref().map(well))
                .child(well(&form.href))
                .child(div().px(px(8.)).pb(px(2.)).meta(theme).child(hint))
                .into_any_element(),
        )
    }
}
