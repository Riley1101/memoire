//! The writing screen: the paper on the
//! desk, its toolbar, the writing, and the command bar floating over it. The
//! toolbar has a button for the companion while AI is on.

use gpui::{
    AppContext, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement, ParentElement,
    Render, SharedString, Styled, Window, div, prelude::*, px,
};

use std::path::Path;

use crate::book::BookView;
use crate::editor::{EditorView, SaveStatus};
use crate::find_bar::{FindBar, FindBarEvent, FindNext, FindPrevious, OpenFind, OpenReplace};
use crate::icons::{IconName, icon};
use crate::manuscript::{Entry, neighbour};
use crate::shell::Shell;
use crate::stats::{StatsEvent, StatsPopover};
use crate::store::{Store, key};
use crate::theme;
use crate::ui::{Chrome, Tooltip, tb_btn};

pub fn byline(path: &Path, content_dir: Option<&Path>) -> String {
    let modified = memoire_core::disk::metadata(path)
        .and_then(|m| m.modified())
        .map(crate::time::local)
        .unwrap_or_else(|_| chrono::Local::now());
    let when = format!(
        "{}, {}",
        modified.format("%b %-d"),
        modified.format("%I:%M %p")
    );
    let folder = content_dir
        .and_then(|root| path.parent()?.strip_prefix(root).ok())
        .map(|dir| {
            dir.components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join(" / ")
        })
        .filter(|dir| !dir.is_empty());
    match folder {
        Some(folder) => format!("{folder} · {when}"),
        None => when,
    }
}

pub const DOCK_WIDTH: f32 = 1024.;

pub fn library_open(store: &Store, window: &gpui::Window) -> bool {
    match store.get(key::LIBRARY_OPEN) {
        Some(_) => store.flag(key::LIBRARY_OPEN),
        None => window.viewport_size().width >= px(DOCK_WIDTH),
    }
}

pub fn docked_beside_writing(store: &Store, window: &gpui::Window) -> bool {
    library_open(store, window) && window.viewport_size().width >= px(DOCK_WIDTH)
}

pub struct WritingScreen {
    editor: Entity<EditorView>,
    shell: Option<gpui::WeakEntity<Shell>>,
    book: Option<Entity<BookView>>,
    toc: Entity<crate::toc_rail::TocRail>,
    history_open: bool,
    side_open: bool,
    companion_open: bool,
    #[cfg(feature = "desktop")]
    notes: Option<Entity<crate::open_notes::OpenNotes>>,
    _tick: gpui::Task<()>,
    focus_mode: bool,
    find: Option<(Entity<FindBar>, gpui::Subscription)>,
    find_open: bool,
    counted: usize,
    others: usize,
    stats: Option<(Entity<StatsPopover>, gpui::Subscription)>,
    stats_closed_at: Option<gpui::Point<gpui::Pixels>>,
    more_open: bool,
    pill_hovered: bool,
    more_closed_at: Option<gpui::Point<gpui::Pixels>>,
    binder: Vec<Entry>,
    binder_open: bool,
    binder_closed_at: Option<gpui::Point<gpui::Pixels>>,
    binder_scroll: gpui::ScrollHandle,
}

impl WritingScreen {
    pub fn new(editor: Entity<EditorView>, cx: &mut Context<Self>) -> Self {
        cx.observe(&editor, |screen: &mut Self, editor, cx| {
            let words = editor.read(cx).word_count();
            if words != screen.counted {
                crate::goals::record(words as isize - screen.counted as isize, cx);
                screen.counted = words;
            }
            cx.notify();
        })
        .detach();
        let counted = editor.read(cx).word_count();
        let tick = cx.spawn(async move |screen, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(30))
                    .await;
                if screen.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        let toc = cx.new(|cx| crate::toc_rail::TocRail::new(editor.clone(), cx));
        Self {
            editor,
            shell: None,
            book: None,
            toc,
            history_open: false,
            side_open: false,
            companion_open: false,
            #[cfg(feature = "desktop")]
            notes: None,
            _tick: tick,
            focus_mode: false,
            find: None,
            find_open: false,
            counted,
            others: 0,
            stats: None,
            stats_closed_at: None,
            more_open: false,
            pill_hovered: false,
            more_closed_at: None,
            binder: Vec::new(),
            binder_open: false,
            binder_closed_at: None,
            binder_scroll: gpui::ScrollHandle::new(),
        }
    }

