//! The window: the desk (`bg-frame`), the library panel on it, and the one
//! screen showing beside it, home or a writing. Moving between them goes
//! through here, so an open writing is always saved before it is left.

use gpui::{
    AppContext, BorrowAppContext, Context, Entity, Focusable, IntoElement, ParentElement, Render,
    Styled, Window, div, px,
};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::editor::{EditorView, OpenWriting};
use crate::home::HomeScreen;
use crate::library::{self, Library, Place};
use crate::store::Store;
use crate::theme;
use crate::writing::{self, WritingScreen};

pub struct Shell {
    /// The library's root folder.
    content_dir: Option<PathBuf>,
    library: Rc<Library>,
    home: Entity<HomeScreen>,
    /// The open writing; home shows when there is none.
    writing: Option<Entity<WritingScreen>>,
}

impl Shell {
    pub fn new(content_dir: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let library = Rc::new(Library::load(content_dir.as_deref()));
        let shell = cx.weak_entity();
        let home = cx.new(|cx| HomeScreen::new(library.clone(), shell, cx));
        Self {
            content_dir,
            library,
            home,
            writing: None,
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
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => {
                eprintln!("memoire-gpui: can't read {}: {error}", path.display());
                return;
            }
        };
        self.leave_writing(cx);
        let byline = writing::byline(&path, self.content_dir.as_deref());
        let document = editor_core::parse(name.as_str(), &text);
        let editor = cx.new(|cx| {
            let mut editor = EditorView::new(document, Some(path), cx);
            editor.set_byline(byline);
            editor
        });
        editor.focus_handle(cx).focus(window, cx);
        // A link to another writing opens it here.
        cx.subscribe_in(
            &editor,
            window,
            |shell, _, OpenWriting(name), window, cx| match shell.library.find(name) {
                Some(writing) => {
                    let path = writing.path.clone();
                    shell.open(path, name.clone(), window, cx);
                }
                None => eprintln!("memoire-gpui: no writing called {name}"),
            },
        )
        .detach();
        let screen = cx.new(|cx| WritingScreen::new(editor, cx));
        // The toolbar's library button changes what the shell draws.
        cx.observe(&screen, |_, _, cx| cx.notify()).detach();
        self.writing = Some(screen);
        cx.update_global::<Store, _>(|store, _| store.set("lastWriting", name));
        cx.notify();
    }

    /// Goes home, to every writing or one binder's.
    pub fn go_home(&mut self, binder: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.leave_writing(cx) {
            // Its save moved it to the top of the recent writings.
            self.library = Rc::new(Library::load(self.content_dir.as_deref()));
            let library = self.library.clone();
            self.home
                .update(cx, |home, cx| home.set_library(library, cx));
        }
        self.home.update(cx, |home, cx| home.show(binder, cx));
        self.home.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// Closes the open writing, saving it first. Whether one was open.
    pub fn leave_writing(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(screen) = self.writing.take() else {
            return false;
        };
        let editor = screen.read(cx).editor().clone();
        editor.update(cx, |editor, cx| editor.save_if_dirty(cx));
        true
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.writing {
            Some(screen) => screen.read(cx).editor().focus_handle(cx).focus(window, cx),
            None => self.home.focus_handle(cx).focus(window, cx),
        }
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let c = theme.colors();
        let store = cx.global::<Store>();
        let binder = self.home.read(cx).binder().map(str::to_string);
        // Home always has the library beside it; a writing, when the writer
        // opened it. Both from 1024px wide.
        let (place, docked) = match &self.writing {
            Some(_) => (
                Place::Writing,
                library::docked_beside_writing(store, window),
            ),
            None => (
                Place::Home(binder.as_deref()),
                window.viewport_size().width >= px(1024.),
            ),
        };
        let sidebar =
            docked.then(|| library::sidebar(&self.library, &theme, store, place, cx.weak_entity()));
        let screen = match &self.writing {
            Some(screen) => screen.clone().into_any_element(),
            None => self.home.clone().into_any_element(),
        };

        // Panels and paper laid on the desk with one gutter.
        div()
            .size_full()
            .flex()
            .gap(px(12.))
            .p(px(12.))
            .bg(c.frame)
            .font_family(theme::system_ui())
            .text_size(px(13.))
            .text_color(c.foreground)
            .children(sidebar)
            .child(screen)
    }
}
