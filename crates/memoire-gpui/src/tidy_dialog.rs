//! Tidying titles: what would change in a folder whose files number their
//! names and repeat them as a heading, shown before anything does
//! (`memoire_core::titles::plan`).

use gpui::{
    AnyElement, App, Context, EventEmitter, FocusHandle, Focusable, FontWeight, InteractiveElement,
    IntoElement, ParentElement, Render, StatefulInteractiveElement, Styled, Window, div, px,
};
use memoire_core::titles::Plan;

use crate::icons::{IconName, icon};
use crate::theme::{self, Theme};
use crate::ui::{ButtonKind, Chrome, button, inset_group, inset_row};

pub enum TidyEvent {
    Close,
    Tidy,
}

pub struct TidyDialog {
    focus: FocusHandle,
    pub dir: String,
    pub plan: Plan,
}

impl EventEmitter<TidyEvent> for TidyDialog {}

impl TidyDialog {
    pub fn new(dir: String, plan: Plan, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            dir,
            plan,
        }
    }

    fn rows(&self, theme: &Theme) -> Vec<AnyElement> {
        let c = theme.colors();
        let row = |before: String, after: AnyElement, why: String| {
            inset_row(theme)
                .min_h(px(36.))
                .py(px(4.))
                .child(div().flex_1().min_w_0().truncate().child(before))
                .child(
                    icon(IconName::ArrowRight, 13., 1.75)
                        .flex_none()
                        .text_color(c.muted_foreground),
                )
                .child(div().flex_1().min_w_0().truncate().child(after))
                .child(
                    div()
                        .w(px(190.))
                        .flex_none()
                        .truncate()
                        .meta(theme)
                        .child(why),
                )
                .into_any_element()
        };
        let changes = self.plan.changes.iter().filter(|c| c.is_title()).map(|c| {
            row(
                c.before.clone(),
                c.title.clone().into_any_element(),
                "Repeated heading removed".into(),
            )
        });
        let kept = self.plan.kept.iter().map(|kept| {
            row(
                kept.title.clone(),
                div()
                    .text_color(c.muted_foreground)
                    .child("No change")
                    .into_any_element(),
                match &kept.heading {
                    Some(heading) => format!("Heading says “{heading}”"),
                    None => "No matching heading".into(),
                },
            )
        });
        changes.chain(kept).collect()
    }
}

impl Focusable for TidyDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TidyDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let n = self.plan.titles();
        div()
            .id("tidy-dialog")
            .key_context("TidyDialog")
            .track_focus(&self.focus)
            .occlude()
            .on_action(cx.listener(|_, _: &crate::shell::Escape, _, cx| cx.emit(TidyEvent::Close)))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w(px(600.))
            .max_w_full()
            .flex()
            .flex_col()
            .gap(px(20.))
            .p(px(24.))
            .rounded(px(16.))
            .glass(&theme)
            .text_color(theme.colors().popover_foreground)
            .font_family(theme::system_ui())
            .text_size(px(13.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Tidy titles?"),
                    )
                    .child(div().meta(&theme).child(
                        "These chapters say their title twice: in the name and as a heading. They keep the same order, links to them are updated, and a version of each is saved first.",
                    )),
            )
            .child(
                div()
                    .id("tidy-rows")
                    .max_h(px(320.))
                    .overflow_y_scroll()
                    .child(inset_group(&theme, self.rows(&theme))),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        button("cancel", None, "Cancel", ButtonKind::Secondary, true, &theme)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(TidyEvent::Close))),
                    )
                    .child(
                        button(
                            "tidy",
                            None,
                            if n == 1 {
                                "Change 1 title".to_string()
                            } else {
                                format!("Change {n} titles")
                            },
                            ButtonKind::Primary,
                            true,
                            &theme,
                        )
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(TidyEvent::Tidy))),
                    ),
            )
    }
}
