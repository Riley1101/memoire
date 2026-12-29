//! What opens over or in place of the screen: the command menu, export and
//! import, shortcuts, the codex, the trash and settings.

use super::*;

impl Shell {
    pub fn open_sync_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(window, cx);
        if let Some(Page::Settings(screen)) = &self.page {
            screen.update(cx, crate::settings::SettingsScreen::show_sync);
        }
    }

    pub fn open_ai_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(window, cx);
        if let Some(Page::Settings(screen)) = &self.page {
            screen.update(cx, crate::settings::SettingsScreen::show_ai);
        }
    }

    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.leave_pages(cx) {
            return;
        }
        self.set_focus_mode(false, window, cx);
        match self.leave_writing(cx) {
            Ok(true) => self.reload_library(cx),
            Ok(false) => {}
            Err(SaveFailed) => return,
        }
        let (content, history) = (self.content_dir.clone(), self.history_dir.clone());
        let shell = cx.weak_entity();
        let screen = cx.new(|cx| SettingsScreen::new(content, history, shell, cx));
        screen.focus_handle(cx).focus(window, cx);
        self.page = Some(Page::Settings(screen));
        cx.notify();
    }

    pub fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette_for(Mode::Commands, window, cx);
    }

    pub fn pick_move(
        &mut self,
        name: String,
        folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_palette_for(Mode::Move { name, folder }, window, cx);
    }

    pub fn pick_status(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let current = self
            .library
            .find(&name)
            .and_then(|w| w.status.clone())
            .unwrap_or_default();
        self.open_palette_for(Mode::Status { name, current }, window, cx);
    }

    pub(super) fn open_palette_for(
        &mut self,
        mode: Mode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let binder = self.home.read(cx).binder().map(str::to_string);
        let (library, open) = (self.library.clone(), self.open_name.clone());
        let palette = cx.new(|cx| Palette::new(library, open, binder, mode, window, cx));
        let subscription =
            cx.subscribe_in(&palette, window, |shell, palette, event, window, cx| {
                let choice = match event {
                    PaletteEvent::Chose(choice) => Some(choice.clone()),
                    PaletteEvent::Close => None,
                };
                let target = palette.read(cx).target().to_string();
                shell.close_palette(window, cx);
                if let Some(choice) = choice {
                    shell.choose(choice, &target, window, cx);
                }
            });
        palette.focus_handle(cx).focus(window, cx);
        self.palette = Some((palette, subscription));
        cx.notify();
    }

    pub(super) fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.take().is_some() {
            self.focus(window, cx);
            cx.notify();
        }
    }

    pub(super) fn choose(
        &mut self,
        choice: Choice,
        target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match choice {
            Choice::Open(name) => {
                if let Some(writing) = self.library.find(&name) {
                    let path = writing.path.clone();
                    self.open(path, name, window, cx);
                }
            }
            Choice::Create(title) => self.create(target, &title, window, cx),
            Choice::NewWriting => self.create(target, "Untitled", window, cx),
            Choice::NewScreenplay => self.create_screenplay(target, window, cx),
            Choice::GoHome => self.go_home(None, window, cx),
            Choice::GoBack => self.go_back(window, cx),
            Choice::GoForward => self.go_forward(window, cx),
            Choice::CloseWriting => self.close_writing(window, cx),
            Choice::Save => {
                self.save_writing(cx);
            }
            Choice::ToggleLibrary => self.toggle_library(window, cx),
            Choice::ToggleBook => self.toggle_book(window, cx),
            Choice::ToggleHistory => self.toggle_history(window, cx),
            Choice::ToggleScene => self.toggle_scene(window, cx),
            #[cfg(feature = "desktop")]
            Choice::ToggleAssistant => self.toggle_assistant(window, cx),
            #[cfg(feature = "desktop")]
            Choice::ReadAs(mode) => self.read_as(mode, window, cx),
            Choice::ToggleFocusMode => {
                let on = !self.focus_mode;
                self.set_focus_mode(on, window, cx);
            }
            Choice::ToggleSpellcheck => {
                let on = !cx.global::<Store>().writing_flag("spellcheck", true);
                cx.update_global::<Store, _>(|store, _| {
                    store.set_in("writing", "spellcheck", on.into());
                });
                toast::show(
                    Toast::success(if on {
                        "Spellcheck on"
                    } else {
                        "Spellcheck off"
                    }),
                    cx,
                );
                cx.refresh_windows();
            }
            Choice::InsertImage => {
                if let Some(screen) = &self.writing {
                    let editor = screen.read(cx).editor().clone();
                    editor.update(cx, crate::editor::EditorView::pick_images);
                }
            }
            Choice::Find(replace) => {
                if let Some(screen) = &self.writing {
                    screen.update(cx, |screen, cx| screen.open_find(replace, window, cx));
                }
            }
            Choice::Trash => self.trash_writing(window, cx),
            Choice::OpenTrash => self.open_trash(window, cx),
            Choice::OpenCodex => self.open_codex(window, cx),
            Choice::Settings => self.open_settings(window, cx),
            Choice::Shortcuts => self.open_shortcuts(window, cx),
            Choice::Export => self.open_export(window, cx),
            Choice::Import => self.open_import(Vec::new(), window, cx),
            Choice::Publish =>
            {
                #[cfg(feature = "desktop")]
                if let Some(sync) = crate::sync::sync(cx) {
                    sync.update(cx, crate::sync::Sync::publish);
                }
            }
            #[cfg(feature = "desktop")]
            Choice::Update => {
                if let Some(updater) = crate::updater::updater(cx) {
                    if updater.read(cx).status == crate::updater::Status::Ready {
                        crate::updater::restart(window, cx);
                    } else {
                        updater.update(cx, |updater, cx| updater.check(false, cx));
                    }
                }
            }
            Choice::Move { name, folder, to } => {
                if folder {
                    self.move_folder(&name, &to, cx);
                } else {
                    self.move_writing(&name, &to, cx);
                }
            }
            Choice::SetStatus { name, status } => self.set_status(&name, &status, cx),
        }
    }

    pub fn open_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self.current_dir(cx);
        self.export_folder(&dir, window, cx);
    }

    pub fn export_folder(&mut self, dir: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.content_dir.clone() else {
            return;
        };
        if !self.save_writing(cx) {
            return;
        }
        let writing = self.open_name.clone();
        let library = self.library.clone();
        let dialog =
            cx.new(|cx| ExportDialog::new(root, writing.as_deref(), dir, library, window, cx));
        let subscription = cx.subscribe_in(&dialog, window, |shell, _, event, window, cx| {
            let ExportEvent::Close = event;
            shell.close_export(window, cx);
        });
        dialog.focus_handle(cx).focus(window, cx);
        self.export = Some((dialog, subscription));
        cx.notify();
    }

    pub(super) fn close_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.export.take().is_some() {
            self.reload_library(cx);
            self.focus(window, cx);
            cx.notify();
        }
    }

    pub(super) fn current_dir(&self, cx: &App) -> String {
        match &self.open_name {
            Some(name) => memoire_core::name::dir(name).to_string(),
            None => self.home.read(cx).dir().unwrap_or_default().to_string(),
        }
    }

    pub fn open_import(
        &mut self,
        sources: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.content_dir.clone() else {
            toast::error(
                "Choose where your library lives first",
                "Settings → Library, then import again.",
                cx,
            );
            return;
        };
        self.close_palette(window, cx);
        if let Some((dialog, _)) = &self.import {
            dialog.update(cx, |dialog, cx| dialog.add_sources(sources, cx));
            dialog.focus_handle(cx).focus(window, cx);
            return;
        }
        let destination = self.current_dir(cx);
        let library = self.library.clone();
        let dialog = cx.new(|cx| ImportDialog::new(root, &destination, &library, sources, cx));
        let subscription =
            cx.subscribe_in(&dialog, window, |shell, _, event, window, cx| match event {
                ImportEvent::Close => shell.close_import(window, cx),
                ImportEvent::Imported {
                    report,
                    destination,
                } => {
                    shell.close_import(window, cx);
                    shell.reload_library(cx);
                    shell.refill_book(window, cx);
                    shell.show_imported(report, destination, window, cx);
                }
            });
        dialog.focus_handle(cx).focus(window, cx);
        self.import = Some((dialog, subscription));
        cx.notify();
    }

    pub(super) fn open_tidy(&mut self, dir: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.save_writing(cx) {
            return;
        }
        self.reload_library(cx);
        let plan = match self.tidy_plan(dir, cx) {
            Ok(plan) => plan,
            Err(error) => {
                toast::error("Couldn't read the chapters", error, cx);
                return;
            }
        };
        if plan.titles() == 0 {
            toast::show(
                Toast::success("Nothing to tidy")
                    .description("No chapter here repeats its title as a heading."),
                cx,
            );
            return;
        }
        let dialog = cx.new(|cx| crate::tidy_dialog::TidyDialog::new(dir.to_string(), plan, cx));
        let subscription = cx.subscribe_in(&dialog, window, |shell, dialog, event, window, cx| {
            let (dir, plan) = {
                let dialog = dialog.read(cx);
                (dialog.dir.clone(), dialog.plan.clone())
            };
            shell.close_tidy(window, cx);
            if let crate::tidy_dialog::TidyEvent::Tidy = event {
                shell.tidy(&dir, &plan, window, cx);
            }
        });
        dialog.focus_handle(cx).focus(window, cx);
        self.tidy = Some((dialog, subscription));
        cx.notify();
    }

    pub(super) fn close_tidy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tidy.take().is_some() {
            self.focus(window, cx);
            cx.notify();
        }
    }

    pub(super) fn close_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.import.take().is_some() {
            self.focus(window, cx);
            cx.notify();
        }
    }

    pub fn open_paths(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let roots = self.content_dir.clone().map(|root| {
            let canonical =
                memoire_core::disk::canonicalize(&root).unwrap_or_else(|_| root.clone());
            (root, canonical)
        });
        let mut writing = None;
        let mut sources = Vec::new();
        for path in paths {
            let inside = roots
                .as_ref()
                .and_then(|(root, canonical)| Some(root.join(path.strip_prefix(canonical).ok()?)));
            match inside {
                Some(path) => {
                    if writing.is_none() && memoire_core::disk::is_file(&path) {
                        writing = Some(path);
                    }
                }
                None => sources.push(path),
            }
        }
        if let Some(path) = writing {
            let name = self.name_of(&path);
            self.open(path, name, window, cx);
        }
        if !sources.is_empty() {
            self.open_import(sources, window, cx);
        }
    }

    pub(super) fn show_imported(
        &mut self,
        report: &memoire_core::import::ImportReport,
        destination: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match (report.created.as_slice(), &self.content_dir) {
            ([name], Some(root)) if report.folders.is_empty() => {
                let path = root.join(name);
                self.open(path, name.clone(), window, cx);
            }
            ([], _) => {}
            _ => {
                let dir = (!destination.is_empty()).then(|| destination.to_string());
                self.go_home(dir, window, cx);
            }
        }
    }

    pub(super) fn open_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_palette(window, cx);
        let sheet = cx.new(Shortcuts::new);
        let subscription = cx.subscribe_in(
            &sheet,
            window,
            |shell, _, _: &crate::shortcuts::Close, window, cx| shell.close_shortcuts(window, cx),
        );
        sheet.focus_handle(cx).focus(window, cx);
        self.shortcuts = Some((sheet, subscription));
        cx.notify();
    }

    pub(super) fn close_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shortcuts.take().is_some() {
            self.focus(window, cx);
            cx.notify();
        }
    }

    pub(super) fn leave_pages(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(Page::Codex { screen: codex, .. }) = &self.page
            && !codex.update(cx, crate::codex::CodexScreen::save)
        {
            return false;
        }
        if matches!(self.page, Some(Page::Codex { .. })) {
            self.mark_leaving(cx);
        }
        self.page = None;
        self.home_sheet = false;
        true
    }

    pub fn open_codex(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use trail::Stop;
        let (binder, writing) = match self.opened_over(cx) {
            Stop::Home { dir } => (dir, None),
            Stop::Writing { name, .. } => (None, Some(name)),
            Stop::Book { binder, at } => (Some(binder), at.map(|(name, _)| name)),
            Stop::Codex {
                binder, writing, ..
            } => (binder, writing),
        };
        let binder = match &writing {
            Some(name) => memoire_core::name::binder(name).map(str::to_string),
            None => binder.map(|dir| memoire_core::name::top(&dir).to_string()),
        };
        self.open_codex_for(binder, writing, window, cx);
    }

    pub(super) fn open_codex_for(
        &mut self,
        binder: Option<String>,
        writing: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.content_dir.clone() else {
            return;
        };
        if matches!(self.page, Some(Page::Codex { .. })) {
            return;
        }
        if !self.leave_pages(cx) {
            return;
        }
        self.set_focus_mode(false, window, cx);
        match self.leave_writing(cx) {
            Ok(true) => self.reload_library(cx),
            Ok(false) => {}
            Err(SaveFailed) => return,
        }
        let library = self.library.clone();
        let shell = cx.weak_entity();
        let screen = cx.new(|cx| CodexScreen::new(root, library, binder, shell, window, cx));
        if let Some(name) = writing {
            screen.update(cx, |screen, _| screen.opened_from(name));
        }
        let subscription =
            cx.subscribe_in(&screen, window, |shell, _, event, window, cx| match event {
                CodexEvent::Close => shell.go_back(window, cx),
                CodexEvent::Open(name) => {
                    shell.open_named(name, window, cx);
                }
            });
        screen.focus_handle(cx).focus(window, cx);
        self.page = Some(Page::Codex {
            screen,
            _events: subscription,
        });
        cx.notify();
    }

    pub(super) fn open_codex_entry(
        &mut self,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_codex(window, cx);
        if let Some(Page::Codex { screen: codex, .. }) = &self.page {
            codex.update(cx, |codex, cx| codex.show_entry(path, window, cx));
        }
    }

    pub fn open_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.content_dir.clone() else {
            return;
        };
        if !self.leave_pages(cx) {
            return;
        }
        self.set_focus_mode(false, window, cx);
        match self.leave_writing(cx) {
            Ok(true) => self.reload_library(cx),
            Ok(false) => {}
            Err(SaveFailed) => return,
        }
        let screen = cx.new(|cx| TrashScreen::new(root, cx));
        let subscription =
            cx.subscribe_in(&screen, window, |shell, _, event, window, cx| match event {
                #[cfg_attr(
                    not(feature = "desktop"),
                    expect(unused_variables, reason = "the web build has no companion")
                )]
                TrashEvent::Restored(entry, path) => {
                    #[cfg(feature = "desktop")]
                    shell.companion_put_back(entry, path, cx);
                    shell.reload_library(cx);
                }
                TrashEvent::Close => {
                    let dir = shell.home.read(cx).dir().map(str::to_string);
                    shell.go_home(dir, window, cx);
                }
            });
        screen.focus_handle(cx).focus(window, cx);
        self.page = Some(Page::Trash {
            screen,
            _events: subscription,
        });
        cx.notify();
    }
}
