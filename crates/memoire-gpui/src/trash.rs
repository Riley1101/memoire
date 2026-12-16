//! Recently deleted (`trash-sheet.svelte`): what was deleted, put back or gone
//! for good. Deleting forever is the one thing in the app that can't be
//! undone, so it asks first, in the dialog's footer, with Cancel as the
//! default.
//!
//! Keys: ↑ ↓ pick an item, ↵ puts it back, ⌫ deletes it forever (after
//! asking), Esc closes. While asking, Tab moves between Cancel and Delete and
//! ↵ presses the one lit.

use gpui::{
    AnyElement, App, BorrowAppContext, Context, EventEmitter, FocusHandle, Focusable, Hsla,
    InteractiveElement, IntoElement, KeyBinding, ParentElement, Render, ScrollHandle,
    StatefulInteractiveElement, Styled, Window, actions, div, prelude::*, px,
};
use memoire_core::trash::{self, RETENTION_DAYS, TrashEntry, TrashKind};
use std::path::PathBuf;

use crate::icons::{IconName, icon};
use crate::theme::{self, Theme};
use crate::ui::Chrome;
use crate::versions::Versions;

actions!(trash, [Up, Down, PutBack, DeleteForever, Toggle, Cancel]);

pub fn bind_keys(cx: &mut App) {
    let context = Some("Trash");
    cx.bind_keys([
        KeyBinding::new("up", Up, context),
        KeyBinding::new("down", Down, context),
        KeyBinding::new("enter", PutBack, context),
        KeyBinding::new("backspace", DeleteForever, context),
        KeyBinding::new("delete", DeleteForever, context),
        KeyBinding::new("tab", Toggle, context),
        KeyBinding::new("shift-tab", Toggle, context),
        KeyBinding::new("left", Toggle, context),
        KeyBinding::new("right", Toggle, context),
        KeyBinding::new("escape", Cancel, context),
    ]);
}

pub enum TrashEvent {
    /// Something came back: the library needs reading again.
    Restored,
    Close,
}

/// What waits on a "delete forever" answer.
#[derive(Clone)]
enum Confirm {
    One(TrashEntry),
    All,
}

pub struct TrashSheet {
    content_dir: PathBuf,
    entries: Vec<TrashEntry>,
    selected: usize,
    confirming: Option<Confirm>,
    /// While asking: whether Delete, not Cancel, is the lit button.
    armed: bool,
    /// The last thing done, said in the footer.
    notice: Option<String>,
    scroll: ScrollHandle,
    focus: FocusHandle,
}

impl EventEmitter<TrashEvent> for TrashSheet {}

