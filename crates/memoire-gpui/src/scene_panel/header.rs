use gpui::{FontWeight, Hsla, MouseButton, MouseDownEvent, anchored, deferred};

use super::*;
use crate::scene::STATUS_PRESETS;
use crate::ui::{menu, menu_item, menu_rule};

fn status_dot(status: &str, theme: &Theme) -> impl IntoElement {
    div()
        .flex_none()
        .size(px(7.))
        .rounded_full()
        .bg(scene::status_colour(status, theme.colors()))
}

fn status_label(status: &str, theme: &Theme) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(9.))
        .child(status_dot(status, theme))
        .child(status.to_string())
}

impl ScenePanel {
    pub(super) fn set_status(&mut self, status: &str, cx: &mut Context<Self>) {
        self.custom_status = None;
        self.status_menu = false;
        self.editor
            .update(cx, |editor, cx| editor.set_meta("status", status, cx));
        cx.notify();
    }

    fn toggle_status_menu(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.menu_closed_at.take() != Some(at) {
            self.status_menu = !self.status_menu;
            cx.notify();
        }
    }

    fn start_custom_status(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.status_menu = false;
        let status = self.editor.read(cx).meta().get("status").to_string();
        let field = cx.new(|cx| {
            let mut field = TextField::new("Name this status", cx);
            field.set_text(&status, cx);
            field
        });
        let focus = field.focus_handle(cx);
        let events = cx.subscribe_in(&field, window, |panel, _, event, window, cx| match event {
            FieldEvent::Submit => panel.focus_editor(window, cx),
            FieldEvent::Cancel => {
                panel.custom_status = None;
                panel.focus_editor(window, cx);
                cx.notify();
            }
            _ => {}
        });
        let blur = cx.on_blur(&focus, window, |panel, _, cx| {
            if let Some((field, _)) = &panel.custom_status {
                let status = field.read(cx).text().to_string();
                panel.set_status(&status, cx);
            }
        });
        focus.focus(window, cx);
        self.custom_status = Some((field, [events, blur]));
        cx.notify();
    }

    pub(super) fn synopsis_event(
        &mut self,
        _: &Entity<TextField>,
        event: &FieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FieldEvent::Changed => self.synopsis_edited = true,
            FieldEvent::Submit => self.focus_editor(window, cx),
            FieldEvent::Cancel => {
                self.synopsis_edited = false;
                let saved = self.editor.read(cx).meta().get("synopsis").to_string();
                self.synopsis
                    .update(cx, |field, cx| field.set_text(&saved, cx));
                self.focus_editor(window, cx);
            }
            _ => {}
        }
    }

    pub fn save_synopsis(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.synopsis_edited) {
            return;
        }
        let text = self.synopsis.read(cx).text().to_string();
        self.editor
            .update(cx, |editor, cx| editor.set_meta("synopsis", &text, cx));
    }

    pub(super) fn render_status(&self, theme: &Theme, cx: &Context<Self>) -> impl IntoElement {
        let c = theme.colors();
        let status = self.editor.read(cx).meta().get("status").to_string();
        let button = row("status", theme)
            .when(self.status_menu, |button| button.bg(c.fill))
            .map(|button| {
                if status.is_empty() {
                    button.text_color(c.muted_foreground).child("Set status")
                } else {
                    button
                        .font_weight(FontWeight::MEDIUM)
                        .child(status_label(&status, theme))
                }
            })
            .child(icon(IconName::ChevronDown, 12., 2.).text_color(c.muted_foreground))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|panel, event: &MouseDownEvent, _, cx| {
                    panel.toggle_status_menu(event.position, cx);
                }),
            );
        div()
            .relative()
            .child(div().flex().child(button))
            .children(self.status_menu.then(|| {
                div().absolute().top(px(34.)).left_0().child(
                    deferred(
                        anchored()
                            .snap_to_window_with_margin(px(8.))
                            .child(Self::render_status_menu(&status, theme, cx)),
                    )
                    .with_priority(1),
                )
            }))
            .children(self.custom_status.as_ref().map(|(field, _)| {
                crate::ui::field_well(field, theme)
                    .mx(px(theme.layout().row_pad_x))
                    .my(px(6.))
            }))
    }

    fn render_status_menu(status: &str, theme: &Theme, cx: &Context<Self>) -> impl IntoElement {
        let presets = STATUS_PRESETS.iter().map(|preset| {
            let tick = if *preset == status { "✓" } else { "" };
            menu_item(*preset, status_label(preset, theme), tick, false, theme)
                .on_click(cx.listener(|panel, _, _, cx| panel.set_status(preset, cx)))
        });
        menu(theme)
            .id("status-menu")
            .occlude()
            .on_mouse_down_out(cx.listener(|panel, event: &MouseDownEvent, _, cx| {
                panel.status_menu = false;
                panel.menu_closed_at = Some(event.position);
                cx.notify();
            }))
            .children(presets)
            .child(menu_rule(theme))
            .child(
                menu_item("custom-status", "Your own status…", "", false, theme).on_click(
                    cx.listener(|panel, _, window, cx| panel.start_custom_status(window, cx)),
                ),
            )
            .when(!status.is_empty(), |menu| {
                menu.child(
                    menu_item("clear-status", "Clear status", "", false, theme)
                        .on_click(cx.listener(|panel, _, _, cx| panel.set_status("", cx))),
                )
            })
    }

    pub(super) fn render_synopsis(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let c = theme.colors();
        let editing = self.synopsis.focus_handle(cx).is_focused(window);
        let ring: Hsla = if editing {
            c.primary.into()
        } else {
            gpui::transparent_black()
        };
        div()
            .mt(px(4.))
            .px(px(theme.layout().row_pad_x - 1.))
            .py(px(5.))
            .rounded(px(7.))
            .border_1()
            .border_color(ring)
            .when(editing, |field| field.bg(c.fill))
            .font_family(theme::SERIF)
            .text_size(px(15.))
            .line_height(px(22.))
            .child(self.synopsis.clone())
    }
}
