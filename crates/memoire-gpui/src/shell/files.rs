//! Changes to the library's files: new writings and folders, renaming, moving,
//! reordering, and the trash.

use super::*;
use crate::store::key;

impl Shell {
    pub fn create(&mut self, dir: &str, title: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.create_with(dir, title, "", window, cx);
    }

    pub fn create_screenplay(&mut self, dir: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !cx.global::<Store>().screenplays() {
            return;
        }
        let text = editor_core::fountain::choose_format("", true);
        self.create_with(dir, "Untitled Screenplay", &text, window, cx);
        if let Some(screen) = &self.writing {
            let editor = screen.read(cx).editor().clone();
            editor.update(cx, crate::editor::EditorView::caret_to_end);
        }
    }

    pub(super) fn pick_format(
        &mut self,
        editor: &Entity<EditorView>,
        screenplay: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = editor.read(cx).library_name().map(str::to_string) else {
            return;
        };
        let text = editor.read(cx).file_text();
        let text = editor_core::fountain::choose_format(&text, screenplay);
        let Some(path) = self.library.find(&name).map(|writing| writing.path.clone()) else {
            return;
        };
        if let Err(error) = memoire_core::disk::write_atomic(&path, &text) {
            toast::error("Couldn't change the format", error, cx);
            return;
        }
        cx.update_global::<crate::versions::Versions, _>(|versions, _| {
            versions.record(&name, &text);
        });
        self.show_writing(path, name, text, window, cx);
        if let Some(screen) = self.writing.as_ref().filter(|_| screenplay) {
            let editor = screen.read(cx).editor().clone();
            editor.update(cx, crate::editor::EditorView::caret_to_end);
        }
    }

    pub(super) fn create_with(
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
        let loaded = self.loaded_book(cx);
        if !self.leave_pages(cx) || self.leave_writing(cx).is_err() {
            return;
        }
        let Some((path, name)) = self.write_new(&root, dir, title, text, cx) else {
            return;
        };
        self.reload_library(cx);
        if loaded.as_ref().is_some_and(|b| b.holds(&name)) {
            self.reopen_book(loaded, Some(&name), window, cx);
        } else {
            self.show_writing(path, name, text.to_string(), window, cx);
        }
    }

