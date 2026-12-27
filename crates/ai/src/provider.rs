//! OpenRouter, the one provider for now: the key kept as a secret, the
//! switch and the model from `config.yaml`, and one-off requests that answer
//! in text or JSON. The companion's agents reach the same key and model
//! through [`Settings`].

use memoire_core::config::AppConfig;
use memoire_core::secret::Secret;
use serde::de::DeserializeOwned;
use serde_json::json;
use std::sync::LazyLock;
use std::time::Duration;

use crate::error::AiError;

const API_BASE: &str = "https://openrouter.ai/api/v1";

const MAX_ANSWER_TOKENS: u32 = 8_000;

pub const DEFAULT_MODEL: &str = "anthropic/claude-haiku-5.5";

static API_KEY: Secret = Secret::new("openrouter_api_key");

static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(120))
        .build()
        .unwrap_or_default()
});

pub fn load_key() -> Result<Option<String>, AiError> {
    Ok(API_KEY.load()?)
}

pub fn save_key(key: &str) -> Result<(), AiError> {
    Ok(API_KEY.save(key.trim())?)
}

pub fn clear_key() -> Result<(), AiError> {
    Ok(API_KEY.clear()?)
}

pub fn has_key() -> bool {
    API_KEY.is_saved()
}

#[derive(Clone)]
pub struct Settings {
    pub api_key: String,
    pub model: String,
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Settings")
            .field("api_key", &"<hidden>")
            .field("model", &self.model)
            .finish()
    }
}

impl Settings {
    pub fn from_config(config: Option<&AppConfig>) -> Result<Self, AiError> {
        let config = config.filter(|c| c.ai_enabled).ok_or(AiError::Disabled)?;
        let api_key = load_key()?.ok_or(AiError::MissingKey)?;
        let model = config
            .openrouter_model
            .clone()
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_MODEL.to_string());
        Ok(Self { api_key, model })
    }

    pub fn load() -> Result<Self, AiError> {
        let config = memoire_core::paths::config_path()
            .ok()
            .and_then(|path| AppConfig::load(&path).ok());
        Self::from_config(config.as_ref())
    }
}

pub async fn complete(settings: &Settings, system: &str, message: &str) -> Result<String, AiError> {
    let mut messages = Vec::with_capacity(2);
    if !system.is_empty() {
        messages.push(json!({ "role": "system", "content": system }));
    }
    messages.push(json!({ "role": "user", "content": message }));

    let res = CLIENT
        .post(format!("{API_BASE}/chat/completions"))
        .bearer_auth(&settings.api_key)
        .header("HTTP-Referer", "https://www.memoirewriter.app")
        .header("X-Title", "Memoire")
        .json(&json!({ "model": settings.model, "messages": messages, "max_tokens": MAX_ANSWER_TOKENS }))
        .send()
        .await?;
    if !res.status().is_success() {
        let status = res.status();
        let body = res.text().await.unwrap_or_default();
        return Err(AiError::Api(format!("{status}: {body}")));
    }
    let body: serde_json::Value = res.json().await?;
    body["choices"][0]["message"]["content"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| AiError::Api("the answer had no message".to_string()))
}

pub async fn complete_json<T: DeserializeOwned>(
    settings: &Settings,
    system: &str,
    message: &str,
) -> Result<T, AiError> {
    let reply = complete(settings, system, message).await?;
    parse_json_reply(&reply).ok_or(AiError::Unreadable)
}

pub fn parse_json_reply<T: DeserializeOwned>(raw: &str) -> Option<T> {
    let candidate = strip_code_fence(raw);
    if let Ok(value) = serde_json::from_str(candidate) {
        return Some(value);
    }
    let (start, end) = (candidate.find('{')?, candidate.rfind('}')?);
    (start < end)
        .then(|| serde_json::from_str(&candidate[start..=end]).ok())
        .flatten()
}

fn strip_code_fence(text: &str) -> &str {
    let trimmed = text.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        let rest = rest.strip_prefix("json").unwrap_or(rest);
        if let Some(end) = rest.rfind("```") {
            return rest[..end].trim();
        }
    }
    trimmed
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize, Debug, PartialEq)]
    struct Reply {
        ok: bool,
    }

    #[test]
    fn reads_plain_fenced_and_wrapped_json() {
        let want = Some(Reply { ok: true });
        assert_eq!(parse_json_reply::<Reply>(r#"{"ok":true}"#), want);
        assert_eq!(
            parse_json_reply::<Reply>("```json\n{\"ok\":true}\n```"),
            want
        );
        assert_eq!(
            parse_json_reply::<Reply>("Sure! {\"ok\":true} Hope that helps."),
            want
        );
        assert_eq!(parse_json_reply::<Reply>("no json here"), None);
    }

    #[test]
    fn settings_need_ai_on() {
        assert!(matches!(
            Settings::from_config(None),
            Err(AiError::Disabled)
        ));
    }
}
