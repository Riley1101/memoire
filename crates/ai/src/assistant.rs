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
//! Nothing is remembered between runs. A question brings the last turns of its
//! talk along (`earlier`), which the UI keeps, so what the writer sees is what
//! the model knows: a talk that was stopped, renamed or read back after a
//! restart just carries on. The passages looked up on the way aren't sent again.
//!
//! Claude Code and OpenAI Codex run their turns themselves ([`crate::local`]);
//! they are given the same page, tools and earlier turns, so the talk goes on
//! when the writer changes who answers.
//!
//! What a run used is sent once, just before it ends ([`crate::usage`]). Where
//! that is kept is opened when a run starts, not before.
//!
//! A reader that can recall has the library index brought up to date first. That,
//! and which text it was given, are the first steps the writer is told of; the
//! rest are its tools' ([`crate::tools`]).

use crate::agents;
use crate::context::{Turn, WritingContext, recent};
use crate::error::AiError;
use crate::event::{AgentEvent, Problem, StepEnd, StepKind};
use crate::index::Index;
use crate::local::{Failure, Heard, Local, Message};
use crate::mode::Mode;
use crate::provider::{Engine, Settings};
use crate::runtime::runtime;
use crate::tools::{ToolEnv, ToolKind};
use crate::usage::{self, Meter, Metered, UsageStore};
use crate::{claude, codex_cli};
use adk_rust::futures::StreamExt;
use adk_rust::model::HttpTimeouts;
use adk_rust::prelude::*;
use adk_rust::session::{CreateRequest, SessionService};
use adk_rust::{EventTextDeltas, SessionId, UserId};
use futures_channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

const APP_NAME: &str = "memoire";
const CONNECT: Duration = Duration::from_secs(15);
const IDLE: Duration = Duration::from_secs(60);
const QUIET: Duration = Duration::from_secs(150);
const INDEXING: Duration = Duration::from_secs(20);
const WENT_QUIET: &str = "memoire.went_quiet";
const USER: &str = "writer";
const USER_ROLE: &str = "user";

type OpenUsage = Box<dyn Fn() -> Option<Arc<UsageStore>> + Send + Sync>;

#[derive(Debug, Clone)]
pub struct AgentRequest {
    pub mode: Mode,
    pub message: String,
    pub context: WritingContext,
    pub earlier: Vec<Turn>,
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
    library: Option<Arc<Library>>,
    usage: OpenUsage,
    quiet: Duration,
}

impl Default for Assistant {
    fn default() -> Self {
        Self {
            library: None,
            usage: Box::new(|| None),
            quiet: QUIET,
        }
    }
}

