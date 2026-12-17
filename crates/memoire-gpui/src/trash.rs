//! Recently deleted, a page in Home's place with the library beside it: what
//! was deleted, put back or gone for good. Deleting forever is the one thing
//! in the app that can't be undone, so it asks first, in a bar at the foot of
//! the page, with Cancel as the default.
//!
//! Keys: ↑ ↓ pick an item, ↵ puts it back, ⌫ deletes it forever (after
//! asking), Esc goes back. While asking, Tab moves between Cancel and Delete
//! and ↵ presses the one lit.

use gpui::{
    AnyElement, App, BorrowAppContext, Context, EventEmitter, FocusHandle, Focusable, FontWeight,
    Hsla, InteractiveElement, IntoElement, KeyBinding, ParentElement, Render, ScrollHandle,
    StatefulInteractiveElement, Styled, Window, actions, div, prelude::*, px,
};
use memoire_core::trash::{self, RETENTION_DAYS, TrashEntry, TrashKind};
use std::path::PathBuf;

use crate::icons::{IconName, icon};
use crate::theme::{self, Theme};
use crate::ui::{Chrome, Tooltip, capsule};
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
    /// Back to where the writer came from.
    Close,
}

/// What waits on a "delete forever" answer.
#[derive(Clone)]
enum Confirm {
    One(TrashEntry),
    All,
}

pub struct TrashScreen {
    content_dir: PathBuf,
    entries: Vec<TrashEntry>,
    selected: usize,
    /// The row under the pointer, which shows its buttons too.
    hovered: Option<usize>,
    confirming: Option<Confirm>,
    /// While asking: whether Delete, not Cancel, is the lit button.
    armed: bool,
    /// The last thing done, said in the footer.
    notice: Option<String>,
    scroll: ScrollHandle,
    focus: FocusHandle,
}

impl EventEmitter<TrashEvent> for TrashScreen {}

/// Takes an item out of the trash to where it was, its versions with it:
/// what to tell the writer, either way.
pub fn put_back(
    content_dir: &std::path::Path,
    entry: &TrashEntry,
    cx: &mut App,
) -> Result<String, String> {
    let name = label(&entry.original_path);
    match trash::restore(content_dir, &entry.id) {
        Ok(path) => {
            // Its versions come back with it, under the name it came back as.
            cx.update_global::<Versions, _>(|versions, _| {
                versions.update(|history| trash::unstash_history(entry, &path, history))
            });
            Ok(if path == entry.original_path {
                format!("Put “{name}” back.")
            } else {
                format!(
                    "Put “{name}” back. The old name was taken, so it came back as “{}”.",
                    label(&path)
                )
            })
        }
        Err(error) => Err(format!("Couldn't put “{name}” back: {error}")),
    }
}

/// "Chapters/Draft.md" → "Draft".
pub fn label(path: &str) -> String {
    let base = path.rsplit('/').next().unwrap_or(path);
    base.strip_suffix(".md")
        .or_else(|| base.strip_suffix(".MD"))
        .unwrap_or(base)
        .to_string()
}

pub fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

impl TrashScreen {
    pub fn new(content_dir: PathBuf, cx: &mut Context<Self>) -> Self {
        let mut screen = Self {
            content_dir,
            entries: Vec::new(),
            selected: 0,
            hovered: None,
            confirming: None,
            armed: false,
            notice: None,
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
        };
        screen.refresh();
        screen
    }

