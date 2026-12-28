//! AI programs the writer already has on this computer, with a plan of their
//! own: Claude Code ([`crate::claude`]) and OpenAI Codex ([`crate::codex_cli`]).
//! Here is what they share: finding them, whether they're ready, and the shape
//! of a message and of what can go wrong.
//!
//! A Mac app is started with almost nothing on its `PATH`, so the usual places
//! are looked in too and, when a check finds nothing there, the login shell is
//! asked. A program is looked for on every frame, so a miss is remembered for a
//! few seconds.
//!
//! Each message gets a private folder that goes when it is done. Quitting the
//! app part-way leaves one behind, so those older than [`LEFT_BEHIND`] are
//! cleared before the first message.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, Once, PoisonError};
use std::time::{Duration, Instant};

use adk_rust::prelude::Tool;
use adk_rust::tool::SimpleToolContext;
use memoire_core::config::AiProvider;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::process::Command;

use crate::context::Turn;
use crate::error::AiError;
use crate::event::Problem;
use crate::{claude, codex_cli};

pub(crate) const ANSWERS: Duration = Duration::from_secs(20);
pub(crate) const ASKED: Duration = Duration::from_secs(150);
pub(crate) const SIGN_IN: Duration = Duration::from_secs(600);
const SHELL: Duration = Duration::from_secs(8);
const LOOK_AGAIN: Duration = Duration::from_secs(5);
const LEFT_BEHIND: Duration = Duration::from_secs(24 * 60 * 60);
const ROOM: &str = "memoire-ai-";
const ROOMS: [&str; 2] = [ROOM, "memoire-claude-"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Local {
    Claude,
    Codex,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub about: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Missing,
    Old,
    SignedOut,
    Ready {
        email: Option<String>,
        plan: Option<String>,
        models: Vec<Model>,
    },
}

impl Local {
    pub const ALL: [Self; 2] = [Self::Claude, Self::Codex];

    pub fn of(provider: AiProvider) -> Option<Self> {
        match provider {
            AiProvider::OpenRouter => None,
            AiProvider::Claude => Some(Self::Claude),
            AiProvider::Codex => Some(Self::Codex),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "OpenAI Codex",
        }
    }

    pub fn maker(self) -> &'static str {
        match self {
            Self::Claude => "Anthropic",
            Self::Codex => "OpenAI",
        }
    }

    pub fn account(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "ChatGPT",
        }
    }

    pub fn update_command(self) -> &'static str {
        match self {
            Self::Claude => "claude update",
            Self::Codex => "codex update",
        }
    }

    pub fn install_url(self) -> &'static str {
        match self {
            Self::Claude => "https://code.claude.com/docs/en/setup",
            Self::Codex => "https://developers.openai.com/codex/cli",
        }
    }

    pub fn opens_browser(self) -> bool {
        self == Self::Claude
    }

    fn finder(self) -> &'static Finder {
        match self {
            Self::Claude => &claude::FINDER,
            Self::Codex => &codex_cli::FINDER,
        }
    }

    pub fn program(self) -> Option<PathBuf> {
        self.finder().program()
    }

    pub async fn check(self) -> Result<Status, AiError> {
        let Some(program) = self.finder().look_hard().await else {
            return Ok(Status::Missing);
        };
        match self {
            Self::Claude => claude::check(&program).await,
            Self::Codex => codex_cli::check(&program).await,
        }
    }

    pub async fn sign_in(self, page: impl FnMut(String) + Send) -> Result<(), AiError> {
        let program = self.program().ok_or(AiError::Missing(self))?;
        match self {
            Self::Claude => claude::sign_in(&program, page).await,
            Self::Codex => codex_cli::sign_in(&program, page).await,
        }
    }
}

impl std::fmt::Display for Local {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

struct Lookup {
    path: Option<PathBuf>,
    missed: Option<Instant>,
}

pub(crate) struct Finder {
    names: &'static [&'static str],
    word: &'static str,
    places: &'static [&'static str],
    found: Mutex<Lookup>,
}

fn places() -> Vec<PathBuf> {
    let mut places: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    if let Some(home) = std::env::home_dir() {
        for dir in [
            ".local/bin",
            ".claude/local",
            ".npm-global/bin",
            ".bun/bin",
            ".volta/bin",
            "AppData/Roaming/npm",
        ] {
            places.push(home.join(dir));
        }
    }
    places.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    places
}

fn find_in(places: &[PathBuf], names: &[&str]) -> Option<PathBuf> {
    places
        .iter()
        .filter(|dir| dir.is_absolute())
        .flat_map(|dir| names.iter().map(|name| dir.join(name)))
        .find(|path| path.is_file())
}

impl Finder {
    pub const fn new(
        names: &'static [&'static str],
        word: &'static str,
        places: &'static [&'static str],
    ) -> Self {
        Self {
            names,
            word,
            places,
            found: Mutex::new(Lookup {
                path: None,
                missed: None,
            }),
        }
    }

    fn found(&self) -> std::sync::MutexGuard<'_, Lookup> {
        self.found.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn program(&self) -> Option<PathBuf> {
        let mut found = self.found();
        if found.path.as_ref().is_some_and(|path| path.is_file()) {
            return found.path.clone();
        }
        if found.missed.is_some_and(|at| at.elapsed() < LOOK_AGAIN) {
            return None;
        }
        let mut places = places();
        places.extend(self.places.iter().map(PathBuf::from));
        found.path = find_in(&places, self.names);
        found.missed = found.path.is_none().then(Instant::now);
        found.path.clone()
    }

    async fn look_hard(&self) -> Option<PathBuf> {
        self.found().missed = None;
        match self.program() {
            Some(program) => Some(program),
            None => self.ask_shell().await,
        }
    }

    async fn ask_shell(&self) -> Option<PathBuf> {
        if cfg!(windows) {
            return None;
        }
        let shell = std::env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into());
        let asked = Command::new(shell)
            .arg("-lic")
            .arg(format!("command -v {}", self.word))
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .output();
        let answer = tokio::time::timeout(SHELL, asked).await.ok()?.ok()?;
        let path = String::from_utf8_lossy(&answer.stdout)
            .lines()
            .rev()
            .map(|line| PathBuf::from(line.trim()))
            .find(|path| path.is_absolute() && path.is_file())?;
        self.found().path = Some(path.clone());
        Some(path)
    }
}

