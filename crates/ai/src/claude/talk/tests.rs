//! A shell script stands in for Claude Code: it writes down how it was
//! started and what it was told, and answers with lines like the real one's.

use super::*;
use crate::context::Turn;
use crate::runtime::runtime;
use crate::usage::Job;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

const INIT: &str =
    r#"{"type":"system","subtype":"init","tools":[],"mcp_servers":[],"apiKeySource":"none"}"#;
const ANSWER: &str = r#"{"type":"stream_event","event":{"type":"message_start"}}
{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"text"}}}
{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hello."}}}
{"type":"stream_event","event":{"type":"message_delta","usage":{"input_tokens":2,"cache_creation_input_tokens":10,"cache_read_input_tokens":30,"output_tokens":5}}}
{"type":"result","subtype":"success","is_error":false,"result":"Hello."}"#;

struct Stand {
    dir: TempDir,
    program: PathBuf,
}

impl Stand {
    fn new(answers: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("claude");
        let at = dir.path().display();
        std::fs::write(dir.path().join("answers"), format!("{answers}\n")).unwrap();
        let script = format!(
            "#!/bin/sh\necho \"$@\" >> '{at}/started'\nwhile read -r line; do\n  \
             printf '%s\\n' \"$line\" >> '{at}/told'\n  cat '{at}/answers'\ndone\n"
        );
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self { dir, program }
    }

    fn read(&self, file: &str) -> Vec<String> {
        let text = std::fs::read_to_string(self.dir.path().join(file)).unwrap_or_default();
        text.lines().map(str::to_string).collect()
    }

    fn say(&self, earlier: Vec<Turn>) -> (Result<Ending, Failure>, String) {
        self.say_within(earlier, Duration::from_secs(10), &meter())
    }

    fn say_within(
        &self,
        earlier: Vec<Turn>,
        quiet: Duration,
        meter: &Meter,
    ) -> (Result<Ending, Failure>, String) {
        let mut heard = String::new();
        let message = Message {
            program: &self.program,
            model: "haiku",
            system: "Be kind.",
            context: "The page.".into(),
            earlier,
            text: "Hi".into(),
            quiet,
        };
        let said = say(message, Vec::new(), meter, |said| note(&mut heard, said));
        (runtime().block_on(said), heard)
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

#[test]
fn it_streams_the_answer_and_counts_it_on_the_plan() {
    let stand = Stand::new(&format!("{INIT}\n{ANSWER}"));
    let meter = meter();
    let quiet = Duration::from_secs(10);
    let (ending, heard) = stand.say_within(Vec::new(), quiet, &meter);
    assert_eq!(ending.unwrap(), Ending::Answered("Hello.".into()));
    assert_eq!(heard, "Hello.");
    let used = meter.total();
    assert_eq!((used.input, used.cached, used.output), (42, 30, 5));
    assert_eq!((used.calls, used.planned, used.unpriced), (1, 1, 0));
    let started = &stand.read("started")[0];
    for switch in [
        "--tools  --restricted",
        "--strict-mcp-config",
        "--no-session-persistence",
        "--setting-sources  ",
        "showThinkingSummaries",
    ] {
        assert!(started.contains(switch), "{switch}: {started}");
    }
}

#[test]
fn its_thinking_is_kept_apart_from_what_it_says() {
    let thinking = r#"{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"thinking"}}}
{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"Greet them."}}}
{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"signature_delta","signature":"x"}}}"#;
    let stand = Stand::new(&format!("{INIT}\n{thinking}\n{ANSWER}"));
    let (ending, heard) = stand.say(Vec::new());
    assert_eq!(ending.unwrap(), Ending::Answered("Hello.".into()));
    assert_eq!(heard, "(Greet them.)Hello.");
}

