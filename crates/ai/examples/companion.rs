//! Try the companion from a terminal, without the app:
//!
//! ```sh
//! OPENROUTER_API_KEY=... cargo run -p memoire-ai --example companion -- proofread "Their was a map that recieved no visitors."
//! ```
//!
//! The mode is one of proofread, clarity, story, poem, essay, notes, chat; the
//! text is read as the selection. `MEMOIRE_MODEL` picks the OpenRouter model.

use memoire_ai::provider::{DEFAULT_MODEL, Settings};
use memoire_ai::{AgentEvent, AgentRequest, Assistant, Mode, Selection, WritingContext};

fn main() {
    let mut args = std::env::args().skip(1);
    let mode = match args.next().as_deref() {
        Some("proofread") => Mode::Proofread,
        Some("clarity") => Mode::Clarity,
        Some("story") => Mode::Story,
        Some("poem") => Mode::Poem,
        Some("essay") => Mode::Essay,
        Some("notes") => Mode::Notes,
        Some("chat") => Mode::Chat,
        _ => return eprintln!("usage: companion <mode> <text> [message]"),
    };
    let Some(text) = args.next() else {
        return eprintln!("usage: companion <mode> <text> [message]");
    };
    let message = args
        .next()
        .unwrap_or_else(|| "Please read this.".to_string());
    let Ok(api_key) = std::env::var("OPENROUTER_API_KEY") else {
        return eprintln!("set OPENROUTER_API_KEY");
    };

    let settings = Settings {
        api_key,
        model: std::env::var("MEMOIRE_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.into()),
    };
    let assistant = Assistant::default();
    let mut events = assistant.run(
        settings,
        AgentRequest {
            mode,
            message,
            context: WritingContext {
                writing_id: "example.md".into(),
                title: "Example".into(),
                window: text.clone(),
                selection: Some(Selection { text }),
                ..Default::default()
            },
            earlier: Vec::new(),
        },
    );

    futures_executor::block_on(async {
        while let Some(event) = events.next().await {
            match event {
                AgentEvent::Text { delta, .. } => print!("{delta}"),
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
}
