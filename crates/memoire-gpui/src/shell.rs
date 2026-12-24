//! The window: the desk (`bg-frame`), the library panel on it, and the one
//! screen showing beside it, home or a writing. Moving between them goes
//! through here, so an open writing is always saved before it is left.

use gpui::{
    App, AppContext, BorrowAppContext, Context, Entity, Focusable, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Render, Styled, Subscription, Window, div, px,
};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::codex::{CodexEvent, CodexScreen};
use crate::editor::{EditorView, OpenCodexEntry, OpenWriting, PickFormat, Saved};
use crate::export_dialog::{ExportDialog, ExportEvent};
use crate::history::{HistoryEvent, HistoryPanel};
use crate::home::HomeScreen;
use crate::import_dialog::{ImportDialog, ImportEvent};
use crate::library::{self, Library, Place};
use crate::palette::{Choice, Mode, Palette, PaletteEvent};
use crate::scene_panel::ScenePanel;
use crate::settings::SettingsScreen;
use crate::shortcuts::Shortcuts;
use crate::store::Store;
use crate::theme;
use crate::toast::{self, Toast};
use crate::trash::{TrashEvent, TrashScreen};
use crate::versions::Versions;
use crate::writing::{self, WritingScreen};

pub use crate::actions::*;

pub struct Shell {
    /// The library's root folder.
    content_dir: Option<PathBuf>,
    /// Where the writings' version history is kept.
    history_dir: Option<PathBuf>,
    library: Rc<Library>,
    home: Entity<HomeScreen>,
    /// The open writing; home shows when there is none.
    writing: Option<Entity<WritingScreen>>,
    /// The open writing's name in the library.
    open_name: Option<String>,
    /// The command menu, while it is open.
    palette: Option<(Entity<Palette>, Subscription)>,
    /// The open writing's history panel, while it is open.
    history: Option<(Entity<HistoryPanel>, Subscription)>,
    /// The open writing's scene panel, while it is open.
    scene: Option<(Entity<ScenePanel>, Subscription)>,
    /// Recently deleted, in place of home while it shows.
    trash: Option<(Entity<TrashScreen>, Subscription)>,
    codex: Option<(Entity<CodexScreen>, Subscription)>,
    /// The export dialog, while it's open.
    export: Option<(Entity<ExportDialog>, Subscription)>,
    /// The import dialog, while it's open.
    import: Option<(Entity<ImportDialog>, Subscription)>,
    /// The keyboard shortcuts, while they show.
    shortcuts: Option<(Entity<Shortcuts>, Subscription)>,
    /// Settings, in place of home and the library while it shows.
    settings: Option<Entity<SettingsScreen>>,
    /// What just happened, in the corner.
    toasts: Entity<crate::toast::Toasts>,
    /// The library open over home or the trash, the window too narrow to
    /// dock it there. Going anywhere puts it away.
    home_sheet: bool,
    /// The library sidebar's folds, sections, favourites, and its menu and
    /// rename while they show.
    sidebar: library::SidebarUi,
    /// The sidebar's rename field's events, while it shows.
    sidebar_rename: Option<Subscription>,
    /// Focus mode: only the paper, its chrome faded, the panels away.
    focus_mode: bool,
    /// Focus mode took the window full screen, so leaving it gives it back.
    entered_fullscreen: bool,
}

/// The open writing couldn't be saved, so it wasn't closed.
pub struct SaveFailed;

