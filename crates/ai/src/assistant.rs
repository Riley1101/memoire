//! Runs the companion for the UI.
//!
//! The UI hands over an [`AgentRequest`] (a mode, what the writer said and a
//! snapshot of the writing) and gets back a [`Run`] of [`AgentEvent`]s: text
//! for the panel, notes and fixes for the page, ending with `Done` or `Error`.
//! Runs happen on the AI runtime ([`crate::runtime`]), so a long one never
//! holds up sync. Dropping a run stops it and closes its connection.
//!
//! A run always ends: with `Done`, or with an `Error` if it fails, crashes or
//! hears nothing from the model for `QUIET`. OpenRouter keeps a stalled
//! connection alive with comments, so a socket timeout alone isn't enough. One
//! that uses up its turns still ends with `Done`: what it found is on the page.
//!
//! The conversation is kept per writing and mode, so asking the story reader a
//! follow-up about the same chapter carries on where it left off. It's kept in
//! memory for now: a restart starts afresh. A run that fails or is stopped
//! part-way forgets its conversation, since it may end in a tool call nothing
//! answered, which a provider would refuse next time. When a writing is renamed
//! its conversation goes along, so a new writing with the old name starts clean.
//!
//! What a run used is sent once, just before it ends ([`crate::usage`]). Where
//! that is kept is opened when a run starts, not before.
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
use crate::usage::{self, Meter, Metered, UsageStore};
use adk_rust::futures::StreamExt;
use adk_rust::model::HttpTimeouts;
use adk_rust::prelude::*;
use adk_rust::session::{CreateRequest, DeleteRequest, SessionService};
use adk_rust::{EventTextDeltas, SessionId, UserId};
use futures_channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

const APP_NAME: &str = "memoire";
const CONNECT: Duration = Duration::from_secs(15);
const IDLE: Duration = Duration::from_secs(60);
const QUIET: Duration = Duration::from_secs(150);
const INDEXING: Duration = Duration::from_secs(20);
const WENT_QUIET: &str = "memoire.went_quiet";
const USER: &str = "writer";

type OpenUsage = Box<dyn Fn() -> Option<Arc<UsageStore>> + Send + Sync>;
type SessionKey = (String, Mode);

#[derive(Debug, Clone)]
pub struct AgentRequest {
    pub mode: Mode,
    pub message: String,
    pub context: WritingContext,
}

struct Sessions {
    service: Arc<dyn SessionService>,
    ids: Mutex<HashMap<SessionKey, String>>,
}

impl Default for Sessions {
    fn default() -> Self {
        Self {
            service: Arc::new(InMemorySessionService::new()),
            ids: Mutex::default(),
        }
    }
}

impl Sessions {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<SessionKey, String>> {
        self.ids.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn claim(&self, key: SessionKey) -> Session {
        let mut ids = self.lock();
        let known = ids.get(&key).cloned();
        let new = known.is_none();
        let id = known.unwrap_or_else(|| SessionId::generate().to_string());
        ids.insert(key, id.clone());
        Session { id, new }
    }

    fn rename(&self, from: &str, to: &str) {
        let mut ids = self.lock();
        for mode in Mode::ALL {
            if let Some(id) = ids.remove(&(from.to_string(), mode)) {
                ids.insert((to.to_string(), mode), id);
            }
        }
    }

