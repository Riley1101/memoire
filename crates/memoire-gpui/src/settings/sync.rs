//! The cloud sync pane: GitHub or Dropbox, the account, where the library
//! goes, and what has changed since the last push.

use super::*;

impl SettingsScreen {
    pub(super) fn with_sync(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Sync, &mut Context<Sync>),
    ) {
        if let Some(sync) = &self.sync {
            sync.update(cx, f);
        }
    }

    pub(super) fn save_repo(&mut self, cx: &mut Context<Self>) {
        let repo = self.repo.read(cx).text().trim().to_string();
        if !repo.is_empty() {
            self.with_sync(cx, |sync, cx| sync.github_set_repo(repo, cx));
        }
    }

    pub(super) fn save_folder(&mut self, cx: &mut Context<Self>) {
        let folder = self.folder.read(cx).text().trim().to_string();
        if !folder.is_empty() {
            self.with_sync(cx, |sync, cx| sync.dropbox_set_folder(folder, cx));
        }
    }

    pub(super) fn reload_after(&self) -> impl FnOnce(&mut App) + 'static {
        let shell = self.shell.clone();
        move |cx| {
            crate::library_data::synced(cx);
            shell
                .update(cx, |shell, cx| {
                    shell.companion_synced(cx);
                    shell.reload_library(cx);
                })
                .ok();
        }
    }

    pub(super) fn sync_pane(&self, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(sync) = self.sync.clone() else {
            return Vec::new();
        };
        let c = theme.colors();
        let provider = sync.read(cx).provider();

        let mut picker = segmented(theme);
        for (id, name, glyph) in PROVIDERS {
            let on = provider == id;
            let choice = id;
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
                        let choice = choice;
                        screen.with_sync(cx, |sync, cx| sync.set_provider(choice, cx));
                    })),
            );
        }
        let head = inset_row(theme)
            .flex_wrap()
            .child(row_label(theme, "Sync with", None))
            .child(picker)
            .into_any_element();
        match provider {
            SyncProvider::Github => {
                let mut groups = self.github_groups(&sync, head, theme, cx);
                groups.extend(
                    Self::notes_group(
                        "Your repository, and its history, will hold them. \
                     Turning this off later removes them, but not from its history.",
                        theme,
                        cx,
                    )
                    .unwrap_or_default(),
                );
                groups
            }
            SyncProvider::Dropbox => {
                let mut groups = self.dropbox_groups(&sync, head, theme, cx);
                groups.extend(
                    Self::notes_group(
                        "They go to your Dropbox folder. Turning this off later removes them \
                     from there and leaves them on your computers.",
                        theme,
                        cx,
                    )
                    .unwrap_or_default(),
                );
                groups
            }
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

    fn notes_group(
        hint: &'static str,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> Option<Vec<AnyElement>> {
        let store = cx.global::<Store>();
        let on = store
            .library_data()
            .filter(|d| d.is_writable())?
            .syncs_notes();
        let row = inset_row(theme)
            .child(row_label(
                theme,
                "Sync the companion's notes and conversations",
                Some(hint),
            ))
            .child(switch("sync-notes", on, theme).on_click(cx.listener(
                move |screen, _, _, cx| {
                    let data = cx.global::<Store>().library_data().cloned();
                    if let Some(Err(error)) = data.map(|data| data.set_syncs_notes(!on)) {
                        crate::toast::error("Couldn't save the setting", error.to_string(), cx);
                    }
                    screen.with_sync(cx, super::sync::Sync::refresh);
                    cx.notify();
                },
            )))
            .into_any_element();
        Some(vec![
            group_head(theme, "Notes").into_any_element(),
            inset_group(theme, [row]).into_any_element(),
        ])
    }

    pub(super) fn github_groups(
        &self,
        sync: &Entity<Sync>,
        head: AnyElement,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let state = sync.read(cx);
        let gh = &state.github;
        let auto_push = state.config.as_ref().is_some_and(|c| c.auto_push_on_exit);
        let user = gh.account.clone();
        let device = state
            .github_device
            .as_ref()
            .map(|d| (d.user_code.clone(), d.verification_uri.clone()));
        let (checking, connecting, importing, pushing, loading) = (
            gh.checking,
            gh.connecting,
            gh.pulling,
            gh.pushing,
            gh.loading_status,
        );
        let status: Vec<ChangedFile> = gh
            .status
            .iter()
            .map(|f| ChangedFile {
                path: f.path.clone(),
                how: f.change.label(),
                conflict: false,
            })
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
                            screen.with_sync(cx, super::sync::Sync::github_logout);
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
                            screen.with_sync(cx, |sync, cx| {
                                sync.set_github_auto_push(!auto_push, cx);
                            });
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
                                    ));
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
                                            .with_sync(cx, super::sync::Sync::github_cancel_login);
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
                    screen.with_sync(cx, super::sync::Sync::github_login);
                }));
            }
            vec![
                inset_row(theme)
                    .child(row_label(theme, "Not signed in", None))
                    .child(login)
                    .into_any_element(),
            ]
        };
        let signed_in = sync.read(cx).github.account.is_some();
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
                    );
                });
            }));
        }
        out.push(Self::changes_head(
            theme,
            cx,
            super::sync::Sync::github_status,
        ));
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

    pub(super) fn dropbox_groups(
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
        let status: Vec<ChangedFile> = db
            .status
            .iter()
            .map(|f| ChangedFile {
                path: f.path.clone(),
                how: f.change.label(),
                conflict: f.change == memoire_core::dropbox::Change::Conflict,
            })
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
                                    screen.with_sync(cx, super::sync::Sync::dropbox_logout);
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
                                    sync.set_dropbox_auto_push(!auto_push, cx);
                                });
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
                                screen.with_sync(cx, super::sync::Sync::dropbox_cancel_login);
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
                                    screen.with_sync(cx, super::sync::Sync::dropbox_login);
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
                                if let Some(text) = crate::sync::left_out(&result) {
                                    toast = toast.description(text);
                                }
                                crate::toast::show(toast, cx);
                            }
                            Err(error) => crate::toast::show(
                                crate::toast::Toast::error("Push failed").description(error),
                                cx,
                            ),
                        },
                        cx,
                    );
                });
            }));
        }
        out.push(Self::changes_head(
            theme,
            cx,
            super::sync::Sync::dropbox_status,
        ));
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

    pub(super) fn changes_head(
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
                    screen.with_sync(cx, |sync, cx| refresh(sync, cx));
                })),
            )
            .into_any_element()
    }
}

