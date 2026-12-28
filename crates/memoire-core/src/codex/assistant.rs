//! What the assistant is asked and what it answers: drafting a sheet from
//! the passages that mention an entry, and checking a scene against the sheets.

use super::*;

#[derive(Debug, Clone, PartialEq)]
pub struct Passage {
    pub writing: String,
    pub text: String,
}

pub fn gather_passages(
    entity: &Entity,
    writings: &[(String, String)],
    budget: usize,
) -> Vec<Passage> {
    let mut probe = entity.clone();
    if probe.match_mode == MatchMode::Off {
        probe.match_mode = MatchMode::CaseSensitive;
    }
    let matcher = Matcher::new(std::slice::from_ref(&probe));

    let mut passages = Vec::new();
    let mut used = 0;
    for (name, content) in writings {
        let (_, body) = split_front_matter(content);
        for paragraph in body.split("\n\n").map(str::trim).filter(|p| !p.is_empty()) {
            if matcher.find(paragraph).is_empty() {
                continue;
            }
            let text = truncate(paragraph, 1_200);
            if used + text.len() > budget {
                return passages;
            }
            used += text.len();
            passages.push(Passage {
                writing: name.clone(),
                text,
            });
        }
    }
    passages
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SheetDraft {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub fields: HashMap<String, String>,
}

impl SheetDraft {
    pub fn keep_only(mut self, keys: &[String], want_summary: bool) -> Self {
        let wanted: HashSet<String> = keys.iter().map(|k| k.trim().to_lowercase()).collect();
        self.fields = self
            .fields
            .into_iter()
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .filter(|(k, v)| !v.is_empty() && wanted.contains(&k.to_lowercase()))
            .collect();
        self.summary = if want_summary {
            self.summary.trim().to_string()
        } else {
            String::new()
        };
        self
    }

    pub fn other_kind(&self, filed: EntityKind) -> Option<EntityKind> {
        let kind = match self.kind.trim().to_lowercase().as_str() {
            "place" | "places" | "setting" => EntityKind::Location,
            "group" | "groups" | "organisation" | "organization" => EntityKind::Faction,
            "object" | "objects" | "thing" | "things" | "artifact" | "artefact" => EntityKind::Item,
            "person" | "people" => EntityKind::Character,
            other => EntityKind::parse(other)?,
        };
        (kind != filed).then_some(kind)
    }
}

pub(super) fn render_passages(passages: &[Passage]) -> String {
    passages
        .iter()
        .map(|p| {
            format!(
                "<passage writing=\"{}\">\n{}\n</passage>",
                attr(&crate::library::pretty_title(&p.writing)),
                p.text
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub fn draft_message(entity: &Entity, keys: &[String], passages: &[Passage]) -> String {
    let mut sheet = render_for_model(entity, true);
    if entity.summary.is_empty() {
        sheet.push_str("\n(no summary yet)");
    }
    let mut asked: Vec<String> = keys.iter().map(|k| format!("\"{}\"", k.trim())).collect();
    if entity.summary.is_empty() {
        asked.insert(0, "the summary".to_string());
    }
    let excerpts = render_passages(passages);
    format!(
        "<sheet>\n{sheet}\n</sheet>\n\nFiled as: {}\nFill in: {}\n\n<passages>\n{excerpts}\n</passages>",
        entity.kind.as_str(),
        asked.join(", ")
    )
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Clash {
    #[serde(default)]
    pub entry: String,
    #[serde(default)]
    pub sheet: String,
    #[serde(default)]
    pub writing: String,
    #[serde(default)]
    pub paragraph: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Continuity {
    #[serde(default)]
    pub clashes: Vec<Clash>,
}

pub fn continuity_message(entities: &[Entity], scene: &str) -> String {
    let sheets = entities
        .iter()
        .map(full_sheet)
        .collect::<Vec<_>>()
        .join("\n\n");
    let (_, body) = split_front_matter(scene);
    let paragraphs = body
        .split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .enumerate()
        .map(|(i, p)| format!("[{}] {p}", i + 1))
        .collect::<Vec<_>>()
        .join("\n\n");
    format!("<sheets>\n{sheets}\n</sheets>\n\n<scene>\n{paragraphs}\n</scene>")
}

pub fn full_sheet(entity: &Entity) -> String {
    render_for_model(entity, true)
}

pub(super) fn attr(value: &str) -> String {
    value.replace('"', "'").replace('\n', " ")
}

pub(super) fn truncate(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((idx, _)) => format!("{}…", &text[..idx]),
        None => text.to_string(),
    }
}

pub(super) fn render_for_model(entity: &Entity, full: bool) -> String {
    let mut open = format!(
        "<entity name=\"{}\" kind=\"{}\"",
        attr(&entity.name),
        entity.kind.as_str()
    );
    if !entity.aliases.is_empty() {
        open.push_str(&format!(
            " aliases=\"{}\"",
            attr(&entity.aliases.join(", "))
        ));
    }
    open.push('>');

    let mut lines = vec![open];
    if !entity.summary.is_empty() {
        lines.push(format!("Summary: {}", entity.summary));
    }
    if full {
        for field in &entity.fields {
            lines.push(format!("{}: {}", capitalize(&field.key), field.value));
        }
        if !entity.relationships.is_empty() {
            let rels: Vec<String> = entity
                .relationships
                .iter()
                .map(|r| {
                    if r.kind.is_empty() {
                        r.to.clone()
                    } else {
                        format!("{} ({})", r.to, r.kind)
                    }
                })
                .collect();
            lines.push(format!("Relationships: {}", rels.join("; ")));
        }
        if !entity.notes.is_empty() {
            lines.push(format!(
                "Notes: {}",
                truncate(&entity.notes, CONTEXT_NOTES_CHARS)
            ));
        }
    }
    lines.push("</entity>".to_string());
    lines.join("\n")
}

pub(super) fn capitalize(key: &str) -> String {
    let mut chars = key.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}
