//! The AI pane: turning the assistant on, the OpenRouter key and the model.
//! The key is kept by `memoire_core::secret`, never in `config.yaml`;
//! the switch and the model are saved there under the names 0.3 used. What it
//! has cost so far comes last (`usage.rs`).

use super::sync::field_box;
use super::*;
use crate::companion::KEYS_URL;
use memoire_ai::provider;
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
        let c = theme.colors();
        let config = sync.read(cx).config.clone();
        let enabled = config.as_ref().is_some_and(|c| c.ai_enabled);
        let saved_model = config.and_then(|c| c.openrouter_model).unwrap_or_default();
        let has_key = provider::has_key();
        let typed_key = !self.ai_key.read(cx).text().trim().is_empty();
        let typed_model = self.ai_model.read(cx).text().trim().to_string();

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
            group_head(theme, "OpenRouter").into_any_element(),
        ];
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
            out.push(
                div()
                    .mt(px(8.))
                    .meta(theme)
                    .text_color(c.muted_foreground)
                    .child("AI is on, but there's no key yet: add one above to use it.")
                    .into_any_element(),
            );
        }
        out.extend(self.usage_section(theme, cx));
        out
    }
}
