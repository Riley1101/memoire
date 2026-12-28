//! A shell script stands in for OpenAI Codex: it writes down what it was told
//! and answers each request with lines like the real one's (0.180).

use super::*;
use crate::codex_cli;
use crate::context::Turn;
use crate::local::Status;
use crate::runtime::runtime;
use crate::usage::Job;
use adk_rust::prelude::FunctionTool;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;
use tempfile::TempDir;

const PLAN: &str =
    r#"{"id":2,"result":{"account":{"type":"chatgpt","email":"a@b.c","planType":"plus"}}}"#;
const THREAD: &str =
    r#"{"id":3,"result":{"isolatedDynamicTools":true,"model":"gpt-x","thread":{"id":"t"}}}"#;
const USED: &str = r#"{"method":"thread/tokenUsage/updated","params":{"tokenUsage":{"last":{"inputTokens":100,"cachedInputTokens":40,"outputTokens":7,"reasoningOutputTokens":2}}}}"#;
const ANSWER: &str = r#"{"id":4,"result":{"turn":{"id":"u"}}}
{"method":"item/started","params":{"item":{"type":"agentMessage","id":"m"}}}
{"method":"item/agentMessage/delta","params":{"itemId":"m","delta":"Hel"}}
{"method":"item/agentMessage/delta","params":{"itemId":"m","delta":"lo."}}
{"method":"item/completed","params":{"item":{"type":"agentMessage","id":"m","text":"Hello."}}}"#;
const DONE: &str = r#"{"method":"turn/completed","params":{"turn":{"status":"completed"}}}"#;
const CALL: &str =
    r#"{"id":0,"method":"item/tool/call","params":{"tool":"echo","arguments":{"a":1}}}"#;

struct Stand {
    dir: TempDir,
    program: PathBuf,
}

impl Stand {
    fn new(account: &str, thread: &str, answers: &str, after: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("codex");
        let at = dir.path().display();
        for (file, text) in [
            ("account", account),
            ("thread", thread),
            ("answers", answers),
            ("after", after),
        ] {
            std::fs::write(dir.path().join(file), format!("{text}\n")).unwrap();
        }
        let script = format!(
            r#"#!/bin/sh
while read -r line; do
  printf '%s\n' "$line" >> '{at}/told'
  id=${{line#*:}}; id=${{id%%,*}}
  case "$line" in
    *'"method":"initialize"'*) echo '{{"id":1,"result":{{}}}}' ;;
    *'"method":"account/read"'*) sed "s/\"id\":[234],/\"id\":$id,/" '{at}/account' ;;
    *'"method":"thread/start"'*) sed "s/\"id\":[234],/\"id\":$id,/" '{at}/thread' ;;
    *'"method":"turn/start"'*) sed "s/\"id\":[234],/\"id\":$id,/" '{at}/answers' ;;
    *'"contentItems"'*) cat '{at}/after' ;;
  esac
done
"#
        );
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self { dir, program }
    }

    fn told(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("told")).unwrap_or_default()
    }

    fn message(&self) -> Message<'_> {
        Message {
            program: &self.program,
            model: "",
            system: "Be kind.",
            context: "The page.".into(),
            earlier: vec![Turn {
                asked: "Who is she?".into(),
                answered: "Mara.".into(),
            }],
            text: "Hi".into(),
            quiet: Duration::from_millis(1_500),
        }
    }

    fn say(&self, tools: Vec<Arc<dyn Tool>>, meter: &Meter) -> (Result<Ending, Failure>, String) {
        let mut heard = String::new();
        let said = say(self.message(), tools, meter, |said| note(&mut heard, said));
        (runtime().block_on(said), heard)
    }

    fn fails(&self) -> Problem {
        self.say(Vec::new(), &meter()).0.unwrap_err().problem
    }
}

