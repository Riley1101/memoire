//! The window: the desk, the library panel on it, and the one
//! screen showing beside it, home or a writing. Moving between them goes
//! through here, so an open writing is always saved before it is left.
//!
//! When the focused field goes away with its panel, focus returns to the
//! screen: with nothing focused, no button or shortcut would reach the shell.

use gpui::{
    App, AppContext, BorrowAppContext, Context, Entity, Focusable, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Render, Styled, Subscription, Window, div, px,
};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::codex::{CodexEvent, CodexScreen};
use crate::editor::{CaretPlace, EditorView, OpenCodexEntry, OpenWriting, PickFormat, Saved};
use crate::export_dialog::{ExportDialog, ExportEvent};
use crate::history::{HistoryEvent, HistoryPanel};
use crate::home::HomeScreen;
use crate::import_dialog::{ImportDialog, ImportEvent};
use crate::library::{self, Library, Place};
use crate::palette::{Choice, Mode, Palette, PaletteEvent};
use crate::scene_panel::{SceneEvent, ScenePanel};
use crate::settings::SettingsScreen;
use crate::shortcuts::Shortcuts;
use crate::store::{Store, key};
use crate::theme;
use crate::toast::{self, Toast};
use crate::trash::{TrashEvent, TrashScreen};
use crate::versions::Versions;
use crate::writing::{self, WritingScreen};

#[cfg(feature = "desktop")]
mod assistant;
mod book;
mod files;
mod overlays;
mod render;
mod side;
mod sidebar;
#[cfg(test)]
mod version_tests;

pub use crate::actions::*;

const PANEL_GAP: f32 = 12.;
const MIN_EDITOR_WIDTH: f32 = 480.;

pub struct Shell {
    content_dir: Option<PathBuf>,
    history_dir: Option<PathBuf>,
    library: Rc<Library>,
    home: Entity<HomeScreen>,
    writing: Option<Entity<WritingScreen>>,
    open_name: Option<String>,
    book: Option<(Entity<crate::book::BookView>, Subscription)>,
    palette: Option<(Entity<Palette>, Subscription)>,
    history: Option<(Entity<HistoryPanel>, Subscription)>,
    scene: Option<(Entity<ScenePanel>, Subscription)>,
    #[cfg(feature = "desktop")]
    assistant: Option<(Entity<crate::assistant_panel::AssistantPanel>, Subscription)>,
    assistant_open: bool,
    side: side::Side,
    page: Option<Page>,
    export: Option<(Entity<ExportDialog>, Subscription)>,
    import: Option<(Entity<ImportDialog>, Subscription)>,
    shortcuts: Option<(Entity<Shortcuts>, Subscription)>,
    toasts: Entity<crate::toast::Toasts>,
    home_sheet: bool,
    sidebar: library::SidebarUi,
    sidebar_rename: Option<Subscription>,
    focus_mode: bool,
    entered_fullscreen: bool,
}

enum Page {
    Settings(Entity<SettingsScreen>),
    Trash {
        screen: Entity<TrashScreen>,
        _events: Subscription,
    },
    Codex {
        screen: Entity<CodexScreen>,
        came_from: Option<(String, CaretPlace)>,
        in_book: bool,
        _events: Subscription,
    },
}

pub struct SaveFailed;

