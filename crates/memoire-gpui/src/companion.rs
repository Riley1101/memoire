//! What the companion's panel is built from: the companion itself, the
//! snapshot of the writing a request goes with (the codex entries always told
//! come first, then those the writing names), which reader suits a writing
//! and what it is asked, the names of the kinds of note, and what to say when
//! a request fails.

use gpui::App;
use memoire_ai::context::SELECTION_LIMIT;
use memoire_ai::index::Index;
use memoire_ai::provider::Settings;
use memoire_ai::usage::UsageStore;
use memoire_ai::{
    AiError, Assistant, CodexEntry, FixKind, Mode, NoteKind, Problem, Selection, WritingContext,
};
use std::path::PathBuf;
use std::sync::LazyLock;

use crate::editor::EditorView;

pub const AROUND_CARET: usize = 9_000;
const PREVIEW_CHARS: usize = 160;

pub const KEYS_URL: &str = "https://openrouter.ai/keys";

pub fn assistant(content_dir: Option<PathBuf>) -> Assistant {
    let assistant = Assistant::default().with_usage(UsageStore::open_default);
    match (content_dir, Index::default_path()) {
        (Some(dir), Some(index)) => assistant.with_library(dir, index),
        _ => assistant,
    }
}

pub fn note_label(kind: NoteKind) -> &'static str {
    match kind {
        NoteKind::Question => "Question",
        NoteKind::Observation => "Observation",
        NoteKind::Continuity => "Continuity",
        NoteKind::Craft => "Craft",
        NoteKind::Argument => "Argument",
    }
}

pub fn fix_label(kind: FixKind) -> &'static str {
    match kind {
        FixKind::Spelling => "Spelling",
        FixKind::Grammar => "Grammar",
        FixKind::Punctuation => "Punctuation",
        FixKind::Citation => "Citation",
    }
}

pub fn explain(problem: Problem, message: &str) -> (&'static str, String) {
    match problem {
        Problem::Credit => (
            "Your OpenRouter credit has run out",
            "Add some on OpenRouter, then try again.".into(),
        ),
        Problem::Key => (
            "OpenRouter didn't take your key",
            "It may have been deleted or mistyped. Paste a new one.".into(),
        ),
        Problem::Busy => (
            "OpenRouter is busy",
            "Nothing's wrong at your end. Try again in a moment.".into(),
        ),
        Problem::Offline => (
            "Couldn't reach OpenRouter",
            "Check your internet connection, then try again.".into(),
        ),
        Problem::PlanLimit => ("You've reached your Claude plan's limit", preview(message)),
        Problem::SignIn => (
            "Claude Code isn't signed in",
            "Sign in from AI settings, then try again.".into(),
        ),
        Problem::ClaudeBusy => (
            "Claude is busy",
            "Nothing's wrong at your end. Try again in a moment.".into(),
        ),
        Problem::ClaudeOffline => (
            "Couldn't reach Anthropic",
            "Check your internet connection, then try again.".into(),
        ),
        Problem::CodexLimit => ("You've reached your OpenAI limit", preview(message)),
        Problem::CodexSignIn => (
            "OpenAI Codex isn't signed in",
            "Sign in from AI settings, then try again.".into(),
        ),
        Problem::CodexBusy => (
            "OpenAI is busy",
            "Nothing's wrong at your end. Try again in a moment.".into(),
        ),
        Problem::CodexOffline => (
            "Couldn't reach OpenAI",
            "Check your internet connection, then try again.".into(),
        ),
        Problem::Other => ("The companion stopped", preview(message)),
    }
}

pub fn settings(cx: &App) -> Result<Settings, AiError> {
    let config = crate::sync::sync(cx).and_then(|sync| sync.read(cx).config.clone());
    Settings::from_config(config.as_ref())
}

