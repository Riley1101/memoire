//! The writer's own Claude Code, run as Anthropic published it: finding it,
//! asking whether it's signed in, and starting its own sign-in. Memoire never
//! reads or keeps the login; the program does its own, in the browser.
//!
//! Versions before [`OLDEST`] had gaps in the switches that keep it from the
//! writer's files and settings, so they aren't run. What it shares with other
//! programs, such as being found, is in [`crate::local`].
//!
//! [`talk`] holds the conversations and [`desk`] serves them the companion's
//! tools.

mod desk;
pub(crate) mod talk;

use std::path::Path;
use std::process::Stdio;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;

use crate::error::AiError;
use crate::local::{self, ANSWERS, Finder, Model, SIGN_IN, Status};
pub use talk::ask;

pub const DEFAULT_MODEL: &str = "haiku";

const MODELS: [(&str, &str, &str); 3] = [
    ("haiku", "Haiku", "Quick, and light on your plan."),
    ("sonnet", "Sonnet", "Between the two."),
    ("opus", "Opus", "Reads most closely."),
];
const OLDEST: [u32; 3] = [2, 1, 300];

pub(crate) static FINDER: Finder = Finder::new(
    if cfg!(windows) {
        &["claude.exe", "claude.cmd"]
    } else {
        &["claude"]
    },
    "claude",
    &[],
);

fn command(program: &Path) -> Command {
    let mut command = local::command(program);
    for inherited in [
        "CLAUDECODE",
        "CLAUDE_CODE_ENTRYPOINT",
        "CLAUDE_CODE_SSE_PORT",
    ] {
        command.env_remove(inherited);
    }
    command
}

fn failed(what: impl std::fmt::Display) -> AiError {
    AiError::Local(format!("Claude Code didn't answer: {what}"))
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
        models: MODELS
            .map(|(id, name, about)| Model {
                id: id.into(),
                name: name.into(),
                about: about.into(),
            })
            .into(),
    })
}

pub(crate) async fn check(program: &Path) -> Result<Status, AiError> {
    let said = answer(program, &["--version"]).await?;
    let version = version(&said).ok_or_else(|| failed("it didn't say its version"))?;
    if version < OLDEST {
        return Ok(Status::Old);
    }
    let said = answer(program, &["auth", "status", "--json"]).await?;
    login(&said).ok_or_else(|| failed("it didn't say whether it's signed in"))
}

fn sign_in_page(line: &str) -> Option<String> {
    let link = line
        .split_whitespace()
        .find(|w| w.starts_with("https://"))?;
    local::on_own_page(link, &["claude.ai", "claude.com", "anthropic.com"])
        .then(|| link.to_string())
}

pub(crate) async fn sign_in(
    program: &Path,
    mut page: impl FnMut(String) + Send,
) -> Result<(), AiError> {
    let mut child = command(program)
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
        .map_err(|_| AiError::Local("Signing in took too long. Try again.".into()))?
        .map_err(failed)?;
    if status.success() {
        return Ok(());
    }
    let mut said = String::new();
    if let Some(errors) = &mut errors {
        let _ = errors.read_to_string(&mut said).await;
    }
    let said = said.lines().rev().find(|line| !line.trim().is_empty());
    Err(AiError::Local(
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
        let Some(Status::Ready {
            email,
            plan,
            models,
        }) = login(ready)
        else {
            panic!("it is signed in");
        };
        assert_eq!(
            (email.as_deref(), plan.as_deref()),
            (Some("a@b.c"), Some("pro"))
        );
        assert!(models.iter().any(|model| model.id == DEFAULT_MODEL));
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
}
