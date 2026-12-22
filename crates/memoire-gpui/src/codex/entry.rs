//! One entry, read as a page: its name, a line on what it is and where it
//! appears, its summary as prose, then its sheet (fields, connections and
//! notes) or its mentions in the writing. Everything is edited where it
//! stands; how it's filed and found is in the ⋯ menu.

use gpui::{
    AnyElement, Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, prelude::*, px,
};

use super::{CodexEvent, CodexScreen, Menu, Sheet, Tab, id_for, kind_info, times};
use crate::icons::{IconName, icon};
use crate::theme::{self, Theme};
use crate::trash::plural;
use crate::ui::field::TextField;
use crate::ui::{ButtonKind, Chrome};

/// A small heading inside the page.
fn label(theme: &Theme, text: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.colors().muted_foreground)
        .child(text.into())
}

impl CodexScreen {
    /// The bar over an entry: back to the overview, Save while it has
    /// changes, and ⋯.
    pub(super) fn entry_bar(
        &self,
        sheet: &Sheet,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors();
        let l = theme.layout();
        let foreground = c.foreground;
        let fill = c.fill;

        let back = div()
            .id("codex-back")
            .flex()
            .items_center()
            .gap(px(4.))
            .h(px(28.))
            .ml(px(-8.))
            .px(px(8.))
            .rounded_full()
            .text_color(c.muted_foreground)
            .cursor_pointer()
            .hover(move |s| s.bg(fill).text_color(foreground))
            .child(icon(IconName::ChevronLeft, 15., 1.7).text_color(c.muted_foreground))
            .child("Overview")
            .on_click(cx.listener(|screen, _, _, cx| screen.close_entry(cx)));

        let named = !sheet.name.read(cx).text().trim().is_empty();
        let save = sheet.is_dirty(cx).then(|| {
            crate::ui::button(
                "save-entry",
                None,
                "Save",
                ButtonKind::Primary,
                named,
                theme,
            )
            .when(named, |b| {
                b.on_click(cx.listener(|screen, _, _, cx| {
                    screen.save(cx);
                }))
            })
        });
        let more = self.opens(
            div()
                .id("entry-more")
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(28.))
                .rounded_full()
                .hover(move |s| s.bg(fill))
                .child(icon(IconName::Ellipsis, 16., 1.7).text_color(c.muted_foreground)),
            Menu::More,
            cx,
        );

        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(l.toolbar_height))
            .pl(px(l.toolbar_pad_left + 8.))
            .pr(px(l.toolbar_pad_right))
            .child(back)
            .child(div().flex_1())
            .children(save)
            .child(more)
            .into_any_element()
    }

    pub(super) fn entry_page(
        &self,
        sheet: &Sheet,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .max_w(px(640.))
            .pt(px(12.))
            .child(self.entry_head(sheet, theme, cx))
            .child(self.tabs(sheet, theme, cx))
            .child(match self.tab {
                Tab::Sheet => self.sheet_tab(sheet, theme, cx),
                Tab::Mentions => self.mentions_tab(sheet, theme, cx),
            })
            .into_any_element()
    }

    /// "Character · in 9 of 12 chapters".
    fn about(&self, sheet: &Sheet) -> String {
        let mut line = kind_info(sheet.kind).0.to_string();
        if let Some(path) = sheet.path.as_deref()
            && !self.study.chapters.is_empty()
        {
            let row = self.study.row(path);
            let present = row.iter().filter(|n| **n > 0).count();
            line.push_str(&match present {
                0 => " · not in the writing yet".to_string(),
                n if n == row.len() => format!(" · in all {n} chapters"),
                n => format!(" · in {n} of {} chapters", row.len()),
            });
        }
        line
    }

    /// The name, what it is and where, and the summary; and any question
    /// about it (deleting, a rename to carry into the writing).
    fn entry_head(&self, sheet: &Sheet, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let confirm = sheet.confirming.then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(10.))
                .bg(c.fill)
                .child(div().flex_1().child(format!(
                    "Delete “{}”? This can't be undone.",
                    sheet.saved.name
                )))
                .child(
                    crate::ui::button(
                        "cancel-delete",
                        None,
                        "Cancel",
                        ButtonKind::Ghost,
                        true,
                        theme,
                    )
                    .on_click(cx.listener(|screen, _, _, cx| {
                        if let Some(sheet) = &mut screen.sheet {
                            sheet.confirming = false;
                        }
                        cx.notify();
                    })),
                )
                .child(
                    crate::ui::button(
                        "confirm-delete",
                        None,
                        "Delete",
                        ButtonKind::Secondary,
                        true,
                        theme,
                    )
                    .text_color(c.destructive)
                    .on_click(cx.listener(|screen, _, _, cx| screen.delete(cx))),
                )
        });

        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(confirm)
            .children(self.rename_panel(sheet, theme, cx))
            .child(
                div()
                    .font_family(theme::SERIF)
                    .text_size(px(30.))
                    .line_height(px(38.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(c.heading_foreground)
                    .child(sheet.name.clone()),
            )
            .child(div().meta(theme).child(self.about(sheet)))
            .child(
                div()
                    .pt(px(6.))
                    .font_family(theme::SERIF)
                    .text_size(px(16.))
                    .line_height(px(25.))
                    .text_color(c.reading_foreground)
                    .child(sheet.summary.clone()),
            )
            .into_any_element()
    }

    /// After a rename: which writings still use the old name, one sentence
    /// changed to show it, and whether to change them all.
    fn rename_panel(
        &self,
        sheet: &Sheet,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let r = self
            .renamed
            .as_ref()
            .filter(|r| sheet.path.as_deref() == Some(r.path.as_str()))?;
        let c = theme.colors();
        let mentions: usize = r.writings.iter().map(|(.., n)| n).sum();
        let mut list = div().flex().flex_col().gap(px(2.));
        for (name, _, n) in r.writings.iter().take(6) {
            list = list.child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(div().flex_1().truncate().child(crate::trash::label(name)))
                    .child(div().meta(theme).child(n.to_string())),
            );
        }
        if r.writings.len() > 6 {
            list = list.child(
                div()
                    .meta(theme)
                    .child(format!("and {} more", r.writings.len() - 6)),
            );
        }
        let example = r.example.as_ref().map(|sentence| {
            // The sentence with the old name struck through and the new one beside it.
            let mut line = div()
                .font_family(theme::SERIF)
                .text_size(px(14.))
                .line_height(px(22.))
                .text_color(c.reading_foreground);
            let mut rest = sentence.as_str();
            while let Some(at) = rest.find(&r.from) {
                line = line
                    .child(rest[..at].to_string())
                    .child(
                        div()
                            .line_through()
                            .text_color(c.muted_foreground)
                            .child(r.from.clone()),
                    )
                    .child(
                        div()
                            .px(px(2.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(r.to.clone()),
                    );
                rest = &rest[at + r.from.len()..];
            }
            line.child(rest.to_string())
        });
        let kept: Vec<&String> = r
            .aliases
            .iter()
            .filter(|a| r.from.contains(a.as_str()))
            .collect();
        let mut fine = String::new();
        if let Some(alias) = kept.first() {
            fine.push_str(&format!("“{alias}” stays as it is: it's another name. "));
        }
        fine.push_str("Each writing changed keeps its old version in its history.");
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .p(px(14.))
                .rounded(px(12.))
                .bg(c.fill)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(icon(IconName::Replace, 14., 1.6).text_color(c.muted_foreground))
                        .child(format!("{} → {}", r.from, r.to)),
                )
                .child(format!(
                    "“{}” appears {} in {}. Change {} too?",
                    r.from,
                    times(mentions),
                    plural(r.writings.len(), "writing"),
                    if mentions == 1 { "it" } else { "them" }
                ))
                .child(list)
                .children(example)
                .child(div().meta(theme).child(fine))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(6.))
                        .child(
                            crate::ui::button(
                                "rename-only",
                                None,
                                "Rename the entry only",
                                ButtonKind::Ghost,
                                true,
                                theme,
                            )
                            .on_click(cx.listener(
                                |screen, _, _, cx| {
                                    screen.renamed = None;
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            crate::ui::button(
                                "rename-writing",
                                None,
                                format!("Change {}", plural(mentions, "mention")),
                                ButtonKind::Primary,
                                true,
                                theme,
                            )
                            .on_click(cx.listener(|screen, _, _, cx| screen.replace_renamed(cx))),
                        ),
                )
                .into_any_element(),
        )
    }

    fn tabs(&self, sheet: &Sheet, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let foreground = c.foreground;
        let total = sheet.path.as_deref().map_or(0, |p| self.study.total(p));
        let mut tabs = div()
            .flex()
            .items_end()
            .gap(px(20.))
            .border_b_1()
            .border_color(c.border);
        for (tab, label) in [
            (Tab::Sheet, "Sheet".to_string()),
            (Tab::Mentions, format!("Mentions {total}")),
        ] {
            let on = self.tab == tab;
            tabs = tabs.child(
                div()
                    .id(id_for("entry-tab", &label))
                    .pb(px(8.))
                    .mb(px(-1.))
                    .cursor_pointer()
                    .border_b_2()
                    .border_color(if on {
                        gpui::Hsla::from(c.foreground)
                    } else {
                        gpui::transparent_black()
                    })
                    .text_color(if on { c.foreground } else { c.muted_foreground })
                    .hover(move |s| s.text_color(foreground))
                    .child(label)
                    .on_click(cx.listener(move |screen, _, _, cx| {
                        screen.tab = tab;
                        cx.notify();
                    })),
            );
        }
        tabs.into_any_element()
    }

    /// A row of the sheet: a small label on the left, the words on the
    /// right, and (on hover) a way to remove it.
    fn sheet_row(
        &self,
        id: SharedString,
        left: AnyElement,
        right: &Entity<TextField>,
        remove: Option<(bool, usize)>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors();
        let foreground = c.foreground;
        let remove = remove.map(|(relationship, i)| {
            div()
                .id(SharedString::from(format!("{id}-remove")))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(24.))
                .rounded_full()
                .cursor_pointer()
                .opacity(0.)
                .group_hover(id.clone(), |s| s.opacity(1.))
                .hover(move |s| s.text_color(foreground))
                .child(icon(IconName::X, 13., 1.6).text_color(c.muted_foreground))
                .on_click(cx.listener(move |screen, _, _, cx| {
                    if let Some(sheet) = &mut screen.sheet {
                        let rows = if relationship {
                            &mut sheet.relationships
                        } else {
                            &mut sheet.fields
                        };
                        if i < rows.len() {
                            rows.remove(i);
                        }
                    }
                    cx.notify();
                }))
        });
        div()
            .group(id)
            .flex()
            .items_start()
            .gap(px(16.))
            .py(px(8.))
            .border_b_1()
            .border_color(c.border)
            .child(
                div()
                    .w(px(120.))
                    .flex_none()
                    .pt(px(3.))
                    .text_size(px(12.))
                    .text_color(c.muted_foreground)
                    .child(left),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_family(theme::SERIF)
                    .text_size(px(15.))
                    .line_height(px(23.))
                    .text_color(c.reading_foreground)
                    .child(right.clone()),
            )
            .children(remove)
            .into_any_element()
    }

    fn sheet_tab(&self, sheet: &Sheet, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let foreground = c.foreground;
        let mut rows: Vec<AnyElement> = vec![self.sheet_row(
            "row-aliases".into(),
            "also called".into_any_element(),
            &sheet.aliases,
            None,
            theme,
            cx,
        )];
        for (i, (key, value)) in sheet.fields.iter().enumerate() {
            rows.push(self.sheet_row(
                format!("row-field-{i}").into(),
                key.clone().into_any_element(),
                value,
                Some((false, i)),
                theme,
                cx,
            ));
        }
        // A connection reads the same way: "rival" on the left, who on the right.
        for (i, (to, kind)) in sheet.relationships.iter().enumerate() {
            rows.push(self.sheet_row(
                format!("row-connection-{i}").into(),
                kind.clone().into_any_element(),
                to,
                Some((true, i)),
                theme,
                cx,
            ));
        }
        let add = |id: &'static str, text: &'static str| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(c.muted_foreground)
                .cursor_pointer()
                .hover(move |s| s.text_color(foreground))
                .child(icon(IconName::Plus, 12., 1.6).text_color(c.muted_foreground))
                .child(text)
        };
        let adds =
            div()
                .flex()
                .gap(px(18.))
                .pt(px(4.))
                .child(add("add-field", "Add a field").on_click(
                    cx.listener(|screen, _, window, cx| screen.add_row(false, window, cx)),
                ))
                .child(add("add-connection", "Add a connection").on_click(
                    cx.listener(|screen, _, window, cx| screen.add_row(true, window, cx)),
                ));

        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .children(self.draft_panel(sheet, theme, cx))
            .children(rows)
            .child(adds)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .pt(px(22.))
                    .child(label(theme, "Notes"))
                    .child(
                        div()
                            .font_family(theme::SERIF)
                            .text_size(px(15.))
                            .line_height(px(24.))
                            .text_color(c.reading_foreground)
                            .child(sheet.notes.clone()),
                    ),
            )
            .into_any_element()
    }

    /// Drafting from the writing: the offer, the wait, then each suggestion
    /// to keep or discard.
    fn draft_panel(
        &self,
        sheet: &Sheet,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let c = theme.colors();
        let path = sheet.path.as_deref()?;
        let drafting = self.drafting.as_ref().filter(|d| d.path == path);
        let Some(drafting) = drafting else {
            let empty = sheet.empty_fields(cx).len()
                + usize::from(sheet.summary.read(cx).text().trim().is_empty());
            let mentions = self.study.total(path);
            if empty == 0 || mentions == 0 || !crate::ai::available() {
                return None;
            }
            return Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .pb(px(6.))
                    .child(
                        crate::ui::button(
                            "draft-entry",
                            Some(IconName::Sparkles),
                            format!("Draft what's empty from {}", plural(mentions, "mention")),
                            ButtonKind::Ghost,
                            true,
                            theme,
                        )
                        .ml(px(-10.))
                        .text_color(c.muted_foreground)
                        .on_click(cx.listener(|screen, _, _, cx| screen.draft_with_ai(cx))),
                    )
                    .into_any_element(),
            );
        };
        let body: AnyElement = match &drafting.suggestions {
            None => div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_color(c.muted_foreground)
                .child(icon(IconName::Sparkles, 14., 1.6).text_color(c.muted_foreground))
                .child("Reading what the writing says…")
                .into_any_element(),
            Some(suggestions) => {
                let rows: Vec<AnyElement> = suggestions
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .py(px(8.))
                            .border_t_1()
                            .border_color(c.border)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .text_size(px(12.))
                                            .text_color(c.muted_foreground)
                                            .child(s.label()),
                                    )
                                    .child(
                                        crate::ui::button(
                                            ("keep-suggestion", i),
                                            Some(IconName::Check),
                                            "Keep",
                                            ButtonKind::Secondary,
                                            true,
                                            theme,
                                        )
                                        .on_click(
                                            cx.listener(move |screen, _, window, cx| {
                                                screen.settle(i, true, window, cx)
                                            }),
                                        ),
                                    )
                                    .child(
                                        crate::ui::button(
                                            ("discard-suggestion", i),
                                            None,
                                            "Discard",
                                            ButtonKind::Ghost,
                                            true,
                                            theme,
                                        )
                                        .on_click(
                                            cx.listener(move |screen, _, window, cx| {
                                                screen.settle(i, false, window, cx)
                                            }),
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .font_family(theme::SERIF)
                                    .text_size(px(15.))
                                    .line_height(px(23.))
                                    .child(s.value.clone()),
                            )
                            .into_any_element()
                    })
                    .collect();
                let n = suggestions.len();
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .pb(px(6.))
                            .child(icon(IconName::Sparkles, 14., 1.6).text_color(c.primary))
                            .child(
                                div()
                                    .flex_1()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(format!("Drafted from the writing: {}", plural(n, "suggestion"))),
                            )
                            .child(
                                crate::ui::button("discard-all", None, "Discard all", ButtonKind::Ghost, true, theme)
                                    .on_click(cx.listener(|screen, _, window, cx| screen.settle_all(false, window, cx))),
                            )
                            .child(
                                crate::ui::button(
                                    "keep-all",
                                    None,
                                    format!("Keep all {n}"),
                                    ButtonKind::Primary,
                                    true,
                                    theme,
                                )
                                .on_click(cx.listener(|screen, _, window, cx| screen.settle_all(true, window, cx))),
                            ),
                    )
                    .children(rows)
                    .child(div().meta(theme).pt(px(4.)).child(
                        "Drawn only from the passages that name this entry. Kept lines are saved with the entry.",
                    ))
                    .into_any_element()
            }
        };
        Some(
            div()
                .p(px(14.))
                .mb(px(8.))
                .rounded(px(12.))
                .bg(c.fill)
                .child(body)
                .into_any_element(),
        )
    }

    fn mentions_tab(&self, sheet: &Sheet, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let Some(path) = sheet.path.as_deref() else {
            return div()
                .text_color(c.muted_foreground)
                .child("Save the entry to see where the writing names it.")
                .into_any_element();
        };
        if self.binder.is_none() {
            return div()
                .text_color(c.muted_foreground)
                .child("Choose a binder to see where its writing names this entry.")
                .into_any_element();
        }
        let Some(found) = self.mentions.as_ref().filter(|m| m.path == path) else {
            return div()
                .text_color(c.muted_foreground)
                .child("Looking through the writing…")
                .into_any_element();
        };
        let name = sheet.saved.name.clone();
        let total: usize = found.writings.iter().map(|w| w.count).sum();
        if total == 0 {
            return div()
                .text_color(c.muted_foreground)
                .child(format!(
                    "Nothing in {} names {name} yet.",
                    self.binder.clone().unwrap_or_default()
                ))
                .into_any_element();
        }

        // How often each spelling is used.
        let mut spellings: Vec<(String, usize)> = Vec::new();
        for snippet in found.writings.iter().flat_map(|w| &w.snippets) {
            for part in snippet.parts.iter().filter(|p| p.hit) {
                match spellings.iter_mut().find(|(s, _)| *s == part.text) {
                    Some((_, n)) => *n += 1,
                    None => spellings.push((part.text.clone(), 1)),
                }
            }
        }
        spellings.sort_by_key(|s| std::cmp::Reverse(s.1));
        let mut line = format!(
            "{} in {}",
            times(total),
            plural(found.writings.len(), "chapter")
        );
        if spellings.len() > 1 {
            let each: Vec<String> = spellings.iter().map(|(s, n)| format!("{s} {n}")).collect();
            line.push_str(&format!(", as {}", each.join(", ")));
        }
        line.push('.');
        let mut page = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(div().meta(theme).child(line));

        // Likely typos of the name: a line each, to fix or leave.
        let ignored = Self::ignored(cx);
        let link = |id: SharedString, text: String, colour: gpui::Hsla| {
            div()
                .id(id)
                .cursor_pointer()
                .text_color(colour)
                .hover(|s| s.underline())
                .child(text)
        };
        let near: Vec<AnyElement> = found
            .near
            .iter()
            .filter(|n| !ignored.contains(&n.word))
            .enumerate()
            .map(|(i, near)| {
                let (fix, skip) = (near.clone(), near.word.clone());
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .meta(theme)
                    .child(format!(
                        "“{}” turns up {}, probably {}.",
                        near.word,
                        times(near.count),
                        near.meant
                    ))
                    .child(
                        link(
                            format!("fix-typo-{i}").into(),
                            "Fix".into(),
                            c.primary.into(),
                        )
                        .on_click(
                            cx.listener(move |screen, _, _, cx| screen.fix_near_miss(&fix, cx)),
                        ),
                    )
                    .child("·")
                    .child(
                        link(
                            format!("ignore-typo-{i}").into(),
                            "Leave it".into(),
                            c.muted_foreground.into(),
                        )
                        .on_click(cx.listener(move |screen, _, _, cx| screen.ignore(&skip, cx))),
                    )
                    .into_any_element()
            })
            .collect();
        if !near.is_empty() {
            page = page.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .mt(px(-10.))
                    .children(near),
            );
        }

        let order: Vec<&String> = self.study.chapters.iter().collect();
        for writing in &found.writings {
            if writing.snippets.is_empty() {
                continue;
            }
            let title = match order.iter().position(|n| **n == writing.name) {
                Some(i) => self.study.chapter_title(i),
                None => crate::trash::label(&writing.name),
            };
            let open = writing.name.clone();
            let mut group = div().flex().flex_col().gap(px(2.)).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .pb(px(4.))
                    .child(label(theme, title).flex_1())
                    .child(div().meta(theme).child(writing.count.to_string())),
            );
            for (j, snippet) in writing.snippets.iter().enumerate() {
                let fill = c.fill;
                // The sentence as one paragraph, the name in it in bold.
                let mut plain = String::new();
                let mut highlights = Vec::new();
                for part in &snippet.parts {
                    let start = plain.len();
                    plain.push_str(&part.text);
                    if part.hit {
                        highlights.push((
                            start..plain.len(),
                            gpui::HighlightStyle {
                                font_weight: Some(FontWeight::SEMIBOLD),
                                ..Default::default()
                            },
                        ));
                    }
                }
                let open = open.clone();
                group = group.child(
                    div()
                        .id(SharedString::from(format!("snippet-{}-{j}", writing.name)))
                        .ml(px(-10.))
                        .px(px(10.))
                        .py(px(5.))
                        .rounded(px(8.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(fill))
                        .font_family(theme::SERIF)
                        .text_size(px(14.5))
                        .line_height(px(22.))
                        .text_color(c.reading_foreground)
                        .on_click(cx.listener(move |screen, _, _, cx| {
                            if screen.save(cx) {
                                cx.emit(CodexEvent::Open(open.clone()));
                            }
                        }))
                        .child(gpui::StyledText::new(plain).with_highlights(highlights)),
                );
            }
            page = page.child(group);
        }

        page.into_any_element()
    }
}