pub(crate) fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    let beside = program.parent().map(Path::to_path_buf);
    if let Ok(path) = std::env::join_paths(beside.into_iter().chain(places())) {
        command.env("PATH", path);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command
}

pub(crate) fn on_own_page(link: &str, hosts: &[&str]) -> bool {
    let Ok(url) = reqwest::Url::parse(link) else {
        return false;
    };
    let ours = |host: &str| {
        hosts.iter().any(|own| {
            host == *own
                || host
                    .strip_suffix(own)
                    .is_some_and(|rest| rest.ends_with('.'))
        })
    };
    url.scheme() == "https" && url.host_str().is_some_and(ours)
}

fn sweep(dir: &Path, older: Duration) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let ours = ROOMS
            .iter()
            .any(|room| name.to_string_lossy().starts_with(room));
        let old = entry.metadata().is_ok_and(|found| {
            found.is_dir()
                && found
                    .modified()
                    .is_ok_and(|at| at.elapsed().is_ok_and(|age| age >= older))
        });
        if ours && old {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

pub(crate) fn room() -> std::io::Result<TempDir> {
    static SWEPT: Once = Once::new();
    SWEPT.call_once(|| sweep(&std::env::temp_dir(), LEFT_BEHIND));
    let room = tempfile::Builder::new().prefix(ROOM).tempdir()?;
    std::fs::create_dir(room.path().join("empty"))?;
    Ok(room)
}

pub(crate) fn last_words(room: &TempDir) -> String {
    let said = std::fs::read(room.path().join("errors.txt")).unwrap_or_default();
    let said = String::from_utf8_lossy(&said);
    let last = said.lines().rev().find(|line| !line.trim().is_empty());
    last.unwrap_or("it closed without a word").to_string()
}

#[derive(Debug)]
pub struct Failure {
    pub problem: Problem,
    pub message: String,
}

impl Failure {
    pub(crate) fn stopped(local: Local, what: impl std::fmt::Display) -> Self {
        Self {
            problem: Problem::Other,
            message: format!("{local} stopped: {what}"),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Ending {
    Answered(String),
    OutOfTurns,
}

pub(crate) struct Message<'a> {
    pub program: &'a Path,
    pub model: &'a str,
    pub system: &'a str,
    pub context: String,
    pub earlier: Vec<Turn>,
    pub text: String,
    pub quiet: Duration,
}

impl Message<'_> {
    pub fn whole(&self) -> String {
        if self.context.is_empty() && self.earlier.is_empty() {
            return self.text.clone();
        }
        let mut whole = format!("{}\n\n", self.context);
        if !self.earlier.is_empty() {
            whole.push_str("What you and the writer have said so far:\n\n");
        }
        for Turn { asked, answered } in &self.earlier {
            whole.push_str(&format!("Writer: {asked}\nYou: {answered}\n\n"));
        }
        whole.push_str("The writer says now:\n\n");
        whole.push_str(&self.text);
        whole
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Heard<'a> {
    Said(&'a str),
    Thought(&'a str),
}

pub(crate) fn described(tool: &Arc<dyn Tool>) -> Value {
    let mut said = tool.declaration();
    let schema = match said["parameters"].take() {
        Value::Null => json!({ "type": "object" }),
        schema => schema,
    };
    json!({
        "name": tool.name(),
        "description": said["description"],
        "inputSchema": schema,
    })
}

pub(crate) async fn use_tool(tools: &[Arc<dyn Tool>], name: &str, args: &Value) -> (String, bool) {
    let Some(tool) = tools.iter().find(|tool| tool.name() == name) else {
        return ("that tool can't be used now".to_string(), false);
    };
    let args = match args {
        Value::Null => json!({}),
        args => args.clone(),
    };
    let context = Arc::new(SimpleToolContext::new("memoire"));
    match tool.execute(context, args).await {
        Ok(value) => (value.to_string(), true),
        Err(error) => (error.to_string(), false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_is_found_only_in_full_paths() {
        let dir = tempfile::tempdir().unwrap();
        let there = dir.path().join("codex");
        assert_eq!(find_in(&[dir.path().into()], &["codex"]), None);
        std::fs::write(&there, "").unwrap();
        let places = [".".into(), dir.path().into()];
        assert_eq!(find_in(&places, &["codex"]), Some(there));
    }

    #[test]
    fn only_old_rooms_of_its_own_are_cleared() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["memoire-claude-1", "memoire-ai-1", "memoire-mocks"] {
            std::fs::create_dir(dir.path().join(name)).unwrap();
        }
        sweep(dir.path(), LEFT_BEHIND);
        assert!(dir.path().join("memoire-ai-1").exists());
        sweep(dir.path(), Duration::ZERO);
        assert!(!dir.path().join("memoire-ai-1").exists());
        assert!(!dir.path().join("memoire-claude-1").exists());
        assert!(dir.path().join("memoire-mocks").exists());
    }
}
