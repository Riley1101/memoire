//! The codex: characters, locations, factions and items a story keeps track of.
//!
//! Each entry is a markdown file under a `Codex/` folder, either inside a binder
//! (`Novel/Codex/Characters/Aria.md`) or at the top of the content directory
//! (`Codex/Locations/The Iron Citadel.md`) for entries every binder shares. The
//! sheet lives in YAML front matter and the body holds free notes:
//!
//! ```text
//! ---
//! codex: character
//! aliases: [Ari]
//! summary: Exiled heir who hunts the man who burned Veyra.
//! fields:
//!   appearance: Ash-grey eyes, burn scar on her left hand.
//! relationships:
//!   - { to: Kael, kind: rival }
//! ---
//! Free notes...
//! ```
//!
//! One file in a binder's codex isn't an entry: `About this book.md`, what the
//! companion should know about the whole book (`codex/book.rs`).
//!
//! Keys the codex doesn't know are kept as they were. Being plain files, entries
//! sync and version like any other writing; `library` keeps them out of the
//! writing lists.

use crate::error::CodexError;
use crate::library::{self, DEFAULT_EXTENSION};
use aho_corasick::{AhoCorasick, MatchKind};
use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;

mod assistant;
mod book;
mod entity;
mod insights;
mod matcher;
mod snippets;

pub use assistant::*;
pub use book::*;
pub(crate) use book::{page_in_the_way, stash_book, unstash_book};
pub use entity::*;
pub use insights::{
    NameCandidate, NearMiss, PresenceNote, near_misses, presence_notes, unknown_names,
};
pub use matcher::*;
pub use snippets::*;

pub const CODEX_DIR: &str = "Codex";

const CONTEXT_NOTES_CHARS: usize = 600;
pub fn is_codex_name(name: &str) -> bool {
    let dirs: Vec<&str> = match name.rsplit_once('/') {
        Some((dir, _)) => dir.split('/').collect(),
        None => return false,
    };
    dirs.first() == Some(&CODEX_DIR) || dirs.get(1) == Some(&CODEX_DIR)
}

pub fn is_codex_folder(path: &str) -> bool {
    let dirs: Vec<&str> = path.split('/').collect();
    dirs.first() == Some(&CODEX_DIR) || dirs.get(1) == Some(&CODEX_DIR)
}

pub fn ensure_not_reserved(path: &str, is_file: bool) -> Result<(), CodexError> {
    let reserved = if is_file {
        is_codex_name(path)
    } else {
        is_codex_folder(path)
    };
    if reserved {
        return Err(CodexError::Reserved {
            name: CODEX_DIR,
            used_for: "the codex",
        });
    }
    let dir = if is_file {
        crate::name::dir(path)
    } else {
        path
    };
    if crate::images::is_images_folder(dir) {
        return Err(CodexError::Reserved {
            name: crate::images::IMAGES_DIR,
            used_for: "pictures",
        });
    }
    Ok(())
}

pub fn ensure_relative(path: &str) -> Result<(), CodexError> {
    let bad = path.is_empty()
        || path.starts_with('/')
        || path.contains('\\')
        || path.contains(':')
        || path
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == "..");
    if bad {
        return Err(CodexError::InvalidPath(path.to_owned()));
    }
    Ok(())
}

