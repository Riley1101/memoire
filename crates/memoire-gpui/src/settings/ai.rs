//! The AI pane: turning the assistant on, who answers (OpenRouter with a key,
//! or the writer's own Claude Code) and the settings of the one chosen. Claude
//! Code has no "Sign out" here: that would sign the writer out of it everywhere.
//! The key is kept by `memoire_core::secret`, never in `config.yaml`;
//! the switch and the model are saved there under the names 0.3 used. What it
//! has cost so far comes last (`usage.rs`).

use super::sync::field_box;
use super::*;
use crate::claude::{INSTALL_URL, plan_name};
use crate::companion::KEYS_URL;
use memoire_ai::claude::{self, Status};
use memoire_ai::provider;
use memoire_core::config::AiProvider;
use memoire_core::secret::PLACE;

const MODELS_URL: &str = "https://openrouter.ai/models";

impl SettingsScreen {
    pub(super) fn save_ai_key(&mut self, cx: &mut Context<Self>) {
        let key = self.ai_key.read(cx).text().trim().to_string();
        if key.is_empty() {
            return;
        }
        match provider::save_key(&key) {
            Ok(()) => {
                self.ai_key.update(cx, |field, cx| field.set_text("", cx));
                crate::toast::show(crate::toast::Toast::success("Key saved"), cx);
            }
            Err(error) => crate::toast::error("Couldn't save the key", error.to_string(), cx),
        }
        cx.notify();
    }

    fn remove_ai_key(&mut self, cx: &mut Context<Self>) {
        match provider::clear_key() {
            Ok(()) => crate::toast::show(crate::toast::Toast::success("Key removed"), cx),
            Err(error) => crate::toast::error("Couldn't remove the key", error.to_string(), cx),
        }
        self.with_sync(cx, |_, cx| cx.notify());
        cx.notify();
    }

    pub(super) fn save_ai_model(&mut self, cx: &mut Context<Self>) {
        let model = self.ai_model.read(cx).text().trim().to_string();
        let model = (!model.is_empty()).then_some(model);
        self.with_sync(cx, |sync, cx| sync.set_openrouter_model(model, cx));
        crate::toast::show(crate::toast::Toast::success("Model saved"), cx);
    }

    pub(super) fn ai_pane(&self, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(sync) = self.sync.clone() else {
            return self.usage_section(theme, cx);
        };
        let config = sync.read(cx).config.clone();
        let enabled = config.as_ref().is_some_and(|c| c.ai_enabled);
        let answers = crate::ai::answers(cx);
        let claude_model = config
            .and_then(|c| c.claude_model)
            .unwrap_or_else(|| claude::DEFAULT_MODEL.to_string());
        let engine = |label: &'static str, engine: AiProvider| {
            seg_button(label, answers == engine, theme)
                .child(label)
                .on_click(cx.listener(move |screen, _, _, cx| {
                    screen.with_sync(cx, |sync, cx| sync.set_ai_provider(engine, cx));
                    if engine == AiProvider::Claude {
                        crate::claude::look(cx);
                    }
                }))
        };
        let engines = segmented(theme)
            .child(engine("OpenRouter", AiProvider::OpenRouter))
            .child(engine("Claude Code", AiProvider::Claude));

        let toggle =
            switch("switch-ai", enabled, theme).on_click(cx.listener(move |screen, _, _, cx| {
                screen.with_sync(cx, |sync, cx| sync.set_ai_enabled(!enabled, cx));
            }));

