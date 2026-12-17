//! Word count and goals (`editor-stats.svelte`): the count in the command bar,
//! with a small ring for the goal that matters most, opens a popover of the
//! writing's words, characters and reading time, and the goals for today,
//! this writing and its binder.

use gpui::{
    AnyElement, App, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    Hsla, InteractiveElement, IntoElement, ParentElement, PathBuilder, Pixels, Render, Styled,
    Subscription, Window, canvas, div, point, prelude::*, px,
};

use crate::editor::EditorView;
use crate::goals;
use crate::store::Store;
use crate::theme::{self, Theme};
use crate::ui::Chrome;
use crate::ui::field::{FieldEvent, TextField};

/// Silent reading speed the Svelte app counts minutes at.
const WORDS_PER_MINUTE: usize = 238;

pub enum StatsEvent {
    /// Closed; by a press outside it, where that press was.
    Close(Option<gpui::Point<Pixels>>),
}

pub struct StatsPopover {
    editor: Entity<EditorView>,
    /// The writing's name, and the binder it's in.
    name: Option<String>,
    binder: Option<String>,
    /// Words in the binder's other writings, as the library last read them.
    others: usize,
    daily: Entity<TextField>,
    scene: Entity<TextField>,
    project: Entity<TextField>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<StatsEvent> for StatsPopover {}

impl StatsPopover {
    pub fn new(editor: Entity<EditorView>, others: usize, cx: &mut Context<Self>) -> Self {
        let name = editor.read(cx).library_name().map(str::to_string);
        let binder = name
            .as_deref()
            .and_then(|n| n.split_once('/'))
            .map(|(binder, _)| binder.to_string());
        let store = cx.global::<Store>().clone();
        let field = |words: usize, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut field = TextField::new("No goal", cx);
                if words > 0 {
                    field.set_text(&words.to_string(), cx);
                }
                field
            })
        };
        let daily = field(goals::daily(&store), cx);
        let scene = field(name.as_deref().map_or(0, |n| goals::scene(&store, n)), cx);
        let project = field(
            binder.as_deref().map_or(0, |b| goals::project(&store, b)),
            cx,
        );
        let subscriptions = [&daily, &scene, &project]
            .into_iter()
            .map(|field| cx.subscribe(field, Self::field_event))
            .collect();
        Self {
            editor,
            name,
            binder,
            others,
            daily,
            scene,
            project,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    /// A goal is saved as it's typed; Enter and Escape close.
    fn field_event(
        &mut self,
        field: Entity<TextField>,
        event: &FieldEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            FieldEvent::Changed => {
                let words = goals::parse(field.read(cx).text());
                if field == self.daily {
                    goals::set_daily(words, cx);
                } else if field == self.scene {
                    if let Some(name) = self.name.clone() {
                        goals::set_scene(&name, words, cx);
                    }
                } else if let Some(binder) = self.binder.clone() {
                    goals::set_project(&binder, words, cx);
                }
                cx.notify();
            }
            FieldEvent::Submit | FieldEvent::Cancel => cx.emit(StatsEvent::Close(None)),
            _ => {}
        }
    }

    fn section(
        &self,
        theme: &Theme,
        title: String,
        field: &Entity<TextField>,
        line: String,
        bar: Option<(usize, usize)>,
    ) -> AnyElement {
        let c = theme.colors();
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .pt(px(14.))
            .mt(px(14.))
            .border_t_1()
            .border_color(c.hair)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(title),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .w(px(96.))
                            .h(px(28.))
                            .px(px(8.))
                            .rounded(px(6.))
                            .bg(c.fill)
                            .text_size(px(12.))
                            .overflow_hidden()
                            .child(field.clone()),
                    ),
            )
            .child(div().meta(theme).child(line))
            .children(bar.map(|(value, goal)| progress_bar(value, goal, theme)))
            .into_any_element()
    }
}

/// The goal worth showing beside the count: this writing's, else today's.
pub fn active_goal(
    store: &Store,
    name: Option<&str>,
    words: usize,
) -> Option<(String, usize, usize)> {
    let scene = name.map_or(0, |n| goals::scene(store, n));
    if scene > 0 {
        return Some(("This writing".into(), words, scene));
    }
    let daily = goals::daily(store);
    (daily > 0).then(|| ("Today".into(), goals::today_words(store), daily))
}

/// "1,234": words read the way a person writes them.
pub fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn reading_minutes(words: usize) -> usize {
    if words == 0 {
        0
    } else {
        ((words as f64 / WORDS_PER_MINUTE as f64).round() as usize).max(1)
    }
}

fn goal_colour(value: usize, goal: usize, theme: &Theme) -> Hsla {
    let c = theme.colors();
    if value >= goal {
        c.success.into()
    } else {
        c.primary.into()
    }
}

