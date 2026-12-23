//! Import (`import-dialog.svelte`): Word documents, Scrivener projects, RTF,
//! Markdown and plain text, or a whole folder of notes, brought into the
//! library by `memoire_core::import`. Nothing in the originals changes, and
//! nothing already in the library is overwritten.

use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, AppContext, Context, EventEmitter, FocusHandle, Focusable, FontWeight,
    InteractiveElement, IntoElement, ParentElement, PathPromptOptions, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, anchored, deferred, div, point, prelude::*, px,
};
use memoire_core::import::ImportReport;

use crate::icons::{IconName, icon};
use crate::library::Library;
use crate::theme::{self, Theme};
use crate::toast::{self, Toast};
use crate::ui::{ButtonKind, Chrome, button, checkbox, inset_group, inset_row, row_label};

pub enum ImportEvent {
    Close,
    /// Done: the shell closes the dialog and shows what came in.
    Imported {
        report: ImportReport,
        destination: String,
    },
}

enum Status {
    Ready,
    Busy,
    /// An import with warnings, shown before leaving.
    Report(ImportReport),
}

pub struct ImportDialog {
    focus: FocusHandle,
    content_dir: PathBuf,
    /// Every folder in the library, content-relative, in name order.
    locations: Vec<String>,
    /// What the writer picked, absolute.
    sources: Vec<PathBuf>,
    /// The folder it goes into, content-relative; "" for the top level.
    destination: String,
    split_docx: bool,
    menu_open: bool,
    status: Status,
}

impl EventEmitter<ImportEvent> for ImportDialog {}

impl ImportDialog {
    pub fn new(
        content_dir: PathBuf,
        destination: &str,
        library: &Library,
        sources: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut locations = library.folders.clone();
        locations.sort_by(|a, b| memoire_core::import::natural_cmp(a, b));
        locations.dedup();
        let mut dialog = Self {
            focus: cx.focus_handle(),
            content_dir,
            locations,
            sources: Vec::new(),
            destination: destination.to_string(),
            split_docx: true,
            menu_open: false,
            status: Status::Ready,
        };
        dialog.add_sources(sources, cx);
        dialog
    }

