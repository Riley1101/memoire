//! The codex's kinds as the app names them: shared by the codex and the
//! editor's mentions, which the browser build has without the codex.

use memoire_core::codex::EntityKind;

/// The kinds, as the codex names them, with the fields a new entry of each
/// starts with (`KINDS`).
pub const KINDS: [(EntityKind, &str, &str, &[&str]); 4] = [
    (
        EntityKind::Character,
        "Character",
        "Characters",
        &["role", "appearance", "personality", "goals", "arc"],
    ),
    (
        EntityKind::Location,
        "Place",
        "Places",
        &["region", "description", "atmosphere"],
    ),
    (
        EntityKind::Faction,
        "Faction",
        "Factions",
        &["leader", "goals", "members"],
    ),
    (
        EntityKind::Item,
        "Thing",
        "Things",
        &["owner", "description", "properties"],
    ),
];

pub(crate) fn kind_info(kind: EntityKind) -> (&'static str, &'static str, &'static [&'static str]) {
    KINDS
        .iter()
        .find(|(k, ..)| *k == kind)
        .map(|(_, label, plural, fields)| (*label, *plural, *fields))
        .unwrap_or(("Character", "Characters", &[]))
}
