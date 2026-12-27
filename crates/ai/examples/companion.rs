//! Try the companion from a terminal, without the app:
//!
//! ```sh
//! OPENROUTER_API_KEY=... cargo run -p memoire-ai --example companion -- proofread "Their was a map that recieved no visitors."
//! ```
//!
//! The mode is one of proofread, clarity, story, poem, essay, chat; the
//! text is read as the selection. `MEMOIRE_MODEL` picks the model. With
//! `MEMOIRE_CLAUDE=1` or `MEMOIRE_CODEX=1` the Claude Code or OpenAI Codex on
//! this computer answers instead, and no key is needed. More messages after the
//! first carry the conversation on.

use memoire_ai::context::Turn;
use memoire_ai::provider::{DEFAULT_MODEL, Settings};
use memoire_ai::{
    AgentEvent, AgentRequest, Assistant, Local, Mode, Selection, WritingContext, claude,
};

fn main() {
    let mut args = std::env::args().skip(1);
    let mode = match args.next().as_deref() {
        Some("proofread") => Mode::Proofread,
        Some("clarity") => Mode::Clarity,
        Some("story") => Mode::Story,
        Some("poem") => Mode::Poem,
        Some("essay") => Mode::Essay,
        Some("chat") => Mode::Chat,
        _ => return eprintln!("usage: companion <mode> <text> [message]"),
    };
    let Some(text) = args.next() else {
        return eprintln!("usage: companion <mode> <text> [message]");
    };
    let mut messages: Vec<String> = args.collect();
    if messages.is_empty() {
        messages.push("Please read this.".to_string());
    }
    let model = |default: &str| std::env::var("MEMOIRE_MODEL").unwrap_or_else(|_| default.into());
    let settings = if std::env::var_os("MEMOIRE_CLAUDE").is_some() {
        let Some(program) = Local::Claude.program() else {
            return eprintln!("Claude Code isn't installed");
        };
        Settings::claude(program, model(claude::DEFAULT_MODEL))
    } else if std::env::var_os("MEMOIRE_CODEX").is_some() {
        let Some(program) = Local::Codex.program() else {
            return eprintln!("OpenAI Codex isn't installed");
        };
        Settings::codex(program, model(""))
    } else {
        let Ok(api_key) = std::env::var("OPENROUTER_API_KEY") else {
            return eprintln!("set OPENROUTER_API_KEY");
        };
        Settings::open_router(api_key, model(DEFAULT_MODEL))
    };
    let assistant = Assistant::default();
    let mut earlier: Vec<Turn> = Vec::new();
    for message in messages {
        let asked = message.clone();
        let mut answered = String::new();
        println!("> {message}");
        let mut events = assistant.run(
            settings.clone(),
            AgentRequest {
                mode,
                message,
                context: WritingContext {
                    writing_id: "example.md".into(),
                    title: "Example".into(),
                    window: text.clone(),
                    selection: Some(Selection { text: text.clone() }),
                    ..Default::default()
                },
                earlier: earlier.clone(),
            },
        );
        futures_executor::block_on(async {
            while let Some(event) = events.next().await {
                match event {
                    AgentEvent::Text { delta, .. } => {
                        print!("{delta}");
                        answered.push_str(&delta);
                    }
                    AgentEvent::Done => break,
                    AgentEvent::Error { message, .. } => {
                        eprintln!("\nerror: {message}");
                        break;
                    }
                    other => println!("\n{}", serde_json::to_string(&other).unwrap()),
                }
            }
            println!();
        });
        earlier.push(Turn { asked, answered });
    }
}
