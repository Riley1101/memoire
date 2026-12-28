//! What the companion knows about the writing when it's asked, and how much
//! of it goes to the model.
//!
//! The UI takes a snapshot ([`WritingContext`]) on its own thread, as the
//! agents can't reach the editor, and sends it with the request. From it each
//! run builds the instruction in layers, most important first, each with a
//! budget: the writer's style, the book, the selection, the text around it, the
//! scene's synopsis, the codex entries the passage mentions and, in
//! conversation, the notes still open on it. What the writer has said is on
//! purpose goes to every reader. The readers of a full read, which follow one
//! another, are told how it has gone so far and get the open notes too. A layer over
//! its budget is cut, the text around the selection from both ends so the
//! selection stays in the middle. Anything else the agent wants it asks for
//! with a tool (`recall`), rather than having it loaded up front.
//!
//! Models tend to copy curly quotation marks as straight ones, so a quote is
//! looked for either way and [`WritingContext::as_written`] gives it back in
//! the writer's own.
//!
//! A follow-up question comes with the last few turns of the talk ([`recent`]),
//! not all of it, so a long one doesn't cost more with every question.

use crate::analysis;
use crate::mode::Mode;
use serde::{Deserialize, Serialize};

const CHARS_PER_TOKEN: usize = 4;

const STYLE_BUDGET: usize = memoire_core::codex::READ_LIMIT / CHARS_PER_TOKEN;
const BOOK_BUDGET: usize = memoire_core::codex::READ_LIMIT / CHARS_PER_TOKEN;
const SELECTION_BUDGET: usize = 3_000;
pub const SELECTION_LIMIT: usize = SELECTION_BUDGET * CHARS_PER_TOKEN;
const WINDOW_BUDGET: usize = 2_500;
const SYNOPSIS_BUDGET: usize = 400;
const CODEX_BUDGET: usize = 800;
const NOTES_BUDGET: usize = 500;
const MEANT_BUDGET: usize = 400;
const FULL_READ_BUDGET: usize = 900;
const TURN_BUDGET: usize = 500;
const TALK_BUDGET: usize = 2_000;
const TALK_TURNS: usize = 8;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Turn {
    pub asked: String,
    pub answered: String,
}