    /// Reads the trash again: something was put back from elsewhere.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.refresh();
        cx.notify();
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
        self.notice = Some(match put_back(&self.content_dir, &entry, cx) {
            Ok(said) | Err(said) => said,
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
        } else if !self.entries.is_empty() {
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
        let lit = selected || self.hovered == Some(ix);
        let deleted = chrono::DateTime::from_timestamp(entry.deleted_at as i64, 0)
            .map(|t| crate::home::when(t.into()))
            .unwrap_or_default();
        let place = entry
            .original_path
            .rsplit_once('/')
            .map_or_else(|| "Home".to_string(), |(dir, _)| dir.replace('/', " › "));
        let mut detail = vec![place];
        if entry.kind == TrashKind::Folder {
            detail.push(plural(entry.item_count, "writing"));
        }
        let glyph = match entry.kind {
            TrashKind::Folder => IconName::Folder,
            TrashKind::File => IconName::FileText,
        };
        let busy = self.confirming.is_some();
        let actions = (lit && !busy).then(|| {
            let (destructive, muted) = (c.destructive, c.muted_foreground);
            let group: gpui::SharedString = format!("forever-{ix}").into();
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .child(
                    small_button(theme, ("back", ix), "Put back").on_click(cx.listener(
                        move |screen, _, _, cx| {
                            screen.selected = ix;
                            screen.put_back(ix, cx);
                        },
                    )),
                )
                .child(
                    div()
                        .id(("forever", ix))
                        .group(group.clone())
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(26.))
                        .rounded(px(6.))
                        .hover(move |s| s.bg(c.fill))
                        .cursor_pointer()
                        .child(
                            icon(IconName::Trash2, 14., 1.7)
                                .text_color(muted)
                                .group_hover(group, move |s| s.text_color(destructive)),
                        )
                        .tooltip(|_, cx| cx.new(|_| Tooltip("Delete forever…".into())).into())
                        .on_click(cx.listener(move |screen, _, _, cx| {
                            if let Some(entry) = screen.entries.get(ix).cloned() {
                                screen.selected = ix;
                                screen.ask(Confirm::One(entry), cx);
                            }
                        })),
                )
        });
        div()
            .id(ix)
            .flex()
            .items_center()
            .gap(px(12.))
            .h(px(48.))
            .px(px(12.))
            .rounded(px(8.))
            .when(selected, |r| r.bg(c.selection))
            .when(!selected && lit, |r| r.bg(c.fill))
            .on_hover(cx.listener(move |screen, hovered: &bool, _, cx| {
                let now = if *hovered {
                    Some(ix)
                } else if screen.hovered == Some(ix) {
                    None
                } else {
                    screen.hovered
                };
                if now != screen.hovered {
                    screen.hovered = now;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(30.))
                    .rounded(px(7.))
                    .bg(c.fill)
                    .child(icon(glyph, 15., 1.6).text_color(c.muted_foreground)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(label(&entry.original_path)),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(c.muted_foreground)
                            .child(detail.join(" · ")),
                    ),
            )
            .children(actions)
            .when(!lit || busy, |r| {
                r.child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(c.muted_foreground)
                        .child(deleted),
                )
            })
            .on_click(cx.listener(move |screen, event: &gpui::ClickEvent, _, cx| {
                if screen.confirming.is_some() {
                    return;
                }
                screen.selected = ix;
                if event.click_count() == 2 {
                    screen.put_back(ix, cx);
                }
                cx.notify();
            }))
            .into_any_element()
    }

    /// The question at the foot of the page, or what was just done.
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

    fn top_bar(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let l = theme.layout();
        let empty = (!self.entries.is_empty()).then(|| {
            let (foreground, muted) = (c.foreground, c.muted_foreground);
            capsule(theme).child(
                div()
                    .id("empty")
                    .group("empty")
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(l.control_height))
                    .px(px(12.))
                    .rounded_full()
                    .text_color(c.muted_foreground)
                    .hover(move |s| s.text_color(foreground))
                    .cursor_pointer()
                    .child(
                        icon(IconName::Trash2, 14., 1.7)
                            .text_color(muted)
                            .group_hover("empty", move |s| s.text_color(foreground)),
                    )
                    .child("Empty trash…")
                    .on_click(cx.listener(|screen, _, _, cx| screen.ask(Confirm::All, cx))),
            )
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(l.toolbar_height))
            .pl(px(l.toolbar_pad_left))
            .pr(px(l.toolbar_pad_right))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Recently deleted"),
            )
            .child(
                div()
                    .flex_1()
                    .ml(px(6.))
                    .text_size(px(12.))
                    .text_color(c.muted_foreground)
                    .child(plural(self.entries.len(), "item")),
            )
            .children(empty)
            .into_any_element()
    }