/// A thin bar filling toward the goal; green once it's met.
fn progress_bar(value: usize, goal: usize, theme: &Theme) -> AnyElement {
    let c = theme.colors();
    let done = goals::percent(value, goal) as f32 / 100.;
    div()
        .h(px(4.))
        .w_full()
        .rounded_full()
        .bg(c.fill)
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(gpui::relative(done))
                .rounded_full()
                .bg(goal_colour(value, goal, theme)),
        )
        .into_any_element()
}

/// The small ring beside the count: progress, not a scoreboard.
pub fn ring(value: usize, goal: usize, theme: &Theme) -> AnyElement {
    let track: Hsla = crate::ui::mix(theme.colors().foreground.into(), 15.);
    let fill = goal_colour(value, goal, theme);
    let done = goals::percent(value, goal) as f32 / 100.;
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window, _| {
            let size = bounds.size.width.min(bounds.size.height);
            let width = size * (4. / 36.);
            let radius = (size - width) / 2.;
            let centre = bounds.center();
            let arc = |from: f32, to: f32| {
                let mut path = PathBuilder::stroke(width);
                let steps = ((to - from) * 48.).ceil().max(1.) as usize;
                for i in 0..=steps {
                    // From twelve o'clock, clockwise.
                    let t = from + (to - from) * i as f32 / steps as f32;
                    let angle = t * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                    let p = point(
                        centre.x + radius * angle.cos(),
                        centre.y + radius * angle.sin(),
                    );
                    if i == 0 {
                        path.move_to(p);
                    } else {
                        path.line_to(p);
                    }
                }
                path
            };
            if let Ok(path) = arc(0., 1.).build() {
                window.paint_path(path, track);
            }
            if done > 0.
                && let Ok(path) = arc(0., done).build()
            {
                window.paint_path(path, fill);
            }
        },
    )
    .size(px(16.))
    .flex_none()
    .into_any_element()
}

impl Focusable for StatsPopover {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for StatsPopover {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let c = theme.colors();
        let store = cx.global::<Store>().clone();
        let (words, chars) = {
            let editor = self.editor.read(cx);
            (editor.word_count(), editor.char_count())
        };
        let figure = |label: &'static str, value: String| {
            div()
                .flex()
                .flex_col()
                .child(div().meta(&theme).child(label))
                .child(div().text_size(px(18.)).line_height(px(26.)).child(value))
        };

        let daily = goals::daily(&store);
        let today = goals::today_words(&store);
        let today_section = self.section(
            &theme,
            "Today".into(),
            &self.daily,
            if daily > 0 {
                format!("{} of {} words", grouped(today), grouped(daily))
            } else {
                format!("{} words written today", grouped(today))
            },
            (daily > 0).then_some((today, daily)),
        );
        let scene = self.name.as_deref().map_or(0, |n| goals::scene(&store, n));
        let scene_section = self.section(
            &theme,
            "This writing".into(),
            &self.scene,
            if scene > 0 {
                format!("{} of {} words", grouped(words), grouped(scene))
            } else {
                "A target for the scene in front of you".into()
            },
            (scene > 0).then_some((words, scene)),
        );
        let project_section = self.binder.as_ref().map(|binder| {
            let goal = goals::project(&store, binder);
            let total = self.others + words;
            self.section(
                &theme,
                binder.clone(),
                &self.project,
                if goal > 0 {
                    format!("{} of {} words", grouped(total), grouped(goal))
                } else {
                    format!("{} words in this binder", grouped(total))
                },
                (goal > 0).then_some((total, goal)),
            )
        });

        div()
            .id("stats")
            .track_focus(&self.focus)
            .occlude()
            .w(px(320.))
            .p(px(16.))
            .rounded(px(theme.layout().radius_group))
            .glass(&theme)
            .bg(c.popover)
            .text_color(c.popover_foreground)
            .text_size(px(13.))
            .line_height(px(18.))
            .font_family(theme::system_ui())
            .on_mouse_down_out(cx.listener(|_, event: &gpui::MouseDownEvent, _, cx| {
                cx.emit(StatsEvent::Close(Some(event.position)))
            }))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(figure("Words", grouped(words)))
                    .child(figure("Characters", grouped(chars)))
                    .child(figure("Reading", format!("{} min", reading_minutes(words)))),
            )
            .child(today_section)
            .children(self.name.is_some().then_some(scene_section))
            .children(project_section)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_read_like_the_web_app() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1234), "1,234");
        assert_eq!(grouped(1234567), "1,234,567");
        assert_eq!(reading_minutes(0), 0);
        assert_eq!(reading_minutes(10), 1);
        assert_eq!(reading_minutes(2380), 10);
    }
}
