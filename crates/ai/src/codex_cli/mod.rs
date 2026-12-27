//! OpenAI Codex, the program, run as OpenAI published it. (The story codex is
//! `memoire_core::codex`; the two have nothing to do with each other.)
//!
//! It is spoken to through its `app-server`: a line of JSON for each message,
//! over its own input and output. That one pipe tells whether it's signed in,
//! starts its sign-in, streams answers and asks for the companion's tools.
//! Codex keeps the login itself; Memoire never reads it. OpenAI allows this for
//! local and open-source apps, not for commercial or hosted ones.
//!
//! What keeps it from the writer's files is `isolatedDynamicTools`: a thread
//! with none of its own tools, MCP servers, hooks or `AGENTS.md`, that isn't
//! kept. Codex says whether it did so. [`check`] asks before anything is sent,
//! and one that can't is too old; no version number is trusted instead.
//!
//! Installed with npm, Codex is a script that starts the real program, and
//! stopping the script leaves that running. So it gets a process group of its
//! own and [`Leash`] ends all of it.

pub(crate) mod talk;

use std::path::Path;
use std::process::Stdio;

use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout};

use crate::error::AiError;
use crate::local::{self, ANSWERS, Finder, Model, SIGN_IN, Status};
pub use talk::ask;

pub(crate) static FINDER: Finder = Finder::new(
    if cfg!(windows) {
        &["codex.exe", "codex.cmd"]
    } else {
        &["codex"]
    },
    "codex",
    &["/Applications/Codex.app/Contents/Resources"],
);

const PLANS: [&str; 8] = [
    "free",
    "go",
    "plus",
    "pro",
    "team",
    "business",
    "enterprise",
    "edu",
];

struct Leash(Option<u32>);

impl Drop for Leash {
    fn drop(&mut self) {
        let Some(id) = self.0 else { return };
        #[cfg(unix)]
        if let Some(group) = i32::try_from(id)
            .ok()
            .and_then(rustix::process::Pid::from_raw)
        {
            let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let _ = std::process::Command::new("taskkill")
                .args(["/T", "/F", "/PID", &id.to_string()])
                .creation_flags(0x0800_0000)
                .spawn();
        }
    }
}

struct Link {
    _leash: Leash,
    _child: Child,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    room: TempDir,
    asked: u64,
}

fn failed(what: impl std::fmt::Display) -> AiError {
    AiError::Local(format!("OpenAI Codex didn't answer: {what}"))
}

impl Link {
    async fn open(program: &Path) -> Result<Self, AiError> {
        let room = local::room().map_err(failed)?;
        let errors = std::fs::File::create(room.path().join("errors.txt")).map_err(failed)?;
        let mut command = local::command(program);
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command
            .arg("app-server")
            .current_dir(room.path().join("empty"))
            .stdin(Stdio::piped())
            .stderr(errors)
            .spawn()
            .map_err(failed)?;
        let leash = Leash(child.id());
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(failed("it can't be spoken to"));
        };
        let mut link = Self {
            _leash: leash,
            _child: child,
            stdin,
            lines: BufReader::new(stdout).lines(),
            room,
            asked: 0,
        };
        let us = json!({
            "clientInfo": {
                "name": "memoire",
                "title": "Memoire",
                "version": env!("CARGO_PKG_VERSION"),
            },
            "capabilities": { "experimentalApi": true, "requestAttestation": false },
        });
        link.request("initialize", us).await?;
        link.send(&json!({ "method": "initialized" })).await?;
        Ok(link)
    }

    async fn send(&mut self, message: &Value) -> Result<(), AiError> {
        let sent = async {
            self.stdin
                .write_all(format!("{message}\n").as_bytes())
                .await?;
            self.stdin.flush().await
        };
        match tokio::time::timeout(ANSWERS, sent).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err(failed(local::last_words(&self.room))),
            Err(_) => Err(failed("it took too long")),
        }
    }

    async fn ask(&mut self, method: &str, params: Value) -> Result<u64, AiError> {
        self.asked += 1;
        let id = self.asked;
        self.send(&json!({ "id": id, "method": method, "params": params }))
            .await?;
        Ok(id)
    }

    async fn next(&mut self) -> Result<Value, AiError> {
        loop {
            let line = self.lines.next_line().await.map_err(failed)?;
            let line = line.ok_or_else(|| failed(local::last_words(&self.room)))?;
            if let Ok(message) = serde_json::from_str(&line) {
                return Ok(message);
            }
        }
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value, AiError> {
        let id = self.ask(method, params).await?;
        let answer = async {
            loop {
                let mut message = self.next().await?;
                if message["id"] != id || message["method"].is_string() {
                    continue;
                }
                if let Some(error) = message.get("error") {
                    return Err(failed(error["message"].as_str().unwrap_or("it refused")));
                }
                return Ok(message["result"].take());
            }
        };
        tokio::time::timeout(ANSWERS, answer)
            .await
            .map_err(|_| failed("it took too long"))?
    }

    async fn isolated(
        &mut self,
        model: &str,
        system: &str,
        tools: Vec<Value>,
    ) -> Result<Option<Value>, AiError> {
        let mut params = json!({
            "isolatedDynamicTools": true,
            "ephemeral": true,
            "environments": [],
            "dynamicTools": tools,
            "baseInstructions": system,
            "developerInstructions": "",
            "modelProvider": "openai",
            "approvalPolicy": "never",
            "sandbox": "read-only",
            "cwd": self.room.path().join("empty"),
        });
        if !model.is_empty() {
            params["model"] = model.into();
        }
        let thread = self.request("thread/start", params).await?;
        Ok((thread["isolatedDynamicTools"] == true).then_some(thread))
    }
}

