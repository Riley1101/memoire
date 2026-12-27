//! The companion's place in the window. It shares the right-hand side with the
//! scene panel, one of them at a time, and stays open from one writing to the
//! next.

use super::*;
use crate::assistant_panel::{AssistantEvent, AssistantPanel};
use crate::margin::{Margin, MarginEvent};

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

    pub(super) fn toggle_assistant_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let docks = !self.scene_floats(cx.global::<Store>(), window);
        if docks && !self.focus_mode {
            cx.update_global::<Store, _>(|store, _| store.set_flag(key::OUTLINE_OPEN, false));
        }
        self.toggle_assistant(window, cx);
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
        if let Some(margin) = self
            .writing
            .as_ref()
            .and_then(|screen| screen.read(cx).margin().cloned())
        {
            margin.update(cx, |margin, cx| margin.read(mode, cx));
        }
    }

    pub(super) fn margin_for(
        &self,
        name: &str,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Margin> {
        let (name, editor, dir) = (name.to_string(), editor.clone(), self.content_dir.clone());
        let margin = cx.new(|cx| Margin::new(name, editor, dir, window, cx));
        cx.subscribe_in(&margin, window, |shell, _, event, window, cx| {
            shell.open_assistant(window, cx);
            if let Some((panel, _)) = &shell.assistant {
                panel.update(cx, |panel, cx| {
                    if let MarginEvent::Reply { words, body } = event {
                        panel.talk_about(words.clone(), body.clone(), cx);
                    }
                    panel.focus_handle(cx).focus(window, cx);
                });
            }
            shell.sync_toolbar(cx);
            cx.notify();
        })
        .detach();
        margin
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

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn the_side_panel_button_closes_whichever_panel_is_open(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("One.md");
        std::fs::write(&path, "The map moved.").unwrap();
        cx.update(|cx| {
            cx.set_global(Store::default());
            theme::refresh(cx);
            cx.set_global(Versions::load(None));
        });
        let root = dir.path().to_path_buf();
        let (shell, cx) = cx.add_window_view(|_, cx| Shell::new(Some(root), None, cx));
        cx.simulate_resize(gpui::size(px(1800.), px(900.)));
        shell.update_in(cx, |shell, window, cx| {
            shell.open(path, "One.md".into(), window, cx);
            let open = |shell: &Shell| (shell.scene.is_some(), shell.assistant_open);

            shell.toggle_side_panel(window, cx);
            assert_eq!(open(shell), (true, false));
            shell.toggle_assistant(window, cx);
            assert_eq!(open(shell), (false, true));
            shell.toggle_side_panel(window, cx);
            assert_eq!(open(shell), (false, false), "the scene panel stays shut");
            shell.toggle_side_panel(window, cx);
            assert_eq!(open(shell), (true, false));
            shell.toggle_side_panel(window, cx);
            assert_eq!(open(shell), (false, false));
        });
    }
}