impl Shell {
    pub fn new(
        content_dir: Option<PathBuf>,
        history_dir: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Self {
        let library = Rc::new(Library::load(
            content_dir.as_deref(),
            history_dir.as_deref(),
            &crate::export_dialog::exclude_statuses(cx),
        ));
        let shell = cx.weak_entity();
        let home = cx.new(|cx| HomeScreen::new(library.clone(), shell, cx));
        let toasts = crate::toast::init(cx);
        // The sidebar's Publish row follows the sync state.
        #[cfg(feature = "desktop")]
        {
            let sync = crate::sync::init(cx);
            cx.observe(&sync, |_, _, cx| cx.notify()).detach();
        }
        Self {
            content_dir,
            history_dir,
            library,
            home,
            writing: None,
            open_name: None,
            palette: None,
            history: None,
            scene: None,
            trash: None,
            codex: None,
            settings: None,
            export: None,
            import: None,
            shortcuts: None,
            toasts,
            home_sheet: false,
            sidebar: cx
                .try_global::<Store>()
                .map(library::SidebarUi::load)
                .unwrap_or_default(),
            sidebar_rename: None,
            focus_mode: false,
            entered_fullscreen: false,
        }
    }

    /// The name the library gives a file: its path inside the library.
    pub fn name_of(&self, path: &Path) -> String {
        self.content_dir
            .as_deref()
            .and_then(|root| path.strip_prefix(root).ok())
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned()
    }

    /// Opens a writing, leaving (and saving) the one that was open.
    pub fn open(
        &mut self,
        path: PathBuf,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Already open: reading it again would miss its unsaved edits.
        if self.open_name.as_deref() == Some(name.as_str()) {
            self.focus(window, cx);
            return;
        }
        let text = match read_writing(&name, &path, cx) {
            Ok(text) => text,
            Err(error) => {
                toast::show(
                    Toast::error("Couldn't open that writing").description(error.to_string()),
                    cx,
                );
                return;
            }
        };
        if !self.leave_pages(cx) || self.leave_writing(cx).is_err() {
            return;
        }
        self.show_writing(path, name, text, window, cx);
    }

    /// Puts `text` in a fresh editor as the writing `name`.
    fn show_writing(
        &mut self,
        path: PathBuf,
        name: String,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let byline = writing::byline(&path, self.content_dir.as_deref());
        let document = editor_core::parse(name.as_str(), &text);
        // The codex its names are looked up in: its binder's and the shared one.
        let codex = self.content_dir.as_deref().and_then(|root| {
            let binder = name.split_once('/').map(|(binder, _)| binder);
            memoire_core::codex::list_entities(root, binder).ok()
        });
        let editor = cx.new(|cx| {
            let mut editor = EditorView::new(document, Some(path), cx);
            editor.set_byline(byline);
            editor.set_library_name(name.clone());
            if let Some(codex) = codex {
                editor.set_codex(codex, cx);
            }
            editor
        });
        // Each save is a new version in the history panel.
        cx.subscribe(&editor, |shell, _, _: &Saved, cx| shell.refresh_history(cx))
            .detach();
        editor.focus_handle(cx).focus(window, cx);
        cx.subscribe_in(
            &editor,
            window,
            |shell, _, PickFormat(screenplay), window, cx| {
                shell.pick_format(*screenplay, window, cx)
            },
        )
        .detach();
        // A link to another writing opens it here.
        cx.subscribe_in(
            &editor,
            window,
            |shell, _, OpenWriting(name), window, cx| match shell.library.find(name) {
                Some(writing) => {
                    let path = writing.path.clone();
                    shell.open(path, name.clone(), window, cx);
                }
                None => toast::show(
                    Toast::error("That link goes nowhere")
                        .description(format!("There's no writing called “{name}”.")),
                    cx,
                ),
            },
        )
        .detach();
        // ⌘-click on a codex name opens its entry.
        cx.subscribe_in(
            &editor,
            window,
            |shell, _, OpenCodexEntry(path), window, cx| {
                shell.open_codex(window, cx);
                if let Some((codex, _)) = &shell.codex {
                    codex.update(cx, |codex, cx| codex.show_entry(path, window, cx));
                }
            },
        )
        .detach();
        let screen = cx.new(|cx| WritingScreen::new(editor, cx));
        // Its binder's other writings, for the binder's goal.
        if let Some((binder, _)) = name.split_once('/') {
            let others = self
                .library
                .inside(binder)
                .filter(|w| w.name != name)
                .map(|w| w.words)
                .sum();
            screen.update(cx, |screen, _| screen.set_binder_words(others));
        }
        // The toolbar's library button changes what the shell draws.
        cx.observe(&screen, |_, _, cx| cx.notify()).detach();
        // Focus mode carries on into the next writing.
        let focus_mode = self.focus_mode;
        screen.update(cx, |screen, cx| screen.set_focus_mode(focus_mode, cx));
        self.writing = Some(screen);
        self.settings = None;
        self.trash = None;
        self.codex = None;
        self.open_name = Some(name.clone());
        self.scene = None;
        if cx.global::<Store>().get("outlineOpen") == Some("true") {
            self.open_scene(window, cx);
        }
        cx.update_global::<Store, _>(|store, _| store.set("lastWriting", name));
        self.refresh_history(cx);
        self.sync_toolbar(cx);
        cx.notify();
    }

    // ----- focus mode -----------------------------------------------------

    /// ⌘.: focus mode on or off. Only with a writing open. Full screen too
    /// when the writer asked for that (`writing.focusFullscreen`, off by
    /// default: it takes the whole desktop with it on macOS).
    fn set_focus_mode(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let on = on && self.writing.is_some();
        if self.focus_mode == on {
            return;
        }
        self.focus_mode = on;
        if let Some(screen) = &self.writing {
            screen.update(cx, |screen, cx| screen.set_focus_mode(on, cx));
        }
        let wants_fullscreen = cx.global::<Store>().writing_flag("focusFullscreen", false);
        if on && wants_fullscreen && !window.is_fullscreen() {
            window.toggle_fullscreen();
            self.entered_fullscreen = true;
        } else if !on && std::mem::take(&mut self.entered_fullscreen) && window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        cx.notify();
    }

    // ----- scene panel ----------------------------------------------------

    /// ⌘⇧O: the scene panel at the paper's right, remembered across writings.
    fn toggle_scene(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.leave_focus_mode(self.scene.is_some(), window, cx) {
            return;
        }
        let open = self.scene.is_none();
        cx.update_global::<Store, _>(|store, _| store.set("outlineOpen", open.to_string()));
        if open {
            self.open_scene(window, cx);
        } else {
            self.scene = None;
        }
        if let Some(screen) = &self.writing {
            screen.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
    }

    fn open_scene(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(screen), Some(name)) = (&self.writing, &self.open_name) else {
            return;
        };
        let editor = screen.read(cx).editor().clone();
        let files = self
            .library
            .writings
            .iter()
            .map(|w| (w.name.clone(), w.path.clone()))
            .collect();
        let name = name.clone();
        let content_dir = self.content_dir.clone();
        let panel = cx.new(|cx| ScenePanel::new(editor, content_dir, name, files, window, cx));
        let subscription =
            cx.subscribe_in(&panel, window, |shell, _, OpenWriting(name), window, cx| {
                if let Some(writing) = shell.library.find(name) {
                    let path = writing.path.clone();
                    shell.open(path, name.clone(), window, cx);
                }
            });
        self.scene = Some((panel, subscription));
    }

    // ----- history --------------------------------------------------------

    /// ⌥⌘⇧H (Ctrl+Alt+Shift+H): the open writing's history, in the library's place.
    fn toggle_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.leave_focus_mode(self.history.is_some(), window, cx) {
            return;
        }
        if self.history.take().is_some() || self.open_name.is_none() {
            self.sync_toolbar(cx);
            cx.notify();
            return;
        }
        let panel = cx.new(|_| HistoryPanel::new(String::new(), None));
        let subscription = cx.subscribe_in(&panel, window, |shell, _, event, window, cx| {
            let HistoryEvent::Goto(id) = event;
            shell.restore(*id, window, cx);
        });
        self.history = Some((panel, subscription));
        // The two panels share the space beside the paper.
        cx.update_global::<Store, _>(|store, _| store.set("libraryOpen", "false"));
        self.refresh_history(cx);
        self.sync_toolbar(cx);
        cx.notify();
    }

