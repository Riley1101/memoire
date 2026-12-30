//! Backups, under Storage: make one, choose where they go, and restore one,
//! from the list or from a file.

use super::*;
use crate::backup;
use crate::time;
use chrono::Local as LocalTime;
use memoire_core::backup::{Backup, Kind};
use std::path::Path;

const SHOWN: usize = 8;

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Daily => "Daily",
        Kind::Manual => "Made by you",
        Kind::BeforeImport => "Before an import",
        Kind::BeforeRestore => "Before a restore",
    }
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1_000_000 => format!("{} KB", bytes.div_ceil(1000)),
        1_000_000..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}

fn made(backup: &Backup) -> String {
    backup.made.format("%b %-d, %Y, %H:%M").to_string()
}

fn last_made(list: &[Backup]) -> String {
    list.first()
        .and_then(|backup| backup.made.and_local_timezone(LocalTime).earliest())
        .map_or_else(
            || "None yet. One is made each day you use Memoire.".to_string(),
            |last| format!("Last one {}.", time::when(time::system(last.to_utc()))),
        )
}

impl SettingsScreen {
    pub(super) fn refresh_backups(&mut self, cx: &mut Context<Self>) {
        self.restoring = None;
        if let Some(backups) = backup::backups(cx) {
            backups.update(cx, |_, cx| backup::Backups::refresh(cx));
        }
    }

