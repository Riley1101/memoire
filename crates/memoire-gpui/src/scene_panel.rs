//! The scene panel (`[lexical]/+page.svelte`'s inspector): the open writing's
//! status and synopsis, its contents, and the writings that link to it.
//! Margin notes and the codex's "in this scene" wait for those features.

use gpui::{
    AnyElement, AppContext, Context, Entity, EventEmitter, Focusable, FontWeight,
    InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, Window, div, prelude::*, px,
};
use std::path::PathBuf;

use crate::editor::{EditorView, OpenWriting};
use crate::scene::{self, Backlink, STATUS_PRESETS};
use crate::theme::{self, Theme};
use crate::ui::Chrome;
use crate::ui::field::{FieldEvent, TextField};

/// Untouched, the panel takes this share of the window, within these bounds.
const SHARE: f32 = 0.3;
const MIN_WIDTH: f32 = 240.;
const MAX_WIDTH: f32 = 720.;

pub struct ScenePanel {
    editor: Entity<EditorView>,
    /// `None` until the first scan finishes.
    backlinks: Option<Vec<Backlink>>,
    /// The custom status field, while it's asked for.
    custom: Option<(Entity<TextField>, [Subscription; 2])>,
    synopsis: Entity<TextField>,
    _subscriptions: Vec<Subscription>,
    _scan: Task<()>,
}

impl EventEmitter<OpenWriting> for ScenePanel {}

impl ScenePanel {
    pub fn new(
        editor: Entity<EditorView>,
        name: String,
        files: Vec<(String, PathBuf)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let synopsis = cx.new(|cx| TextField::new("What happens here, in a line or two", cx));
        let focus = synopsis.focus_handle(cx);
        let subscriptions = vec![
            // Headings and metadata follow the writing.
            cx.observe(&editor, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &synopsis,
                window,
                |panel, _, event, window, cx| match event {
                    FieldEvent::Submit => panel.editor.focus_handle(cx).focus(window, cx),
                    FieldEvent::Cancel => {
                        let text = panel.editor.read(cx).meta().get("synopsis").to_string();
                        panel.synopsis.update(cx, |f, cx| f.set_text(&text, cx));
                        panel.editor.focus_handle(cx).focus(window, cx);
                    }
                    _ => {}
                },
            ),
            cx.on_focus(&focus, window, |panel, _, cx| {
                let text = panel.editor.read(cx).meta().get("synopsis").to_string();
                panel.synopsis.update(cx, |f, cx| f.set_text(&text, cx));
                cx.notify();
            }),
            cx.on_blur(&focus, window, |panel, _, cx| {
                let text = panel.synopsis.read(cx).text().to_string();
                panel
                    .editor
                    .update(cx, |editor, cx| editor.set_meta("synopsis", &text, cx));
                cx.notify();
            }),
        ];
        // Links into this writing, read off the thread.
        let scan = cx.spawn(async move |panel, cx| {
            let found = cx
                .background_executor()
                .spawn(async move {
                    let texts = files
                        .into_iter()
                        .filter_map(|(name, path)| {
                            Some((name, std::fs::read_to_string(path).ok()?))
                        })
                        .collect();
                    scene::backlinks(&name, texts)
                })
                .await;
            let _ = panel.update(cx, |panel, cx| {
                panel.backlinks = Some(found);
                cx.notify();
            });
        });
        Self {
            editor,
            backlinks: None,
            custom: None,
            synopsis,
            _subscriptions: subscriptions,
            _scan: scan,
        }
    }

    fn set_status(&mut self, status: &str, cx: &mut Context<Self>) {
        self.custom = None;
        self.editor
            .update(cx, |editor, cx| editor.set_meta("status", status, cx));
        cx.notify();
    }

