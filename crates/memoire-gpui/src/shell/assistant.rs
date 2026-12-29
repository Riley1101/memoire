//! The companion's tab of the side panel (`shell/side.rs`): opening it, the
//! notes of the writing on screen, and where its links lead. It stays open from
//! one writing to the next. What it knows of a writing goes along when that is
//! renamed, deleted or put back.

use super::*;
use crate::assistant_panel::{AssistantEvent, AssistantPanel};
use crate::open_notes::{OpenNotes, Picked};
use memoire_core::trash::{self, TrashEntry, TrashKind};

impl Shell {
    pub(super) fn toggle_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing.is_none() || self.leave_focus_mode(self.assistant_open, window, cx) {
            return;
        }
        let floats = self.side_floats(cx.global::<Store>(), window);
        let behind_history = floats && self.history.is_some();
        if self.assistant_open && !behind_history {
            self.assistant_open = false;
            if !floats {
                cx.update_global::<Store, _>(|store, _| store.set_flag(key::OUTLINE_OPEN, false));
            }
            self.focus(window, cx);
        } else {
            self.open_assistant(window, cx);
            self.focus_assistant(window, cx);
        }
        self.sync_toolbar(cx);
        cx.notify();
    }

    fn focus_assistant(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((panel, _)) = &self.assistant {
            panel.focus_handle(cx).focus(window, cx);
        }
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
        self.focus_assistant(window, cx);
        self.sync_toolbar(cx);
        cx.notify();
    }

    pub(super) fn companion_moved(
        &self,
        from: &str,
        to: &str,
        folder: bool,
        cx: &mut Context<Self>,
    ) {
        crate::open_notes::renamed(from, to, folder, cx);
        if let Some((panel, _)) = &self.assistant {
            panel.update(cx, |panel, _| panel.renamed(from, to, folder));
        }
    }

    pub fn companion_synced(&self, cx: &mut Context<Self>) {
        if cx.global::<Store>().library_data().is_some()
            && let Some((panel, _)) = &self.assistant
        {
            panel.update(cx, |panel, _| panel.synced());
        }
    }

    pub(super) fn companion_trashed(&self, entry: &TrashEntry, cx: &mut Context<Self>) {
        let (path, folder) = (&entry.original_path, entry.kind == TrashKind::Folder);
        if let Some((panel, _)) = &self.assistant {
            panel.update(cx, |panel, cx| panel.stop_inside(path, folder, cx));
        }
        self.companion_moved(path, &trash::history_name(entry), folder, cx);
    }

    pub(super) fn companion_put_back(
        &self,
        entry: &TrashEntry,
        path: &str,
        cx: &mut Context<Self>,
    ) {
        let folder = entry.kind == TrashKind::Folder;
        self.companion_moved(&trash::history_name(entry), path, folder, cx);
    }

    pub(super) fn notes_for(
        name: &str,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<OpenNotes> {
        let (name, editor) = (name.to_string(), editor.clone());
        let notes = cx.new(|cx| OpenNotes::new(name, editor, cx));
        cx.subscribe_in(&notes, window, |shell, _, _: &Picked, window, cx| {
            if !shell.assistant_open && !shell.side_floats(cx.global::<Store>(), window) {
                shell.open_assistant(window, cx);
                shell.sync_toolbar(cx);
                cx.notify();
            }
        })
        .detach();
        notes
    }

    fn open_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.history.is_some() && self.side_floats(cx.global::<Store>(), window) {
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
        self.show_companion_tab(true);
        self.assistant_follows(cx);
    }

    pub(super) fn assistant_follows(&self, cx: &mut Context<Self>) {
        let (Some((panel, _)), Some(screen), Some(name)) =
            (&self.assistant, &self.writing, &self.open_name)
        else {
            return;
        };
        let screen = screen.read(cx);
        let (editor, Some(notes)) = (screen.editor().clone(), screen.notes().cloned()) else {
            return;
        };
        panel.update(cx, |panel, cx| {
            panel.show_writing(name.clone(), &editor, &notes, cx);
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

    fn shell_on<'a>(
        dir: &Path,
        cx: &'a mut TestAppContext,
    ) -> (PathBuf, Entity<Shell>, &'a mut gpui::VisualTestContext) {
        let path = dir.join("One.md");
        std::fs::write(&path, "The map moved.").unwrap();
        cx.update(|cx| {
            cx.set_global(Store::default());
            theme::refresh(cx);
            crate::toast::init(cx);
            crate::keymap::bind(cx);
            cx.set_global(Versions::load(None));
        });
        let root = dir.to_path_buf();
        let (shell, cx) = cx.add_window_view(|window, cx| Shell::new(Some(root), None, window, cx));
        cx.simulate_resize(gpui::size(px(1800.), px(900.)));
        (path, shell, cx)
    }

    #[gpui::test]
    fn the_side_panel_button_closes_whichever_panel_is_open(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (path, shell, cx) = shell_on(dir.path(), cx);
        shell.update_in(cx, |shell, window, cx| {
            shell.open(path, "One.md".into(), window, cx);
            let open = |shell: &Shell| (shell.scene.is_some(), shell.assistant_open);

            shell.toggle_side_panel(window, cx);
            assert_eq!(open(shell), (true, false));
            shell.toggle_assistant(window, cx);
            assert_eq!(open(shell), (false, true));
            shell.toggle_side_panel(window, cx);
            assert_eq!(open(shell), (false, false), "the whole side panel shuts");
            shell.toggle_side_panel(window, cx);
            assert_eq!(open(shell), (false, true), "it opens on the last tab");
            shell.toggle_scene(window, cx);
            assert_eq!(open(shell), (true, false));
            shell.toggle_side_panel(window, cx);
            assert_eq!(open(shell), (false, false));
            shell.toggle_side_panel(window, cx);
        });
        cx.run_until_parked();

        let width =
            |cx: &mut gpui::VisualTestContext| cx.debug_bounds("side-panel").unwrap().size.width;
        assert_eq!(width(cx), px(300.));
        let edge = cx.debug_bounds("side-resize").unwrap().center();
        let none = gpui::Modifiers::none();
        cx.simulate_mouse_down(edge, MouseButton::Left, none);
        for x in [1400., 300.] {
            cx.simulate_mouse_move(gpui::point(px(x), edge.y), MouseButton::Left, none);
        }
        cx.simulate_mouse_up(gpui::point(px(300.), edge.y), MouseButton::Left, none);
        cx.run_until_parked();
        assert_eq!(width(cx), px(720.), "two fifths of the window");
    }

    #[gpui::test]
    fn the_toolbar_has_a_companion_button_only_while_ai_is_on(cx: &mut TestAppContext) {
        use crate::local_ai::{self, LocalAi};
        use memoire_ai::Local;
        use memoire_core::config::{AiProvider, AppConfig};
        let dir = tempfile::tempdir().unwrap();
        let (path, shell, cx) = shell_on(dir.path(), cx);
        let ai_is = |on: bool, cx: &mut gpui::VisualTestContext| {
            shell.update(cx, |_, cx| {
                let mut config = AppConfig::in_dir(Path::new("/none"));
                config.ai_provider = Some(AiProvider::Claude);
                config.ai_enabled = on;
                crate::sync::pretend(config, cx);
                let signed_in = local_ai::signed_in(None);
                local_ai::pretend(LocalAi::found(Local::Claude, signed_in), cx);
                cx.notify();
            });
            cx.run_until_parked();
        };
        shell.update_in(cx, |shell, window, cx| {
            shell.open(path, "One.md".into(), window, cx);
        });
        ai_is(false, cx);
        assert!(cx.debug_bounds("companion-button").is_none());
        ai_is(true, cx);
        for open in [true, false] {
            let button = cx.debug_bounds("companion-button").expect("AI is on");
            cx.simulate_click(button.center(), gpui::Modifiers::none());
            cx.run_until_parked();
            shell.read_with(cx, |shell, _| assert_eq!(shell.assistant_open, open));
        }
        shell.update_in(cx, Shell::toggle_scene);
        cx.run_until_parked();
        let button = cx.debug_bounds("companion-button").unwrap();
        cx.simulate_click(button.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        shell.read_with(cx, |shell, _| {
            assert!(
                shell.assistant_open && shell.scene.is_none(),
                "it takes over from the scene"
            );
        });
    }

    #[gpui::test]
    fn text_size_changes_where_the_cursor_is(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (path, shell, cx) = shell_on(dir.path(), cx);
        shell.update_in(cx, |shell, window, cx| {
            shell.open(path, "One.md".into(), window, cx);
            shell.toggle_assistant(window, cx);
        });
        cx.run_until_parked();
        let sizes = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| {
                let theme = theme::theme(cx);
                (theme.font_size, theme.companion_size)
            })
        };
        let (page, talk) = sizes(cx);
        cx.dispatch_action(LargerText);
        assert_eq!(sizes(cx), (page, talk + 1.));
        for _ in 0..30 {
            cx.dispatch_action(LargerText);
        }
        assert_eq!(sizes(cx), (page, theme::COMPANION_SIZES.1));
        cx.dispatch_action(ResetText);
        assert_eq!(sizes(cx), (page, talk));

        shell.update_in(cx, |shell, window, cx| shell.focus(window, cx));
        cx.run_until_parked();
        cx.dispatch_action(LargerText);
        assert_eq!(sizes(cx), (page + 2., talk));
    }

    #[gpui::test]
    fn the_tabs_switch_back_and_forth_while_a_reply_comes_in(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (path, shell, cx) = shell_on(dir.path(), cx);
        shell.update_in(cx, |shell, window, cx| {
            shell.open(path, "One.md".into(), window, cx);
            shell.toggle_assistant(window, cx);
        });
        cx.run_until_parked();
        let panel = shell.read_with(cx, |shell, _| shell.assistant.as_ref().unwrap().0.clone());
        panel.update(cx, |panel, cx| panel.pretend_reply("One.md", "Half a ", cx));
        for round in 0..3 {
            for companion in [false, true] {
                cx.run_until_parked();
                let side = cx.debug_bounds("side-panel").expect("the panel is there");
                let x = if companion { 0.75 } else { 0.25 };
                let tab = gpui::point(side.left() + side.size.width * x, side.top() + px(26.));
                cx.simulate_click(tab, gpui::Modifiers::none());
                cx.run_until_parked();
                panel.update(cx, |panel, cx| panel.pretend_reply("One.md", "word ", cx));
                cx.run_until_parked();
                shell.read_with(cx, |shell, _| {
                    let open = (shell.scene.is_some(), shell.assistant_open);
                    assert_eq!(open, (!companion, companion), "round {round}");
                });
            }
        }
    }

    #[gpui::test]
    fn a_new_writing_never_gets_what_was_said_about_a_deleted_one(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (path, shell, cx) = shell_on(dir.path(), cx);
        shell.update_in(cx, |shell, window, cx| {
            shell.open(path.clone(), "One.md".into(), window, cx);
            shell.toggle_assistant(window, cx);
            let panel = shell.assistant.as_ref().unwrap().0.clone();
            panel.update(cx, |panel, cx| panel.pretend_reply("One.md", "Alpha.", cx));
            let talks = |cx: &App| panel.read(cx).talks();

            shell.trash_writing(window, cx);
            let [(name, running)] = &talks(cx)[..] else {
                panic!("one conversation");
            };
            assert!(name.starts_with(".trash/") && !running, "{name}");
            let entry = trash::list(dir.path()).unwrap().remove(0);
            shell.put_back(&entry, cx);
            assert_eq!(talks(cx), [("One.md".to_string(), false)]);
        });
        cx.run_until_parked();
    }
}
