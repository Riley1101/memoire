//! Settings (`routes/settings/+page.svelte`): a sidebar of panes and one pane
//! at a time on the paper. Every choice is saved under the Svelte app's own
//! key, so both apps keep reading the same settings.
//!
//! Ported so far: Writing, Appearance, Storage, Cloud sync and Updates. AI
//! comes with the features it configures; until then a pane for it would
//! hold controls that do nothing.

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pane {
    Writing,
    Appearance,
    Storage,
    // A browser has no cloud sync: the library is the browser's own.
    #[cfg(feature = "desktop")]
    Sync,
    // A browser always runs the site's latest build.
    #[cfg(feature = "desktop")]
    Updates,
}

const PANES: &[(Pane, &str, IconName)] = &[
    (Pane::Writing, "Writing", IconName::PenLine),
    (Pane::Appearance, "Appearance", IconName::Palette),
    (Pane::Storage, "Storage", IconName::HardDrive),
    #[cfg(feature = "desktop")]
    (Pane::Sync, "Cloud sync", IconName::Cloud),
    #[cfg(feature = "desktop")]
    (Pane::Updates, "Updates", IconName::Sparkles),
];

/// The choice of preferred storage, as the Svelte pane offers it.
#[cfg(feature = "desktop")]
const PROVIDERS: [(SyncProvider, &str, Option<IconName>); 3] = [
    (SyncProvider::None, "This machine", None),
    (SyncProvider::Github, "GitHub", Some(IconName::GitBranch)),
    (SyncProvider::Dropbox, "Dropbox", Some(IconName::Box)),
];

/// `themePalette` values, with the dot each shows in.
const PALETTES: [(&str, u32); 7] = [
    ("default", 0x7d5129),
    ("zinc", 0x71717a),
    ("slate", 0x64748b),
    ("rose", 0xf43f5e),
    ("blue", 0x3b82f6),
    ("green", 0x22c55e),
    ("violet", 0x8b5cf6),
];

/// `styleFlavour` values, as `AppState.STYLE_FLAVOURS` names and explains them.
const FLAVOURS: [(&str, &str, &str); 4] = [
    (
        "paper",
        "Paper",
        "A warm page with a soft shadow and ornamental quotes. Reads like a printed manuscript.",
    ),
    (
        "default",
        "Classic",
        "Serif type on a plain background. Understated and book-like without the page effect.",
    ),
    (
        "minimal",
        "Minimal",
        "Sans-serif and airy. Closer to a plain document than a book.",
    ),
    (
        "technical",
        "Technical",
        "Compact sans-serif with code-friendly quotes. Built for notes and docs, not prose.",
    ),
];

pub struct SettingsScreen {
    pane: Pane,
    // Shown in Storage, which a browser has none of.
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    content_dir: Option<PathBuf>,
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    history_dir: Option<PathBuf>,
    shell: WeakEntity<Shell>,
    focus: FocusHandle,
    #[cfg(feature = "desktop")]
    sync: Option<Entity<Sync>>,
    /// Cloud sync's `owner/repo`, commit message and Dropbox folder.
    #[cfg(feature = "desktop")]
    repo: Entity<TextField>,
    #[cfg(feature = "desktop")]
    message: Entity<TextField>,
    #[cfg(feature = "desktop")]
    folder: Entity<TextField>,
    /// Writing's daily word goal.
    daily: Entity<TextField>,
    _subscriptions: Vec<Subscription>,
}

impl SettingsScreen {
    fn show(&mut self, pane: Pane, cx: &mut Context<Self>) {
        self.pane = pane;
        // The session and what's changed, fresh each time it shows.
        #[cfg(feature = "desktop")]
        if pane == Pane::Sync {
            self.with_sync(cx, |sync, cx| sync.refresh(cx));
        }
        cx.notify();
    }

