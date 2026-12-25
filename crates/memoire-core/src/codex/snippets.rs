//! The passages that mention one entry, as short excerpts.

use super::*;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SnippetPart {
    pub text: String,
    pub hit: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MentionSnippet {
    pub paragraph: usize,
    pub parts: Vec<SnippetPart>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WritingMentions {
    pub name: String,
    pub count: usize,
    pub snippets: Vec<MentionSnippet>,
}

pub(super) const SNIPPET_MAX: usize = 280;
pub(super) const SNIPPET_CONTEXT: usize = 110;

pub(super) fn ends_sentence(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | '…' | '\n')
}

pub(super) fn closes_quote(c: char) -> bool {
    matches!(c, '"' | '\'' | ')' | '\u{201D}' | '\u{2019}' | '*' | '_')
}

pub(super) fn sentence_bounds(p: &str, start: usize, end: usize) -> (usize, usize) {
    let from = p[..start]
        .char_indices()
        .rev()
        .find(|&(_, c)| ends_sentence(c))
        .map(|(i, c)| {
            let after = i + c.len_utf8();
            after
                + p[after..]
                    .chars()
                    .take_while(|&c| closes_quote(c))
                    .map(char::len_utf8)
                    .sum::<usize>()
        })
        .unwrap_or(0)
        .min(start);
    let to = p[end..]
        .char_indices()
        .find(|&(_, c)| ends_sentence(c))
        .map(|(i, c)| {
            let after = end + i + c.len_utf8();
            after
                + p[after..]
                    .chars()
                    .take_while(|&c| closes_quote(c))
                    .map(char::len_utf8)
                    .sum::<usize>()
        })
        .unwrap_or(p.len());
    (from, to)
}

pub(super) fn floor_boundary(s: &str, mut i: usize) -> usize {
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}
pub(super) fn ceil_boundary(s: &str, mut i: usize) -> usize {
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

pub(super) fn clean_markdown(text: &str) -> String {
    text.replace("**", "").replace('*', "")
}

pub(super) fn snippet(
    paragraph: &str,
    number: usize,
    from: usize,
    to: usize,
    hits: &[(usize, usize)],
) -> MentionSnippet {
    let (mut from, mut to) = (from, to);
    let (mut lead, mut tail) = ("", "");
    if to - from > SNIPPET_MAX {
        let first = hits.first().map_or(from, |h| h.0);
        let last = hits.last().map_or(to, |h| h.1);
        let window_from =
            floor_boundary(paragraph, first.saturating_sub(SNIPPET_CONTEXT).max(from));
        let window_to = ceil_boundary(paragraph, (last + SNIPPET_CONTEXT).min(to));
        if window_from > from {
            from = window_from;
            lead = "…";
        }
        if window_to < to {
            to = window_to;
            tail = "…";
        }
    }
    let mut parts = Vec::new();
    let mut at = from;
    let push = |text: &str, hit: bool, parts: &mut Vec<SnippetPart>| {
        if !text.is_empty() {
            parts.push(SnippetPart {
                text: if hit {
                    text.to_string()
                } else {
                    clean_markdown(text)
                },
                hit,
            });
        }
    };
    for &(start, end) in hits {
        if start < at || end > to {
            continue;
        }
        push(&paragraph[at..start], false, &mut parts);
        push(&paragraph[start..end], true, &mut parts);
        at = end;
    }
    push(&paragraph[at..to], false, &mut parts);
    if let Some(first) = parts.first_mut().filter(|p| !p.hit) {
        first.text = first
            .text
            .trim_start_matches(|c: char| c == '#' || c == '>' || c == '-' || c.is_whitespace())
            .to_string();
    }
    if let Some(last) = parts.last_mut().filter(|p| !p.hit) {
        last.text = last.text.trim_end().to_string();
    }
    parts.retain(|p| !p.text.is_empty());
    if !lead.is_empty() {
        parts.insert(
            0,
            SnippetPart {
                text: lead.to_string(),
                hit: false,
            },
        );
    }
    if !tail.is_empty() {
        parts.push(SnippetPart {
            text: tail.to_string(),
            hit: false,
        });
    }
    MentionSnippet {
        paragraph: number,
        parts,
    }
}

pub fn excerpt(paragraph: &str, hit: std::ops::Range<usize>) -> Vec<SnippetPart> {
    let (from, to) = sentence_bounds(paragraph, hit.start, hit.end);
    snippet(paragraph, 1, from, to, &[(hit.start, hit.end)]).parts
}

pub fn mention_snippets(
    entities: &[Entity],
    path: &str,
    writings: &[(String, String)],
) -> Vec<WritingMentions> {
    let Some(target) = entities.iter().position(|e| e.path == path) else {
        return Vec::new();
    };
    let matcher = Matcher::new(entities);
    let mut out = Vec::new();
    for (name, content) in writings {
        let (_, body) = split_front_matter(content);
        let mut snippets = Vec::new();
        let mut count = 0;
        let paragraphs = body.split("\n\n").map(str::trim).filter(|p| !p.is_empty());
        for (index, paragraph) in paragraphs.enumerate() {
            let hits: Vec<(usize, usize)> = matcher
                .find(paragraph)
                .into_iter()
                .filter(|h| h.entity == target)
                .map(|h| (h.start, h.end))
                .collect();
            count += hits.len();
            let mut i = 0;
            while i < hits.len() {
                let (from, to) = sentence_bounds(paragraph, hits[i].0, hits[i].1);
                let mut j = i + 1;
                while j < hits.len() && hits[j].0 < to {
                    j += 1;
                }
                snippets.push(snippet(paragraph, index + 1, from, to, &hits[i..j]));
                i = j;
            }
        }
        if count > 0 {
            out.push(WritingMentions {
                name: name.clone(),
                count,
                snippets,
            });
        }
    }
    out
}