    /// The bar at the foot: the question with its answers, or the notice.
    fn footer(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = theme.colors();
        let (text, warn) = self.status()?;
        let mut bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .min_h(px(48.))
            .px(px(20.))
            .py(px(8.))
            .border_t_1()
            .border_color(c.hair)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(if warn {
                        c.destructive
                    } else {
                        c.muted_foreground
                    })
                    .child(text),
            );
        if self.confirming.is_some() {
            bar = bar
                .child(
                    button(theme, "cancel", "Cancel", Kind::Plain, !self.armed)
                        .on_click(cx.listener(|screen, _, _, cx| screen.answer(false, cx))),
                )
                .child(
                    button(
                        theme,
                        "confirm",
                        "Delete forever",
                        Kind::Destructive,
                        self.armed,
                    )
                    .on_click(cx.listener(|screen, _, _, cx| screen.answer(true, cx))),
                );
        }
        Some(bar.into_any_element())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Plain,
    Destructive,
}

/// A push button; `default` is the one ↵ presses.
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
        (Kind::Plain, _) => (c.fill.into(), c.foreground.into()),
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(28.))
        .min_w(px(76.))
        .px(px(12.))
        .rounded(px(7.))
        .bg(bg)
        .text_color(fg)
        .when(default, |b| b.font_weight(FontWeight::MEDIUM))
        // The lit plain button wears the accent ring, so ↵'s target shows.
        .when(default && kind == Kind::Plain, |b| {
            b.border_1().border_color(c.primary)
        })
        .hover(|b| b.opacity(0.88))
        .cursor_pointer()
        .child(label)
}

/// A row's own button.
fn small_button(
    theme: &Theme,
    id: impl Into<gpui::ElementId>,
    label: &'static str,
) -> gpui::Stateful<gpui::Div> {
    let c = theme.colors();
    let hover = c.primary_hover;
    div()
        .id(id)
        .flex()
        .items_center()
        .h(px(26.))
        .px(px(10.))
        .rounded(px(6.))
        .bg(c.primary)
        .text_color(c.primary_foreground)
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .hover(move |b| b.bg(hover))
        .cursor_pointer()
        .child(label)
}

impl Focusable for TrashScreen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TrashScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let c = theme.colors();
        let l = theme.layout();
        let body: AnyElement = if self.entries.is_empty() {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .pb(px(48.))
                .text_color(c.muted_foreground)
                .child(icon(IconName::Trash2, 28., 1.4).text_color(c.placeholder))
                .child(
                    div()
                        .text_size(px(15.))
                        .text_color(c.foreground)
                        .child("Nothing deleted"),
                )
                .child(format!(
                    "Deleted writings and folders stay here for {RETENTION_DAYS} days."
                ))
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
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .px(px(24.))
                .pb(px(24.))
                .child(
                    div()
                        .px(px(12.))
                        .pb(px(10.))
                        .text_size(px(12.))
                        .text_color(c.muted_foreground)
                        .child(format!(
                            "Kept for {RETENTION_DAYS} days, then gone for good."
                        )),
                )
                .children(rows)
                .into_any_element()
        };

        div()
            .id("trash")
            .key_context("Trash")
            .track_focus(&self.focus)
            .on_action(cx.listener(|screen, _: &Up, _, cx| screen.step(-1, cx)))
            .on_action(cx.listener(|screen, _: &Down, _, cx| screen.step(1, cx)))
            .on_action(cx.listener(Self::on_put_back))
            .on_action(cx.listener(Self::on_delete))
            .on_action(cx.listener(|screen, _: &Toggle, _, cx| {
                if screen.confirming.is_some() {
                    screen.armed = !screen.armed;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(Self::on_cancel))
            .lifted(&theme)
            .h_full()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(l.radius_group))
            .font_family(theme::system_ui())
            .text_size(px(13.))
            .line_height(px(18.))
            .text_color(c.foreground)
            .child(self.top_bar(&theme, cx))
            .child(body)
            .children(self.footer(&theme, cx))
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