pub fn recent(talk: &[Turn]) -> Vec<Turn> {
    let mut left = TALK_BUDGET * CHARS_PER_TOKEN;
    let mut turns: Vec<Turn> = talk
        .iter()
        .rev()
        .filter(|turn| !turn.asked.trim().is_empty() && !turn.answered.trim().is_empty())
        .take(TALK_TURNS)
        .map(|turn| Turn {
            asked: cut_end(&turn.asked, TURN_BUDGET),
            answered: cut_end(&turn.answered, TURN_BUDGET),
        })
        .take_while(|turn| {
            let size = turn.asked.len() + turn.answered.len();
            let fits = size <= left;
            left = left.saturating_sub(size);
            fits
        })
        .collect();
    turns.reverse();
    turns
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WritingContext {
    pub writing_id: String,
    pub title: String,
    pub binder: Option<String>,
    pub selection: Option<Selection>,
    pub window: String,
    pub synopsis: Option<String>,
    pub codex: Vec<CodexEntry>,
    #[serde(default)]
    pub sheets: Vec<memoire_core::codex::Entity>,
    pub style: Vec<String>,
    pub book: Vec<String>,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub meant: Vec<String>,
    #[serde(default)]
    pub full_read: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Selection {
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexEntry {
    pub name: String,
    pub kind: String,
    pub summary: String,
}

impl WritingContext {
    pub fn passage(&self) -> &str {
        match &self.selection {
            Some(s) if !s.text.trim().is_empty() => &s.text,
            _ => &self.window,
        }
    }

    pub fn shown(&self) -> String {
        let cut = match &self.selection {
            Some(s) if !s.text.trim().is_empty() => cut_end(&s.text, SELECTION_BUDGET),
            _ => cut_middle(&self.window, WINDOW_BUDGET),
        };
        cut.trim_matches('…').to_string()
    }

    pub fn sheet(&self, name: &str) -> Option<&memoire_core::codex::Entity> {
        let name = name.trim().to_lowercase();
        let named = |other: &str| other.trim().to_lowercase() == name;
        let by_name = self.sheets.iter().find(|sheet| named(&sheet.name));
        by_name.or_else(|| {
            let mut sheets = self.sheets.iter();
            sheets.find(|sheet| sheet.aliases.iter().any(|alias| named(alias)))
        })
    }

    pub fn selected(&self) -> bool {
        let selection = self.selection.as_ref();
        selection.is_some_and(|s| !s.text.trim().is_empty())
    }

    pub fn as_written(&self, quote: &str) -> Option<String> {
        if quote.is_empty() {
            return None;
        }
        let selection = self.selection.as_ref().map(|s| s.text.as_str());
        let texts = || selection.into_iter().chain([self.window.as_str()]);
        if texts().any(|text| text.contains(quote)) {
            return Some(quote.to_string());
        }
        let plain: String = quote.chars().map(plain).collect();
        texts().find_map(|text| {
            let folded: String = text.chars().map(self::plain).collect();
            let start = folded[..folded.find(&plain)?].chars().count();
            let len = plain.chars().count();
            Some(text.chars().skip(start).take(len).collect())
        })
    }

    pub fn render(&self, mode: Mode) -> String {
        let mut out = String::new();
        let mut section = |title: &str, body: String| {
            if !body.trim().is_empty() {
                out.push_str(&format!("\n## {title}\n{body}\n"));
            }
        };

        section("The writing", self.title.clone());
        section(
            "The writer's style",
            cut_end(&lines(&self.style), STYLE_BUDGET),
        );
        section("The book", cut_end(&lines(&self.book), BOOK_BUDGET));

        section(
            "Left as it is on purpose",
            cut_end(&lines(&self.meant), MEANT_BUDGET),
        );

        if let Some(selection) = self
            .selection
            .as_ref()
            .filter(|s| !s.text.trim().is_empty())
        {
            section(
                "Selected passage (read this)",
                fenced(&cut_end(&selection.text, SELECTION_BUDGET)),
            );
            if !matches!(mode, Mode::Proofread) {
                section(
                    "Around it",
                    fenced(&cut_middle(&self.window, WINDOW_BUDGET)),
                );
            }
        } else {
            section(
                "Passage (read this)",
                fenced(&cut_middle(&self.window, WINDOW_BUDGET)),
            );
        }

        if matches!(mode, Mode::Story | Mode::Chat) {
            section(
                "Scene synopsis",
                cut_end(self.synopsis.as_deref().unwrap_or(""), SYNOPSIS_BUDGET),
            );
            let codex = self
                .codex
                .iter()
                .map(|e| match e.summary.trim() {
                    "" => format!("- {} ({})", e.name, e.kind),
                    summary => format!("- {} ({}): {summary}", e.name, e.kind),
                })
                .collect::<Vec<_>>()
                .join("\n");
            section("Codex entries mentioned", cut_end(&codex, CODEX_BUDGET));
        }

        section(
            "This full read so far: what was noted, and what the writer did about it",
            cut_end(&lines(&self.full_read), FULL_READ_BUDGET),
        );

        if matches!(mode, Mode::Chat) || !self.full_read.is_empty() {
            section(
                "Notes already left on this writing, still open",
                cut_end(&lines(&self.notes), NOTES_BUDGET),
            );
        }

        if matches!(mode, Mode::Poem) {
            let meter = analysis::scan_lines(self.passage())
                .into_iter()
                .map(|l| {
                    format!(
                        "line {}: ~{} syllables, ends \"{}\"",
                        l.line,
                        l.syllables,
                        l.end_word.unwrap_or_default()
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            section("Syllable estimates (approximate)", meter);
        }

        out
    }
}

fn plain(c: char) -> char {
    match c {
        '‘' | '’' => '\'',
        '“' | '”' => '"',
        '\u{a0}' => ' ',
        c => c,
    }
}

pub fn quoted_like(written: &str, text: &str) -> Option<String> {
    let is_mark = |c: &char| matches!(plain(*c), '\'' | '"');
    let mut marks = written.chars().filter(is_mark);
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        out.push(if is_mark(&c) {
            marks.next().filter(|mark| plain(*mark) == plain(c))?
        } else {
            c
        });
    }
    marks.next().is_none().then_some(out)
}

fn lines(items: &[String]) -> String {
    items
        .iter()
        .map(|s| format!("- {s}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn fenced(text: &str) -> String {
    format!("<<<\n{text}\n>>>")
}

fn cut_end(text: &str, tokens: usize) -> String {
    let max = tokens * CHARS_PER_TOKEN;
    if text.len() <= max {
        return text.to_string();
    }
    let end = floor_char_boundary(text, max);
    format!("{}…", &text[..end])
}

fn cut_middle(text: &str, tokens: usize) -> String {
    let max = tokens * CHARS_PER_TOKEN;
    if text.len() <= max {
        return text.to_string();
    }
    let drop = (text.len() - max) / 2;
    let start = floor_char_boundary(text, drop);
    let end = floor_char_boundary(text, text.len() - drop);
    format!("…{}…", &text[start..end])
}

fn floor_char_boundary(text: &str, mut i: usize) -> usize {
    i = i.min(text.len());
    while !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> WritingContext {
        WritingContext {
            writing_id: "The Salt Atlas/One.md".into(),
            title: "The Map That Moved".into(),
            window: "Before. {not a placeholder} The map moved. After.".into(),
            selection: Some(Selection {
                text: "The map moved.".into(),
            }),
            codex: vec![CodexEntry {
                name: "Ilse".into(),
                kind: "character".into(),
                summary: "Cartographer.".into(),
            }],
            ..Default::default()
        }
    }

    #[test]
    fn proofread_reads_only_the_selection() {
        let text = context().render(Mode::Proofread);
        assert!(text.contains("The map moved."));
        assert!(!text.contains("Around it"));
        assert!(!text.contains("Ilse"));
    }

    #[test]
    fn story_gets_codex_and_surroundings() {
        let text = context().render(Mode::Story);
        assert!(text.contains("Around it"));
        assert!(text.contains("Ilse (character)"));
        assert!(text.contains("{not a placeholder}"));
    }

    #[test]
    fn every_reader_knows_the_book_and_stops_where_the_page_says() {
        let mut book = memoire_core::codex::Book::default();
        let field = memoire_core::codex::BookField::Facts;
        book.set(field, &"The keeper lies about the rope. ".repeat(60));
        let mut context = context();
        context.style = vec!["On purpose: Fragments".into()];
        context.book = book.facts();
        let end = book.stops_at(field).unwrap();
        for mode in [Mode::Proofread, Mode::Story, Mode::Chat] {
            let text = context.render(mode);
            assert!(text.contains("- On purpose: Fragments"));
            assert!(text.contains(&format!("{end}…")));
        }
    }

    #[test]
    fn only_a_conversation_is_told_of_the_open_notes() {
        let mut context = context();
        context.notes = vec!["on “map”: Whose?".into()];
        assert!(context.render(Mode::Chat).contains("Whose?"));
        assert!(!context.render(Mode::Story).contains("Whose?"));
    }

    #[test]
    fn a_reader_in_a_full_read_knows_how_it_has_gone() {
        let mut context = context();
        context.notes = vec!["on “map”: Whose?".into()];
        context.meant = vec!["on “moved”: Why no reason?".into()];
        let alone = context.render(Mode::Clarity);
        assert!(alone.contains("Why no reason?") && !alone.contains("Whose?"));
        context.full_read = vec!["The writer said: It's hers.".into()];
        let told = context.render(Mode::Clarity);
        assert!(told.contains("It's hers.") && told.contains("Whose?"));
    }

    #[test]
    fn cut_middle_keeps_the_centre() {
        let text = format!("{}CENTRE{}", "a".repeat(10_000), "b".repeat(10_000));
        let cut = cut_middle(&text, 100);
        assert!(cut.contains("CENTRE"));
        assert!(cut.len() <= 100 * CHARS_PER_TOKEN + 8);
    }

    #[test]
    fn cuts_respect_char_boundaries() {
        let text = "é".repeat(5_000);
        let _ = cut_end(&text, 10);
        let _ = cut_middle(&text, 10);
    }

    #[test]
    fn a_quote_is_looked_for_in_both_texts() {
        let c = context();
        assert_eq!(c.as_written("map moved").as_deref(), Some("map moved"));
        assert_eq!(c.as_written("Before.").as_deref(), Some("Before."));
        assert_eq!(c.as_written("lighthouse"), None);
        assert_eq!(c.as_written(""), None);
    }

    #[test]
    fn a_quote_with_straight_marks_is_found_as_the_writer_typed_it() {
        let mut c = context();
        c.window = "É. “It’s here,” she said.".into();
        let written = c.as_written("\"It's here,\" she").unwrap();
        assert_eq!(written, "“It’s here,” she");
        assert_eq!(
            quoted_like(&written, "\"It's hear,\" she").as_deref(),
            Some("“It’s hear,” she")
        );
        assert_eq!(quoted_like(&written, "\"Its here,\" she"), None);
    }

    #[test]
    fn only_the_last_of_a_long_talk_is_sent() {
        let turn = |asked: &str, answered: &str| Turn {
            asked: asked.into(),
            answered: answered.into(),
        };
        let talk: Vec<Turn> = (0..40).map(|n| turn(&n.to_string(), "Yes.")).collect();
        let sent = recent(&talk);
        assert_eq!(sent.len(), TALK_TURNS);
        assert_eq!(sent.last().unwrap().asked, "39");
        let long: Vec<Turn> = (0..8).map(|_| turn("Why?", &"é".repeat(9_000))).collect();
        let sent = recent(&long);
        let size: usize = sent.iter().map(|t| t.asked.len() + t.answered.len()).sum();
        assert!(!sent.is_empty() && size <= TALK_BUDGET * CHARS_PER_TOKEN);
        assert!(recent(&[turn("Stopped before a word", "")]).is_empty());
    }
}