    fn pick(
        directories: bool,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, PathBuf, &mut Context<Self>) + 'static,
    ) {
        let picked = crate::files::pick(
            gpui::PathPromptOptions {
                files: !directories,
                directories,
                multiple: false,
                prompt: Some("Choose".into()),
            },
            cx,
        );
        cx.spawn(async move |screen, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(path) = paths.into_iter().next()
            {
                screen
                    .update(cx, |screen, cx| {
                        then(screen, path, cx);
                        cx.notify();
                    })
                    .ok();
            }
        })
        .detach();
    }

    fn keep_backups_in(&mut self, folder: Option<PathBuf>, cx: &mut Context<Self>) {
        if folder.as_deref().is_some_and(|f| !backup::can_hold(f)) {
            crate::toast::error(
                "Choose another folder",
                "Backups can't be kept inside your library or its history.",
                cx,
            );
            return;
        }
        self.with_sync(cx, |sync, cx| sync.set_backup_dir(folder, cx));
        self.refresh_backups(cx);
    }

    pub(super) fn backups_section(&self, theme: &Theme, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(backups) = backup::backups(cx) else {
            return Vec::new();
        };
        let backups = backups.read(cx);
        let working = backups.working;
        let act = |id: &'static str, label: &'static str, kind: ButtonKind| {
            button(id, None, label, kind, !working, theme)
        };

        let picked = self
            .sync
            .as_ref()
            .and_then(|sync| sync.read(cx).config.as_ref()?.backup_dir.clone());
        let folder = backup::folder();
        let missing = picked.is_some() && picked != folder;
        let hint = "Your writings, their history, notes and settings, in one file. \
                    Sign-ins aren't included.";
        let place = match (&folder, missing) {
            (_, true) => "The folder you chose isn't there, so backups go to the usual one. \
                          Keep them on another disk in case this one fails."
                .to_string(),
            _ => "A backup on another disk is safe if this one fails.".to_string(),
        };
        let shown = folder.clone();
        let mut out = vec![
            group_head(theme, "Backups").into_any_element(),
            inset_group(
                theme,
                [
                    inset_row(theme)
                        .child(row_label(theme, last_made(&backups.list), Some(hint)))
                        .child(
                            act(
                                "backup-now",
                                if working { "Working…" } else { "Back up now" },
                                ButtonKind::Primary,
                            )
                            .when(!working, |b| {
                                b.on_click(|_, _, cx| {
                                    if let Some(backups) = backup::backups(cx) {
                                        backups.update(cx, backup::Backups::make_now);
                                    }
                                })
                            }),
                        )
                        .into_any_element(),
                    inset_row(theme)
                        .child(row_label(
                            theme,
                            folder.as_deref().map_or_else(
                                || "Not set".into(),
                                |f: &Path| f.display().to_string(),
                            ),
                            Some(&place),
                        ))
                        .when(picked.is_some(), |row| {
                            row.child(
                                act("backup-usual", "Use default", ButtonKind::Ghost).on_click(
                                    cx.listener(|screen, _, _, cx| {
                                        screen.keep_backups_in(None, cx);
                                    }),
                                ),
                            )
                        })
                        .when_some(shown, |row, folder| {
                            row.child(act("backup-show", "Show", ButtonKind::Secondary).on_click(
                                move |_, _, cx| {
                                    if folder.exists() {
                                        cx.reveal_path(&folder);
                                    } else {
                                        cx.reveal_path(folder.parent().unwrap_or(&folder));
                                    }
                                },
                            ))
                        })
                        .child(
                            act("backup-choose", "Choose…", ButtonKind::Secondary).on_click(
                                cx.listener(|_, _, _, cx| {
                                    Self::pick(true, cx, |screen, folder, cx| {
                                        screen.keep_backups_in(Some(folder), cx);
                                    });
                                }),
                            ),
                        )
                        .into_any_element(),
                ],
            )
            .into_any_element(),
            group_head(theme, "Restore").into_any_element(),
        ];

        if let Some(path) = &self.restoring {
            let what = backups
                .list
                .iter()
                .find(|backup| backup.path == *path)
                .map_or_else(
                    || {
                        path.file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    },
                    made,
                );
            let path = path.clone();
            out.push(
                inset_group(
                    theme,
                    [inset_row(theme)
                        .child(row_label(
                            theme,
                            format!("Go back to {what}?"),
                            Some(
                                "Your library, history, notes and settings become what they were \
                                 then. What you have now is backed up first. Memoire restarts.",
                            ),
                        ))
                        .child(act("restore-no", "Cancel", ButtonKind::Ghost).on_click(
                            cx.listener(|screen, _, _, cx| {
                                screen.restoring = None;
                                cx.notify();
                            }),
                        ))
                        .child(
                            act(
                                "restore-yes",
                                if working {
                                    "Checking…"
                                } else {
                                    "Restore and restart"
                                },
                                ButtonKind::Destructive,
                            )
                            .when(!working, |b| {
                                b.on_click(move |_, window, cx| {
                                    if let Some(backups) = backup::backups(cx) {
                                        backups.update(cx, |backups, cx| {
                                            backups.restore(path.clone(), window, cx);
                                        });
                                    }
                                })
                            }),
                        )
                        .into_any_element()],
                )
                .into_any_element(),
            );
            return out;
        }

        let mut rows: Vec<AnyElement> = backups
            .list
            .iter()
            .take(SHOWN)
            .enumerate()
            .map(|(i, backup)| {
                let path = backup.path.clone();
                let hint = format!("{} · {}", kind_name(backup.kind), size(backup.size));
                inset_row(theme)
                    .child(row_label(theme, made(backup), Some(&hint)))
                    .child(
                        button(
                            ("restore", i),
                            None,
                            "Restore",
                            ButtonKind::Secondary,
                            !working,
                            theme,
                        )
                        .on_click(cx.listener(move |screen, _, _, cx| {
                            screen.restoring = Some(path.clone());
                            cx.notify();
                        })),
                    )
                    .into_any_element()
            })
            .collect();
        rows.push(
            inset_row(theme)
                .child(row_label(
                    theme,
                    "From a file",
                    Some("An older backup, or one from another computer."),
                ))
                .child(
                    act("restore-file", "Choose…", ButtonKind::Secondary).on_click(cx.listener(
                        |_, _, _, cx| {
                            Self::pick(false, cx, |screen, path, _| screen.restoring = Some(path));
                        },
                    )),
                )
                .into_any_element(),
        );
        out.push(inset_group(theme, rows).into_any_element());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[test]
    fn sizes_read_well() {
        assert_eq!(size(1), "1 KB");
        assert_eq!(size(356_000), "356 KB");
        assert_eq!(size(2_340_000), "2.3 MB");
        assert_eq!(size(4_000_000_000), "4.0 GB");
    }

    #[gpui::test]
    fn a_restore_is_asked_about_first(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Store::default());
            theme::refresh(cx);
            crate::toast::init(cx);
            let made = chrono::NaiveDate::from_ymd_opt(2026, 12, 29)
                .and_then(|day| day.and_hms_opt(12, 0, 0))
                .unwrap();
            backup::pretend(
                vec![Backup {
                    path: "/b/one.zip".into(),
                    made,
                    kind: Kind::Daily,
                    size: 1,
                }],
                cx,
            );
        });
        let (screen, cx) = cx.add_window_view(|_, cx| {
            SettingsScreen::new(None, None, WeakEntity::new_invalid(), cx)
        });
        screen.update(cx, |screen, cx| {
            screen.pane = Pane::Storage;
            assert_eq!(screen.backups_section(&theme::theme(cx), cx).len(), 4);
            cx.notify();
        });
        cx.run_until_parked();
        screen.update(cx, |screen, cx| {
            screen.restoring = Some("/b/one.zip".into());
            assert_eq!(screen.backups_section(&theme::theme(cx), cx).len(), 4);
            cx.notify();
        });
        cx.run_until_parked();
    }
}
