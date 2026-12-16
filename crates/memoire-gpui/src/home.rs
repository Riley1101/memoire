//! Home: the writing you were in, to pick up again, then the ones before it.
//! Typing anywhere finds a writing by title; arrows move, Enter opens.

use chrono::{DateTime, Local};
use gpui::{
    App, BorrowAppContext, Context, FocusHandle, Focusable, FontWeight, IntoElement, KeyDownEvent,
    ParentElement, Render, ScrollHandle, SharedString, Styled, WeakEntity, Window, div,
    linear_color_stop, linear_gradient, prelude::*, px,
};
use std::rc::Rc;

use crate::editor;
use crate::library::{Library, Writing};
use crate::shell::Shell;
use crate::store::Store;
use crate::theme::{self, Flavour};
use crate::ui::Chrome;
use crate::versions::Versions;

/// Recent writings shown under Continue before "All writings".
const RECENT: usize = 5;

pub struct HomeScreen {
    library: Rc<Library>,
    shell: WeakEntity<Shell>,
    focus: FocusHandle,
    /// What the writer has typed to find a writing.
    query: String,
    /// One binder's writings instead of the recent ones.
    binder: Option<String>,
    /// Every writing rather than the recent few.
    show_all: bool,
    /// The highlighted entry: Continue first, then the list.
    selected: usize,
    rows: ScrollHandle,
    /// The Continue writing's last words, read once per writing.
    excerpt: Option<(String, String)>,
}

impl HomeScreen {
    pub fn new(library: Rc<Library>, shell: WeakEntity<Shell>, cx: &mut Context<Self>) -> Self {
        Self {
            library,
            shell,
            focus: cx.focus_handle(),
            query: String::new(),
            binder: None,
            show_all: false,
            selected: 0,
            rows: ScrollHandle::new(),
            excerpt: None,
        }
    }

    pub fn set_library(&mut self, library: Rc<Library>, cx: &mut Context<Self>) {
        self.library = library;
        self.excerpt = None;
        self.selected = 0;
        cx.notify();
    }

    /// Shows every writing, or one binder's, and starts a fresh search.
    pub fn show(&mut self, binder: Option<String>, cx: &mut Context<Self>) {
        self.binder = binder;
        self.query.clear();
        self.show_all = false;
        self.selected = 0;
        cx.notify();
    }

    /// The binder being shown, if not every writing.
    pub fn binder(&self) -> Option<&str> {
        self.binder.as_deref()
    }

    /// The writing to continue, then the list under it.
    fn entries(&self, store: &Store) -> (Option<&Writing>, Vec<&Writing>) {
        let library = &self.library;
        let in_binder = |w: &&Writing| self.binder.is_none() || w.binder == self.binder;
        if !self.query.is_empty() {
            // Titles that start with what was typed first, then any that
            // contain it.
            let query = self.query.to_lowercase();
            let mut found: Vec<(bool, &Writing)> = library
                .writings
                .iter()
                .filter(in_binder)
                .filter_map(|w| {
                    let title = w.title().to_lowercase();
                    title
                        .contains(&query)
                        .then(|| (!title.starts_with(&query), w))
                })
                .collect();
            found.sort_by_key(|(later, _)| *later);
            return (None, found.into_iter().map(|(_, w)| w).collect());
        }
        if self.binder.is_some() {
            return (None, library.writings.iter().filter(in_binder).collect());
        }
        // `lastWriting` is the one the writer last had open; the most
        // recently edited stands in when it's gone.
        let resume = store
            .get("lastWriting")
            .and_then(|name| library.find(name))
            .or(library.writings.first());
        let rest = library
            .writings
            .iter()
            .filter(|w| resume.is_none_or(|r| r.name != w.name))
            .take(if self.show_all { usize::MAX } else { RECENT })
            .collect();
        (resume, rest)
    }

