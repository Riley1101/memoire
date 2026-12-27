//! Talking with Claude Code: a process for each message, told the page and the
//! last turns of the talk, and one-off questions ([`ask`]). It remembers
//! nothing itself; what it knows is what the UI sends along.
//!
//! It runs with none of its own tools, none of the writer's settings, plugins
//! or `CLAUDE.md`, in an empty folder, and keeps no transcript. What it says it
//! can use is checked before its answer is: anything but the companion's tools
//! ends the talk.
//!
//! What it is told waits in a private folder that goes when the message is
//! done. Quitting the app part-way leaves one behind, so those older than
//! [`LEFT_BEHIND`] are cleared before the first message.

use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Once};
use std::time::Duration;

use adk_rust::prelude::Tool;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout};

use super::command;
use super::desk::{Desk, NAME};
use crate::agents::MAX_TURNS;
use crate::context::Turn;
use crate::error::AiError;
use crate::event::{Problem, Usage};
use crate::usage::{Call, Meter, PLAN};

const ASKED: Duration = Duration::from_secs(150);
const LEFT_BEHIND: Duration = Duration::from_secs(24 * 60 * 60);
const ROOM: &str = "memoire-claude-";

#[derive(Debug)]
pub struct Failure {
    pub problem: Problem,
    pub message: String,
}

