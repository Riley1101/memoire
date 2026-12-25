//! The updates pane: the version running, and a newer one when there is one.

use super::*;

impl SettingsScreen {
    pub(super) fn updates_pane(theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
}