/// "Chapters/Draft.md" → "Draft".
fn label(path: &str) -> String {
    let base = path.rsplit('/').next().unwrap_or(path);
    base.strip_suffix(".md")
        .or_else(|| base.strip_suffix(".MD"))
        .unwrap_or(base)
        .to_string()
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

impl TrashSheet {
    pub fn new(content_dir: PathBuf, notice: Option<String>, cx: &mut Context<Self>) -> Self {
        let mut sheet = Self {
            content_dir,
            entries: Vec::new(),
            selected: 0,
            confirming: None,
            armed: false,
            notice,
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
        };
        sheet.refresh();
        sheet
    }

    fn refresh(&mut self) {
        self.entries = trash::list(&self.content_dir).unwrap_or_else(|error| {
            self.notice = Some(format!("Couldn't read the trash: {error}"));
            Vec::new()
        });
        self.selected = self.selected.min(self.entries.len().saturating_sub(1));
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.confirming.is_some() || self.entries.is_empty() {
            return;
        }
        let last = self.entries.len() as isize - 1;
        self.selected = (self.selected as isize + by).clamp(0, last) as usize;
        self.scroll.scroll_to_item(self.selected);
        cx.notify();
    }

    fn put_back(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(entry) = self.entries.get(ix).cloned() else {
            return;
        };
        let name = label(&entry.original_path);
        let restored = trash::restore(&self.content_dir, &entry.id);
        if let Ok(path) = &restored {
            // Its versions come back with it, under the name it came back as.
            cx.update_global::<Versions, _>(|versions, _| {
                versions.update(|history| trash::unstash_history(&entry, path, history))
            });
        }
        self.notice = Some(match restored {
            Ok(path) if path == entry.original_path => format!("Put “{name}” back."),
            Ok(path) => format!(
                "Put “{name}” back. The old name was taken, so it came back as “{}”.",
                label(&path)
            ),
            Err(error) => format!("Couldn't put “{name}” back: {error}"),
        });
        self.refresh();
        cx.emit(TrashEvent::Restored);
        cx.notify();
    }

    fn ask(&mut self, confirm: Confirm, cx: &mut Context<Self>) {
        self.confirming = Some(confirm);
        self.armed = false;
        self.notice = None;
        cx.notify();
    }

    fn answer(&mut self, delete: bool, cx: &mut Context<Self>) {
        let Some(confirm) = self.confirming.take() else {
            return;
        };
        if delete {
            self.notice = Some(match confirm {
                Confirm::One(entry) => match trash::purge(&self.content_dir, &entry.id) {
                    Ok(_) => {
                        cx.update_global::<Versions, _>(|versions, _| {
                            versions.update(|history| trash::forget_history(&entry.id, history))
                        });
                        format!("Deleted “{}” forever.", label(&entry.original_path))
                    }
                    Err(error) => format!("Couldn't delete that for good: {error}"),
                },
                Confirm::All => match trash::purge_all(&self.content_dir) {
                    Ok(n) => {
                        cx.update_global::<Versions, _>(|versions, _| {
                            versions.update(trash::forget_all_histories)
                        });
                        format!("Trash emptied: {} removed.", plural(n, "item"))
                    }
                    Err(error) => format!("Couldn't empty the trash: {error}"),
                },
            });
            self.refresh();
        }
        cx.notify();
    }

    fn on_put_back(&mut self, _: &PutBack, _: &mut Window, cx: &mut Context<Self>) {
        if self.confirming.is_some() {
            let armed = self.armed;
            self.answer(armed, cx);
        } else if self.entries.is_empty() {
            cx.emit(TrashEvent::Close);
        } else {
            self.put_back(self.selected, cx);
        }
    }

    fn on_delete(&mut self, _: &DeleteForever, _: &mut Window, cx: &mut Context<Self>) {
        if self.confirming.is_none()
            && let Some(entry) = self.entries.get(self.selected).cloned()
        {
            self.ask(Confirm::One(entry), cx);
        }
    }

    fn on_cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        if self.confirming.is_some() {
            self.answer(false, cx);
        } else {
            cx.emit(TrashEvent::Close);
        }
    }

    fn render_entry(
        &self,
        ix: usize,
        entry: &TrashEntry,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors();
        let selected = ix == self.selected;
        let deleted = chrono::DateTime::from_timestamp(entry.deleted_at as i64, 0)
            .map(|t| crate::home::when(t.into()))
            .unwrap_or_default();
        let mut detail: Vec<String> = entry
            .original_path
            .rsplit_once('/')
            .map(|(dir, _)| dir.to_string())
            .into_iter()
            .collect();
        if entry.kind == TrashKind::Folder {
            detail.push(plural(entry.item_count, "writing"));
        }
        detail.push(deleted);
        let glyph = match entry.kind {
            TrashKind::Folder => IconName::Folder,
            TrashKind::File => IconName::FileText,
        };
        div()
            .id(ix)
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(30.))
            .px(px(8.))
            .rounded(px(6.))
            .when(selected, |r| r.bg(c.selection))
            .child(
                icon(glyph, 14., 1.6)
                    .flex_none()
                    .text_color(c.muted_foreground),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(label(&entry.original_path)),
            )
            .child(
                div()
                    .flex_none()
                    .max_w(gpui::relative(0.5))
                    .truncate()
                    .text_size(px(12.))
                    .text_color(c.muted_foreground)
                    .child(detail.join(" · ")),
            )
            .on_click(cx.listener(move |sheet, event: &gpui::ClickEvent, _, cx| {
                if sheet.confirming.is_some() {
                    return;
                }
                sheet.selected = ix;
                if event.click_count() == 2 {
                    sheet.put_back(ix, cx);
                }
                cx.notify();
            }))
            .into_any_element()
    }

    /// The line above the buttons: a question, what just happened, or nothing.
    fn status(&self) -> Option<(String, bool)> {
        match &self.confirming {
            Some(Confirm::One(entry)) => Some((
                format!(
                    "Delete “{}” forever? This can’t be undone.",
                    label(&entry.original_path)
                ),
                true,
            )),
            Some(Confirm::All) => Some((
                format!(
                    "Delete {} forever? This can’t be undone.",
                    plural(self.entries.len(), "item")
                ),
                true,
            )),
            None => self.notice.clone().map(|n| (n, false)),
        }
    }

    fn render_buttons(&self, theme: &Theme, cx: &mut Context<Self>) -> gpui::Div {
        let row = div().flex().items_center().gap(px(8.));
        if self.confirming.is_some() {
            return row
                .child(div().flex_1())
                .child(
                    button(theme, "cancel", "Cancel", Kind::Plain, !self.armed)
                        .on_click(cx.listener(|sheet, _, _, cx| sheet.answer(false, cx))),
                )
                .child(
                    button(
                        theme,
                        "confirm",
                        "Delete forever",
                        Kind::Destructive,
                        self.armed,
                    )
                    .on_click(cx.listener(|sheet, _, _, cx| sheet.answer(true, cx))),
                );
        }
        if self.entries.is_empty() {
            return row.child(div().flex_1()).child(
                button(theme, "done", "Done", Kind::Primary, true)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(TrashEvent::Close))),
            );
        }
        row.child(
            button(theme, "empty", "Empty trash…", Kind::Plain, false)
                .on_click(cx.listener(|sheet, _, _, cx| sheet.ask(Confirm::All, cx))),
        )
        .child(div().flex_1())
        .child(
            button(theme, "forever", "Delete…", Kind::Plain, false).on_click(cx.listener(
                |sheet, _, _, cx| {
                    if let Some(entry) = sheet.entries.get(sheet.selected).cloned() {
                        sheet.ask(Confirm::One(entry), cx);
                    }
                },
            )),
        )
        .child(
            button(theme, "back", "Put back", Kind::Primary, true)
                .on_click(cx.listener(|sheet, _, _, cx| sheet.put_back(sheet.selected, cx))),
        )
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Plain,
    Primary,
    Destructive,
}

