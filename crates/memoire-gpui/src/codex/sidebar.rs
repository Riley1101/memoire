//! The codex's sidebar, in the library's place as Settings has one: the way
//! back (home, or the writing it was opened from), the binder whose codex shows,
//! the overview, the page about the book, and every entry by kind with how often
//! the writing names it.

use gpui::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, prelude::*, px,
};

use super::{CodexEvent, CodexScreen, KINDS, Menu, id_for};
use crate::icons::{IconName, icon};
use crate::library;
use crate::theme::Theme;
use crate::ui::Chrome;

impl CodexScreen {
    pub(super) fn sidebar(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let l = theme.layout();
        let foreground = c.foreground;

        let back = library::row(
            theme,
            "codex-home",
            icon(IconName::ArrowLeft, 16., 1.7)
                .flex_none()
                .text_color(c.muted_foreground)
                .into_any_element(),
            self.shell
                .upgrade()
                .map_or_else(|| "Home".into(), |shell| shell.read(cx).back_leads_to()),
        )
        .text_color(c.muted_foreground)
        .on_click(cx.listener(|screen, _, _, cx| {
            if screen.save(cx) {
                cx.emit(CodexEvent::Close);
            }
        }));

        let dot: Hsla = match &self.binder {
            Some(binder) => {
                library::binder_colour(binder, cx.global::<crate::store::Store>(), c).into()
            }
            None => Hsla::from(c.muted_foreground).opacity(0.4),
        };
        let binder = Self::opens(
            div()
                .id("codex-binder")
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(l.row_height))
                .px(px(l.row_pad_x))
                .rounded(px(7.))
                .hover(move |s| s.text_color(foreground))
                .child(div().flex_none().size(px(9.)).rounded_full().bg(dot))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(self.binder.clone().unwrap_or("Shared only".into())),
                )
                .child(icon(IconName::ChevronDown, 12., 2.).text_color(c.muted_foreground)),
            Menu::Binder,
            cx,
        );

        let search = div()
            .flex()
            .items_center()
            .gap(px(l.control_gap))
            .h(px(l.field_height))
            .px(px(l.row_pad_x))
            .my(px(6.))
            .rounded(px(l.radius_field))
            .bg(c.fill)
            .overflow_hidden()
            .child(
                icon(IconName::Search, 14., 1.8)
                    .flex_none()
                    .text_color(c.muted_foreground),
            )
            .child(div().flex_1().min_w_0().child(self.search.clone()));

        let open_path = self.sheet.as_ref().and_then(|s| s.path.clone());
        let mut overview = library::row(
            theme,
            "codex-overview",
            library::row_icon(theme, IconName::BookUser),
            "Overview".to_string(),
        )
        .on_click(cx.listener(|screen, _, _, cx| screen.close_entry(cx)));
        if self.sheet.is_none() && self.book.is_none() {
            overview = overview.raised(theme).font_weight(FontWeight::MEDIUM);
        }
        let about = (self.binder.is_some() && cfg!(feature = "desktop")).then(|| {
            library::row(
                theme,
                "codex-about",
                library::row_icon(theme, IconName::Info),
                "About this book".to_string(),
            )
            .when(self.book.is_some(), |row| {
                row.raised(theme).font_weight(FontWeight::MEDIUM)
            })
            .on_click(cx.listener(|screen, _, window, cx| screen.open_own_book(window, cx)))
        });

        let visible = self.visible(cx);
        let mut groups = div().flex().flex_col();
        for (kind, _, plural, _) in KINDS {
            let entries: Vec<_> = visible.iter().filter(|e| e.kind == kind).collect();
            if entries.is_empty() {
                continue;
            }
            groups = groups.child(
                library::head(theme, plural).child(
                    div()
                        .ml_auto()
                        .font_weight(FontWeight::NORMAL)
                        .child(entries.len().to_string()),
                ),
            );
            for entry in entries {
                let count = self.study.total(&entry.path);
                let open = (*entry).clone();
                let mut row = library::row(
                    theme,
                    id_for("codex-entry", &entry.path),
                    div().mr(px(-l.row_gap)).into_any_element(),
                    entry.name.clone(),
                )
                .child(
                    div()
                        .flex_none()
                        .meta(theme)
                        .when(count == 0, |d| d.opacity(0.))
                        .child(count.to_string()),
                )
                .on_click(
                    cx.listener(move |screen, _, window, cx| screen.open_entry(&open, window, cx)),
                );
                if open_path.as_deref() == Some(entry.path.as_str()) {
                    row = row.raised(theme).font_weight(FontWeight::MEDIUM);
                }
                groups = groups.child(row);
            }
        }
        if visible.is_empty() && !self.entries.is_empty() {
            groups = groups.child(
                div()
                    .px(px(l.row_pad_x))
                    .pt(px(12.))
                    .meta(theme)
                    .child("No entry matches that."),
            );
        }

        let new = Self::opens(
            library::row(
                theme,
                "codex-new",
                library::row_icon(theme, IconName::Plus),
                "New entry".to_string(),
            ),
            Menu::New,
            cx,
        );

        div()
            .well(theme)
            .flex()
            .flex_col()
            .w(px(248.))
            .flex_none()
            .h_full()
            .p(px(12.))
            .rounded(px(l.radius_group))
            .text_size(px(13.))
            .line_height(px(13. * 1.4))
            .child(back)
            .child(library::head(theme, "Codex"))
            .child(binder)
            .child(search)
            .child(overview)
            .children(about)
            .child(
                div()
                    .id("codex-entries")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(groups),
            )
            .child(div().pt(px(6.)).child(new))
            .into_any_element()
    }
}