    /// "Custom…": a field for a status of the writer's own.
    fn start_custom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| TextField::new("Name this status", cx));
        let status = self.editor.read(cx).meta().get("status").to_string();
        field.update(cx, |f, cx| f.set_text(&status, cx));
        let subscription =
            cx.subscribe_in(
                &field,
                window,
                |panel, field, event, window, cx| match event {
                    FieldEvent::Submit => {
                        let text = field.read(cx).text().to_string();
                        panel.set_status(&text, cx);
                        panel.editor.focus_handle(cx).focus(window, cx);
                    }
                    FieldEvent::Cancel => {
                        panel.custom = None;
                        panel.editor.focus_handle(cx).focus(window, cx);
                        cx.notify();
                    }
                    _ => {}
                },
            );
        // Clicking away keeps what was typed, as the synopsis does.
        let blur = cx.on_blur(&field.focus_handle(cx), window, |panel, _, cx| {
            if let Some((field, _)) = &panel.custom {
                let text = field.read(cx).text().to_string();
                panel.set_status(&text, cx);
            }
        });
        field.focus_handle(cx).focus(window, cx);
        self.custom = Some((field, [subscription, blur]));
        cx.notify();
    }

    /// The status as a row of chips: one click sets it, a second clears
    /// it. A status of the writer's own shows as a chip of its own, and
    /// "+" asks for one.
    fn render_status(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let status = self.editor.read(cx).meta().get("status").to_string();
        let custom = (!status.is_empty() && !STATUS_PRESETS.contains(&status.as_str()))
            .then(|| status.clone());
        let chip = |id: SharedString, text: String, on: bool| {
            let tone = scene::status_colour(&text, c);
            let toned = tone.a >= 1.;
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(24.))
                .px(px(9.))
                .rounded_full()
                .text_size(px(12.))
                .border_1()
                .map(|chip| {
                    if on {
                        chip.bg(if toned {
                            tone.opacity(0.15)
                        } else {
                            c.fill.into()
                        })
                        .border_color(gpui::transparent_black())
                        .text_color(if toned { tone } else { c.foreground.into() })
                        .font_weight(FontWeight::MEDIUM)
                        .child(div().flex_none().size(px(6.)).rounded_full().bg(tone))
                    } else {
                        chip.border_color(c.hair)
                            .text_color(c.muted_foreground)
                            .hover(|r| r.bg(c.fill).text_color(c.foreground))
                    }
                })
                .child(text)
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .children(STATUS_PRESETS.iter().map(|preset| {
                        let on = status == *preset;
                        chip(SharedString::from(*preset), preset.to_string(), on).on_click(
                            cx.listener(move |panel, _, _, cx| {
                                panel.set_status(if on { "" } else { preset }, cx)
                            }),
                        )
                    }))
                    .children(custom.map(|text| {
                        chip("custom-status".into(), text, true)
                            .on_click(cx.listener(|panel, _, _, cx| panel.set_status("", cx)))
                    }))
                    .child(
                        chip("custom".into(), "+".into(), false)
                            .tooltip(|_, cx| {
                                cx.new(|_| crate::ui::Tooltip("A status of your own".into()))
                                    .into()
                            })
                            .on_click(
                                cx.listener(|panel, _, window, cx| panel.start_custom(window, cx)),
                            ),
                    ),
            )
            .children(self.custom.as_ref().map(|(field, _)| {
                div()
                    .raised(theme)
                    .flex()
                    .items_center()
                    .h(px(32.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .text_size(px(14.))
                    .child(field.clone())
            }))
            .into_any_element()
    }

    /// The synopsis as text on the panel, not a box: read wrapped, edited
    /// on one line.
    fn render_synopsis(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors();
        let editing = self.synopsis.focus_handle(cx).is_focused(window);
        let text = self.editor.read(cx).meta().get("synopsis").to_string();
        let empty = text.is_empty();
        let focus = self.synopsis.focus_handle(cx);
        div()
            .id("synopsis")
            .min_h(px(22.))
            .font_family(theme::SERIF)
            .text_size(px(15.))
            .line_height(px(22.))
            .cursor_text()
            .map(|body| {
                if editing {
                    body.child(self.synopsis.clone())
                } else if empty {
                    body.italic()
                        .text_color(c.placeholder)
                        .child("What happens here, in a line or two")
                } else {
                    body.text_color(c.foreground).child(text)
                }
            })
            .on_click(move |_, window, cx| focus.focus(window, cx))
            .into_any_element()
    }

    /// The writing's headings, two levels deep; the one in view is marked
    /// by a hairline.
    fn render_contents(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let editor = self.editor.read(cx);
        let headings = editor.headings();
        if headings.is_empty() {
            return empty("No headings yet", theme);
        }
        let in_view = editor.heading_in_view(&headings);
        let top = headings.iter().map(|h| h.level).min().unwrap_or(1);
        // The heading in view, or the shown one it falls under.
        let active = in_view.and_then(|i| (0..=i).rev().find(|&j| headings[j].level <= top + 1));
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(16.))
            .pb(px(24.))
            .children(
                headings
                    .into_iter()
                    .enumerate()
                    .filter(|(_, heading)| heading.level <= top + 1)
                    .map(|(i, heading)| {
                        let id = heading.id;
                        let on = Some(i) == active;
                        div()
                            .id(("heading", i))
                            .truncate()
                            .rounded_r(px(4.))
                            .py(px(4.))
                            .pr(px(8.))
                            .pl(px(10. + (heading.level - top) as f32 * 12.))
                            .border_l_2()
                            .border_color(if on {
                                c.primary.into()
                            } else {
                                gpui::transparent_black()
                            })
                            .text_size(px(14.))
                            .text_color(if on { c.foreground } else { c.muted_foreground })
                            .hover(|r| r.bg(c.fill).text_color(c.foreground))
                            .child(heading.text)
                            .on_click(cx.listener(move |panel, _, window, cx| {
                                panel
                                    .editor
                                    .update(cx, |editor, cx| editor.reveal_heading(id, window, cx));
                            }))
                    }),
            )
            .into_any_element()
    }

    fn render_backlinks(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let l = theme.layout();
        match &self.backlinks {
            None => div().into_any_element(),
            Some(links) if links.is_empty() => empty("No writings link here", theme),
            Some(links) => div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .px(px(12.))
                .pb(px(16.))
                .children(links.iter().enumerate().map(|(i, link)| {
                    let name = link.name.clone();
                    let folder = (!link.folder.is_empty()).then(|| format!("{} / ", link.folder));
                    div()
                        .id(("backlink", i))
                        .flex()
                        .items_center()
                        .max_w_full()
                        .h(px(l.control_height - 4.))
                        .px(px(l.control_pad_x))
                        .rounded_full()
                        .bg(c.fill)
                        .text_size(px(12.))
                        .text_color(c.muted_foreground)
                        .hover(|r| r.bg(c.selection).text_color(c.foreground))
                        .child(
                            div()
                                .truncate()
                                .children(folder)
                                .child(SharedString::from(link.title.clone())),
                        )
                        .on_click(
                            cx.listener(move |_, _, _, cx| cx.emit(OpenWriting(name.clone()))),
                        )
                }))
                .into_any_element(),
        }
    }
}

