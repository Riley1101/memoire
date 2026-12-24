//! The contents rail: a dash for each of the writing's headings down the
//! paper's right edge, the one being read lit in the accent. When the pointer
//! reaches it, it opens into the list of their titles; a title jumps there.
//! Two levels deep, from the writing's top heading level.

use gpui::{
    Context, Entity, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, Subscription, Window, div, px,
};

use crate::editor::EditorView;
use crate::theme::{self, Theme};
use crate::ui::{Chrome, mix};

/// A rail of one dash says nothing a title doesn't.
const MIN_HEADINGS: usize = 2;
/// Dashes, and the gap between them.
const ROW: f32 = 10.;
const GAP: f32 = 8.;
/// The most dashes the closed rail draws: a long book's two hundred
/// chapters would be laid out every frame for the 22 that fit, so it shows a
/// window of them round the one being read. The open list has them all.
const MAX_DASHES: usize = 22;

/// Which of `len` dashes the closed rail draws: all that fit, else a window
/// with the one being read (`at`) in its middle, kept inside the list.
fn dash_window(len: usize, at: Option<usize>) -> std::ops::Range<usize> {
    if len <= MAX_DASHES {
        return 0..len;
    }
    let start = at
        .unwrap_or(0)
        .saturating_sub(MAX_DASHES / 2)
        .min(len - MAX_DASHES);
    start..start + MAX_DASHES
}

pub struct TocRail {
    editor: Entity<EditorView>,
    /// The list is open: the pointer reached the rail and hasn't left it.
    open: bool,
    _editor: Subscription,
}

impl TocRail {
    pub fn new(editor: Entity<EditorView>, cx: &mut Context<Self>) -> Self {
        // Typing changes the headings; scrolling, the one being read.
        let observe = cx.observe(&editor, |_, _, cx| cx.notify());
        Self {
            editor,
            open: false,
            _editor: observe,
        }
    }

    fn set_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.open != open {
            self.open = open;
            cx.notify();
        }
    }

    fn dash(on: bool, theme: &Theme) -> gpui::Div {
        let c = theme.colors();
        div()
            .flex_none()
            .w(px(if on { 20. } else { 16. }))
            .h(px(3.))
            .rounded(px(1.))
            .bg(if on {
                c.primary.into()
            } else {
                mix(c.foreground.into(), 18.)
            })
    }
}

impl Render for TocRail {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let c = theme.colors();
        let (headings, in_view) = {
            let editor = self.editor.read(cx);
            let headings = editor.headings();
            let in_view = editor.heading_in_view(&headings);
            (headings, in_view)
        };
        // Two levels down from the top one, and the one being read is the
        // shown heading it falls under.
        let top = headings.iter().map(|h| h.level).min().unwrap_or(1);
        let active = in_view.and_then(|i| (0..=i).rev().find(|&j| headings[j].level <= top + 1));
        let shown: Vec<_> = headings
            .into_iter()
            .enumerate()
            .filter(|(_, h)| h.level <= top + 1)
            .collect();
        if shown.len() < MIN_HEADINGS {
            self.open = false;
            return div().into_any_element();
        }

        if self.open {
            let rows = shown.into_iter().map(|(i, heading)| {
                let on = Some(i) == active;
                let id = heading.id;
                let (fill, foreground) = (c.fill, c.foreground);
                div()
                    .id(("toc", i))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .h(px(26.))
                    .pl(px(8. + (heading.level - top) as f32 * 12.))
                    .pr(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_color(if on { c.primary } else { c.muted_foreground })
                    .hover(move |r| r.bg(fill).text_color(foreground))
                    .child(div().flex_1().min_w_0().truncate().child(heading.text))
                    .child(Self::dash(on, &theme))
                    .on_click(cx.listener(move |rail, _, window, cx| {
                        rail.editor
                            .update(cx, |editor, cx| editor.reveal_heading(id, window, cx));
                    }))
            });
            div()
                .id("toc-list")
                .occlude()
                .on_hover(cx.listener(|rail, hovered: &bool, _, cx| {
                    if !*hovered {
                        rail.set_open(false, cx);
                    }
                }))
                .w(px(240.))
                .max_h(px(420.))
                .overflow_y_scroll()
                .p(px(6.))
                .rounded(px(12.))
                .glass(&theme)
                .font_family(theme::system_ui())
                .text_size(px(12.))
                .children(rows)
                .into_any_element()
        } else {
            div()
                .id("toc-rail")
                .occlude()
                .on_hover(cx.listener(|rail, hovered: &bool, _, cx| {
                    if *hovered {
                        rail.set_open(true, cx);
                    }
                }))
                .flex()
                .flex_col()
                .items_end()
                .gap(px(GAP))
                // A little room round the dashes, so the pointer finds them.
                .p(px(8.))
                .children(
                    {
                        let at = shown.iter().position(|(i, _)| Some(*i) == active);
                        let window = dash_window(shown.len(), at);
                        shown.into_iter().skip(window.start).take(window.len())
                    }
                    .map(|(i, _)| {
                        div()
                            .h(px(ROW))
                            .flex_none()
                            .flex()
                            .items_center()
                            .child(Self::dash(Some(i) == active, &theme))
                    }),
                )
                .into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_DASHES, dash_window};

    #[test]
    fn a_long_rail_shows_a_window_round_the_heading_being_read() {
        assert_eq!(dash_window(5, Some(3)), 0..5);
        assert_eq!(dash_window(200, None), 0..MAX_DASHES);
        assert_eq!(dash_window(200, Some(3)), 0..MAX_DASHES);
        assert_eq!(dash_window(200, Some(100)), 89..89 + MAX_DASHES);
        // Near the end it stops at the last heading.
        assert_eq!(dash_window(200, Some(199)), 200 - MAX_DASHES..200);
    }
}