    /// Adds files or folders to bring in, each once.
    pub fn add_sources(
        &mut self,
        paths: impl IntoIterator<Item = PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.status, Status::Busy) {
            return;
        }
        for path in paths {
            if !self.sources.contains(&path) {
                self.sources.push(path);
            }
        }
        self.status = Status::Ready;
        cx.notify();
    }

    /// The system's picker, for files or for folders. Scrivener projects are
    /// files on macOS and folders elsewhere.
    fn pick(&mut self, directories: bool, cx: &mut Context<Self>) {
        let chosen = crate::files::pick(
            PathPromptOptions {
                files: !directories,
                directories,
                multiple: true,
                prompt: Some("Choose".into()),
            },
            cx,
        );
        cx.spawn(async move |dialog, cx| {
            let paths = match chosen.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(error)) => {
                    let error = error.to_string();
                    cx.update(|cx| {
                        toast::show(
                            Toast::error("Couldn't open the file picker").description(error),
                            cx,
                        )
                    });
                    return;
                }
            };
            dialog
                .update(cx, |dialog, cx| dialog.add_sources(paths, cx))
                .ok();
        })
        .detach();
    }

    fn has_docx(&self) -> bool {
        self.sources.iter().any(|s| has_extension(s, "docx"))
    }

    fn run_import(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.status, Status::Ready) || self.sources.is_empty() {
            return;
        }
        self.status = Status::Busy;
        self.menu_open = false;
        cx.notify();
        let (sources, destination, split, content_dir) = (
            self.sources.clone(),
            self.destination.clone(),
            self.split_docx,
            self.content_dir.clone(),
        );
        let task = cx.background_spawn(async move {
            memoire_core::import::import_sources(&sources, &destination, split, &content_dir)
        });
        cx.spawn(async move |dialog, cx| {
            let result = task.await;
            dialog
                .update(cx, |dialog, cx| dialog.finish(result, cx))
                .ok();
        })
        .detach();
    }

    fn finish(&mut self, result: Result<ImportReport, String>, cx: &mut Context<Self>) {
        let report = match result {
            Ok(report) => report,
            Err(error) => {
                self.status = Status::Ready;
                toast::show(Toast::error("Import failed").description(error), cx);
                cx.notify();
                return;
            }
        };
        let n = report.created.len();
        if n > 0 {
            toast::show(
                Toast::success(format!(
                    "Imported {n} {}",
                    if n == 1 { "writing" } else { "writings" }
                )),
                cx,
            );
        }
        if report.warnings.is_empty() {
            self.status = Status::Ready;
            self.emit_imported(report, cx);
        } else {
            self.status = Status::Report(report);
            cx.notify();
        }
    }

    fn emit_imported(&mut self, report: ImportReport, cx: &mut Context<Self>) {
        cx.emit(ImportEvent::Imported {
            report,
            destination: self.destination.clone(),
        });
    }

    /// A press outside the dialog: closes it, unless an import is running.
    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.close(cx);
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        match std::mem::replace(&mut self.status, Status::Ready) {
            Status::Busy => self.status = Status::Busy,
            // Something did come in: show it on the way out.
            Status::Report(report) if !report.created.is_empty() => self.emit_imported(report, cx),
            _ => cx.emit(ImportEvent::Close),
        }
    }

    // ----- drawing -------------------------------------------------------

    fn render_sources(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let busy = matches!(self.status, Status::Busy);
        let pickers = div()
            .flex()
            .gap(px(8.))
            .child(
                button(
                    "pick-files",
                    Some(IconName::FileText),
                    "Choose files…",
                    ButtonKind::Secondary,
                    !busy,
                    theme,
                )
                .flex_1()
                .when(!busy, |b| {
                    b.on_click(cx.listener(|dialog, _, _, cx| dialog.pick(false, cx)))
                }),
            )
            .when(crate::files::CAN_PICK_FOLDERS, |row| {
                row.child(
                    button(
                        "pick-folder",
                        Some(IconName::Folder),
                        "Choose folder…",
                        ButtonKind::Secondary,
                        !busy,
                        theme,
                    )
                    .flex_1()
                    .when(!busy, |b| {
                        b.on_click(cx.listener(|dialog, _, _, cx| dialog.pick(true, cx)))
                    }),
                )
            });
        let list: AnyElement = if self.sources.is_empty() {
            div()
                .meta(theme)
                .child(if !crate::files::CAN_PICK_FOLDERS {
                    "Or drop them on the page."
                } else if cfg!(target_os = "macos") {
                    "Or drop them here. Scrivener projects are chosen with “Choose files…”."
                } else {
                    "Or drop them here. Scrivener projects are folders: choose them with “Choose folder…”."
                })
                .into_any_element()
        } else {
            let rows = self.sources.iter().enumerate().map(|(i, source)| {
                let muted = c.muted_foreground;
                let (fill, foreground) = (c.fill, c.foreground);
                inset_row(theme)
                    .min_h(px(36.))
                    .py(px(4.))
                    .pr(px(8.))
                    .child(div().flex_1().min_w_0().truncate().child(file_name(source)))
                    .child(div().flex_none().meta(theme).child(describe(source)))
                    .child(
                        div()
                            .id(("remove-source", i))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(24.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .text_color(muted)
                            .hover(move |s| s.bg(fill).text_color(foreground))
                            .child(icon(IconName::X, 14., 1.5))
                            .on_click(cx.listener(move |dialog, _, _, cx| {
                                if !matches!(dialog.status, Status::Busy) {
                                    dialog.sources.remove(i);
                                    cx.notify();
                                }
                            })),
                    )
                    .into_any_element()
            });
            div()
                .id("sources")
                .max_h(px(192.))
                .overflow_y_scroll()
                .child(inset_group(theme, rows))
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(pickers)
            .child(list)
            .into_any_element()
    }

    /// "Import into": a popup of the library's folders.
    fn render_destination(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let trigger = div()
            .id("destination")
            .flex()
            .items_center()
            .gap(px(4.))
            .h(px(theme.layout().field_height))
            .px(px(10.))
            .rounded(px(theme.layout().radius_field))
            .sunken(theme)
            .cursor_pointer()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(location_label(&self.destination)),
            )
            .child(
                icon(IconName::ChevronDown, 14., 1.75)
                    .flex_none()
                    .text_color(c.muted_foreground),
            )
            .on_click(cx.listener(|dialog, _, _, cx| {
                dialog.menu_open = !dialog.menu_open;
                cx.notify();
            }));
        let list = self.menu_open.then(|| {
            let fill = c.fill;
            let rows =
                std::iter::once(String::new())
                    .chain(self.locations.iter().cloned())
                    .enumerate()
                    .map(|(i, dir)| {
                        let chosen = dir == self.destination;
                        div()
                            .id(("location", i))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .h(px(30.))
                            .px(px(8.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(move |r| r.bg(fill))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(location_label(&dir)),
                            )
                            .children(chosen.then(|| {
                                icon(IconName::Check, 14., 2.).text_color(c.muted_foreground)
                            }))
                            .on_click(cx.listener(move |dialog, _, _, cx| {
                                dialog.destination = dir.clone();
                                dialog.menu_open = false;
                                cx.notify();
                            }))
                    });
            let list = div()
                .id("locations")
                .occlude()
                .on_mouse_down_out(cx.listener(|dialog, _, _, cx| {
                    dialog.menu_open = false;
                    cx.notify();
                }))
                .w(px(432.))
                .max_h(px(280.))
                .overflow_y_scroll()
                .p(px(4.))
                .rounded(px(12.))
                .glass(theme)
                .children(rows);
            deferred(anchored().offset(point(px(0.), px(4.))).child(list)).with_priority(1)
        });
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(label("Import into", theme))
            .child(div().child(trigger).children(list))
            .child(div().meta(theme).child(
                "Projects and folders arrive as a new folder here, with their structure kept.",
            ))
            .into_any_element()
    }

    fn render_report(&self, report: &ImportReport, theme: &Theme) -> AnyElement {
        let n = report.created.len();
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(div().child(format!(
                "Imported {n} {}. Some things need a look:",
                if n == 1 { "writing" } else { "writings" }
            )))
            .child(
                div()
                    .id("warnings")
                    .max_h(px(240.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .text_color(theme.colors().muted_foreground)
                    .children(report.warnings.iter().map(|warning| {
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(div().flex_none().child("•"))
                            .child(div().flex_1().min_w_0().child(warning.clone()))
                    })),
            )
            .into_any_element()
    }
}

impl Focusable for ImportDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ImportDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let c = theme.colors();
        let busy = matches!(self.status, Status::Busy);

        let header = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(17.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Import"),
            )
            .child(div().meta(&theme).child(
                "Word documents, Scrivener projects, RTF, Markdown or plain text, or a whole folder of notes (Obsidian vaults included). Nothing is changed in the originals.",
            ));

        let (body, footer): (AnyElement, AnyElement) = match &self.status {
            Status::Report(report) => {
                let created = !report.created.is_empty();
                (
                    self.render_report(report, &theme),
                    div()
                        .flex()
                        .justify_end()
                        .child(if created {
                            button(
                                "show",
                                None,
                                "Show imported writing",
                                ButtonKind::Primary,
                                true,
                                &theme,
                            )
                            .on_click(cx.listener(|d, _, _, cx| d.close(cx)))
                        } else {
                            button("back", None, "Back", ButtonKind::Primary, true, &theme)
                                .on_click(cx.listener(|d, _, _, cx| {
                                    d.status = Status::Ready;
                                    cx.notify();
                                }))
                        })
                        .into_any_element(),
                )
            }
            Status::Ready | Status::Busy => {
                let split = self.has_docx().then(|| {
                    inset_group(
                        &theme,
                        [inset_row(&theme)
                            .id("split-docx")
                            .items_start()
                            .cursor_pointer()
                            .child(checkbox(self.split_docx, &theme).mt(px(2.)))
                            .child(row_label(
                                &theme,
                                "Split Word documents at headings",
                                Some("One writing per chapter, in a folder named after the document."),
                            ))
                            .on_click(cx.listener(|d, _, _, cx| {
                                d.split_docx = !d.split_docx;
                                cx.notify();
                            }))
                            .into_any_element()],
                    )
                });
                let ready = !busy && !self.sources.is_empty();
                (
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(18.))
                        .child(self.render_sources(&theme, cx))
                        .child(self.render_destination(&theme, cx))
                        .children(split)
                        .into_any_element(),
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            button(
                                "cancel",
                                None,
                                "Cancel",
                                ButtonKind::Secondary,
                                !busy,
                                &theme,
                            )
                            .on_click(cx.listener(|d, _, _, cx| d.close(cx))),
                        )
                        .child(
                            button(
                                "import",
                                None,
                                if busy { "Importing…" } else { "Import" },
                                ButtonKind::Primary,
                                ready,
                                &theme,
                            )
                            .on_click(cx.listener(|d, _, _, cx| d.run_import(cx))),
                        )
                        .into_any_element(),
                )
            }
        };

        div()
            .id("import-dialog")
            .key_context("ImportDialog")
            .track_focus(&self.focus)
            .occlude()
            .on_action(cx.listener(|d, _: &crate::shell::Escape, _, cx| {
                if d.menu_open {
                    d.menu_open = false;
                    cx.notify();
                } else {
                    d.close(cx);
                }
            }))
            // Files dropped on the dialog join the list.
            .on_drop(cx.listener(|d, paths: &gpui::ExternalPaths, _, cx| {
                d.add_sources(paths.paths().iter().cloned(), cx)
            }))
            // A press on the scrim around closes; one inside doesn't.
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w(px(480.))
            .max_w_full()
            .flex()
            .flex_col()
            .gap(px(20.))
            .p(px(24.))
            .rounded(px(16.))
            .glass(&theme)
            .text_color(c.popover_foreground)
            .font_family(theme::system_ui())
            .text_size(px(13.))
            .child(header)
            .child(body)
            .child(footer)
    }
}