        let size = theme.companion_size;
        let (smallest, largest) = theme::COMPANION_SIZES;
        let step = |id: &'static str, glyph: IconName, by: f32, can: bool| {
            button(id, Some(glyph), "", ButtonKind::Secondary, can, theme)
                .w(px(28.))
                .px(px(0.))
                .gap(px(0.))
                .when(can, |b| {
                    b.on_click(move |_, _, cx| theme::step_companion_size(by, cx))
                })
        };
        let sizes = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .child(step(
                "companion-smaller",
                IconName::Minus,
                -1.,
                size > smallest,
            ))
            .child(div().w(px(24.)).text_center().child(size.to_string()))
            .child(step("companion-larger", IconName::Plus, 1., size < largest));

        let mut out = vec![
            group_head(theme, "Companion").into_any_element(),
            inset_group(
                theme,
                [
                    inset_row(theme)
                    .child(row_label(
                        theme,
                        "Use AI",
                        Some(
                            "The companion reads what you ask it to and leaves notes in the \
                             side panel. The codex can fill in a sheet from what you've written and \
                             check a scene against it. Nothing is sent anywhere while this is \
                             off.",
                        ),
                    ))
                    .child(toggle)
                    .into_any_element(),
                    inset_row(theme)
                        .child(row_label(
                            theme,
                            "Runs on",
                            Some("Pay as you go, or use your own Claude plan."),
                        ))
                        .child(engines)
                        .into_any_element(),
                    inset_row(theme)
                        .child(row_label(
                            theme,
                            "Text size",
                            Some(
                                "For the companion's side panel. The text size shortcuts \
                                 change it too, while the cursor is in its message box.",
                            ),
                        ))
                        .child(sizes)
                        .into_any_element(),
                ],
            )
            .into_any_element(),
        ];
        match answers {
            AiProvider::OpenRouter => out.extend(self.open_router_rows(enabled, theme, cx)),
            AiProvider::Claude => out.extend(Self::claude_rows(enabled, &claude_model, theme, cx)),
        }
        out.extend(self.usage_section(theme, cx));
        out
    }

    fn open_router_rows(
        &self,
        enabled: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let config = self.sync.as_ref().and_then(|s| s.read(cx).config.clone());
        let saved_model = config.and_then(|c| c.openrouter_model).unwrap_or_default();
        let has_key = provider::has_key();
        let typed_key = !self.ai_key.read(cx).text().trim().is_empty();
        let typed_model = self.ai_model.read(cx).text().trim().to_string();
        let status = if has_key {
            format!("A key is saved {PLACE}. Paste a new one to replace it.")
        } else {
            format!("Memoire sends requests to OpenRouter with your own key. It's kept {PLACE}.")
        };
        let mut key_buttons = div().flex().items_center().gap(px(8.)).child(
            button(
                "ai-key-save",
                None,
                "Save",
                ButtonKind::Secondary,
                typed_key,
                theme,
            )
            .on_click(cx.listener(|screen, _, _, cx| screen.save_ai_key(cx))),
        );
        if has_key {
            key_buttons = key_buttons.child(
                button(
                    "ai-key-remove",
                    None,
                    "Remove",
                    ButtonKind::Ghost,
                    true,
                    theme,
                )
                .on_click(cx.listener(|settings, _, _, cx| settings.remove_ai_key(cx))),
            );
        }

        let model_changed = typed_model != saved_model;

        let mut out = vec![group_head(theme, "OpenRouter").into_any_element()];
        out.push(
            inset_group(
                theme,
                [
                    inset_row(theme)
                        .flex_col()
                        .items_stretch()
                        .gap(px(8.))
                        .child(row_label(theme, "API key", Some(&status)))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(field_box(&self.ai_key, theme))
                                .child(key_buttons),
                        )
                        .into_any_element(),
                    inset_row(theme)
                        .child(row_label(
                            theme,
                            "Get a key",
                            Some("Create one on OpenRouter, then paste it above."),
                        ))
                        .child(
                            button(
                                "ai-get-key",
                                Some(IconName::ExternalLink),
                                "openrouter.ai/keys",
                                ButtonKind::Secondary,
                                true,
                                theme,
                            )
                            .on_click(|_, _, cx| cx.open_url(KEYS_URL)),
                        )
                        .into_any_element(),
                    inset_row(theme)
                        .flex_col()
                        .items_stretch()
                        .gap(px(8.))
                        .child(row_label(
                            theme,
                            "Model",
                            Some(
                                "Any model id from openrouter.ai/models. Leave it empty for \
                                 the default.",
                            ),
                        ))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(field_box(&self.ai_model, theme))
                                .child(
                                    button(
                                        "ai-model-save",
                                        None,
                                        "Save",
                                        ButtonKind::Secondary,
                                        model_changed,
                                        theme,
                                    )
                                    .when(model_changed, |b| {
                                        b.on_click(cx.listener(|screen, _, _, cx| {
                                            screen.save_ai_model(cx);
                                        }))
                                    }),
                                )
                                .child(
                                    button(
                                        "ai-models",
                                        Some(IconName::ExternalLink),
                                        "Browse",
                                        ButtonKind::Ghost,
                                        true,
                                        theme,
                                    )
                                    .on_click(|_, _, cx| cx.open_url(MODELS_URL)),
                                ),
                        )
                        .into_any_element(),
                ],
            )
            .into_any_element(),
        );
        if enabled && !has_key {
            out.push(Self::not_ready(
                "AI is on, but there's no key yet: add one above to use it.",
                theme,
            ));
        }
        out
    }

    fn not_ready(why: &'static str, theme: &Theme) -> AnyElement {
        div()
            .mt(px(8.))
            .meta(theme)
            .text_color(theme.colors().muted_foreground)
            .child(why)
            .into_any_element()
    }

    fn claude_state(theme: &Theme, cx: &Context<Self>) -> AnyElement {
        let c = theme.colors();
        let row = |dot: gpui::Rgba, title: &str, hint: &str| {
            inset_row(theme).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(div().flex_none().size(px(7.)).rounded_full().bg(dot))
                            .child(title.to_string()),
                    )
                    .child(
                        div()
                            .mt(px(2.))
                            .meta(theme)
                            .line_height(px(12. * 1.375))
                            .child(hint.to_string()),
                    ),
            )
        };
        let Some(claude) = crate::claude::claude(cx) else {
            return row(c.placeholder, "Claude Code can't be used now", "").into_any_element();
        };
        let again = |kind: ButtonKind| {
            let claude = claude.clone();
            button("claude-check", None, "Check again", kind, true, theme)
                .on_click(move |_, _, cx| claude.update(cx, crate::claude::Claude::check))
        };
        let state = claude.read(cx);
        if state.is_signing_in() {
            let (page, stop) = (state.page.clone(), claude.clone());
            return row(
                c.warning,
                "Waiting for your browser…",
                "Finish signing in there, then come back. This updates by itself.",
            )
            .child(
                button(
                    "claude-page",
                    None,
                    "Open again",
                    ButtonKind::Secondary,
                    page.is_some(),
                    theme,
                )
                .when_some(page, |b, page| {
                    b.on_click(move |_, _, cx| cx.open_url(&page))
                }),
            )
            .child(
                button(
                    "claude-cancel",
                    None,
                    "Cancel",
                    ButtonKind::Ghost,
                    true,
                    theme,
                )
                .on_click(move |_, _, cx| stop.update(cx, crate::claude::Claude::cancel)),
            )
            .into_any_element();
        }
        if state.is_checking() {
            return row(
                c.placeholder,
                "Looking for Claude Code…",
                "This takes a moment.",
            )
            .into_any_element();
        }
        match &state.status {
            None => row(
                c.placeholder,
                "Not checked yet",
                "Memoire hasn't looked for Claude Code.",
            )
            .child(again(ButtonKind::Secondary)),
            Some(Err(error)) => row(c.warning, "Couldn't check Claude Code", error)
                .child(again(ButtonKind::Secondary)),
            Some(Ok(Status::Missing)) => row(
                c.placeholder,
                "Claude Code isn't installed",
                "Install it from Anthropic, then come back and check again.",
            )
            .child(
                button(
                    "claude-install",
                    Some(IconName::ExternalLink),
                    "How to install",
                    ButtonKind::Secondary,
                    true,
                    theme,
                )
                .on_click(|_, _, cx| cx.open_url(INSTALL_URL)),
            )
            .child(again(ButtonKind::Ghost)),
            Some(Ok(Status::Old)) => row(
                c.warning,
                "Claude Code needs an update",
                "Run “claude update” in a terminal, then check again.",
            )
            .child(again(ButtonKind::Secondary)),
            Some(Ok(Status::SignedOut)) => {
                let claude = claude.clone();
                row(
                    c.warning,
                    "Not signed in",
                    "Opens your browser to sign in with Anthropic. Memoire never sees your \
                     password or login.",
                )
                .child(
                    button(
                        "claude-sign-in",
                        None,
                        "Sign in",
                        ButtonKind::Primary,
                        true,
                        theme,
                    )
                    .on_click(move |_, _, cx| claude.update(cx, crate::claude::Claude::sign_in)),
                )
            }
            Some(Ok(Status::Ready { email, plan })) => {
                let plan = plan.as_deref().map(plan_name);
                let who: Vec<String> = email.clone().into_iter().chain(plan).collect();
                row(c.success, "Signed in", &who.join(" · ")).child(again(ButtonKind::Ghost))
            }
        }
        .into_any_element()
    }

    fn claude_rows(
        enabled: bool,
        model: &str,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let mut models = segmented(theme);
        for (id, name) in claude::MODELS {
            models = models.child(seg_button(id, model == id, theme).child(name).on_click(
                cx.listener(move |screen, _, _, cx| {
                    screen.with_sync(cx, |sync, cx| sync.set_claude_model(id, cx));
                }),
            ));
        }
        let mut rows = vec![Self::claude_state(theme, cx)];
        if crate::ai::ready(AiProvider::Claude, cx) {
            rows.push(
                inset_row(theme)
                    .child(row_label(
                        theme,
                        "Model",
                        Some("Haiku is quick and light on your plan. Opus reads most closely."),
                    ))
                    .child(models)
                    .into_any_element(),
            );
        }
        rows.push(
            inset_row(theme)
                .child(row_label(
                    theme,
                    "What's used",
                    Some(
                        "What you send goes to Anthropic through Claude Code on this computer, \
                         and counts toward your Claude plan's limits.",
                    ),
                ))
                .into_any_element(),
        );
        let mut out = vec![
            group_head(theme, "Claude Code").into_any_element(),
            inset_group(theme, rows).into_any_element(),
        ];
        if enabled && !crate::ai::ready(AiProvider::Claude, cx) {
            out.push(Self::not_ready(
                "AI is on, but Claude Code isn't ready yet: see above.",
                theme,
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claude::Claude;
    use gpui::TestAppContext;
    use memoire_core::config::AppConfig;

    #[gpui::test]
    fn the_pane_draws_whoever_answers(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Store::default());
            theme::refresh(cx);
            crate::toast::init(cx);
        });
        let ready = Status::Ready {
            email: None,
            plan: Some("max".into()),
        };
        let states = [
            Claude::default(),
            Claude::waiting(),
            Claude::found(Status::Missing),
            Claude::found(Status::Old),
            Claude::found(Status::SignedOut),
            Claude::found(ready),
        ];
        for (i, state) in states.into_iter().enumerate() {
            cx.update(|cx| {
                let mut config = AppConfig::in_dir(std::path::Path::new("/none"));
                let claude = i > 0;
                config.ai_provider = claude.then_some(AiProvider::Claude);
                crate::sync::pretend(config, cx);
                crate::claude::pretend(state, cx);
            });
            let (screen, cx) = cx.add_window_view(|_, cx| {
                let mut screen = SettingsScreen::new(None, None, WeakEntity::new_invalid(), cx);
                screen.pane = Pane::Ai;
                screen
            });
            cx.run_until_parked();
            let parts = screen.update(cx, |s, cx| s.ai_pane(&theme::theme(cx), cx).len());
            assert_eq!(parts, 6);
            let on = screen.update(cx, |_, cx| {
                let theme = theme::theme(cx);
                SettingsScreen::claude_rows(true, "haiku", &theme, cx).len()
            });
            let ready = i == 5 || (i == 0 && memoire_ai::claude::program().is_some());
            assert_eq!(on, if ready { 2 } else { 3 }, "it says when it can't run");
        }
    }
}
