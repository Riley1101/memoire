//! The companion's place in the window. It shares the right-hand side with the
//! scene panel, one of them at a time, and stays open from one writing to the
//! next.

use super::*;
use crate::assistant_panel::{AssistantEvent, AssistantPanel};

impl Shell {
    pub(super) fn toggle_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing.is_none() || self.leave_focus_mode(self.assistant_open, window, cx) {
            return;
        }
        let floats = self.scene_floats(cx.global::<Store>(), window);
        let behind_history = floats && self.history.is_some();
        if self.assistant_open && !behind_history {
            self.assistant_open = false;
            if !floats && cx.global::<Store>().flag(key::OUTLINE_OPEN) {
                self.open_scene(window, cx);
            }
            self.focus(window, cx);
        } else {
            self.open_assistant(window, cx);
            if let Some((panel, _)) = &self.assistant {
                panel.focus_handle(cx).focus(window, cx);
            }
        }
        self.sync_toolbar(cx);
        cx.notify();
    }

    pub(super) fn read_as(
        &mut self,
        mode: memoire_ai::Mode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.writing.is_none() {
            return;
        }
        self.set_focus_mode(false, window, cx);
        self.open_assistant(window, cx);
        if let Some((panel, _)) = &self.assistant {
            panel.update(cx, |panel, cx| panel.read_as(mode, cx));
        }
        self.sync_toolbar(cx);
        cx.notify();
    }

    fn open_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.history.is_some() && self.scene_floats(cx.global::<Store>(), window) {
            self.history = None;
        }
        self.save_synopsis(cx);
        self.scene = None;
        if self.assistant.is_none() {
            let content_dir = self.content_dir.clone();
            let panel = cx.new(|cx| AssistantPanel::new(content_dir, window, cx));
            let subscription = cx.subscribe_in(&panel, window, Self::assistant_event);
            self.assistant = Some((panel, subscription));
        }
        self.assistant_open = true;
        self.assistant_follows(cx);
    }

    pub(super) fn assistant_follows(&self, cx: &mut Context<Self>) {
        let (Some((panel, _)), Some(screen), Some(name)) =
            (&self.assistant, &self.writing, &self.open_name)
        else {
            return;
        };
        let editor = screen.read(cx).editor().clone();
        panel.update(cx, |panel, cx| {
            panel.show_writing(name.clone(), &editor, cx);
        });
    }

    fn assistant_event(
        &mut self,
        _: &Entity<AssistantPanel>,
        event: &AssistantEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            AssistantEvent::OpenWriting(name) => {
                if !self.open_named(name, window, cx) {
                    toast::show(Toast::error("That writing isn't there any more"), cx);
                }
            }
            AssistantEvent::OpenEntry(path) => self.open_codex_entry(path, window, cx),
            AssistantEvent::Jumped => {
                if self.side_sheet_open(cx.global::<Store>(), window) {
                    self.toggle_assistant(window, cx);
                }
            }
            AssistantEvent::Leave => {
                if self.side_sheet_open(cx.global::<Store>(), window) {
                    self.toggle_assistant(window, cx);
                } else {
                    self.focus(window, cx);
                }
            }
        }
    }
}
