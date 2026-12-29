//! The library panel's own doings: folding, its right-click menu and renaming
//! in place.

use super::*;

impl Shell {
    pub fn toggle_folder(&mut self, path: String, open: bool, cx: &mut Context<Self>) {
        self.sidebar.folds.insert(path, !open);
        self.save_sidebar(cx);
    }

    pub fn collapse_folders(&mut self, cx: &mut Context<Self>) {
        for folder in &self.library.folders {
            self.sidebar.folds.insert(folder.clone(), false);
        }
        self.save_sidebar(cx);
    }

    pub fn toggle_section(&mut self, favourites: bool, cx: &mut Context<Self>) {
        let hidden = if favourites {
            &mut self.sidebar.favourites_hidden
        } else {
            &mut self.sidebar.binders_hidden
        };
        *hidden = !*hidden;
        self.save_sidebar(cx);
    }

    pub(super) fn save_sidebar(&mut self, cx: &mut Context<Self>) {
        let ui = &self.sidebar;
        cx.update_global::<Store, _>(|store, _| ui.save(store));
        cx.notify();
    }

    pub fn open_sidebar_menu(
        &mut self,
        entry: library::Entry,
        at: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.sidebar.menu = Some((entry, at));
        self.sidebar.screenplays = cx.global::<Store>().screenplays();
        cx.notify();
    }

    pub fn close_sidebar_menu(&mut self, cx: &mut Context<Self>) {
        if self.sidebar.menu.take().is_some() {
            cx.notify();
        }
    }

    pub fn sidebar_act(
        &mut self,
        act: library::MenuAct,
        entry: library::Entry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use library::{Entry, MenuAct};
        self.sidebar.menu = None;
        let folder = entry.is_folder();
        let path = entry.path().to_string();
        match act {
            MenuAct::Open => match &entry {
                Entry::Folder(_) => self.go_home(Some(path), window, cx),
                Entry::Writing(name) => {
                    if let Some(writing) = self.library.find(name) {
                        let file = writing.path.clone();
                        self.open(file, path, window, cx);
                    }
                }
            },
            MenuAct::Manuscript => self.open_manuscript(&path, None, window, cx),
            MenuAct::Favourite => {
                self.sidebar.toggle_favourite(entry);
                self.save_sidebar(cx);
            }
            MenuAct::NewWriting => {
                self.sidebar.folds.insert(path.clone(), true);
                self.save_sidebar(cx);
                self.create(&path, "Untitled", window, cx);
            }
            MenuAct::NewScreenplay => {
                self.sidebar.folds.insert(path.clone(), true);
                self.save_sidebar(cx);
                self.create_screenplay(&path, window, cx);
            }
            MenuAct::NewFolder => {
                if let Some(made) = self.new_folder(Some(&path), cx) {
                    self.sidebar.folds.insert(path, true);
                    self.save_sidebar(cx);
                    self.start_sidebar_rename(Entry::Folder(made), window, cx);
                }
            }
            MenuAct::Tidy => self.open_tidy(&path, window, cx),
            MenuAct::Rename => self.start_sidebar_rename(entry, window, cx),
            MenuAct::Duplicate => {
                self.duplicate(&path, cx);
                self.refill_book(window, cx);
            }
            MenuAct::Move => {
                if self.close_if_inside(&path, folder, window, cx) {
                    self.pick_move(path, folder, window, cx);
                }
            }
            MenuAct::Status => self.pick_status(path, window, cx),
            MenuAct::Reveal => self.reveal(&path, cx),
            MenuAct::Trash => {
                let loaded = self
                    .open_inside(&path, folder, cx)
                    .and_then(|_| self.loaded_book(cx));
                if self.close_if_inside(&path, folder, window, cx) {
                    self.trash_item(&path, folder, cx);
                    self.reopen_book(loaded, None, window, cx);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn open_inside(&self, path: &str, folder: bool, cx: &App) -> Option<String> {
        self.open_name.clone().filter(|open| {
            self.book_view()
                .is_some_and(|book| book.read(cx).has_inside(path, folder))
                || open == path
                || (folder && memoire_core::name::is_within(open, path))
        })
    }

    pub(super) fn close_if_inside(
        &mut self,
        path: &str,
        folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(open) = self.open_inside(path, folder, cx) else {
            return true;
        };
        if self.leave_writing(cx).is_err() {
            return false;
        }
        let dir = memoire_core::name::parent(&open).map(str::to_string);
        self.go_home(dir, window, cx);
        true
    }

    pub(super) fn start_sidebar_rename(
        &mut self,
        entry: library::Entry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = match &entry {
            library::Entry::Folder(path) => memoire_core::name::base(path).to_string(),
            library::Entry::Writing(name) => crate::titles::title_of(name, cx),
        };
        let field = cx.new(|cx| {
            let mut field = crate::ui::field::TextField::new("Name", cx);
            field.set_text(&current, cx);
            field
        });
        let events = cx.subscribe_in(&field, window, |shell, field, event, window, cx| {
            use crate::ui::field::FieldEvent;
            match event {
                FieldEvent::Submit => {
                    let text = field.read(cx).text().trim().to_string();
                    shell.finish_sidebar_rename(text, window, cx);
                }
                FieldEvent::Cancel => {
                    shell.sidebar.renaming = None;
                    shell.sidebar_rename = None;
                    shell.focus(window, cx);
                    cx.notify();
                }
                _ => {}
            }
        });
        field.focus_handle(cx).focus(window, cx);
        field.update(cx, crate::ui::field::TextField::select_all_text);
        self.sidebar.renaming = Some((entry, field));
        self.sidebar_rename = Some(events);
        cx.notify();
    }

    pub fn finish_sidebar_rename(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((entry, _)) = self.sidebar.renaming.take() else {
            return;
        };
        self.sidebar_rename = None;
        let (path, folder) = (entry.path().to_string(), entry.is_folder());
        let current = match &entry {
            library::Entry::Folder(path) => memoire_core::name::base(path).to_string(),
            library::Entry::Writing(name) => crate::titles::title_of(name, cx),
        };
        if text.is_empty() || text == current {
            self.focus(window, cx);
            cx.notify();
            return;
        }
        let open = self.open_inside(&path, folder, cx);
        let mut loaded = self.loaded_book(cx);
        if let Some(loaded) = loaded.as_mut().filter(|_| !folder) {
            loaded.forget(&path);
        }
        if !self.close_if_inside(&path, folder, window, cx) {
            return;
        }
        let target = if folder {
            memoire_core::name::sibling(&path, &text)
        } else {
            files::renamed(&path, &text)
        };
        if folder {
            self.rename_folder(&path, &text, cx);
        } else {
            self.rename_writing(&path, &text, cx);
        }
        if let Some(open) = open
            && self.reopen_moved(open, loaded, (&path, &target), window, cx)
        {
            return;
        }
        self.focus(window, cx);
        cx.notify();
    }
}
