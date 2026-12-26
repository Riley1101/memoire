//! Runs the companion for the UI.
//!
//! The UI hands over an [`AgentRequest`] (a mode, what the writer said and a
//! snapshot of the writing) and gets back a channel of [`AgentEvent`]s: text
//! for the panel, notes and fixes for the page, ending with `Done` or `Error`.
//! Runs happen on the AI runtime ([`crate::runtime`]), so a long one never
//! holds up sync.
//!
//! The conversation is kept per writing and mode, so asking the story reader a
//! follow-up about the same chapter carries on where it left off. It's kept in
//! memory for now: a restart starts afresh.

use crate::agents;
use crate::context::WritingContext;
use crate::error::AiError;
use crate::event::AgentEvent;
use crate::index::Index;
use crate::mode::Mode;
use crate::provider::Settings;
use crate::runtime::runtime;
use crate::tools::ToolEnv;
use adk_rust::futures::StreamExt;
use adk_rust::prelude::*;
use adk_rust::session::{CreateRequest, SessionService};
use adk_rust::{EventTextDeltas, SessionId, UserId};
use futures_channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use std::collections::HashMap;
use std::sync::Mutex;

const APP_NAME: &str = "memoire";
const USER: &str = "writer";

#[derive(Clone)]
pub struct AssistantConfig {
    pub api_key: String,
    pub model: String,
    pub models: HashMap<Mode, String>,
}

impl std::fmt::Debug for AssistantConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AssistantConfig")
            .field("api_key", &"<hidden>")
            .field("model", &self.model)
            .field("models", &self.models)
            .finish()
    }
}

impl AssistantConfig {
    pub fn from_settings(settings: Settings) -> Self {
        Self {
            api_key: settings.api_key,
            model: settings.model,
            models: HashMap::new(),
        }
    }

    pub fn from_app() -> std::result::Result<Self, AiError> {
        Settings::load().map(Self::from_settings)
    }

    fn model_for(&self, mode: Mode) -> &str {
        self.models
            .get(&mode)
            .map_or(self.model.as_str(), String::as_str)
    }
}

#[derive(Debug, Clone)]
pub struct AgentRequest {
    pub mode: Mode,
    pub message: String,
    pub context: WritingContext,
}

pub struct Assistant {
    config: AssistantConfig,
    sessions: Arc<dyn SessionService>,
    session_ids: Arc<Mutex<HashMap<(String, Mode), String>>>,
    index: Option<Arc<Index>>,
}

impl Assistant {
    pub fn new(config: AssistantConfig) -> Self {
        Self {
            config,
            sessions: Arc::new(InMemorySessionService::new()),
            session_ids: Arc::default(),
            index: None,
        }
    }

    pub fn with_index(mut self, index: Arc<Index>) -> Self {
        self.index = Some(index);
        self
    }

    pub fn run(&self, request: AgentRequest) -> UnboundedReceiver<AgentEvent> {
        let (tx, rx) = mpsc::unbounded();
        let job = Job {
            config: self.config.clone(),
            sessions: self.sessions.clone(),
            session_ids: self.session_ids.clone(),
            index: self.index.clone(),
            request,
            tx: tx.clone(),
        };
        runtime().spawn(async move {
            let last = match job.run().await {
                Ok(()) => AgentEvent::Done,
                Err(e) => AgentEvent::Error {
                    message: e.to_string(),
                },
            };
            let _ = tx.unbounded_send(last);
        });
        rx
    }

    pub fn forget(&self, writing_id: &str, mode: Mode) {
        self.session_ids
            .lock()
            .expect("session ids poisoned")
            .remove(&(writing_id.to_string(), mode));
    }
}

struct Job {
    config: AssistantConfig,
    sessions: Arc<dyn SessionService>,
    session_ids: Arc<Mutex<HashMap<(String, Mode), String>>>,
    index: Option<Arc<Index>>,
    request: AgentRequest,
    tx: UnboundedSender<AgentEvent>,
}

impl Job {
    async fn run(self) -> Result<()> {
        let AgentRequest {
            mode,
            message,
            context,
        } = self.request;
        let writing_id = context.writing_id.clone();

        let model: Arc<dyn Llm> = Arc::new(OpenRouterClient::new(
            OpenRouterConfig::new(&self.config.api_key, self.config.model_for(mode))
                .with_http_referer("https://www.memoirewriter.app")
                .with_title("Memoire"),
        )?);
        let env = ToolEnv {
            events: self.tx.clone(),
            context: Arc::new(context),
            index: self.index,
            settings: Settings {
                api_key: self.config.api_key.clone(),
                model: self.config.model_for(mode).to_string(),
            },
        };
        let agent = agents::build(mode, model, env)?;

        let session_id = session_for(&self.sessions, &self.session_ids, writing_id, mode).await?;
        let runner = Runner::builder()
            .app_name(APP_NAME)
            .agent(agent)
            .session_service(self.sessions.clone())
            .build()?;

        let mut stream = runner
            .run(
                UserId::new(USER)?,
                session_id,
                Content::new("user").with_text(message),
            )
            .await?;
        let mut deltas = EventTextDeltas::default();
        while let Some(event) = stream.next().await {
            let event = event?;
            if event.author == "user" {
                continue;
            }
            let event = deltas.push(&event);
            let Some(content) = &event.llm_response.content else {
                continue;
            };
            for text in content.parts.iter().filter_map(|p| p.text()) {
                if !text.is_empty() {
                    let _ = self.tx.unbounded_send(AgentEvent::Text {
                        author: event.author.clone(),
                        delta: text.to_string(),
                    });
                }
            }
        }
        Ok(())
    }
}

async fn session_for(
    sessions: &Arc<dyn SessionService>,
    ids: &Mutex<HashMap<(String, Mode), String>>,
    writing_id: String,
    mode: Mode,
) -> Result<SessionId> {
    let key = (writing_id, mode);
    let known = ids.lock().expect("session ids poisoned").get(&key).cloned();
    if let Some(id) = known {
        return Ok(SessionId::new(id)?);
    }
    let id = SessionId::generate();
    sessions
        .create(CreateRequest {
            app_name: APP_NAME.into(),
            user_id: USER.into(),
            session_id: Some(id.to_string()),
            state: HashMap::new(),
        })
        .await?;
    ids.lock()
        .expect("session ids poisoned")
        .insert(key, id.to_string());
    Ok(id)
}
