//! The writing pane: the editor's habits, spelling and goals.

use super::*;
use crate::store::key;

impl SettingsScreen {
    pub(super) fn writing_pane(
        &self,
        theme: &Theme,
        store: &Store,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let indented = store.object(key::WRITING).get("paragraphStyle")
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
                            store.set_in("writing", "paragraphStyle", id.into());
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
                        store.set_in("writing", entry, (!on).into());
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
                                        store.set_in("writing", "screenplay", (!on).into());
                                    });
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
}
