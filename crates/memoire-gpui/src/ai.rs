//! The app's door to `memoire-ai`: whether AI can run (switched on in
//! Settings, with an OpenRouter key saved or the writer's own program signed
//! in), where what it reads goes, and the codex's one-off jobs, run on the AI
//! runtime and awaited from GPUI. A browser build has no AI: the key is
//! kept on the desktop by `memoire_core::secret`.

use memoire_core::codex::{Book, BookDraft, BookField, Continuity, Entity, Passage, SheetDraft};

#[cfg(feature = "desktop")]
pub use imp::{answers, ready, suggested};
pub use imp::{available, check_continuity, draft_book, draft_sheet, goes_to};

#[cfg(feature = "desktop")]
mod imp {
    use super::*;
    use gpui::App;
    use memoire_ai::provider::{self, Settings};
    use memoire_ai::usage::{Job, Meter, UsageStore};
    use memoire_ai::{Local, runtime, tasks};

    use crate::sync;
    use memoire_core::config::AiProvider;

    pub fn available(cx: &App) -> bool {
        let enabled = sync::sync(cx)
            .and_then(|sync| sync.read(cx).config.as_ref().map(|c| c.ai_enabled))
            .unwrap_or(false);
        enabled && ready(answers(cx), cx)
    }

    pub fn chosen(cx: &App) -> Option<AiProvider> {
        sync::sync(cx)?.read(cx).config.as_ref()?.ai_provider
    }

    pub fn answers(cx: &App) -> AiProvider {
        chosen(cx).unwrap_or_default()
    }

    pub fn suggested(cx: &App) -> AiProvider {
        chosen(cx).unwrap_or_else(|| {
            let has = |which: Local| which.program().is_some();
            if provider::has_key() {
                AiProvider::OpenRouter
            } else if has(Local::Claude) {
                AiProvider::Claude
            } else if has(Local::Codex) {
                AiProvider::Codex
            } else {
                AiProvider::OpenRouter
            }
        })
    }

    pub fn ready(provider: AiProvider, cx: &App) -> bool {
        match Local::of(provider) {
            None => provider::has_key(),
            Some(which) => crate::local_ai::ready(which, cx),
        }
    }

    pub fn goes_to(cx: &App) -> &'static str {
        Local::of(answers(cx)).map_or("OpenRouter", Local::maker)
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

    pub fn goes_to(_: &App) -> &'static str {
        "OpenRouter"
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
