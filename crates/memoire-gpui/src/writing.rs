//! The writing screen: the paper on the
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

pub fn docked_beside_writing(store: &Store, window: &gpui::Window) -> bool {
    store.flag(key::LIBRARY_OPEN) && window.viewport_size().width >= px(DOCK_WIDTH)
}

pub struct WritingScreen {
    editor: Entity<EditorView>,
    toc: Entity<crate::toc_rail::TocRail>,
    history_open: bool,
    side_open: bool,
    #[cfg(feature = "desktop")]
    margin: Option<Entity<crate::margin::Margin>>,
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
            toc,
            history_open: false,
            side_open: false,
            #[cfg(feature = "desktop")]
            margin: None,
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
        }
    }

    pub fn set_binder_words(&mut self, others: usize) {
        self.others = others;
    }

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
            _ => self.open_find(false, window, cx),
        }
    }

    pub fn set_focus_mode(&mut self, on: bool, cx: &mut Context<Self>) {
        self.focus_mode = on;
        self.editor
            .update(cx, |editor, cx| editor.set_focus_mode(on, cx));
        #[cfg(feature = "desktop")]
        if let Some(margin) = &self.margin {
            margin.update(cx, |margin, cx| margin.set_hidden(on, cx));
        }
        cx.notify();
    }

    #[cfg(feature = "desktop")]
    pub fn set_margin(&mut self, margin: Entity<crate::margin::Margin>, cx: &mut Context<Self>) {
        cx.observe(&margin, |_, _, cx| cx.notify()).detach();
        let hidden = self.focus_mode;
        margin.update(cx, |margin, cx| margin.set_hidden(hidden, cx));
        self.margin = Some(margin);
        cx.notify();
    }

    #[cfg(feature = "desktop")]
    pub fn margin(&self) -> Option<&Entity<crate::margin::Margin>> {
        self.margin.as_ref()
    }

    #[cfg(feature = "desktop")]
    fn close_note(&self, cx: &mut Context<Self>) -> bool {
        self.margin
            .as_ref()
            .is_some_and(|margin| margin.update(cx, crate::margin::Margin::dismiss))
    }

    #[cfg(not(feature = "desktop"))]
    fn close_note(&self, _: &mut Context<Self>) -> bool {
        false
    }

    pub fn set_panels_open(&mut self, history: bool, side: bool, cx: &mut Context<Self>) {
        self.history_open = history;
        self.side_open = side;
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
        self.editor.focus_handle(cx)
    }
}

impl Render for WritingScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let c = theme.colors();
        let l = theme.layout();
        let store = cx.global::<Store>();
        let docked = docked_beside_writing(store, window);
        let library_open = store.flag(key::LIBRARY_OPEN) && !self.history_open;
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
        let back = self
            .editor
            .read(cx)
            .folder()
            .map_or("Home", |dir| memoire_core::name::base(dir))
            .to_string();
        #[cfg(feature = "desktop")]
        let (read_menu, notes, gutter) = match self.margin.clone() {
            Some(margin) => (
                Some(margin.update(cx, |margin, cx| margin.toolbar(&theme, cx))),
                Some(margin.clone().into_any_element()),
                margin.read(cx).gutter(cx),
            ),
            None => (None, None, 0.),
        };
        #[cfg(not(feature = "desktop"))]
        let (read_menu, notes, gutter) = (None::<gpui::AnyElement>, None::<gpui::AnyElement>, 0.);
        let toolbar = div()
            .id("toolbar")
            .when(fade, |bar| bar.opacity(0.).hover(|bar| bar.opacity(1.)))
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
                    .children(read_menu)
                    .child(
                        tb_btn(
                            "side-panel",
                            IconName::PanelRight,
                            if self.side_open {
                                "Close side panel".into()
                            } else {
                                crate::keymap::with_hint(
                                    "Scene panel",
                                    &crate::actions::ToggleScene,
                                    cx,
                                )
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
                    if screen.find_open {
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
                    .child(div().size_full().pr(px(gutter)).child(self.editor.clone()))
                    .children(notes)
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