    fn forget(&self, gone: impl Fn(&SessionKey, &str) -> bool) {
        let mut forgotten = Vec::new();
        self.lock().retain(|key, id| {
            let gone = gone(key, id);
            if gone {
                forgotten.push(id.clone());
            }
            !gone
        });
        for session_id in forgotten {
            let service = self.service.clone();
            runtime().spawn(async move {
                let request = DeleteRequest {
                    app_name: APP_NAME.into(),
                    user_id: USER.into(),
                    session_id,
                };
                let _ = service.delete(request).await;
            });
        }
    }
}

#[derive(Clone)]
struct Session {
    id: String,
    new: bool,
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
    sessions: Arc<Sessions>,
    library: Option<Arc<Library>>,
    usage: OpenUsage,
    quiet: Duration,
}

impl Default for Assistant {
    fn default() -> Self {
        Self {
            sessions: Arc::default(),
            library: None,
            usage: Box::new(|| None),
            quiet: QUIET,
        }
    }
}

fn open_router(settings: &Settings, base_url: Option<&str>) -> Result<Arc<dyn Llm>> {
    let mut config = OpenRouterConfig::new(&settings.api_key, &settings.model)
        .with_http_referer("https://www.memoirewriter.app")
        .with_title("Memoire");
    if let Some(url) = base_url {
        config = config.with_base_url(url);
    }
    let client = OpenRouterClient::new(config)?.with_timeouts(HttpTimeouts::new(CONNECT, IDLE))?;
    Ok(Arc::new(client))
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

    pub fn with_usage(
        mut self,
        open: impl Fn() -> Option<Arc<UsageStore>> + Send + Sync + 'static,
    ) -> Self {
        self.usage = Box::new(open);
        self
    }

    pub fn run(&self, settings: Settings, request: AgentRequest) -> Run {
        self.start(open_router(&settings, None), settings, request)
    }

    fn start(&self, model: Result<Arc<dyn Llm>>, settings: Settings, request: AgentRequest) -> Run {
        let (tx, events) = mpsc::unbounded();
        let session = self
            .sessions
            .claim((request.context.writing_id.clone(), request.mode));
        let session_id = session.id.clone();
        let meter = Meter::new(usage::Job::Read(request.mode), (self.usage)());
        let job = Job {
            settings,
            meter: meter.clone(),
            sessions: self.sessions.clone(),
            session,
            library: self.library.clone(),
            quiet: self.quiet,
            request,
            tx: tx.clone(),
        };
        let (sessions, id) = (self.sessions.clone(), session_id.clone());
        let task = runtime().spawn(async move {
            let result = match model {
                Ok(model) => {
                    let meter = meter.clone();
                    job.run(Arc::new(Metered { model, meter })).await
                }
                Err(error) => Err(error),
            };
            let last = match result {
                Ok(()) => AgentEvent::Done,
                Err(error) if out_of_turns(&error) => {
                    sessions.forget(|_, other| other == id);
                    AgentEvent::Done
                }
                Err(error) => AgentEvent::Error {
                    problem: problem(&error),
                    message: error.to_string(),
                },
            };
            let used = meter.total();
            if used.tokens() > 0 {
                let _ = tx.unbounded_send(AgentEvent::Usage(used));
            }
            let _ = tx.unbounded_send(last);
        });
        Run {
            events,
            task: task.abort_handle(),
            sessions: self.sessions.clone(),
            session_id,
            finished: false,
            ended: false,
        }
    }

    pub fn rename(&self, from: &str, to: &str) {
        self.sessions.rename(from, to);
    }

    pub fn forget(&self, writing_id: &str) {
        self.sessions.forget(|(id, _), _| id == writing_id);
    }

    pub fn forget_mode(&self, writing_id: &str, mode: Mode) {
        self.sessions
            .forget(|(id, other), _| id == writing_id && *other == mode);
    }
}

pub struct Run {
    events: UnboundedReceiver<AgentEvent>,
    task: tokio::task::AbortHandle,
    sessions: Arc<Sessions>,
    session_id: String,
    finished: bool,
    ended: bool,
}

impl Run {
    pub async fn next(&mut self) -> Option<AgentEvent> {
        if self.ended {
            return None;
        }
        let event = self.events.next().await.unwrap_or(AgentEvent::Error {
            message: "It ended without an answer. Try again.".into(),
            problem: Problem::Other,
        });
        self.finished = matches!(event, AgentEvent::Done);
        self.ended = self.finished || matches!(event, AgentEvent::Error { .. });
        Some(event)
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        if !self.finished {
            self.task.abort();
            self.sessions.forget(|_, id| id == self.session_id);
        }
    }
}

struct Job {
    settings: Settings,
    meter: Meter,
    sessions: Arc<Sessions>,
    session: Session,
    library: Option<Arc<Library>>,
    quiet: Duration,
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
        let index = match self.library.filter(|_| agents::toolbox(mode).recall) {
            Some(library) => synced(library).await,
            None => None,
        };
        let env = ToolEnv {
            events: self.tx.clone(),
            context: Arc::new(context),
            index,
            settings: self.settings,
            meter: self.meter,
        };
        let agent = agents::build(mode, model, env)?;

