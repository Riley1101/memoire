//! What AI has used: today, this month and in all, then the month by job and
//! by model. The figures are read from `~/.memorie/usage.db` when the pane is
//! opened, and hold only what this Memoire asked for since it began to count.

use super::*;
use crate::spent;
use chrono::{DateTime, Datelike, Local, NaiveDate};
use memoire_ai::Usage;
use memoire_ai::usage::{Job, Summary, UsageStore};

const ACTIVITY_URL: &str = "https://openrouter.ai/activity";

#[derive(Default)]
pub(super) struct Used {
    summary: Summary,
    problem: Option<String>,
    clearing: bool,
}

fn starts(now: DateTime<Local>) -> (i64, i64) {
    let start = |date: NaiveDate| {
        date.and_hms_opt(0, 0, 0)
            .and_then(|midnight| midnight.and_local_timezone(Local).earliest())
            .unwrap_or(now)
            .timestamp_millis()
    };
    let today = now.date_naive();
    (start(today), start(today.with_day(1).unwrap_or(today)))
}

fn read() -> Result<Summary, memoire_ai::AiError> {
    let Some(path) = UsageStore::default_path().filter(|path| path.exists()) else {
        return Ok(Summary::default());
    };
    let (day, month) = starts(Local::now());
    UsageStore::open(&path)?.summary(day, month)
}

fn job_name(job: Job) -> &'static str {
    match job {
        Job::Read(memoire_ai::Mode::Chat) => "Questions",
        Job::Read(mode) => mode.label(),
        Job::Draft => "Codex drafts",
        Job::Check => "Codex checks",
    }
}

fn model_name(model: &str) -> String {
    use memoire_ai::usage::{CODEX_PLAN, PLAN};
    if let Some(model) = model.strip_prefix(PLAN) {
        format!("Claude Code, {model}")
    } else if let Some(model) = model.strip_prefix(CODEX_PLAN) {
        format!("OpenAI Codex, {model}")
    } else {
        model.to_string()
    }
}

