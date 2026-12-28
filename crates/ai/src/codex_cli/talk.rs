//! Talking with OpenAI Codex: a process for each message, told the page and the
//! last turns of the talk, and one-off questions ([`ask`]). It remembers
//! nothing itself; what it knows is what the UI sends along.
//!
//! The thread is an isolated one or nothing is sent. Still, anything Codex
//! starts beyond thinking, talking and the companion's tools ends the talk, and
//! so does any other request it makes.
//!
//! When it can't get through, Codex tries again and says so each time. That
//! isn't an answer: it neither ends the wait for one nor counts as progress,
//! and after [`TRIES`] in a row the talk ends with the reason.

use std::path::Path;
use std::sync::Arc;

use adk_rust::prelude::Tool;
use serde_json::{Value, json};
use tokio::time::Instant;

use super::{Account, Link, account};
use crate::agents::MAX_TURNS;
use crate::error::AiError;
use crate::event::{Problem, Usage};
use crate::local::{self, ASKED, Ending, Failure, Heard, Local, Message};
use crate::usage::{CODEX_PLAN, Call, Meter};

const TRIES: u32 = 6;
const ALLOWED: [&str; 5] = [
    "userMessage",
    "agentMessage",
    "reasoning",
    "dynamicToolCall",
    "contextCompaction",
];

fn stopped(what: impl std::fmt::Display) -> Failure {
    Failure::stopped(Local::Codex, what)
}

fn unheard(error: AiError) -> Failure {
    Failure {
        problem: Problem::Other,
        message: error.to_string(),
    }
}

fn failure(error: &Value) -> Failure {
    let info = &error["codexErrorInfo"];
    let (kind, status) = match info {
        Value::String(kind) => (kind.as_str(), None),
        Value::Object(kinds) => kinds.iter().next().map_or(("", None), |(kind, more)| {
            (kind.as_str(), more["httpStatusCode"].as_u64())
        }),
        _ => ("", None),
    };
    let problem = match (kind, status) {
        ("unauthorized", _) | (_, Some(401)) => Problem::CodexSignIn,
        (
            "usageLimitExceeded"
            | "sessionBudgetExceeded"
            | "apiKeySpendLimitExceeded"
            | "projectSpendLimitExceeded"
            | "organizationSpendLimitExceeded",
            _,
        ) => Problem::CodexLimit,
        ("serverOverloaded" | "rateLimitExceeded" | "internalServerError", _)
        | (_, Some(408 | 429 | 500..=599)) => Problem::CodexBusy,
        (
            "httpConnectionFailed"
            | "responseStreamConnectionFailed"
            | "responseStreamDisconnected"
            | "responseTooManyFailedAttempts",
            None,
        ) => Problem::CodexOffline,
        _ => Problem::Other,
    };
    let message = error["message"].as_str().filter(|text| !text.is_empty());
    Failure {
        problem,
        message: message
            .unwrap_or("OpenAI Codex stopped without saying why.")
            .to_string(),
    }
}

fn used(usage: &Value, planned: bool) -> Usage {
    let n = |key: &str| usage[key].as_u64().unwrap_or(0);
    let call = if planned {
        Usage::planned_call()
    } else {
        Usage::call(None)
    };
    Usage {
        input: n("inputTokens"),
        output: n("outputTokens"),
        cached: n("cachedInputTokens"),
        reasoning: n("reasoningOutputTokens"),
        ..call
    }
}

struct Reply<'a> {
    meter: &'a Meter,
    label: String,
    planned: bool,
    call: Option<Call>,
    calls: u32,
    goes_on: bool,
    speaking: String,
    said: String,
    tries: u32,
    trouble: Option<Failure>,
}

impl<'a> Reply<'a> {
    fn new(meter: &'a Meter, model: &str, planned: bool) -> Self {
        let label = if planned {
            format!("{CODEX_PLAN}{model}")
        } else {
            format!("openai-codex/{model}")
        };
        Self {
            call: Some(meter.call(&label)),
            meter,
            label,
            planned,
            calls: 0,
            goes_on: false,
            speaking: String::new(),
            said: String::new(),
            tries: 0,
            trouble: None,
        }
    }

    fn count(&mut self, usage: &Value) -> bool {
        let open = self.call.take();
        let mut call = open.unwrap_or_else(|| self.meter.call(&self.label));
        call.report(used(usage, self.planned));
        self.calls += 1;
        if !std::mem::take(&mut self.goes_on) {
            return self.calls > MAX_TURNS;
        }
        if self.calls >= MAX_TURNS {
            return true;
        }
        self.call = Some(self.meter.call(&self.label));
        false
    }

