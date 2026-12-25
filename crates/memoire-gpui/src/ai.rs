//! The assistant's one-off requests: a system prompt and one message to the
//! chosen OpenRouter model, the reply as text.
//!
//! A browser build has no AI: the key is kept in the desktop's keychain.

pub use imp::{available, complete};

#[cfg(feature = "desktop")]
mod imp {
    use gpui::App;
    use memoire_core::error::ProviderError;
    use memoire_core::providers;

    use crate::sync;

    pub fn available(cx: &App) -> bool {
        let enabled = sync::sync(cx)
            .and_then(|sync| sync.read(cx).config.as_ref().map(|c| c.ai_enabled))
            .unwrap_or(false);
        enabled && matches!(providers::load_api_key(), Ok(Some(_)))
    }

    pub async fn complete(system: &'static str, message: String) -> Result<String, String> {
        sync::on_runtime(async move {
            let config = sync::load_config().filter(|config| config.ai_enabled);
            let config = config.ok_or(ProviderError::Disabled)?;
            let model = config
                .openrouter_model
                .as_deref()
                .unwrap_or(providers::DEFAULT_OPENROUTER_MODEL);
            let key = providers::load_api_key()?.ok_or(ProviderError::MissingApiKey)?;
            providers::chat_completion(&key, model, system, &message).await
        })
        .await
    }
}

#[cfg(not(feature = "desktop"))]
mod imp {
    use gpui::App;

    pub fn available(_: &App) -> bool {
        false
    }

    pub async fn complete(_: &'static str, _: String) -> Result<String, String> {
        Err("AI needs the desktop app.".to_string())
    }
}
