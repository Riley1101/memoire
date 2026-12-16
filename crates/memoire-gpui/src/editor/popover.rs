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
use crate::ui::{Chrome, Tooltip, mix, shadow};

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
            Popover::Slash(_, items) => (self.slash_menu(&items, theme, cx), 6.),
            Popover::Selection => (self.selection_pill(theme, cx), 8.),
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
                        .child(item.description),
                )
                .on_click(cx.listener(move |view, _, _, cx| view.run_item(ix, cx)))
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
            // Solid: GPUI can't blur what's behind, and words would show through.
            .bg(c.glass_solid)
            .font_family(theme::system_ui())
            .text_size(px(14.))
            .line_height(px(20.))
            .children(rows)
            .into_any_element()
    }

    /// `GrammarBox.svelte`'s pill: Bold and Italic, lit when the selection
    /// already carries them. Link, note and the AI wait for their features.
    fn selection_pill(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let active = self.editor.active_marks();
        let button = |id: &'static str, glyph: IconName, tip: String, mark: MarkSet| {
            let on = active.contains(mark);
            let tip = SharedString::from(tip);
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .size(px(32.))
                .rounded(px(theme.layout().radius_field))
                .text_color(if on { c.foreground } else { c.muted_foreground })
                .when(on, |b| b.bg(c.fill))
                .hover(|b| b.bg(c.fill).text_color(c.foreground))
                .child(icon(glyph, 16., 1.75).text_color(if on {
                    c.foreground
                } else {
                    c.muted_foreground
                }))
                .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
                .on_click(cx.listener(move |view, _, _, cx| view.toggle_mark(mark, cx)))
        };
        let shadows: Vec<BoxShadow> = vec![
            shadow(0., 1., 0., 0., c.glass_rim, true),
            shadow(0., 1., 2., 0., mix(black(), 8.), false),
            shadow(0., 12., 32., -12., mix(black(), 30.), false),
        ];
        let b = crate::writing::shortcut("B");
        let i = crate::writing::shortcut("I");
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
                format!("Bold ({b})"),
                MarkSet::BOLD,
            ))
            .child(button(
                "italic",
                IconName::Italic,
                format!("Italic ({i})"),
                MarkSet::ITALIC,
            ))
            .into_any_element()
    }
}