#[test]
fn it_is_told_the_page_and_what_was_said() {
    let stand = Stand::new(&format!("{INIT}\n{ANSWER}"));
    let earlier = Turn {
        asked: "Who is she?".into(),
        answered: "Mara.".into(),
    };
    stand.say(vec![earlier]).0.unwrap();
    stand.say(Vec::new()).0.unwrap();
    let told = stand.read("told");
    assert!(told[0].contains("The page.") && told[0].contains("Writer: Who is she?"));
    assert!(told[1].contains("The page.") && !told[1].contains("so far"));
    assert_eq!(stand.read("started").len(), 2);
}

#[test]
fn tools_that_arent_the_companions_end_it() {
    let init = INIT.replace("\"tools\":[]", "\"tools\":[\"mcp__memoire__ask\",\"Bash\"]");
    let stand = Stand::new(&format!("{init}\n{ANSWER}"));
    let (ending, heard) = stand.say(Vec::new());
    assert!(ending.unwrap_err().message.contains("doesn't allow"));
    assert!(heard.is_empty());
}

#[test]
fn failures_are_named() {
    let failed = |fault: &str, text: &str| {
        let answer = format!(
            "{INIT}\n{{\"type\":\"assistant\",\"error\":\"{fault}\"}}\n\
             {{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":true,\"result\":\"{text}\"}}"
        );
        let stand = Stand::new(&answer);
        let (ending, _) = stand.say(Vec::new());
        ending.unwrap_err().problem
    };
    assert_eq!(failed("authentication_failed", "x"), Problem::SignIn);
    assert_eq!(failed("rate_limit", "resets 3pm"), Problem::PlanLimit);
    assert_eq!(failed("server_error", "x"), Problem::ClaudeBusy);
    assert_eq!(
        failed("unknown", "Unable to connect to API"),
        Problem::ClaudeOffline
    );
    assert_eq!(failed("invalid_request", "x"), Problem::Other);
}

#[test]
fn running_out_of_turns_isnt_a_failure() {
    let end = r#"{"type":"result","subtype":"error_max_turns","is_error":true}"#;
    let stand = Stand::new(&format!("{INIT}\n{end}"));
    let (ending, _) = stand.say(Vec::new());
    assert_eq!(ending.unwrap(), Ending::OutOfTurns);
}

#[test]
fn one_that_says_nothing_is_given_up() {
    let stand = Stand::new(INIT);
    let quiet = Duration::from_millis(1500);
    let (ending, _) = stand.say_within(Vec::new(), quiet, &meter());
    assert_eq!(ending.unwrap_err().problem, Problem::ClaudeBusy);
}

#[test]
fn a_tool_at_work_isnt_silence() {
    use adk_rust::prelude::FunctionTool;
    let stand = Stand::new(&format!("{INIT}\n{ANSWER}"));
    let script = r#"#!/bin/sh
config=$(echo "$@" | sed 's/.*--mcp-config \([^ ]*\).*/\1/')
url=$(sed 's/.*"url":"\([^"]*\)".*/\1/' "$config")
token=$(sed 's/.*"Authorization":"\([^"]*\)".*/\1/' "$config")
read -r line
curl -s -H "Authorization: $token" -d '{"id":1,"method":"tools/call","params":{"name":"slow"}}' "$url" > /dev/null
cat "$(dirname "$0")/answers"
"#;
    std::fs::write(&stand.program, script).unwrap();
    let slow: Arc<dyn Tool> = Arc::new(FunctionTool::new("slow", "Takes long.", |_, _| async {
        tokio::time::sleep(Duration::from_millis(3_500)).await;
        Ok(json!({}))
    }));
    let message = Message {
        program: &stand.program,
        model: "haiku",
        system: "Be kind.",
        context: String::new(),
        earlier: Vec::new(),
        text: "Hi".into(),
        quiet: Duration::from_millis(1_500),
    };
    let meter = meter();
    let said = say(message, vec![slow], &meter, |_| {});
    let ending = runtime().block_on(said);
    assert_eq!(ending.unwrap(), Ending::Answered("Hello.".into()));
}
