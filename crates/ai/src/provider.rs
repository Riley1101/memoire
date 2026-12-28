//! Which AI answers, and with which model: OpenRouter with a key kept as a
//! secret, or a program the writer already has ([`crate::local`]), as chosen in
//! `config.yaml`. An empty model leaves the choice to OpenAI Codex. One-off
//! requests that answer in text or JSON go through here; the companion reads
//! the same [`Settings`].

use memoire_core::config::{AiProvider, AppConfig};
use memoire_core::secret::Secret;
use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use serde_json::json;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::Duration;

use crate::error::AiError;
use crate::local::Local;
use crate::usage::{Meter, from_answer};
use crate::{claude, codex_cli};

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
pub enum Engine {
    OpenRouter { api_key: String },
    Claude { program: PathBuf },
    Codex { program: PathBuf },
}

#[derive(Clone)]
pub struct Settings {
    pub engine: Engine,
    pub model: String,
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let engine = match &self.engine {
            Engine::OpenRouter { .. } => "OpenRouter, key hidden".to_string(),
            Engine::Claude { program } => format!("Claude Code, {}", program.display()),
            Engine::Codex { program } => format!("OpenAI Codex, {}", program.display()),
        };
        f.debug_struct("Settings")
            .field("engine", &engine)
            .field("model", &self.model)
            .finish()
    }
}

impl Settings {
    pub fn open_router(api_key: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            engine: Engine::OpenRouter {
                api_key: api_key.into(),
            },
            model: model.into(),
        }
    }

    pub fn claude(program: PathBuf, model: impl Into<String>) -> Self {
        Self {
            engine: Engine::Claude { program },
            model: model.into(),
        }
    }

    pub fn codex(program: PathBuf, model: impl Into<String>) -> Self {
        Self {
            engine: Engine::Codex { program },
            model: model.into(),
        }
    }

    pub fn from_config(config: Option<&AppConfig>) -> Result<Self, AiError> {
        let config = config.filter(|c| c.ai_enabled).ok_or(AiError::Disabled)?;
        let model = |chosen: &Option<String>, default: &str| {
            let chosen = chosen.clone().filter(|m| !m.trim().is_empty());
            chosen.unwrap_or_else(|| default.to_string())
        };
        let program = |local: Local| local.program().ok_or(AiError::Missing(local));
        match config.ai_provider.unwrap_or_default() {
            AiProvider::OpenRouter => {
                let api_key = load_key()?.ok_or(AiError::MissingKey)?;
                let model = model(&config.openrouter_model, DEFAULT_MODEL);
                Ok(Self::open_router(api_key, model))
            }
            AiProvider::Claude => {
                let model = model(&config.claude_model, claude::DEFAULT_MODEL);
                Ok(Self::claude(program(Local::Claude)?, model))
            }
            AiProvider::Codex => {
                let model = model(&config.codex_model, "");
                Ok(Self::codex(program(Local::Codex)?, model))
            }
        }
    }

    pub fn load() -> Result<Self, AiError> {
        let config = memoire_core::paths::config_path()
            .ok()
            .and_then(|path| AppConfig::load(&path).ok());
        Self::from_config(config.as_ref())
    }
}

pub async fn complete(
    settings: &Settings,
    meter: &Meter,
    system: &str,
    message: &str,
) -> Result<String, AiError> {
    match &settings.engine {
        Engine::OpenRouter { api_key } => {
            let model = &settings.model;
            complete_at(API_BASE, api_key, model, meter, system, message).await
        }
        Engine::Claude { program } => {
            claude::ask(program, &settings.model, meter, system, message).await
        }
        Engine::Codex { program } => {
            codex_cli::ask(program, &settings.model, meter, system, message).await
        }
    }
}

async fn complete_at(
    base: &str,
    api_key: &str,
    model: &str,
    meter: &Meter,
    system: &str,
    message: &str,
) -> Result<String, AiError> {
    let mut messages = Vec::with_capacity(2);
    if !system.is_empty() {
        messages.push(json!({ "role": "system", "content": system }));
    }
    messages.push(json!({ "role": "user", "content": message }));

    let mut call = meter.call(model);
    let sent = CLIENT
        .post(format!("{base}/chat/completions"))
        .bearer_auth(api_key)
        .header("HTTP-Referer", "https://www.memoirewriter.app")
        .header("X-Title", "Memoire")
        .json(&json!({ "model": model, "messages": messages, "max_tokens": MAX_ANSWER_TOKENS }))
        .send()
        .await;
    let res = sent.inspect_err(|error| {
        if error.is_connect() {
            call.not_billed();
        }
    })?;
    if !res.status().is_success() {
        call.not_billed();
        let status = res.status();
        let body = res.text().await.unwrap_or_default();
        return Err(refusal(status, &body));
    }
    let body: serde_json::Value = res.json().await?;
    call.report(from_answer(&body["usage"]));
    body["choices"][0]["message"]["content"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| AiError::Api("OpenRouter sent an empty answer. Try again.".to_string()))
}

fn refusal(status: StatusCode, body: &str) -> AiError {
    AiError::Api(match status.as_u16() {
        401 => "OpenRouter didn't take your key. Paste a new one in AI settings.".to_string(),
        402 => "Your OpenRouter credit has run out. Add some, then try again.".to_string(),
        408 | 429 | 500..=599 => "OpenRouter is busy. Try again in a moment.".to_string(),
        _ => {
            let said: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
            let why = said["error"]["message"].as_str().map(str::trim);
            match why.filter(|why| !why.is_empty()) {
                Some(why) => format!("OpenRouter said no: {why}"),
                None => format!("OpenRouter said no ({status})."),
            }
        }
    })
}

pub async fn complete_json<T: DeserializeOwned>(
    settings: &Settings,
    meter: &Meter,
    system: &str,
    message: &str,
) -> Result<T, AiError> {
    let reply = complete(settings, meter, system, message).await?;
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

    fn answers(body: &'static str) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let _ = socket.read(&mut [0; 65_536]);
            let head = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nconnection: close";
            let _ = write!(
                socket,
                "{head}\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            );
        });
        url
    }

    #[test]
    fn an_answer_is_paid_for_even_when_it_cannot_be_read() {
        let url = answers(r#"{"choices":[],"usage":{"prompt_tokens":7,"cost":0.5}}"#);
        let meter = Meter::new(crate::usage::Job::Draft, None);
        let sent = complete_at(&url, "test", "m", &meter, "", "Hi");
        let answer = crate::runtime::runtime().block_on(sent);
        assert!(matches!(answer, Err(AiError::Api(_))), "{answer:?}");
        assert_eq!((meter.total().input, meter.total().cost), (7, 0.5));
    }

    #[test]
    fn a_refusal_is_told_in_plain_words() {
        let said = |status, body| refusal(StatusCode::from_u16(status).unwrap(), body).to_string();
        assert!(said(402, "{\"error\":{\"code\":402}}").contains("credit has run out"));
        assert!(said(503, "<html>").contains("busy"));
        assert_eq!(
            said(400, r#"{"error":{"message":"No such model"}}"#),
            "OpenRouter said no: No such model"
        );
        assert_eq!(said(404, "<html>"), "OpenRouter said no (404 Not Found).");
    }

    #[test]
    fn settings_need_ai_on() {
        assert!(matches!(
            Settings::from_config(None),
            Err(AiError::Disabled)
        ));
    }
}
