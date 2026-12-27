//! The app's door to `memoire-ai`: whether AI can run (switched on in
//! Settings, with a key saved) and the codex's one-off jobs, run on
//! the AI runtime and awaited from GPUI. A browser build has no AI: the key is
//! kept on the desktop by `memoire_core::secret`.

use memoire_core::codex::{Book, BookDraft, BookField, Continuity, Entity, Passage, SheetDraft};

pub use imp::{available, check_continuity, draft_book, draft_sheet};

#[cfg(feature = "desktop")]
mod imp {
    use super::*;
    use gpui::App;
    use memoire_ai::provider::{self, Settings};
    use memoire_ai::usage::{Job, Meter, UsageStore};
    use memoire_ai::{runtime, tasks};

    use crate::sync;

    pub fn available(cx: &App) -> bool {
        let enabled = sync::sync(cx)
            .and_then(|sync| sync.read(cx).config.as_ref().map(|c| c.ai_enabled))
            .unwrap_or(false);
        enabled && provider::has_key()
    }

    fn meter(job: Job) -> Meter {
        Meter::new(job, UsageStore::open_default())
    }

    pub async fn check_continuity(
        entities: Vec<Entity>,
        scene: String,
    ) -> Result<Continuity, String> {
        runtime::run(async move {
            let settings = Settings::load()?;
            tasks::check_continuity(&settings, &meter(Job::Check), &entities, &scene).await
        })
        .await
        .map_err(|error| error.to_string())
    }

    pub async fn draft_sheet(
        entity: Entity,
        keys: Vec<String>,
        passages: Vec<Passage>,
    ) -> Result<SheetDraft, String> {
        runtime::run(async move {
            let settings = Settings::load()?;
            tasks::draft_sheet(&settings, &meter(Job::Draft), &entity, &keys, &passages).await
        })
        .await
        .map_err(|error| error.to_string())
    }

    pub async fn draft_book(
        book: Book,
        asked: Vec<BookField>,
        passages: Vec<Passage>,
    ) -> Result<BookDraft, String> {
        runtime::run(async move {
            let settings = Settings::load()?;
            tasks::draft_book(&settings, &meter(Job::Draft), &book, &asked, &passages).await
        })
        .await
        .map_err(|error| error.to_string())
    }
}

#[cfg(not(feature = "desktop"))]
mod imp {
    use super::*;
    use gpui::App;

    const NO_AI: &str = "AI needs the desktop app.";

    pub fn available(_: &App) -> bool {
        false
    }

    pub async fn check_continuity(_: Vec<Entity>, _: String) -> Result<Continuity, String> {
        Err(NO_AI.to_string())
    }

    pub async fn draft_sheet(
        _: Entity,
        _: Vec<String>,
        _: Vec<Passage>,
    ) -> Result<SheetDraft, String> {
        Err(NO_AI.to_string())
    }

    pub async fn draft_book(
        _: Book,
        _: Vec<BookField>,
        _: Vec<Passage>,
    ) -> Result<BookDraft, String> {
        Err(NO_AI.to_string())
    }
}
