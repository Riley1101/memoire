//! Runs the companion for the UI.
//!
//! The UI hands over an [`AgentRequest`] (a mode, what the writer said and a
//! snapshot of the writing) and gets back a [`Run`] of [`AgentEvent`]s: text
//! for the panel, notes and fixes for the page, ending with `Done` or `Error`.
//! Runs happen on the AI runtime ([`crate::runtime`]), so a long one never
//! holds up sync. Dropping a run stops it.
//!
//! The conversation is kept per writing and mode, so asking the story reader a
//! follow-up about the same chapter carries on where it left off. It's kept in
//! memory for now: a restart starts afresh. A run that fails or is stopped
//! part-way forgets its conversation, since it may end in a tool call nothing
//! answered, which a provider would refuse next time.
//!
//! A reader that can recall has the library index brought up to date first.

use crate::agents;
use crate::context::WritingContext;
use crate::error::AiError;
use crate::event::{AgentEvent, Problem};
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
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

const APP_NAME: &str = "memoire";
const USER: &str = "writer";

type SessionKey = (String, Mode);

#[derive(Debug, Clone)]
pub struct AgentRequest {
    pub mode: Mode,
    pub message: String,
    pub context: WritingContext,
}

#[derive(Default)]
struct SessionIds(Mutex<HashMap<SessionKey, String>>);

impl SessionIds {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<SessionKey, String>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct Library {
    dir: PathBuf,
    index_path: PathBuf,
    index: Mutex<Option<Arc<Index>>>,
}

impl Library {
    fn synced(&self) -> std::result::Result<Arc<Index>, AiError> {
        let mut slot = self.index.lock().unwrap_or_else(PoisonError::into_inner);
        let index = match &*slot {
            Some(index) => index.clone(),
            None => slot
                .insert(Arc::new(Index::open(&self.index_path)?))
                .clone(),
        };
        index.sync_dir(&self.dir)?;
        Ok(index)
    }
}

pub struct Assistant {
    sessions: Arc<dyn SessionService>,
    session_ids: Arc<SessionIds>,
    library: Option<Arc<Library>>,
}

impl Default for Assistant {
    fn default() -> Self {
        Self {
            sessions: Arc::new(InMemorySessionService::new()),
            session_ids: Arc::default(),
            library: None,
        }
    }
}

impl Assistant {
    pub fn with_library(mut self, dir: PathBuf, index_path: PathBuf) -> Self {
        self.library = Some(Arc::new(Library {
            dir,
            index_path,
            index: Mutex::default(),
        }));
        self
    }

    pub fn run(&self, settings: Settings, request: AgentRequest) -> Run {
        let model = OpenRouterClient::new(
            OpenRouterConfig::new(&settings.api_key, &settings.model)
                .with_http_referer("https://www.memoirewriter.app")
                .with_title("Memoire"),
        );
        self.start(
            model.map(|model| Arc::new(model) as Arc<dyn Llm>),
            settings,
            request,
        )
    }

    fn start(&self, model: Result<Arc<dyn Llm>>, settings: Settings, request: AgentRequest) -> Run {
        let (tx, events) = mpsc::unbounded();
        let key = (request.context.writing_id.clone(), request.mode);
        let job = Job {
            settings,
            sessions: self.sessions.clone(),
            session_ids: self.session_ids.clone(),
            library: self.library.clone(),
            request,
            tx: tx.clone(),
        };
        let task = runtime().spawn(async move {
            let result = match model {
                Ok(model) => job.run(model).await,
                Err(error) => Err(error),
            };
            let last = match result {
                Ok(()) => AgentEvent::Done,
                Err(error) => AgentEvent::Error {
                    problem: problem(&error),
                    message: error.to_string(),
                },
            };
            let _ = tx.unbounded_send(last);
        });
        Run {
            events,
            task: task.abort_handle(),
            session_ids: self.session_ids.clone(),
            key,
            finished: false,
        }
    }