/// `.ex-label`: the small heading over a control.
fn label(text: &'static str, theme: &Theme) -> AnyElement {
    div()
        .ml(px(2.))
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.colors().muted_foreground)
        .child(text)
        .into_any_element()
}

fn location_label(dir: &str) -> SharedString {
    if dir.is_empty() {
        "Top level".into()
    } else {
        dir.replace('/', " / ").into()
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn has_extension(path: &Path, ext: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

/// What a source is, as the list says it.
fn describe(path: &Path) -> &'static str {
    let ext = |e| has_extension(path, e);
    if ext("scriv") || ext("scrivx") {
        "Scrivener project"
    } else if ext("docx") {
        "Word document"
    } else if ext("rtf") {
        "Rich text"
    } else if ext("md") || ext("markdown") || ext("txt") {
        "Text"
    } else if memoire_core::disk::is_dir(path) {
        "Folder"
    } else {
        "Not supported"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[gpui::test]
    fn imports_what_was_listed_into_the_destination(cx: &mut TestAppContext) {
        let content = tempfile::tempdir().unwrap();
        let sources = tempfile::tempdir().unwrap();
        std::fs::create_dir(content.path().join("Drafts")).unwrap();
        let note = sources.path().join("Note.md");
        let rtf = sources.path().join("Letter.rtf");
        std::fs::write(&note, "Hello.").unwrap();
        std::fs::write(&rtf, r"{\rtf1 Dear {\i you}.\par}").unwrap();

        let root = content.path().to_path_buf();
        let dialog = cx.new(|cx| {
            ImportDialog::new(root, "Drafts", &Library::default(), vec![note.clone()], cx)
        });
        let events = Rc::new(RefCell::new(Vec::new()));
        cx.update(|cx| {
            let events = events.clone();
            cx.subscribe(&dialog, move |_, event: &ImportEvent, _| {
                if let ImportEvent::Imported {
                    report,
                    destination,
                } = event
                {
                    events
                        .borrow_mut()
                        .push((report.created.clone(), destination.clone()));
                }
            })
            .detach();
        });

        dialog.update(cx, |dialog, cx| {
            // A drop of the same file again lists it once.
            dialog.add_sources([note.clone(), rtf.clone()], cx);
            assert_eq!(dialog.sources, vec![note.clone(), rtf.clone()]);
            assert!(!dialog.has_docx());
            dialog.run_import(cx);
            assert!(matches!(dialog.status, Status::Busy));
        });
        cx.run_until_parked();

        let events = events.borrow();
        assert_eq!(events.len(), 1);
        let (mut created, destination) = events[0].clone();
        created.sort();
        assert_eq!(created, vec!["Drafts/Letter.md", "Drafts/Note.md"]);
        assert_eq!(destination, "Drafts");
        assert_eq!(
            std::fs::read_to_string(content.path().join("Drafts/Letter.md")).unwrap(),
            "Dear *you*."
        );
    }

    #[gpui::test]
    fn something_unsupported_stays_to_be_read(cx: &mut TestAppContext) {
        let content = tempfile::tempdir().unwrap();
        let sources = tempfile::tempdir().unwrap();
        let odt = sources.path().join("Old.odt");
        std::fs::write(&odt, "x").unwrap();
        let root = content.path().to_path_buf();
        let dialog = cx.new(|cx| ImportDialog::new(root, "", &Library::default(), vec![odt], cx));
        dialog.update(cx, |dialog, cx| dialog.run_import(cx));
        cx.run_until_parked();
        dialog.update(cx, |dialog, _| match &dialog.status {
            Status::Report(report) => {
                assert!(report.created.is_empty());
                assert_eq!(report.warnings.len(), 1);
            }
            _ => panic!("the warning should be showing"),
        });
    }
}