    fn hear(
        &mut self,
        event: &Value,
        heard: &mut impl FnMut(Heard<'_>),
    ) -> Result<Option<Ending>, Failure> {
        let params = &event["params"];
        match event["method"].as_str().unwrap_or_default() {
            "item/started" => {
                let kind = params["item"]["type"].as_str().unwrap_or_default();
                if !ALLOWED.contains(&kind) {
                    return Err(stopped("it tried something Memoire doesn't allow"));
                }
            }
            "item/agentMessage/delta" => {
                let id = params["itemId"].as_str().unwrap_or_default();
                let text = params["delta"].as_str().unwrap_or_default();
                if text.is_empty() {
                    return Ok(None);
                }
                if self.speaking != id {
                    if !self.speaking.is_empty() {
                        heard(Heard::Said("\n\n"));
                    }
                    self.speaking = id.to_string();
                }
                heard(Heard::Said(text));
            }
            "item/reasoning/summaryPartAdded" => heard(Heard::Thought("\n\n")),
            "item/reasoning/summaryTextDelta" => {
                heard(Heard::Thought(params["delta"].as_str().unwrap_or_default()));
            }
            "item/completed" if params["item"]["type"] == "agentMessage" => {
                self.said = params["item"]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
            }
            "thread/tokenUsage/updated" => {
                if self.count(&params["tokenUsage"]["last"]) {
                    return Ok(Some(Ending::OutOfTurns));
                }
            }
            "error" => {
                self.tries += 1;
                let trouble = failure(&params["error"]);
                if self.tries >= TRIES {
                    return Err(trouble);
                }
                self.trouble = Some(trouble);
            }
            "turn/completed" => {
                let turn = &params["turn"];
                return match turn["status"].as_str() {
                    Some("completed") => Ok(Some(Ending::Answered(std::mem::take(&mut self.said)))),
                    Some("failed") => Err(failure(&turn["error"])),
                    _ => Err(stopped("it was interrupted")),
                };
            }
            _ => {}
        }
        Ok(None)
    }

    fn gets_on(&mut self, event: &Value) -> bool {
        let method = event["method"].as_str().unwrap_or_default();
        let gets_on = method.starts_with("item/") || method == "thread/tokenUsage/updated";
        if gets_on {
            self.tries = 0;
            self.trouble = None;
        }
        gets_on
    }

    fn went_quiet(&mut self) -> Failure {
        self.trouble.take().unwrap_or_else(|| Failure {
            problem: Problem::CodexBusy,
            message: "OpenAI Codex stopped answering.".into(),
        })
    }
}

pub(crate) async fn say(
    message: Message<'_>,
    tools: Vec<Arc<dyn Tool>>,
    meter: &Meter,
    mut heard: impl FnMut(Heard<'_>),
) -> Result<Ending, Failure> {
    let mut link = Link::open(message.program).await.map_err(unheard)?;
    let said = link.request("account/read", json!({})).await;
    let planned = match account(&said.map_err(unheard)?) {
        Account::Plan { .. } => true,
        Account::Key => false,
        Account::None | Account::Other => {
            return Err(Failure {
                problem: Problem::CodexSignIn,
                message: AiError::SignedOut(Local::Codex).to_string(),
            });
        }
    };
    let offered = tools
        .iter()
        .map(|tool| {
            let mut tool = local::described(tool);
            tool["type"] = "function".into();
            tool
        })
        .collect();
    let thread = link
        .isolated(message.model, message.system, offered)
        .await
        .map_err(unheard)?
        .ok_or_else(|| stopped("it can't keep to Memoire's tools. Update it, then try again"))?;
    let turn = json!({
        "threadId": thread["thread"]["id"],
        "input": [{ "type": "text", "text": message.whole(), "text_elements": [] }],
        "summary": "auto",
    });
    let turn = link.ask("turn/start", turn).await.map_err(unheard)?;

    let model = thread["model"].as_str().unwrap_or(message.model);
    let mut reply = Reply::new(meter, model, planned);
    let mut give_up = Instant::now() + message.quiet;
    loop {
        let Ok(event) = tokio::time::timeout_at(give_up, link.next()).await else {
            return Err(reply.went_quiet());
        };
        let event = event.map_err(unheard)?;
        match (event.get("id"), event["method"].as_str()) {
            (Some(id), Some("item/tool/call")) => {
                let asked = &event["params"];
                let name = asked["tool"].as_str().unwrap_or_default();
                let (text, worked) = local::use_tool(&tools, name, &asked["arguments"]).await;
                let answer = json!({ "id": id, "result": {
                    "success": worked,
                    "contentItems": [{ "type": "inputText", "text": text }],
                }});
                link.send(&answer).await.map_err(unheard)?;
                reply.goes_on = true;
                give_up = Instant::now() + message.quiet;
                continue;
            }
            (Some(_), Some(_)) => {
                return Err(stopped("it asked for something Memoire doesn't allow"));
            }
            (Some(id), None) if *id == turn && event["error"].is_object() => {
                return Err(failure(&event["error"]));
            }
            _ => {}
        }
        if reply.gets_on(&event) {
            give_up = Instant::now() + message.quiet;
        }
        if let Some(ending) = reply.hear(&event, &mut heard)? {
            return Ok(ending);
        }
    }
}

pub async fn ask(
    program: &Path,
    model: &str,
    meter: &Meter,
    system: &str,
    message: &str,
) -> Result<String, AiError> {
    let message = Message {
        program,
        model,
        system,
        context: String::new(),
        earlier: Vec::new(),
        text: message.to_string(),
        quiet: ASKED,
    };
    match say(message, Vec::new(), meter, |_| {}).await {
        Ok(Ending::Answered(answer)) => Ok(answer),
        Ok(Ending::OutOfTurns) => Err(AiError::Unreadable),
        Err(failure) => Err(match failure.problem {
            Problem::CodexSignIn => AiError::SignedOut(Local::Codex),
            _ => AiError::Local(failure.message),
        }),
    }
}

#[cfg(all(test, unix))]
mod tests;