    pub fn forget(&self, writing_id: &str) {
        self.session_ids
            .lock()
            .retain(|(id, _), _| id != writing_id);
    }

    pub fn forget_mode(&self, writing_id: &str, mode: Mode) {
        self.session_ids
            .lock()
            .remove(&(writing_id.to_string(), mode));
    }
}

pub struct Run {
    events: UnboundedReceiver<AgentEvent>,
    task: tokio::task::AbortHandle,
    session_ids: Arc<SessionIds>,
    key: SessionKey,
    finished: bool,
}

impl Run {
    pub async fn next(&mut self) -> Option<AgentEvent> {
        let event = self.events.next().await;
        self.finished |= matches!(event, Some(AgentEvent::Done));
        event
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        if !self.finished {
            self.task.abort();
            self.session_ids.lock().remove(&self.key);
        }
    }
}

struct Job {
    settings: Settings,
    sessions: Arc<dyn SessionService>,
    session_ids: Arc<SessionIds>,
    library: Option<Arc<Library>>,
    request: AgentRequest,
    tx: UnboundedSender<AgentEvent>,
}

impl Job {
    async fn run(self, model: Arc<dyn Llm>) -> Result<()> {
        let AgentRequest {
            mode,
            message,
            context,
        } = self.request;
        let writing_id = context.writing_id.clone();
        let index = match self.library.filter(|_| agents::toolbox(mode).recall) {
            Some(library) => synced(library).await,
            None => None,
        };
        let env = ToolEnv {
            events: self.tx.clone(),
            context: Arc::new(context),
            index,
            settings: self.settings,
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

fn problem(error: &AdkError) -> Problem {
    match error.details.upstream_status_code {
        Some(402) => Problem::Credit,
        Some(401) => Problem::Key,
        Some(408 | 429 | 500..=599) => Problem::Busy,
        Some(_) => Problem::Other,
        None if error.code == "model.openrouter.request_failed" => Problem::Offline,
        None => Problem::Other,
    }
}

async fn synced(library: Arc<Library>) -> Option<Arc<Index>> {
    match tokio::task::spawn_blocking(move || library.synced()).await {
        Ok(Ok(index)) => Some(index),
        Ok(Err(error)) => {
            eprintln!("The companion can't search the library: {error}");
            None
        }
        Err(error) => {
            eprintln!("The companion can't search the library: {error}");
            None
        }
    }
}

async fn session_for(
    sessions: &Arc<dyn SessionService>,
    ids: &SessionIds,
    writing_id: String,
    mode: Mode,
) -> Result<SessionId> {
    let key = (writing_id, mode);
    let known = ids.lock().get(&key).cloned();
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
    ids.lock().insert(key, id.to_string());
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::FixKind;
    use adk_rust::model::{ScriptedLlm, ScriptedResponse};
    use futures_executor::block_on;
    use serde_json::json;

    fn settings() -> Settings {
        Settings {
            api_key: "test".into(),
            model: "scripted".into(),
        }
    }

    fn request(mode: Mode, message: &str) -> AgentRequest {
        AgentRequest {
            mode,
            message: message.into(),
            context: WritingContext {
                writing_id: "One.md".into(),
                title: "One".into(),
                window: "Their was a map. Nobody read it.".into(),
                ..Default::default()
            },
        }
    }

    fn collect(mut run: Run) -> Vec<AgentEvent> {
        block_on(async {
            let mut events = Vec::new();
            while let Some(event) = run.next().await {
                events.push(event);
            }
            events
        })
    }

    fn fix(original: &str, replacement: &str) -> ScriptedResponse {
        ScriptedResponse::function_call(
            "propose_fix",
            json!({
                "original": original,
                "replacement": replacement,
                "kind": "spelling",
                "reason": "test"
            }),
        )
    }

    #[test]
    fn a_fix_reaches_the_ui_then_the_reply() {
        let model = Arc::new(ScriptedLlm::new(
            "scripted",
            vec![
                fix("Their was", "There was"),
                ScriptedResponse::text("One slip."),
            ],
        ));
        let assistant = Assistant::default();
        let events = collect(assistant.start(
            Ok(model),
            settings(),
            request(Mode::Proofread, "Proofread this."),
        ));
        assert!(
            matches!(&events[0], AgentEvent::Fix(f) if f.replacement == "There was" && f.kind == FixKind::Spelling),
            "{events:?}"
        );
        assert!(matches!(&events[1], AgentEvent::Text { delta, .. } if delta == "One slip."));
        assert_eq!(events.last(), Some(&AgentEvent::Done));
    }

    #[test]
    fn a_rewrite_is_turned_back() {
        let model = Arc::new(ScriptedLlm::new(
            "scripted",
            vec![
                fix("Nobody read it.", "It lay ignored for a century."),
                ScriptedResponse::text("Done."),
            ],
        ));
        let events = collect(Assistant::default().start(
            Ok(model),
            settings(),
            request(Mode::Proofread, "Proofread this."),
        ));
        assert!(!events.iter().any(|e| matches!(e, AgentEvent::Fix(_))));
    }

    #[test]
    fn a_follow_up_remembers_and_forget_does_not() {
        let model = Arc::new(ScriptedLlm::new(
            "scripted",
            vec![
                ScriptedResponse::text("First."),
                ScriptedResponse::text("Second."),
                ScriptedResponse::text("Third."),
            ],
        ));
        let assistant = Assistant::default();
        let ask = |message: &str| {
            collect(assistant.start(Ok(model.clone()), settings(), request(Mode::Chat, message)));
        };
        ask("alpha");
        assistant.forget_mode("One.md", Mode::Story);
        ask("beta");
        assistant.forget_mode("One.md", Mode::Chat);
        ask("gamma");
        let seen: Vec<String> = model
            .requests()
            .iter()
            .map(|r| format!("{:?}", r.contents))
            .collect();
        assert!(seen[1].contains("alpha") && seen[1].contains("First."));
        assert!(!seen[2].contains("alpha"));
    }

    #[test]
    fn recall_searches_the_library() {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path().join("library");
        std::fs::create_dir(&library).unwrap();
        std::fs::write(library.join("Two.md"), "The lighthouse went dark.").unwrap();
        let model = Arc::new(ScriptedLlm::new(
            "scripted",
            vec![
                ScriptedResponse::function_call("recall", json!({ "query": "lighthouse" })),
                ScriptedResponse::text("In Two."),
            ],
        ));
        let assistant = Assistant::default().with_library(library, dir.path().join("ai.db"));
        let events = collect(assistant.start(
            Ok(model),
            settings(),
            request(Mode::Chat, "Where is the lighthouse?"),
        ));
        assert!(
            events.iter().any(|e| matches!(
                e,
                AgentEvent::Recall { passages, .. } if passages[0].writing == "Two.md"
            )),
            "{events:?}"
        );
    }

    #[test]
    fn a_failure_is_named_by_its_status() {
        let failed = |status| problem(&AdkError::model("no").with_upstream_status(status));
        assert_eq!(failed(402), Problem::Credit);
        assert_eq!(failed(401), Problem::Key);
        assert_eq!(failed(429), Problem::Busy);
        assert_eq!(failed(404), Problem::Other);
        let mut unsent = AdkError::model("no");
        unsent.code = "model.openrouter.request_failed";
        assert_eq!(problem(&unsent), Problem::Offline);
    }

    #[test]
    fn a_failed_run_says_so_and_starts_afresh() {
        let model = Arc::new(ScriptedLlm::new(
            "scripted",
            vec![ScriptedResponse::error(AdkError::model("rate limited"))],
        ));
        let assistant = Assistant::default();
        let events = collect(assistant.start(Ok(model), settings(), request(Mode::Chat, "Hi")));
        assert!(
            matches!(events.last(), Some(AgentEvent::Error { message, .. }) if message.contains("rate limited"))
        );
        assert!(assistant.session_ids.lock().is_empty());
    }
}
