//! A binder's manuscript (`book.rs`) as the shell sees it: zooming out from one
//! writing to all of them and back, and the scene it is at. The scene on
//! screen there is the open writing for everything else: the toolbar, the side
//! panel, the history. When files move or appear under an open manuscript it is
//! put away and opened again, with the editors that still hold.

use super::files::moved_into;
use super::*;
use crate::book::{BookEvent, BookView, leaves};
use crate::editor::Spot;
use memoire_core::name;
use std::collections::HashMap;

type Editors = HashMap<String, Entity<EditorView>>;

pub(crate) struct LoadedBook {
    binder: String,
    editors: Editors,
}

impl LoadedBook {
    pub(super) fn forget(&mut self, name: &str) {
        self.editors.remove(name);
    }

    pub(super) fn holds(&self, name: &str) -> bool {
        name::binder(name) == Some(self.binder.as_str())
    }
}

impl Shell {
    pub(crate) fn book_view(&self) -> Option<&Entity<BookView>> {
        self.book.as_ref().map(|(book, _)| book)
    }

    #[cfg(test)]
    pub(crate) fn book_binder(&self, cx: &App) -> Option<String> {
        self.book_view()
            .map(|book| book.read(cx).binder().to_string())
    }

    pub(super) fn loaded_book(&self, cx: &App) -> Option<LoadedBook> {
        let book = self.book_view()?.read(cx);
        Some(LoadedBook {
            binder: book.binder().to_string(),
            editors: book.editors(),
        })
    }

    #[cfg(test)]
    pub(crate) fn library(&self) -> &Library {
        &self.library
    }

    #[cfg(test)]
    pub(crate) fn open_name(&self) -> Option<&str> {
        self.open_name.as_deref()
    }

    #[cfg(test)]
    pub(crate) fn open_editor(&self, cx: &App) -> Option<Entity<EditorView>> {
        self.writing
            .as_ref()
            .map(|screen| screen.read(cx).editor().clone())
    }

    pub fn toggle_book(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(book) = self.book_view() {
            let name = book.read(cx).current_name().to_string();
            self.open_alone(&name, window, cx);
            return;
        }
        match (&self.writing, self.open_name.clone()) {
            (Some(screen), Some(open)) => {
                let editor = screen.read(cx).editor().clone();
                if let Some(binder) = name::binder(&open) {
                    self.zoom_out(binder, &open, &editor, window, cx);
                }
            }
            _ => {
                let binder = self.home.read(cx).binder().map(str::to_string);
                if let Some(binder) = binder.filter(|_| self.page.is_none()) {
                    self.open_manuscript(&binder, None, window, cx);
                }
            }
        }
    }

    pub fn open_manuscript(
        &mut self,
        binder: &str,
        at: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_manuscript_with(binder, at, &Editors::new(), window, cx);
    }

    fn open_manuscript_with(
        &mut self,
        binder: &str,
        at: Option<&str>,
        loaded: &Editors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.leave_pages(cx) || self.leave_writing(cx).is_err() {
            return;
        }
        let Some(book) = self.load_book(binder, loaded, window, cx) else {
            toast::show(
                Toast::error("Nothing to read yet")
                    .description(format!("“{binder}” has no writings in it.")),
                cx,
            );
            return;
        };
        let place = match at {
            Some(name) => Some((name.to_string(), None)),
            None => remembered(cx.global::<Store>(), binder),
        };
        let (name, spot) = place
            .filter(|(name, _)| book.read(cx).has(name))
            .unwrap_or_else(|| (book.read(cx).current_name().to_string(), None));
        let first = book
            .read(cx)
            .leaves()
            .next()
            .is_some_and(|leaf| leaf.name == name);
        book.update(cx, |book, cx| {
            book.return_to(&name, spot, false, window, cx);
            if first && spot.is_none() && at.is_none() {
                book.show_top(cx);
            }
        });
        self.show_scene(&book, name, window, cx);
    }

    fn zoom_out(
        &mut self,
        binder: &str,
        open: &str,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_synopsis(cx);
        self.mark_leaving(cx);
        if let Some(screen) = &self.writing {
            screen.update(cx, WritingScreen::put_away);
        }
        let spot = editor.read(cx).spot();
        let loaded = Editors::from([(open.to_string(), editor.clone())]);
        let Some(book) = self.load_book(binder, &loaded, window, cx) else {
            return;
        };
        book.update(cx, |book, cx| {
            book.return_to(open, Some(spot), true, window, cx);
            book.keep_place(open, spot, cx);
        });
        self.show_scene(&book, open.to_string(), window, cx);
    }

