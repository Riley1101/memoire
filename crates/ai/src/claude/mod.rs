//! The writer's own Claude Code, run as Anthropic published it: finding it,
//! asking whether it's signed in, and starting its own sign-in. Memoire never
//! reads or keeps the login; the program does its own, in the browser.
//!
//! A Mac app is started with almost nothing on its `PATH`, so the usual places
//! are looked in too and, when [`check`] finds nothing there, the login shell
//! is asked. [`program`] is asked on every frame, so a miss is remembered for a
//! few seconds. Versions before [`OLDEST`] had gaps in the switches that keep it
//! from the writer's files and settings, so they aren't run.
//!
//! [`talk`] holds the conversations and [`desk`] serves them the companion's
//! tools.

mod desk;
pub(crate) mod talk;

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;

use crate::error::AiError;
pub use talk::ask;

pub const MODELS: [(&str, &str); 3] = [("haiku", "Haiku"), ("sonnet", "Sonnet"), ("opus", "Opus")];
pub const DEFAULT_MODEL: &str = "haiku";

const OLDEST: [u32; 3] = [2, 1, 300];
const ANSWERS: Duration = Duration::from_secs(20);
const SHELL: Duration = Duration::from_secs(8);
const SIGN_IN: Duration = Duration::from_secs(600);
const NAMES: &[&str] = if cfg!(windows) {
    &["claude.exe", "claude.cmd"]
} else {
    &["claude"]
};

const LOOK_AGAIN: Duration = Duration::from_secs(5);

struct Lookup {
    path: Option<PathBuf>,
    missed: Option<Instant>,
}