    fn open(&self, writing: &Writing, window: &mut Window, cx: &mut App) {
        let (path, name) = (writing.path.clone(), writing.name.clone());
        self.shell
            .update(cx, |shell, cx| shell.open(path, name, window, cx))
            .ok();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (resume, list) = self.entries(cx.global::<Store>());
        let count = resume.iter().count() + list.len();
        let keystroke = &event.keystroke;
        let m = &keystroke.modifiers;
        match keystroke.key.as_str() {
            "up" => self.selected = self.selected.saturating_sub(1),
            "down" => self.selected = (self.selected + 1).min(count.saturating_sub(1)),
            "enter" => {
                let target = resume.into_iter().chain(list).nth(self.selected);
                if let Some(writing) = target {
                    self.open(writing, window, cx);
                }
                return;
            }
            "escape" if !self.query.is_empty() => self.query.clear(),
            "escape" => self.binder = None,
            "backspace" => {
                self.query.pop();
            }
            _ => match &keystroke.key_char {
                Some(typed) if !(m.control || m.platform || m.alt) => {
                    self.query.push_str(typed);
                    self.selected = 0;
                }
                _ => return,
            },
        }
        if !matches!(keystroke.key.as_str(), "up" | "down") {
            self.selected = 0;
        }
        // Continue sits above the scrolling rows.
        let first_row = usize::from(self.query.is_empty() && self.binder.is_none());
        if let Some(row) = self.selected.checked_sub(first_row) {
            self.rows.scroll_to_item(row);
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Focusable for HomeScreen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// When, as a person says it: "40 min ago", "yesterday", "Monday", "Dec 9".
pub fn when(time: std::time::SystemTime) -> String {
    let then: DateTime<Local> = time.into();
    let now = Local::now();
    let minutes = (now - then).num_minutes();
    let days = (now.date_naive() - then.date_naive()).num_days();
    match () {
        _ if minutes < 1 => "just now".into(),
        _ if minutes < 60 => format!("{minutes} min ago"),
        _ if days == 0 && minutes < 120 => "an hour ago".into(),
        _ if days == 0 => format!("{} hours ago", minutes / 60),
        _ if days == 1 => "yesterday".into(),
        _ if days < 7 => then.format("%A").to_string(),
        _ if then.format("%Y").to_string() == now.format("%Y").to_string() => {
            then.format("%b %-d").to_string()
        }
        _ => then.format("%b %-d, %Y").to_string(),
    }
}

impl Render for HomeScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let c = theme.colors();
        let l = theme.layout();
        // The Continue writing's last lines, read when it changes: from its
        // current version, as opening it would read it, else the file.
        let resume = self
            .entries(cx.global::<Store>())
            .0
            .map(|w| (w.name.clone(), w.path.clone()));
        if let Some((name, path)) = resume
            && self.excerpt.as_ref().is_none_or(|(read, _)| *read != name)
        {
            let text = cx
                .update_global::<Versions, _>(|versions, _| versions.current(&name))
                .or_else(|| std::fs::read_to_string(&path).ok())
                .unwrap_or_default();
            self.excerpt = Some((name, editor::last_words(&text)));
        }
        let store = cx.global::<Store>();
        let (resume, list) = self.entries(store);

        let label = |left: AnyLabel, right: &'static str| {
            div()
                .flex()
                .justify_between()
                .mb(px(14.))
                .text_size(px(12.))
                .text_color(c.muted_foreground)
                .child(left)
                .child(div().text_color(c.placeholder).child(right))
        };
        let body = if theme.flavour == Flavour::Paper {
            c.paper_body
        } else {
            c.reading_foreground
        };
        let mut column = div()
            .w(px(600.))
            .max_w_full()
            .h_full()
            .pt(px(96.))
            .pb(px(32.))
            .flex()
            .flex_col();

        let mut index = 0;
        if let Some(writing) = resume {
            let excerpt = self
                .excerpt
                .as_ref()
                .map(|(_, e)| e.clone())
                .unwrap_or_default();
            let selected = self.selected == 0;
            let target = writing.name.clone();
            let page = c.page;
            column = column.child(
                div()
                    .id("continue")
                    .flex_none()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(w) = this.library.find(&target) {
                            this.open(w, window, cx);
                        }
                    }))
                    .child(label(
                        AnyLabel::Text("Continue".into()),
                        if selected { "↵" } else { "" },
                    ))
                    .child(
                        div()
                            .font_family(theme.title_family())
                            .text_size(px(34.))
                            .line_height(px(34. * 1.15))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.foreground)
                            .child(writing.title()),
                    )
                    // Its last two lines, the earlier one fading out.
                    .child(
                        div()
                            .relative()
                            .mt(px(14.))
                            .h(px(60.))
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .justify_end()
                            .font_family(theme::SERIF)
                            .text_size(px(17.))
                            .line_height(px(17. * 1.75))
                            .text_color(body)
                            .child(excerpt)
                            .child(div().absolute().top_0().left_0().right_0().h(px(33.)).bg(
                                linear_gradient(
                                    180.,
                                    linear_color_stop(page, 0.),
                                    linear_color_stop(gpui::Hsla::from(page).opacity(0.), 1.),
                                ),
                            )),
                    ),
            );
            column = column.child(
                div()
                    .flex_none()
                    .h(px(1.))
                    .bg(c.hair)
                    .mt(px(56.))
                    .mb(px(18.)),
            );
            index = 1;
        }

        let heading = if !self.query.is_empty() {
            label(
                AnyLabel::Query(
                    self.query.clone().into(),
                    c.foreground.into(),
                    c.primary.into(),
                ),
                "esc to clear",
            )
        } else if let Some(binder) = &self.binder {
            label(
                AnyLabel::Text(binder.clone().into()),
                "type to find · esc for all",
            )
        } else if self.show_all {
            label(AnyLabel::Text("All writings".into()), "type to find")
        } else {
            label(AnyLabel::Text("Recent".into()), "type to find")
        };
        column = column.child(heading.flex_none());

        let fill = c.fill;
        let mut rows = div()
            .id("rows")
            .track_scroll(&self.rows)
            // As tall as its rows, shrinking to scroll when they don't fit.
            .flex_initial()
            .min_h_0()
            // Room for the rows' highlight, which reaches past the column.
            .px(px(12.))
            .mx(px(-12.))
            .overflow_y_scroll()
            .flex()
            .flex_col();
        if list.is_empty() {
            let empty = if self.query.is_empty() {
                "No writings yet.".to_string()
            } else {
                format!("Nothing called “{}”.", self.query)
            };
            rows = rows.child(div().py(px(9.)).text_color(c.muted_foreground).child(empty));
        }
        for writing in &list {
            let selected = self.selected == index;
            let target = writing.name.clone();
            let mut row = div()
                .id(SharedString::from(format!("w:{}", writing.name)))
                .flex()
                .items_baseline()
                .gap(px(16.))
                .py(px(9.))
                .px(px(12.))
                .mx(px(-12.))
                .rounded(px(8.))
                .cursor_pointer()
                .hover(move |s| s.bg(fill))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(w) = this.library.find(&target) {
                        this.open(w, window, cx);
                    }
                }))
                .child(
                    div()
                        .flex_initial()
                        .min_w_0()
                        .truncate()
                        .font_family(theme::SERIF)
                        .text_size(px(16.))
                        .text_color(c.foreground)
                        .child(writing.title()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(c.placeholder)
                        .when(self.binder.is_none(), |d| {
                            d.children(writing.binder.clone())
                        }),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(c.muted_foreground)
                        .child(when(writing.edited)),
                );
            if selected {
                row = row.bg(fill);
            }
            rows = rows.child(row);
            index += 1;
        }
        column = column.child(rows);

        let more = self.library.writings.len();
        if self.query.is_empty() && self.binder.is_none() && !self.show_all && list.len() + 1 < more
        {
            let foreground = c.foreground;
            column = column.child(
                div()
                    .id("all")
                    .flex_none()
                    .mt(px(14.))
                    .text_size(px(12.))
                    .text_color(c.muted_foreground)
                    .cursor_pointer()
                    .hover(move |s| s.text_color(foreground))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_all = true;
                        cx.notify();
                    }))
                    .child(format!("All {more} writings →")),
            );
        }

        div()
            .id("home")
            .key_context("Home")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .lifted(&theme)
            .h_full()
            .flex_1()
            .min_w_0()
            .flex()
            .justify_center()
            .px(px(32.))
            .rounded(px(l.radius_group))
            .font_family(theme::system_ui())
            .text_size(px(13.))
            .child(column)
    }
}

/// The left side of a section label: plain, or what's being searched for,
/// with a caret after it.
enum AnyLabel {
    Text(SharedString),
    /// The query, its colour and the caret's.
    Query(SharedString, gpui::Hsla, gpui::Hsla),
}

impl IntoElement for AnyLabel {
    type Element = gpui::AnyElement;

    fn into_element(self) -> Self::Element {
        match self {
            AnyLabel::Text(text) => div().child(text).into_any_element(),
            AnyLabel::Query(text, color, caret) => div()
                .flex()
                .items_center()
                .gap(px(2.))
                .text_color(color)
                .child(text)
                .child(div().w(px(1.5)).h(px(14.)).bg(caret))
                .into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::when;
    use std::time::{Duration, SystemTime};

    #[test]
    fn times_read_as_a_person_says_them() {
        let ago = |secs: u64| when(SystemTime::now() - Duration::from_secs(secs));
        assert_eq!(ago(10), "just now");
        assert_eq!(ago(40 * 60), "40 min ago");
        assert!(ago(400 * 24 * 3600).contains(", "));
    }
}