fn note(heard: &mut String, said: Heard<'_>) {
    match said {
        Heard::Said(text) => heard.push_str(text),
        Heard::Thought(text) if text.trim().is_empty() => {}
        Heard::Thought(text) => heard.push_str(&format!("({text})")),
    }
}

fn meter() -> Meter {
    Meter::new(Job::Draft, None)
}

fn echo(wait: Duration) -> Arc<dyn Tool> {
    Arc::new(FunctionTool::new(
        "echo",
        "Says it back.",
        move |_, args| async move {
            tokio::time::sleep(wait).await;
            Ok(args)
        },
    ))
}

#[test]
fn it_streams_the_answer_and_counts_it_on_the_plan() {
    let stand = Stand::new(PLAN, THREAD, &format!("{ANSWER}\n{USED}\n{DONE}"), "");
    let meter = meter();
    let (ending, heard) = stand.say(Vec::new(), &meter);
    assert_eq!(ending.unwrap(), Ending::Answered("Hello.".into()));
    assert_eq!(heard, "Hello.");
    let used = meter.total();
    assert_eq!((used.input, used.cached, used.output), (100, 40, 7));
    assert_eq!((used.calls, used.planned, used.unpriced), (1, 1, 0));
    let told = stand.told();
    for part in [
        r#""isolatedDynamicTools":true"#,
        r#""ephemeral":true"#,
        r#""baseInstructions":"Be kind.""#,
        "The page.",
        "Writer: Who is she?",
    ] {
        assert!(told.contains(part), "{part}: {told}");
    }
    assert!(
        !told.contains(r#""model":"#),
        "the model is Codex's to pick"
    );
}

#[test]
fn its_thinking_is_kept_apart_from_what_it_says() {
    let thinking = r#"{"method":"item/reasoning/summaryPartAdded","params":{"itemId":"r","summaryIndex":0}}
{"method":"item/reasoning/summaryTextDelta","params":{"itemId":"r","summaryIndex":0,"delta":"Greet them."}}"#;
    let answers = format!("{thinking}\n{ANSWER}\n{USED}\n{DONE}");
    let stand = Stand::new(PLAN, THREAD, &answers, "");
    let (ending, heard) = stand.say(Vec::new(), &meter());
    assert_eq!(ending.unwrap(), Ending::Answered("Hello.".into()));
    assert_eq!(heard, "(Greet them.)Hello.");
    assert!(stand.told().contains(r#""summary":"auto""#));
}

#[test]
fn it_uses_the_companions_tools_however_long_they_take() {
    let stand = Stand::new(
        PLAN,
        THREAD,
        &format!("{CALL}\n{USED}"),
        &format!("{ANSWER}\n{USED}\n{DONE}"),
    );
    let meter = meter();
    let slow = echo(Duration::from_secs(2));
    let (ending, _) = stand.say(vec![slow], &meter);
    assert_eq!(ending.unwrap(), Ending::Answered("Hello.".into()));
    assert_eq!((meter.total().calls, meter.total().unpriced), (2, 0));
    let told = stand.told();
    assert!(told.contains(r#""name":"echo""#) && told.contains(r#""success":true"#));
}

#[test]
fn a_request_codex_makes_by_itself_is_counted() {
    let answers = format!("{USED}\n{ANSWER}\n{USED}\n{DONE}");
    let stand = Stand::new(PLAN, THREAD, &answers, "");
    let meter = meter();
    stand.say(Vec::new(), &meter).0.unwrap();
    assert_eq!((meter.total().calls, meter.total().unpriced), (2, 0));
}

#[test]
fn it_stops_asking_for_tools_in_the_end() {
    let again = format!("{CALL}\n{USED}");
    let stand = Stand::new(PLAN, THREAD, &again, &again);
    let meter = meter();
    let (ending, _) = stand.say(vec![echo(Duration::ZERO)], &meter);
    assert_eq!(ending.unwrap(), Ending::OutOfTurns);
    assert_eq!(meter.total().calls, u64::from(MAX_TURNS));
}

#[test]
fn nothing_is_sent_unless_it_keeps_to_the_companions_tools() {
    let old = THREAD.replace("\"isolatedDynamicTools\":true,", "");
    let stand = Stand::new(PLAN, &old, ANSWER, "");
    let (ending, _) = stand.say(Vec::new(), &meter());
    assert!(ending.unwrap_err().message.contains("Update it"));
    assert!(!stand.told().contains("The page."));
    let status = runtime().block_on(codex_cli::check(&stand.program));
    assert_eq!(status.unwrap(), Status::Old);

    for tried in [
        r#"{"method":"item/started","params":{"item":{"type":"commandExecution"}}}"#,
        r#"{"id":9,"method":"item/commandExecution/requestApproval","params":{}}"#,
    ] {
        let stand = Stand::new(PLAN, THREAD, tried, "");
        let (ending, _) = stand.say(Vec::new(), &meter());
        assert!(ending.unwrap_err().message.contains("doesn't allow"));
    }
}

#[test]
fn signed_out_is_said_before_anything_is_sent() {
    let out = r#"{"id":2,"result":{"account":null}}"#;
    let stand = Stand::new(out, THREAD, ANSWER, "");
    assert_eq!(stand.fails(), Problem::CodexSignIn);
    assert!(!stand.told().contains("The page."));
}

#[test]
fn failures_are_named() {
    let failed = |info: &str| {
        let end = format!(
            r#"{{"method":"turn/completed","params":{{"turn":{{"status":"failed","error":{{"message":"x","codexErrorInfo":{info}}}}}}}}}"#
        );
        Stand::new(PLAN, THREAD, &end, "").fails()
    };
    assert_eq!(failed(r#""usageLimitExceeded""#), Problem::CodexLimit);
    assert_eq!(failed(r#""serverOverloaded""#), Problem::CodexBusy);
    let http =
        |status: &str| format!(r#"{{"httpConnectionFailed":{{"httpStatusCode":{status}}}}}"#);
    assert_eq!(failed(&http("401")), Problem::CodexSignIn);
    assert_eq!(failed(&http("503")), Problem::CodexBusy);
    assert_eq!(failed(&http("null")), Problem::CodexOffline);
    assert_eq!(failed(r#""badRequest""#), Problem::Other);
}

#[test]
fn trying_again_and_again_isnt_an_answer() {
    let trying = r#"{"method":"error","params":{"willRetry":true,"error":{"message":"Reconnecting","codexErrorInfo":{"responseStreamDisconnected":{"httpStatusCode":null}}}}}"#;
    let many = vec![trying; TRIES as usize].join("\n");
    let stand = Stand::new(PLAN, THREAD, &many, "");
    assert_eq!(stand.fails(), Problem::CodexOffline);
    let stand = Stand::new(PLAN, THREAD, trying, "");
    assert_eq!(stand.fails(), Problem::CodexOffline, "then silence");
    let stand = Stand::new(PLAN, THREAD, "", "");
    assert_eq!(stand.fails(), Problem::CodexBusy);
}

#[test]
fn stopping_ends_the_programs_it_started_too() {
    let stand = Stand::new(PLAN, THREAD, "", "");
    let script = std::fs::read_to_string(&stand.program).unwrap();
    let at = stand.dir.path().display();
    let started = format!("#!/bin/sh\nsleep 60 &\necho $! > '{at}/child'\n");
    std::fs::write(&stand.program, script.replacen("#!/bin/sh\n", &started, 1)).unwrap();
    assert_eq!(stand.fails(), Problem::CodexBusy);
    let child = std::fs::read_to_string(stand.dir.path().join("child")).unwrap();
    let alive = || {
        let asked = std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", child.trim()])
            .output()
            .unwrap();
        let state = String::from_utf8_lossy(&asked.stdout).trim().to_string();
        !state.is_empty() && !state.starts_with('Z')
    };
    for _ in 0..40 {
        if !alive() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("it is still running");
}