        if self.session.new {
            self.sessions
                .service
                .create(CreateRequest {
                    app_name: APP_NAME.into(),
                    user_id: USER.into(),
                    session_id: Some(self.session.id.clone()),
                    state: HashMap::new(),
                })
                .await?;
        }
        let runner = Runner::builder()
            .app_name(APP_NAME)
            .agent(agent)
            .session_service(self.sessions.service.clone())
            .build()?;

        let mut stream = runner
            .run(
                UserId::new(USER)?,
                SessionId::new(self.session.id)?,
                Content::new("user").with_text(message),
            )
            .await?;
        let mut deltas = EventTextDeltas::default();
        loop {
            let next = tokio::time::timeout(self.quiet, stream.next()).await;
            let Some(event) = next.map_err(|_| went_quiet())? else {
                break;
            };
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

fn went_quiet() -> AdkError {
    let mut error = AdkError::model("OpenRouter stopped answering.");
    error.code = WENT_QUIET;
    error
}

fn out_of_turns(error: &AdkError) -> bool {
    error.message.starts_with("Max iterations")
}

fn problem(error: &AdkError) -> Problem {
    match (error.details.upstream_status_code, error.code) {
        (Some(402), _) => Problem::Credit,
        (Some(401), _) => Problem::Key,
        (Some(408 | 429 | 500..=599), _) | (None, WENT_QUIET) => Problem::Busy,
        (
            None,
            "model.openrouter.request_failed"
            | "model.openrouter.response_read_failed"
            | "model.openrouter.chat_stream_read_failed",
        ) => Problem::Offline,
        _ => Problem::Other,
    }
}

async fn synced(library: Arc<Library>) -> Option<Arc<Index>> {
    let sync = tokio::task::spawn_blocking(move || library.synced());
    let problem = match tokio::time::timeout(INDEXING, sync).await {
        Ok(Ok(Ok(index))) => return Some(index),
        Ok(Ok(Err(error))) => error.to_string(),
        Ok(Err(error)) => error.to_string(),
        Err(_) => "it is still being read".into(),
    };
    eprintln!("The companion can't search the library: {problem}");
    None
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
    fn a_run_says_what_all_its_calls_used_before_it_ends() {
        let used = |cost| adk_rust::UsageMetadata {
            prompt_token_count: 100,
            candidates_token_count: 10,
            cost: Some(cost),
            is_byok: Some(false),
            ..Default::default()
        };
        let model = Arc::new(ScriptedLlm::new(
            "scripted",
            vec![
                fix("Their was", "There was").with_usage(used(0.25)),
                ScriptedResponse::text("One slip.").with_usage(used(0.5)),
            ],
        ));
        let store = Arc::new(UsageStore::in_memory().unwrap());
        let kept = store.clone();
        let assistant = Assistant::default().with_usage(move || Some(kept.clone()));
        let events =
            collect(assistant.start(Ok(model), settings(), request(Mode::Proofread, "Read.")));
        let [.., AgentEvent::Usage(run), AgentEvent::Done] = events.as_slice() else {
            panic!("{events:?}");
        };
        assert_eq!((run.calls, run.tokens(), run.cost), (2, 220, 0.75));
        let summary = store.summary(0, 0).unwrap();
        assert_eq!(&summary.all, run);
        assert_eq!(summary.jobs[0].runs, 1);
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
    fn a_renamed_writing_keeps_its_talk_and_a_new_one_starts_clean() {
        let model = Arc::new(ScriptedLlm::new(
            "scripted",
            Vec::from(["First.", "Second.", "Third."].map(ScriptedResponse::text)),
        ));
        let assistant = Assistant::default();
        let ask = |writing: &str, message: &str| {
            let mut request = request(Mode::Chat, message);
            request.context.writing_id = writing.into();
            collect(assistant.start(Ok(model.clone()), settings(), request));
        };
        ask("Untitled.md", "alpha");
        assistant.rename("Untitled.md", "Salt.md");
        ask("Untitled.md", "beta");
        ask("Salt.md", "gamma");
        let seen: Vec<String> = model
            .requests()
            .iter()
            .map(|r| format!("{:?}", r.contents))
            .collect();
        assert!(!seen[1].contains("alpha"));
        assert!(seen[2].contains("alpha") && !seen[2].contains("beta"));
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
        assert!(assistant.sessions.lock().is_empty());
    }

    struct Crashes;

    #[adk_rust::async_trait]
    impl Llm for Crashes {
        fn name(&self) -> &'static str {
            "crashes"
        }

        async fn generate_content(
            &self,
            _: LlmRequest,
            _: bool,
        ) -> Result<adk_rust::LlmResponseStream> {
            panic!("crashed on purpose")
        }
    }

    #[test]
    fn a_run_that_crashes_still_ends() {
        let assistant = Assistant::default();
        let events =
            collect(assistant.start(Ok(Arc::new(Crashes)), settings(), request(Mode::Chat, "Hi")));
        assert!(
            matches!(events.as_slice(), [AgentEvent::Error { .. }]),
            "{events:?}"
        );
    }

    #[test]
    fn running_out_of_turns_keeps_what_was_found() {
        let fixes: Vec<_> = (0..20).map(|_| fix("Their was", "There was")).collect();
        let model = Arc::new(ScriptedLlm::new("scripted", fixes));
        let assistant = Assistant::default();
        let events =
            collect(assistant.start(Ok(model), settings(), request(Mode::Proofread, "Read.")));
        assert!(matches!(events[0], AgentEvent::Fix(_)));
        assert_eq!(events.last(), Some(&AgentEvent::Done));
        assert!(assistant.sessions.lock().is_empty());
    }

    #[test]
    fn a_late_stop_leaves_the_next_conversation_alone() {
        let assistant = Assistant::default();
        let answer = || {
            let said = vec![ScriptedResponse::text("Hello.")];
            Arc::new(ScriptedLlm::new("scripted", said))
        };
        let old = assistant.start(Ok(answer()), settings(), request(Mode::Chat, "One"));
        assistant.forget("One.md");
        collect(assistant.start(Ok(answer()), settings(), request(Mode::Chat, "Two")));
        drop(old);
        assert_eq!(assistant.sessions.lock().len(), 1);
    }

    fn server(first: &'static str, then: &'static str) -> (String, std::sync::mpsc::Receiver<()>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (closed, was_closed) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let _ = socket.read(&mut [0; 65_536]);
            let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\r\n";
            let mut sent = socket.write_all(format!("{head}{first}").as_bytes());
            while sent.is_ok() {
                std::thread::sleep(Duration::from_millis(10));
                sent = socket.write_all(then.as_bytes());
            }
            let _ = closed.send(());
        });
        (url, was_closed)
    }