    pub(super) fn write_new(
        &self,
        root: &Path,
        dir: &str,
        title: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Option<(PathBuf, String)> {
        let name_for = |title: &str| memoire_core::name::join(dir, &format!("{title}.md"));
        let taken = |name: &str| {
            self.library
                .writings
                .iter()
                .any(|w| w.name.eq_ignore_ascii_case(name))
                || memoire_core::disk::exists(root.join(name))
        };
        let name = name_for(&memoire_core::library::first_free(title, |title| {
            taken(&name_for(title))
        }));
        let path = root.join(&name);
        let made = path
            .parent()
            .map_or(Ok(()), memoire_core::disk::create_dir_all)
            .and_then(|_| memoire_core::disk::write_new(&path, text));
        if let Err(error) = made {
            toast::error("Couldn't make the writing", error, cx);
            return None;
        }
        cx.update_global::<Versions, _>(|versions, _| {
            if versions.current(&name).is_some() {
                versions.record(&name, text);
            }
        });
        Some((path, name))
    }

    pub fn duplicate(&mut self, name: &str, cx: &mut Context<Self>) -> Option<String> {
        let root = self.content_dir.clone()?;
        let writing = self.library.find(name)?;
        let (path, title) = (writing.path.clone(), writing.title());
        let text = match read_writing(name, &path, cx) {
            Ok(text) => text,
            Err(error) => {
                toast::error("Couldn't copy that writing", error, cx);
                return None;
            }
        };
        let dir = memoire_core::name::dir(name);
        let (_, copy) = self.write_new(&root, dir, &format!("{title} copy"), &text, cx)?;
        self.reload_library(cx);
        Some(copy)
    }

    pub fn set_status(&mut self, name: &str, status: &str, cx: &mut Context<Self>) {
        match self.write_meta(name, "status", status, cx) {
            Ok(true) => self.reload_library(cx),
            Ok(false) => {}
            Err(error) => toast::error("Couldn't set the status", error, cx),
        }
    }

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
                    toast::error("Couldn't change the order", error, cx);
                    break;
                }
            }
        }
        if changed {
            self.reload_library(cx);
        }
    }

    fn loaded_editor(&self, name: &str, cx: &App) -> Option<Entity<EditorView>> {
        if let Some(book) = self.book_view() {
            return book.read(cx).editor(name).cloned();
        }
        self.writing
            .as_ref()
            .filter(|_| self.open_name.as_deref() == Some(name))
            .map(|screen| screen.read(cx).editor().clone())
    }

    pub fn place_beside(
        &mut self,
        moved: &str,
        target: &str,
        before: bool,
        cx: &mut Context<Self>,
    ) {
        let dir = memoire_core::name::dir(target).to_string();
        let mut name = moved.to_string();
        if memoire_core::name::dir(moved) != dir {
            name = moved_into(moved, &dir);
            if !self.relocate(moved, &name, false, cx) {
                return;
            }
        }
        self.reorder(&dir, &name, target, before, cx);
    }

    pub fn reorder_parts(
        &mut self,
        moved: &str,
        target: &str,
        before: bool,
        cx: &mut Context<Self>,
    ) {
        let (Some(root), Some(binder), Some(parent)) = (
            self.content_dir.clone(),
            memoire_core::name::binder(moved),
            memoire_core::name::parent(moved),
        ) else {
            return;
        };
        let siblings: Vec<String> = self
            .library
            .children(parent)
            .0
            .into_iter()
            .map(str::to_string)
            .collect();
        let Some(order) = reordered(&siblings, moved, target, before) else {
            return;
        };
        let inside = |path: &str| path[binder.len() + 1..].to_string();
        let mut parts: Vec<String> = order.iter().map(|path| inside(path)).collect();
        for part in memoire_core::library::part_order(&root, binder) {
            if !parts.contains(&part) {
                parts.push(part);
            }
        }
        match memoire_core::library::set_part_order(&root, binder, &parts) {
            Ok(()) => self.reload_library(cx),
            Err(error) => toast::error("Couldn't change the order", error, cx),
        }
    }

    pub(super) fn write_meta(
        &mut self,
        name: &str,
        key: &str,
        value: &str,
        cx: &mut Context<Self>,
    ) -> std::io::Result<bool> {
        if let Some(editor) = self.loaded_editor(name, cx) {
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
        memoire_core::disk::write_atomic(&path, &text)?;
        cx.update_global::<Versions, _>(|versions, _| versions.autosave(name, &text));
        Ok(true)
    }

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
        let path = path_for(&memoire_core::library::first_free(base, |name| {
            memoire_core::disk::exists(root.join(path_for(name)))
        }));
        if let Err(error) = memoire_core::library::create_folder(&root, &path) {
            toast::error("Couldn't make the folder", error, cx);
            return None;
        }
        self.reload_library(cx);
        Some(path)
    }

    pub fn move_writing(&mut self, name: &str, dir: &str, cx: &mut Context<Self>) {
        self.relocate(name, &moved_into(name, dir), false, cx);
    }

    pub fn move_folder(&mut self, path: &str, dir: &str, cx: &mut Context<Self>) {
        if dir == path || dir.starts_with(&format!("{path}/")) {
            return;
        }
        let target = moved_into(path, dir);
        let showing = self.home.read(cx).dir().map(str::to_string);
        if self.relocate(path, &target, true, cx)
            && let Some(rest) = showing
                .as_deref()
                .and_then(|d| d.strip_prefix(path))
                .filter(|rest| rest.is_empty() || rest.starts_with('/'))
        {
            let dir = format!("{target}{rest}");
            self.home.update(cx, |home, cx| home.show(Some(dir), cx));
        }
    }

    pub fn rename_writing(&mut self, name: &str, title: &str, cx: &mut Context<Self>) {
        if !valid_name(title) {
            return;
        }
        let target = memoire_core::name::sibling(name, &format!("{title}.md"));
        self.relocate(name, &target, false, cx);
    }

    pub fn rename_folder(&mut self, path: &str, name: &str, cx: &mut Context<Self>) {
        if !valid_name(name) {
            return;
        }
        let target = memoire_core::name::sibling(path, name);
        let renamed = self.relocate(path, &target, true, cx);
        if renamed && self.home.read(cx).dir() == Some(path) {
            self.home.update(cx, |home, cx| home.show(Some(target), cx));
        }
    }

    pub(super) fn relocate(
        &mut self,
        from: &str,
        to: &str,
        folder: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(root) = self.content_dir.clone() else {
            return false;
        };
        if from == to {
            return false;
        }
        if let Err(error) = memoire_core::codex::ensure_not_reserved(to, !folder) {
            toast::error("Couldn't use that name", error, cx);
            return false;
        }
        let moved = if folder {
            if memoire_core::disk::exists(root.join(to)) && !from.eq_ignore_ascii_case(to) {
                Err(format!(
                    "There's already one called “{}”.",
                    memoire_core::name::base(to)
                ))
            } else {
                memoire_core::library::rename_folder(&root, from, to).map_err(|e| e.to_string())
            }
        } else {
            memoire_core::library::move_file(&root, from, to).map_err(|e| e.to_string())
        };
        if let Err(error) = moved {
            let what = if memoire_core::name::parent(from) == memoire_core::name::parent(to) {
                "Couldn't rename that"
            } else {
                "Couldn't move that"
            };
            toast::error(what, error, cx);
            return false;
        }
        if folder && let Err(error) = memoire_core::library::part_moved(&root, from, to) {
            eprintln!("memoire-gpui: can't keep the order of {to}: {error}");
        }
        cx.update_global::<Versions, _>(|versions, _| {
            versions.update(|history| {
                if folder {
                    history.rename_prefix(from, to);
                } else {
                    history.rename_entry(from, to);
                }
            });
        });
        #[cfg(feature = "desktop")]
        {
            if let Err(error) = memoire_core::codex::move_book(&root, from, to) {
                toast::error("Couldn't move its page in the codex", error, cx);
            }
            crate::codex::book_moved(from, to, cx);
            self.companion_moved(from, to, folder, cx);
        }
        relink_images(&root, from, to, folder, cx);
        self.sidebar.follow(from, to, folder);
        self.save_sidebar(cx);
        let last = cx
            .global::<Store>()
            .get(key::LAST_WRITING)
            .map(str::to_string);
        if let Some(last) = last {
            let followed = if folder {
                last.strip_prefix(from)
                    .filter(|rest| rest.starts_with('/'))
                    .map(|rest| format!("{to}{rest}"))
            } else {
                (last == from).then(|| to.to_string())
            };
            if let Some(name) = followed {
                cx.update_global::<Store, _>(|store, _| store.set(key::LAST_WRITING, &name));
            }
        }
        self.reload_library(cx);
        true
    }

    pub fn reveal(&self, path: &str, cx: &mut Context<Self>) {
        if let Some(root) = &self.content_dir {
            cx.reveal_path(&root.join(path));
        }
    }

    pub(super) fn trash_writing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.open_name.clone() else {
            return;
        };
        let loaded = self.loaded_book(cx);
        if self.leave_writing(cx).is_err() {
            return;
        }
        let folder = memoire_core::name::parent(&name).map(str::to_string);
        self.go_home(folder, window, cx);
        self.trash_item(&name, false, cx);
        self.reopen_book(loaded, None, window, cx);
    }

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
                toast::error("Couldn't move that to the trash", error, cx);
                return;
            }
        };
        cx.update_global::<Versions, _>(|versions, _| {
            versions.update(|history| memoire_core::trash::stash_history(&entry, history));
        });
        #[cfg(feature = "desktop")]
        self.companion_trashed(&entry, cx);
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
            .action("Undo", move |window, cx| {
                shell
                    .update(cx, |shell, cx| {
                        shell.put_back(&entry, cx);
                        shell.refill_book(window, cx);
                    })
                    .ok();
            }),
            cx,
        );
    }

    pub(super) fn put_back(
        &mut self,
        entry: &memoire_core::trash::TrashEntry,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.content_dir.clone() else {
            return;
        };
        let said = crate::trash::put_back(&root, entry, cx).map(|(said, path)| {
            #[cfg(feature = "desktop")]
            self.companion_put_back(entry, &path, cx);
            #[cfg(not(feature = "desktop"))]
            let _ = path;
            said
        });
        self.reload_library(cx);
        if let Some(Page::Trash { screen, .. }) = &self.page {
            screen.update(cx, crate::trash::TrashScreen::reload);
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
        if let Some(Page::Codex { screen: codex, .. }) = &self.page {
            codex.update(cx, |codex, cx| codex.set_library(library, cx));
        }
        self.sync_binder(cx);
        self.sync_book(cx);
        cx.notify();
    }
}

pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\']) && !name.starts_with('.')
}

pub(super) const ORDER_STEP: usize = 10;

pub(super) fn order_key(n: usize) -> String {
    format!("{n:04}")
}

pub(super) fn reordered(
    names: &[String],
    moved: &str,
    target: &str,
    before: bool,
) -> Option<Vec<String>> {
    if moved == target || !names.iter().any(|n| n == moved) {
        return None;
    }
    let mut order: Vec<String> = names.iter().filter(|n| *n != moved).cloned().collect();
    let at = order.iter().position(|n| n == target)?;
    order.insert(if before { at } else { at + 1 }, moved.to_string());
    Some(order)
}

pub(super) fn moved_into(name: &str, dir: &str) -> String {
    memoire_core::name::join(dir, memoire_core::name::base(name))
}

pub(super) fn relink_images(root: &Path, from: &str, to: &str, folder: bool, cx: &mut App) {
    let moved: Vec<(String, String)> = if folder {
        memoire_core::library::discover_files(&root.join(to))
            .unwrap_or_default()
            .into_iter()
            .map(|file| {
                let rest = file.name;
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
        match memoire_core::disk::write_atomic(&path, &fresh) {
            Ok(()) => cx.update_global::<Versions, _>(|versions, _| versions.record(&new, &fresh)),
            Err(error) => eprintln!("memoire-gpui: can't relink pictures in {new}: {error}"),
        }
    }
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
