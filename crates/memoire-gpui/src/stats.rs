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
    /// The goal fields are showing; otherwise only the goals that are set.
    editing: bool,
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
            editing: false,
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

    /// A goal that's set: its name, how far along, and a bar.
    fn progress(theme: &Theme, title: String, value: usize, goal: usize) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(div().min_w_0().truncate().child(title))
                    .child(div().flex_none().meta(theme).child(format!(
                        "{} of {}",
                        grouped(value),
                        grouped(goal)
                    ))),
            )
            .child(progress_bar(value, goal, theme))
            .into_any_element()
    }

    /// A goal's name and its field, while editing.
    fn goal_field(theme: &Theme, title: String, field: &Entity<TextField>) -> AnyElement {
        let c = theme.colors();
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(div().min_w_0().truncate().child(title))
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
            )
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

/// "1 word", "18,430 words".
pub fn words_label(words: usize) -> String {
    match words {
        1 => "1 word".into(),
        _ => format!("{} words", grouped(words)),
    }
}

/// "271 min" reads better as "4 h 31 min" past the hour.
fn reading_label(words: usize) -> String {
    match reading_minutes(words) {
        m if m < 60 => format!("{m} min"),
        m if m.is_multiple_of(60) => format!("{} h", m / 60),
        m => format!("{} h {} min", m / 60, m % 60),
    }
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
        let scene = self.name.as_deref().map_or(0, |n| goals::scene(&store, n));
        let project = self
            .binder
            .as_ref()
            .map(|b| (b.clone(), goals::project(&store, b)));
        let total = self.others + words;

        // Editing: a field for each goal. Otherwise only the goals that are
        // set, with a way in to the rest.
        let mut goals_part = div().flex().flex_col().gap(px(12.));
        if self.editing {
            goals_part =
                goals_part
                    .child(Self::goal_field(&theme, "Today".into(), &self.daily))
                    .children(
                        self.name
                            .is_some()
                            .then(|| Self::goal_field(&theme, "This writing".into(), &self.scene)),
                    )
                    .children(project.as_ref().map(|(binder, _)| {
                        Self::goal_field(&theme, binder.clone(), &self.project)
                    }));
        } else {
            let set = [
                (daily > 0).then(|| ("Today".to_string(), today, daily)),
                (self.name.is_some() && scene > 0)
                    .then(|| ("This writing".to_string(), words, scene)),
                project
                    .as_ref()
                    .filter(|(_, goal)| *goal > 0)
                    .map(|(binder, goal)| (binder.clone(), total, *goal)),
            ];
            let any = set.iter().any(Option::is_some);
            goals_part = goals_part
                .children(
                    set.into_iter()
                        .flatten()
                        .map(|(title, value, goal)| Self::progress(&theme, title, value, goal)),
                )
                .children((!any).then(|| {
                    div()
                        .meta(&theme)
                        .child(format!("{} written today", words_label(today)))
                }))
                .child(
                    div()
                        .id("edit-goals")
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c.primary)
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.editing = true;
                            this.daily.focus_handle(cx).focus(window, cx);
                            cx.notify();
                        }))
                        .child(if any { "Edit goals" } else { "Set a goal…" }),
                );
        }

        div()
            .id("stats")
            .track_focus(&self.focus)
            .occlude()
            .w(px(320.))
            .p(px(16.))
            .rounded(px(theme.layout().radius_group))
            .glass(&theme)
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
                    .child(figure("Reading", reading_label(words))),
            )
            .child(div().h(px(1.)).my(px(14.)).bg(c.hair))
            .child(goals_part)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_counts_group_thousands() {
        assert_eq!(words_label(1), "1 word");
        assert_eq!(words_label(640), "640 words");
        assert_eq!(words_label(18430), "18,430 words");
        assert_eq!(words_label(1234567), "1,234,567 words");
    }

    #[test]
    fn counts_read_like_the_web_app() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1234), "1,234");
        assert_eq!(grouped(1234567), "1,234,567");
        assert_eq!(reading_minutes(0), 0);
        assert_eq!(reading_minutes(10), 1);
        assert_eq!(reading_minutes(2380), 10);
        assert_eq!(reading_label(2380), "10 min");
        assert_eq!(reading_label(238 * 60), "1 h");
        assert_eq!(reading_label(64_573), "4 h 31 min");
    }
}
