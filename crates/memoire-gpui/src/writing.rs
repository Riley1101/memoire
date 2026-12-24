//! The writing screen (`src/routes/[lexical]/+page.svelte`): the paper on the
//! desk, its toolbar, the writing, and the command bar floating over it.

use gpui::{
    AppContext, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement, ParentElement,
    Render, SharedString, Styled, Window, div, prelude::*, px,
};

use std::path::Path;

use crate::editor::{EditorView, SaveStatus};
use crate::find_bar::{FindBar, FindBarEvent, FindNext, FindPrevious, OpenFind, OpenReplace};
use crate::icons::IconName;
use crate::stats::{StatsEvent, StatsPopover};
use crate::store::Store;
use crate::theme;
use crate::ui::{Chrome, Tooltip, tb_btn};

/// Paper's byline, as md-editor builds it: the folder, then when the writing
/// was last modified (`Dec 15, 12:48 PM`).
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

/// How wide the window must be for the library to dock beside the screen;
/// narrower, it opens over it as a sheet.
pub const DOCK_WIDTH: f32 = 1024.;

/// Whether the library panel docks beside a writing: the writer opened it
/// (`libraryOpen`), and the window is wide enough. Home always docks it when
/// there's room.
pub fn docked_beside_writing(store: &Store, window: &gpui::Window) -> bool {
    store.get("libraryOpen") == Some("true") && window.viewport_size().width >= px(DOCK_WIDTH)
}

pub struct WritingScreen {
    editor: Entity<EditorView>,
    /// The headings as dashes down the paper's right edge.
    toc: Entity<crate::toc_rail::TocRail>,
    /// The history panel is open beside the paper.
    history_open: bool,
    /// Redraws now and then, so "Saved 2 min ago" stays true.
    _tick: gpui::Task<()>,
    /// Focus mode: the toolbar and the command bar fade out until the
    /// pointer reaches them.
    focus_mode: bool,
    /// Find in this writing. Kept once made, so it reopens on the last query
    /// and options.
    find: Option<(Entity<FindBar>, gpui::Subscription)>,
    find_open: bool,
    /// The word count last seen: what changes from it is today's writing.
    /// Opening a writing doesn't count as writing it.
    counted: usize,
    /// Words in the binder's other writings, for its goal.
    others: usize,
    /// Word count and goals, while open.
    stats: Option<(Entity<StatsPopover>, gpui::Subscription)>,
    /// Where the press that closed the popover from outside was: that same
    /// press landing on the word count mustn't open it again.
    stats_closed_at: Option<gpui::Point<gpui::Pixels>>,
    /// The toolbar's ⋯ menu (history, export) is open; and where the press
    /// that closed it from outside was, as for the popover.
    more_open: bool,
    more_closed_at: Option<gpui::Point<gpui::Pixels>>,
}

impl WritingScreen {
    pub fn new(editor: Entity<EditorView>, cx: &mut Context<Self>) -> Self {
        // The title and the word count follow the writing, and what's
        // written goes on today's tally.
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
            toc,
            history_open: false,
            _tick: tick,
            focus_mode: false,
            find: None,
            find_open: false,
            counted,
            others: 0,
            stats: None,
            stats_closed_at: None,
            more_open: false,
            more_closed_at: None,
        }
    }

    /// Words in the binder's other writings, as the library read them.
    pub fn set_binder_words(&mut self, others: usize) {
        self.others = others;
    }

    /// The word count's popover: words, characters, reading time and goals.
    fn toggle_stats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.stats.take().is_some() {
            self.editor.focus_handle(cx).focus(window, cx);
            cx.notify();
            return;
        }
        let (editor, others) = (self.editor.clone(), self.others);
        let popover = cx.new(|cx| StatsPopover::new(editor, others, cx));
        let subscription =
            cx.subscribe_in(
                &popover,
                window,
                |screen, _, event, window, cx| match event {
                    StatsEvent::Close(at) => {
                        screen.stats = None;
                        screen.stats_closed_at = *at;
                        screen.editor.focus_handle(cx).focus(window, cx);
                        cx.notify();
                    }
                },
            );
        popover.focus_handle(cx).focus(window, cx);
        self.stats = Some((popover, subscription));
        cx.notify();
    }

    /// ⌘F / ⌘⌥F: the find bar, made the first time.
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
        bar.update(cx, |bar, cx| bar.open(replace, window, cx));
        cx.notify();
    }

    /// Closes the bar, leaving the match it was on selected in the writing.
    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_open = false;
        self.editor
            .update(cx, |editor, cx| editor.search(None, false, cx));
        self.editor.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn find_step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        match &self.find {
            Some((bar, _)) if self.find_open => bar.update(cx, |bar, cx| bar.step(forward, cx)),
            // ⌘G with the bar closed opens it on the last query.
            _ => self.open_find(false, window, cx),
        }
    }

    pub fn set_focus_mode(&mut self, on: bool, cx: &mut Context<Self>) {
        self.focus_mode = on;
        self.editor
            .update(cx, |editor, cx| editor.set_focus_mode(on, cx));
        cx.notify();
    }

    pub fn set_history_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.history_open = open;
        cx.notify();
    }

    /// The ⋯ menu under its button: the rarer things a writing does.
    fn more_menu(&self, theme: &crate::theme::Theme, cx: &mut Context<Self>) -> gpui::AnyElement {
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
        self.editor.focus_handle(cx)
    }
}