static FOUND: Mutex<Lookup> = Mutex::new(Lookup {
    path: None,
    missed: None,
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Missing,
    Old,
    SignedOut,
    Ready {
        email: Option<String>,
        plan: Option<String>,
    },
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

fn find_in(places: &[PathBuf]) -> Option<PathBuf> {
    places
        .iter()
        .filter(|dir| dir.is_absolute())
        .flat_map(|dir| NAMES.iter().map(|name| dir.join(name)))
        .find(|path| path.is_file())
}

pub fn program() -> Option<PathBuf> {
    let mut found = FOUND.lock().unwrap_or_else(PoisonError::into_inner);
    if found.path.as_ref().is_some_and(|path| path.is_file()) {
        return found.path.clone();
    }
    if found.missed.is_some_and(|at| at.elapsed() < LOOK_AGAIN) {
        return None;
    }
    found.path = find_in(&places());
    found.missed = found.path.is_none().then(Instant::now);
    found.path.clone()
}

fn look_afresh() -> Option<PathBuf> {
    FOUND.lock().unwrap_or_else(PoisonError::into_inner).missed = None;
    program()
}

async fn from_shell() -> Option<PathBuf> {
    if cfg!(windows) {
        return None;
    }
    let shell = std::env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into());
    let asked = Command::new(shell)
        .args(["-lic", "command -v claude"])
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
    FOUND.lock().unwrap_or_else(PoisonError::into_inner).path = Some(path.clone());
    Some(path)
}

fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    for inherited in [
        "CLAUDECODE",
        "CLAUDE_CODE_ENTRYPOINT",
        "CLAUDE_CODE_SSE_PORT",
    ] {
        command.env_remove(inherited);
    }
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

fn failed(what: impl std::fmt::Display) -> AiError {
    AiError::Claude(format!("Claude Code didn't answer: {what}"))
}

async fn answer(program: &Path, args: &[&str]) -> Result<String, AiError> {
    let asked = command(program).args(args).output();
    let output = tokio::time::timeout(ANSWERS, asked)
        .await
        .map_err(|_| failed("it took too long"))?
        .map_err(failed)?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn version(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.split_whitespace().next()?.split('.');
    let mut next = || {
        let digits: String = parts
            .next()?
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        digits.parse().ok()
    };
    Some([next()?, next()?, next()?])
}

fn login(answer: &str) -> Option<Status> {
    let (start, end) = (answer.find('{')?, answer.rfind('}')?);
    let said: Value = serde_json::from_str(answer.get(start..=end)?).ok()?;
    if !said["loggedIn"].as_bool()? {
        return Some(Status::SignedOut);
    }
    let text = |key: &str| {
        let text = said[key].as_str().filter(|text| !text.is_empty());
        text.map(str::to_string)
    };
    Some(Status::Ready {
        email: text("email"),
        plan: text("subscriptionType"),
    })
}

pub async fn check() -> Result<Status, AiError> {
    let program = match look_afresh() {
        Some(program) => program,
        None => match from_shell().await {
            Some(program) => program,
            None => return Ok(Status::Missing),
        },
    };
    let said = answer(&program, &["--version"]).await?;
    let version = version(&said).ok_or_else(|| failed("it didn't say its version"))?;
    if version < OLDEST {
        return Ok(Status::Old);
    }
    let said = answer(&program, &["auth", "status", "--json"]).await?;
    login(&said).ok_or_else(|| failed("it didn't say whether it's signed in"))
}

fn sign_in_page(line: &str) -> Option<String> {
    let link = line
        .split_whitespace()
        .find(|w| w.starts_with("https://"))?;
    let url = reqwest::Url::parse(link).ok()?;
    let host = url.host_str()?;
    ["claude.ai", "claude.com", "anthropic.com"]
        .iter()
        .any(|own| host == *own || host.strip_suffix(own).is_some_and(|h| h.ends_with('.')))
        .then(|| link.to_string())
}

pub async fn sign_in(mut page: impl FnMut(String) + Send) -> Result<(), AiError> {
    let program = program().ok_or(AiError::MissingClaude)?;
    let mut child = command(&program)
        .args(["auth", "login"])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    let _open = child.stdin.take();
    let mut errors = child.stderr.take();
    let mut lines = child.stdout.take().map(|out| BufReader::new(out).lines());
    let finished = async {
        if let Some(lines) = &mut lines {
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(link) = sign_in_page(&line) {
                    page(link);
                }
            }
        }
        child.wait().await
    };
    let status = tokio::time::timeout(SIGN_IN, finished)
        .await
        .map_err(|_| AiError::Claude("Signing in took too long. Try again.".into()))?
        .map_err(failed)?;
    if status.success() {
        return Ok(());
    }
    let mut said = String::new();
    if let Some(errors) = &mut errors {
        let _ = errors.read_to_string(&mut said).await;
    }
    let said = said.lines().rev().find(|line| !line.trim().is_empty());
    Err(AiError::Claude(
        said.unwrap_or("Signing in didn't finish. Try again.")
            .trim()
            .to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_read_and_compared() {
        assert_eq!(version("2.1.358 (Claude Code)"), Some([2, 1, 358]));
        assert_eq!(version("2.2.0-beta.1"), Some([2, 2, 0]));
        assert_eq!(version("not a version"), None);
        assert!(version("2.1.299").unwrap() < OLDEST);
        assert!(version("3.0.0").unwrap() > OLDEST);
    }

    #[test]
    fn the_login_is_read_from_its_answer() {
        assert_eq!(login(r#"{"loggedIn":false}"#), Some(Status::SignedOut));
        let ready = r#"{"loggedIn":true,"email":"a@b.c","subscriptionType":"pro"}"#;
        assert_eq!(
            login(ready),
            Some(Status::Ready {
                email: Some("a@b.c".into()),
                plan: Some("pro".into())
            })
        );
        assert_eq!(login("error"), None);
    }

    #[test]
    fn only_anthropics_pages_are_opened() {
        let page = "https://claude.ai/oauth/authorize?x=1";
        assert_eq!(sign_in_page(page).as_deref(), Some(page));
        assert!(sign_in_page("https://platform.claude.com/a").is_some());
        assert_eq!(sign_in_page("https://notclaude.ai/a"), None);
        assert_eq!(sign_in_page("https://claude.ai.example.com/a"), None);
        assert_eq!(sign_in_page("Opening browser to sign in…"), None);
    }

    #[test]
    fn it_is_found_only_in_full_paths() {
        let dir = tempfile::tempdir().unwrap();
        let there = dir.path().join(NAMES[0]);
        assert_eq!(find_in(&[dir.path().into()]), None);
        std::fs::write(&there, "").unwrap();
        assert_eq!(find_in(&[".".into(), dir.path().into()]), Some(there));
    }
}
