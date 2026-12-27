//! What the margin and the Ask panel share: the companion itself, the
//! snapshot of the writing a request goes with, the provider's settings, the
//! names of the kinds of note, what to say when a request fails, and a quote
//! cut short.

use gpui::App;
use memoire_ai::index::Index;
use memoire_ai::provider::Settings;
use memoire_ai::{
    AiError, Assistant, CodexEntry, FixKind, NoteKind, Problem, Selection, WritingContext,
};
use std::path::PathBuf;

use crate::editor::EditorView;

pub const AROUND_CARET: usize = 9_000;
const SELECTION_LIMIT: usize = 12_000;
const PREVIEW_CHARS: usize = 160;

pub const KEYS_URL: &str = "https://openrouter.ai/keys";

pub fn assistant(content_dir: Option<PathBuf>) -> Assistant {
    match (content_dir, Index::default_path()) {
        (Some(dir), Some(index)) => Assistant::default().with_library(dir, index),
        _ => Assistant::default(),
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
        Problem::Other => ("The reading stopped", preview(message)),
    }
}

pub fn settings(cx: &App) -> Result<Settings, AiError> {
    let config = crate::sync::sync(cx).and_then(|sync| sync.read(cx).config.clone());
    Settings::from_config(config.as_ref())
}

pub fn snapshot(name: &str, editor: &EditorView) -> WritingContext {
    let entries = editor.named_entries();
    WritingContext {
        writing_id: name.to_string(),
        title: memoire_core::name::title(name).to_string(),
        binder: memoire_core::name::binder(name).map(str::to_string),
        selection: editor.selected_text().map(|text| Selection { text }),
        window: editor.text_around_caret(AROUND_CARET),
        synopsis: Some(editor.meta().get("synopsis").to_string()).filter(|s| !s.is_empty()),
        codex: entries
            .iter()
            .map(|(entry, _)| CodexEntry {
                name: entry.name.clone(),
                kind: format!("{:?}", entry.kind).to_lowercase(),
                summary: entry.summary.clone(),
            })
            .collect(),
        sheets: entries.iter().map(|(entry, _)| entry.clone()).collect(),
        ..WritingContext::default()
    }
}

pub fn scope(editor: &EditorView) -> String {
    match editor.selection_word_count() {
        0 if editor.plain_text().len() <= AROUND_CARET => "Reads the whole writing".into(),
        0 => "Reads the text around your caret".into(),
        words => {
            let long = editor
                .selected_text()
                .is_some_and(|text| text.chars().count() > SELECTION_LIMIT);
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
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(PREVIEW_CHARS) {
        Some((cut, _)) => format!("{}…", &line[..cut]),
        None => line,
    }
}