impl Render for WritingScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let c = theme.colors();
        let l = theme.layout();
        let store = cx.global::<Store>();
        let outline_open = store.get("outlineOpen") == Some("true");
        let docked = docked_beside_writing(store, window);
        let library_open = store.get("libraryOpen") == Some("true") && !self.history_open;
        let (name, words, selected, status, library_name, screenplay) = {
            let editor = self.editor.read(cx);
            (
                editor.name(),
                editor.word_count(),
                editor.selection_word_count(),
                editor.save_status(),
                editor.library_name().map(str::to_string),
                editor.screenplay_status(),
            )
        };
        let goal = crate::stats::active_goal(store, library_name.as_deref(), words);
        // `saveLabel`, as a dot beside the title: muted while editing, green
        // once saved, its words in the tooltip. A failed save is the one
        // state that needs the writer, so it's spelled out and clicking it
        // tries again.
        let failed = matches!(status, SaveStatus::Failed(_));
        let editor = self.editor.clone();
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
                        .hover(|l| l.underline())
                        .on_click(move |_, _, cx| {
                            editor.update(cx, |editor, cx| editor.save_if_dirty(cx));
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

        // The paper's own toolbar: the library on the left, the writing's
        // title in the middle, its panels and export on the right. Without
        // the library docked it starts at 20px rather than the toolbar's own.
        // A failed save keeps the chrome up even in focus mode: it needs the writer.
        let fade = self.focus_mode && !failed;
        let back = self
            .editor
            .read(cx)
            .folder()
            .map_or("Home", |dir| dir.rsplit('/').next().unwrap_or(dir))
            .to_string();
        let toolbar = div()
            .id("toolbar")
            .when(fade, |bar| bar.opacity(0.).hover(|bar| bar.opacity(1.)))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .h(px(l.toolbar_height))
            // Beside the docked library the toolbar keeps its own padding.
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
                            window.dispatch_action(Box::new(crate::actions::GoBack), cx)
                        })
                        .render(&theme),
                    )
                    .child(
                        tb_btn(
                            "library",
                            IconName::PanelLeft,
                            crate::keymap::with_hint("Library", &crate::actions::ToggleLibrary, cx),
                        )
                        // Docked beside the paper, or open over it as a sheet.
                        .pressed(library_open)
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(crate::actions::ToggleLibrary), cx)
                        })
                        .render(&theme),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(4.))
                    .child(
                        div()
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
                            }),
                    )
                    .children(save_status),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        tb_btn(
                            "scene",
                            IconName::PanelRight,
                            crate::keymap::with_hint(
                                "Scene panel",
                                &crate::actions::ToggleScene,
                                cx,
                            ),
                        )
                        .pressed(outline_open)
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(crate::actions::ToggleScene), cx)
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
                    .children(self.more_open.then(|| self.more_menu(&theme, cx))),
            );

        // Floats over the last lines of the page, so the text shows through.
        // The word count's popover, over the command bar.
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
                    .group("command-pill")
                    // Its clicks are its own, not the writing's under it.
                    .occlude()
                    .when(fade, |pill| pill.opacity(0.).hover(|pill| pill.opacity(1.)))
                    .glass(&theme)
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .h(px(40.))
                    .px(px(4.))
                    .rounded_full()
                    .meta(&theme)
                    // A screenplay's element at the caret, and how long the
                    // script runs: a page is about a minute on screen.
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
                        } else {
                            format!(
                                "{} {}",
                                crate::stats::grouped(words),
                                if words == 1 { "word" } else { "words" }
                            )
                        })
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
                                screen.toggle_stats(window, cx)
                            }),
                        ),
                    )
                    .child(
                        div()
                            .id("commands")
                            // Shown on the pill's hover: the count is what
                            // stays on the page.
                            .hidden()
                            .group_hover("command-pill", |s| s.flex())
                            .items_center()
                            .h(px(32.))
                            .px(px(12.))
                            .rounded_full()
                            .cursor_pointer()
                            .text_color(c.foreground)
                            .raised(&theme)
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(crate::actions::OpenPalette), cx)
                            })
                            .child(
                                crate::keymap::hint(&crate::actions::OpenPalette, cx)
                                    .unwrap_or_default(),
                            ),
                    ),
            );

        // The paper, laid on the shell's desk.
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
            .on_action(
                cx.listener(|screen, _: &OpenReplace, window, cx| {
                    screen.open_find(true, window, cx)
                }),
            )
            .on_action(
                cx.listener(|screen, _: &FindNext, window, cx| screen.find_step(true, window, cx)),
            )
            .on_action(cx.listener(|screen, _: &FindPrevious, window, cx| {
                screen.find_step(false, window, cx)
            }))
            // Escape the writing didn't want closes the find bar before it
            // reaches the shell (focus mode, the library sheet).
            .on_action(
                cx.listener(|screen, _: &crate::editor::Dismiss, window, cx| {
                    if screen.find_open {
                        screen.close_find(window, cx);
                    } else {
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
                    .child(self.editor.clone())
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .right(px(12.))
                            .flex()
                            .items_center()
                            .when(fade, |rail| rail.opacity(0.).hover(|rail| rail.opacity(1.)))
                            .child(self.toc.clone()),
                    )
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
