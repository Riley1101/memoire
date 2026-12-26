//! What the margin and the Ask panel share: the snapshot of the writing a
//! request goes with, the provider's settings, and a quote cut short.

use gpui::App;
use memoire_ai::provider::Settings;
use memoire_ai::{AiError, CodexEntry, Selection, WritingContext};

use crate::editor::EditorView;

pub const AROUND_CARET: usize = 9_000;
const SELECTION_LIMIT: usize = 12_000;
const PREVIEW_CHARS: usize = 160;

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
