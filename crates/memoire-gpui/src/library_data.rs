//! A library that keeps its own data (`memoire_core::library_data`) is taken up
//! as the app starts, before anything reads the notes, the dictionary or the
//! goals. This version doesn't begin one: it uses the data a later version made,
//! here or on another computer.
//!
//! What this computer kept in the app's own folder, and hasn't given that library
//! yet, is copied in first, after a backup. Nothing is taken out of the old place.
//! If it can't all be copied the old place is used as before, and the next start
//! tries again.

use memoire_ai::notes::AppNotes;
use memoire_core::library_data::LibraryData;
use std::path::Path;

use crate::store::Store;

#[derive(Debug, PartialEq, Eq)]
pub enum Found {
    Nothing,
    InUse,
    Newer,
}

pub fn take_up(
    store: &mut Store,
    content_dir: &Path,
    notes: Option<&Path>,
    back_up: impl FnOnce() -> Result<(), String>,
) -> Result<Found, String> {
    let Some(data) = LibraryData::open(content_dir) else {
        return Ok(Found::Nothing);
    };
    if !data.is_writable() {
        store.attach(data);
        return Ok(Found::Newer);
    }
    let notes = notes
        .filter(|path| path.exists())
        .map(AppNotes::open)
        .transpose()
        .map_err(|error| error.to_string())?;
    let rows = match &notes {
        Some(notes) => notes.uncopied(&data).map_err(|error| error.to_string())?,
        None => Vec::new(),
    };
    let parts = store.uncopied(&data);
    if !rows.is_empty() || !parts.is_empty() {
        back_up()?;
    }
    if let Some(notes) = &notes {
        notes
            .copy_into(&data, rows)
            .map_err(|error| error.to_string())?;
    }
    if !parts.is_empty() {
        store
            .copy_into(&data, parts)
            .map_err(|error| error.to_string())?;
    }
    store.attach(data);
    Ok(Found::InUse)
}

pub fn synced(cx: &mut gpui::App) {
    cx.global_mut::<Store>().reread_library();
    crate::spell::reread(cx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::key;
    use memoire_ai::notes::NoteStore;
    use std::cell::Cell;

    #[test]
    fn old_data_is_copied_once_after_a_backup() {
        let dir = tempfile::tempdir().unwrap();
        let (content, notes) = (dir.path().join("content"), dir.path().join("notes.db"));
        let mut store = Store::default();
        store.set(key::CODEX_IGNORED, "[\"Bob\"]");
        NoteStore::open(&notes)
            .unwrap()
            .save_talk("One.md", Some(&"said"))
            .unwrap();
        let backups = Cell::new(0);
        let start = |store: &mut Store, works: bool| {
            take_up(store, &content, Some(&notes), || {
                backups.set(backups.get() + 1);
                if works { Ok(()) } else { Err("full".into()) }
            })
        };

        assert_eq!(start(&mut store, true), Ok(Found::Nothing));
        assert!(!content.exists());
        LibraryData::create(&content).unwrap();
        assert_eq!(start(&mut store, false), Err("full".into()));
        assert!(store.library_data().is_none());

        assert_eq!(start(&mut store, true), Ok(Found::InUse));
        assert_eq!(start(&mut store, true), Ok(Found::InUse));
        assert_eq!(backups.get(), 2);
        let library = NoteStore::in_library(store.library_data().unwrap().clone());
        let said = library.load_talk::<String>("One.md").unwrap();
        assert_eq!(said.as_deref(), Some("said"));
    }
}
