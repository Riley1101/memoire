//! The codex's page when no entry is open: the binder's name, a few things
//! worth a look, and who is in which chapter.

use gpui::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, prelude::*, px,
};
use memoire_core::codex::{Entity as Entry, EntityKind, PresenceNote};

use super::{CodexScreen, KINDS, Menu, Tab, id_for, times};
use crate::icons::{IconName, icon};
use crate::theme::{self, Theme};
use crate::trash::plural;
use crate::ui::{ButtonKind, Chrome, Tooltip, group_head, inset_group, inset_row, row_label};

/// At most this many things worth a look.
const LOOKS: usize = 5;

impl CodexScreen {
    /// The bar over the overview: its name and New entry.
    pub(super) fn page_bar(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let l = theme.layout();
        let new = self.opens(
            div().id("codex-new-entry").child(
                crate::ui::tb_btn("codex-new-entry-button", IconName::SquarePen, "New entry")
                    .accent(true)
                    .pressed(self.menu.is_some_and(|(m, _)| m == Menu::New)),
            ),
            Menu::New,
            cx,
        );
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(px(l.toolbar_height))
            .pl(px(l.toolbar_pad_left))
            .pr(px(l.toolbar_pad_right))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Overview"))
            .child(div().flex_1())
            .child(new)
            .into_any_element()
    }