    pub(crate) fn inside(mut self, shell: gpui::WeakEntity<Shell>) -> Self {
        self.shell = Some(shell);
        self
    }

    pub fn set_book(&mut self, book: Entity<BookView>, cx: &mut Context<Self>) {
        self.toc
            .update(cx, |toc, cx| toc.set_book(book.clone(), cx));
        cx.observe(&book, |_, _, cx| cx.notify()).detach();
        self.book = Some(book);
        cx.notify();
    }

    pub fn put_away(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.find_open) {
            self.editor
                .update(cx, |editor, cx| editor.search(None, false, cx));
            self.hold_book(false, cx);
        }
    }

    fn hold_book(&self, held: bool, cx: &mut Context<Self>) {
        if let Some(book) = &self.book {
            book.update(cx, |book, cx| book.hold(held, cx));
        }
    }

    pub fn set_binder_words(&mut self, others: usize) {
        self.others = others;
    }

    pub fn set_binder(&mut self, outline: Vec<Entry>, cx: &mut Context<Self>) {
        self.binder = outline;
        self.binder_open &= self.has_binder_list(cx);
        cx.notify();
    }

    fn others(&self, cx: &gpui::App) -> usize {
        self.book.as_ref().map_or(self.others, |book| {
            book.read(cx).word_count(cx) - self.editor.read(cx).word_count()
        })
    }

    fn has_binder_list(&self, cx: &gpui::App) -> bool {
        self.editor.read(cx).library_name().is_some_and(|name| {
            neighbour(&self.binder, name, true).is_some()
                || neighbour(&self.binder, name, false).is_some()
        })
    }

    fn can_zoom_out(&self, cx: &gpui::App) -> bool {
        self.editor
            .read(cx)
            .library_name()
            .is_some_and(|name| memoire_core::name::binder(name).is_some())
    }

    fn toggle_binder(&mut self, cx: &mut Context<Self>) {
        self.binder_open = !self.binder_open;
        if self.binder_open {
            let editor = self.editor.read(cx);
            let at = self
                .binder
                .iter()
                .position(|entry| Some(entry.path.as_str()) == editor.library_name());
            if let Some(at) = at {
                self.binder_scroll.scroll_to_item(at);
            }
        }
        cx.notify();
    }

    fn crumbs(&self, theme: &crate::theme::Theme, cx: &gpui::App) -> Vec<gpui::AnyElement> {
        let c = theme.colors();
        let folder = match &self.book {
            Some(book) => Some(book.read(cx).binder().to_string()),
            None => self.editor.read(cx).folder().map(str::to_string),
        };
        let Some(folder) = folder else {
            return Vec::new();
        };
        let faint = |text: &'static str| {
            div()
                .flex_none()
                .text_color(c.placeholder)
                .child(text)
                .into_any_element()
        };
        let link = |id: &'static str, dir: &str| {
            let foreground = c.foreground;
            let shell = self.shell.clone();
            let label = memoire_core::name::base(dir).to_string();
            let dir = dir.to_string();
            div()
                .id(id)
                .debug_selector(move || id.into())
                .min_w_0()
                .max_w(px(160.))
                .truncate()
                .text_color(c.muted_foreground)
                .cursor_pointer()
                .hover(move |s| s.text_color(foreground))
                .child(label)
                .on_click(move |_, window, cx| {
                    if let Some(shell) = shell.as_ref().and_then(gpui::WeakEntity::upgrade) {
                        shell.update(cx, |shell, cx| {
                            shell.go_home(Some(dir.clone()), window, cx);
                        });
                    }
                })
                .into_any_element()
        };
        let binder = memoire_core::name::top(&folder);
        let mut crumbs = vec![link("title-binder", binder), faint("/")];
        if folder != binder {
            if folder.matches('/').count() > 1 {
                crumbs.extend([faint("…"), faint("/")]);
            }
            crumbs.extend([link("title-folder", &folder), faint("/")]);
        }
        crumbs
    }

    fn render_title(
        &self,
        name: String,
        theme: &crate::theme::Theme,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let c = theme.colors();
        let title = div()
            .max_w(px(40. * 7.))
            .truncate()
            .text_size(px(13.))
            .line_height(px(13. * 1.25))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(c.foreground)
            .child(if name.is_empty() {
                "Untitled".to_string()
            } else {
                name
            });
        let row = div()
            .flex()
            .min_w_0()
            .items_center()
            .gap(px(6.))
            .text_size(px(13.))
            .children(self.crumbs(theme, cx));
        if !self.has_binder_list(cx) {
            return row.child(title).into_any_element();
        }
        let trigger = crate::ui::quiet(
            div()
                .id("binder-title")
                .debug_selector(|| "binder-title".into())
                .flex()
                .min_w_0()
                .items_center()
                .gap(px(5.))
                .h(px(24.))
                .px(px(7.))
                .rounded(px(6.))
                .cursor_pointer(),
            self.binder_open,
            theme,
        )
        .on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(|screen, event: &gpui::MouseDownEvent, _, cx| {
                if screen.binder_closed_at.take() == Some(event.position) {
                    return;
                }
                screen.toggle_binder(cx);
            }),
        )
        .child(title)
        .child(icon(IconName::ChevronDown, 13., 2.).text_color(c.muted_foreground));
        let title = div()
            .relative()
            .flex()
            .min_w_0()
            .child(trigger)
            .children(self.binder_open.then(|| self.binder_menu(theme, cx)));
        row.child(title).into_any_element()
    }

    fn binder_menu(&self, theme: &crate::theme::Theme, cx: &mut Context<Self>) -> gpui::AnyElement {
        use crate::ui::{menu, menu_item, menu_rule};
        let c = theme.colors();
        let fill = c.fill;
        let open = self
            .editor
            .read(cx)
            .library_name()
            .unwrap_or_default()
            .to_string();
        let binder = memoire_core::name::binder(&open)
            .unwrap_or_default()
            .to_string();
        let rows: Vec<gpui::AnyElement> = self
            .binder
            .iter()
            .enumerate()
            .map(|(i, entry)| {
                let row = div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .h(px(30.))
                    .pl(px(8. + 12. * (entry.depth - 1) as f32))
                    .pr(px(8.))
                    .rounded(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(entry.label.clone()),
                    );
                if entry.folder {
                    return row
                        .text_size(px(11.5))
                        .text_color(c.muted_foreground)
                        .into_any_element();
                }
                let current = entry.path == open;
                let path = entry.path.clone();
                row.id(("binder-writing", i))
                    .debug_selector(|| format!("binder-writing-{i}"))
                    .cursor_pointer()
                    .hover(move |s| s.bg(fill))
                    .when(current, |row| {
                        row.bg(fill)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(icon(IconName::Check, 13., 2.).text_color(c.foreground))
                    })
                    .on_click(cx.listener(move |screen, _, _, cx| {
                        screen.binder_open = false;
                        cx.notify();
                        if !current || screen.book.is_some() {
                            let open = crate::editor::OpenWriting(path.clone());
                            screen.editor.update(cx, |_, cx| cx.emit(open));
                        }
                    }))
                    .into_any_element()
            })
            .collect();
        let step = |id: &'static str,
                    label: &'static str,
                    forward: bool,
                    action: fn() -> Box<dyn gpui::Action>| {
            let key = crate::keymap::hint(action().as_ref(), cx).unwrap_or_default();
            let item = menu_item(id, label, key, false, theme);
            if neighbour(&self.binder, &open, forward).is_none() {
                return item.opacity(0.4);
            }
            item.cursor_pointer()
                .on_click(cx.listener(move |screen, _, window, cx| {
                    screen.binder_open = false;
                    window.dispatch_action(action(), cx);
                    cx.notify();
                }))
        };
        let manuscript = div()
            .id("manuscript-row")
            .debug_selector(|| "manuscript-row".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(30.))
            .px(px(8.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(move |s| s.bg(fill))
            .child(icon(IconName::BookOpen, 14., 1.7).text_color(c.primary))
            .child(div().flex_1().child("Manuscript"))
            .map(|row| {
                if self.book.is_some() {
                    row.bg(fill)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(icon(IconName::Check, 13., 2.).text_color(c.foreground))
                } else {
                    row.child(div().text_size(px(11.5)).text_color(c.placeholder).child(
                        crate::keymap::hint(&crate::actions::ToggleBook, cx).unwrap_or_default(),
                    ))
                }
            })
            .on_click(cx.listener(|screen, _, window, cx| {
                screen.binder_open = false;
                if screen.book.is_none() {
                    window.dispatch_action(Box::new(crate::actions::ToggleBook), cx);
                }
                cx.notify();
            }));
        div()
            .absolute()
            .top(px(30.))
            .left(gpui::relative(0.5))
            .child(
                gpui::deferred(
                    gpui::anchored().anchor(gpui::Anchor::TopCenter).child(
                        menu(theme)
                            .id("binder-menu")
                            .w(px(260.))
                            .occlude()
                            .on_mouse_down_out(cx.listener(
                                |screen, event: &gpui::MouseDownEvent, _, cx| {
                                    screen.binder_open = false;
                                    screen.binder_closed_at = Some(event.position);
                                    cx.notify();
                                },
                            ))
                            .child(
                                div()
                                    .px(px(8.))
                                    .pt(px(6.))
                                    .pb(px(4.))
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(c.muted_foreground)
                                    .child(binder),
                            )
                            .child(manuscript)
                            .child(
                                div()
                                    .id("binder-writings")
                                    .flex()
                                    .flex_col()
                                    .max_h(px(320.))
                                    .overflow_y_scroll()
                                    .track_scroll(&self.binder_scroll)
                                    .children(rows),
                            )
                            .child(menu_rule(theme))
                            .child(step("previous-writing", "Previous", false, || {
                                Box::new(crate::actions::PreviousWriting)
                            }))
                            .child(step("next-writing", "Next", true, || {
                                Box::new(crate::actions::NextWriting)
                            })),
                    ),
                )
                .with_priority(1),
            )
            .into_any_element()
    }

    fn toggle_stats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.stats.take().is_some() {
            self.focus_handle(cx).focus(window, cx);
            cx.notify();
            return;
        }
        let (editor, others) = (self.editor.clone(), self.others(cx));
        let popover = cx.new(|cx| StatsPopover::new(editor, others, cx));
        let subscription =
            cx.subscribe_in(
                &popover,
                window,
                |screen, _, event, window, cx| match event {
                    StatsEvent::Close(at) => {
                        screen.stats = None;
                        screen.stats_closed_at = *at;
                        screen.focus_handle(cx).focus(window, cx);
                        cx.notify();
                    }
                },
            );
        popover.focus_handle(cx).focus(window, cx);
        self.stats = Some((popover, subscription));
        cx.notify();
    }

    pub fn open_find(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        let bar = match &self.find {
            Some((bar, _)) => bar.clone(),
            None => {
                let editor = self.editor.clone();
                let bar = cx.new(|cx| FindBar::new(editor, window, cx));
                let subscription =
                    cx.subscribe_in(&bar, window, |screen, _, event, window, cx| match event {
                        FindBarEvent::Close => screen.close_find(window, cx),
                    });
                self.find = Some((bar.clone(), subscription));
                bar
            }
        };
        self.find_open = true;
        self.hold_book(true, cx);
        bar.update(cx, |bar, cx| bar.open(replace, window, cx));
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_open = false;
        self.hold_book(false, cx);
        self.editor
            .update(cx, |editor, cx| editor.search(None, false, cx));
        self.editor.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn find_step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        match &self.find {
            Some((bar, _)) if self.find_open => bar.update(cx, |bar, cx| bar.step(forward, cx)),
            _ => self.open_find(false, window, cx),
        }
    }

    pub fn set_focus_mode(&mut self, on: bool, cx: &mut Context<Self>) {
        self.focus_mode = on;
        match &self.book {
            Some(book) => book.update(cx, |book, cx| book.set_focus_mode(on, cx)),
            None => self
                .editor
                .update(cx, |editor, cx| editor.set_focus_mode(on, cx)),
        }
        cx.notify();
    }

    #[cfg(feature = "desktop")]
    pub fn set_notes(&mut self, notes: Entity<crate::open_notes::OpenNotes>) {
        self.notes = Some(notes);
    }

    #[cfg(feature = "desktop")]
    pub fn notes(&self) -> Option<&Entity<crate::open_notes::OpenNotes>> {
        self.notes.as_ref()
    }

    #[cfg(feature = "desktop")]
    fn close_note(&self, cx: &mut Context<Self>) -> bool {
        self.notes
            .as_ref()
            .is_some_and(|notes| notes.update(cx, crate::open_notes::OpenNotes::dismiss))
    }

    #[cfg(not(feature = "desktop"))]
    #[expect(clippy::unused_self, reason = "the web build has no notes to close")]
    fn close_note(&self, _: &mut Context<Self>) -> bool {
        false
    }

    pub fn set_panels_open(
        &mut self,
        history: bool,
        side: bool,
        companion: bool,
        cx: &mut Context<Self>,
    ) {
        self.history_open = history;
        self.side_open = side;
        self.companion_open = companion;
        cx.notify();
    }

    fn more_menu(theme: &crate::theme::Theme, cx: &mut Context<Self>) -> gpui::AnyElement {
        use crate::ui::{menu, menu_item};
        let item = |id: &'static str,
                    label: &'static str,
                    key: String,
                    action: fn() -> Box<dyn gpui::Action>| {
            menu_item(id, label, key, false, theme).on_click(cx.listener(
                move |screen, _, window, cx| {
                    screen.more_open = false;
                    window.dispatch_action(action(), cx);
                    cx.notify();
                },
            ))
        };
        div()
            .absolute()
            .top(px(40.))
            .right_0()
            .child(
                gpui::deferred(
                    gpui::anchored().anchor(gpui::Anchor::TopRight).child(
                        menu(theme)
                            .id("more-menu")
                            .occlude()
                            .on_mouse_down_out(cx.listener(
                                |screen, event: &gpui::MouseDownEvent, _, cx| {
                                    screen.more_open = false;
                                    screen.more_closed_at = Some(event.position);
                                    cx.notify();
                                },
                            ))
                            .child(item(
                                "history",
                                "History",
                                crate::keymap::hint(&crate::actions::ToggleHistory, cx)
                                    .unwrap_or_default(),
                                || Box::new(crate::actions::ToggleHistory),
                            ))
                            .child(item(
                                "export",
                                "Export…",
                                crate::keymap::hint(&crate::actions::Export, cx)
                                    .unwrap_or_default(),
                                || Box::new(crate::actions::Export),
                            )),
                    ),
                )
                .with_priority(1),
            )
            .into_any_element()
    }

    pub fn editor(&self) -> &Entity<EditorView> {
        &self.editor
    }
}