fn times(n: u64, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

impl SettingsScreen {
    pub(super) fn read_usage(&mut self) {
        let (summary, problem) = match read() {
            Ok(summary) => (summary, None),
            Err(error) => (Summary::default(), Some(error.to_string())),
        };
        self.used = Used {
            summary,
            problem,
            clearing: false,
        };
    }

    fn clear_usage(&mut self, cx: &mut Context<Self>) {
        let cleared =
            UsageStore::default_path().map_or(Ok(()), |path| UsageStore::open(&path)?.clear());
        if let Err(error) = cleared {
            crate::toast::error("Couldn't clear the history", error.to_string(), cx);
        }
        self.read_usage();
        cx.notify();
    }

    pub(super) fn usage_section(&self, theme: &Theme, cx: &Context<Self>) -> Vec<AnyElement> {
        let Used {
            summary, problem, ..
        } = &self.used;
        let muted = theme.colors().muted_foreground;
        let mut out = vec![group_head(theme, "Usage").into_any_element()];
        if problem.is_some() || summary.all.calls == 0 {
            let (title, hint) = match problem {
                Some(problem) => ("Couldn't read what AI has used", problem.as_str()),
                None => (
                    "Nothing used yet",
                    "What each request costs is added up here.",
                ),
            };
            let row = inset_row(theme).child(row_label(theme, title, Some(hint)));
            out.push(inset_group(theme, [row.into_any_element()]).into_any_element());
            return out;
        }
        out.push(Self::usage_totals(summary, theme));
        let row = |name: String, hint: String, usage: &Usage| {
            inset_row(theme)
                .child(row_label(theme, name, Some(&hint)))
                .child(div().flex_none().child(spent::cost(usage, 2)))
                .into_any_element()
        };
        if summary.month.calls > 0 {
            out.push(group_head(theme, "This month by job").into_any_element());
            let jobs = summary.jobs.iter().map(|job| {
                let runs = times(job.runs, "time");
                let hint = format!("{runs} · {}", spent::detail(&job.usage));
                row(job_name(job.job).into(), hint, &job.usage)
            });
            out.push(inset_group(theme, jobs).into_any_element());
            out.push(group_head(theme, "This month by model").into_any_element());
            let models = summary.models.iter().map(|(model, usage)| {
                let calls = times(usage.calls, "request");
                let hint = format!("{calls} · {}", spent::detail(usage));
                row(model_name(model), hint, usage)
            });
            out.push(inset_group(theme, models).into_any_element());
        }
        let (paid, planned) = (summary.paid(), summary.all.planned > 0);
        let mut note = String::from(match (paid, planned) {
            (true, false) => "The costs are what OpenRouter charged for Memoire's requests.",
            (true, true) => {
                "The costs are what OpenRouter charged for Memoire's requests. Those \
                 through Claude Code or OpenAI Codex count toward that plan's limits instead."
            }
            (false, _) => {
                "Requests through Claude Code or OpenAI Codex count toward that plan's limits."
            }
        });
        if summary.all.unpriced > 0 {
            note.push_str(
                " Some have no known cost, such as replies you stopped, so the real total may \
                 be higher.",
            );
        }
        out.push(
            div()
                .px(px(12.))
                .pt(px(10.))
                .meta(theme)
                .line_height(px(17.))
                .text_color(muted)
                .child(note)
                .into_any_element(),
        );
        out.push(self.usage_buttons(theme, cx));
        out
    }

    fn usage_totals(summary: &Summary, theme: &Theme) -> AnyElement {
        let c = theme.colors();
        let totals = [
            ("Today", summary.today),
            ("This month", summary.month),
            ("All time", summary.all),
        ];
        let columns = totals.into_iter().enumerate().map(|(i, (when, usage))| {
            let tokens = format!("{} tokens", spent::tokens(usage.tokens()));
            div()
                .flex_1()
                .min_w_0()
                .px(px(theme.layout().inset_row_pad_x))
                .py(px(11.))
                .when(i > 0, |column| column.border_l_1().border_color(c.hair))
                .child(div().meta(theme).child(when))
                .child(
                    div()
                        .text_size(px(18.))
                        .line_height(px(26.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(spent::cost(&usage, 2)),
                )
                .child(div().meta(theme).child(tokens))
        });
        inset_group(theme, [div().flex().children(columns).into_any_element()]).into_any_element()
    }

    fn usage_buttons(&self, theme: &Theme, cx: &Context<Self>) -> AnyElement {
        let ask = |clearing: bool| {
            cx.listener(move |screen: &mut Self, _: &gpui::ClickEvent, _, cx| {
                screen.used.clearing = clearing;
                cx.notify();
            })
        };
        let act = |id: &'static str, label: &'static str, kind: ButtonKind| {
            button(id, None, label, kind, true, theme)
        };
        let row = div().flex().flex_wrap().gap(px(8.)).px(px(12.)).pt(px(10.));
        if self.used.clearing {
            return row
                .child(
                    act("usage-clear-yes", "Clear for good", ButtonKind::Destructive)
                        .on_click(cx.listener(|screen, _, _, cx| screen.clear_usage(cx))),
                )
                .child(act("usage-clear-no", "Keep it", ButtonKind::Ghost).on_click(ask(false)))
                .into_any_element();
        }
        row.when(self.used.summary.paid(), |row| {
            row.child(
                button(
                    "usage-activity",
                    Some(IconName::ExternalLink),
                    "OpenRouter activity",
                    ButtonKind::Secondary,
                    true,
                    theme,
                )
                .on_click(|_, _, cx| cx.open_url(ACTIVITY_URL)),
            )
        })
        .child(act("usage-clear", "Clear history", ButtonKind::Ghost).on_click(ask(true)))
        .into_any_element()
    }
}

#[cfg(test)]
impl SettingsScreen {
    pub(super) fn pretend_used(&mut self, summary: Summary) {
        self.used = Used {
            summary,
            ..Used::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use memoire_ai::Mode;
    use memoire_ai::usage::JobUsage;

    #[test]
    fn the_month_starts_no_later_than_the_day() {
        let now = Local::now();
        let (day, month) = starts(now);
        assert!(month <= day && day <= now.timestamp_millis());
    }

    #[gpui::test]
    fn the_pane_draws_what_was_used_and_asks_before_clearing(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Store::default());
            theme::refresh(cx);
            crate::toast::init(cx);
        });
        let (screen, cx) = cx.add_window_view(|_, cx| {
            SettingsScreen::new(None, None, WeakEntity::new_invalid(), cx)
        });
        let usage = Usage {
            input: 48_000,
            output: 900,
            ..Usage::call(Some(0.02))
        };
        screen.update(cx, |screen, cx| {
            screen.pane = Pane::Ai;
            for all in [Usage::default(), usage] {
                screen.pretend_used(Summary {
                    all,
                    month: all,
                    today: all,
                    jobs: vec![JobUsage {
                        job: Job::Read(Mode::Story),
                        runs: 1,
                        usage: all,
                    }],
                    models: vec![("m".into(), all)],
                });
                let parts = screen.usage_section(&theme::theme(cx), cx).len();
                assert_eq!(parts, if all.calls == 0 { 2 } else { 8 });
            }
            screen.used.clearing = true;
            cx.notify();
        });
        cx.run_until_parked();
    }
}
