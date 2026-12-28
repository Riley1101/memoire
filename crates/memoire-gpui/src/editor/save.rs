//! Saving the writing: on ⌘S, a while after the last edit, and before it's left.
//! ⌘S keeps the version as it is; the other saves carry on with it. A file that
//! was changed by something else in the meantime goes into the history before
//! it is written over.

use super::*;

impl EditorView {
    pub(super) fn schedule_autosave(&mut self, cx: &mut Context<Self>) {
        self.autosave_for = self.editor.revision();
        if !self.is_dirty() {
            self.autosave = None;
            return;
        }
        self.autosave = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(AUTOSAVE_DELAY).await;
            let _ = view.update(cx, EditorView::save_if_dirty);
        }));
    }

    pub fn save_status(&self) -> SaveStatus {
        match (&self.save_error, self.is_dirty(), self.last_saved) {
            (Some(error), _, _) => SaveStatus::Failed(error.clone()),
            (None, true, _) => SaveStatus::Editing,
            (None, false, Some(at)) => SaveStatus::Saved(at),
            (None, false, None) => SaveStatus::Untouched,
        }
    }

    pub(super) fn save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        use gpui::BorrowAppContext;
        if self.save_now(cx)
            && let Some(name) = &self.library_name
        {
            cx.update_global::<crate::versions::Versions, _>(|versions, _| versions.seal(name));
        }
    }

    pub fn file_text(&self) -> String {
        let document = self.editor.document();
        let full = markdown::to_markdown(document);
        let read = document
            .metadata
            .frontmatter
            .as_ref()
            .map_or("", |f| f.raw.as_str());
        let body = full.strip_prefix(read).unwrap_or(&full);
        format!("{}{body}", self.front.to_text())
    }

    pub fn revision(&self) -> u64 {
        self.editor.revision()
    }

    pub fn save_if_dirty(&mut self, cx: &mut Context<Self>) -> bool {
        !self.is_dirty() || self.save_now(cx)
    }

    pub(super) fn save_now(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(path) = &self.path else { return true };
        let text = self.file_text();
        if let Some(name) = &self.library_name
            && let Ok(on_disk) = memoire_core::disk::read_to_string(path)
        {
            use gpui::BorrowAppContext;
            cx.update_global::<crate::versions::Versions, _>(|versions, _| {
                versions.catch_up(name, &on_disk);
            });
        }
        match memoire_core::disk::write_atomic(path, &text) {
            Ok(()) => {
                self.saved_revision = self.editor.revision();
                self.save_error = None;
                self.autosave = None;
                self.last_saved = Some(web_time::SystemTime::now());
                self.front.saved();
                if let Some(name) = &self.library_name {
                    use gpui::BorrowAppContext;
                    cx.update_global::<crate::versions::Versions, _>(|versions, _| {
                        versions.autosave(name, &text);
                    });
                }
                cx.emit(Saved);
                cx.notify();
                true
            }
            Err(error) => {
                eprintln!("memoire-gpui: can't save {}: {error}", path.display());
                self.save_error = Some(save_problem(&error));
                cx.notify();
                false
            }
        }
    }
}

pub(super) fn save_problem(error: &std::io::Error) -> String {
    use std::io::ErrorKind;
    match error.kind() {
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => {
            "the file can't be written to (read-only, or no permission)".into()
        }
        ErrorKind::NotFound => "its folder is gone".into(),
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => "the disk is full".into(),
        _ => error.to_string(),
    }
}
