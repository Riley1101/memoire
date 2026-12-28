//! What the app knows of the AI programs the writer already has, Claude Code
//! and OpenAI Codex: whether each is there and signed in, and a sign-in under
//! way. One is asked only while it is the one picked, in AI settings or on the
//! companion's set-up card; then again when the writer says so, or when a
//! message finds it isn't signed in. Sign-in is the program's own, in the
//! browser. Claude Code opens the page itself; OpenAI Codex only says which.
//!
//! In tests neither program is run: asking one never gets an answer
//! ([`answer`]), so no test hangs on what is on the computer, or hears back from
//! another thread after it has ended.

use gpui::{App, AppContext, Context, Entity, Global, Task};
use memoire_ai::local::Status;
use memoire_ai::{AiError, Local};
use memoire_core::config::AiProvider;

pub struct LocalAi {
    which: Local,
    pub status: Option<Result<Status, String>>,
    pub page: Option<String>,
    checking: Option<Task<()>>,
    signing_in: Option<Task<()>>,
}

struct Host([Entity<LocalAi>; 2]);
impl Global for Host {}

pub fn init(cx: &mut App) {
    let all = Local::ALL.map(|which| cx.new(|_| LocalAi::new(which)));
    cx.set_global(Host(all));
    let config = crate::sync::sync(cx).and_then(|sync| sync.read(cx).config.clone());
    if let Some(provider) = config.filter(|c| c.ai_enabled).and_then(|c| c.ai_provider) {
        look(provider, cx);
    }
}

pub fn all(cx: &App) -> Vec<Entity<LocalAi>> {
    let host = cx.try_global::<Host>();
    host.map(|host| host.0.to_vec()).unwrap_or_default()
}

pub fn get(which: Local, cx: &App) -> Option<Entity<LocalAi>> {
    all(cx).into_iter().find(|ai| ai.read(cx).which == which)
}

pub fn look(provider: AiProvider, cx: &mut App) {
    if let Some(ai) = Local::of(provider).and_then(|which| get(which, cx)) {
        ai.update(cx, LocalAi::look);
    }
}

pub fn check(which: Local, cx: &mut App) {
    if let Some(ai) = get(which, cx) {
        ai.update(cx, LocalAi::check);
    }
}

pub fn ready(which: Local, cx: &App) -> bool {
    match get(which, cx).and_then(|ai| ai.read(cx).status.clone()) {
        Some(Ok(status)) => matches!(status, Status::Ready { .. }),
        Some(Err(_)) => false,
        None => which.program().is_some(),
    }
}

pub fn plan_name(plan: &str) -> String {
    let mut letters = plan.chars();
    let first = letters.next().map(char::to_uppercase);
    let name: String = first.into_iter().flatten().chain(letters).collect();
    format!("{name} plan")
}

#[cfg(not(test))]
async fn answer<T: Send + 'static>(
    asked: impl Future<Output = Result<T, AiError>> + Send + 'static,
) -> Result<T, AiError> {
    memoire_ai::runtime::run(asked).await
}

#[cfg(test)]
async fn answer<T>(_: impl Future<Output = Result<T, AiError>>) -> Result<T, AiError> {
    std::future::pending().await
}

impl LocalAi {
    fn new(which: Local) -> Self {
        Self {
            which,
            status: None,
            page: None,
            checking: None,
            signing_in: None,
        }
    }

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
        let which = self.which;
        self.checking = Some(cx.spawn(async move |this, cx| {
            let status = answer(which.check()).await;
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
        let (tell, mut told) = futures_channel::mpsc::unbounded::<String>();
        let which = self.which;
        let pages = cx.spawn(async move |this, cx| {
            while let Ok(page) = told.recv().await {
                this.update(cx, |this: &mut Self, cx| {
                    if !which.opens_browser() {
                        cx.open_url(&page);
                    }
                    this.page = Some(page);
                    cx.notify();
                })
                .ok();
            }
        });
        self.signing_in = Some(cx.spawn(async move |this, cx| {
            let _pages = pages;
            let signed = answer(which.sign_in(move |page| {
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
            let title = format!("Couldn't sign in to {}", self.which.account());
            crate::toast::error(title, error.to_string(), cx);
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
pub fn pretend(ai: LocalAi, cx: &mut App) {
    let mut ai = Some(ai);
    let all = Local::ALL.map(|which| {
        let ours = ai.take_if(|ai| ai.which == which);
        cx.new(|_| ours.unwrap_or_else(|| LocalAi::new(which)))
    });
    cx.set_global(Host(all));
}

#[cfg(test)]
pub fn signed_in(plan: Option<&str>) -> Status {
    let model = |id: &str| memoire_ai::local::Model {
        id: id.into(),
        name: id.to_uppercase(),
        about: "Reads closely.".into(),
    };
    Status::Ready {
        email: Some("a@b.c".into()),
        plan: plan.map(str::to_string),
        models: vec![model("haiku"), model("opus")],
    }
}

#[cfg(test)]
impl LocalAi {
    pub fn unknown(which: Local) -> Self {
        Self::new(which)
    }

    pub fn found(which: Local, status: Status) -> Self {
        Self {
            status: Some(Ok(status)),
            ..Self::new(which)
        }
    }

    pub fn stop_checking(&mut self) {
        self.checking = None;
    }

    pub fn waiting(which: Local) -> Self {
        Self {
            signing_in: Some(Task::ready(())),
            ..Self::found(which, Status::SignedOut)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use memoire_core::config::AppConfig;

    #[gpui::test]
    fn ai_waits_for_the_program_picked_to_be_signed_in(cx: &mut TestAppContext) {
        for (provider, which, goes_to) in [
            (AiProvider::Claude, Local::Claude, "Anthropic"),
            (AiProvider::Codex, Local::Codex, "OpenAI"),
        ] {
            cx.update(|cx| {
                let mut config = AppConfig::in_dir(std::path::Path::new("/none"));
                config.ai_provider = Some(provider);
                crate::sync::pretend(config.clone(), cx);
                pretend(LocalAi::found(which, signed_in(Some("pro"))), cx);
                assert!(!crate::ai::available(cx), "it's off");
                config.ai_enabled = true;
                crate::sync::pretend(config, cx);
                assert!(crate::ai::available(cx));
                assert_eq!(crate::ai::goes_to(cx), goes_to);
                for status in [Status::Missing, Status::Old, Status::SignedOut] {
                    pretend(LocalAi::found(which, status), cx);
                    assert!(!crate::ai::available(cx));
                }
            });
        }
    }

    #[gpui::test]
    fn cancelling_a_sign_in_asks_again(cx: &mut TestAppContext) {
        let claude = cx.new(|_| LocalAi::waiting(Local::Codex));
        claude.update(cx, |claude, cx| {
            claude.checking = Some(Task::ready(()));
            claude.cancel(cx);
            assert!(!claude.is_signing_in() && claude.is_checking());
        });
    }

    #[gpui::test]
    fn asking_runs_nothing_in_tests(cx: &mut TestAppContext) {
        for which in Local::ALL {
            let ai = cx.new(|_| LocalAi::unknown(which));
            ai.update(cx, |ai, cx| {
                ai.check(cx);
                ai.sign_in(cx);
            });
            cx.run_until_parked();
            ai.read_with(cx, |ai, _| {
                assert!(ai.is_checking() && ai.is_signing_in());
                assert!(ai.status.is_none() && ai.page.is_none());
            });
        }
    }

    #[test]
    fn plans_are_named() {
        assert_eq!(plan_name("pro"), "Pro plan");
    }
}
