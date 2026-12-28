//! Talking with Claude Code: a process for each message, told the page and the
//! last turns of the talk, and one-off questions ([`ask`]). It remembers
//! nothing itself; what it knows is what the UI sends along.
//!
//! It runs with none of its own tools, none of the writer's settings, plugins
//! or `CLAUDE.md`, in an empty folder, and keeps no transcript. What it says it
//! can use is checked before its answer is: anything but the companion's tools
//! ends the talk.
//!
//! Its thinking comes empty unless it's asked for ([`SHARE_THINKING`]), and then
//! as a summary. It is asked with a setting, as a version too old to know one
//! passes over it, where an unknown switch would stop it.

use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use adk_rust::prelude::Tool;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout};

use super::command;
use super::desk::{Desk, NAME};
use crate::agents::MAX_TURNS;
use crate::error::AiError;
use crate::event::{Problem, Usage};
use crate::local::{self, ASKED, Ending, Failure, Heard, Local, Message};
use crate::usage::{Call, Meter, PLAN};

const SHARE_THINKING: &str = r#"{"showThinkingSummaries":true}"#;

fn stopped(what: impl std::fmt::Display) -> Failure {
    Failure::stopped(Local::Claude, what)
}

struct Live {
    _child: Child,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    desk: Desk,
    room: TempDir,
    model: String,
}

fn furnish(desk: &Desk, system: &str) -> std::io::Result<TempDir> {
    let room = local::room()?;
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
        let desk = Desk::open(tools).await.map_err(stopped)?;
        let room = furnish(&desk, system).map_err(stopped)?;
        let errors = std::fs::File::create(room.path().join("errors.txt")).map_err(stopped)?;
        let mut command = command(program);
        command
            .args(["-p", "--verbose", "--include-partial-messages"])
            .args(["--input-format", "stream-json"])
            .args(["--output-format", "stream-json"])
            .args(["--model", model])
            .args(["--max-turns", &MAX_TURNS.to_string()])
            .args(["--tools", "", "--restricted", "--disable-slash-commands"])
            .args(["--setting-sources", "", "--no-session-persistence"])
            .args(["--settings", SHARE_THINKING])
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
            .map_err(stopped)?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(stopped("it can't be spoken to"));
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

    async fn say(
        &mut self,
        text: &str,
        quiet: Duration,
        meter: &Meter,
        mut heard: impl FnMut(Heard<'_>),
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
            Ok(Err(_)) => return Err(stopped(local::last_words(&self.room))),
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
                Ok(None) => return Err(stopped(local::last_words(&self.room))),
                Err(error) => return Err(stopped(error)),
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
        heard: &mut impl FnMut(Heard<'_>),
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
            stopped("it didn't say what it can use. Update Claude Code, then try again")
        })?;
        let ours = |tool: &Value| tool.as_str().is_some_and(|tool| tool.starts_with(&own));
        if !tools.iter().all(ours) {
            return Err(stopped("it has tools Memoire doesn't allow"));
        }
        let servers = init["mcp_servers"].as_array();
        let lost = |server: &Value| server["name"] == NAME && server["status"] == "failed";
        if servers.is_some_and(|servers| servers.iter().any(lost)) {
            return Err(stopped("it couldn't reach Memoire's tools"));
        }
        self.planned = init["apiKeySource"] == "none";
        if self.planned {
            self.label = format!("{PLAN}{}", self.model);
        }
        Ok(())
    }

    fn stream(&mut self, event: &Value, meter: &Meter, heard: &mut impl FnMut(Heard<'_>)) {
        match event["type"].as_str().unwrap_or_default() {
            "message_start" => self.call = Some(meter.call(&self.label)),
            "content_block_start" if event["content_block"]["type"] == "text" && self.spoke => {
                heard(Heard::Said("\n\n"));
            }
            "content_block_start" if event["content_block"]["type"] == "thinking" => {
                heard(Heard::Thought("\n\n"));
            }
            "content_block_delta" => {
                if let Some(text) = event["delta"]["thinking"]
                    .as_str()
                    .filter(|t| !t.is_empty())
                {
                    heard(Heard::Thought(text));
                }
                if let Some(text) = event["delta"]["text"].as_str().filter(|t| !t.is_empty()) {
                    self.spoke = true;
                    heard(Heard::Said(text));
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

pub(crate) async fn say(
    message: Message<'_>,
    tools: Vec<Arc<dyn Tool>>,
    meter: &Meter,
    heard: impl FnMut(Heard<'_>),
) -> Result<Ending, Failure> {
    let text = message.whole();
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
        Problem::SignIn => AiError::SignedOut(Local::Claude),
        _ => AiError::Local(failure.message),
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