enum Account {
    Plan {
        email: Option<String>,
        plan: Option<String>,
    },
    Key,
    None,
    Other,
}

fn account(answer: &Value) -> Account {
    let account = &answer["account"];
    let text = |key: &str| account[key].as_str().map(str::to_string);
    match account["type"].as_str() {
        Some("chatgpt") => Account::Plan {
            email: text("email"),
            plan: Some(
                text("planType")
                    .filter(|plan| PLANS.contains(&plan.as_str()))
                    .unwrap_or_else(|| "ChatGPT".into()),
            ),
        },
        Some("apiKey") => Account::Key,
        Some(_) => Account::Other,
        None => Account::None,
    }
}

fn models(answer: &Value) -> Vec<Model> {
    let listed = answer["data"].as_array().into_iter().flatten();
    listed
        .filter(|model| model["hidden"] != true)
        .filter_map(|model| {
            let id = model["model"].as_str()?;
            Some(Model {
                id: id.to_string(),
                name: model["displayName"].as_str().unwrap_or(id).to_string(),
                about: model["description"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            })
        })
        .collect()
}

pub(crate) async fn check(program: &Path) -> Result<Status, AiError> {
    let mut link = Link::open(program).await?;
    if link.isolated("", "", Vec::new()).await?.is_none() {
        return Ok(Status::Old);
    }
    let said = link.request("account/read", json!({})).await?;
    let (email, plan) = match account(&said) {
        Account::Plan { email, plan } => (email, plan),
        Account::Key => (Some("With your OpenAI API key".into()), None),
        Account::None => return Ok(Status::SignedOut),
        Account::Other => {
            return Err(AiError::Local(
                "It's signed in to another service. Memoire needs it signed in with ChatGPT or \
                 an OpenAI API key."
                    .into(),
            ));
        }
    };
    let listed = link.request("model/list", json!({})).await;
    Ok(Status::Ready {
        email,
        plan,
        models: listed.map(|said| models(&said)).unwrap_or_default(),
    })
}

pub(crate) async fn sign_in(
    program: &Path,
    mut page: impl FnMut(String) + Send,
) -> Result<(), AiError> {
    let mut link = Link::open(program).await?;
    let asked = json!({ "type": "chatgpt" });
    let login = link.request("account/login/start", asked).await?;
    let url = login["authUrl"].as_str().unwrap_or_default();
    if !local::on_own_page(url, &["openai.com", "chatgpt.com"]) {
        return Err(failed("it gave no sign-in page"));
    }
    page(url.to_string());
    let finished = async {
        loop {
            let message = link.next().await?;
            let done = &message["params"];
            if message["method"] != "account/login/completed" || done["loginId"] != login["loginId"]
            {
                continue;
            }
            if done["success"] == true {
                return Ok(());
            }
            let why = done["error"].as_str().unwrap_or_default();
            return Err(AiError::Local(if why.is_empty() {
                "Signing in didn't finish. Try again.".into()
            } else {
                why.to_string()
            }));
        }
    };
    tokio::time::timeout(SIGN_IN, finished)
        .await
        .map_err(|_| AiError::Local("Signing in took too long. Try again.".into()))?
}
