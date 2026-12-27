//! One-off jobs the UI asks for with a button: drafting what a codex sheet
//! leaves empty from the passages that mention it, the same for the page about
//! the whole book, and checking a scene
//! against the sheets of what it names. Each answers in typed JSON. The
//! companion's agents use the continuity check too, so the button and the
//! story reader agree.

use memoire_core::codex::{Book, BookDraft, BookField, Continuity, Entity, Passage, SheetDraft};
use memoire_core::codex::{book_message, continuity_message, draft_message};

use crate::error::AiError;
use crate::provider::{Settings, complete_json};
use crate::usage::Meter;

const BOOK_PROMPT: &str = include_str!("../prompts/codex_book.md");
const CONTINUITY_PROMPT: &str = include_str!("../prompts/codex_continuity.md");
const DRAFT_PROMPT: &str = include_str!("../prompts/codex_draft.md");

pub async fn check_continuity(
    settings: &Settings,
    meter: &Meter,
    entities: &[Entity],
    scene: &str,
) -> Result<Continuity, AiError> {
    let message = continuity_message(entities, scene);
    complete_json(settings, meter, CONTINUITY_PROMPT, &message).await
}

pub async fn draft_sheet(
    settings: &Settings,
    meter: &Meter,
    entity: &Entity,
    keys: &[String],
    passages: &[Passage],
) -> Result<SheetDraft, AiError> {
    let message = draft_message(entity, keys, passages);
    complete_json(settings, meter, DRAFT_PROMPT, &message).await
}

pub async fn draft_book(
    settings: &Settings,
    meter: &Meter,
    book: &Book,
    asked: &[BookField],
    passages: &[Passage],
) -> Result<BookDraft, AiError> {
    let message = book_message(book, asked, passages);
    complete_json(settings, meter, BOOK_PROMPT, &message).await
}
