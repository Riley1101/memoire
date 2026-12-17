//! Settings (`routes/settings/+page.svelte`): a sidebar of panes and one pane
//! at a time on the paper. Every choice is saved under the Svelte app's own
//! key, so both apps keep reading the same settings.
//!
//! Ported so far: Writing, Appearance and Storage. AI, Cloud sync and Updates
//! come with the features they configure; until then a pane for them would
//! hold controls that do nothing.

use std::path::PathBuf;

use gpui::{
    AnyElement, App, Context, FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement,
    IntoElement, ParentElement, Render, StatefulInteractiveElement, Styled, WeakEntity, Window,
    div, prelude::*, px, rgb,
};

use crate::icons::{IconName, icon};
use crate::library;
use crate::shell::Shell;
use crate::store::Store;
use crate::theme::{self, Theme};
use crate::ui::{
    Chrome, group_head, inset_group, inset_row, row_label, seg_button, segmented, switch,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pane {
    Writing,
    Appearance,
    Storage,
}

const PANES: [(Pane, &str, IconName); 3] = [
    (Pane::Writing, "Writing", IconName::PenLine),
    (Pane::Appearance, "Appearance", IconName::Palette),
    (Pane::Storage, "Storage", IconName::HardDrive),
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
    content_dir: Option<PathBuf>,
    history_dir: Option<PathBuf>,
    shell: WeakEntity<Shell>,
    focus: FocusHandle,
}

impl SettingsScreen {
    pub fn new(
        content_dir: Option<PathBuf>,
        history_dir: Option<PathBuf>,
        shell: WeakEntity<Shell>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            pane: Pane::Writing,
            content_dir,
            history_dir,
            shell,
            focus: cx.focus_handle(),
        }
    }

    fn sidebar(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let shell = self.shell.clone();
        let mut nav = div().flex().flex_col().gap(px(1.));
        for (pane, label, glyph) in PANES {
            let mut row = library::row(
                theme,
                format!("pane-{label}"),
                library::row_icon(theme, glyph),
                label.to_string(),
            )
            .on_click(cx.listener(move |screen, _, _, cx| {
                screen.pane = pane;
                cx.notify();
            }));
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
                    "Writings".to_string(),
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
                        store.set("fontSize", if value == "compact" { "16" } else { "20" });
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

    fn storage_pane(&self, theme: &Theme) -> Vec<AnyElement> {
        let c = theme.colors();
        let place = |title: &'static str, hint: &'static str, path: &Option<PathBuf>| {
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
                .into_any_element()
        };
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
        // A copy to read from: the panes need `cx` to make their handlers.
        let store = cx.global::<Store>().clone();
        let body = match self.pane {
            Pane::Writing => self.writing_pane(&theme, &store, cx),
            Pane::Appearance => self.appearance_pane(&theme, &store, cx),
            Pane::Storage => self.storage_pane(&theme),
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
