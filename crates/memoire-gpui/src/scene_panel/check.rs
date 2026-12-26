use gpui::FontWeight;
use memoire_core::codex::{Clash, Continuity};

use super::entry::{labelled, title};
use super::*;
use crate::toast;
use crate::ui::{ButtonKind, button};

pub(super) enum Checking {
    Running(#[allow(dead_code)] Task<()>),
    Done(Checked),
}

pub(super) struct Checked {
    pub(super) findings: Vec<Finding>,
    pub(super) revision: u64,
}

pub(super) struct Finding {
    clash: Clash,
    block: Option<BlockId>,
}

impl Finding {
    pub(super) fn new(clash: Clash, paragraphs: &[BlockId]) -> Self {
        let block = clash
            .paragraph
            .checked_sub(1)
            .and_then(|i| paragraphs.get(i))
            .copied();
        Self { clash, block }
    }
}

fn summary(findings: usize) -> String {
    match findings {
        0 => "Nothing contradicts the codex".into(),
        1 => "1 thing to look at".into(),
        n => format!("{n} things to look at"),
    }
}

impl ScenePanel {
    fn check(&mut self, cx: &mut Context<Self>) {
        let editor = self.editor.read(cx);
        let entities: Vec<codex::Entity> = editor
            .named_entries()
            .iter()
            .map(|(entry, _)| entry.clone())
            .collect();
        let message = codex::continuity_message(&entities, &editor.plain_text());
        let paragraphs = editor.paragraphs();
        let revision = editor.revision();
        let task = cx.spawn(async move |panel, cx| {
            let reply = crate::ai::complete(
                memoire_core::prompts::CODEX_CONTINUITY_PROMPT,
                message,
            )
            .await
            .and_then(|reply| {
                memoire_core::responses::parse_json_reply::<Continuity>(&reply).map_err(|_| {
                    "The model's answer couldn't be read. Try again, or use a larger model."
                        .to_string()
                })
            });
            let _ = panel.update(cx, |panel, cx| {
                match reply {
                    Ok(found) => {
                        let findings = found
                            .clashes
                            .into_iter()
                            .map(|clash| Finding::new(clash, &paragraphs))
                            .collect();
                        panel.checking = Some(Checking::Done(Checked { findings, revision }));
                    }
                    Err(error) => {
                        panel.checking = None;
                        if matches!(panel.view, View::Check) {
                            panel.view = View::Scene;
                        }
                        toast::error("Couldn't check the scene", error, cx);
                    }
                }
                cx.notify();
            });
        });
        self.checking = Some(Checking::Running(task));
        self.show(View::Check, cx);
    }

    pub(super) fn render_check_link(
        &self,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let nothing_named = self.editor.read(cx).named_entries().is_empty();
        if nothing_named && self.checking.is_none() {
            return None;
        }
        if !crate::ai::available(cx) {
            return cfg!(feature = "desktop").then(|| {
                link(
                    "check-turn-on",
                    "Turn on AI to check against the codex",
                    theme,
                )
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(crate::shell::OpenAiSettings), cx);
                })
                .into_any_element()
            });
        }
        let label = match &self.checking {
            None => "Check against the codex".to_string(),
            Some(Checking::Running(_)) => "Checking against the codex…".into(),
            Some(Checking::Done(checked)) => summary(checked.findings.len()),
        };
        Some(
            link("check", label, theme)
                .on_click(cx.listener(|panel, _, _, cx| {
                    if panel.checking.is_some() {
                        panel.show(View::Check, cx);
                    } else {
                        panel.check(cx);
                    }
                }))
                .into_any_element(),
        )
    }

    pub(super) fn render_check(&self, theme: &Theme, cx: &Context<Self>) -> Option<AnyElement> {
        let checked = match self.checking.as_ref()? {
            Checking::Running(_) => {
                return Some(
                    note("Reading the scene and the codex…", theme)
                        .pt(px(10.))
                        .into_any_element(),
                );
            }
            Checking::Done(checked) => checked,
        };
        let edited = checked.revision != self.editor.read(cx).revision();
        Some(
            div()
                .child(title(summary(checked.findings.len()), theme))
                .when(edited, |body| {
                    body.child(note("You've edited the scene since this check.", theme))
                })
                .children(
                    checked
                        .findings
                        .iter()
                        .enumerate()
                        .map(|(i, finding)| self.render_finding(i, finding, theme, cx)),
                )
                .into_any_element(),
        )
    }

    fn render_finding(
        &self,
        i: usize,
        finding: &Finding,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let clash = &finding.clash;
        let editor = self.editor.read(cx);
        let path = editor
            .named_entries()
            .iter()
            .find(|(entry, _)| entry.name.eq_ignore_ascii_case(clash.entry.trim()))
            .map(|(entry, _)| entry.path.clone());
        let block = finding.block.filter(|block| editor.has_block(*block));
        div()
            .raised(theme)
            .flex()
            .flex_col()
            .gap(px(6.))
            .mt(px(10.))
            .p(px(10.))
            .rounded(px(10.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(clash.entry.clone()),
            )
            .child(labelled("Codex", &clash.sheet, theme))
            .child(labelled("Scene", &clash.writing, theme))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(14.))
                    .children(block.map(|block| {
                        link(
                            ("go-to", i),
                            format!("Go to paragraph {}", clash.paragraph),
                            theme,
                        )
                        .on_click(cx.listener(
                            move |panel, _, window, cx| {
                                panel.jump(block, 0, window, cx);
                            },
                        ))
                    }))
                    .children(path.map(|path| {
                        link(("clash-entry", i), "Open entry", theme).on_click(
                            cx.listener(move |panel, _, _, cx| panel.open_entry(path.clone(), cx)),
                        )
                    })),
            )
    }

    pub(super) fn render_check_again(
        &self,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        matches!(self.checking, Some(Checking::Done(_))).then(|| {
            button(
                "check-again",
                None,
                "Check again",
                ButtonKind::Secondary,
                true,
                theme,
            )
            .on_click(cx.listener(|panel, _, _, cx| panel.check(cx)))
            .into_any_element()
        })
    }
}
