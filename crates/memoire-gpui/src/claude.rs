//! What the app knows of the writer's own Claude Code: whether it's there and
//! signed in, and a sign-in under way. It's asked only while Claude Code is the
//! one picked, in AI settings or on the companion's set-up card; then again when
//! the writer says so, or when a message finds it isn't signed in. Sign-in is Claude Code's own, in the browser.

use gpui::{App, AppContext, Context, Entity, Global, Task};
use memoire_ai::claude::{self, Status};
use memoire_ai::{AiError, runtime};
use memoire_core::config::AiProvider;

pub const INSTALL_URL: &str = "https://code.claude.com/docs/en/setup";

#[derive(Default)]
pub struct Claude {
    pub status: Option<Result<Status, String>>,
    pub page: Option<String>,
    checking: Option<Task<()>>,
    signing_in: Option<Task<()>>,
}

struct Host(Entity<Claude>);
impl Global for Host {}

pub fn init(cx: &mut App) {
    let claude = cx.new(|_| Claude::default());
    cx.set_global(Host(claude.clone()));
    let config = crate::sync::sync(cx).and_then(|sync| sync.read(cx).config.clone());
    if config.is_some_and(|c| c.ai_enabled && c.ai_provider == Some(AiProvider::Claude)) {
        claude.update(cx, Claude::look);
    }
}

pub fn claude(cx: &App) -> Option<Entity<Claude>> {
    cx.try_global::<Host>().map(|host| host.0.clone())
}

pub fn look(cx: &mut App) {
    if let Some(claude) = claude(cx) {
        claude.update(cx, Claude::look);
    }
}

pub fn check(cx: &mut App) {
    if let Some(claude) = claude(cx) {
        claude.update(cx, Claude::check);
    }
}

pub fn ready(cx: &App) -> bool {
    match claude(cx).and_then(|claude| claude.read(cx).status.clone()) {
        Some(Ok(status)) => matches!(status, Status::Ready { .. }),
        Some(Err(_)) => false,
        None => claude::program().is_some(),
    }
}

pub fn plan_name(plan: &str) -> String {
    let mut letters = plan.chars();
    let first = letters.next().map(char::to_uppercase);
    let name: String = first.into_iter().flatten().chain(letters).collect();
    format!("{name} plan")
}

impl Claude {
    pub fn is_checking(&self) -> bool {
        self.checking.is_some()
    }

    pub fn is_signing_in(&self) -> bool {
        self.signing_in.is_some()
    }

    pub fn look(&mut self, cx: &mut Context<Self>) {
        if self.status.is_none() {
            self.check(cx);
        }
    }

    pub fn check(&mut self, cx: &mut Context<Self>) {
        if self.is_checking() {
            return;
        }
        self.checking = Some(cx.spawn(async move |this, cx| {
            let status = runtime::run(claude::check()).await;
            this.update(cx, |this, cx| {
                this.checking = None;
                this.status = Some(status.map_err(|error| error.to_string()));
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub fn sign_in(&mut self, cx: &mut Context<Self>) {
        if self.is_signing_in() {
            return;
        }
        self.page = None;
        let (tell, mut told) = futures_channel::mpsc::unbounded();
        let pages = cx.spawn(async move |this, cx| {
            while let Ok(page) = told.recv().await {
                this.update(cx, |this: &mut Self, cx| {
                    this.page = Some(page);
                    cx.notify();
                })
                .ok();
            }
        });
        self.signing_in = Some(cx.spawn(async move |this, cx| {
            let _pages = pages;
            let signed = runtime::run(claude::sign_in(move |page| {
                let _ = tell.unbounded_send(page);
            }))
            .await;
            this.update(cx, |this, cx| this.signed_in(signed, cx)).ok();
        }));
        cx.notify();
    }

    fn signed_in(&mut self, signed: Result<(), AiError>, cx: &mut Context<Self>) {
        self.signing_in = None;
        self.checking = None;
        self.page = None;
        if let Err(error) = signed {
            crate::toast::error("Couldn't sign in to Claude", error.to_string(), cx);
        }
        self.check(cx);
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.signing_in = None;
        self.page = None;
        self.check(cx);
    }
}

#[cfg(test)]
pub fn pretend(claude: Claude, cx: &mut App) {
    let claude = cx.new(|_| claude);
    cx.set_global(Host(claude));
}

#[cfg(test)]
impl Claude {
    pub fn found(status: Status) -> Self {
        Self {
            status: Some(Ok(status)),
            ..Self::default()
        }
    }

    pub fn stop_checking(&mut self) {
        self.checking = None;
    }

    pub fn waiting() -> Self {
        Self {
            signing_in: Some(Task::ready(())),
            ..Self::found(Status::SignedOut)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use memoire_core::config::AppConfig;

    fn signed_in() -> Status {
        Status::Ready {
            email: Some("a@b.c".into()),
            plan: Some("pro".into()),
        }
    }

    #[gpui::test]
    fn ai_waits_for_claude_code_to_be_signed_in(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let mut config = AppConfig::in_dir(std::path::Path::new("/none"));
            config.ai_provider = Some(AiProvider::Claude);
            crate::sync::pretend(config.clone(), cx);
            pretend(Claude::found(signed_in()), cx);
            assert!(!crate::ai::available(cx), "it's off");
            config.ai_enabled = true;
            crate::sync::pretend(config, cx);
            assert!(crate::ai::available(cx));
            assert_eq!(crate::ai::goes_to(cx), "Anthropic");
            for status in [Status::Missing, Status::Old, Status::SignedOut] {
                pretend(Claude::found(status), cx);
                assert!(!crate::ai::available(cx));
            }
        });
    }

    #[gpui::test]
    fn cancelling_a_sign_in_asks_again(cx: &mut TestAppContext) {
        let claude = cx.new(|_| Claude::waiting());
        claude.update(cx, |claude, cx| {
            claude.checking = Some(Task::ready(()));
            claude.cancel(cx);
            assert!(!claude.is_signing_in() && claude.is_checking());
        });
    }

    #[test]
    fn plans_are_named() {
        assert_eq!(plan_name("pro"), "Pro plan");
    }
}