    /// Opens on the cloud sync pane, from the sidebar's sync button.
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
        let (sync, repo, message, folder) = {
            let sync = crate::sync::sync(cx);
            let config = sync.as_ref().and_then(|s| s.read(cx).config.clone());
            let repo = cx.new(|cx| TextField::new("owner/repo", cx));
            let message = cx.new(|cx| TextField::multiline("Commit message", 3, cx));
            let folder = cx.new(|cx| TextField::new("/Memoire", cx));
            if let Some(config) = &config {
                let (r, f) = (config.github_repo.clone(), config.dropbox_folder.clone());
                repo.update(cx, |field, cx| {
                    field.set_text(r.as_deref().unwrap_or(""), cx)
                });
                folder.update(cx, |field, cx| {
                    field.set_text(f.as_deref().unwrap_or(""), cx)
                });
            }
            for field in [&repo, &message, &folder] {
                subscriptions.push(cx.subscribe(field, Self::field_event));
            }
            if let Some(sync) = &sync {
                subscriptions.push(cx.observe(sync, |_, _, cx| cx.notify()));
            }
            if let Some(updater) = crate::updater::updater(cx) {
                subscriptions.push(cx.observe(&updater, |_, _, cx| cx.notify()));
            }
            (sync, repo, message, folder)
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
                    "Home".to_string(),
                )
                .text_color(c.muted_foreground)
                .on_click(move |_, window, cx| {
                    shell
                        .update(cx, |shell, cx| shell.go_home(None, window, cx))
                        .ok();
                }),
            )
            .child(library::head(theme, "Settings"))
            .child(nav)
            .into_any_element()
    }

    fn writing_pane(
        &self,
        theme: &Theme,
        store: &Store,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let indented = store.object("writing").get("paragraphStyle")
            == Some(&serde_json::Value::from("indented"));
        let mut paragraph = segmented(theme);
        for (id, name, on) in [
            ("spaced", "Spaced", !indented),
            ("indented", "Indented", indented),
        ] {
            paragraph = paragraph.child(
                seg_button(format!("para-{id}"), on, theme)
                    .child(name)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.update_global::<Store, _>(|store, _| {
                            store.set_in("writing", "paragraphStyle", id.into())
                        });
                        theme::refresh(cx);
                    })),
            );
        }
        let toggle = |entry: &'static str, default: bool, cx: &mut Context<Self>| {
            let on = store.writing_flag(entry, default);
            switch(format!("switch-{entry}"), on, theme).on_click(cx.listener(
                move |_, _, _, cx| {
                    cx.update_global::<Store, _>(|store, _| {
                        store.set_in("writing", entry, (!on).into())
                    });
                    cx.notify();
                },
            ))
        };
        vec![
            group_head(theme, "Editor").into_any_element(),
            inset_group(
                theme,
                [
                    inset_row(theme)
                        .child(row_label(
                            theme,
                            "Paragraph style",
                            Some(
                                "Spaced reads like a document; indented reads like a printed manuscript page, the style export uses for \"Standard manuscript format\".",
                            ),
                        ))
                        .child(paragraph)
                        .into_any_element(),
                    inset_row(theme)
                        .child(row_label(
                            theme,
                            "Smart punctuation",
                            Some(
                                "Curly quotes, em dashes from -- and ellipses from ... as you type. Backspace right after undoes one.",
                            ),
                        ))
                        .child(toggle("smartPunctuation", true, cx))
                        .into_any_element(),
                    inset_row(theme)
                        .child(row_label(
                            theme,
                            "Auto-close brackets",
                            Some(
                                "Typing an opening bracket adds its closing pair; with text selected, it wraps the selection.",
                            ),
                        ))
                        .child(toggle("autoPair", true, cx))
                        .into_any_element(),
                    inset_row(theme)
                        .child(row_label(
                            theme,
                            "Screenplays",
                            Some(
                                "Offers Screenplay on a blank page and in the menus. Screenplays you already have open as screenplays either way.",
                            ),
                        ))
                        .child({
                            let on = store.screenplays();
                            switch("switch-screenplay", on, theme).on_click(cx.listener(
                                move |_, _, _, cx| {
                                    cx.update_global::<Store, _>(|store, _| {
                                        store.set_in("writing", "screenplay", (!on).into())
                                    });
                                    // The menu bar lists it or doesn't.
                                    #[cfg(feature = "desktop")]
                                    crate::menu::set(cx);
                                    cx.notify();
                                },
                            ))
                        })
                        .into_any_element(),
                    inset_row(theme)
                        .child(row_label(
                            theme,
                            "Spellcheck",
                            Some(
                                "Underlines words the dictionary doesn't know. Right-click one for corrections, or to add it to your dictionary.",
                            ),
                        ))
                        .child(toggle("spellcheck", true, cx))
                        .into_any_element(),
                    inset_row(theme)
                        .child(row_label(
                            theme,
                            "Highlight codex names",
                            Some(if cfg!(target_os = "macos") {
                                "Underlines characters, places and things from the binder's codex. ⌘-click one to open its entry."
                            } else {
                                "Underlines characters, places and things from the binder's codex. Ctrl-click one to open its entry."
                            }),
                        ))
                        .child(toggle("codexHighlight", false, cx))
                        .into_any_element(),
                ],
            )
            .into_any_element(),
            group_head(theme, "Focus").into_any_element(),
            inset_group(
                theme,
                [inset_row(theme)
                    .child(row_label(
                        theme,
                        "Focus mode goes full screen",
                        Some(
                            "Off, focus mode just hides the app's own chrome. On, it takes the whole screen, which on macOS moves the window to its own Space.",
                        ),
                    ))
                    .child(toggle("focusFullscreen", false, cx))
                    .into_any_element(),
                inset_row(theme)
                    .child(row_label(
                        theme,
                        "Daily word goal",
                        Some(
                            "Shown next to the word count in the editor. Leave empty for no goal. Binder goals are set from the word count while writing.",
                        ),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .w(px(96.))
                            .h(px(28.))
                            .px(px(8.))
                            .rounded(px(7.))
                            .bg(theme.colors().fill)
                            .overflow_hidden()
                            .child(self.daily.clone()),
                    )
                    .into_any_element()],
            )
            .into_any_element(),
        ]
    }

    fn appearance_pane(
        &self,
        theme: &Theme,
        store: &Store,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let c = theme.colors();
        // Sets a stored value and draws everything again in the new look.
        let choose = |key: &'static str, value: &'static str, _: &mut Context<Self>| {
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                cx.update_global::<Store, _>(|store, _| {
                    store.set(key, value);
                    // A density brings its own text size, as `setDensity` does.
                    if key == "density" {
                        let density = if value == "compact" {
                            theme::Density::Compact
                        } else {
                            theme::Density::Default
                        };
                        store.set("fontSize", density.font_size().to_string());
                    }
                });
                theme::refresh(cx);
            }
        };

        let current_theme = store.get("theme").unwrap_or("system");
        let mut themes = segmented(theme);
        for (id, name, glyph) in [
            ("system", "System", IconName::Monitor),
            ("light", "Light", IconName::Sun),
            ("dark", "Dark", IconName::Moon),
        ] {
            let on = current_theme == id
                || (id == "system" && !matches!(current_theme, "light" | "dark"));
            // An icon takes its own colour, not its button's.
            let tint = if on { c.foreground } else { c.muted_foreground };
            themes = themes.child(
                seg_button(format!("theme-{id}"), on, theme)
                    .px(px(10.))
                    .child(icon(glyph, 14., 1.75).text_color(tint))
                    .child(name)
                    .on_click(choose("theme", id, cx)),
            );
        }

        let compact = store.get("density") == Some("compact");
        let mut density = segmented(theme);
        for (id, name, on) in [
            ("default", "Default", !compact),
            ("compact", "Compact", compact),
        ] {
            density = density.child(
                seg_button(format!("density-{id}"), on, theme)
                    .child(name)
                    .on_click(choose("density", id, cx)),
            );
        }

        let current_palette = store.get("themePalette").unwrap_or("default");
        let mut dots = div().flex().flex_wrap().gap(px(14.)).px(px(4.));
        for (id, colour) in PALETTES {
            let on = current_palette == id
                || (id == "default" && !PALETTES.iter().any(|(p, _)| *p == current_palette));
            // `ring-2 ring-offset-2`: a ring around the dot, a gap between.
            let ring: Hsla = if on {
                crate::ui::mix(c.foreground.into(), 60.)
            } else {
                gpui::transparent_black()
            };
            let hair = c.hair;
            let dot = div()
                .id(format!("palette-{id}"))
                .size(px(30.))
                .m(px(-4.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_2()
                .border_color(ring)
                .cursor_pointer()
                .when(!on, |d| d.hover(move |s| s.border_color(hair)))
                .tooltip(move |_, cx| cx.new(|_| crate::ui::Tooltip(id.into())).into())
                .on_click(choose("themePalette", id, cx))
                .child(div().size(px(22.)).rounded_full().bg(rgb(colour)));
            dots = dots.child(dot);
        }

        let current_flavour = store.get("styleFlavour").unwrap_or("paper");
        let radius = px(theme.layout().radius_group);
        let flavours = FLAVOURS
            .iter()
            .enumerate()
            .map(|(i, &(id, name, description))| {
                let on = current_flavour == id
                    || (id == "paper" && !FLAVOURS.iter().any(|(f, ..)| *f == current_flavour));
                let fill = c.fill;
                let mut row = inset_row(theme)
                    .id(format!("flavour-{id}"))
                    .cursor_pointer()
                    .child(row_label(theme, name, Some(description)))
                    .children(on.then(|| {
                        icon(IconName::Check, 16., 2.)
                            .flex_none()
                            .text_color(c.primary)
                    }))
                    .on_click(choose("styleFlavour", id, cx))
                    // The group can't clip a row's fill to its rounded corners.
                    .when(i == 0, |r| r.rounded_t(radius))
                    .when(i == FLAVOURS.len() - 1, |r| r.rounded_b(radius));
                row = if on {
                    row.bg(c.selection)
                } else {
                    row.hover(move |s| s.bg(fill))
                };
                row.into_any_element()
            });

        vec![
            group_head(theme, "Look").into_any_element(),
            inset_group(
                theme,
                [
                    inset_row(theme)
                        .child(row_label(
                            theme,
                            "Theme",
                            Some("Light, dark, or follow your system setting."),
                        ))
                        .child(themes)
                        .into_any_element(),
                    inset_row(theme)
                        .child(row_label(
                            theme,
                            "Density",
                            Some("Text size and spacing of the writing."),
                        ))
                        .child(density)
                        .into_any_element(),
                    inset_row(theme)
                        .flex_wrap()
                        .child(row_label(theme, "Accent colour", None))
                        .child(dots)
                        .into_any_element(),
                ],
            )
            .into_any_element(),
            group_head(theme, "Style").into_any_element(),
            div()
                .mx(px(12.))
                .mb(px(8.))
                .mt(px(-4.))
                .meta(theme)
                .child("How the page itself looks: typeface, spacing and the paper effect.")
                .into_any_element(),
            inset_group(theme, flavours).into_any_element(),
        ]
    }

    /// A browser's library has no folder to show: it is the browser's.
    #[cfg(not(feature = "desktop"))]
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
                            // The log may not be written yet: its folder, then.
                            if memoire_core::disk::exists(&path) {
                                cx.reveal_path(&path)
                            } else {
                                cx.reveal_path(path.parent().unwrap_or(&path))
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

/// Cloud sync: the desktop's, a browser having no other place to keep a library.
#[cfg(feature = "desktop")]
impl SettingsScreen {
    fn with_sync(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut Sync, &mut Context<Sync>)) {
        if let Some(sync) = &self.sync {
            sync.update(cx, f);
        }
    }

    fn save_repo(&mut self, cx: &mut Context<Self>) {
        let repo = self.repo.read(cx).text().trim().to_string();
        if !repo.is_empty() {
            self.with_sync(cx, |sync, cx| sync.github_set_repo(repo, cx));
        }
    }

    fn save_folder(&mut self, cx: &mut Context<Self>) {
        let folder = self.folder.read(cx).text().trim().to_string();
        if !folder.is_empty() {
            self.with_sync(cx, |sync, cx| sync.dropbox_set_folder(folder, cx));
        }
    }

    /// What came down from GitHub or Dropbox shows in the library.
    fn reload_after(&self) -> impl FnOnce(&mut App) + 'static {
        let shell = self.shell.clone();
        move |cx| {
            shell.update(cx, |shell, cx| shell.reload_library(cx)).ok();
        }
    }

    /// Software update (`activeSection === 'updates'`): the version running,
    /// a button to look now or restart, the download's progress and the
    /// release's notes.
    fn updates_pane(&self, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        use crate::updater::{self, Status};
        let Some(updater) = updater::updater(cx) else {
            return Vec::new();
        };
        let c = theme.colors();
        let state = updater.read(cx);
        let (status, available, last_checked) = (
            state.status.clone(),
            state.available.clone(),
            state.last_checked,
        );
        let can_update = state.can_update();
        let busy = state.is_busy();

        let hint = if can_update {
            "Memoire checks for new versions in the background and downloads them quietly. \
             Nothing installs until you restart."
        } else if cfg!(debug_assertions) {
            "A build run from source doesn't update itself."
        } else {
            "This copy was installed by a package manager: update it there."
        };
        let action = if status == Status::Ready {
            button(
                "update-restart",
                Some(IconName::RefreshCw),
                "Restart to update",
                ButtonKind::Primary,
                true,
                theme,
            )
            .on_click(|_, window, cx| updater::restart(window, cx))
        } else {
            let label = match status {
                Status::Checking => "Checking…",
                Status::Downloading(_) => "Downloading…",
                Status::Installing => "Installing…",
                _ => "Check for updates",
            };
            button(
                "update-check",
                (!busy).then_some(IconName::RefreshCw),
                label,
                ButtonKind::Secondary,
                can_update && !busy,
                theme,
            )
            .on_click(move |_, _, cx| {
                if let Some(updater) = updater::updater(cx) {
                    updater.update(cx, |updater, cx| updater.check(false, cx));
                }
            })
        };
        let mut rows = vec![
            inset_row(theme)
                .child(row_label(
                    theme,
                    format!("Memoire {}", updater::VERSION),
                    Some(hint),
                ))
                .child(action)
                .into_any_element(),
        ];
        if let Status::Downloading(Some(progress)) = status {
            rows.push(
                inset_row(theme)
                    .child(
                        div()
                            .w_full()
                            .h(px(6.))
                            .rounded_full()
                            .overflow_hidden()
                            .bg(c.fill)
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui::relative(progress))
                                    .rounded_full()
                                    .bg(c.primary),
                            ),
                    )
                    .into_any_element(),
            );
        }
        match (&status, available) {
            (Status::Downloading(_) | Status::Ready | Status::Installing, Some(available)) => {
                rows.push(
                    inset_row(theme)
                        .flex_col()
                        .items_start()
                        .gap(px(4.))
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .child(format!("Version {}", available.version)),
                        )
                        .children(available.notes.map(|notes| {
                            div()
                                .id("update-notes")
                                .max_h(px(160.))
                                .overflow_y_scroll()
                                .meta(theme)
                                .child(notes)
                        }))
                        .into_any_element(),
                );
            }
            (Status::UpToDate, _) => rows.push(
                inset_row(theme)
                    .meta(theme)
                    .child("You're on the latest version.")
                    .into_any_element(),
            ),
            (Status::Error(error), _) => rows.push(
                inset_row(theme)
                    .text_color(c.destructive)
                    .child(error.clone())
                    .into_any_element(),
            ),
            _ => {}
        }

        let mut pane = vec![
            group_head(theme, "Software update").into_any_element(),
            inset_group(theme, rows).into_any_element(),
        ];
        if let Some(when) = last_checked {
            pane.push(
                div()
                    .mt(px(8.))
                    .mx(px(12.))
                    .meta(theme)
                    .child(format!("Last checked {}", crate::time::when(when)))
                    .into_any_element(),
            );
        }
        pane
    }

    fn sync_pane(&self, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(sync) = self.sync.clone() else {
            return Vec::new();
        };
        let c = theme.colors();
        let provider = sync.read(cx).provider();

        let mut picker = segmented(theme);
        for (id, name, glyph) in PROVIDERS {
            let on = provider == id;
            let choice = id.clone();
            picker = picker.child(
                seg_button(format!("provider-{name}"), on, theme)
                    .children(glyph.map(|g| {
                        icon(g, 14., 1.75).text_color(if on {
                            c.foreground
                        } else {
                            c.muted_foreground
                        })
                    }))
                    .child(name)
                    .on_click(cx.listener(move |screen, _, _, cx| {
                        let choice = choice.clone();
                        screen.with_sync(cx, |sync, cx| sync.set_provider(choice, cx));
                    })),
            );
        }
        // One card that reads top-down: where to sync, then the account
        // there. Switching keeps the other one's settings.
        let head = inset_row(theme)
            .flex_wrap()
            .child(row_label(theme, "Sync with", None))
            .child(picker)
            .into_any_element();
        match provider {
            SyncProvider::Github => self.github_groups(&sync, head, theme, cx),
            SyncProvider::Dropbox => self.dropbox_groups(&sync, head, theme, cx),
            SyncProvider::None => vec![
                inset_group(
                    theme,
                    [
                        head,
                        inset_row(theme)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .meta(theme)
                                    .child("Your writing stays on this machine."),
                            )
                            .into_any_element(),
                    ],
                )
                .into_any_element(),
            ],
        }
    }

    fn github_groups(
        &self,
        sync: &Entity<Sync>,
        head: AnyElement,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let state = sync.read(cx);
        let gh = &state.github;
        let auto_push = state.config.as_ref().is_some_and(|c| c.auto_push_on_exit);
        let user = gh.user.clone();
        let device = gh
            .device
            .as_ref()
            .map(|d| (d.user_code.clone(), d.verification_uri.clone()));
        let (checking, connecting, importing, pushing, loading) = (
            gh.checking,
            gh.connecting,
            gh.importing,
            gh.pushing,
            gh.loading_status,
        );
        let status: Vec<(String, String)> = gh
            .status
            .iter()
            .map(|f| (f.path.clone(), f.status.clone()))
            .collect();

        let mut account: Vec<AnyElement> = if checking {
            vec![waiting_row(theme, "Checking session…")]
        } else if let Some(user) = user {
            vec![
                inset_row(theme)
                    .child(avatar(&user.login, theme))
                    .child(account_lines(
                        user.name.clone().unwrap_or_else(|| user.login.clone()),
                        Some(format!("@{}", user.login)),
                        theme,
                    ))
                    .child(
                        button(
                            "gh-logout",
                            None,
                            "Sign out",
                            ButtonKind::Secondary,
                            true,
                            theme,
                        )
                        .on_click(cx.listener(|screen, _, _, cx| {
                            screen.with_sync(cx, |sync, cx| sync.github_logout(cx))
                        })),
                    )
                    .into_any_element(),
                inset_row(theme)
                    .child(row_label(
                        theme,
                        "Auto-push on exit",
                        Some("Push what's changed when you close Memoire."),
                    ))
                    .child(switch("gh-auto", auto_push, theme).on_click(cx.listener(
                        move |screen, _, _, cx| {
                            screen
                                .with_sync(cx, |sync, cx| sync.set_github_auto_push(!auto_push, cx))
                        },
                    )))
                    .into_any_element(),
            ]
        } else if let Some((code, uri)) = device {
            let copy = code.clone();
            vec![
                inset_row(theme)
                    .flex_col()
                    .items_start()
                    .gap(px(8.))
                    .child(div().w_full().meta(theme).child(format!(
                        "Enter this code at {uri} (opened in your browser):"
                    )))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .font_family(theme::MONO)
                                    .text_size(px(24.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(code),
                            )
                            .child(
                                button(
                                    "gh-copy",
                                    Some(IconName::Copy),
                                    "Copy",
                                    ButtonKind::Secondary,
                                    true,
                                    theme,
                                )
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        copy.clone(),
                                    ))
                                }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .items_center()
                            .child(div().flex_1().meta(theme).child("Waiting for approval…"))
                            .child(
                                button(
                                    "gh-cancel",
                                    None,
                                    "Cancel",
                                    ButtonKind::Secondary,
                                    true,
                                    theme,
                                )
                                .on_click(cx.listener(
                                    |screen, _, _, cx| {
                                        screen
                                            .with_sync(cx, |sync, cx| sync.github_cancel_login(cx))
                                    },
                                )),
                            ),
                    )
                    .into_any_element(),
            ]
        } else {
            let mut login = button(
                "gh-login",
                Some(IconName::GitBranch),
                if connecting {
                    "Connecting…"
                } else {
                    "Sign in"
                },
                ButtonKind::Primary,
                !connecting,
                theme,
            );
            if !connecting {
                login = login.on_click(cx.listener(|screen, _, _, cx| {
                    screen.with_sync(cx, |sync, cx| sync.github_login(cx))
                }));
            }
            vec![
                inset_row(theme)
                    .child(row_label(theme, "Not signed in", None))
                    .child(login)
                    .into_any_element(),
            ]
        };
        let signed_in = sync.read(cx).github.user.is_some();
        let session_error = sync.read(cx).github.session_error.clone();
        account.insert(0, head);
        let mut out: Vec<AnyElement> = notice(session_error, theme).into_iter().collect();
        out.push(inset_group(theme, account).into_any_element());
        if !signed_in {
            return out;
        }

        let repo_set = !self.repo.read(cx).text().trim().is_empty();
        let mut import = button(
            "gh-import",
            Some(IconName::DownloadCloud),
            if importing { "Importing…" } else { "Import" },
            ButtonKind::Secondary,
            repo_set && !importing,
            theme,
        );
        if repo_set && !importing {
            let done = self.reload_after();
            let done = std::cell::Cell::new(Some(done));
            import = import.on_click(cx.listener(move |screen, _, _, cx| {
                let repo = screen.repo.read(cx).text().to_string();
                if let Some(done) = done.take() {
                    screen.with_sync(cx, |sync, cx| sync.github_import(repo, done, cx));
                }
            }));
        }
        out.push(group_head(theme, "Repository").into_any_element());
        out.push(
            inset_group(
                theme,
                [inset_row(theme)
                    .flex_col()
                    .items_stretch()
                    .gap(px(8.))
                    .child(row_label(
                        theme,
                        "owner/repo",
                        Some("Where your writing is pushed. Import brings writing already there into Memoire."),
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(field_box(&self.repo, theme))
                            .child(
                                button("gh-save", None, "Save", ButtonKind::Secondary, repo_set, theme)
                                    .on_click(cx.listener(|screen, _, _, cx| screen.save_repo(cx))),
                            )
                            .child(import),
                    )
                    .into_any_element()],
            )
            .into_any_element(),
        );

        let can_push = !pushing && !self.message.read(cx).text().trim().is_empty();
        let mut push = button(
            "gh-push",
            Some(IconName::UploadCloud),
            if pushing {
                "Pushing…"
            } else {
                "Commit & Push"
            },
            ButtonKind::Primary,
            can_push,
            theme,
        );
        if can_push {
            let message = self.message.clone();
            push = push.on_click(cx.listener(move |screen, _, _, cx| {
                let text = message.read(cx).text().trim().to_string();
                let clear = message.clone();
                screen.with_sync(cx, |sync, cx| {
                    sync.github_push(
                        text,
                        move |ok, cx| {
                            if ok {
                                crate::toast::show(
                                    crate::toast::Toast::success("Pushed to GitHub"),
                                    cx,
                                );
                                clear.update(cx, |field, cx| field.set_text("", cx));
                            }
                        },
                        cx,
                    )
                });
            }));
        }
        out.push(self.changes_head(theme, cx, |sync, cx| sync.github_status(cx)));
        out.push(
            inset_group(
                theme,
                [
                    changes_list(&status, loading, "No changes to commit.", theme),
                    div()
                        .px(px(theme.layout().inset_row_pad_x))
                        .py(px(10.))
                        .child(self.message.clone())
                        .into_any_element(),
                    inset_row(theme)
                        .justify_end()
                        .child(push)
                        .into_any_element(),
                ],
            )
            .into_any_element(),
        );
        out
    }

    fn dropbox_groups(
        &self,
        sync: &Entity<Sync>,
        head: AnyElement,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let state = sync.read(cx);
        let db = &state.dropbox;
        let auto_push = state
            .config
            .as_ref()
            .is_some_and(|c| c.dropbox_auto_push_on_exit);
        let folder_saved = state
            .config
            .as_ref()
            .is_some_and(|c| c.dropbox_folder.is_some());
        let account = db.account.clone();
        let (checking, connecting, pulling, pushing, loading) = (
            db.checking,
            db.connecting,
            db.pulling,
            db.pushing,
            db.loading_status,
        );
        let status: Vec<(String, String)> = db
            .status
            .iter()
            .map(|f| (f.path.clone(), f.status.replace('_', " ")))
            .collect();

        let mut rows: Vec<AnyElement> =
            if checking {
                vec![waiting_row(theme, "Checking session…")]
            } else if let Some(account) = &account {
                vec![
                    inset_row(theme)
                        .child(avatar(&account.name, theme))
                        .child(account_lines(
                            account.name.clone(),
                            account.email.clone(),
                            theme,
                        ))
                        .child(
                            button(
                                "db-logout",
                                None,
                                "Sign out",
                                ButtonKind::Secondary,
                                true,
                                theme,
                            )
                            .on_click(cx.listener(
                                |screen, _, _, cx| {
                                    screen.with_sync(cx, |sync, cx| sync.dropbox_logout(cx))
                                },
                            )),
                        )
                        .into_any_element(),
                    inset_row(theme)
                        .child(row_label(
                            theme,
                            "Auto-push on exit",
                            Some("Push what's changed when you close Memoire."),
                        ))
                        .child(switch("db-auto", auto_push, theme).on_click(cx.listener(
                            move |screen, _, _, cx| {
                                screen.with_sync(cx, |sync, cx| {
                                    sync.set_dropbox_auto_push(!auto_push, cx)
                                })
                            },
                        )))
                        .into_any_element(),
                ]
            } else if connecting {
                vec![
                inset_row(theme)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                "Approve Memoire in the Dropbox page that opened in your browser.",
                            )
                            .child(div().mt(px(2.)).meta(theme).child("Waiting for approval…")),
                    )
                    .child(
                        button("db-cancel", None, "Cancel", ButtonKind::Secondary, true, theme)
                            .on_click(cx.listener(|screen, _, _, cx| {
                                screen.with_sync(cx, |sync, cx| sync.dropbox_cancel_login(cx))
                            })),
                    )
                    .into_any_element(),
            ]
            } else {
                vec![
                    inset_row(theme)
                        .child(row_label(theme, "Not signed in", None))
                        .child(
                            button(
                                "db-login",
                                Some(IconName::Box),
                                "Sign in",
                                ButtonKind::Primary,
                                true,
                                theme,
                            )
                            .on_click(cx.listener(
                                |screen, _, _, cx| {
                                    screen.with_sync(cx, |sync, cx| sync.dropbox_login(cx))
                                },
                            )),
                        )
                        .into_any_element(),
                ]
            };
        let session_error = sync.read(cx).dropbox.session_error.clone();
        rows.insert(0, head);
        let mut out: Vec<AnyElement> = notice(session_error, theme).into_iter().collect();
        out.push(inset_group(theme, rows).into_any_element());
        if account.is_none() {
            return out;
        }

        let typed = !self.folder.read(cx).text().trim().is_empty();
        let mut pull = button(
            "db-pull",
            Some(IconName::DownloadCloud),
            if pulling { "Pulling…" } else { "Pull" },
            ButtonKind::Secondary,
            typed && !pulling,
            theme,
        );
        if typed && !pulling {
            let done = std::cell::Cell::new(Some(self.reload_after()));
            pull = pull.on_click(cx.listener(move |screen, _, _, cx| {
                let folder = screen.folder.read(cx).text().to_string();
                if let Some(done) = done.take() {
                    screen.with_sync(cx, |sync, cx| sync.dropbox_pull(folder, done, cx));
                }
            }));
        }
        out.push(group_head(theme, "Folder").into_any_element());
        out.push(
            inset_group(
                theme,
                [inset_row(theme)
                    .flex_col()
                    .items_stretch()
                    .gap(px(8.))
                    .child(row_label(
                        theme,
                        "Dropbox folder",
                        Some("Where your writing is pushed; made if it isn't there. Pull brings writing already there into Memoire."),
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(field_box(&self.folder, theme))
                            .child(
                                button("db-save", None, "Save", ButtonKind::Secondary, typed, theme)
                                    .on_click(cx.listener(|screen, _, _, cx| screen.save_folder(cx))),
                            )
                            .child(pull),
                    )
                    .into_any_element()],
            )
            .into_any_element(),
        );

        let can_push = folder_saved && !pushing;
        let mut push = button(
            "db-push",
            Some(IconName::UploadCloud),
            if pushing {
                "Pushing…"
            } else {
                "Push to Dropbox"
            },
            ButtonKind::Primary,
            can_push,
            theme,
        );
        if can_push {
            push = push.on_click(cx.listener(|screen, _, _, cx| {
                screen.with_sync(cx, |sync, cx| {
                    sync.dropbox_push(
                        |pushed, cx| match pushed {
                            Ok(result) => {
                                let mut toast = crate::toast::Toast::success(format!(
                                    "Pushed {} to Dropbox",
                                    files(result.uploaded)
                                ));
                                if result.conflicts > 0 {
                                    toast = toast.description(format!(
                                        "Skipped {} changed on both sides: pull to keep both versions.",
                                        files(result.conflicts)
                                    ));
                                }
                                crate::toast::show(toast, cx);
                            }
                            Err(error) => crate::toast::show(
                                crate::toast::Toast::error("Push failed").description(error),
                                cx,
                            ),
                        },
                        cx,
                    )
                });
            }));
        }
        out.push(self.changes_head(theme, cx, |sync, cx| sync.dropbox_status(cx)));
        out.push(
            inset_group(
                theme,
                [
                    changes_list(&status, loading, "Everything is in sync.", theme),
                    inset_row(theme)
                        .justify_end()
                        .child(push)
                        .into_any_element(),
                ],
            )
            .into_any_element(),
        );
        out
    }

    /// "Changes", with Refresh at its end.
    fn changes_head(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
        refresh: impl Fn(&mut Sync, &mut Context<Sync>) + 'static,
    ) -> AnyElement {
        div()
            .flex()
            .items_end()
            .child(group_head(theme, "Changes").flex_1())
            .child(
                button(
                    "refresh",
                    None,
                    "Refresh",
                    ButtonKind::Secondary,
                    true,
                    theme,
                )
                .mb(px(4.))
                .on_click(cx.listener(move |screen, _, _, cx| {
                    screen.with_sync(cx, |sync, cx| refresh(sync, cx))
                })),
            )
            .into_any_element()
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
        // A copy to read from: the panes need `cx` to make their handlers.
        let store = cx.global::<Store>().clone();
        let body = match self.pane {
            Pane::Writing => self.writing_pane(&theme, &store, cx),
            Pane::Appearance => self.appearance_pane(&theme, &store, cx),
            Pane::Storage => self.storage_pane(&theme),
            #[cfg(feature = "desktop")]
            Pane::Sync => self.sync_pane(&theme, cx),
            #[cfg(feature = "desktop")]
            Pane::Updates => self.updates_pane(&theme, cx),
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

#[cfg(feature = "desktop")]
fn files(n: u32) -> String {
    format!("{n} file{}", if n == 1 { "" } else { "s" })
}

/// A row that says it's waiting.
#[cfg(feature = "desktop")]
fn waiting_row(theme: &Theme, text: &'static str) -> AnyElement {
    inset_row(theme)
        .child(div().flex_1().min_w_0().meta(theme).child(text))
        .into_any_element()
}

/// The account's initial in a circle: the picture would need fetching.
#[cfg(feature = "desktop")]
fn avatar(name: &str, theme: &Theme) -> AnyElement {
    let c = theme.colors();
    let initial = name
        .chars()
        .next()
        .map(|ch| ch.to_uppercase().to_string())
        .unwrap_or_default();
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(32.))
        .rounded_full()
        .bg(c.primary)
        .text_color(c.primary_foreground)
        .font_weight(FontWeight::SEMIBOLD)
        .child(initial)
        .into_any_element()
}

#[cfg(feature = "desktop")]
fn account_lines(name: String, detail: Option<String>, theme: &Theme) -> AnyElement {
    div()
        .flex_1()
        .min_w_0()
        .child(div().truncate().font_weight(FontWeight::MEDIUM).child(name))
        .children(detail.map(|d| div().truncate().meta(theme).child(d)))
        .into_any_element()
}

/// A text field in its fill well, stretching.
#[cfg(feature = "desktop")]
fn field_box(field: &Entity<TextField>, theme: &Theme) -> AnyElement {
    div()
        .flex()
        .flex_1()
        .min_w(px(160.))
        .items_center()
        .h(px(28.))
        .px(px(8.))
        .rounded(px(7.))
        .bg(theme.colors().fill)
        .overflow_hidden()
        .child(field.clone())
        .into_any_element()
}

/// The files that differ, path and how; or why there are none.
#[cfg(feature = "desktop")]
fn changes_list(
    status: &[(String, String)],
    loading: bool,
    empty: &'static str,
    theme: &Theme,
) -> AnyElement {
    if loading {
        return waiting_row(theme, "Loading status…");
    }
    if status.is_empty() {
        return waiting_row(theme, empty);
    }
    let c = theme.colors();
    div()
        .id("changes")
        .max_h(px(160.))
        .overflow_y_scroll()
        .py(px(6.))
        .children(status.iter().map(|(path, how)| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .px(px(theme.layout().inset_row_pad_x))
                .py(px(3.))
                .text_size(px(12.))
                .child(
                    div()
                        .truncate()
                        .font_family(theme::MONO)
                        .child(path.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(if how == "conflict" {
                            c.destructive
                        } else {
                            c.muted_foreground
                        })
                        .child(how.clone()),
                )
        }))
        .into_any_element()
}

/// A failure to read the session, over the account it's about.
#[cfg(feature = "desktop")]
fn notice(error: Option<String>, theme: &Theme) -> Option<AnyElement> {
    let c = theme.colors();
    error.map(|error| {
        div()
            .w_full()
            .mb(px(8.))
            .px(px(12.))
            .py(px(8.))
            .rounded(px(8.))
            .bg(crate::ui::mix(c.destructive.into(), 10.))
            .text_size(px(12.))
            .line_height(px(17.))
            .text_color(c.destructive)
            .child(format!("Couldn't read the session: {error}"))
            .into_any_element()
    })
}