    fn empty(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let whose = self.binder.clone().unwrap_or("your stories".into());
        let new = self.opens(
            crate::ui::button(
                "empty-new",
                Some(IconName::Plus),
                "New entry",
                ButtonKind::Secondary,
                true,
                theme,
            ),
            Menu::New,
            cx,
        );
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.))
            .py(px(96.))
            .text_color(c.muted_foreground)
            .child(div().max_w(px(380.)).text_center().child(format!(
                "Keep a page for each of the people, places, groups and things in {whose}."
            )))
            .child(new)
            .into_any_element()
    }

    /// "8 entries · 187 mentions across 12 chapters".
    fn tally(&self) -> String {
        let mut line = match self.entries.len() {
            1 => "1 entry".to_string(),
            n => format!("{n} entries"),
        };
        let mentions: usize = self.study.counts.values().flatten().sum();
        if !self.study.chapters.is_empty() {
            line.push_str(&format!(
                " · {} across {}",
                plural(mentions, "mention"),
                plural(self.study.chapters.len(), "chapter")
            ));
        }
        line
    }

    pub(super) fn overview(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        if self.entries.is_empty() {
            return self.empty(theme, cx);
        }
        let c = theme.colors();
        let title = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .pt(px(12.))
            .child(
                div()
                    .font_family(theme::SERIF)
                    .text_size(px(28.))
                    .line_height(px(36.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(c.heading_foreground)
                    .child(self.binder.clone().unwrap_or("Shared codex".into())),
            )
            .child(div().meta(theme).child(self.tally()));

        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .max_w(px(640.))
            .child(title)
            .children(self.worth_a_look(theme, cx))
            .children(self.across(theme, cx))
            .into_any_element()
    }

    /// A few things to look at: names with no entry, entries with nothing in
    /// them, characters who leave the story or go missing from it.
    fn worth_a_look(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = theme.colors();
        let ignored = Self::ignored(cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        let chevron = || {
            icon(IconName::ChevronRight, 14., 1.7)
                .flex_none()
                .text_color(c.placeholder)
        };
        // A row that opens an entry.
        let opens = |entry: &Entry, hint: String, cx: &mut Context<Self>| {
            let open = entry.clone();
            let fill = c.fill;
            inset_row(theme)
                .id(id_for("look", &entry.path))
                .cursor_pointer()
                .hover(move |s| s.bg(fill))
                .child(row_label(theme, entry.name.clone(), Some(&hint)))
                .child(chevron())
                .on_click(
                    cx.listener(move |screen, _, window, cx| screen.open_entry(&open, window, cx)),
                )
                .into_any_element()
        };

        if let Some(name) = self
            .study
            .unknown
            .iter()
            .find(|n| !ignored.contains(&n.name))
        {
            let (add, skip, kind) = (name.name.clone(), name.name.clone(), name.kind);
            let hint = format!(
                "{}? Named {} in {}, no entry yet",
                super::kind_info(kind).0,
                times(name.count),
                plural(name.writings, "chapter")
            );
            rows.push(
                inset_row(theme)
                    .child(row_label(theme, name.name.clone(), Some(&hint)))
                    .child(
                        crate::ui::button(
                            "look-ignore",
                            None,
                            "Ignore",
                            ButtonKind::Ghost,
                            true,
                            theme,
                        )
                        .text_color(c.muted_foreground)
                        .on_click(cx.listener(move |screen, _, _, cx| screen.ignore(&skip, cx))),
                    )
                    .child(
                        crate::ui::button(
                            "look-add",
                            None,
                            "Add",
                            ButtonKind::Secondary,
                            true,
                            theme,
                        )
                        .text_color(c.primary)
                        .on_click(cx.listener(
                            move |screen, _, window, cx| screen.add_name(&add, kind, window, cx),
                        )),
                    )
                    .into_any_element(),
            );
        }

        let empty = self
            .entries
            .iter()
            .filter(|e| {
                e.summary.trim().is_empty() && e.fields.iter().all(|f| f.value.trim().is_empty())
            })
            .max_by_key(|e| self.study.total(&e.path))
            .filter(|e| self.study.total(&e.path) >= 3);
        if let Some(entry) = empty {
            rows.push(opens(entry, "Only a name so far".to_string(), cx));
        }

        let counts: Vec<Vec<usize>> = self
            .entries
            .iter()
            .map(|e| self.study.row(&e.path))
            .collect();
        let chapters = self.study.chapters.len();
        for note in memoire_core::codex::presence_notes(&counts) {
            if rows.len() >= LOOKS {
                break;
            }
            let (entry, hint) = match note {
                PresenceNote::Leaves { entry, last } => (
                    entry,
                    format!("Not seen since chapter {} of {chapters}", last + 1),
                ),
                PresenceNote::OnlyMissing { entry, chapter } => {
                    (entry, format!("Missing only from chapter {}", chapter + 1))
                }
                PresenceNote::Gap { entry, from, to } => (
                    entry,
                    format!("Away between chapters {} and {}", from + 1, to + 1),
                ),
            };
            let entry = &self.entries[entry];
            if entry.kind == EntityKind::Character {
                rows.push(opens(entry, hint, cx));
            }
        }

        (!rows.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .child(group_head(theme, "Worth a look"))
                .child(inset_group(theme, rows))
                .into_any_element()
        })
    }

    /// Every entry the writing names, against every chapter: a dot where it
    /// appears, darker the more it's named there.
    fn across(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = theme.colors();
        let chapters = self.study.chapters.len();
        let mut entries: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| self.study.total(&e.path) > 0)
            .collect();
        if chapters == 0 || entries.is_empty() {
            return None;
        }
        entries.sort_by_key(|e| {
            (
                KINDS.iter().position(|(k, ..)| *k == e.kind),
                std::cmp::Reverse(self.study.total(&e.path)),
            )
        });
        let most = entries
            .iter()
            .flat_map(|e| self.study.row(&e.path))
            .max()
            .unwrap_or(0)
            .max(1) as f32;
        let ink = Hsla::from(c.foreground);

        const NAME: f32 = 160.;
        const CELL: f32 = 22.;
        let mut header = div()
            .flex()
            .items_center()
            .h(px(22.))
            .meta(theme)
            .child(div().w(px(NAME)).flex_none());
        for i in 0..chapters {
            let title: SharedString = self.study.chapter_title(i).into();
            header = header.child(
                div()
                    .id(("across-chapter", i))
                    .w(px(CELL))
                    .flex_none()
                    .text_center()
                    .child((i + 1).to_string())
                    .tooltip(move |_, cx| cx.new(|_| Tooltip(title.clone())).into()),
            );
        }

        let mut grid = div().flex().flex_col().child(header);
        for entry in entries {
            let open = entry.clone();
            let foreground = c.foreground;
            let mut line = div().flex().items_center().h(px(26.)).child(
                div()
                    .id(id_for("across-name", &entry.path))
                    .w(px(NAME))
                    .flex_none()
                    .pr(px(8.))
                    .truncate()
                    .text_color(c.muted_foreground)
                    .cursor_pointer()
                    .hover(move |s| s.text_color(foreground))
                    .child(entry.name.clone())
                    .on_click(cx.listener(move |screen, _, window, cx| {
                        screen.open_entry(&open, window, cx)
                    })),
            );
            for (i, n) in self.study.row(&entry.path).into_iter().enumerate() {
                let cell = div()
                    .id(SharedString::from(format!("across-{}-{i}", entry.path)))
                    .w(px(CELL))
                    .h_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center();
                line = line.child(if n == 0 {
                    cell.child(div().size(px(3.)).rounded_full().bg(ink.opacity(0.15)))
                } else {
                    let tip: SharedString =
                        format!("{}: {}", self.study.chapter_title(i), plural(n, "mention")).into();
                    let open = entry.clone();
                    cell.cursor_pointer()
                        .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
                        .on_click(cx.listener(move |screen, _, window, cx| {
                            screen.open_entry(&open, window, cx);
                            screen.tab = Tab::Mentions;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .size(px(8.))
                                .rounded_full()
                                .bg(ink.opacity(0.3 + 0.7 * n as f32 / most)),
                        )
                });
            }
            grid = grid.child(line);
        }

        Some(
            div()
                .flex()
                .flex_col()
                .child(group_head(theme, "Across chapters"))
                .child(
                    div()
                        .id("across")
                        .px(px(12.))
                        .overflow_x_scroll()
                        .child(div().flex_none().child(grid)),
                )
                .into_any_element(),
        )
    }
}