fn ensure_binder(binder: &str) -> Result<(), CodexError> {
    ensure_relative(binder)?;
    if binder.contains('/') {
        return Err(CodexError::NotBinder(binder.to_owned()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuity_numbers_the_scene_and_gives_whole_sheets() {
        let mut aria = entity("Aria", &[], MatchMode::CaseSensitive);
        aria.fields.push(Field {
            key: "scar".into(),
            value: "left hand".into(),
        });
        let message = continuity_message(
            &[aria],
            "---\nstatus: draft\n---\nOne.\n\n\n\nTwo, with her right hand.",
        );
        assert!(message.contains("Scar: left hand"));
        assert!(message.contains("[1] One.\n\n[2] Two, with her right hand."));
        assert!(!message.contains("status"));
        let parsed: Continuity = serde_json::from_str(
            r#"{"clashes":[{"entry":"Aria","sheet":"left hand","writing":"right hand","paragraph":2}]}"#,
        )
        .unwrap();
        assert_eq!(parsed.clashes[0].paragraph, 2);
    }

    #[test]
    fn a_rename_changes_whole_word_mentions_only() {
        let text = "Kael met Kaelin. kael waved. Kael's sword.";
        let (renamed, n) = rename_mentions(text, "Kael", "Kaelan", MatchMode::CaseSensitive);
        assert_eq!(n, 2);
        assert_eq!(renamed, "Kaelan met Kaelin. kael waved. Kaelan's sword.");
        let (renamed, n) = rename_mentions(text, "Kael", "Kaelan", MatchMode::Insensitive);
        assert_eq!(n, 3);
        assert_eq!(renamed, "Kaelan met Kaelin. Kaelan waved. Kaelan's sword.");
        assert_eq!(rename_mentions(text, "Kael", "X", MatchMode::Off).1, 2);
        assert_eq!(
            rename_mentions("Nobody", "Kael", "X", MatchMode::Off),
            ("Nobody".into(), 0)
        );
    }
    use tempfile::tempdir;

    #[test]
    fn mention_snippets_quote_the_sentence_and_mark_the_name() {
        let mara = entity("Mara Quill", &["Mara"], MatchMode::CaseSensitive);
        let writings = vec![(
            "Novel/Lamp Room.md".to_string(),
            "---\nstatus: draft\n---\n\n# The Lamp Room\n\nThe bell was quiet. Mara climbed the steps. It was Mara Quill's light now.\n\nNo one else came.\n\n> \"Mara,\" he said.".to_string(),
        )];
        let found = mention_snippets(&[mara], "Novel/Codex/Characters/Mara Quill.md", &writings);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].count, 3);
        let texts: Vec<String> = found[0]
            .snippets
            .iter()
            .map(|s| {
                s.parts
                    .iter()
                    .map(|p| {
                        if p.hit {
                            format!("[{}]", p.text)
                        } else {
                            p.text.clone()
                        }
                    })
                    .collect()
            })
            .collect();
        assert_eq!(
            texts,
            vec![
                "[Mara] climbed the steps.",
                "It was [Mara Quill]'s light now.",
                "\"[Mara],\" he said."
            ]
        );
        assert_eq!(found[0].snippets[0].paragraph, 2);
        assert_eq!(found[0].snippets[2].paragraph, 4);
    }

    fn entity(name: &str, aliases: &[&str], mode: MatchMode) -> Entity {
        Entity {
            path: format!("Novel/Codex/Characters/{name}.md"),
            scope: Some("Novel".into()),
            name: name.into(),
            kind: EntityKind::Character,
            aliases: aliases
                .iter()
                .map(std::string::ToString::to_string)
                .collect(),
            summary: format!("{name} summary."),
            fields: Vec::new(),
            relationships: Vec::new(),
            match_mode: mode,
            pinned: false,
            notes: String::new(),
        }
    }

    fn input(name: &str) -> EntityInput {
        EntityInput {
            scope: Some("Novel".into()),
            name: name.into(),
            kind: EntityKind::Character,
            aliases: vec!["Ari".into()],
            summary: "Exiled heir.".into(),
            fields: vec![Field {
                key: "appearance".into(),
                value: "Grey eyes".into(),
            }],
            relationships: vec![Relationship {
                to: "Kael".into(),
                kind: "rival".into(),
            }],
            match_mode: MatchMode::CaseSensitive,
            pinned: false,
            notes: "Hates the sea.".into(),
        }
    }

    #[test]
    fn codex_names_are_recognised_at_top_level_and_in_binders() {
        assert!(is_codex_name("Codex/Characters/Aria.md"));
        assert!(is_codex_name("Novel/Codex/Characters/Aria.md"));
        assert!(!is_codex_name("Codex.md"));
        assert!(!is_codex_name("Novel/Codex.md"));
        assert!(!is_codex_name("Novel/Ch 1/Codex/Scene.md"));
        assert!(is_codex_folder("Novel/Codex"));
        assert!(!is_codex_folder("Novel/Chapter 1"));
    }

    #[test]
    fn paths_outside_the_content_directory_are_refused() {
        let dir = tempdir().unwrap();
        assert!(delete_entity(dir.path(), "Novel/Codex/../../../etc/passwd").is_err());
        assert!(delete_entity(dir.path(), "/Codex/Characters/Aria.md").is_err());
        let mut sneaky = input("Aria");
        sneaky.scope = Some("../outside".into());
        assert!(save_entity(dir.path(), &sneaky, None).is_err());
        assert!(list_entities(dir.path(), Some("..")).is_err());
        assert!(ensure_not_reserved("Novel/Codex", false).is_err());
        assert!(ensure_not_reserved("Codex", false).is_err());
        assert!(ensure_not_reserved("Novel/Codex/Scene.md", true).is_err());
        assert!(ensure_not_reserved("Novel/Chapter 1/Codex notes.md", true).is_ok());
        assert!(ensure_not_reserved("Novel/Images", false).is_err());
        assert!(ensure_not_reserved("Images/Note.md", true).is_err());
        assert!(ensure_not_reserved("Novel/Chapter/Images", false).is_ok());
    }

    #[test]
    fn same_name_different_kind_both_listed() {
        let dir = tempdir().unwrap();
        save_entity(dir.path(), &input("Raven"), None).unwrap();
        let mut item = input("Raven");
        item.kind = EntityKind::Item;
        save_entity(dir.path(), &item, None).unwrap();
        assert_eq!(list_entities(dir.path(), Some("Novel")).unwrap().len(), 2);
    }

    #[test]
    fn entries_round_trip_and_keep_unknown_keys() {
        let existing = "---\ncodex: character\ntags: [hero]\n---\nold notes\n";
        let content = render_entity(&input("Aria"), Some(existing));
        assert!(content.contains("tags:"));
        let parsed = parse_entity("Novel/Codex/Characters/Aria.md", &content);
        assert_eq!(parsed.name, "Aria");
        assert_eq!(parsed.scope.as_deref(), Some("Novel"));
        assert_eq!(parsed.aliases, vec!["Ari".to_string()]);
        assert_eq!(parsed.fields, input("Aria").fields);
        assert_eq!(parsed.relationships, input("Aria").relationships);
        assert_eq!(parsed.notes, "Hates the sea.");
    }

    #[test]
    fn kind_falls_back_to_folder_and_notes_without_front_matter() {
        let parsed = parse_entity("Codex/Locations/Veyra.md", "Just notes.");
        assert_eq!(parsed.kind, EntityKind::Location);
        assert_eq!(parsed.scope, None);
        assert_eq!(parsed.notes, "Just notes.");
    }

    #[test]
    fn save_moves_renamed_entries_and_refuses_clashes() {
        let dir = tempdir().unwrap();
        let saved = save_entity(dir.path(), &input("Aria"), None).unwrap();
        assert_eq!(saved.path, "Novel/Codex/Characters/Aria.md");
        assert!(save_entity(dir.path(), &input("Aria"), None).is_err());

        let renamed = save_entity(dir.path(), &input("Arya"), Some(&saved.path)).unwrap();
        assert!(!dir.path().join(&saved.path).exists());
        assert!(dir.path().join(&renamed.path).exists());

        let listed = list_entities(dir.path(), Some("Novel")).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "Arya");
    }

    #[test]
    fn deleting_the_last_entry_removes_the_empty_codex_folders() {
        let dir = tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Novel")).unwrap();
        std::fs::write(dir.path().join("Novel/Scene.md"), "x").unwrap();
        let aria = save_entity(dir.path(), &input("Aria"), None).unwrap();
        let mut place = input("Veyra");
        place.kind = EntityKind::Location;
        let veyra = save_entity(dir.path(), &place, None).unwrap();

        delete_entity(dir.path(), &aria.path).unwrap();
        assert!(!dir.path().join("Novel/Codex/Characters").exists());
        assert!(dir.path().join("Novel/Codex/Locations").exists());

        delete_entity(dir.path(), &veyra.path).unwrap();
        assert!(!dir.path().join("Novel/Codex").exists());
        assert!(dir.path().join("Novel/Scene.md").exists());
    }

    #[test]
    fn binder_entries_shadow_shared_ones() {
        let dir = tempdir().unwrap();
        save_entity(dir.path(), &input("Aria"), None).unwrap();
        let mut shared = input("Aria");
        shared.scope = None;
        save_entity(dir.path(), &shared, None).unwrap();
        let listed = list_entities(dir.path(), Some("Novel")).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].scope.as_deref(), Some("Novel"));
        assert_eq!(list_entities(dir.path(), None).unwrap()[0].scope, None);
    }

    #[test]
    fn matcher_finds_whole_words_and_possessives() {
        let entities = vec![entity("Aria", &["Ari"], MatchMode::CaseSensitive)];
        let counts =
            Matcher::new(&entities).counts("Aria's sword. Ari ran. Arianne and aria stayed.");
        assert_eq!(counts.get(&0), Some(&2));
    }

    #[test]
    fn matcher_prefers_longest_names_and_honours_case_modes() {
        let entities = vec![
            entity("The Iron Citadel", &[], MatchMode::Insensitive),
            entity("Citadel", &[], MatchMode::CaseSensitive),
            entity("Will", &[], MatchMode::Off),
        ];
        let counts =
            Matcher::new(&entities).counts("They reached the iron citadel. Will the Citadel hold?");
        assert_eq!(counts.get(&0), Some(&1));
        assert_eq!(counts.get(&1), Some(&1));
        assert_eq!(counts.get(&2), None);
    }

    #[test]
    fn a_longer_name_that_fails_the_word_check_does_not_hide_a_shorter_one() {
        let entities = vec![
            entity("Kael", &[], MatchMode::CaseSensitive),
            entity("Kael Dor", &[], MatchMode::CaseSensitive),
        ];
        let hits = Matcher::new(&entities).find("Kael Dora waved.");
        assert_eq!(
            hits,
            vec![Hit {
                entity: 0,
                start: 0,
                end: 4
            }]
        );
    }

    #[test]
    fn insensitive_matching_keeps_offsets_on_non_ascii_text() {
        let entities = vec![entity("Éloise", &[], MatchMode::Insensitive)];
        let text = "İ saw éloise.";
        let hits = Matcher::new(&entities).find(text);
        assert_eq!(hits.len(), 1);
        assert_eq!(&text[hits[0].start..hits[0].end], "éloise");
    }

    #[test]
    fn passages_are_the_paragraphs_that_mention_the_entry() {
        let mut aria = entity("Aria", &["Ari"], MatchMode::Off);
        aria.summary.clear();
        let writings = vec![
            (
                "Novel/a.md".to_string(),
                "---\nsynopsis: Aria waits\n---\nRain fell.\n\nAri drew her sword.".to_string(),
            ),
            (
                "Novel/b.md".to_string(),
                "Aria laughed.\n\nKael did not.".to_string(),
            ),
        ];
        let passages = gather_passages(&aria, &writings, 1_000);
        let texts: Vec<&str> = passages.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(texts, vec!["Ari drew her sword.", "Aria laughed."]);
        assert_eq!(gather_passages(&aria, &writings, 25).len(), 1);

        let message = draft_message(&aria, &["appearance".to_string()], &passages);
        assert!(message.contains("Fill in: the summary, \"appearance\""));
        assert!(message.contains("<passage writing=\"Novel › b\">"));
    }

    #[test]
    fn drafts_keep_only_what_was_asked_for() {
        let draft = SheetDraft {
            kind: "character".into(),
            summary: " A swordswoman. ".into(),
            fields: HashMap::from([
                ("Appearance".to_string(), "Grey eyes".to_string()),
                ("arc".to_string(), " ".to_string()),
                ("favourite food".to_string(), "Figs".to_string()),
            ]),
        }
        .keep_only(&["appearance".to_string(), "arc".to_string()], true);
        assert_eq!(draft.summary, "A swordswoman.");
        assert_eq!(draft.other_kind(EntityKind::Character), None);
        let place = SheetDraft {
            kind: " Place".into(),
            ..SheetDraft::default()
        };
        assert_eq!(
            place.other_kind(EntityKind::Character),
            Some(EntityKind::Location)
        );
        assert_eq!(SheetDraft::default().other_kind(EntityKind::Item), None);
        assert_eq!(
            draft.fields,
            HashMap::from([("Appearance".to_string(), "Grey eyes".to_string())])
        );
    }

    #[test]
    fn matrix_counts_mentions_per_scene() {
        let entities = vec![
            entity("Aria", &[], MatchMode::CaseSensitive),
            entity("Kael", &[], MatchMode::CaseSensitive),
        ];
        let m = matrix(
            entities,
            vec![
                ("Novel/b.md".into(), "Kael.".into()),
                ("Novel/a.md".into(), "Aria and Aria and Kael.".into()),
            ],
        );
        assert_eq!(m.scenes[0].name, "Novel/a.md");
        assert_eq!(
            m.scenes[0].counts.get("Novel/Codex/Characters/Aria.md"),
            Some(&2)
        );
        assert_eq!(
            m.scenes[1].counts.get("Novel/Codex/Characters/Aria.md"),
            None
        );
    }
}
