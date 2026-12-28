//! Echoes and tics: a word used again too soon, crutch words and phrases, and
//! sentences that keep starting the same way. Each is a mark for the writer to
//! look at, never a change: repetition is sometimes the point.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ops::Range;

const ECHO_WINDOW: usize = 40;

const MIN_ECHO_LEN: usize = 4;

const SAME_OPENER_RUN: usize = 3;

const STOPWORDS: &[&str] = &[
    "that", "this", "with", "from", "have", "were", "they", "them", "their", "there", "then",
    "than", "what", "when", "where", "which", "while", "would", "could", "should", "will", "been",
    "into", "said", "your", "just", "like", "some", "only", "over", "back", "about", "after",
    "before", "because", "through", "again", "other", "these", "those", "each", "very", "more",
    "most", "such", "even", "also", "still", "here", "much", "many", "well", "down",
];

const CRUTCHES: &[&str] = &[
    "very",
    "really",
    "just",
    "suddenly",
    "actually",
    "basically",
    "literally",
    "somehow",
    "began to",
    "started to",
    "seemed to",
    "a bit",
    "a little",
    "kind of",
    "sort of",
    "in order to",
    "the fact that",
    "at this point in time",
    "needless to say",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EchoKind {
    Repeated,
    Crutch,
    SameOpener,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Echo {
    pub kind: EchoKind,
    pub range: Range<usize>,
    pub word: String,
    pub earlier: Option<Range<usize>>,
}

pub fn find_echoes(text: &str) -> Vec<Echo> {
    let tokens = tokenize(text);
    let mut echoes = repeated(&tokens);
    echoes.extend(crutches(text, &tokens));
    echoes.extend(same_openers(text, &tokens));
    echoes.sort_by_key(|e| (e.range.start, e.range.end));
    echoes
}

struct Token<'a> {
    range: Range<usize>,
    lower: String,
    raw: &'a str,
}

fn tokenize(text: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices() {
        let part_of_word = c.is_alphanumeric() || (c == '\'' && start.is_some());
        match (part_of_word, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                tokens.push(token(text, s..i));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        tokens.push(token(text, s..text.len()));
    }
    tokens
}

fn token(text: &str, range: Range<usize>) -> Token<'_> {
    let raw = text[range.clone()].trim_end_matches('\'');
    let range = range.start..range.start + raw.len();
    Token {
        range,
        lower: raw.to_lowercase(),
        raw,
    }
}

fn repeated(tokens: &[Token<'_>]) -> Vec<Echo> {
    let mut last_seen: HashMap<&str, usize> = HashMap::new();
    let mut echoes = Vec::new();
    for (i, t) in tokens.iter().enumerate() {
        let word = t.lower.as_str();
        if word.chars().count() < MIN_ECHO_LEN || STOPWORDS.contains(&word) {
            continue;
        }
        if let Some(&prev) = last_seen.get(word)
            && i - prev <= ECHO_WINDOW
        {
            echoes.push(Echo {
                kind: EchoKind::Repeated,
                range: t.range.clone(),
                word: word.to_string(),
                earlier: Some(tokens[prev].range.clone()),
            });
        }
        last_seen.insert(word, i);
    }
    echoes
}

fn crutches(text: &str, tokens: &[Token<'_>]) -> Vec<Echo> {
    let mut echoes = Vec::new();
    for crutch in CRUTCHES {
        let words: Vec<&str> = crutch.split(' ').collect();
        for (i, window) in tokens.windows(words.len()).enumerate() {
            if window.iter().zip(&words).all(|(t, w)| t.lower == *w) {
                let range = tokens[i].range.start..tokens[i + words.len() - 1].range.end;
                echoes.push(Echo {
                    kind: EchoKind::Crutch,
                    word: text[range.clone()].to_lowercase(),
                    range,
                    earlier: None,
                });
            }
        }
    }
    echoes
}

fn same_openers(text: &str, tokens: &[Token<'_>]) -> Vec<Echo> {
    let mut openers: Vec<&Token<'_>> = Vec::new();
    let mut at_start = true;
    let mut prev_end = 0;
    for t in tokens {
        let between = &text[prev_end..t.range.start];
        if between.contains(['.', '!', '?']) || between.contains("\n\n") {
            at_start = true;
        }
        if at_start {
            openers.push(t);
            at_start = false;
        }
        prev_end = t.range.end;
    }

    let mut echoes = Vec::new();
    let mut run_start = 0;
    for i in 1..=openers.len() {
        let continues = i < openers.len() && openers[i].lower == openers[run_start].lower;
        if continues {
            continue;
        }
        if i - run_start >= SAME_OPENER_RUN {
            for t in &openers[run_start..i] {
                echoes.push(Echo {
                    kind: EchoKind::SameOpener,
                    range: t.range.clone(),
                    word: t.raw.to_lowercase(),
                    earlier: None,
                });
            }
        }
        run_start = i;
    }
    echoes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str, kind: EchoKind) -> Vec<String> {
        find_echoes(text)
            .into_iter()
            .filter(|e| e.kind == kind)
            .map(|e| e.word)
            .collect()
    }

    #[test]
    fn finds_a_close_repeat() {
        let text = "The lighthouse stood alone. Beyond the lighthouse, the sea.";
        let echoes: Vec<_> = find_echoes(text)
            .into_iter()
            .filter(|e| e.kind == EchoKind::Repeated)
            .collect();
        assert_eq!(echoes.len(), 1);
        assert_eq!(&text[echoes[0].range.clone()], "lighthouse");
        assert_eq!(&text[echoes[0].earlier.clone().unwrap()], "lighthouse");
    }

    #[test]
    fn ignores_short_and_common_words() {
        assert!(
            kinds(
                "She had a map. She had a pen. That was that.",
                EchoKind::Repeated
            )
            .is_empty()
        );
    }

    #[test]
    fn ignores_a_distant_repeat() {
        let filler = "and so on ".repeat(20);
        let text = format!("The harbour was quiet. {filler} The harbour woke.");
        assert!(kinds(&text, EchoKind::Repeated).is_empty());
    }

    #[test]
    fn finds_crutches_and_phrases() {
        let found = kinds("She just began to run, kind of.", EchoKind::Crutch);
        assert_eq!(found, vec!["just", "began to", "kind of"]);
    }

    #[test]
    fn finds_same_openers() {
        let text = "She ran. She fell. She rose. Then it rained.";
        assert_eq!(kinds(text, EchoKind::SameOpener), vec!["she", "she", "she"]);
    }

    #[test]
    fn two_same_openers_are_fine() {
        assert!(kinds("She ran. She fell. Then it rained.", EchoKind::SameOpener).is_empty());
    }

    #[test]
    fn ranges_are_on_char_boundaries() {
        let text = "Café lights. The café was very bright, café café.";
        for e in find_echoes(text) {
            assert!(text.is_char_boundary(e.range.start) && text.is_char_boundary(e.range.end));
        }
    }
}