fn heading(text: &'static str, theme: &Theme) -> impl IntoElement {
    div()
        .pt(px(14.))
        .px(px(14.))
        .pb(px(6.))
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.colors().muted_foreground)
        .child(text)
}

fn empty(text: &'static str, theme: &Theme) -> AnyElement {
    div()
        .px(px(24.))
        .pb(px(16.))
        .text_size(px(14.))
        .text_color(theme.colors().muted_foreground)
        .child(text)
        .into_any_element()
}

/// The panel's width for a window this wide.
pub fn width(window_width: f32) -> f32 {
    (window_width * SHARE).clamp(MIN_WIDTH, MAX_WIDTH).round()
}

impl Render for ScenePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let w = width(f32::from(window.viewport_size().width));
        div()
            .id("scene-panel")
            .well(&theme)
            .flex_none()
            .w(px(w))
            .h_full()
            .rounded(px(12.))
            .overflow_y_scroll()
            .font_family(theme::system_ui())
            .pb(px(12.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .pt(px(16.))
                    .px(px(16.))
                    .pb(px(10.))
                    .child(self.render_status(&theme, cx))
                    .child(self.render_synopsis(&theme, window, cx)),
            )
            .child(heading("Contents", &theme))
            .child(self.render_contents(&theme, cx))
            .child(heading("Referenced by", &theme))
            .child(self.render_backlinks(&theme, cx))
    }
}