impl Shell {
    pub fn new(
        content_dir: Option<PathBuf>,
        history_dir: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_focus_lost(window, |shell, window, cx| shell.focus(window, cx))
            .detach();
        let library = Rc::new(Library::load(
            content_dir.as_deref(),
            history_dir.as_deref(),
            &crate::export_dialog::exclude_statuses(cx),
        ));
        let shell = cx.weak_entity();
        let home = cx.new(|cx| HomeScreen::new(library.clone(), shell, cx));
        let toasts = crate::toast::init(cx);
        #[cfg(feature = "desktop")]
        {
            let sync = crate::sync::init(cx);
            crate::local_ai::init(cx);
            cx.observe(&sync, |_, _, cx| cx.notify()).detach();
            for ai in crate::local_ai::all(cx) {
                cx.observe(&ai, |_, _, cx| cx.notify()).detach();
            }
        }
        Self {
            content_dir,
            history_dir,
            library,
            home,
            writing: None,
            open_name: None,
            book: None,
            palette: None,
            history: None,
            scene: None,
            #[cfg(feature = "desktop")]
            assistant: None,
            assistant_open: false,
            side: side::Side::default(),
            page: None,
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

    pub fn name_of(&self, path: &Path) -> String {
        self.content_dir
            .as_deref()
            .and_then(|root| path.strip_prefix(root).ok())
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned()
    }

    pub fn open(
        &mut self,
        path: PathBuf,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(book) = self.book_view().cloned()
            && book.read(cx).has(&name)
        {
            book.update(cx, |book, cx| {
                book.return_to(&name, None, false, window, cx);
            });
            return;
        }
        if self.open_name.as_deref() == Some(name.as_str()) {
            self.focus(window, cx);
            return;
        }
        let text = match read_writing(&name, &path, cx) {
            Ok(text) => text,
            Err(error) => {
                toast::error("Couldn't open that writing", error, cx);
                return;
            }
        };
        if !self.leave_pages(cx) || self.leave_writing(cx).is_err() {
            return;
        }
        self.show_writing(path, name, text, window, cx);
    }

    fn open_named(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(path) = self.library.find(name).map(|w| w.path.clone()) else {
            return false;
        };
        self.open(path, name.to_string(), window, cx);
        true
    }

    fn step_writing(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.open_name.clone() else {
            return;
        };
        let Some(binder) = memoire_core::name::binder(&name) else {
            return;
        };
        let outline = self.library.outline(binder);
        if let Some(to) = crate::manuscript::neighbour(&outline, &name, forward) {
            self.open_named(to, window, cx);
        }
    }

    fn sync_binder(&self, cx: &mut Context<Self>) {
        let (Some(screen), Some(name)) = (&self.writing, &self.open_name) else {
            return;
        };
        let outline = memoire_core::name::binder(name)
            .map(|binder| self.library.outline(binder).to_vec())
            .unwrap_or_default();
        screen.update(cx, |screen, cx| screen.set_binder(outline, cx));
    }

    fn show_writing(
        &mut self,
        path: PathBuf,
        name: String,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = self.make_editor(path, &name, &text, None, window, cx);
        let book = self.book_view().cloned();
        match book.filter(|book| book.read(cx).has(&name)) {
            Some(book) => book.update(cx, |book, cx| {
                book.replace(&name, editor.clone(), window, cx);
            }),
            None => {
                self.book = None;
                editor.focus_handle(cx).focus(window, cx);
            }
        }
        self.present(editor, name, window, cx);
    }

    fn make_editor(
        &self,
        path: PathBuf,
        name: &str,
        text: &str,
        like: Option<&Entity<EditorView>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<EditorView> {
        let byline = writing::byline(&path, self.content_dir.as_deref());
        let document = editor_core::parse(name, text);
        let codex = self
            .content_dir
            .as_deref()
            .filter(|_| like.is_none())
            .and_then(|root| {
                let binder = memoire_core::name::binder(name);
                memoire_core::codex::list_entities(root, binder).ok()
            });
        let editor = cx.new(|cx| {
            let mut editor = EditorView::new(document, Some(path), cx);
            editor.set_byline(byline);
            editor.set_library_name(name.to_string());
            if let Some(codex) = codex {
                editor.set_codex(codex, cx);
            }
            if let Some(like) = like {
                like.clone()
                    .update(cx, |like, cx| editor.share_codex(like, cx));
            }
            editor
        });
        cx.subscribe(&editor, |shell, _, _: &Saved, cx| shell.refresh_history(cx))
            .detach();
        cx.subscribe_in(
            &editor,
            window,
            |shell, editor, PickFormat(screenplay), window, cx| {
                shell.pick_format(editor, *screenplay, window, cx);
            },
        )
        .detach();
        cx.subscribe_in(
            &editor,
            window,
            |shell, _, OpenWriting(name), window, cx| {
                if !shell.open_named(name, window, cx) {
                    toast::error(
                        "That link goes nowhere",
                        format!("There's no writing called “{name}”."),
                        cx,
                    );
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &editor,
            window,
            |shell, _, OpenCodexEntry(path), window, cx| {
                shell.show_beside_writing(path, window, cx);
            },
        )
        .detach();
        editor
    }

    fn present(
        &mut self,
        editor: Entity<EditorView>,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(feature = "desktop")]
        let notes = Self::notes_for(&name, &editor, window, cx);
        let screen = cx.new(|cx| WritingScreen::new(editor, cx));
        #[cfg(feature = "desktop")]
        screen.update(cx, |screen, _| screen.set_notes(notes));
        if let Some(book) = self.book_view().cloned() {
            screen.update(cx, |screen, cx| screen.set_book(book, cx));
        } else if let Some((binder, _)) = name.split_once('/') {
            let others = self
                .library
                .inside(binder)
                .filter(|w| w.name != name)
                .map(|w| w.words)
                .sum();
            screen.update(cx, |screen, _| screen.set_binder_words(others));
        }
        cx.observe(&screen, |_, _, cx| cx.notify()).detach();
        let focus_mode = self.focus_mode;
        screen.update(cx, |screen, cx| screen.set_focus_mode(focus_mode, cx));
        self.writing = Some(screen);
        self.page = None;
        self.open_name = Some(name.clone());
        self.scene = None;
        let store = cx.global::<Store>();
        let docks = !self.side_floats(store, window);
        let outline = store.flag(key::OUTLINE_OPEN);
        self.assistant_open &= docks;
        #[cfg(feature = "desktop")]
        self.assistant_follows(cx);
        if outline && docks && !self.assistant_open {
            self.open_scene(window, cx);
        }
        if self.book.is_none() {
            cx.update_global::<Store, _>(|store, _| store.set(key::LAST_WRITING, name));
        }
        self.refresh_history(cx);
        self.sync_toolbar(cx);
        self.sync_binder(cx);
        cx.notify();
    }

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

    fn save_synopsis(&self, cx: &mut Context<Self>) {
        if let Some((panel, _)) = &self.scene {
            panel.update(cx, ScenePanel::save_synopsis);
        }
    }

    fn show_beside_writing(&mut self, entry: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_focus_mode(false, window, cx);
        if self.scene.is_none() {
            self.toggle_scene(window, cx);
        }
        if let Some((panel, _)) = &self.scene {
            panel.update(cx, |panel, cx| panel.open_entry(entry.to_string(), cx));
        }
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
            cx.subscribe_in(&panel, window, |shell, _, event, window, cx| match event {
                SceneEvent::OpenWriting(name) => {
                    shell.open_named(name, window, cx);
                }
                SceneEvent::OpenEntry(path) => shell.open_codex_entry(path, window, cx),
                SceneEvent::Jumped => {
                    if shell.side_sheet_open(cx.global::<Store>(), window) {
                        shell.toggle_scene(window, cx);
                    }
                }
            });
        self.scene = Some((panel, subscription));
    }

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
        self.refresh_history(cx);
        self.sync_toolbar(cx);
        cx.notify();
    }

    fn toggle_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing.is_none() {
            if self.home_sheet || self.library_fits_over_home(window) {
                self.home_sheet = !self.home_sheet;
                cx.notify();
            }
            return;
        }
        let open = library::library_open(cx.global::<Store>(), window) && self.history.is_none();
        if self.leave_focus_mode(open, window, cx) {
            return;
        }
        cx.update_global::<Store, _>(|store, _| store.set_flag(key::LIBRARY_OPEN, !open));
        if !open {
            self.history = None;
        }
        self.sync_toolbar(cx);
        cx.notify();
    }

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

    fn library_fits_over_home(&self, window: &Window) -> bool {
        self.writing.is_none()
            && !matches!(self.page, Some(Page::Settings(_) | Page::Codex { .. }))
            && window.viewport_size().width < px(library::DOCK_WIDTH)
    }

    fn library_sheet_open(&self, store: &Store, window: &Window) -> bool {
        if self.writing.is_none() {
            return self.home_sheet && self.library_fits_over_home(window);
        }
        self.writing.is_some()
            && !self.focus_mode
            && self.history.is_none()
            && library::library_open(store, window)
            && !library::docked_beside_writing(store, window)
    }

    fn refresh_history(&mut self, cx: &mut Context<Self>) {
        let (Some((panel, _)), Some(name)) = (&self.history, &self.open_name) else {
            return;
        };
        let summary = cx.update_global::<Versions, _>(|versions, _| versions.summary(name));
        let title = memoire_core::name::title(name).to_string();
        panel.update(cx, |panel, cx| {
            *panel = HistoryPanel::new(title, summary);
            cx.notify();
        });
    }

    fn restore(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.show_version(|versions, name| versions.goto(name, id), window, cx);
    }

    fn step_version(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(screen), Some(name)) = (&self.writing, self.open_name.clone()) else {
            return;
        };
        let editor = screen.read(cx).editor().clone();
        if !editor.update(cx, super::editor::EditorView::save_if_dirty) {
            return;
        }
        let summary = cx.update_global::<Versions, _>(|versions, _| versions.summary(&name));
        let node = summary.and_then(|s| s.current.map(|current| s.nodes[current.0].clone()));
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
        let (history, scene) = (self.history.is_some(), self.scene.is_some());
        if !self.save_writing(cx) {
            return;
        }
        let book = self.book.take();
        let left = self.leave_writing(cx);
        self.book = book;
        if left.is_err() {
            return;
        }
        let on_disk = memoire_core::disk::read_to_string(&path).ok();
        let text = cx.update_global::<Versions, _>(|versions, _| {
            if let Some(on_disk) = &on_disk {
                versions.catch_up(&name, on_disk);
            }
            pick(versions, &name).or_else(|| versions.current(&name))
        });
        let Some(text) = text else { return };
        if on_disk.as_ref() != Some(&text)
            && let Err(error) = memoire_core::disk::write_atomic(&path, &text)
        {
            toast::error("Couldn't save that version to the file", error, cx);
        }
        self.show_writing(path, name, text, window, cx);
        if scene && self.scene.is_none() {
            self.open_scene(window, cx);
        }
        if history && self.history.is_none() {
            self.toggle_history(window, cx);
        }
        self.sync_toolbar(cx);
    }

    fn sync_toolbar(&self, cx: &mut Context<Self>) {
        let history = self.history.is_some();
        let side = self.scene.is_some() || self.assistant_open;
        if let Some(screen) = &self.writing {
            screen.update(cx, |screen, cx| {
                screen.set_panels_open(history, side, self.assistant_open, cx);
            });
        }
    }

    pub fn go_home(&mut self, binder: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.set_focus_mode(false, window, cx);
        match self.leave_writing(cx) {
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

    pub fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.page, Some(Page::Codex { .. })) {
            self.leave_codex(window, cx);
            return;
        }
        if let Some(binder) = self.book_binder(cx) {
            self.go_home(Some(binder), window, cx);
            return;
        }
        let Some(name) = self.open_name.clone() else {
            return;
        };
        let folder = memoire_core::name::parent(&name).map(str::to_string);
        self.go_home(folder, window, cx);
    }

    pub fn save_writing(&mut self, cx: &mut Context<Self>) -> bool {
        self.save_synopsis(cx);
        if let Some(book) = self.book_view() {
            return book.update(cx, |book, cx| book.save(cx));
        }
        let Some(screen) = &self.writing else {
            return true;
        };
        let editor = screen.read(cx).editor().clone();
        editor.update(cx, super::editor::EditorView::save_if_dirty)
    }

    pub fn leave_writing(&mut self, cx: &mut Context<Self>) -> Result<bool, SaveFailed> {
        self.save_synopsis(cx);
        if let Some(book) = self.book_view() {
            if !book.update(cx, |book, cx| book.save(cx)) {
                return Err(SaveFailed);
            }
            self.remember_place(cx);
        }
        let Some(screen) = &self.writing else {
            return Ok(false);
        };
        let editor = screen.read(cx).editor().clone();
        if !editor.update(cx, super::editor::EditorView::save_if_dirty) {
            return Err(SaveFailed);
        }
        self.writing = None;
        self.open_name = None;
        self.book = None;
        self.history = None;
        self.scene = None;
        Ok(true)
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = match (&self.writing, &self.page) {
            (Some(screen), _) => screen.focus_handle(cx),
            (None, Some(Page::Settings(settings))) => settings.focus_handle(cx),
            (None, Some(Page::Trash { screen: trash, .. })) => trash.focus_handle(cx),
            (None, Some(Page::Codex { screen: codex, .. })) => codex.focus_handle(cx),
            (None, None) => self.home.focus_handle(cx),
        };
        focus.focus(window, cx);
    }
}

pub(crate) fn read_writing(name: &str, path: &Path, cx: &mut App) -> std::io::Result<String> {
    let on_disk = memoire_core::disk::read_to_string(path);
    cx.update_global::<Versions, _>(|versions, _| {
        let known = versions.current(name);
        match (on_disk, known) {
            (Ok(text), Some(_)) => {
                versions.catch_up(name, &text);
                Ok(text)
            }
            (Err(error), Some(known)) if error.kind() == std::io::ErrorKind::NotFound => Ok(known),
            (read, _) => read,
        }
    })
}
