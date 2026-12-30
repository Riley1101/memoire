//! Settings: a sidebar of panes and one pane
//! at a time on the paper. Every choice is saved under the key 0.3 used,
//! so settings carry over.
//!
//! Panes: Writing, Appearance, Storage, and on the desktop AI, Cloud sync
//! and Updates.

use std::path::PathBuf;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement,
    IntoElement, ParentElement, Render, StatefulInteractiveElement, Styled, Subscription,
    WeakEntity, Window, div, prelude::*, px, rgb,
};
#[cfg(feature = "desktop")]
use memoire_core::config::SyncProvider;

use crate::icons::{IconName, icon};
use crate::library;
use crate::shell::Shell;
use crate::store::Store;
#[cfg(feature = "desktop")]
use crate::sync::Sync;
use crate::theme::{self, Theme};
use crate::ui::field::{FieldEvent, TextField};
#[cfg(feature = "desktop")]
use crate::ui::{ButtonKind, button};
use crate::ui::{
    Chrome, group_head, inset_group, inset_row, row_label, seg_button, segmented, switch,
};

#[cfg(feature = "desktop")]
mod ai;
mod appearance;
#[cfg(feature = "desktop")]
mod backups;
#[cfg(feature = "desktop")]
mod sync;
#[cfg(feature = "desktop")]
mod updates;
#[cfg(feature = "desktop")]
mod usage;
mod writing;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pane {
    Writing,
    Appearance,
    Storage,
    #[cfg(feature = "desktop")]
    Ai,
    #[cfg(feature = "desktop")]
    Sync,
    #[cfg(feature = "desktop")]
    Updates,
}

const PANES: &[(Pane, &str, IconName)] = &[
    (Pane::Writing, "Writing", IconName::PenLine),
    (Pane::Appearance, "Appearance", IconName::Palette),
    (Pane::Storage, "Storage", IconName::HardDrive),
    #[cfg(feature = "desktop")]
    (Pane::Ai, "AI", IconName::Brain),
    #[cfg(feature = "desktop")]
    (Pane::Sync, "Cloud sync", IconName::Cloud),
    #[cfg(feature = "desktop")]
    (Pane::Updates, "Updates", IconName::Sparkles),
];

#[cfg(feature = "desktop")]
const PROVIDERS: [(SyncProvider, &str, Option<IconName>); 3] = [
    (SyncProvider::None, "This machine", None),
    (SyncProvider::Github, "GitHub", Some(IconName::GitBranch)),
    (SyncProvider::Dropbox, "Dropbox", Some(IconName::Box)),
];

pub struct SettingsScreen {
    pane: Pane,
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    content_dir: Option<PathBuf>,
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    history_dir: Option<PathBuf>,
    shell: WeakEntity<Shell>,
    focus: FocusHandle,
    #[cfg(feature = "desktop")]
    sync: Option<Entity<Sync>>,
    #[cfg(feature = "desktop")]
    repo: Entity<TextField>,
    #[cfg(feature = "desktop")]
    message: Entity<TextField>,
    #[cfg(feature = "desktop")]
    folder: Entity<TextField>,
    #[cfg(feature = "desktop")]
    ai_key: Entity<TextField>,
    #[cfg(feature = "desktop")]
    ai_model: Entity<TextField>,
    #[cfg(feature = "desktop")]
    used: usage::Used,
    #[cfg(feature = "desktop")]
    models: ai::ModelMenu,
    #[cfg(feature = "desktop")]
    restoring: Option<PathBuf>,
    daily: Entity<TextField>,
    _subscriptions: Vec<Subscription>,
}

impl SettingsScreen {
    fn show(&mut self, pane: Pane, cx: &mut Context<Self>) {
        self.pane = pane;
        #[cfg(feature = "desktop")]
        if pane == Pane::Sync {
            self.with_sync(cx, super::sync::Sync::refresh);
        }
        #[cfg(feature = "desktop")]
        if pane == Pane::Storage {
            self.refresh_backups(cx);
        }
        #[cfg(feature = "desktop")]
        if pane == Pane::Ai {
            self.read_usage();
            crate::local_ai::look(crate::ai::answers(cx), cx);
        }
        cx.notify();
    }

    pub fn show_ai(&mut self, cx: &mut Context<Self>) {
        #[cfg(feature = "desktop")]
        self.show(Pane::Ai, cx);
        #[cfg(not(feature = "desktop"))]
        self.show(Pane::Writing, cx);
    }

    pub fn show_sync(&mut self, cx: &mut Context<Self>) {
        #[cfg(feature = "desktop")]
        self.show(Pane::Sync, cx);
        #[cfg(not(feature = "desktop"))]
        self.show(Pane::Writing, cx);
    }

