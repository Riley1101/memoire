//! The scene panel (`[lexical]/+page.svelte`'s inspector): the open writing's
//! status and synopsis, its contents, and the writings that link to it.
//! Margin notes and the codex's "in this scene" wait for those features.

use gpui::{
    AnyElement, AppContext, Context, Entity, EventEmitter, Focusable, FontWeight, Hsla,
    InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, Window, anchored, deferred, div, point,
    prelude::*, px,
};
use std::path::PathBuf;

use crate::editor::{EditorView, OpenWriting};
use crate::icons::{IconName, icon};
use crate::scene::{self, Backlink, STATUS_PRESETS};
use crate::theme::{self, Theme};
use crate::ui::field::{FieldEvent, TextField};
use crate::ui::{Chrome, mix};

/// Untouched, the panel takes this share of the window, within these bounds.
const SHARE: f32 = 0.3;
const MIN_WIDTH: f32 = 240.;
const MAX_WIDTH: f32 = 720.;

pub struct ScenePanel {
    editor: Entity<EditorView>,
    /// `None` until the first scan finishes.
    backlinks: Option<Vec<Backlink>>,
    menu_open: bool,
    /// Where the press that closed the menu from outside was: that same
    /// press landing on the chip mustn't open it again.
    closed_at: Option<gpui::Point<gpui::Pixels>>,
    /// The open menu takes focus, so Escape can close it.
    menu_focus: gpui::FocusHandle,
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
            menu_open: false,
            closed_at: None,
            menu_focus: cx.focus_handle(),
            custom: None,
            synopsis,
            _subscriptions: subscriptions,
            _scan: scan,
        }
    }

    fn set_status(&mut self, status: &str, cx: &mut Context<Self>) {
        self.menu_open = false;
        self.custom = None;
        self.editor
            .update(cx, |editor, cx| editor.set_meta("status", status, cx));
        cx.notify();
    }

    /// "Custom…": a field for a status of the writer's own.
    fn start_custom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu_open = false;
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

    fn render_status(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let status = self.editor.read(cx).meta().get("status").to_string();
        let tone = scene::status_colour(&status, c);
        let set = !status.is_empty();
        let chip = div()
            .id("status")
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(32.))
            .w_full()
            .pl(px(10.))
            .pr(px(8.))
            .rounded_full()
            .text_size(px(14.))
            .font_weight(FontWeight::MEDIUM)
            .border_1()
            .map(|chip| {
                if set {
                    let tint = if tone.a < 1. {
                        Hsla::from(c.muted)
                    } else {
                        tone
                    };
                    chip.bg(tint.opacity(if tone.a < 1. { 1. } else { 0.15 }))
                        .text_color(if tone.a < 1. {
                            c.muted_foreground.into()
                        } else {
                            tone
                        })
                        .border_color(tone.opacity(0.25))
                } else {
                    chip.bg(c.fill)
                        .text_color(c.muted_foreground)
                        .border_color(c.hair)
                }
            })
            .child(div().flex_none().size(px(8.)).rounded_full().bg(tone))
            .child(div().flex_1().min_w_0().truncate().child(if set {
                status.clone()
            } else {
                "No status".into()
            }))
            .child(
                icon(IconName::ChevronDown, 14., 1.8)
                    .text_color(mix(c.muted_foreground.into(), 70.)),
            )
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|panel, event: &gpui::MouseDownEvent, window, cx| {
                    if panel.closed_at.take() == Some(event.position) {
                        return;
                    }
                    panel.menu_open = !panel.menu_open;
                    if panel.menu_open {
                        panel.menu_focus.focus(window, cx);
                    }
                    cx.notify();
                }),
            );
        let menu = self.menu_open.then(|| {
            let item = |id: &'static str| {
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(32.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .text_size(px(14.))
                    .hover(|r| r.bg(c.fill))
            };
            let mut list = div()
                .id("status-menu")
                .track_focus(&self.menu_focus)
                .occlude()
                // A press anywhere else, or Escape, closes it.
                .on_mouse_down_out(cx.listener(|panel, event: &gpui::MouseDownEvent, _, cx| {
                    panel.menu_open = false;
                    panel.closed_at = Some(event.position);
                    cx.notify();
                }))
                .on_key_down(
                    cx.listener(|panel, event: &gpui::KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape" {
                            panel.menu_open = false;
                            panel.editor.focus_handle(cx).focus(window, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }),
                )
                .w(px(224.))
                .p(px(4.))
                .rounded(px(12.))
                .glass(theme)
                .bg(c.glass_solid);
            for preset in STATUS_PRESETS {
                list = list.child(
                    item(preset)
                        .child(
                            div()
                                .flex_none()
                                .size(px(8.))
                                .rounded_full()
                                .bg(scene::status_colour(preset, c)),
                        )
                        .child(div().flex_1().child(preset))
                        .children(
                            (status == preset).then(|| {
                                icon(IconName::Check, 14., 2.).text_color(c.muted_foreground)
                            }),
                        )
                        .on_click(cx.listener(move |panel, _, _, cx| panel.set_status(preset, cx))),
                );
            }
            list =
                list.child(div().my(px(4.)).h(px(1.)).bg(c.hair))
                    .child(item("custom").child("Custom…").on_click(
                        cx.listener(|panel, _, window, cx| panel.start_custom(window, cx)),
                    ))
                    .child(
                        item("clear")
                            .when(!set, |r| r.opacity(0.5))
                            .child("Clear status")
                            .when(set, |r| {
                                r.on_click(cx.listener(|panel, _, _, cx| panel.set_status("", cx)))
                            }),
                    );
            deferred(anchored().offset(point(px(0.), px(4.))).child(list)).with_priority(1)
        });
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(label("Status", theme))
            .child(div().child(chip).children(menu))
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

    fn render_synopsis(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors();
        let editing = self.synopsis.focus_handle(cx).is_focused(window);
        let text = self.editor.read(cx).meta().get("synopsis").to_string();
        // Read wrapped, as the textarea shows it; edited on one line.
        let body = if editing {
            div()
                .flex()
                .items_center()
                .h(px(32.))
                .child(self.synopsis.clone())
                .into_any_element()
        } else {
            let empty = text.is_empty();
            div()
                .min_h(px(84.))
                .font_family(theme::SERIF)
                .line_height(px(19.))
                .text_color(if empty {
                    c.muted_foreground
                } else {
                    c.foreground
                })
                .child(if empty {
                    "What happens here, in a line or two".to_string()
                } else {
                    text
                })
                .into_any_element()
        };
        let focus = self.synopsis.focus_handle(cx);
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(label("Synopsis", theme))
            .child(
                div()
                    .id("synopsis")
                    .raised(theme)
                    .rounded(px(6.))
                    .px(px(8.))
                    .py(px(6.))
                    .text_size(px(14.))
                    .cursor_text()
                    .child(body)
                    .on_click(move |_, window, cx| focus.focus(window, cx)),
            )
            .into_any_element()
    }

    fn render_contents(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let editor = self.editor.read(cx);
        let headings = editor.headings();
        if headings.is_empty() {
            return empty("No headings yet", theme);
        }
        let active = editor.heading_in_view(&headings);
        let top = headings.iter().map(|h| h.level).min().unwrap_or(1);
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(16.))
            .pb(px(24.))
            .children(headings.into_iter().enumerate().map(|(i, heading)| {
                let id = heading.id;
                div()
                    .id(("heading", i))
                    .truncate()
                    .rounded(px(4.))
                    .py(px(4.))
                    .pr(px(8.))
                    .pl(px(8. + (heading.level - top) as f32 * 12.))
                    .text_size(px(14.))
                    .text_color(if Some(i) == active {
                        c.foreground
                    } else {
                        c.muted_foreground
                    })
                    .hover(|r| r.bg(c.fill).text_color(c.foreground))
                    .child(heading.text)
                    .on_click(cx.listener(move |panel, _, window, cx| {
                        panel
                            .editor
                            .update(cx, |editor, cx| editor.reveal_heading(id, window, cx));
                    }))
            }))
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

fn label(text: &'static str, theme: &Theme) -> impl IntoElement {
    div()
        .text_size(px(12.))
        .text_color(theme.colors().muted_foreground)
        .child(text)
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
            .child(heading("Scene", &theme))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .px(px(16.))
                    .pb(px(16.))
                    .child(self.render_status(&theme, cx))
                    .child(self.render_synopsis(&theme, window, cx)),
            )
            .child(heading("Contents", &theme))
            .child(self.render_contents(&theme, cx))
            .child(heading("Referenced by", &theme))
            .child(self.render_backlinks(&theme, cx))
    }
}