pub fn request_for(mode: Mode) -> &'static str {
    match mode {
        Mode::Proofread => "Proofread this.",
        Mode::Clarity => "Where might a reader get lost?",
        Mode::Story => "Read this as a story, and check it against the codex.",
        Mode::Poem => "Read this as a poem.",
        Mode::Essay => "Read this as an essay.",
        Mode::Chat => "Read this.",
    }
}

fn craft_for(text: &str, screenplay: bool) -> Mode {
    if screenplay {
        return Mode::Story;
    }
    static CITE: LazyLock<Option<regex::Regex>> =
        LazyLock::new(|| regex::Regex::new(r"\([^()]*\b(1[5-9]|20)\d\d[a-z]?\)|\[\d{1,3}\]").ok());
    let cites = CITE
        .as_ref()
        .is_some_and(|cite| cite.find_iter(text).count() >= 2);
    if cites {
        return Mode::Essay;
    }
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let short = lines
        .iter()
        .filter(|line| line.chars().count() <= 60)
        .count();
    let spoken = lines
        .iter()
        .filter(|line| line.starts_with(['“', '"', '‘', '—']))
        .count();
    if lines.len() >= 4 && short * 10 >= lines.len() * 9 && spoken * 4 < lines.len() {
        Mode::Poem
    } else {
        Mode::Story
    }
}

pub fn craft(editor: &EditorView) -> Mode {
    craft_for(&editor.plain_text(), editor.is_screenplay())
}

pub fn snapshot(name: &str, editor: &EditorView) -> WritingContext {
    let named = editor.named_entries();
    let mut told = editor.pinned_entries();
    for (entry, _) in named.iter() {
        if !told.iter().any(|pinned| pinned.path == entry.path) {
            told.push(entry.clone());
        }
    }
    WritingContext {
        writing_id: name.to_string(),
        title: memoire_core::titles::shown(name, Some(editor.meta().get("title"))),
        binder: memoire_core::name::binder(name).map(str::to_string),
        selection: editor.selected_text().map(|text| Selection { text }),
        window: editor.text_around_caret(AROUND_CARET),
        synopsis: Some(editor.meta().get("synopsis").to_string()).filter(|s| !s.is_empty()),
        codex: told
            .into_iter()
            .map(|entry| CodexEntry {
                name: entry.name,
                kind: entry.kind.as_str().to_string(),
                summary: entry.summary,
            })
            .collect(),
        sheets: named.iter().map(|(entry, _)| entry.clone()).collect(),
        ..WritingContext::default()
    }
}

pub fn scope(editor: &EditorView) -> String {
    match editor.selection_word_count() {
        0 if editor.plain_text().len() <= AROUND_CARET => "Reads the whole writing".into(),
        0 => "Reads the text around your cursor".into(),
        words => {
            let long = editor.selection_bytes() > SELECTION_LIMIT;
            let unit = if words == 1 { "word" } else { "words" };
            if long {
                format!("Reads the start of your selection ({words} {unit} is too long)")
            } else {
                format!("Reads your selection, {words} {unit}")
            }
        }
    }
}

pub fn preview(text: &str) -> String {
    let end = text.floor_char_boundary(PREVIEW_CHARS * 12);
    let line = text[..end].split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(PREVIEW_CHARS) {
        Some((cut, _)) => format!("{}…", &line[..cut]),
        None => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn craft_is_guessed_from_the_shape_of_the_writing() {
        assert_eq!(craft_for("INT. ROOM", true), Mode::Story);
        let poem = "The bell is cold\nthe rope is wet\nno hand has come\nto ring it yet";
        assert_eq!(craft_for(poem, false), Mode::Poem);
        let essay = "As shown (Smith, 2019), maps mislead. Others differ (Jones 2021).";
        assert_eq!(craft_for(essay, false), Mode::Essay);
        let story = "“Is it you?”\n“Yes.”\n“Come in.”\n“I can't.”";
        assert_eq!(craft_for(story, false), Mode::Story);
    }
}