    pub fn new(
        content_dir: Option<PathBuf>,
        history_dir: Option<PathBuf>,
        shell: WeakEntity<Shell>,
        cx: &mut Context<Self>,
    ) -> Self {
        let goal = crate::goals::daily(cx.global::<Store>());
        let daily = cx.new(|cx| {
            let mut field = TextField::new("No goal", cx);
            if goal > 0 {
                field.set_text(&goal.to_string(), cx);
            }
            field
        });
        #[allow(unused_mut)]
        let mut subscriptions = vec![cx.subscribe(&daily, Self::field_event)];
        #[cfg(feature = "desktop")]
        let (sync, repo, message, folder, ai_key, ai_model) = {
            let sync = crate::sync::sync(cx);
            let config = sync.as_ref().and_then(|s| s.read(cx).config.clone());
            let repo = cx.new(|cx| TextField::new("owner/repo", cx));
            let message = cx.new(|cx| TextField::multiline("Commit message", 3, cx));
            let folder = cx.new(|cx| TextField::new("/Memoire", cx));
            let ai_key = cx.new(|cx| TextField::secret("sk-or-…", cx));
            let ai_model = cx.new(|cx| TextField::new(memoire_ai::provider::DEFAULT_MODEL, cx));
            if let Some(config) = &config {
                let model = config.openrouter_model.clone();
                ai_model.update(cx, |field, cx| {
                    field.set_text(model.as_deref().unwrap_or(""), cx);
                });
                let (r, f) = (config.github_repo.clone(), config.dropbox_folder.clone());
                repo.update(cx, |field, cx| {
                    field.set_text(r.as_deref().unwrap_or(""), cx);
                });
                folder.update(cx, |field, cx| {
                    field.set_text(f.as_deref().unwrap_or(""), cx);
                });
            }
            for field in [&repo, &message, &folder, &ai_key, &ai_model] {
                subscriptions.push(cx.subscribe(field, Self::field_event));
            }
            if let Some(sync) = &sync {
                subscriptions.push(cx.observe(sync, |_, _, cx| cx.notify()));
            }
            for ai in crate::local_ai::all(cx) {
                subscriptions.push(cx.observe(&ai, |_, _, cx| cx.notify()));
            }
            if let Some(backups) = crate::backup::backups(cx) {
                subscriptions.push(cx.observe(&backups, |_, _, cx| cx.notify()));
            }
            if let Some(updater) = crate::updater::updater(cx) {
                subscriptions.push(cx.observe(&updater, |_, _, cx| cx.notify()));
            }
            (sync, repo, message, folder, ai_key, ai_model)
        };
        Self {
            pane: Pane::Writing,
            content_dir,
            history_dir,
            shell,
            focus: cx.focus_handle(),
            #[cfg(feature = "desktop")]
            sync,
            #[cfg(feature = "desktop")]
            repo,
            #[cfg(feature = "desktop")]
            message,
            #[cfg(feature = "desktop")]
            folder,
            #[cfg(feature = "desktop")]
            ai_key,
            #[cfg(feature = "desktop")]
            ai_model,
            #[cfg(feature = "desktop")]
            used: usage::Used::default(),
            #[cfg(feature = "desktop")]
            models: ai::ModelMenu::default(),
            #[cfg(feature = "desktop")]
            restoring: None,
            daily,
            _subscriptions: subscriptions,
        }
    }