fn open_router(api_key: &str, model: &str, base_url: Option<&str>) -> Result<Arc<dyn Llm>> {
    let mut config = OpenRouterConfig::new(api_key, model)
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
        match settings.engine.clone() {
            Engine::OpenRouter { api_key } => {
                let model = open_router(&api_key, &settings.model, None);
                self.start(model, settings, request)
            }
            Engine::Claude { program } => self.launch(settings, request, |job| async move {
                job.run_local(Local::Claude, &program).await
            }),
            Engine::Codex { program } => self.launch(settings, request, |job| async move {
                job.run_local(Local::Codex, &program).await
            }),
        }
    }

    fn start(&self, model: Result<Arc<dyn Llm>>, settings: Settings, request: AgentRequest) -> Run {
        self.launch(settings, request, |job| async move {
            let meter = job.meter.clone();
            let result = match model {
                Ok(model) => job.run(Arc::new(Metered { model, meter })).await,
                Err(error) => Err(error),
            };
            match result {
                Err(error) if !out_of_turns(&error) => Err(Failure {
                    problem: problem(&error),
                    message: error.to_string(),
                }),
                _ => Ok(()),
            }
        })
    }

    fn launch<F>(
        &self,
        settings: Settings,
        request: AgentRequest,
        work: impl FnOnce(Job) -> F + Send + 'static,
    ) -> Run
    where
        F: Future<Output = std::result::Result<(), Failure>> + Send,
    {
        let (tx, events) = mpsc::unbounded();
        let meter = Meter::new(usage::Job::Read(request.mode), (self.usage)());
        let job = Job {
            settings,
            meter: meter.clone(),
            library: self.library.clone(),
            quiet: self.quiet,
            request,
            tx: tx.clone(),
        };
        let task = runtime().spawn(async move {
            let last = match work(job).await {
                Ok(()) => AgentEvent::Done,
                Err(Failure { problem, message }) => AgentEvent::Error { message, problem },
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
            ended: false,
        }
    }
}

pub struct Run {
    events: UnboundedReceiver<AgentEvent>,
    task: tokio::task::AbortHandle,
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
        self.ended = matches!(event, AgentEvent::Done | AgentEvent::Error { .. });
        Some(event)
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Job {
    settings: Settings,
    meter: Meter,
    library: Option<Arc<Library>>,
    quiet: Duration,
    request: AgentRequest,
    tx: UnboundedSender<AgentEvent>,
}

struct Ready {
    mode: Mode,
    message: String,
    earlier: Vec<Turn>,
    env: ToolEnv,
    quiet: Duration,
}

impl Job {
    async fn prepare(self) -> Ready {
        let mode = self.request.mode;
        let recalls = agents::reader(mode).tools.contains(&ToolKind::Recall);
        let mut env = ToolEnv {
            events: self.tx,
            context: Arc::new(self.request.context),
            index: None,
            settings: self.settings,
            meter: self.meter,
            steps: Arc::default(),
        };
        let worked = StepEnd {
            worked: true,
            ..StepEnd::default()
        };
        if !env.context.passage().trim().is_empty() {
            let given = if env.context.selected() {
                "the passage you selected"
            } else {
                "the passage"
            };
            let step = env.begin(StepKind::Page, given);
            env.finish(step, worked.clone());
        }
        if let Some(library) = self.library.filter(|_| recalls) {
            let step = env.begin(StepKind::Library, "");
            let end = match synced(library).await {
                Ok(index) => {
                    env.index = Some(index);
                    worked
                }
                Err(problem) => {
                    eprintln!("The companion can't search the library: {problem}");
                    StepEnd {
                        detail: problem,
                        ..StepEnd::default()
                    }
                }
            };
            env.finish(step, end);
        }
        Ready {
            mode,
            message: self.request.message,
            earlier: recent(&self.request.earlier),
            env,
            quiet: self.quiet,
        }
    }

    async fn run_local(self, local: Local, program: &Path) -> std::result::Result<(), Failure> {
        let Ready {
            mode,
            message,
            earlier,
            env,
            quiet,
        } = self.prepare().await;
        let (events, meter) = (env.events.clone(), env.meter.clone());
        let model = env.settings.model.clone();
        let message = Message {
            program,
            model: &model,
            system: &agents::instruction(mode, &env),
            context: env.context.render(mode),
            earlier,
            text: message,
            quiet,
        };
        let author = agents::author(mode);
        let tools = agents::tools(mode, &env);
        let heard = |heard: Heard<'_>| {
            let _ = events.unbounded_send(match heard {
                Heard::Said(text) => AgentEvent::Text {
                    author: author.clone(),
                    delta: text.to_string(),
                },
                Heard::Thought(text) => AgentEvent::Thought {
                    delta: text.to_string(),
                },
            });
        };
        match local {
            Local::Claude => claude::talk::say(message, tools, &meter, heard).await?,
            Local::Codex => codex_cli::talk::say(message, tools, &meter, heard).await?,
        };
        Ok(())
    }

    async fn run(self, model: Arc<dyn Llm>) -> Result<()> {
        let Ready {
            mode,
            message,
            earlier,
            env,
            quiet,
        } = self.prepare().await;
        let events = env.events.clone();
        let agent = agents::build(mode, model, env)?;

        let sessions = Arc::new(InMemorySessionService::new());
        let session_id = SessionId::generate().to_string();
        sessions
            .create(CreateRequest {
                app_name: APP_NAME.into(),
                user_id: USER.into(),
                session_id: Some(session_id.clone()),
                state: HashMap::new(),
            })
            .await?;
        for (n, turn) in earlier.into_iter().enumerate() {
            let turns = [
                (USER_ROLE, "user", turn.asked),
                (agent.name(), "model", turn.answered),
            ];
            for (author, role, text) in turns {
                let mut event = Event::new(format!("earlier-{n}"));
                event.author = author.into();
                event.llm_response.content = Some(Content::new(role).with_text(text));
                sessions.append_event(&session_id, event).await?;
            }
        }
        let runner = Runner::builder()
            .app_name(APP_NAME)
            .agent(agent)
            .session_service(sessions)
            .build()?;

        let mut stream = runner
            .run(
                UserId::new(USER)?,
                SessionId::new(session_id)?,
                Content::new("user").with_text(message),
            )
            .await?;
        let mut deltas = EventTextDeltas::default();
        loop {
            let next = tokio::time::timeout(quiet, stream.next()).await;
            let Some(event) = next.map_err(|_| went_quiet())? else {
                break;
            };
            let event = event?;
            if event.author == USER_ROLE {
                continue;
            }
            let event = deltas.push(&event);
            let Some(content) = &event.llm_response.content else {
                continue;
            };
            for part in &content.parts {
                if let Some(thought) = part.thinking_text().filter(|t| !t.is_empty()) {
                    let _ = events.unbounded_send(AgentEvent::Thought {
                        delta: thought.to_string(),
                    });
                }
                let text = part.text().unwrap_or_default();
                if !text.is_empty() {
                    let _ = events.unbounded_send(AgentEvent::Text {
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

async fn synced(library: Arc<Library>) -> std::result::Result<Arc<Index>, String> {
    let sync = tokio::task::spawn_blocking(move || library.synced());
    match tokio::time::timeout(INDEXING, sync).await {
        Ok(Ok(Ok(index))) => Ok(index),
        Ok(Ok(Err(error))) => Err(error.to_string()),
        Ok(Err(error)) => Err(error.to_string()),
        Err(_) => Err("It is still being read".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{FixKind, Step};
    use adk_rust::model::{ScriptedLlm, ScriptedResponse};
    use futures_executor::block_on;
    use serde_json::json;

    fn settings() -> Settings {
        Settings::open_router("test", "scripted")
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
            earlier: Vec::new(),
        }
    }

    fn collect(run: Run) -> Vec<AgentEvent> {
        let steps = |event: &AgentEvent| matches!(event, AgentEvent::Step(_));
        let all = collect_all(run).into_iter();
        all.filter(|event| !steps(event)).collect()
    }

    fn steps(events: &[AgentEvent]) -> Vec<&Step> {
        let ended = events.iter().filter_map(|event| match event {
            AgentEvent::Step(step) if step.end.is_some() => Some(step),
            _ => None,
        });
        ended.collect()
    }

    fn collect_all(mut run: Run) -> Vec<AgentEvent> {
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
    fn a_fix_keeps_the_curly_marks_the_writer_typed() {
        let model = Arc::new(ScriptedLlm::new(
            "scripted",
            vec![
                fix("\"Their's a map\"", "\"There's a map\""),
                ScriptedResponse::text("One slip."),
            ],
        ));
        let mut asked = request(Mode::Proofread, "Proofread this.");
        asked.context.window = "“Their’s a map” he said.".into();
        let events = collect(Assistant::default().start(Ok(model), settings(), asked));
        let AgentEvent::Fix(fix) = &events[0] else {
            panic!("{events:?}");
        };
        assert_eq!(fix.original, "“Their’s a map”");
        assert_eq!(fix.replacement, "“There’s a map”");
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
        let events = collect_all(Assistant::default().start(
            Ok(model),
            settings(),
            request(Mode::Proofread, "Proofread this."),
        ));
        assert!(!events.iter().any(|e| matches!(e, AgentEvent::Fix(_))));
        let [page, fix] = steps(&events)[..] else {
            panic!("{events:?}");
        };
        assert_eq!(page.kind, StepKind::Page);
        assert_eq!(
            (fix.kind, fix.about.as_str()),
            (StepKind::Fix, "Nobody read it.")
        );
        let end = fix.end.as_ref().unwrap();
        assert!(!end.worked && end.detail.contains("mechanical"));
        let shown = serde_json::to_string(&steps(&events)).unwrap();
        assert!(!shown.contains("century"), "the rewrite isn't shown");
    }

    #[test]
    fn open_notes_are_listed_only_when_there_are_some() {
        for notes in [vec![], vec!["on “a map”: Whose map?".to_string()]] {
            let model = Arc::new(ScriptedLlm::new(
                "scripted",
                vec![
                    ScriptedResponse::function_call("list_notes", json!({})),
                    ScriptedResponse::text("Start with the map."),
                ],
            ));
            let mut asked = request(Mode::Chat, "Show me my notes");
            asked.context.notes = notes.clone();
            let events = collect_all(Assistant::default().start(Ok(model), settings(), asked));
            let listed = events.contains(&AgentEvent::ListNotes);
            assert_eq!(listed, !notes.is_empty(), "{events:?}");
            let steps = steps(&events);
            let step = steps.iter().find(|s| s.kind == StepKind::Notes).unwrap();
            let detail = if listed { "1 note" } else { "None are open" };
            assert_eq!(step.end.as_ref().unwrap().detail, detail);
        }
    }

    #[test]
    fn thoughts_are_kept_apart_from_the_reply() {
        let answer = ScriptedResponse::response(adk_rust::LlmResponse {
            content: Some(Content {
                role: "model".into(),
                parts: vec![
                    Part::Thinking {
                        thinking: "Whose is it?".into(),
                        signature: None,
                    },
                    Part::Text {
                        text: "Yours.".into(),
                    },
                ],
            }),
            turn_complete: true,
            ..Default::default()
        });
        let model = Arc::new(ScriptedLlm::new("scripted", vec![answer]));
        let assistant = Assistant::default();
        let events = collect(assistant.start(Ok(model), settings(), request(Mode::Chat, "Hi")));
        assert!(
            matches!(
                events.as_slice(),
                [AgentEvent::Thought { delta: thought }, AgentEvent::Text { delta, .. }, AgentEvent::Done]
                    if thought == "Whose is it?" && delta == "Yours."
            ),
            "{events:?}"
        );
    }

    #[test]
    fn a_follow_up_brings_the_talk_and_nothing_else_is_remembered() {
        let model = Arc::new(ScriptedLlm::new(
            "scripted",
            vec![
                ScriptedResponse::text("Second."),
                ScriptedResponse::text("Third."),
            ],
        ));
        let assistant = Assistant::default();
        let mut follow_up = request(Mode::Chat, "beta");
        follow_up.earlier = vec![Turn {
            asked: "alpha".into(),
            answered: "First.".into(),
        }];
        collect(assistant.start(Ok(model.clone()), settings(), follow_up));
        collect(assistant.start(Ok(model.clone()), settings(), request(Mode::Chat, "gamma")));
        let requests = model.requests();
        let said = |n: usize| -> Vec<(String, String)> {
            requests[n]
                .contents
                .iter()
                .filter(|content| content.role != "system")
                .map(|content| {
                    let text = content.parts.iter().filter_map(|part| part.text());
                    (content.role.clone(), text.collect())
                })
                .collect()
        };
        let pair = |role: &str, text: &str| (role.to_string(), text.to_string());
        let first = said(0);
        assert!(
            first.ends_with(&[
                pair("user", "alpha"),
                pair("model", "First."),
                pair("user", "beta")
            ]),
            "{first:?}"
        );
        let second = format!("{:?}", said(1));
        assert!(second.contains("gamma") && !second.contains("alpha") && !second.contains("beta"));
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
        let events = collect_all(assistant.start(
            Ok(model),
            settings(),
            request(Mode::Chat, "Where is the lighthouse?"),
        ));
        let [_, library, recall] = steps(&events)[..] else {
            panic!("{events:?}");
        };
        assert_eq!(library.kind, StepKind::Library);
        assert_eq!(
            (recall.kind, recall.about.as_str()),
            (StepKind::Recall, "lighthouse")
        );
        let end = recall.end.as_ref().unwrap();
        assert_eq!(end.detail, "1 passage");
        assert_eq!(end.passages[0].writing, "Two.md");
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
    fn a_failed_run_says_so() {
        let model = Arc::new(ScriptedLlm::new(
            "scripted",
            vec![ScriptedResponse::error(AdkError::model("rate limited"))],
        ));
        let assistant = Assistant::default();
        let events = collect(assistant.start(Ok(model), settings(), request(Mode::Chat, "Hi")));
        assert!(
            matches!(events.last(), Some(AgentEvent::Error { message, .. }) if message.contains("rate limited"))
        );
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
        let model = open_router("test", "scripted", Some(&url));
        let mut run = assistant.start(model, settings(), request(Mode::Chat, "Hi"));
        let first = block_on(async {
            loop {
                let event = run.next().await;
                if !matches!(event, Some(AgentEvent::Step(_))) {
                    break event;
                }
            }
        });
        assert!(matches!(first, Some(AgentEvent::Text { .. })), "{first:?}");
        drop(run);
        assert!(closed.recv_timeout(Duration::from_secs(5)).is_ok());
    }

    #[test]
    fn a_stream_kept_alive_with_nothing_in_it_is_given_up() {
        let (url, closed) = server(KEEP_ALIVE, KEEP_ALIVE);
        let assistant = Assistant {
            quiet: Duration::from_millis(300),
            ..Assistant::default()
        };
        let model = open_router("test", "scripted", Some(&url));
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
