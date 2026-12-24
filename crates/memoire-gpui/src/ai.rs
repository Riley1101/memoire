//! The assistant's one-off requests (`workers::complete_once`): a system
//! prompt and one message to the chosen OpenRouter model, the reply as text.
//! They run on the sync runtime, as every network call does.

//!
//! A browser build has no AI: the key is kept in the desktop's keychain.

#[cfg(feature = "desktop")]
use memoire_core::providers;
#[cfg(feature = "desktop")]
use std::sync::OnceLock;

/// AI is on (in the app's config) and there's a key to call it with. Read
/// once a run: screens ask as they draw, and the keyring is slow to ask.
/// Nothing here turns AI on or off yet, so it can't change while running.
#[cfg(feature = "desktop")]
pub fn available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        crate::sync::load_config().is_some_and(|config| config.ai_enabled)
            && providers::load_api_key().ok().flatten().is_some()
    })
}

/// The model's reply to `message`, as `system` asks it to answer.
#[cfg(feature = "desktop")]
pub async fn complete(system: &'static str, message: String) -> Result<String, String> {
    crate::sync::on_runtime(async move {
        let config = crate::sync::load_config();
        if !config.as_ref().is_some_and(|c| c.ai_enabled) {
            return Err("AI is turned off.".to_string());
        }
        let model = config
            .and_then(|c| c.openrouter_model)
            .unwrap_or_else(|| providers::DEFAULT_OPENROUTER_MODEL.to_string());
        let key = providers::load_api_key()
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "No OpenRouter API key is set.".to_string())?;
        providers::chat_completion(&key, &model, system, &message)
            .await
            .map_err(|e| e.to_string())
    })
    .await
}

#[cfg(not(feature = "desktop"))]
pub fn available() -> bool {
    false
}

#[cfg(not(feature = "desktop"))]
pub async fn complete(_: &'static str, _: String) -> Result<String, String> {
    Err("AI needs the desktop app.".to_string())
}