    fn field_event(
        &mut self,
        field: Entity<TextField>,
        event: &FieldEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            #[cfg(feature = "desktop")]
            FieldEvent::Submit if field == self.repo => self.save_repo(cx),
            #[cfg(feature = "desktop")]
            FieldEvent::Submit if field == self.folder => self.save_folder(cx),
            #[cfg(feature = "desktop")]
            FieldEvent::Submit if field == self.ai_key => self.save_ai_key(cx),
            #[cfg(feature = "desktop")]
            FieldEvent::Submit if field == self.ai_model => self.save_ai_model(cx),
            FieldEvent::Changed if field == self.daily => {
                let words = crate::goals::parse(field.read(cx).text());
                crate::goals::set_daily(words, cx);
            }
            FieldEvent::Changed => cx.notify(),
            _ => {}
        }
    }

    fn sidebar(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let shell = self.shell.clone();
        let back = shell
            .upgrade()
            .map_or_else(|| "Home".into(), |shell| shell.read(cx).back_leads_to());
        let mut nav = div().flex().flex_col().gap(px(1.));
        for &(pane, label, glyph) in PANES {
            let mut row = library::row(
                theme,
                format!("pane-{label}"),
                library::row_icon(theme, glyph),
                label.to_string(),
            )
            .on_click(cx.listener(move |screen, _, _, cx| screen.show(pane, cx)));
            if self.pane == pane {
                row = row.raised(theme).font_weight(FontWeight::MEDIUM);
            }
            nav = nav.child(row);
        }
        div()
            .well(theme)
            .flex()
            .flex_col()
            .w(px(240.))
            .flex_none()
            .h_full()
            .p(px(12.))
            .rounded(px(theme.layout().radius_group))
            .text_size(px(13.))
            .line_height(px(13. * 1.4))
            .child(
                library::row(
                    theme,
                    "back",
                    icon(IconName::ArrowLeft, 16., 1.7)
                        .flex_none()
                        .text_color(c.muted_foreground)
                        .into_any_element(),
                    back,
                )
                .text_color(c.muted_foreground)
                .on_click(move |_, window, cx| {
                    shell.update(cx, |shell, cx| shell.go_back(window, cx)).ok();
                }),
            )
            .child(library::head(theme, "Settings"))
            .child(nav)
            .into_any_element()
    }

    #[cfg(not(feature = "desktop"))]
    #[expect(clippy::unused_self, reason = "the desktop's pane reads the screen")]
    fn storage_pane(&self, theme: &Theme) -> Vec<AnyElement> {
        let c = theme.colors();
        vec![
            group_head(theme, "In this browser").into_any_element(),
            inset_group(
                theme,
                [inset_row(theme)
                    .items_start()
                    .child(
                        icon(IconName::HardDrive, 16., 1.75)
                            .flex_none()
                            .mt(px(2.))
                            .text_color(c.primary),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().child("Your writings and their history"))
                            .child(div().mt(px(2.)).meta(theme).child(
                                "Kept in this browser's storage, on this computer only. \
                                 Clearing the site's data deletes them: export what you \
                                 want to keep, or get the app to keep them as files.",
                            )),
                    )
                    .into_any_element()],
            )
            .into_any_element(),
        ]
    }

    #[cfg(feature = "desktop")]
    fn storage_pane(&self, theme: &Theme) -> Vec<AnyElement> {
        let c = theme.colors();
        let place = |title: &'static str, hint: &'static str, path: &Option<PathBuf>| {
            let shown = path.clone();
            inset_row(theme)
                .items_start()
                .child(
                    icon(IconName::Folder, 16., 1.75)
                        .flex_none()
                        .mt(px(2.))
                        .text_color(c.primary),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().child(title))
                        .child(div().mt(px(2.)).meta(theme).child(hint))
                        .child(
                            div()
                                .mt(px(6.))
                                .font_family(theme::MONO)
                                .text_size(px(12.))
                                .text_color(crate::ui::mix(c.foreground.into(), 80.))
                                .child(path.as_ref().map_or_else(
                                    || "Not set".to_string(),
                                    |p| p.display().to_string(),
                                )),
                        ),
                )
                .child(
                    button(
                        gpui::SharedString::from(format!("show-{title}")),
                        None,
                        "Show",
                        ButtonKind::Secondary,
                        shown.is_some(),
                        theme,
                    )
                    .when_some(shown, |b, path| {
                        b.on_click(move |_, _, cx| {
                            if memoire_core::disk::exists(&path) {
                                cx.reveal_path(&path);
                            } else {
                                cx.reveal_path(path.parent().unwrap_or(&path));
                            }
                        })
                    }),
                )
                .into_any_element()
        };
        let log = crate::log::file();
        vec![
            group_head(theme, "On this machine").into_any_element(),
            inset_group(
                theme,
                [
                    place(
                        "Content directory",
                        "Where your writings are stored as Markdown files.",
                        &self.content_dir,
                    ),
                    place(
                        "History directory",
                        "Where version history for each writing is kept.",
                        &self.history_dir,
                    ),
                    place(
                        "Log",
                        "What went wrong, if anything did. Worth attaching to a bug report.",
                        &log,
                    ),
                ],
            )
            .into_any_element(),
        ]
    }
}

impl Focusable for SettingsScreen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SettingsScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let c = theme.colors();
        let l = theme.layout();
        let title = PANES
            .iter()
            .find(|(pane, ..)| *pane == self.pane)
            .map_or("Settings", |(_, label, _)| *label);
        let sidebar = self.sidebar(&theme, cx);
        let store = cx.global::<Store>().clone();
        let body = match self.pane {
            Pane::Writing => self.writing_pane(&theme, &store, cx),
            Pane::Appearance => Self::appearance_pane(&theme, &store, cx),
            #[cfg(feature = "desktop")]
            Pane::Storage => {
                let mut pane = self.storage_pane(&theme);
                pane.extend(self.backups_section(&theme, cx));
                pane
            }
            #[cfg(not(feature = "desktop"))]
            Pane::Storage => self.storage_pane(&theme),
            #[cfg(feature = "desktop")]
            Pane::Ai => self.ai_pane(&theme, cx),
            #[cfg(feature = "desktop")]
            Pane::Sync => self.sync_pane(&theme, cx),
            #[cfg(feature = "desktop")]
            Pane::Updates => Self::updates_pane(&theme, cx),
        };

        div()
            .id("settings")
            .key_context("Settings")
            .track_focus(&self.focus)
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .gap(px(12.))
            .font_family(theme::system_ui())
            .text_size(px(13.))
            .child(sidebar)
            .child(
                div()
                    .lifted(&theme)
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .rounded(px(l.radius_group))
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .h(px(l.toolbar_height))
                            .pl(px(l.toolbar_pad_left))
                            .pr(px(l.toolbar_pad_right))
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.foreground)
                            .child(title),
                    )
                    .child(
                        div()
                            .id("settings-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(
                                div()
                                    .mx_auto()
                                    .w_full()
                                    .max_w(px(640.))
                                    .flex()
                                    .flex_col()
                                    .px(px(32.))
                                    .pt(px(8.))
                                    .pb(px(64.))
                                    .children(body),
                            ),
                    ),
            )
    }
}