    const CHUNK: &str = "data: {\"id\":\"1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"word \"},\"finish_reason\":null}]}\n\n";
    const KEEP_ALIVE: &str = ": OPENROUTER PROCESSING\n\n";

    #[test]
    fn stopping_closes_the_connection() {
        let (url, closed) = server(CHUNK, CHUNK);
        let assistant = Assistant::default();
        let model = open_router(&settings(), Some(&url));
        let mut run = assistant.start(model, settings(), request(Mode::Chat, "Hi"));
        let first = block_on(run.next());
        assert!(matches!(first, Some(AgentEvent::Text { .. })), "{first:?}");
        drop(run);
        assert!(closed.recv_timeout(Duration::from_secs(5)).is_ok());
        assert!(assistant.sessions.lock().is_empty());
    }

    #[test]
    fn a_stream_kept_alive_with_nothing_in_it_is_given_up() {
        let (url, closed) = server(KEEP_ALIVE, KEEP_ALIVE);
        let assistant = Assistant {
            quiet: Duration::from_millis(300),
            ..Assistant::default()
        };
        let model = open_router(&settings(), Some(&url));
        let events = collect(assistant.start(model, settings(), request(Mode::Chat, "Hi")));
        assert!(
            matches!(
                events.as_slice(),
                [AgentEvent::Error {
                    problem: Problem::Busy,
                    ..
                }]
            ),
            "{events:?}"
        );
        assert!(closed.recv_timeout(Duration::from_secs(5)).is_ok());
    }
}