fn files(n: u32) -> String {
    format!("{n} file{}", if n == 1 { "" } else { "s" })
}

fn waiting_row(theme: &Theme, text: &'static str) -> AnyElement {
    inset_row(theme)
        .child(div().flex_1().min_w_0().meta(theme).child(text))
        .into_any_element()
}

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

fn account_lines(name: String, detail: Option<String>, theme: &Theme) -> AnyElement {
    div()
        .flex_1()
        .min_w_0()
        .child(div().truncate().font_weight(FontWeight::MEDIUM).child(name))
        .children(detail.map(|d| div().truncate().meta(theme).child(d)))
        .into_any_element()
}

pub(super) fn field_box(field: &Entity<TextField>, theme: &Theme) -> AnyElement {
    crate::ui::field_well(field, theme)
        .flex_1()
        .min_w(px(160.))
        .rounded(px(7.))
        .into_any_element()
}

struct ChangedFile {
    path: String,
    how: &'static str,
    conflict: bool,
}

fn changes_list(
    status: &[ChangedFile],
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
        .children(status.iter().map(|file| {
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
                        .child(file.path.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(if file.conflict {
                            c.destructive
                        } else {
                            c.muted_foreground
                        })
                        .child(file.how),
                )
        }))
        .into_any_element()
}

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

#[cfg(test)]
mod note_sync_tests {
    use super::*;
    use gpui::TestAppContext;
    use memoire_core::library_data::LibraryData;

    #[gpui::test]
    fn notes_can_be_synced_once_the_library_keeps_them(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(Store::default());
            crate::theme::refresh(cx);
        });
        let (screen, cx) = cx.add_window_view(|_, cx| {
            SettingsScreen::new(None, None, gpui::WeakEntity::new_invalid(), cx)
        });
        let rows = |cx: &mut gpui::VisualTestContext| {
            screen.update(cx, |_, cx| {
                SettingsScreen::notes_group("", &crate::theme::theme(cx), cx).map(|r| r.len())
            })
        };
        assert_eq!(rows(cx), None);

        let data = LibraryData::create(dir.path()).unwrap();
        cx.update(|_, cx| cx.global_mut::<Store>().attach(data.clone()));
        assert_eq!(rows(cx), Some(2));

        data.set_syncs_notes(true).unwrap();
        let on = cx.update(|_, cx| cx.global::<Store>().library_data().unwrap().syncs_notes());
        assert!(on);
    }
}
