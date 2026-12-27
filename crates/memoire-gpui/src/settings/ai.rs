//! The AI pane: turning the assistant on, who answers (OpenRouter with a key,
//! or a program the writer already has: Claude Code or OpenAI Codex) and the
//! settings of the one chosen. Those programs have no "Sign out" here: that
//! would sign the writer out of them everywhere. Which models there are is what
//! the program says, and OpenAI Codex can be left to choose for itself.
//! The key is kept by `memoire_core::secret`, never in `config.yaml`;
//! the switch and the model are saved there under the names 0.3 used. What it
//! has cost so far comes last (`usage.rs`).

use super::sync::field_box;
use super::*;
use crate::companion::KEYS_URL;
use crate::local_ai::{LocalAi, plan_name};
use crate::ui::{menu, menu_item, menu_rule};
use gpui::{MouseButton, MouseDownEvent, Pixels, Point, anchored, deferred};
use memoire_ai::local::{Model, Status};
use memoire_ai::{Local, claude, provider};
use memoire_core::config::AiProvider;
use memoire_core::secret::PLACE;

const MODELS_URL: &str = "https://openrouter.ai/models";

#[derive(Default)]
pub(super) struct ModelMenu {
    open: bool,
    closed_at: Option<Point<Pixels>>,
}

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
        let enabled = config.is_some_and(|c| c.ai_enabled);
        let answers = crate::ai::answers(cx);
        let engine = |label: &'static str, engine: AiProvider| {
            seg_button(label, answers == engine, theme)
                .child(label)
                .on_click(cx.listener(move |screen, _, _, cx| {
                    screen.with_sync(cx, |sync, cx| sync.set_ai_provider(engine, cx));
                    screen.models = ModelMenu::default();
                    crate::local_ai::look(engine, cx);
                }))
        };
        let engines = segmented(theme)
            .child(engine("OpenRouter", AiProvider::OpenRouter))
            .child(engine("Claude Code", AiProvider::Claude))
            .child(engine("OpenAI Codex", AiProvider::Codex));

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
                            Some("Pay as you go, or use the Claude or ChatGPT plan you have."),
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
        match Local::of(answers) {
            None => out.extend(self.open_router_rows(enabled, theme, cx)),
            Some(which) => out.extend(self.local_rows(which, enabled, theme, cx)),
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

    fn not_ready(why: impl Into<gpui::SharedString>, theme: &Theme) -> AnyElement {
        div()
            .mt(px(8.))
            .meta(theme)
            .text_color(theme.colors().muted_foreground)
            .child(why.into())
            .into_any_element()
    }

    fn local_state(which: Local, theme: &Theme, cx: &Context<Self>) -> AnyElement {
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
        let Some(ai) = crate::local_ai::get(which, cx) else {
            return row(c.placeholder, &format!("{which} can't be used now"), "")
                .into_any_element();
        };
        let again = |kind: ButtonKind| {
            let ai = ai.clone();
            button("local-check", None, "Check again", kind, true, theme)
                .on_click(move |_, _, cx| ai.update(cx, LocalAi::check))
        };
        let state = ai.read(cx);
        if state.is_signing_in() {
            let (page, stop) = (state.page.clone(), ai.clone());
            return row(
                c.warning,
                "Waiting for your browser…",
                "Finish signing in there, then come back. This updates by itself.",
            )
            .child(
                button(
                    "local-page",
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
                    "local-cancel",
                    None,
                    "Cancel",
                    ButtonKind::Ghost,
                    true,
                    theme,
                )
                .on_click(move |_, _, cx| stop.update(cx, LocalAi::cancel)),
            )
            .into_any_element();
        }
        if state.is_checking() {
            return row(
                c.placeholder,
                &format!("Looking for {which}…"),
                "This takes a moment.",
            )
            .into_any_element();
        }
        match &state.status {
            None => row(
                c.placeholder,
                "Not checked yet",
                &format!("Memoire hasn't looked for {which}."),
            )
            .child(again(ButtonKind::Secondary)),
            Some(Err(error)) => row(c.warning, &format!("Couldn't check {which}"), error)
                .child(again(ButtonKind::Secondary)),
            Some(Ok(Status::Missing)) => row(
                c.placeholder,
                &format!("{which} isn't installed"),
                &format!("Install it from {}, then come back and check again.", which.maker()),
            )
            .child(
                button(
                    "local-install",
                    Some(IconName::ExternalLink),
                    "How to install",
                    ButtonKind::Secondary,
                    true,
                    theme,
                )
                .on_click(move |_, _, cx| cx.open_url(which.install_url())),
            )
            .child(again(ButtonKind::Ghost)),
            Some(Ok(Status::Old)) => row(
                c.warning,
                &format!("{which} needs an update"),
                &format!("Run “{}” in a terminal, then check again.", which.update_command()),
            )
            .child(again(ButtonKind::Secondary)),
            Some(Ok(Status::SignedOut)) => {
                let ai = ai.clone();
                row(
                    c.warning,
                    "Not signed in",
                    &format!("Opens your browser to sign in with {}. Memoire never sees your password or login.", which.maker()),
                )
                .child(
                    button(
                        "local-sign-in",
                        None,
                        "Sign in",
                        ButtonKind::Primary,
                        true,
                        theme,
                    )
                    .on_click(move |_, _, cx| ai.update(cx, LocalAi::sign_in)),
                )
            }
            Some(Ok(Status::Ready { email, plan, .. })) => {
                let plan = plan.as_deref().map(plan_name);
                let who: Vec<String> = email.clone().into_iter().chain(plan).collect();
                row(c.success, "Signed in", &who.join(" · ")).child(again(ButtonKind::Ghost))
            }
        }
        .into_any_element()
    }

    fn chosen_model(&self, which: Local, cx: &Context<Self>) -> String {
        let config = self.sync.as_ref().and_then(|s| s.read(cx).config.clone());
        let chosen = config.and_then(|c| match which {
            Local::Claude => c.claude_model,
            Local::Codex => c.codex_model,
        });
        chosen.unwrap_or_else(|| match which {
            Local::Claude => claude::DEFAULT_MODEL.to_string(),
            Local::Codex => String::new(),
        })
    }

    fn choose_model(&mut self, which: Local, model: &str, cx: &mut Context<Self>) {
        self.models.open = false;
        self.with_sync(cx, |sync, cx| match which {
            Local::Claude => sync.set_claude_model(model, cx),
            Local::Codex => {
                sync.set_codex_model((!model.is_empty()).then(|| model.to_string()), cx);
            }
        });
        cx.notify();
    }

    fn model_row(
        &self,
        which: Local,
        models: &[Model],
        theme: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let chosen = self.chosen_model(which, cx);
        let listed = models.iter().find(|model| model.id == chosen);
        let (name, about) = match listed {
            Some(model) => (model.name.clone(), model.about.clone()),
            None if chosen.is_empty() => (
                "Codex decides".to_string(),
                "The model you use in OpenAI Codex, or its default.".to_string(),
            ),
            None => (
                chosen.clone(),
                format!("{which} doesn't list this one. It may not answer."),
            ),
        };
        let button = button(
            "local-model",
            Some(IconName::ChevronDown),
            name,
            ButtonKind::Secondary,
            true,
            theme,
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|screen, event: &MouseDownEvent, _, cx| {
                if screen.models.closed_at.take() != Some(event.position) {
                    screen.models.open = !screen.models.open;
                    cx.notify();
                }
            }),
        );
        let list = self.models.open.then(|| {
            let item = |id: String, name: String| {
                let tick = if id == chosen { "✓" } else { "" };
                let key = gpui::SharedString::from(format!("model-{id}"));
                menu_item(key, name, tick, false, theme).on_click(
                    cx.listener(move |screen, _, _, cx| screen.choose_model(which, &id, cx)),
                )
            };
            let own = (which == Local::Codex).then(|| {
                div()
                    .child(item(String::new(), "Codex decides".into()))
                    .child(menu_rule(theme))
            });
            let list = menu(theme)
                .id("model-menu")
                .occlude()
                .max_h(px(320.))
                .overflow_y_scroll()
                .on_mouse_down_out(cx.listener(|screen, event: &MouseDownEvent, _, cx| {
                    screen.models = ModelMenu {
                        open: false,
                        closed_at: Some(event.position),
                    };
                    cx.notify();
                }))
                .children(own)
                .children(
                    models
                        .iter()
                        .map(|model| item(model.id.clone(), model.name.clone())),
                );
            div().absolute().top(px(34.)).left_0().child(
                deferred(anchored().snap_to_window_with_margin(px(8.)).child(list))
                    .with_priority(1),
            )
        });
        inset_row(theme)
            .child(row_label(theme, "Model", Some(&about)))
            .child(div().flex_none().relative().child(button).children(list))
            .into_any_element()
    }

    fn local_rows(
        &self,
        which: Local,
        enabled: bool,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = vec![Self::local_state(which, theme, cx)];
        let status = crate::local_ai::get(which, cx).and_then(|ai| ai.read(cx).status.clone());
        if let Some(Ok(Status::Ready { models, .. })) = status {
            rows.push(self.model_row(which, &models, theme, cx));
        }
        let used = format!(
            "What you send goes to {} through {which} on this computer, and counts toward your {} \
             plan's limits.",
            which.maker(),
            which.account(),
        );
        rows.push(
            inset_row(theme)
                .child(row_label(theme, "What's used", Some(&used)))
                .into_any_element(),
        );
        let mut out = vec![
            group_head(theme, which.name()).into_any_element(),
            inset_group(theme, rows).into_any_element(),
        ];
        if enabled && !crate::local_ai::ready(which, cx) {
            out.push(Self::not_ready(
                format!("AI is on, but {which} isn't ready yet: see above."),
                theme,
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local_ai::{self, signed_in};
    use gpui::TestAppContext;
    use memoire_core::config::AppConfig;

    #[gpui::test]
    fn the_pane_draws_whoever_answers(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Store::default());
            theme::refresh(cx);
            crate::toast::init(cx);
        });
        for (provider, which) in [
            (AiProvider::Claude, Local::Claude),
            (AiProvider::Codex, Local::Codex),
        ] {
            let states = [
                (LocalAi::unknown(which), false),
                (LocalAi::waiting(which), false),
                (LocalAi::found(which, Status::Missing), false),
                (LocalAi::found(which, Status::Old), false),
                (LocalAi::found(which, Status::SignedOut), false),
                (LocalAi::found(which, signed_in(Some("max"))), true),
            ];
            for (state, ready) in states {
                let known = state.status.is_some();
                cx.update(|cx| {
                    let mut config = AppConfig::in_dir(std::path::Path::new("/none"));
                    config.ai_provider = Some(provider);
                    crate::sync::pretend(config, cx);
                    local_ai::pretend(state, cx);
                });
                let (screen, cx) = cx.add_window_view(|_, cx| {
                    let mut screen = SettingsScreen::new(None, None, WeakEntity::new_invalid(), cx);
                    screen.pane = Pane::Ai;
                    screen.models.open = true;
                    screen
                });
                cx.run_until_parked();
                screen.update(cx, |screen, cx| {
                    let theme = theme::theme(cx);
                    assert_eq!(screen.ai_pane(&theme, cx).len(), 6);
                    let on = screen.local_rows(which, true, &theme, cx).len();
                    if known {
                        assert_eq!(on, if ready { 2 } else { 3 }, "it says when it can't run");
                    }
                });
            }
        }
    }

    #[gpui::test]
    fn codex_picks_its_own_model_until_told(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(Store::default());
            theme::refresh(cx);
            crate::toast::init(cx);
            crate::sync::pretend(AppConfig::in_dir(dir.path()), cx);
        });
        let (screen, cx) = cx.add_window_view(|_, cx| {
            SettingsScreen::new(None, None, WeakEntity::new_invalid(), cx)
        });
        screen.update(cx, |screen, cx| {
            assert_eq!(
                screen.chosen_model(Local::Claude, cx),
                claude::DEFAULT_MODEL
            );
            assert_eq!(screen.chosen_model(Local::Codex, cx), "");
        });
    }
}