impl Failure {
    fn other(what: impl std::fmt::Display) -> Self {
        Self {
            problem: Problem::Other,
            message: format!("Claude Code stopped: {what}"),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Ending {
    Answered(String),
    OutOfTurns,
}

struct Live {
    _child: Child,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    desk: Desk,
    room: TempDir,
    model: String,
}

fn sweep(dir: &Path, older: Duration) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let ours = entry.file_name().to_string_lossy().starts_with(ROOM);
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

fn furnish(desk: &Desk, system: &str) -> std::io::Result<TempDir> {
    static SWEPT: Once = Once::new();
    SWEPT.call_once(|| sweep(&std::env::temp_dir(), LEFT_BEHIND));
    let room = tempfile::Builder::new().prefix(ROOM).tempdir()?;
    std::fs::create_dir(room.path().join("empty"))?;
    std::fs::write(room.path().join("system.md"), system)?;
    std::fs::write(room.path().join("tools.json"), desk.config().to_string())?;
    Ok(room)
}

impl Live {
    async fn open(
        program: &Path,
        model: &str,
        system: &str,
        tools: Vec<Arc<dyn Tool>>,
    ) -> Result<Self, Failure> {
        let desk = Desk::open(tools).await.map_err(Failure::other)?;
        let room = furnish(&desk, system).map_err(Failure::other)?;
        let errors =
            std::fs::File::create(room.path().join("errors.txt")).map_err(Failure::other)?;
        let mut command = command(program);
        command
            .args(["-p", "--verbose", "--include-partial-messages"])
            .args(["--input-format", "stream-json"])
            .args(["--output-format", "stream-json"])
            .args(["--model", model])
            .args(["--max-turns", &MAX_TURNS.to_string()])
            .args(["--tools", "", "--restricted", "--disable-slash-commands"])
            .args(["--setting-sources", "", "--no-session-persistence"])
            .args(["--permission-prompts", "none", "--strict-mcp-config"])
            .arg("--mcp-config")
            .arg(room.path().join("tools.json"))
            .arg("--system-prompt-file")
            .arg(room.path().join("system.md"));
        let names = desk.names();
        if !names.is_empty() {
            command.arg("--allowedTools").arg(names.join(","));
        }
        let mut child = command
            .current_dir(room.path().join("empty"))
            .stdin(Stdio::piped())
            .stderr(errors)
            .spawn()
            .map_err(Failure::other)?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(Failure::other("it can't be spoken to"));
        };
        Ok(Self {
            _child: child,
            stdin,
            lines: BufReader::new(stdout).lines(),
            desk,
            room,
            model: model.to_string(),
        })
    }

    fn last_words(&self) -> String {
        let said = std::fs::read_to_string(self.room.path().join("errors.txt")).unwrap_or_default();
        let last = said.lines().rev().find(|line| !line.trim().is_empty());
        last.unwrap_or("it closed without a word").to_string()
    }

    async fn say(
        &mut self,
        text: &str,
        quiet: Duration,
        meter: &Meter,
        mut heard: impl FnMut(&str),
    ) -> Result<Ending, Failure> {
        let message = json!({ "type": "user", "message": { "role": "user", "content": text } });
        let sent = async {
            self.stdin
                .write_all(format!("{message}\n").as_bytes())
                .await?;
            self.stdin.flush().await
        };
        match tokio::time::timeout(quiet, sent).await {
            Ok(Ok(())) => {}
            Ok(Err(_)) => return Err(Failure::other(self.last_words())),
            Err(_) => return Err(went_quiet()),
        }
        let mut reply = Reply::new(&self.model);
        loop {
            let Ok(next) = tokio::time::timeout(quiet, self.lines.next_line()).await else {
                if self.desk.is_busy() {
                    continue;
                }
                return Err(went_quiet());
            };
            let line = match next {
                Ok(Some(line)) => line,
                Ok(None) => return Err(Failure::other(self.last_words())),
                Err(error) => return Err(Failure::other(error)),
            };
            let Ok(event) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if let Some(ending) = reply.hear(&event, meter, &mut heard)? {
                return Ok(ending);
            }
        }
    }
}

fn went_quiet() -> Failure {
    Failure {
        problem: Problem::ClaudeBusy,
        message: "Claude stopped answering.".into(),
    }
}

struct Reply {
    model: String,
    label: String,
    planned: bool,
    call: Option<Call>,
    spoke: bool,
    fault: String,
}

impl Reply {
    fn new(model: &str) -> Self {
        Self {
            model: model.to_string(),
            label: format!("claude-code/{model}"),
            planned: false,
            call: None,
            spoke: false,
            fault: String::new(),
        }
    }

    fn hear(
        &mut self,
        event: &Value,
        meter: &Meter,
        heard: &mut impl FnMut(&str),
    ) -> Result<Option<Ending>, Failure> {
        if event["parent_tool_use_id"].is_string() {
            return Ok(None);
        }
        match event["type"].as_str().unwrap_or_default() {
            "system" if event["subtype"] == "init" => self.look_over(event)?,
            "stream_event" => self.stream(&event["event"], meter, heard),
            "assistant" => {
                if let Some(fault) = event["error"].as_str() {
                    self.fault = fault.to_string();
                }
            }
            "result" => return self.end(event).map(Some),
            _ => {}
        }
        Ok(None)
    }

    fn look_over(&mut self, init: &Value) -> Result<(), Failure> {
        let own = format!("mcp__{NAME}__");
        let tools = init["tools"].as_array().ok_or_else(|| {
            Failure::other("it didn't say what it can use. Update Claude Code, then try again")
        })?;
        let ours = |tool: &Value| tool.as_str().is_some_and(|tool| tool.starts_with(&own));
        if !tools.iter().all(ours) {
            return Err(Failure::other("it has tools Memoire doesn't allow"));
        }
        let servers = init["mcp_servers"].as_array();
        let lost = |server: &Value| server["name"] == NAME && server["status"] == "failed";
        if servers.is_some_and(|servers| servers.iter().any(lost)) {
            return Err(Failure::other("it couldn't reach Memoire's tools"));
        }
        self.planned = init["apiKeySource"] == "none";
        if self.planned {
            self.label = format!("{PLAN}{}", self.model);
        }
        Ok(())
    }

    fn stream(&mut self, event: &Value, meter: &Meter, heard: &mut impl FnMut(&str)) {
        match event["type"].as_str().unwrap_or_default() {
            "message_start" => self.call = Some(meter.call(&self.label)),
            "content_block_start" if event["content_block"]["type"] == "text" && self.spoke => {
                heard("\n\n");
            }
            "content_block_delta" => {
                if let Some(text) = event["delta"]["text"].as_str().filter(|t| !t.is_empty()) {
                    self.spoke = true;
                    heard(text);
                }
            }
            "message_delta" => {
                if let Some(mut call) = self.call.take() {
                    call.report(used(&event["usage"], self.planned));
                }
            }
            _ => {}
        }
    }

    fn end(&self, result: &Value) -> Result<Ending, Failure> {
        if result["subtype"] == "error_max_turns" {
            return Ok(Ending::OutOfTurns);
        }
        let text = result["result"].as_str().unwrap_or_default().to_string();
        if result["is_error"] == true || result["subtype"] != "success" {
            return Err(failure(&self.fault, &text));
        }
        Ok(Ending::Answered(text))
    }
}

fn used(usage: &Value, planned: bool) -> Usage {
    let n = |path: &str| usage.pointer(path).and_then(Value::as_u64).unwrap_or(0);
    let cached = n("/cache_read_input_tokens");
    let call = if planned {
        Usage::planned_call()
    } else {
        Usage::call(None)
    };
    Usage {
        input: n("/input_tokens") + n("/cache_creation_input_tokens") + cached,
        output: n("/output_tokens"),
        cached,
        reasoning: n("/output_tokens_details/thinking_tokens"),
        ..call
    }
}

fn failure(fault: &str, text: &str) -> Failure {
    let lower = text.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    let problem = match fault {
        "authentication_failed" | "oauth_org_not_allowed" => Problem::SignIn,
        "billing_error" | "rate_limit" => Problem::PlanLimit,
        "server_error" | "overloaded" => Problem::ClaudeBusy,
        _ if says(&["unable to connect", "connection error", "enotfound"]) => {
            Problem::ClaudeOffline
        }
        _ => Problem::Other,
    };
    let message = if text.is_empty() {
        "Claude Code stopped without saying why.".to_string()
    } else {
        text.to_string()
    };
    Failure { problem, message }
}

pub struct Message<'a> {
    pub program: &'a Path,
    pub model: &'a str,
    pub system: &'a str,
    pub context: String,
    pub earlier: Vec<Turn>,
    pub text: String,
    pub quiet: Duration,
}

fn whole(context: &str, earlier: &[Turn], text: &str) -> String {
    let mut whole = format!("{context}\n\n");
    if !earlier.is_empty() {
        whole.push_str("What you and the writer have said so far:\n\n");
    }
    for Turn { asked, answered } in earlier {
        whole.push_str(&format!("Writer: {asked}\nYou: {answered}\n\n"));
    }
    whole.push_str("The writer says now:\n\n");
    whole.push_str(text);
    whole
}

pub async fn say(
    message: Message<'_>,
    tools: Vec<Arc<dyn Tool>>,
    meter: &Meter,
    heard: impl FnMut(&str),
) -> Result<Ending, Failure> {
    let text = whole(&message.context, &message.earlier, &message.text);
    let mut live = Live::open(message.program, message.model, message.system, tools).await?;
    live.say(&text, message.quiet, meter, heard).await
}

pub async fn ask(
    program: &Path,
    model: &str,
    meter: &Meter,
    system: &str,
    message: &str,
) -> Result<String, AiError> {
    let failed = |failure: Failure| match failure.problem {
        Problem::SignIn => AiError::SignedOut,
        _ => AiError::Claude(failure.message),
    };
    let mut live = Live::open(program, model, system, Vec::new())
        .await
        .map_err(failed)?;
    match live.say(message, ASKED, meter, |_| {}).await {
        Ok(Ending::Answered(answer)) => Ok(answer),
        Ok(Ending::OutOfTurns) => Err(AiError::Unreadable),
        Err(failure) => Err(failed(failure)),
    }
}

#[cfg(all(test, unix))]
mod tests;
