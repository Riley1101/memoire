//! The side panel to the right of a writing: the scene on one tab and the
//! companion on the other, one of them at a time. It docks beside the page
//! while the page keeps enough room, and floats over it as a sheet otherwise.
//!
//! Its left edge drags to resize it, up to two fifths of the window. Docked,
//! it also stops where the page would get too narrow, so that dragging never
//! turns it into a sheet.

use gpui::{AnyElement, AnyView, DragMoveEvent, Empty, prelude::*};
use std::time::Duration;

use super::*;
use crate::ui::Chrome;
#[cfg(feature = "desktop")]
use crate::ui::{seg_button, segmented};

const DEFAULT_WIDTH: f32 = 300.;
const MIN_WIDTH: f32 = 260.;
const MOST_OF_WINDOW: f32 = 0.4;
const SAVE_WIDTH_DELAY: Duration = Duration::from_millis(300);

struct ResizeHandle;

#[derive(Default)]
pub(super) struct Side {
    companion_last: bool,
    width: Option<f32>,
    save_width: Option<gpui::Task<()>>,
}

fn saved_width(store: &Store) -> f32 {
    store
        .get(key::SCENE_WIDTH)
        .and_then(|width| width.parse().ok())
        .filter(|width: &f32| width.is_finite())
        .unwrap_or(DEFAULT_WIDTH)
}

fn widest(window: f32) -> f32 {
    (window * MOST_OF_WINDOW).max(DEFAULT_WIDTH)
}

fn fit(wanted: f32, window: f32, beside: f32) -> (f32, bool) {
    let width = wanted.clamp(MIN_WIDTH, widest(window));
    let room = window - beside - PANEL_GAP * 3. - MIN_EDITOR_WIDTH;
    if room < width.min(DEFAULT_WIDTH) {
        (width, true)
    } else {
        (width.min(room), false)
    }
}

impl Shell {
    fn side_fit(&self, store: &Store, window: &Window) -> (f32, bool) {
        let beside = if self.history.is_some() || library::docked_beside_writing(store, window) {
            library::SIDE_PANEL_WIDTH + PANEL_GAP
        } else {
            0.
        };
        fit(
            self.side.width.unwrap_or_else(|| saved_width(store)),
            window.viewport_size().width.into(),
            beside,
        )
    }

    pub(super) fn side_floats(&self, store: &Store, window: &Window) -> bool {
        self.side_fit(store, window).1
    }

    fn resize_side(&mut self, width: f32, window: &Window, cx: &mut Context<Self>) {
        let width = width
            .clamp(MIN_WIDTH, widest(window.viewport_size().width.into()))
            .round();
        if self.side.width == Some(width) {
            return;
        }
        self.side.width = Some(width);
        self.side.save_width = Some(cx.spawn(async move |_, cx| {
            cx.background_executor().timer(SAVE_WIDTH_DELAY).await;
            cx.update_global::<Store, _>(|store, _| {
                store.set(key::SCENE_WIDTH, width.to_string());
            });
        }));
        cx.notify();
    }

    pub(super) fn side_sheet_open(&self, store: &Store, window: &Window) -> bool {
        self.writing.is_some()
            && (self.scene.is_some() || self.assistant_open)
            && !self.focus_mode
            && self.history.is_none()
            && !self.library_sheet_open(store, window)
            && self.side_floats(store, window)
    }