    /// ⌘\: the library beside the writing, or over it in a narrow window.
    /// Home docks it whenever there's room; narrower, it opens over home.
    fn toggle_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing.is_none() {
            if self.home_sheet || self.library_fits_over_home(window) {
                self.home_sheet = !self.home_sheet;
                cx.notify();
            }
            return;
        }
        let open = cx.global::<Store>().get("libraryOpen") == Some("true");
        if self.leave_focus_mode(open, window, cx) {
            return;
        }
        cx.update_global::<Store, _>(|store, _| store.set("libraryOpen", (!open).to_string()));
        if !open {
            self.history = None;
        }
        self.sync_toolbar(cx);
        cx.notify();
    }

    /// A panel asked for in focus mode, which hides them all: leaves focus
    /// mode first, so the toggle never flips a panel the writer can't see.
    /// True when that already shows the panel (`open`), and nothing's left
    /// to do.
    fn leave_focus_mode(
        &mut self,
        open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.focus_mode {
            return false;
        }
        self.set_focus_mode(false, window, cx);
        open
    }

    /// Home or the trash is showing in a window too narrow to dock the
    /// library beside it. Settings and the codex have sidebars of their own.
    fn library_fits_over_home(&self, window: &Window) -> bool {
        self.writing.is_none()
            && self.settings.is_none()
            && self.codex.is_none()
            && window.viewport_size().width < px(library::DOCK_WIDTH)
    }

    /// The library is open over a writing or home, the window too narrow to
    /// dock it.
    fn library_sheet_open(&self, store: &Store, window: &Window) -> bool {
        if self.writing.is_none() {
            return self.home_sheet && self.library_fits_over_home(window);
        }
        self.writing.is_some()
            && !self.focus_mode
            && self.history.is_none()
            && store.get("libraryOpen") == Some("true")
            && !library::docked_beside_writing(store, window)
    }

    /// Reads the open writing's history into the panel, if it is showing.
    fn refresh_history(&mut self, cx: &mut Context<Self>) {
        let (Some((panel, _)), Some(name)) = (&self.history, &self.open_name) else {
            return;
        };
        let summary = cx.update_global::<Versions, _>(|versions, _| versions.summary(name));
        let title = name.rsplit('/').next().unwrap_or(name);
        let title = title.strip_suffix(".md").unwrap_or(title).to_string();
        panel.update(cx, |panel, cx| {
            *panel = HistoryPanel::new(title, summary);
            cx.notify();
        });
    }

    /// Goes back to version `id`: unsaved edits are saved first, so they
    /// stay in the history too.
    fn restore(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.show_version(|versions, name| versions.goto(name, id), window, cx);
    }

    /// ⌘⌥Z and ⌘⌥⇧Z: the saved version before the open one, or after it.
    /// What's on screen is saved first, so stepping back lands on what was
    /// there before it.
    fn step_version(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(screen), Some(name)) = (&self.writing, self.open_name.clone()) else {
            return;
        };
        let editor = screen.read(cx).editor().clone();
        if !editor.update(cx, |editor, cx| editor.save_if_dirty(cx)) {
            return;
        }
        let summary = cx.update_global::<Versions, _>(|versions, _| versions.summary(&name));
        let node = summary.and_then(|s| s.current.map(|current| s.nodes[current.0].clone()));
        // Nothing before the first version, nor after the newest.
        let there = node.is_some_and(|node| {
            if forward {
                !node.children.is_empty()
            } else {
                node.parent.is_some()
            }
        });
        if there {
            self.show_version(|versions, name| versions.step(name, forward), window, cx);
        }
    }

    /// Opens the version `pick` makes current in place of the open writing,
    /// keeping its history panel showing if it was.
    fn show_version(
        &mut self,
        pick: impl FnOnce(&mut Versions, &str) -> Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = self.open_name.clone() else {
            return;
        };
        let Some(path) = self
            .library
            .find(&name)
            .map(|w| w.path.clone())
            .or_else(|| self.content_dir.as_ref().map(|root| root.join(&name)))
        else {
            return;
        };
        if self.leave_writing(cx).is_err() {
            return;
        }
        let history = self.history.is_some();
        let text = cx.update_global::<Versions, _>(|versions, _| pick(versions, &name));
        let Some(text) = text else { return };
        self.show_writing(path, name, text, window, cx);
        if history && self.history.is_none() {
            self.toggle_history(window, cx);
        }
    }

    /// Tells the writing's toolbar which panel is open beside it.
    fn sync_toolbar(&self, cx: &mut Context<Self>) {
        let open = self.history.is_some();
        if let Some(screen) = &self.writing {
            screen.update(cx, |screen, cx| screen.set_history_open(open, cx));
        }
    }

    /// Opens or closes a folder in the library sidebar, `open` being how it
    /// shows now.
    pub fn toggle_folder(&mut self, path: String, open: bool, cx: &mut Context<Self>) {
        self.sidebar.folds.insert(path, !open);
        self.save_sidebar(cx);
    }

    /// Closes every folder in the library sidebar.
    pub fn collapse_folders(&mut self, cx: &mut Context<Self>) {
        for folder in &self.library.folders {
            self.sidebar.folds.insert(folder.clone(), false);
        }
        self.save_sidebar(cx);
    }

    /// Puts the sidebar's favourites, or its binders, away or back.
    pub fn toggle_section(&mut self, favourites: bool, cx: &mut Context<Self>) {
        let hidden = if favourites {
            &mut self.sidebar.favourites_hidden
        } else {
            &mut self.sidebar.binders_hidden
        };
        *hidden = !*hidden;
        self.save_sidebar(cx);
    }

    fn save_sidebar(&mut self, cx: &mut Context<Self>) {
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

    /// Does what was chosen in the sidebar's right-click menu.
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
            MenuAct::Rename => self.start_sidebar_rename(entry, window, cx),
            MenuAct::Duplicate => {
                self.duplicate(&path, cx);
            }
            MenuAct::Move => {
                if self.close_if_inside(&path, folder, window, cx) {
                    self.pick_move(path, folder, window, cx);
                }
            }
            MenuAct::Status => self.pick_status(path, window, cx),
            MenuAct::Reveal => self.reveal(&path, cx),
            MenuAct::Trash => {
                if self.close_if_inside(&path, folder, window, cx) {
                    self.trash_item(&path, folder, cx);
                }
            }
        }
        cx.notify();
    }

    /// The open writing's name, if it's `path` or inside the folder `path`.
    fn open_inside(&self, path: &str, folder: bool) -> Option<String> {
        self.open_name.clone().filter(|open| {
            open == path || (folder && open.strip_prefix(path).is_some_and(|r| r.starts_with('/')))
        })
    }

    /// Before the sidebar moves, renames or trashes `path`: saves and closes
    /// the open writing if it's that or in it, going to the folder it was
    /// in, so its editor doesn't keep a path that's gone. False if it
    /// couldn't be saved.
    fn close_if_inside(
        &mut self,
        path: &str,
        folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(open) = self.open_inside(path, folder) else {
            return true;
        };
        if self.leave_writing(cx).is_err() {
            return false;
        }
        let dir = open.rsplit_once('/').map(|(dir, _)| dir.to_string());
        self.go_home(dir, window, cx);
        true
    }

    /// Puts a field in place of a sidebar row's name, the name selected.
    fn start_sidebar_rename(
        &mut self,
        entry: library::Entry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = match &entry {
            library::Entry::Folder(path) => path.rsplit('/').next().unwrap_or(path).to_string(),
            library::Entry::Writing(name) => crate::manuscript::label_of(name),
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
        field.update(cx, |field, cx| field.select_all_text(cx));
        self.sidebar.renaming = Some((entry, field));
        self.sidebar_rename = Some(events);
        cx.notify();
    }

    /// Gives the sidebar row being renamed the name typed, unless it's empty.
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
            library::Entry::Folder(path) => path.rsplit('/').next().unwrap_or(path).to_string(),
            library::Entry::Writing(name) => crate::manuscript::label_of(name),
        };
        if text.is_empty() || text == current {
            self.focus(window, cx);
            cx.notify();
            return;
        }
        // The open writing, if it's renamed or in the folder renamed, is
        // closed first and opened again under its new name.
        let open = self.open_inside(&path, folder);
        if open.is_some() && !self.close_if_inside(&path, folder, window, cx) {
            return;
        }
        let dir = path.rsplit_once('/').map(|(dir, _)| dir);
        let target = match (folder, dir) {
            (true, Some(dir)) => format!("{dir}/{text}"),
            (true, None) => text.clone(),
            (false, Some(dir)) => format!("{dir}/{text}.md"),
            (false, None) => format!("{text}.md"),
        };
        if folder {
            self.rename_folder(&path, &text, cx);
        } else {
            self.rename_writing(&path, &text, cx);
        }
        if let Some(open) = open {
            let renamed = if open == path {
                target
            } else {
                format!("{target}{}", &open[path.len()..])
            };
            // Under its new name, or its old one if the rename didn't happen.
            let found = [renamed, open]
                .into_iter()
                .find_map(|name| self.library.find(&name).map(|w| (w.path.clone(), name)));
            if let Some((file, name)) = found {
                self.open(file, name, window, cx);
                return;
            }
        }
        self.focus(window, cx);
        cx.notify();
    }

    /// Goes home, to every writing or one binder's.
    pub fn go_home(&mut self, binder: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.set_focus_mode(false, window, cx);
        match self.leave_writing(cx) {
            // Its save moved it to the top of the recent writings.
            Ok(true) => self.reload_library(cx),
            Ok(false) => {}
            Err(SaveFailed) => return,
        }
        if !self.leave_pages(cx) {
            return;
        }
        self.home.update(cx, |home, cx| home.show(binder, cx));
        self.home.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// From a writing, back to the binder or folder it's in (Home for one at
    /// the top).
    pub fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.open_name.clone() else {
            return;
        };
        let folder = name.rsplit_once('/').map(|(dir, _)| dir.to_string());
        self.go_home(folder, window, cx);
    }

    /// Saves the open writing, if it has changes, and leaves it open: for a
    /// browser's page going out of sight, which may be the last it's seen.
    /// False if it couldn't be saved.
    pub fn save_writing(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(screen) = &self.writing else {
            return true;
        };
        let editor = screen.read(cx).editor().clone();
        editor.update(cx, |editor, cx| editor.save_if_dirty(cx))
    }

    /// Closes the open writing, saving it first: whether one was open. A
    /// writing that couldn't be saved stays open, its error showing, rather
    /// than go with its edits.
    pub fn leave_writing(&mut self, cx: &mut Context<Self>) -> Result<bool, SaveFailed> {
        let Some(screen) = &self.writing else {
            return Ok(false);
        };
        let editor = screen.read(cx).editor().clone();
        if !editor.update(cx, |editor, cx| editor.save_if_dirty(cx)) {
            return Err(SaveFailed);
        }
        self.writing = None;
        self.open_name = None;
        self.history = None;
        self.scene = None;
        Ok(true)
    }

    /// Settings, in place of whatever was showing; the open writing is saved
    /// and closed first, as the web app leaves it for its settings page.
    /// Settings, on the cloud sync pane.
    pub fn open_sync_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(window, cx);
        if let Some(screen) = &self.settings {
            screen.update(cx, |screen, cx| screen.show_sync(cx));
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
        self.settings = Some(screen);
        cx.notify();
    }

    /// ⌘K: the command menu, over whatever is showing.
    pub fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette_for(Mode::Commands, window, cx);
    }

    /// The command menu as a picker of where to move a writing or folder.
    pub fn pick_move(
        &mut self,
        name: String,
        folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_palette_for(Mode::Move { name, folder }, window, cx);
    }

    /// The command menu as a picker of a writing's status.
    pub fn pick_status(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let current = self
            .library
            .find(&name)
            .and_then(|w| w.status.clone())
            .unwrap_or_default();
        self.open_palette_for(Mode::Status { name, current }, window, cx);
    }

    fn open_palette_for(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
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

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.take().is_some() {
            self.focus(window, cx);
            cx.notify();
        }
    }

    /// Carries out what was chosen in the command menu.
    fn choose(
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
            Choice::Save => {
                if let Some(screen) = &self.writing {
                    let editor = screen.read(cx).editor().clone();
                    editor.update(cx, |editor, cx| editor.save_if_dirty(cx));
                }
            }
            Choice::ToggleLibrary => self.toggle_library(window, cx),
            Choice::ToggleHistory => self.toggle_history(window, cx),
            Choice::ToggleScene => self.toggle_scene(window, cx),
            Choice::ToggleFocusMode => {
                let on = !self.focus_mode;
                self.set_focus_mode(on, window, cx);
            }
            Choice::ToggleSpellcheck => {
                let on = !cx.global::<Store>().writing_flag("spellcheck", true);
                cx.update_global::<Store, _>(|store, _| {
                    store.set_in("writing", "spellcheck", on.into())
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
                    editor.update(cx, |editor, cx| editor.pick_images(cx));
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
                    sync.update(cx, |sync, cx| sync.publish(cx));
                }
            }
            Choice::Update =>
            {
                #[cfg(feature = "desktop")]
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

    /// Makes an empty writing called `title` in `dir` (numbered if the name is
    /// taken) and opens it.
    pub fn create(&mut self, dir: &str, title: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.create_with(dir, title, "", window, cx);
    }

    /// A new screenplay in `dir`: a writing whose front matter makes it one,
    /// its body Fountain, opened on an empty scene heading.
    pub fn create_screenplay(&mut self, dir: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !cx.global::<Store>().screenplays() {
            return;
        }
        let text = editor_core::fountain::choose_format("", true);
        self.create_with(dir, "Untitled Screenplay", &text, window, cx);
        if let Some(screen) = &self.writing {
            let editor = screen.read(cx).editor().clone();
            editor.update(cx, |editor, cx| editor.caret_to_end(cx));
        }
    }

    /// Makes the open, still blank writing a screenplay or prose: its file
    /// is written again and opened afresh.
    fn pick_format(&mut self, screenplay: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(screen), Some(name)) = (&self.writing, self.open_name.clone()) else {
            return;
        };
        let text = screen.read(cx).editor().read(cx).file_text();
        let text = editor_core::fountain::choose_format(&text, screenplay);
        let Some(path) = self.library.find(&name).map(|writing| writing.path.clone()) else {
            return;
        };
        if let Err(error) = memoire_core::fs::write_atomic(&path, &text) {
            toast::show(
                Toast::error("Couldn't change the format").description(error.to_string()),
                cx,
            );
            return;
        }
        cx.update_global::<crate::versions::Versions, _>(|versions, _| {
            versions.record(&name, &text)
        });
        self.show_writing(path, name, text, window, cx);
        if let Some(screen) = self.writing.as_ref().filter(|_| screenplay) {
            let editor = screen.read(cx).editor().clone();
            editor.update(cx, |editor, cx| editor.caret_to_end(cx));
        }
    }

    fn create_with(
        &mut self,
        dir: &str,
        title: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.content_dir.clone() else {
            return;
        };
        if !self.leave_pages(cx) || self.leave_writing(cx).is_err() {
            return;
        }
        let Some((path, name)) = self.write_new(&root, dir, title, text, cx) else {
            return;
        };
        self.reload_library(cx);
        self.show_writing(path, name, text.to_string(), window, cx);
    }

    /// Writes `text` as a new writing called `title` in `dir`, numbered if
    /// the name is taken: its path and name, or nothing (said in a toast).
    fn write_new(
        &self,
        root: &Path,
        dir: &str,
        title: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Option<(PathBuf, String)> {
        let name_for = |base: &str| {
            if dir.is_empty() {
                format!("{base}.md")
            } else {
                format!("{dir}/{base}.md")
            }
        };
        let taken = |name: &str| {
            self.library
                .writings
                .iter()
                .any(|w| w.name.eq_ignore_ascii_case(name))
                || memoire_core::disk::exists(root.join(name))
        };
        let mut name = name_for(title);
        let mut n = 1;
        while taken(&name) {
            n += 1;
            name = name_for(&format!("{title} {n}"));
        }
        let path = root.join(&name);
        let made = path
            .parent()
            .map_or(Ok(()), memoire_core::disk::create_dir_all)
            .and_then(|_| memoire_core::disk::write_new(&path, text));
        if let Err(error) = made {
            toast::show(
                Toast::error("Couldn't make the writing").description(error.to_string()),
                cx,
            );
            return None;
        }
        // A writing deleted before its history went to the trash with it may
        // have left one under the name, and reads prefer it to the file: the
        // new text becomes its current version.
        cx.update_global::<Versions, _>(|versions, _| {
            if versions.current(&name).is_some() {
                versions.record(&name, text);
            }
        });
        Some((path, name))
    }

    /// A copy of a writing beside it, called "… copy": its name.
    pub fn duplicate(&mut self, name: &str, cx: &mut Context<Self>) -> Option<String> {
        let root = self.content_dir.clone()?;
        let writing = self.library.find(name)?;
        let (path, title) = (writing.path.clone(), writing.title());
        let text = match read_writing(name, &path, cx) {
            Ok(text) => text,
            Err(error) => {
                toast::show(
                    Toast::error("Couldn't copy that writing").description(error.to_string()),
                    cx,
                );
                return None;
            }
        };
        let dir = name.rsplit_once('/').map_or("", |(dir, _)| dir);
        let (_, copy) = self.write_new(&root, dir, &format!("{title} copy"), &text, cx)?;
        self.reload_library(cx);
        Some(copy)
    }

    /// Sets a writing's status in its front matter, as the scene panel does;
    /// "" clears it.
    pub fn set_status(&mut self, name: &str, status: &str, cx: &mut Context<Self>) {
        match self.write_meta(name, "status", status, cx) {
            Ok(true) => self.reload_library(cx),
            Ok(false) => {}
            Err(error) => toast::show(
                Toast::error("Couldn't set the status").description(error.to_string()),
                cx,
            ),
        }
    }

    /// `reorderWithin`: puts `moved` before or after `target` among the
    /// writings in `dir`, and numbers them all afresh in tens, so the order
    /// travels with each file in its front matter.
    pub fn reorder(
        &mut self,
        dir: &str,
        moved: &str,
        target: &str,
        before: bool,
        cx: &mut Context<Self>,
    ) {
        let current: Vec<String> = self
            .library
            .children(dir)
            .1
            .iter()
            .map(|w| w.name.clone())
            .collect();
        let Some(order) = reordered(&current, moved, target, before) else {
            return;
        };
        let mut changed = false;
        for (i, name) in order.iter().enumerate() {
            match self.write_meta(name, "order", &order_key((i + 1) * ORDER_STEP), cx) {
                Ok(wrote) => changed |= wrote,
                Err(error) => {
                    toast::show(
                        Toast::error("Couldn't change the order").description(error.to_string()),
                        cx,
                    );
                    break;
                }
            }
        }
        if changed {
            self.reload_library(cx);
        }
    }

    /// Sets one key of a writing's front matter, leaving its text alone, and
    /// records the version as a save does: whether anything changed.
    fn write_meta(
        &mut self,
        name: &str,
        key: &str,
        value: &str,
        cx: &mut Context<Self>,
    ) -> std::io::Result<bool> {
        // Open, the editor owns its text and saves it.
        if self.open_name.as_deref() == Some(name)
            && let Some(screen) = &self.writing
        {
            let editor = screen.read(cx).editor().clone();
            let changed = editor.read(cx).meta().get(key) != value.trim();
            editor.update(cx, |editor, cx| editor.set_meta(key, value, cx));
            return Ok(changed);
        }
        let Some(path) = self.library.find(name).map(|w| w.path.clone()) else {
            return Ok(false);
        };
        let text = read_writing(name, &path, cx)?;
        let (front, body) = editor_core::markdown::split_frontmatter(&text);
        let mut front = crate::scene::FrontMatter::parse(front.as_ref().map(|f| f.raw.as_str()));
        if front.meta.get(key) == value.trim() {
            return Ok(false);
        }
        front.meta.set(key, value);
        let text = format!("{}{body}", front.to_text());
        memoire_core::fs::write_atomic(&path, &text)?;
        cx.update_global::<Versions, _>(|versions, _| versions.record(name, &text));
        Ok(true)
    }

    // ----- binders and folders -------------------------------------------

    /// Makes a folder called "New folder" (numbered if taken) in `dir`, or a
    /// binder at the top when `dir` is none: its path.
    pub fn new_folder(&mut self, dir: Option<&str>, cx: &mut Context<Self>) -> Option<String> {
        let root = self.content_dir.clone()?;
        let base = if dir.is_some() {
            "New folder"
        } else {
            "New binder"
        };
        let path_for = |name: &str| match dir {
            Some(dir) => format!("{dir}/{name}"),
            None => name.to_string(),
        };
        let mut path = path_for(base);
        let mut n = 1;
        while memoire_core::disk::exists(root.join(&path)) {
            n += 1;
            path = path_for(&format!("{base} {n}"));
        }
        if let Err(error) = memoire_core::fs::create_folder(&root, &path) {
            toast::show(
                Toast::error("Couldn't make the folder").description(error.to_string()),
                cx,
            );
            return None;
        }
        self.reload_library(cx);
        Some(path)
    }

    /// Moves a writing into the folder `dir`, its versions with it.
    pub fn move_writing(&mut self, name: &str, dir: &str, cx: &mut Context<Self>) {
        self.relocate(name, &moved_into(name, dir), false, cx);
    }

    /// Moves a folder (or a binder) into `dir`, or to the top level as a
    /// binder; everything inside keeps its versions.
    pub fn move_folder(&mut self, path: &str, dir: &str, cx: &mut Context<Self>) {
        // Never into itself.
        if dir == path || dir.starts_with(&format!("{path}/")) {
            return;
        }
        let target = moved_into(path, dir);
        let showing = self.home.read(cx).dir().map(str::to_string);
        if self.relocate(path, &target, true, cx) {
            // Showing it or something in it, follow it.
            if let Some(rest) = showing
                .as_deref()
                .and_then(|d| d.strip_prefix(path))
                .filter(|rest| rest.is_empty() || rest.starts_with('/'))
            {
                let dir = format!("{target}{rest}");
                self.home.update(cx, |home, cx| home.show(Some(dir), cx));
            }
        }
    }

    /// Gives a writing a new title, in the folder it's in.
    pub fn rename_writing(&mut self, name: &str, title: &str, cx: &mut Context<Self>) {
        if !valid_name(title) {
            return;
        }
        let target = match name.rsplit_once('/') {
            Some((dir, _)) => format!("{dir}/{title}.md"),
            None => format!("{title}.md"),
        };
        self.relocate(name, &target, false, cx);
    }

    /// Gives a binder or a folder a new name; everything inside keeps its
    /// versions.
    pub fn rename_folder(&mut self, path: &str, name: &str, cx: &mut Context<Self>) {
        if !valid_name(name) {
            return;
        }
        let target = match path.rsplit_once('/') {
            Some((dir, _)) => format!("{dir}/{name}"),
            None => name.to_string(),
        };
        let renamed = self.relocate(path, &target, true, cx);
        // Showing it, follow it to its new name.
        if renamed && self.home.read(cx).dir() == Some(path) {
            self.home.update(cx, |home, cx| home.show(Some(target), cx));
        }
    }

    /// Moves `from` to `to` (a writing, or a folder with `folder`), keeping
    /// version history keyed to the new path: whether it moved.
    fn relocate(&mut self, from: &str, to: &str, folder: bool, cx: &mut Context<Self>) -> bool {
        let Some(root) = self.content_dir.clone() else {
            return false;
        };
        if from == to {
            return false;
        }
        if let Err(error) = memoire_core::codex::ensure_not_reserved(to, !folder) {
            toast::show(
                Toast::error("Couldn't use that name").description(error.to_string()),
                cx,
            );
            return false;
        }
        let moved = if folder {
            if memoire_core::disk::exists(root.join(to)) && !from.eq_ignore_ascii_case(to) {
                Err(format!(
                    "There's already one called “{}”.",
                    to.rsplit('/').next().unwrap_or(to)
                ))
            } else {
                memoire_core::fs::rename_binder(&root, from, to).map_err(|e| e.to_string())
            }
        } else {
            memoire_core::fs::move_file(&root, from, to)
                .map(|_| ())
                .map_err(|e| e.to_string())
        };
        if let Err(error) = moved {
            let what =
                if from.rsplit_once('/').map(|(d, _)| d) == to.rsplit_once('/').map(|(d, _)| d) {
                    "Couldn't rename that"
                } else {
                    "Couldn't move that"
                };
            toast::show(Toast::error(what).description(error), cx);
            return false;
        }
        cx.update_global::<Versions, _>(|versions, _| {
            versions.update(|history| {
                if folder {
                    history.rename_prefix(from, to)
                } else {
                    history.rename_entry(from, to)
                }
            })
        });
        relink_images(&root, from, to, folder, cx);
        // Its favourites and folds in the sidebar follow it.
        self.sidebar.follow(from, to, folder);
        self.save_sidebar(cx);
        // The writing to come back to follows it.
        let last = cx.global::<Store>().get("lastWriting").map(str::to_string);
        if let Some(last) = last {
            let followed = if folder {
                last.strip_prefix(from)
                    .filter(|rest| rest.starts_with('/'))
                    .map(|rest| format!("{to}{rest}"))
            } else {
                (last == from).then(|| to.to_string())
            };
            if let Some(name) = followed {
                cx.update_global::<Store, _>(|store, _| store.set("lastWriting", &name));
            }
        }
        self.reload_library(cx);
        true
    }

    /// Shows a writing or folder in the system's file manager.
    pub fn reveal(&self, path: &str, cx: &mut Context<Self>) {
        if let Some(root) = &self.content_dir {
            cx.reveal_path(&root.join(path));
        }
    }

    // ----- export ---------------------------------------------------------

    /// Export, over whatever is showing: the open writing and the folders
    /// above it, or from home the binder showing. The open writing is saved
    /// first, so what's exported is what's on screen.
    pub fn open_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.content_dir.clone() else {
            return;
        };
        if let Some(screen) = &self.writing {
            let editor = screen.read(cx).editor().clone();
            if !editor.update(cx, |editor, cx| editor.save_if_dirty(cx)) {
                return;
            }
        }
        let writing = self.open_name.clone();
        let dir = self.current_dir(cx);
        let library = self.library.clone();
        let dialog =
            cx.new(|cx| ExportDialog::new(root, writing.as_deref(), &dir, library, window, cx));
        let subscription = cx.subscribe_in(&dialog, window, |shell, _, event, window, cx| {
            let ExportEvent::Close = event;
            shell.close_export(window, cx);
        });
        dialog.focus_handle(cx).focus(window, cx);
        self.export = Some((dialog, subscription));
        cx.notify();
    }

    fn close_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.export.take().is_some() {
            // Its book settings may leave out other writings now.
            self.reload_library(cx);
            self.focus(window, cx);
            cx.notify();
        }
    }

    // ----- import ---------------------------------------------------------

    /// The folder new things go in: the open writing's, or home's.
    fn current_dir(&self, cx: &App) -> String {
        match &self.open_name {
            Some(name) => name.rsplit_once('/').map_or("", |(dir, _)| dir).to_string(),
            None => self.home.read(cx).dir().unwrap_or_default().to_string(),
        }
    }

    /// Import, over whatever is showing, with `sources` already listed (from
    /// a drop, or "Open with"). Open already, they join its list.
    pub fn open_import(
        &mut self,
        sources: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.content_dir.clone() else {
            toast::show(
                Toast::error("Choose where your library lives first")
                    .description("Settings → Library, then import again."),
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
                    shell.show_imported(report, destination, window, cx);
                }
            });
        dialog.focus_handle(cx).focus(window, cx);
        self.import = Some((dialog, subscription));
        cx.notify();
    }

    fn close_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.import.take().is_some() {
            self.focus(window, cx);
            cx.notify();
        }
    }

    /// Files from "Open with" or the command line: one already in the
    /// library opens as itself; anything else goes to import.
    pub fn open_paths(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        // Launch paths are canonical; the library's root may not be.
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

    /// One writing opens; more show in the folder they went into.
    fn show_imported(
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

    /// ⌘? / Ctrl+?: the keyboard shortcuts, over whatever is showing.
    fn open_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn close_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shortcuts.take().is_some() {
            self.focus(window, cx);
            cx.notify();
        }
    }

    // ----- pages ----------------------------------------------------------

    /// Puts away settings, the trash and the codex, saving the codex's open
    /// sheet first: whether they're gone. A sheet that can't be saved keeps
    /// the codex showing.
    fn leave_pages(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some((codex, _)) = &self.codex
            && !codex.update(cx, |codex, cx| codex.save(cx))
        {
            return false;
        }
        self.settings = None;
        self.trash = None;
        self.codex = None;
        self.home_sheet = false;
        true
    }

    /// The codex of the binder home is showing, or the shared one.
    pub fn open_codex(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.content_dir.clone() else {
            return;
        };
        if self.codex.is_some() {
            return;
        }
        let binder = match &self.open_name {
            Some(name) => name.split_once('/').map(|(b, _)| b.to_string()),
            None => self.home.read(cx).binder().map(str::to_string),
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
        let library = self.library.clone();
        let screen = cx.new(|cx| CodexScreen::new(root, library, binder, window, cx));
        let subscription =
            cx.subscribe_in(&screen, window, |shell, _, event, window, cx| match event {
                CodexEvent::Close => {
                    let dir = shell.home.read(cx).dir().map(str::to_string);
                    shell.go_home(dir, window, cx);
                }
                CodexEvent::Open(name) => {
                    if let Some(writing) = shell.library.find(name) {
                        let path = writing.path.clone();
                        shell.open(path, name.clone(), window, cx);
                    }
                }
            });
        screen.focus_handle(cx).focus(window, cx);
        self.codex = Some((screen, subscription));
        cx.notify();
    }

    // ----- trash ----------------------------------------------------------

    /// Recently deleted, in place of whatever was showing, the open writing
    /// saved and closed first.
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
                TrashEvent::Restored => shell.reload_library(cx),
                // Back to the binder or folder home was showing.
                TrashEvent::Close => {
                    let dir = shell.home.read(cx).dir().map(str::to_string);
                    shell.go_home(dir, window, cx);
                }
            });
        screen.focus_handle(cx).focus(window, cx);
        self.trash = Some((screen, subscription));
        cx.notify();
    }

    /// Moves the open writing to the trash and goes to its folder.
    fn trash_writing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.open_name.clone() else {
            return;
        };
        if self.leave_writing(cx).is_err() {
            return;
        }
        let folder = name.rsplit_once('/').map(|(dir, _)| dir.to_string());
        self.go_home(folder, window, cx);
        self.trash_item(&name, false, cx);
    }

    /// Moves a writing, or a folder with everything in it, to the trash, its
    /// versions with it, and says so with an Undo.
    pub fn trash_item(&mut self, name: &str, folder: bool, cx: &mut Context<Self>) {
        use memoire_core::trash::{RETENTION_DAYS, TrashKind};
        let Some(root) = self.content_dir.clone() else {
            return;
        };
        let kind = if folder {
            TrashKind::Folder
        } else {
            TrashKind::File
        };
        let entry = match memoire_core::trash::send_to_trash(&root, name, kind) {
            Ok(entry) => entry,
            Err(error) => {
                toast::show(
                    Toast::error("Couldn't move that to the trash").description(error.to_string()),
                    cx,
                );
                return;
            }
        };
        // Its versions go with it, and come back if it does.
        cx.update_global::<Versions, _>(|versions, _| {
            versions.update(|history| memoire_core::trash::stash_history(&entry, history))
        });
        self.sidebar.forget(name, folder);
        self.save_sidebar(cx);
        self.reload_library(cx);
        let description = match entry.kind {
            TrashKind::Folder => format!(
                "{} moved to the trash.",
                crate::trash::plural(entry.item_count, "writing")
            ),
            TrashKind::File => format!("In the trash for {RETENTION_DAYS} days."),
        };
        let shell = cx.weak_entity();
        toast::show(
            Toast::success(format!(
                "Deleted “{}”",
                crate::trash::label(&entry.original_path)
            ))
            .description(description)
            .action("Undo", move |_, cx| {
                shell
                    .update(cx, |shell, cx| shell.put_back(&entry, cx))
                    .ok();
            }),
            cx,
        );
    }

    /// Takes something out of the trash again, from its toast's Undo.
    fn put_back(&mut self, entry: &memoire_core::trash::TrashEntry, cx: &mut Context<Self>) {
        let Some(root) = self.content_dir.clone() else {
            return;
        };
        let said = crate::trash::put_back(&root, entry, cx);
        self.reload_library(cx);
        if let Some((screen, _)) = &self.trash {
            screen.update(cx, |screen, cx| screen.reload(cx));
        }
        toast::show(
            match said {
                Ok(said) => Toast::success(said),
                Err(said) => Toast::error(said),
            },
            cx,
        );
    }

    pub fn reload_library(&mut self, cx: &mut Context<Self>) {
        self.library = Rc::new(Library::load(
            self.content_dir.as_deref(),
            self.history_dir.as_deref(),
            &crate::export_dialog::exclude_statuses(cx),
        ));
        let library = self.library.clone();
        self.home
            .update(cx, |home, cx| home.set_library(library.clone(), cx));
        if let Some((codex, _)) = &self.codex {
            codex.update(cx, |codex, cx| codex.set_library(library, cx));
        }
        cx.notify();
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing.is_none()
            && let Some((codex, _)) = &self.codex
        {
            codex.focus_handle(cx).focus(window, cx);
            return;
        }
        match (&self.writing, &self.settings, &self.trash) {
            (Some(screen), _, _) => screen.read(cx).editor().focus_handle(cx).focus(window, cx),
            (None, Some(settings), _) => settings.focus_handle(cx).focus(window, cx),
            (None, None, Some((trash, _))) => trash.focus_handle(cx).focus(window, cx),
            (None, None, None) => self.home.focus_handle(cx).focus(window, cx),
        }
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let c = theme.colors();
        let store = cx.global::<Store>();
        let binder = self.home.read(cx).dir().map(str::to_string);
        // Home always has the library beside it; a writing, when the writer
        // opened it. Both from `DOCK_WIDTH` wide.
        let (place, docked) = match &self.writing {
            Some(_) => (
                Place::Writing(self.open_name.as_deref().unwrap_or_default()),
                library::docked_beside_writing(store, window),
            ),
            None => (
                if self.trash.is_some() {
                    Place::Trash
                } else if self.codex.is_some() {
                    Place::Codex
                } else {
                    Place::Home(binder.as_deref())
                },
                window.viewport_size().width >= px(library::DOCK_WIDTH),
            ),
        };
        if self.writing.is_none() {
            // The open writing titles the window with its name.
            window.set_window_title("Memoire");
        }
        // Focus mode puts every panel away; they come back as they were.
        let history = self
            .history
            .as_ref()
            .filter(|_| !self.focus_mode)
            .map(|(panel, _)| panel.clone());
        // Settings and the codex have their own sidebars in the library's place.
        let codex_showing = self.writing.is_none()
            && self.settings.is_none()
            && self.trash.is_none()
            && self.codex.is_some();
        let docked = docked
            && self.history.is_none()
            && !self.focus_mode
            && self.settings.is_none()
            && !codex_showing;
        #[cfg(feature = "desktop")]
        let sync = crate::sync::sync(cx).map(|sync| sync.read(cx).target());
        #[cfg(not(feature = "desktop"))]
        let sync = None;
        let palette_key = crate::keymap::hint(&OpenPalette, cx).unwrap_or_default();
        let sidebar = docked.then(|| {
            library::sidebar(
                &self.library,
                &theme,
                store,
                place,
                &self.sidebar,
                sync.clone(),
                cx.weak_entity(),
                &palette_key,
            )
        });
        // Too narrow to dock beside a writing, the library opens as a sheet
        // over it instead, as the web app does.
        let sheet = self.library_sheet_open(store, window).then(|| {
            div()
                .id("library-sheet")
                .absolute()
                .inset_0()
                .flex()
                .p(px(12.))
                .bg(crate::ui::mix(gpui::black(), 18.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|shell, _, window, cx| shell.toggle_library(window, cx)),
                )
                .child(
                    library::sidebar(
                        &self.library,
                        &theme,
                        store,
                        place,
                        &self.sidebar,
                        sync,
                        cx.weak_entity(),
                        &palette_key,
                    )
                    .occlude(),
                )
        });
        let screen = match (&self.writing, &self.settings, &self.trash) {
            (Some(screen), _, _) => screen.clone().into_any_element(),
            (None, None, None) if self.codex.is_some() => self
                .codex
                .as_ref()
                .map(|(codex, _)| codex.clone().into_any_element())
                .unwrap_or_else(|| self.home.clone().into_any_element()),
            (None, Some(settings), _) => settings.clone().into_any_element(),
            (None, None, Some((trash, _))) => trash.clone().into_any_element(),
            (None, None, None) => self.home.clone().into_any_element(),
        };

        let palette = self.palette.as_ref().map(|(palette, _)| {
            // A scrim over the window; a click on it closes the menu.
            div()
                .id("scrim")
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_start()
                .pt(window.viewport_size().height * 0.14)
                .bg(crate::ui::mix(gpui::black(), 18.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|shell, _, window, cx| shell.close_palette(window, cx)),
                )
                .child(palette.clone())
        });

        let export = self.export.as_ref().map(|(dialog, _)| {
            scrim("export-scrim")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|shell, _, window, cx| {
                        let dialog = shell.export.as_ref().map(|(d, _)| d.clone());
                        if let Some(dialog) = dialog {
                            dialog.update(cx, |d, cx| d.dismiss(cx));
                        } else {
                            shell.close_export(window, cx);
                        }
                    }),
                )
                .child(dialog.clone())
        });

        let shortcuts = self.shortcuts.as_ref().map(|(sheet, _)| {
            scrim("shortcuts-scrim")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|shell, _, window, cx| shell.close_shortcuts(window, cx)),
                )
                .child(sheet.clone())
        });

        let import = self.import.as_ref().map(|(dialog, _)| {
            let dialog = dialog.clone();
            scrim("import-scrim")
                .on_mouse_down(MouseButton::Left, {
                    let dialog = dialog.clone();
                    move |_, _, cx| dialog.update(cx, |d, cx| d.dismiss(cx))
                })
                .child(dialog)
        });

        // Panels and paper laid on the desk with one gutter.
        div()
            .key_context("Shell")
            .on_action(cx.listener(|shell, _: &OpenPalette, window, cx| {
                if shell.palette.is_some() {
                    shell.close_palette(window, cx);
                } else {
                    shell.open_palette(window, cx);
                }
            }))
            .on_action(cx.listener(|shell, _: &GoHome, window, cx| {
                shell.close_palette(window, cx);
                shell.go_home(None, window, cx);
            }))
            // From a writing, back to the binder or folder it's in.
            .on_action(cx.listener(|shell, _: &GoBack, window, cx| {
                shell.close_palette(window, cx);
                shell.go_back(window, cx);
            }))
            .on_action(
                cx.listener(|shell, _: &ToggleHistory, window, cx| {
                    shell.toggle_history(window, cx)
                }),
            )
            .on_action(
                cx.listener(|shell, _: &ToggleLibrary, window, cx| {
                    shell.toggle_library(window, cx)
                }),
            )
            // The library over home closes before home takes Escape to go
            // up a folder.
            .capture_action(cx.listener(|shell, _: &Escape, window, cx| {
                if shell.writing.is_none() && shell.library_sheet_open(cx.global::<Store>(), window)
                {
                    shell.toggle_library(window, cx);
                    cx.stop_propagation();
                }
            }))
            // Escape that nothing deeper wanted: out of focus mode, or the
            // library sheet closes.
            .on_action(cx.listener(|shell, _: &Escape, window, cx| {
                if shell.focus_mode {
                    shell.set_focus_mode(false, window, cx);
                } else if shell.library_sheet_open(cx.global::<Store>(), window) {
                    shell.toggle_library(window, cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|shell, _: &Export, window, cx| {
                shell.close_palette(window, cx);
                shell.open_export(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &Import, window, cx| {
                shell.open_import(Vec::new(), window, cx)
            }))
            .on_action(|_: &LargerText, _, cx| theme::step_font_size(2., cx))
            .on_action(|_: &SmallerText, _, cx| theme::step_font_size(-2., cx))
            .on_action(|_: &ResetText, _, cx| theme::reset_font_size(cx))
            .on_action(cx.listener(|shell, _: &CloseWriting, window, cx| {
                shell.close_palette(window, cx);
                shell.go_back(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &OpenSettings, window, cx| {
                shell.close_palette(window, cx);
                shell.open_settings(window, cx);
            }))
            .on_action(
                cx.listener(|shell, _: &ShowShortcuts, window, cx| {
                    shell.open_shortcuts(window, cx)
                }),
            )
            .on_action(cx.listener(|shell, _: &PreviousVersion, window, cx| {
                shell.step_version(false, window, cx)
            }))
            .on_action(cx.listener(|shell, _: &NextVersion, window, cx| {
                shell.step_version(true, window, cx)
            }))
            .on_action(cx.listener(|shell, _: &ToggleFocusMode, window, cx| {
                let on = !shell.focus_mode;
                shell.set_focus_mode(on, window, cx);
            }))
            .on_action(
                cx.listener(|shell, _: &ToggleScene, window, cx| shell.toggle_scene(window, cx)),
            )
            .on_action(cx.listener(|shell, _: &NewWriting, window, cx| {
                shell.close_palette(window, cx);
                let target = match &shell.open_name {
                    Some(name) => name.rsplit_once('/').map_or("", |(dir, _)| dir).to_string(),
                    None => shell.home.read(cx).dir().unwrap_or_default().to_string(),
                };
                shell.create(&target, "Untitled", window, cx);
            }))
            .on_action(cx.listener(|shell, _: &NewScreenplay, window, cx| {
                shell.close_palette(window, cx);
                let target = match &shell.open_name {
                    Some(name) => name.rsplit_once('/').map_or("", |(dir, _)| dir).to_string(),
                    None => shell.home.read(cx).dir().unwrap_or_default().to_string(),
                };
                shell.create_screenplay(&target, window, cx);
            }))
            .relative()
            .size_full()
            .flex()
            .gap(px(12.))
            .p(px(12.))
            .bg(c.frame)
            .font_family(theme::system_ui())
            .text_size(px(13.))
            .text_color(c.foreground)
            .children(sidebar)
            .children(history)
            .child(screen)
            .children(
                self.writing
                    .as_ref()
                    .and(self.scene.as_ref())
                    .filter(|_| !self.focus_mode)
                    .map(|(panel, _)| panel.clone()),
            )
            .children(sheet)
            .children(palette)
            .children(export)
            .children(import)
            .children(shortcuts)
            .child(self.toasts.clone())
    }
}

/// A name a writing or folder can take: not empty, no path separators, not
/// hidden.
fn valid_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\']) && !name.starts_with('.')
}

/// Gap between neighbours' order keys, so one insert rarely renumbers.
const ORDER_STEP: usize = 10;

/// `orderKey`: zero-padded, so keys sort as text.
fn order_key(n: usize) -> String {
    format!("{n:04}")
}

/// `names` with `moved` put just before or after `target`; nothing when
/// either isn't there or they're the same.
fn reordered(names: &[String], moved: &str, target: &str, before: bool) -> Option<Vec<String>> {
    if moved == target || !names.iter().any(|n| n == moved) {
        return None;
    }
    let mut order: Vec<String> = names.iter().filter(|n| *n != moved).cloned().collect();
    let at = order.iter().position(|n| n == target)?;
    order.insert(if before { at } else { at + 1 }, moved.to_string());
    Some(order)
}

/// Where `name` lands moved into `dir` ("" is the top level).
fn moved_into(name: &str, dir: &str) -> String {
    let base = name.rsplit('/').next().unwrap_or(name);
    if dir.is_empty() {
        base.to_string()
    } else {
        format!("{dir}/{base}")
    }
}

/// After `from` moved to `to`, points each moved writing's image links at
/// their files again, as a new version, copying pictures from another
/// binder into the one it is in now.
fn relink_images(root: &Path, from: &str, to: &str, folder: bool, cx: &mut App) {
    let moved: Vec<(String, String)> = if folder {
        memoire_core::fs::discover_files(&root.join(to))
            .unwrap_or_default()
            .into_iter()
            .map(|file| {
                let rest = file.name.clone();
                (format!("{from}/{rest}"), format!("{to}/{rest}"))
            })
            .collect()
    } else {
        vec![(from.to_string(), to.to_string())]
    };
    for (old, new) in moved {
        let path = root.join(&new);
        let Ok(text) = read_writing(&new, &path, cx) else {
            continue;
        };
        let Some(fresh) = memoire_core::images::relink(root, &old, &new, (from, to), &text) else {
            continue;
        };
        match memoire_core::fs::write_atomic(&path, &fresh) {
            Ok(()) => cx.update_global::<Versions, _>(|versions, _| versions.record(&new, &fresh)),
            Err(error) => eprintln!("memoire-gpui: can't relink pictures in {new}: {error}"),
        }
    }
}

/// A writing's text as the Tauri app reads it: its current version, else
/// the file.
pub(crate) fn read_writing(name: &str, path: &Path, cx: &mut App) -> std::io::Result<String> {
    let version = cx.update_global::<Versions, _>(|versions, _| versions.current(name));
    version.map_or_else(|| memoire_core::disk::read_to_string(path), Ok)
}

#[cfg(test)]
mod tests {
    use super::{moved_into, order_key, reordered};

    #[test]
    fn reordering_puts_it_beside_the_target() {
        let names: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
        assert_eq!(
            reordered(&names, "d", "b", true).unwrap(),
            ["a", "d", "b", "c"]
        );
        assert_eq!(
            reordered(&names, "a", "c", false).unwrap(),
            ["b", "c", "a", "d"]
        );
        assert_eq!(reordered(&names, "b", "b", true), None);
        assert_eq!(reordered(&names, "x", "b", true), None);
        assert_eq!(order_key(30), "0030");
    }

    #[test]
    fn moving_keeps_the_name_and_changes_the_folder() {
        assert_eq!(
            moved_into("Novel/Part 1/Arrival.md", "Personal"),
            "Personal/Arrival.md"
        );
        assert_eq!(moved_into("Novel/Part 1", ""), "Part 1");
        assert_eq!(
            moved_into("Arrival.md", "Novel/Part 2"),
            "Novel/Part 2/Arrival.md"
        );
    }
}

/// The dimmed layer a dialog sits on, centred; the caller adds what a press
/// on it does.
fn scrim(id: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .flex()
        .justify_center()
        .items_center()
        .p(px(24.))
        .bg(crate::ui::mix(gpui::black(), 18.))
}
