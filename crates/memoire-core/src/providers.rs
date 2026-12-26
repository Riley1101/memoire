//! OpenRouter: the one provider the assistant's requests go to.

use crate::error::ProviderError;
use crate::secret::Secret;
use serde_json::json;

const OPENROUTER_API_BASE: &str = "https://openrouter.ai/api/v1";

pub const DEFAULT_OPENROUTER_MODEL: &str = "meta-llama/llama-3.1-8b-instruct:free";

static API_KEY: Secret = Secret::new("openrouter_api_key");

pub fn load_api_key() -> Result<Option<String>, ProviderError> {
    Ok(API_KEY.load()?)
}

pub fn save_api_key(key: &str) -> Result<(), ProviderError> {
    Ok(API_KEY.save(key.trim())?)
}

pub fn clear_api_key() -> Result<(), ProviderError> {
    Ok(API_KEY.clear()?)
}

pub async fn chat_completion(
    api_key: &str,
    model: &str,
    system_prompt: &str,
    message: &str,
) -> Result<String, ProviderError> {
    let mut messages = Vec::with_capacity(2);
    if !system_prompt.is_empty() {
        messages.push(json!({ "role": "system", "content": system_prompt }));
    }
    messages.push(json!({ "role": "user", "content": message }));

    let res = reqwest::Client::new()
        .post(format!("{OPENROUTER_API_BASE}/chat/completions"))
        .bearer_auth(api_key)
        .json(&json!({ "model": model, "messages": messages }))
        .send()
        .await?;
    if !res.status().is_success() {
        let status = res.status();
        let body = res.text().await.unwrap_or_default();
        return Err(ProviderError::Api(format!("{status}: {body}")));
    }

    let body: serde_json::Value = res.json().await?;
    body["choices"][0]["message"]["content"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| ProviderError::Api("Response missing message content".to_string()))
}