    pub(super) fn close_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(feature = "desktop")]
        if self.assistant_open {
            self.toggle_assistant(window, cx);
            return;
        }
        self.toggle_scene(window, cx);
    }

    pub(super) fn toggle_side_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(feature = "desktop")]
        if self.scene.is_none() && self.side.companion_last {
            self.toggle_assistant(window, cx);
            return;
        }
        self.close_side(window, cx);
    }

    pub(super) fn toggle_scene(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.leave_focus_mode(self.scene.is_some(), window, cx) {
            return;
        }
        let floats = self.side_floats(cx.global::<Store>(), window);
        let behind_history = floats && self.history.is_some();
        let open = self.scene.is_none() || behind_history;
        if behind_history {
            self.history = None;
        }
        if !floats {
            cx.update_global::<Store, _>(|store, _| store.set_flag(key::OUTLINE_OPEN, open));
        }
        if open {
            self.show_companion_tab(false);
            self.open_scene(window, cx);
        } else {
            self.save_synopsis(cx);
            self.scene = None;
        }
        self.sync_toolbar(cx);
        cx.notify();
    }

    pub(super) fn show_companion_tab(&mut self, companion: bool) {
        self.assistant_open = companion;
        self.side.companion_last = companion;
    }

    fn side_view(&self) -> Option<AnyView> {
        #[cfg(feature = "desktop")]
        if self.assistant_open {
            return self
                .assistant
                .as_ref()
                .map(|(panel, _)| panel.clone().into());
        }
        self.scene.as_ref().map(|(panel, _)| panel.clone().into())
    }

    pub(super) fn render_side(
        &self,
        theme: &theme::Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if self.writing.is_none() || self.focus_mode {
            return None;
        }
        let view = self.side_view()?;
        let (width, _) = self.side_fit(cx.global::<Store>(), window);
        Some(
            div()
                .id("side-panel")
                .debug_selector(|| "side-panel".into())
                .well(theme)
                .relative()
                .flex()
                .flex_col()
                .flex_none()
                .w(px(width))
                .h_full()
                .rounded(px(12.))
                .font_family(theme::system_ui())
                .text_size(px(13.))
                .line_height(px(18.))
                .on_drag_move(cx.listener(
                    |shell, event: &DragMoveEvent<ResizeHandle>, window, cx| {
                        let width = event.bounds.right() - event.event.position.x;
                        shell.resize_side(width.into(), window, cx);
                    },
                ))
                .children(self.side_tabs(theme))
                .child(div().flex_1().min_h_0().child(view))
                .child(
                    div()
                        .id("side-resize")
                        .debug_selector(|| "side-resize".into())
                        .absolute()
                        .left(px(-4.))
                        .top_0()
                        .bottom_0()
                        .w(px(8.))
                        .cursor(gpui::CursorStyle::ResizeLeftRight)
                        .on_drag(ResizeHandle, |_, _, _, cx| cx.new(|_| Empty)),
                )
                .into_any_element(),
        )
    }

    #[cfg(feature = "desktop")]
    fn side_tabs(&self, theme: &theme::Theme) -> Option<AnyElement> {
        let companion = self.assistant_open;
        let tab = |id: &'static str, label: &'static str, on: bool| {
            seg_button(id, on, theme).flex_1().child(label)
        };
        Some(
            div()
                .px(px(12.))
                .pt(px(12.))
                .child(
                    segmented(theme)
                        .child(
                            tab("side-scene", "Scene", !companion).when(companion, |tab| {
                                tab.on_click(|_, window, cx| {
                                    window.dispatch_action(Box::new(ToggleScene), cx);
                                })
                            }),
                        )
                        .child(tab("side-companion", "Companion", companion).when(
                            !companion,
                            |tab| {
                                tab.on_click(|_, window, cx| {
                                    window.dispatch_action(Box::new(ToggleAssistant), cx);
                                })
                            },
                        )),
                )
                .into_any_element(),
        )
    }

    #[cfg(not(feature = "desktop"))]
    #[expect(clippy::unused_self, reason = "the desktop build has two tabs")]
    fn side_tabs(&self, _: &theme::Theme) -> Option<AnyElement> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_takes_up_to_two_fifths_of_the_window() {
        assert_eq!(fit(9000., 1500., 0.), (600., false));
        assert_eq!(fit(10., 1500., 0.), (MIN_WIDTH, false));
        assert_eq!(fit(DEFAULT_WIDTH, 1500., 0.), (DEFAULT_WIDTH, false));
    }

    #[test]
    fn docked_it_leaves_the_page_room_and_only_a_small_window_floats_it() {
        let (width, floats) = fit(9000., 1280., 276.);
        assert!(!floats && width < 512.);
        assert_eq!(1280. - 276. - PANEL_GAP * 3. - width, MIN_EDITOR_WIDTH);
        assert_eq!(fit(9000., 700., 0.), (DEFAULT_WIDTH, true));
    }

    #[test]
    fn a_saved_width_that_is_no_number_is_the_default() {
        let mut store = Store::default();
        assert_eq!(saved_width(&store), DEFAULT_WIDTH);
        for wrong in ["wide", "NaN", "inf"] {
            store.set(key::SCENE_WIDTH, wrong);
            assert_eq!(saved_width(&store), DEFAULT_WIDTH);
        }
        store.set(key::SCENE_WIDTH, "512");
        assert_eq!(saved_width(&store), 512.);
    }
}
