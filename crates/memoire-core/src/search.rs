//! Find and replace across every writing in the content directory.

use regex::{Regex, RegexBuilder};
use std::ops::Range;

const MAX_MATCHES: usize = 2000;
const PREVIEW_CONTEXT: usize = 60;

#[derive(Debug, Clone, Default)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
}

#[derive(Debug, Clone)]
pub struct SearchMatch {
    pub line: usize,
    pub preview: String,
    pub matched: Range<usize>,
    pub meta: bool,
}

#[derive(Debug, Clone)]
pub struct FileMatches {
    pub name: String,
    pub matches: Vec<SearchMatch>,
}

#[derive(Debug, Clone)]
pub struct SearchResults {
    pub files: Vec<FileMatches>,
    pub total: usize,
    pub truncated: bool,
}

pub fn build_regex(query: &str, options: &SearchOptions) -> Result<Regex, regex::Error> {
    let pattern = if options.regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    let pattern = if options.whole_word {
        format!(r"\b(?:{pattern})\b")
    } else {
        pattern
    };
    RegexBuilder::new(&pattern)
        .case_insensitive(!options.case_sensitive)
        .multi_line(true)
        .build()
}

fn preview(line: &str, start: usize, end: usize) -> SearchMatch {
    let mut from = start;
    for (chars_back, (i, _)) in line[..start].char_indices().rev().enumerate() {
        if chars_back == PREVIEW_CONTEXT {
            break;
        }
        from = i;
    }
    let mut to = end;
    for (count, (i, c)) in line[end..].char_indices().enumerate() {
        if count == PREVIEW_CONTEXT {
            break;
        }
        to = end + i + c.len_utf8();
    }

    let prefix = if from > 0 { "…" } else { "" };
    let suffix = if to < line.len() { "…" } else { "" };
    let before = format!("{prefix}{}", &line[from..start]);
    let text = format!("{before}{}{}{suffix}", &line[start..end], &line[end..to]);
    let matched = before.len()..before.len() + (end - start);
    SearchMatch {
        line: 0,
        preview: text,
        matched,
        meta: false,
    }
}

pub fn search_contents(regex: &Regex, contents: Vec<(String, String)>) -> SearchResults {
    let mut files = Vec::new();
    let mut total = 0;
    let mut truncated = false;

    'files: for (name, content) in contents {
        let mut matches = Vec::new();
        let meta_lines = front_matter_lines(&content);
        for (index, line) in content.lines().enumerate() {
            for m in regex.find_iter(line) {
                if m.start() == m.end() {
                    continue;
                }
                if total >= MAX_MATCHES {
                    truncated = true;
                    if !matches.is_empty() {
                        files.push(FileMatches { name, matches });
                    }
                    break 'files;
                }
                let mut found = preview(line, m.start(), m.end());
                found.line = index + 1;
                found.meta = index < meta_lines;
                matches.push(found);
                total += 1;
            }
        }
        if !matches.is_empty() {
            files.push(FileMatches { name, matches });
        }
    }

    SearchResults {
        files,
        total,
        truncated,
    }
}

fn front_matter_lines(content: &str) -> usize {
    let stripped = crate::export::strip_front_matter(content);
    if stripped.len() == content.len() {
        return 0;
    }
    content[..content.len() - stripped.len()].lines().count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts() -> SearchOptions {
        SearchOptions::default()
    }

    #[test]
    fn finds_case_insensitively_with_utf16_offsets() {
        let re = build_regex("tavern", &opts()).unwrap();
        let results = search_contents(
            &re,
            vec![(
                "a.md".into(),
                "Intro\n😀 The Tavern was loud. tavern!".into(),
            )],
        );
        assert_eq!(results.total, 2);
        let first = &results.files[0].matches[0];
        assert_eq!(first.line, 2);
        assert_eq!(&first.preview[first.matched.clone()], "Tavern");
    }

    #[test]
    fn whole_word_and_case_sensitive() {
        let options = SearchOptions {
            case_sensitive: true,
            whole_word: true,
            regex: false,
        };
        let re = build_regex("Ann", &options).unwrap();
        let results = search_contents(&re, vec![("a.md".into(), "Ann met Anna and ann.".into())]);
        assert_eq!(results.total, 1);
    }

    #[test]
    fn front_matter_matches_are_marked() {
        let re = build_regex("ann", &opts()).unwrap();
        let results = search_contents(
            &re,
            vec![(
                "a.md".into(),
                "---\nsynopsis: \"Ann leaves\"\n---\n\nAnn stays.".into(),
            )],
        );
        let flags: Vec<bool> = results.files[0].matches.iter().map(|m| m.meta).collect();
        assert_eq!(flags, vec![true, false]);
    }

    #[test]
    fn invalid_regex_is_an_error() {
        let options = SearchOptions {
            regex: true,
            ..opts()
        };
        assert!(build_regex("(unclosed", &options).is_err());
    }

    #[test]
    fn long_lines_are_trimmed_around_the_match() {
        let line = format!("{}needle{}", "a".repeat(500), "b".repeat(500));
        let re = build_regex("needle", &opts()).unwrap();
        let results = search_contents(&re, vec![("a.md".into(), line)]);
        let m = &results.files[0].matches[0];
        assert!(m.preview.chars().count() < 140);
        assert!(m.preview.starts_with('…') && m.preview.ends_with('…'));
        assert_eq!(&m.preview[m.matched.clone()], "needle");
    }
}
