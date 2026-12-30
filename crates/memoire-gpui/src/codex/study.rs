//! What the codex learns from reading a binder: who is in which chapter, names
//! with no entry yet, and guesses about the book. Reading and counting take a
//! while, so the screen does both in the background.

use memoire_core::codex::{self, BookGuess, BookScope, Entity as Entry, NameCandidate};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

#[derive(Default)]
pub(super) struct Guessed {
    pub(super) chapters: usize,
    pub(super) guesses: Vec<BookGuess>,
}

#[derive(Default)]
pub(super) struct Study {
    pub(super) chapters: Vec<String>,
    pub(super) counts: HashMap<String, Vec<usize>>,
    pub(super) unknown: Vec<NameCandidate>,
    pub(super) guesses: HashMap<BookScope, Guessed>,
}

impl Study {
    pub(super) fn total(&self, path: &str) -> usize {
        self.counts.get(path).map_or(0, |c| c.iter().sum())
    }

    pub(super) fn row(&self, path: &str) -> Vec<usize> {
        self.counts
            .get(path)
            .cloned()
            .unwrap_or_else(|| vec![0; self.chapters.len()])
    }

    pub(super) fn chapter(i: usize) -> String {
        format!("Ch {}", i + 1)
    }

    pub(super) fn chapter_title(&self, i: usize, cx: &gpui::App) -> String {
        match self.chapters.get(i) {
            Some(name) => format!("Ch {} · {}", i + 1, crate::titles::title_of(name, cx)),
            None => Self::chapter(i),
        }
    }
}

pub(super) fn read_all(writings: Vec<(String, PathBuf)>) -> Vec<(String, String)> {
    writings
        .into_iter()
        .filter_map(|(name, path)| Some((name, memoire_core::disk::read_to_string(path).ok()?)))
        .collect()
}

fn guesses(texts: &[(String, String)]) -> HashMap<BookScope, Guessed> {
    let scopes: HashSet<BookScope> = texts
        .iter()
        .filter_map(|(name, _)| BookScope::piece_of(name))
        .flat_map(|piece| [BookScope::whole(&piece.binder), piece])
        .collect();
    scopes
        .into_iter()
        .map(|scope| {
            let texts: Vec<&str> = texts
                .iter()
                .filter(|(name, _)| scope.covers(name))
                .map(|(_, text)| text.as_str())
                .collect();
            let guessed = Guessed {
                chapters: texts.len(),
                guesses: codex::guess_book(texts),
            };
            (scope, guessed)
        })
        .collect()
}

pub(super) fn study(entries: Vec<Entry>, texts: Vec<(String, String)>) -> Study {
    let chapters: Vec<String> = texts.iter().map(|(name, _)| name.clone()).collect();
    let unknown = codex::unknown_names(&entries, &texts, 3);
    let guesses = guesses(&texts);
    let matrix = codex::matrix(entries, texts);
    let scenes: HashMap<&str, &HashMap<String, usize>> = matrix
        .scenes
        .iter()
        .map(|s| (s.name.as_str(), &s.counts))
        .collect();
    let counts = matrix
        .entities
        .iter()
        .map(|entry| {
            let row = chapters
                .iter()
                .map(|name| {
                    scenes
                        .get(name.as_str())
                        .and_then(|c| c.get(&entry.path))
                        .copied()
                        .unwrap_or(0)
                })
                .collect();
            (entry.path.clone(), row)
        })
        .collect();
    Study {
        chapters,
        counts,
        unknown,
        guesses,
    }
}
