//! An entry being edited: its text fields, what it was when opened or last
//! saved, and how to tell whether it changed.

use gpui::{App, Entity, Subscription};
use memoire_core::codex::{
    Entity as Entry, EntityInput, EntityKind, Field, MatchMode, Relationship,
};

use crate::ui::field::TextField;

/// A sheet as it would be saved, trimmed and with empty rows dropped, to
/// tell whether it changed (`normalized`, `comparable`).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Draft {
    pub scope: Option<String>,
    pub name: String,
    pub kind: EntityKind,
    pub aliases: Vec<String>,
    pub summary: String,
    pub fields: Vec<(String, String)>,
    pub relationships: Vec<(String, String)>,
    pub match_mode: MatchMode,
    pub pinned: bool,
    pub notes: String,
}

impl Draft {
    pub fn of(entry: &Entry) -> Self {
        Self {
            scope: entry.scope.clone(),
            name: entry.name.trim().to_string(),
            kind: entry.kind,
            aliases: entry.aliases.clone(),
            summary: entry.summary.trim().to_string(),
            fields: entry
                .fields
                .iter()
                .map(|f| (f.key.trim().to_string(), f.value.trim().to_string()))
                .filter(|(k, v)| !k.is_empty() && !v.is_empty())
                .collect(),
            relationships: entry
                .relationships
                .iter()
                .map(|r| (r.to.trim().to_string(), r.kind.trim().to_string()))
                .filter(|(to, _)| !to.is_empty())
                .collect(),
            match_mode: entry.match_mode,
            pinned: entry.pinned,
            notes: entry.notes.trim().to_string(),
        }
    }

    /// A new sheet with nothing typed into it: fine to drop.
    pub fn is_blank(&self) -> bool {
        self.name.is_empty()
            && self.aliases.is_empty()
            && self.summary.is_empty()
            && self.notes.is_empty()
            && self.fields.is_empty()
            && self.relationships.is_empty()
    }

    pub fn input(&self) -> EntityInput {
        EntityInput {
            scope: self.scope.clone(),
            name: self.name.clone(),
            kind: self.kind,
            aliases: self.aliases.clone(),
            summary: self.summary.clone(),
            fields: self
                .fields
                .iter()
                .map(|(key, value)| Field {
                    key: key.clone(),
                    value: value.clone(),
                })
                .collect(),
            relationships: self
                .relationships
                .iter()
                .map(|(to, kind)| Relationship {
                    to: to.clone(),
                    kind: kind.clone(),
                })
                .collect(),
            match_mode: self.match_mode,
            pinned: self.pinned,
            notes: self.notes.clone(),
        }
    }

    /// The entry as it stands, filed at `path`: what the assistant reads.
    pub fn entry(&self, path: &str) -> Entry {
        let input = self.input();
        Entry {
            path: path.to_string(),
            scope: input.scope,
            name: input.name,
            kind: input.kind,
            aliases: input.aliases,
            summary: input.summary,
            fields: input.fields,
            relationships: input.relationships,
            match_mode: input.match_mode,
            pinned: input.pinned,
            notes: input.notes,
        }
    }
}

/// One entry being edited: its fields as text fields.
pub(super) struct Sheet {
    /// Where it was read from; none until a new sheet is first saved.
    pub path: Option<String>,
    /// What it was when opened or last saved.
    pub saved: Draft,
    pub kind: EntityKind,
    pub scope: Option<String>,
    pub match_mode: MatchMode,
    pub pinned: bool,
    pub name: Entity<TextField>,
    /// Its other names, split by commas.
    pub aliases: Entity<TextField>,
    pub summary: Entity<TextField>,
    pub notes: Entity<TextField>,
    pub fields: Vec<(Entity<TextField>, Entity<TextField>)>,
    pub relationships: Vec<(Entity<TextField>, Entity<TextField>)>,
    /// Asking whether to delete it.
    pub confirming: bool,
    pub _subscriptions: Vec<Subscription>,
}

impl Sheet {
    pub fn draft(&self, cx: &App) -> Draft {
        let text = |f: &Entity<TextField>| f.read(cx).text().trim().to_string();
        let mut aliases: Vec<String> = Vec::new();
        for alias in text(&self.aliases).split(',').map(str::trim) {
            if !alias.is_empty() && !aliases.iter().any(|a| a == alias) {
                aliases.push(alias.to_string());
            }
        }
        Draft {
            scope: self.scope.clone(),
            name: text(&self.name),
            kind: self.kind,
            aliases,
            summary: text(&self.summary),
            fields: self
                .fields
                .iter()
                .map(|(k, v)| (text(k), text(v)))
                .filter(|(k, v)| !k.is_empty() && !v.is_empty())
                .collect(),
            relationships: self
                .relationships
                .iter()
                .map(|(to, kind)| (text(to), text(kind)))
                .filter(|(to, _)| !to.is_empty())
                .collect(),
            match_mode: self.match_mode,
            pinned: self.pinned,
            notes: text(&self.notes),
        }
    }

    pub fn is_dirty(&self, cx: &App) -> bool {
        self.path.is_none() || self.draft(cx) != self.saved
    }

    /// The fields with a name but nothing in them yet: what a draft fills.
    pub fn empty_fields(&self, cx: &App) -> Vec<String> {
        self.fields
            .iter()
            .map(|(k, v)| (k.read(cx).text().trim(), v.read(cx).text().trim()))
            .filter(|(k, v)| !k.is_empty() && v.is_empty())
            .map(|(k, _)| k.to_string())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(fields: &[(&str, &str)]) -> Entry {
        Entry {
            path: "Codex/Characters/Ari.md".into(),
            scope: None,
            name: " Ari ".into(),
            kind: EntityKind::Character,
            aliases: vec!["the girl".into()],
            summary: String::new(),
            fields: fields
                .iter()
                .map(|(k, v)| Field {
                    key: k.to_string(),
                    value: v.to_string(),
                })
                .collect(),
            relationships: Vec::new(),
            match_mode: MatchMode::CaseSensitive,
            pinned: false,
            notes: String::new(),
        }
    }

    #[test]
    fn a_draft_drops_empty_rows_and_trims() {
        let draft = Draft::of(&entry(&[("role", " hero "), ("arc", "")]));
        assert_eq!(draft.name, "Ari");
        assert_eq!(draft.fields, vec![("role".to_string(), "hero".to_string())]);
        assert!(!draft.is_blank());
        // An empty template field doesn't make a sheet differ from its file.
        assert_eq!(draft, Draft::of(&entry(&[("role", "hero")])));
        assert_eq!(Draft::of(&draft.entry("Codex/Characters/Ari.md")), draft);
    }
}