impl Focusable for WritingScreen {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        match &self.book {
            Some(book) => book.focus_handle(cx),
            None => self.editor.focus_handle(cx),
        }
    }
}

impl Render for WritingScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let c = theme.colors();
        let l = theme.layout();
        let store = cx.global::<Store>();
        let docked = docked_beside_writing(store, window);
        let library_open = library_open(store, window) && !self.history_open;
        let (name, words, selected, status, library_name, screenplay) = {
            let editor = self.editor.read(cx);
            (
                editor.name(),
                editor.word_count(),
                editor.selection_word_count(),
                self.book
                    .as_ref()
                    .and_then(|book| book.read(cx).failed(cx))
                    .map_or_else(
                        || editor.save_status(),
                        |(_, error)| SaveStatus::Failed(error),
                    ),
                editor.library_name().map(str::to_string),
                editor.screenplay_status(),
            )
        };
        let goal = crate::stats::active_goal(store, library_name.as_deref(), words);
        let failed = matches!(status, SaveStatus::Failed(_));
        let editor = self
            .book
            .as_ref()
            .and_then(|book| book.read(cx).failed(cx))
            .map_or_else(|| self.editor.clone(), |(editor, _)| editor);
        let save_status: Option<gpui::AnyElement> = match &status {
            SaveStatus::Untouched => None,
            SaveStatus::Failed(error) => {
                let tip: SharedString = format!("Not saved: {error}").into();
                Some(
                    div()
                        .id("save-status")
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(c.destructive)
                        .cursor_pointer()
                        .hover(gpui::Styled::underline)
                        .on_click(move |_, _, cx| {
                            editor.update(cx, super::editor::EditorView::save_if_dirty);
                        })
                        .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
                        .child("Couldn’t save · Try again")
                        .into_any_element(),
                )
            }
            SaveStatus::Editing | SaveStatus::Saved(_) => {
                let (colour, tip): (gpui::Hsla, SharedString) = match &status {
                    SaveStatus::Saved(at) => (
                        gpui::Hsla::from(c.success).opacity(0.7),
                        format!("Saved {}", crate::time::when(*at)).into(),
                    ),
                    _ => (c.placeholder.into(), "Editing…".into()),
                };
                Some(
                    div()
                        .id("save-status")
                        .flex_none()
                        .p(px(4.))
                        .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
                        .child(div().size(px(6.)).rounded_full().bg(colour))
                        .into_any_element(),
                )
            }
        };

        let fade = self.focus_mode && !failed;
        let page = match &self.book {
            Some(book) => book.clone().into_any_element(),
            None => self.editor.clone().into_any_element(),
        };
        let rail = div()
            .absolute()
            .top_0()
            .bottom_0()
            .right(px(12.))
            .flex()
            .items_center()
            .when(fade, |rail| rail.opacity(0.).hover(|rail| rail.opacity(1.)))
            .child(self.toc.clone());
        let page = div().relative().size_full().child(page).child(rail);
        let back = self
            .shell
            .as_ref()
            .and_then(gpui::WeakEntity::upgrade)
            .map_or_else(|| "Home".into(), |shell| shell.read(cx).back_leads_to());
        let all_words = self.book.as_ref().map(|book| book.read(cx).word_count(cx));
        let title = self.render_title(name, &theme, cx);
        let toolbar = div()
            .id("toolbar")
            .when(fade && !self.binder_open, |bar| {
                bar.opacity(0.).hover(|bar| bar.opacity(1.))
            })
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .h(px(l.toolbar_height))
            .pl(px(if docked || self.history_open {
                l.toolbar_pad_left
            } else {
                20.
            }))
            .pr(px(l.toolbar_pad_right))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        tb_btn(
                            "back",
                            IconName::ArrowLeft,
                            crate::keymap::with_hint(
                                &format!("Back to {back}"),
                                &crate::actions::GoBack,
                                cx,
                            ),
                        )
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(crate::actions::GoBack), cx);
                        })
                        .render(&theme),
                    )
                    .child(
                        tb_btn(
                            "library",
                            IconName::PanelLeft,
                            crate::keymap::with_hint("Library", &crate::actions::ToggleLibrary, cx),
                        )
                        .pressed(library_open)
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(crate::actions::ToggleLibrary), cx);
                        })
                        .render(&theme),
                    )
                    .when(self.can_zoom_out(cx), |buttons| {
                        let on = self.book.is_some();
                        let tip = if on { "Close manuscript" } else { "Manuscript" };
                        let action = &crate::actions::ToggleBook;
                        let button = tb_btn(
                            "book",
                            IconName::BookOpen,
                            crate::keymap::with_hint(tip, action, cx),
                        )
                        .pressed(on)
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(crate::actions::ToggleBook), cx);
                        });
                        buttons.child(
                            div()
                                .debug_selector(|| "book-button".into())
                                .child(button.render(&theme)),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(4.))
                    .child(title)
                    .children(save_status),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .when(crate::ai::available(cx), |buttons| {
                        let tip = if self.companion_open {
                            "Close companion"
                        } else {
                            "Companion"
                        };
                        let action = &crate::actions::ToggleAssistant;
                        let tip = crate::keymap::with_hint(tip, action, cx);
                        let button = tb_btn("companion", IconName::MessageSquareText, tip)
                            .pressed(self.companion_open)
                            .on_click(|_, window, cx| {
                                let action = Box::new(crate::actions::ToggleAssistant);
                                window.dispatch_action(action, cx);
                            });
                        buttons.child(
                            div()
                                .debug_selector(|| "companion-button".into())
                                .child(button.render(&theme)),
                        )
                    })
                    .child(
                        tb_btn(
                            "side-panel",
                            IconName::PanelRight,
                            if self.side_open {
                                "Close side panel"
                            } else {
                                "Side panel"
                            },
                        )
                        .pressed(self.side_open)
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(crate::actions::ToggleSidePanel), cx);
                        })
                        .render(&theme),
                    )
                    .child(
                        div()
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|screen, event: &gpui::MouseDownEvent, _, cx| {
                                    if screen.more_closed_at.take() == Some(event.position) {
                                        return;
                                    }
                                    screen.more_open = !screen.more_open;
                                    cx.notify();
                                }),
                            )
                            .child(
                                tb_btn("more", IconName::Ellipsis, "More")
                                    .pressed(self.more_open || self.history_open)
                                    .render(&theme),
                            ),
                    )
                    .children(self.more_open.then(|| Self::more_menu(&theme, cx))),
            );

        let stats = self.stats.as_ref().map(|(popover, _)| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(48.))
                .flex()
                .justify_center()
                .child(popover.clone())
        });
        let command_bar = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(12.))
            .flex()
            .justify_center()
            .px(px(16.))
            .children(stats)
            .child(
                div()
                    .id("command-pill")
                    .debug_selector(|| "command-pill".into())
                    .occlude()
                    .on_hover(cx.listener(|screen, hovered: &bool, _, cx| {
                        screen.pill_hovered = *hovered;
                        cx.notify();
                    }))
                    .when(fade, |pill| pill.opacity(0.).hover(|pill| pill.opacity(1.)))
                    .glass(&theme)
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .h(px(40.))
                    .px(px(4.))
                    .rounded_full()
                    .meta(&theme)
                    .when_some(screenplay, |pill, (element, pages)| {
                        let pages = if pages < 1. {
                            let eighths = (pages * 8.).ceil().max(1.) as u32;
                            format!("{eighths}/8 page")
                        } else {
                            let whole = pages.ceil() as u32;
                            format!("{whole} {}", if whole == 1 { "page" } else { "pages" })
                        };
                        pill.child(
                            div()
                                .id("script-element")
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .h(px(32.))
                                .pl(px(12.))
                                .children(element.map(|element| {
                                    div().text_color(c.foreground).child(element.label())
                                }))
                                .child(pages)
                                .tooltip(|_, cx| {
                                    cx.new(|_| {
                                        Tooltip("Tab and Shift-Tab change the element".into())
                                    })
                                    .into()
                                }),
                        )
                    })
                    .child(
                        crate::ui::quiet(
                            div()
                                .id("word-count")
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .h(px(32.))
                                .px(px(12.))
                                .rounded_full()
                                .cursor_pointer(),
                            self.stats.is_some(),
                            &theme,
                        )
                        .when(self.stats.is_some(), |b| b.text_color(c.foreground))
                        .children(
                            goal.as_ref()
                                .map(|(_, value, goal)| crate::stats::ring(*value, *goal, &theme)),
                        )
                        .child(if selected > 0 {
                            format!(
                                "{} of {} words",
                                crate::stats::grouped(selected),
                                crate::stats::grouped(words)
                            )
                        } else if all_words.is_some() {
                            format!("{} in this scene", crate::stats::grouped(words))
                        } else {
                            format!(
                                "{} {}",
                                crate::stats::grouped(words),
                                if words == 1 { "word" } else { "words" }
                            )
                        })
                        .children(all_words.filter(|_| selected == 0).map(|all| {
                            div()
                                .text_color(c.placeholder)
                                .child(format!("{} in the binder", crate::stats::grouped(all)))
                        }))
                        .when_some(goal, |b, (label, value, goal)| {
                            let tip = format!(
                                "{label}: {} of {} words",
                                crate::stats::grouped(value),
                                crate::stats::grouped(goal)
                            );
                            b.tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone().into())).into())
                        })
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|screen, event: &gpui::MouseDownEvent, window, cx| {
                                if screen.stats_closed_at.take() == Some(event.position) {
                                    return;
                                }
                                screen.toggle_stats(window, cx);
                            }),
                        ),
                    )
                    .when(self.pill_hovered, |pill| {
                        pill.child(
                            div()
                                .id("commands")
                                .flex()
                                .items_center()
                                .h(px(32.))
                                .px(px(12.))
                                .rounded_full()
                                .cursor_pointer()
                                .text_color(c.foreground)
                                .raised(&theme)
                                .on_click(|_, window, cx| {
                                    window
                                        .dispatch_action(Box::new(crate::actions::OpenPalette), cx);
                                })
                                .child(
                                    crate::keymap::hint(&crate::actions::OpenPalette, cx)
                                        .unwrap_or_default(),
                                ),
                        )
                    }),
            );

        div()
            .lifted(&theme)
            .relative()
            .h_full()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(l.radius_group))
            .key_context("Writing")
            .on_action(
                cx.listener(|screen, _: &OpenFind, window, cx| screen.open_find(false, window, cx)),
            )
            .on_action(cx.listener(|screen, _: &OpenReplace, window, cx| {
                screen.open_find(true, window, cx);
            }))
            .on_action(
                cx.listener(|screen, _: &FindNext, window, cx| screen.find_step(true, window, cx)),
            )
            .on_action(cx.listener(|screen, _: &FindPrevious, window, cx| {
                screen.find_step(false, window, cx);
            }))
            .on_action(
                cx.listener(|screen, _: &crate::editor::Dismiss, window, cx| {
                    if std::mem::take(&mut screen.binder_open) {
                        cx.notify();
                    } else if screen.find_open {
                        screen.close_find(window, cx);
                    } else if !screen.close_note(cx) {
                        cx.propagate();
                    }
                }),
            )
            .child(toolbar)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(page)
                    .child(command_bar)
                    .children(
                        self.find
                            .as_ref()
                            .filter(|_| self.find_open)
                            .map(|(bar, _)| {
                                div()
                                    .absolute()
                                    .top(px(8.))
                                    .right(px(16.))
                                    .child(bar.clone())
                            }),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Raised {
        screen: Entity<WritingScreen>,
        by: f32,
    }

    impl Render for Raised {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .flex()
                .pb(px(self.by))
                .child(self.screen.clone())
        }
    }

    #[gpui::test]
    fn the_word_count_pill_may_arrive_under_a_still_pointer(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Store::default());
            theme::refresh(cx);
        });
        let (host, cx) = cx.add_window_view(|_, cx| {
            let document = editor_core::parse("One.md", "The map moved.");
            let editor = cx.new(|cx| EditorView::new(document, None, cx));
            let screen = cx.new(|cx| WritingScreen::new(editor, cx));
            Raised { screen, by: 0. }
        });
        let raise = |by: f32, cx: &mut gpui::VisualTestContext| {
            host.update(cx, |host, cx| {
                host.by = by;
                cx.notify();
            });
            cx.run_until_parked();
            cx.debug_bounds("command-pill").expect("the pill is drawn")
        };
        let resting = raise(0., cx);
        raise(200., cx);
        cx.simulate_mouse_move(resting.center(), None, gpui::Modifiers::none());
        raise(0., cx);
        cx.simulate_mouse_move(resting.center(), None, gpui::Modifiers::none());
        let hovered = raise(0., cx);
        assert!(
            hovered.size.width > resting.size.width,
            "it shows the shortcut"
        );
    }
}
