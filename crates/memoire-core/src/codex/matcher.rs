//! Finding entries named in text, and which writings name which.

use super::*;

pub(super) fn fold_case(text: &str) -> String {
    text.chars()
        .map(|c| {
            let mut lower = c.to_lowercase();
            match (lower.next(), lower.next()) {
                (Some(l), None) if l.len_utf8() == c.len_utf8() => l,
                _ => c,
            }
        })
        .collect()
}

pub(super) fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    pub entity: usize,
    pub start: usize,
    pub end: usize,
}

pub struct Matcher {
    sensitive: Option<(AhoCorasick, Vec<usize>)>,
    insensitive: Option<(AhoCorasick, Vec<usize>)>,
}

impl Matcher {
    pub fn new(entities: &[Entity]) -> Self {
        let mut sensitive = (Vec::new(), Vec::new());
        let mut insensitive = (Vec::new(), Vec::new());
        for (i, entity) in entities.iter().enumerate() {
            for term in entity.terms() {
                match entity.match_mode {
                    MatchMode::CaseSensitive => {
                        sensitive.0.push(term.to_string());
                        sensitive.1.push(i);
                    }
                    MatchMode::Insensitive => {
                        insensitive.0.push(fold_case(term));
                        insensitive.1.push(i);
                    }
                    MatchMode::Off => {}
                }
            }
        }
        let build = |(patterns, owners): (Vec<String>, Vec<usize>)| {
            if patterns.is_empty() {
                return None;
            }
            AhoCorasick::builder()
                .match_kind(MatchKind::Standard)
                .build(&patterns)
                .ok()
                .map(|ac| (ac, owners))
        };
        Matcher {
            sensitive: build(sensitive),
            insensitive: build(insensitive),
        }
    }

    pub fn find(&self, text: &str) -> Vec<Hit> {
        let mut hits = Vec::new();
        let folded = if self.insensitive.is_some() {
            fold_case(text)
        } else {
            String::new()
        };
        let searches = [
            (self.sensitive.as_ref(), text),
            (self.insensitive.as_ref(), folded.as_str()),
        ];
        for (automaton, haystack) in searches {
            let Some((ac, owners)) = automaton else {
                continue;
            };
            for m in ac.find_overlapping_iter(haystack) {
                let (start, end) = (m.start(), m.end());
                let before = text[..start].chars().next_back();
                let after = text[end..].chars().next();
                if before.is_some_and(is_word_char) || after.is_some_and(is_word_char) {
                    continue;
                }
                hits.push(Hit {
                    entity: owners[m.pattern().as_usize()],
                    start,
                    end,
                });
            }
        }
        hits.sort_by(|a, b| {
            a.start
                .cmp(&b.start)
                .then((b.end - b.start).cmp(&(a.end - a.start)))
        });
        let mut kept: Vec<Hit> = Vec::with_capacity(hits.len());
        for hit in hits {
            if kept.last().is_none_or(|last| hit.start >= last.end) {
                kept.push(hit);
            }
        }
        kept
    }

    pub fn counts(&self, text: &str) -> HashMap<usize, usize> {
        let mut counts = HashMap::new();
        for hit in self.find(text) {
            *counts.entry(hit.entity).or_insert(0) += 1;
        }
        counts
    }
}

pub fn rename_mentions(text: &str, from: &str, to: &str, mode: MatchMode) -> (String, usize) {
    let entry = Entity {
        path: String::new(),
        scope: None,
        name: from.to_string(),
        kind: EntityKind::Character,
        aliases: Vec::new(),
        summary: String::new(),
        fields: Vec::new(),
        relationships: Vec::new(),
        match_mode: match mode {
            MatchMode::Off => MatchMode::CaseSensitive,
            mode => mode,
        },
        pinned: false,
        notes: String::new(),
    };
    let hits = Matcher::new(&[entry]).find(text);
    if hits.is_empty() {
        return (text.to_string(), 0);
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for hit in &hits {
        out.push_str(&text[at..hit.start]);
        out.push_str(to);
        at = hit.end;
    }
    out.push_str(&text[at..]);
    (out, hits.len())
}

#[derive(Debug, Clone, Serialize)]
pub struct SceneMentions {
    pub name: String,
    pub counts: HashMap<String, usize>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Matrix {
    pub entities: Vec<Entity>,
    pub scenes: Vec<SceneMentions>,
}

pub fn matrix(entities: Vec<Entity>, writings: Vec<(String, String)>) -> Matrix {
    let matcher = Matcher::new(&entities);
    let mut scenes: Vec<SceneMentions> = writings
        .into_iter()
        .map(|(name, content)| {
            let counts = matcher
                .counts(&content)
                .into_iter()
                .map(|(i, n)| (entities[i].path.clone(), n))
                .collect();
            SceneMentions { name, counts }
        })
        .collect();
    scenes.sort_by(|a, b| a.name.cmp(&b.name));
    Matrix { entities, scenes }
}