    pub(super) fn open_alone(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(book) = self.book_view().cloned() else {
            return;
        };
        self.save_synopsis(cx);
        if !book.update(cx, |book, cx| book.save(cx)) {
            return;
        }
        self.remember_place(cx);
        self.mark_leaving(cx);
        let (current, spot) = book.read(cx).place(cx);
        let spot = book.read(cx).kept_place(name, cx).unwrap_or(spot);
        let holds_caret = book.read(cx).holds_caret(name);
        let Some(editor) = book.update(cx, |book, cx| book.release(name, cx)) else {
            return;
        };
        if let Some(screen) = &self.writing {
            screen.update(cx, WritingScreen::put_away);
        }
        self.book = None;
        editor.update(cx, |editor, cx| {
            if name == current {
                if !holds_caret {
                    editor.caret_to_spot(spot, cx);
                }
                editor.land(spot, cx);
            } else {
                editor.come_in(true, None, cx);
                editor.scroll_to_header(cx);
            }
        });
        editor.focus_handle(cx).focus(window, cx);
        self.present(editor, name.to_string(), window, cx);
    }

    fn load_book(
        &self,
        binder: &str,
        loaded: &Editors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<BookView>> {
        let mut scenes = Vec::new();
        let mut like = loaded.values().next().cloned();
        for leaf in leaves(&self.library, binder) {
            if let Some(editor) = loaded.get(&leaf.name) {
                scenes.push((leaf, editor.clone()));
                continue;
            }
            let Some(path) = self.library.find(&leaf.name).map(|w| w.path.clone()) else {
                continue;
            };
            let text = match read_writing(&leaf.name, &path, cx) {
                Ok(text) => text,
                Err(error) => {
                    toast::error(format!("Couldn't open “{}”", leaf.label), error, cx);
                    continue;
                }
            };
            let editor = self.make_editor(path, &leaf.name, &text, like.as_ref(), window, cx);
            like.get_or_insert_with(|| editor.clone());
            scenes.push((leaf, editor));
        }
        if scenes.is_empty() {
            return None;
        }
        let binder = binder.to_string();
        Some(cx.new(|cx| BookView::new(binder, scenes, window, cx)))
    }

    fn show_scene(
        &mut self,
        book: &Entity<BookView>,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = book.read(cx).editor(&name).cloned() else {
            return;
        };
        let events = cx.subscribe_in(book, window, |shell, book, event, window, cx| {
            if shell.book_view() != Some(book) {
                return;
            }
            match event {
                BookEvent::Moved(name) => shell.scene_changed(book, name, window, cx),
                BookEvent::OpenAlone(name) => shell.open_alone(name, window, cx),
            }
        });
        self.book = Some((book.clone(), events));
        self.present(editor, name, window, cx);
    }

    fn scene_changed(
        &mut self,
        book: &Entity<BookView>,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open_name.as_deref() == Some(name) {
            return;
        }
        let Some(editor) = book.read(cx).editor(name).cloned() else {
            return;
        };
        self.save_synopsis(cx);
        let adrift = self.writing.as_ref().is_some_and(|screen| {
            let old = screen.read(cx).editor();
            old.focus_handle(cx).is_focused(window) && !book.read(cx).contains(old)
        });
        if adrift {
            book.focus_handle(cx).focus(window, cx);
        }
        if let Some(screen) = &self.writing {
            editor.update(cx, |editor, cx| {
                screen.read(cx).editor().clone().update(cx, |old, cx| {
                    editor.share_codex(old, cx);
                });
            });
            screen.update(cx, WritingScreen::put_away);
        }
        self.present(editor, name.to_string(), window, cx);
    }

    pub(super) fn remember_place(&self, cx: &mut Context<Self>) {
        let Some(book) = self.book_view() else {
            return;
        };
        let (binder, (name, spot)) = {
            let book = book.read(cx);
            (book.binder().to_string(), book.place(cx))
        };
        let place = serde_json::json!({
            "name": name,
            "item": spot.item,
            "offset": f32::from(spot.offset),
        });
        cx.update_global::<Store, _>(|store, _| store.set_in(key::BOOK_PLACES, &binder, place));
    }

    pub(super) fn sync_book(&mut self, cx: &mut Context<Self>) {
        let Some(book) = self.book_view() else {
            return;
        };
        let leaves = leaves(&self.library, book.read(cx).binder());
        let gone = book
            .read(cx)
            .leaves()
            .all(|scene| leaves.iter().all(|leaf| leaf.name != scene.name));
        if !gone {
            book.update(cx, |book, cx| book.follow_library(leaves, cx));
        }
    }

    pub(super) fn refill_book(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(book) = self.book_view() else {
            return;
        };
        let binder = book.read(cx).binder().to_string();
        let missing = leaves(&self.library, &binder)
            .iter()
            .any(|leaf| !book.read(cx).has(&leaf.name));
        if missing {
            let loaded = self.loaded_book(cx);
            self.reopen_book(loaded, None, window, cx);
        }
    }

    pub(super) fn reopen_moved(
        &mut self,
        open: String,
        loaded: Option<LoadedBook>,
        (from, to): (&str, &str),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let follow =
            |path: &str| name::after_move(path, from, to).unwrap_or_else(|| path.to_string());
        let Some(name) = [follow(&open), open]
            .into_iter()
            .find(|name| self.library.find(name).is_some())
        else {
            return false;
        };
        let Some(mut loaded) = loaded else {
            return self.open_named(&name, window, cx);
        };
        let moved = self.library.find(from).is_none() && self.library.inside(from).next().is_none();
        if moved {
            loaded
                .editors
                .retain(|name, _| name::after_move(name, from, to).is_none());
            for editor in loaded.editors.values() {
                editor.update(cx, |editor, cx| {
                    editor.relink(|name| name::after_move(name, from, to), cx);
                });
            }
        }
        let binder = follow(&loaded.binder);
        if self.library.inside(&binder).next().is_some() {
            loaded.binder = binder;
        }
        self.reopen_book(Some(loaded), Some(&name), window, cx);
        self.book.is_some()
    }

    pub fn move_dragged(
        &mut self,
        name: &str,
        dir: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let to = moved_into(name, dir);
        let Some(open) = self.open_inside(name, false, cx).filter(|_| to != name) else {
            self.move_writing(name, dir, cx);
            return;
        };
        let loaded = self.loaded_book(cx);
        if self.leave_writing(cx).is_err() {
            return;
        }
        self.move_writing(name, dir, cx);
        if !self.reopen_moved(open, loaded, (name, &to), window, cx) {
            let dir = name::parent(name).map(str::to_string);
            self.go_home(dir, window, cx);
        }
    }

    pub(super) fn reopen_book(
        &mut self,
        loaded: Option<LoadedBook>,
        at: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(LoadedBook { binder, editors }) = loaded
            && self.library.inside(&binder).next().is_some()
        {
            self.open_manuscript_with(&binder, at, &editors, window, cx);
        }
    }
}

pub(super) fn places_moved(from: &str, to: &str, folder: bool, cx: &mut App) {
    let places = cx.global::<Store>().object(key::BOOK_PLACES);
    let follow = |path: &str| name::moved(path, from, to, folder);
    let mut moved = serde_json::Map::new();
    for (binder, mut place) in places.clone() {
        if let Some(name) = place.get("name").and_then(|name| follow(name.as_str()?)) {
            place["name"] = name.into();
        }
        moved.insert(follow(&binder).unwrap_or(binder), place);
    }
    if moved != places {
        let moved = serde_json::Value::Object(moved).to_string();
        cx.update_global::<Store, _>(|store, _| store.set(key::BOOK_PLACES, moved));
    }
}

fn remembered(store: &Store, binder: &str) -> Option<(String, Option<Spot>)> {
    let places = store.object(key::BOOK_PLACES);
    let place = places.get(binder)?;
    let name = place.get("name")?.as_str()?.to_string();
    let item = place.get("item")?.as_u64()?;
    let offset = place.get("offset")?.as_f64()?;
    Some((
        name,
        Some(Spot {
            item: usize::try_from(item).ok()?,
            offset: px(offset as f32),
        }),
    ))
}