/// A push button, the way a Mac sheet has them; `default` is the one ↵ presses.
fn button(
    theme: &Theme,
    id: &'static str,
    label: &'static str,
    kind: Kind,
    default: bool,
) -> gpui::Stateful<gpui::Div> {
    let c = theme.colors();
    let (bg, fg): (Hsla, Hsla) = match (kind, default) {
        (Kind::Destructive, true) => (c.destructive.into(), c.destructive_foreground.into()),
        (Kind::Destructive, false) => (c.fill.into(), c.destructive.into()),
        (Kind::Primary, true) => (c.primary.into(), c.primary_foreground.into()),
        _ => (c.fill.into(), c.foreground.into()),
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(26.))
        .min_w(px(72.))
        .px(px(12.))
        .rounded(px(6.))
        .bg(bg)
        .text_color(fg)
        .text_size(px(13.))
        .when(default, |b| b.font_weight(gpui::FontWeight::MEDIUM))
        .hover(|b| b.opacity(0.88))
        .child(label)
}

impl Focusable for TrashSheet {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TrashSheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let c = theme.colors();
        let list: AnyElement = if self.entries.is_empty() {
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .h(px(120.))
                .text_color(c.muted_foreground)
                .child(icon(IconName::Trash2, 20., 1.5).text_color(c.muted_foreground))
                .child("Nothing deleted")
                .into_any_element()
        } else {
            let rows: Vec<AnyElement> = self
                .entries
                .iter()
                .enumerate()
                .map(|(ix, entry)| self.render_entry(ix, entry, &theme, cx))
                .collect();
            div()
                .id("trash-list")
                .max_h(window.viewport_size().height * 0.5)
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .p(px(4.))
                .children(rows)
                .into_any_element()
        };
        let status = self.status().map(|(text, warn)| {
            div()
                .text_size(px(12.))
                .text_color(if warn {
                    c.destructive
                } else {
                    c.muted_foreground
                })
                .child(text)
        });

        div()
            .id("trash")
            .key_context("Trash")
            .track_focus(&self.focus)
            .on_action(cx.listener(|sheet, _: &Up, _, cx| sheet.step(-1, cx)))
            .on_action(cx.listener(|sheet, _: &Down, _, cx| sheet.step(1, cx)))
            .on_action(cx.listener(Self::on_put_back))
            .on_action(cx.listener(Self::on_delete))
            .on_action(cx.listener(|sheet, _: &Toggle, _, cx| {
                if sheet.confirming.is_some() {
                    sheet.armed = !sheet.armed;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(Self::on_cancel))
            .occlude()
            .flex()
            .flex_col()
            .gap(px(12.))
            .w(px(440.))
            .max_w_full()
            .p(px(16.))
            .rounded(px(12.))
            .glass(&theme)
            .bg(c.glass_solid)
            .text_size(px(13.))
            .line_height(px(18.))
            .child(
                div()
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Recently deleted"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(c.muted_foreground)
                            .child(format!(
                                "Kept for {RETENTION_DAYS} days, then gone for good."
                            )),
                    ),
            )
            .child(div().well(&theme).rounded(px(8.)).child(list))
            .children(status)
            .child(self.render_buttons(&theme, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_drop_folder_and_extension() {
        assert_eq!(label("Chapters/Draft.md"), "Draft");
        assert_eq!(label("Notes"), "Notes");
        assert_eq!(plural(1, "item"), "1 item");
        assert_eq!(plural(3, "writing"), "3 writings");
    }
}
