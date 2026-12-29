//! Export: combines writings into one DOCX, PDF,
//! EPUB, HTML or Markdown file in the Downloads folder.
//!
//! Settings for the writer (format, author, page setup) are kept in the
//! store under `export`; settings for the book in the binder's
//! `.compile.json`, so they travel with it. Both keep the
//! shape 0.3 wrote, so earlier choices carry over.
//!
//! When everything going in is a screenplay the file is a script: Markdown
//! becomes Fountain, and the options that only mean something for prose are
//! put away. Writing titles then have their own switch, off to start with,
//! because scenes kept as separate writings read on as one script.

use memoire_core::export::{
    ExportFormat, ExportItem, ExportRequest, MatterItem, MatterKind, PageSize,
};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, anchored, deferred, div, point,
    prelude::*, px, rgb,
};
use serde_json::{Map, Value, json};

use crate::icons::{IconName, icon};
use crate::library::Library;
use crate::manuscript::{self, Entry};
use crate::store::Store;
use crate::theme::{self, Theme};
use crate::ui::field::{FieldEvent, TextField};
use crate::ui::{
    ButtonKind, Chrome, button, checkbox, inset_group, inset_row, mix, seg_button, segmented,
    shadow,
};

const SETTINGS_KEY: &str = "export";

#[derive(Clone, Copy, PartialEq, Eq)]
struct Format {
    id: &'static str,
    format: ExportFormat,
    label: &'static str,
    tag: &'static str,
    tint: u32,
    hint: &'static str,
}

const FORMATS: &[Format] = &[
    Format {
        id: "docx",
        format: ExportFormat::Docx,
        label: "Word",
        tag: "DOC",
        tint: 0x3b6aa8,
        hint: "For agents, editors and Word or Pages.",
    },
    #[cfg(feature = "desktop")]
    Format {
        id: "pdf",
        format: ExportFormat::Pdf,
        label: "PDF",
        tag: "PDF",
        tint: 0xb4483c,
        hint: "Typeset and ready to read, print, or send.",
    },
    Format {
        id: "epub",
        format: ExportFormat::Epub,
        label: "EPUB",
        tag: "EPUB",
        tint: 0x5f7b45,
        hint: "E-book for Apple Books, Kobo, or uploading to KDP.",
    },
    Format {
        id: "html",
        format: ExportFormat::Html,
        label: "Web page",
        tag: "HTML",
        tint: 0x5d6b80,
        hint: "A single HTML file.",
    },
    Format {
        id: "markdown",
        format: ExportFormat::Markdown,
        label: "Markdown",
        tag: "MD",
        tint: 0x6f6457,
        hint: "Everything combined into one .md file.",
    },
];

const FOUNTAIN: Format = Format {
    id: "markdown",
    format: ExportFormat::Markdown,
    label: "Fountain",
    tag: "FTN",
    tint: 0x6f6457,
    hint: "Plain text for Final Draft, Highland and other screenwriting apps.",
};

const HEADING_PRESETS: [(&str, &str); 6] = [
    ("", "Folder names as they are"),
    ("Chapter {n}", "Chapter 1"),
    ("Chapter {n}: {title}", "Chapter 1: Title"),
    ("Chapter {word}", "Chapter One"),
    ("{roman}. {title}", "I. Title"),
    ("{n}", "1"),
];

const MATTER: [(&str, bool, &str, &str); 7] = [
    (
        "copyright",
        true,
        "Copyright",
        "Copyright © {year} {author}\n\nAll rights reserved.",
    ),
    ("dedication", true, "Dedication", "For …"),
    (
        "epigraph",
        true,
        "Epigraph",
        "“A quotation.”\n\n— Its author",
    ),
    ("foreword", true, "Foreword", ""),
    ("afterword", false, "Afterword", ""),
    (
        "acknowledgments",
        false,
        "Acknowledgments",
        "Thank you to …",
    ),
    (
        "about_the_author",
        false,
        "About the Author",
        "{author} lives in …",
    ),
];

#[derive(Clone, Default)]
struct MatterSlot {
    enabled: bool,
    name: String,
}

struct Scope {
    label: String,
    path: String,
    file: bool,
}

type MenuAction = Box<dyn Fn(&mut ExportDialog, &mut Context<ExportDialog>)>;
type MenuOption = (String, bool, MenuAction);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Scope,
    Heading,
    PageSize,
    Matter(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Contents,
    Matter,
}

enum Status {
    Ready,
    Busy,
    Done(PathBuf),
    Failed(String),
}

pub enum ExportEvent {
    Close,
}

pub struct ExportDialog {
    focus: FocusHandle,
    content_dir: PathBuf,
    library: Rc<Library>,
    scopes: Vec<Scope>,
    scope: usize,
    format: usize,
    title: Entity<TextField>,
    author: Entity<TextField>,
    separator: Entity<TextField>,
    custom_heading: Entity<TextField>,
    matter_text: Vec<Entity<TextField>>,
    heading: Option<usize>,
    writing_titles: bool,
    script_titles: bool,
    chapter_page_breaks: bool,
    table_of_contents: bool,
    running_head: bool,
    manuscript_format: bool,
    page_size: &'static str,
    exclude_statuses: Vec<String>,
    excluded: HashSet<String>,
    matter: Vec<MatterSlot>,
    outline: Vec<Entry>,
    status_of: HashMap<String, String>,
    screenplays: HashSet<String>,
    loaded_binder: Option<String>,
    book_snapshot: String,
    panel: Panel,
    menu: Option<Menu>,
    status: Status,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ExportEvent> for ExportDialog {}

pub fn exclude_statuses(cx: &App) -> Vec<String> {
    cx.global::<Store>()
        .object(SETTINGS_KEY)
        .get("excludeStatuses")
        .and_then(Value::as_array)
        .map(|list| strings(list))
        .unwrap_or_default()
}

impl ExportDialog {
    pub fn new(
        content_dir: PathBuf,
        writing: Option<&str>,
        dir: &str,
        library: Rc<Library>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut scopes = Vec::new();
        if let Some(name) = writing {
            scopes.push(Scope {
                label: format!("This writing — {}", library.title_of(name)),
                path: name.to_string(),
                file: true,
            });
        }
        let mut folder = dir;
        while !folder.is_empty() {
            let prefix = format!("{folder}/");
            let count = library
                .writings
                .iter()
                .filter(|w| w.name.starts_with(&prefix))
                .count();
            let binder = !folder.contains('/');
            let base = memoire_core::name::base(folder);
            scopes.push(Scope {
                label: format!(
                    "{} — {base} ({count} {})",
                    if binder { "Whole binder" } else { "Folder" },
                    if count == 1 { "writing" } else { "writings" },
                ),
                path: folder.to_string(),
                file: false,
            });
            folder = memoire_core::name::dir(folder);
        }

        let field = |placeholder: &str, cx: &mut Context<Self>| {
            let placeholder = placeholder.to_string();
            cx.new(|cx| TextField::new(placeholder, cx))
        };
        let title = field("Untitled", cx);
        let author = field("Optional", cx);
        let separator = field("Nothing", cx);
        let custom_heading = field("Chapter {n}: {title}", cx);
        let matter_text: Vec<_> = MATTER
            .iter()
            .map(|(kind, _, _, placeholder)| {
                let rows = if matches!(*kind, "foreword" | "afterword") {
                    5
                } else {
                    3
                };
                let placeholder = placeholder.to_string();
                cx.new(|cx| TextField::multiline(placeholder, rows, cx))
            })
            .collect();
        let subscriptions = [&title, &author, &separator, &custom_heading]
            .into_iter()
            .chain(&matter_text)
            .map(|f| cx.subscribe_in(f, window, Self::field_event))
            .collect();

        let mut dialog = Self {
            focus: cx.focus_handle(),
            content_dir,
            library: library.clone(),
            scope: scopes.iter().rposition(|s| !s.file).unwrap_or(0),
            scopes,
            format: 0,
            title,
            author,
            separator,
            custom_heading,
            matter_text,
            heading: Some(0),
            writing_titles: true,
            script_titles: false,
            chapter_page_breaks: true,
            table_of_contents: false,
            running_head: false,
            manuscript_format: false,
            page_size: default_page_size(),
            exclude_statuses: Vec::new(),
            excluded: HashSet::new(),
            matter: vec![MatterSlot::default(); MATTER.len()],
            outline: Vec::new(),
            status_of: HashMap::new(),
            screenplays: HashSet::new(),
            loaded_binder: None,
            book_snapshot: String::new(),
            panel: Panel::Contents,
            menu: None,
            status: Status::Ready,
            _subscriptions: subscriptions,
        };
        dialog.load_settings(cx);
        dialog.enter_scope(true, &library, cx);
        dialog
    }

    fn load_settings(&mut self, cx: &mut Context<Self>) {
        let saved = cx.global::<Store>().object(SETTINGS_KEY);
        let flag = |key: &str| saved.get(key).and_then(Value::as_bool);
        let text = |key: &str| saved.get(key).and_then(Value::as_str).map(str::to_string);
        if let Some(i) = text("format").and_then(|f| FORMATS.iter().position(|x| x.id == f)) {
            self.format = i;
        }
        if let Some(author) = text("author") {
            self.author.update(cx, |f, cx| f.set_text(&author, cx));
        }
        self.writing_titles = flag("writingTitles").unwrap_or(self.writing_titles);
        self.script_titles = flag("scriptTitles").unwrap_or(self.script_titles);
        let separator = text("sceneSeparator").unwrap_or_else(|| "* * *".into());
        self.separator
            .update(cx, |f, cx| f.set_text(&separator, cx));
        self.manuscript_format = flag("manuscriptFormat").unwrap_or(self.manuscript_format);
        self.chapter_page_breaks = flag("chapterPageBreaks").unwrap_or(self.chapter_page_breaks);
        self.table_of_contents = flag("tableOfContents").unwrap_or(self.table_of_contents);
        self.running_head = flag("runningHead").unwrap_or(self.running_head);
        match text("pageSize").as_deref() {
            Some("a4") => self.page_size = "a4",
            Some("letter") => self.page_size = "letter",
            _ => {}
        }
        if let Some(template) = text("chapterHeading") {
            self.set_heading_template(&template, cx);
        }
        if let Some(list) = saved.get("excludeStatuses").and_then(Value::as_array) {
            self.exclude_statuses = strings(list);
        }
    }

    fn set_heading_template(&mut self, template: &str, cx: &mut Context<Self>) {
        self.heading = HEADING_PRESETS.iter().position(|(t, _)| *t == template);
        if self.heading.is_none() {
            self.custom_heading
                .update(cx, |f, cx| f.set_text(template, cx));
        }
    }

    fn heading_template(&self, cx: &App) -> String {
        match self.heading {
            Some(i) => HEADING_PRESETS[i].0.to_string(),
            None => self.custom_heading.read(cx).text().trim().to_string(),
        }
    }

    fn save_settings(&mut self, cx: &mut Context<Self>) {
        let writer = json!({
            "format": FORMATS[self.format].id,
            "author": self.author.read(cx).text(),
            "writingTitles": self.writing_titles,
            "scriptTitles": self.script_titles,
            "sceneSeparator": self.separator.read(cx).text(),
            "manuscriptFormat": self.manuscript_format,
            "chapterPageBreaks": self.chapter_page_breaks,
            "tableOfContents": self.table_of_contents,
            "runningHead": self.running_head,
            "pageSize": self.page_size,
            "chapterHeading": self.heading_template(cx),
            "excludeStatuses": self.exclude_statuses,
        });
        cx.update_global::<Store, _>(|store, _| store.set(SETTINGS_KEY, writer.to_string()));
        self.save_book(cx);
    }

    fn scope(&self) -> Option<&Scope> {
        self.scopes.get(self.scope)
    }

    fn binder(&self) -> Option<String> {
        let scope = self.scope().filter(|s| !s.file)?;
        Some(memoire_core::name::top(&scope.path).to_string())
    }

    fn book_settings(&self, binder: &str, cx: &App) -> Value {
        let prefix = format!("{binder}/");
        let relative = |p: &str| p.strip_prefix(&prefix).map(str::to_string);
        let mut book = Map::new();
        book.insert("version".into(), 1.into());
        if self.scope().is_some_and(|s| s.path == binder) {
            book.insert("title".into(), self.title.read(cx).text().into());
        }
        book.insert("writingTitles".into(), self.writing_titles.into());
        book.insert(
            "sceneSeparator".into(),
            self.separator.read(cx).text().into(),
        );
        book.insert("chapterPageBreaks".into(), self.chapter_page_breaks.into());
        book.insert("chapterHeading".into(), self.heading_template(cx).into());
        book.insert("tableOfContents".into(), self.table_of_contents.into());
        book.insert("excludeStatuses".into(), json!(self.exclude_statuses));
        let mut excluded: Vec<_> = self.excluded.iter().filter_map(|p| relative(p)).collect();
        excluded.sort();
        book.insert("excluded".into(), json!(excluded));
        let matter: Map<String, Value> = MATTER
            .iter()
            .zip(&self.matter)
            .zip(&self.matter_text)
            .map(|(((kind, ..), slot), text)| {
                (
                    kind.to_string(),
                    json!({
                        "enabled": slot.enabled,
                        "text": text.read(cx).text(),
                        "name": relative(&slot.name).unwrap_or_default(),
                    }),
                )
            })
            .collect();
        book.insert("matter".into(), Value::Object(matter));
        Value::Object(book)
    }

    fn save_book(&mut self, cx: &mut Context<Self>) {
        let Some(binder) = self.binder() else { return };
        if self.loaded_binder.as_deref() != Some(binder.as_str()) {
            return;
        }
        let settings = self.book_settings(&binder, cx);
        let snapshot = settings.to_string();
        if snapshot == self.book_snapshot {
            return;
        }
        self.book_snapshot = snapshot;
        if let Err(error) =
            memoire_core::export::write_compile_settings(&self.content_dir, &binder, &settings)
        {
            eprintln!("memoire-gpui: couldn't save export settings: {error}");
        }
    }

    fn load_book(&mut self, binder: &str, cx: &mut Context<Self>) {
        self.matter = vec![MatterSlot::default(); MATTER.len()];
        self.excluded.clear();
        self.loaded_binder = None;
        let saved = match memoire_core::export::read_compile_settings(&self.content_dir, binder) {
            Ok(Some(json)) => serde_json::from_str::<Value>(&json).unwrap_or_default(),
            Ok(None) => Value::Null,
            Err(error) => {
                eprintln!("memoire-gpui: couldn't read export settings: {error}");
                Value::Null
            }
        };
        let absolute = |p: &str| format!("{binder}/{p}");
        if let Some(title) = saved["title"].as_str().filter(|t| !t.trim().is_empty())
            && self.scope().is_some_and(|s| s.path == binder)
        {
            self.title.update(cx, |f, cx| f.set_text(title, cx));
        }
        if let Some(on) = saved["writingTitles"].as_bool() {
            self.writing_titles = on;
        }
        if let Some(separator) = saved["sceneSeparator"].as_str() {
            self.separator.update(cx, |f, cx| f.set_text(separator, cx));
        }
        if let Some(on) = saved["chapterPageBreaks"].as_bool() {
            self.chapter_page_breaks = on;
        }
        if let Some(on) = saved["tableOfContents"].as_bool() {
            self.table_of_contents = on;
        }
        if let Some(template) = saved["chapterHeading"].as_str() {
            self.set_heading_template(template, cx);
        }
        if let Some(list) = saved["excludeStatuses"].as_array() {
            self.exclude_statuses = strings(list);
        }
        if let Some(list) = saved["excluded"].as_array() {
            self.excluded = strings(list).iter().map(|p| absolute(p)).collect();
        }
        for (i, (kind, ..)) in MATTER.iter().enumerate() {
            let page = &saved["matter"][kind];
            let text = page["text"].as_str().unwrap_or_default().to_string();
            self.matter_text[i].update(cx, |f, cx| f.set_text(&text, cx));
            let slot = &mut self.matter[i];
            if page.is_object() {
                slot.enabled = page["enabled"] == true;
                slot.name = page["name"]
                    .as_str()
                    .filter(|n| !n.is_empty())
                    .map(&absolute)
                    .unwrap_or_default();
            }
        }
        self.loaded_binder = Some(binder.to_string());
        self.book_snapshot = self.book_settings(binder, cx).to_string();
    }

    fn enter_scope(&mut self, first: bool, library: &Library, cx: &mut Context<Self>) {
        let Some(scope) = self.scope() else { return };
        let (path, file) = (scope.path.clone(), scope.file);
        if first {
            self.title
                .update(cx, |f, cx| f.set_text(&book_title(library, &path), cx));
        }
        self.outline.clear();
        self.status_of.clear();
        self.screenplays.clear();
        if file {
            let script = library
                .writings
                .iter()
                .find(|w| w.name == path)
                .and_then(|w| memoire_core::disk::read_to_string(&w.path).ok())
                .is_some_and(|text| memoire_core::export::is_screenplay(&text));
            if script {
                self.screenplays.insert(path);
            }
            return;
        }
        let binder = memoire_core::name::top(&path).to_string();
        if self.loaded_binder.as_deref() != Some(binder.as_str()) {
            self.load_book(&binder, cx);
        }
        let mut texts = HashMap::new();
        let prefix = format!("{path}/");
        for writing in &library.writings {
            if writing.name.starts_with(&prefix)
                && let Ok(text) = memoire_core::disk::read_to_string(&writing.path)
            {
                texts.insert(writing.name.clone(), text);
            }
        }
        let folders = memoire_core::library::list_folders(&self.content_dir).unwrap_or_default();
        self.outline = manuscript::outline(
            library.writings.iter().map(|w| w.name.as_str()),
            folders.iter().map(String::as_str),
            &path,
            |name| match texts.get(name) {
                Some(text) => memoire_core::export::front_matter_value(text, "order"),
                None => library.order_of(name),
            },
            |name| library.title_of(name),
        );
        self.screenplays = texts
            .iter()
            .filter(|(_, text)| memoire_core::export::is_screenplay(text))
            .map(|(name, _)| name.clone())
            .collect();
        self.status_of = texts
            .iter()
            .filter_map(|(name, text)| {
                let status = memoire_core::export::front_matter_value(text, "status")?;
                let status = status.trim();
                (!status.is_empty()).then(|| (name.clone(), status.to_string()))
            })
            .collect();
    }

    fn choose_scope(&mut self, index: usize, library: &Library, cx: &mut Context<Self>) {
        let previous = self.scope().map(|s| book_title(library, &s.path));
        self.save_book(cx);
        self.scope = index;
        if previous.as_deref() == Some(self.title.read(cx).text())
            && let Some(scope) = self.scope()
        {
            let title = book_title(library, &scope.path);
            self.title.update(cx, |f, cx| f.set_text(&title, cx));
        }
        self.enter_scope(false, library, cx);
    }

    fn matter_use(&self) -> HashMap<&str, &'static str> {
        MATTER
            .iter()
            .zip(&self.matter)
            .filter(|(_, slot)| slot.enabled && !slot.name.is_empty())
            .map(|((_, _, label, _), slot)| (slot.name.as_str(), *label))
            .collect()
    }

    fn is_left_out(&self, path: &str, matter_use: &HashMap<&str, &str>) -> bool {
        if manuscript::is_excluded(path, &self.excluded) || matter_use.contains_key(path) {
            return true;
        }
        self.status_of
            .get(path)
            .is_some_and(|s| self.exclude_statuses.contains(&s.to_lowercase()))
    }

    fn counts(&self) -> (usize, usize) {
        let matter_use = self.matter_use();
        let files: Vec<_> = self.outline.iter().filter(|e| !e.folder).collect();
        let included = files
            .iter()
            .filter(|e| !self.is_left_out(&e.path, &matter_use))
            .count();
        (included, files.len())
    }

    fn toggle_excluded(&mut self, path: &str) {
        if !self.excluded.remove(path) {
            self.excluded.insert(path.to_string());
        }
    }

    fn single(&self) -> bool {
        self.scope().is_some_and(|s| s.file)
    }

    fn is_script(&self) -> bool {
        if self.single() {
            return !self.screenplays.is_empty();
        }
        let matter_use = self.matter_use();
        let mut included = self
            .outline
            .iter()
            .filter(|e| !e.folder && !self.is_left_out(&e.path, &matter_use))
            .peekable();
        included.peek().is_some() && included.all(|e| self.screenplays.contains(&e.path))
    }

    fn format_shown(&self, index: usize) -> &'static Format {
        let format = &FORMATS[index];
        if format.id == FOUNTAIN.id && self.is_script() {
            &FOUNTAIN
        } else {
            format
        }
    }

    fn has_contents(&self) -> bool {
        matches!(FORMATS[self.format].id, "docx" | "pdf" | "epub")
    }

    fn has_running_head(&self) -> bool {
        matches!(FORMATS[self.format].id, "docx" | "pdf")
    }

    fn request(&self, cx: &App) -> Option<ExportRequest> {
        let scope = self.scope()?;
        let dir = !scope.file;
        let items = if scope.file {
            vec![ExportItem::Document {
                name: scope.path.clone(),
                title: None,
            }]
        } else {
            let mut excluded = self.excluded.clone();
            excluded.extend(
                self.matter_use()
                    .keys()
                    .map(std::string::ToString::to_string),
            );
            let titles = if self.is_script() {
                self.script_titles
            } else {
                self.writing_titles
            };
            manuscript::items(&self.outline, titles, &excluded)
        };
        let matter = |front: bool| -> Vec<MatterItem> {
            if !dir {
                return Vec::new();
            }
            MATTER
                .iter()
                .zip(&self.matter)
                .zip(&self.matter_text)
                .filter(|(((_, f, ..), slot), _)| *f == front && slot.enabled)
                .map(|(((kind, ..), slot), text)| MatterItem {
                    kind: matter_kind(kind),
                    text: text.read(cx).text().to_string(),
                    name: (!slot.name.is_empty()).then(|| slot.name.clone()),
                })
                .collect()
        };
        Some(ExportRequest {
            format: FORMATS[self.format].format,
            title: self.title.read(cx).text().trim().to_string(),
            author: self.author.read(cx).text().trim().to_string(),
            front_matter: matter(true),
            back_matter: matter(false),
            items,
            scene_separator: self.separator.read(cx).text().to_string(),
            manuscript_format: self.manuscript_format,
            chapter_page_breaks: self.chapter_page_breaks,
            page_size: if self.page_size == "letter" {
                PageSize::Letter
            } else {
                PageSize::A4
            },
            lang: Some(language()),
            chapter_heading: if dir {
                self.heading_template(cx)
            } else {
                String::new()
            },
            exclude_statuses: if dir {
                self.exclude_statuses.clone()
            } else {
                Vec::new()
            },
            table_of_contents: dir && self.has_contents() && self.table_of_contents,
            running_head: self.has_running_head() && self.running_head,
        })
    }

    fn run_export(&mut self, cx: &mut Context<Self>) {
        if matches!(self.status, Status::Busy) {
            return;
        }
        let Some(request) = self.request(cx) else {
            return;
        };
        let has_document = request
            .items
            .iter()
            .any(|item| matches!(item, ExportItem::Document { .. }));
        if !has_document {
            self.status = Status::Failed(if self.outline.iter().any(|e| !e.folder) {
                "Nothing to export: everything in this folder is left out.".into()
            } else {
                "Nothing to export: this folder has no writings in it yet.".into()
            });
            cx.notify();
            return;
        }
        self.save_settings(cx);
        self.menu = None;
        self.status = Status::Busy;
        cx.notify();
        let content_dir = self.content_dir.clone();
        let task = cx.background_spawn(async move {
            let out_dir = crate::files::export_dir()?;
            memoire_core::export::export(&request, &content_dir, &out_dir)
                .map_err(|error| error.to_string())
        });
        cx.spawn(async move |dialog, cx| {
            let result = task.await;
            dialog
                .update(cx, |dialog, cx| {
                    dialog.status = match result {
                        Ok(path) => {
                            crate::files::deliver(&path);
                            Status::Done(path)
                        }
                        Err(error) => Status::Failed(format!("Export failed: {error}")),
                    };
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.close(cx);
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if matches!(self.status, Status::Busy) {
            return;
        }
        self.save_settings(cx);
        cx.emit(ExportEvent::Close);
    }

    fn field_event(
        &mut self,
        field: &Entity<TextField>,
        event: &FieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FieldEvent::Submit => self.run_export(cx),
            FieldEvent::Cancel => self.close(cx),
            FieldEvent::Next => {
                let mut fields = vec![self.title.clone(), self.author.clone()];
                if !self.single() && !self.is_script() {
                    if self.heading.is_none() {
                        fields.push(self.custom_heading.clone());
                    }
                    fields.push(self.separator.clone());
                }
                let at = fields.iter().position(|f| f == field).unwrap_or(0);
                let next = &fields[(at + 1) % fields.len()];
                next.focus_handle(cx).focus(window, cx);
            }
            FieldEvent::Changed => cx.notify(),
            FieldEvent::Up | FieldEvent::Down => {}
        }
    }

    fn select(
        &self,
        menu: Menu,
        label: String,
        options: Vec<MenuOption>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors();
        let open = self.menu == Some(menu);
        let trigger = div()
            .id(SharedString::from(format!("select-{}", menu_key(menu))))
            .flex()
            .items_center()
            .gap(px(4.))
            .h(px(theme.layout().field_height))
            .max_w(px(260.))
            .pl(px(10.))
            .pr(px(8.))
            .rounded(px(theme.layout().radius_field))
            .sunken(theme)
            .cursor_pointer()
            .text_size(px(13.))
            .child(div().min_w_0().truncate().child(label))
            .child(
                icon(IconName::ChevronDown, 14., 1.75)
                    .flex_none()
                    .text_color(c.muted_foreground),
            )
            .on_click(cx.listener(move |dialog, _, _, cx| {
                dialog.menu = if dialog.menu == Some(menu) {
                    None
                } else {
                    Some(menu)
                };
                cx.notify();
            }));
        let list = open.then(|| {
            let fill = c.fill;
            let mut list = div()
                .id(SharedString::from(format!("menu-{}", menu_key(menu))))
                .occlude()
                .on_mouse_down_out(cx.listener(|dialog, _, _, cx| {
                    dialog.menu = None;
                    cx.notify();
                }))
                .min_w(px(200.))
                .max_w(px(360.))
                .max_h(px(320.))
                .overflow_y_scroll()
                .p(px(4.))
                .rounded(px(12.))
                .glass(theme);
            for (i, (text, chosen, action)) in options.into_iter().enumerate() {
                list =
                    list.child(
                        div()
                            .id(i)
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .h(px(30.))
                            .px(px(8.))
                            .rounded(px(6.))
                            .text_size(px(13.))
                            .hover(move |r| r.bg(fill))
                            .child(div().flex_1().min_w_0().truncate().child(text))
                            .children(chosen.then(|| {
                                icon(IconName::Check, 14., 2.).text_color(c.muted_foreground)
                            }))
                            .on_click(cx.listener(move |dialog, _, _, cx| {
                                dialog.menu = None;
                                action(dialog, cx);
                                cx.notify();
                            })),
                    );
            }
            deferred(anchored().offset(point(px(0.), px(4.))).child(list)).with_priority(1)
        });
        div()
            .flex_none()
            .child(trigger)
            .children(list)
            .into_any_element()
    }

    fn check_row(
        id: &'static str,
        on: bool,
        label: &str,
        hint: Option<String>,
        toggle: fn(&mut Self),
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        inset_row(theme)
            .id(id)
            .cursor_pointer()
            .when(hint.is_some(), gpui::Styled::items_start)
            .child(checkbox(on, theme).when(hint.is_some(), |b| b.mt(px(2.))))
            .child(crate::ui::row_label(
                theme,
                label.to_string(),
                hint.as_deref(),
            ))
            .on_click(cx.listener(move |dialog, _, _, cx| {
                toggle(dialog);
                cx.notify();
            }))
            .into_any_element()
    }

    fn field_row(label: &str, field: &Entity<TextField>, width: f32, theme: &Theme) -> AnyElement {
        inset_row(theme)
            .child(div().flex_1().min_w_0().child(label.to_string()))
            .child(field_box(field, width, theme))
            .into_any_element()
    }

    fn render_options(
        &self,
        library: &Rc<Library>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors();
        let single = self.single();
        let script = self.is_script();

        let scope_options = self
            .scopes
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let library = library.clone();
                (
                    s.label.clone(),
                    i == self.scope,
                    Box::new(move |d: &mut Self, cx: &mut Context<Self>| {
                        d.choose_scope(i, &library, cx);
                    }) as MenuAction,
                )
            })
            .collect();
        let scope_label = self.scope().map(|s| s.label.clone()).unwrap_or_default();
        let what = inset_group(
            theme,
            [inset_row(theme)
                .child(div().flex_1().child("Export"))
                .child(self.select(Menu::Scope, scope_label, scope_options, theme, cx))
                .into_any_element()],
        );

        let mut tiles = div().grid().grid_cols(5).gap(px(2.)).p(px(4.));
        for i in 0..FORMATS.len() {
            let f = self.format_shown(i);
            let on = i == self.format;
            let fill = c.fill;
            tiles = tiles.child(
                div()
                    .id(f.id)
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(if on { c.foreground } else { c.muted_foreground })
                    .when(on, |t| {
                        t.bg(c.paper).shadow(vec![shadow(
                            0.,
                            1.,
                            2.,
                            0.,
                            mix(gpui::black(), 9.),
                            false,
                        )])
                    })
                    .when(!on, |t| t.hover(move |t| t.bg(fill)))
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .justify_center()
                            .w(px(30.))
                            .h(px(38.))
                            .pb(px(4.))
                            .rounded(px(4.))
                            .bg(rgb(f.tint))
                            .text_size(px(8.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(gpui::white())
                            .child(f.tag),
                    )
                    .child(f.label)
                    .on_click(cx.listener(move |d, _, _, cx| {
                        d.format = i;
                        cx.notify();
                    })),
            );
        }
        let format = div()
            .child(inset_group(theme, [tiles.into_any_element()]))
            .child(
                div()
                    .mt(px(6.))
                    .mx(px(2.))
                    .meta(theme)
                    .child(self.format_shown(self.format).hint),
            );

        let book = inset_group(
            theme,
            [
                Self::field_row("Title", &self.title, 220., theme),
                Self::field_row("Author", &self.author, 220., theme),
            ],
        );

        let mut sections = vec![
            section("What", what.into_any_element(), theme),
            section("Format", format.into_any_element(), theme),
            section(
                if script { "Title page" } else { "Book" },
                book.into_any_element(),
                theme,
            ),
        ];

        if !single && script {
            let rows = vec![
                Self::check_row(
                    "script-titles",
                    self.script_titles,
                    "Use writing titles as headings",
                    Some("Leave this off when each writing is a scene of one script.".into()),
                    |d| d.script_titles = !d.script_titles,
                    theme,
                    cx,
                ),
                Self::check_row(
                    "page-breaks",
                    self.chapter_page_breaks,
                    "Start each top-level folder on a new page",
                    None,
                    |d| d.chapter_page_breaks = !d.chapter_page_breaks,
                    theme,
                    cx,
                ),
            ];
            sections.push(section(
                "Script",
                inset_group(theme, rows).into_any_element(),
                theme,
            ));
        } else if !single {
            let heading_label = match self.heading {
                Some(i) => HEADING_PRESETS[i].1.to_string(),
                None => "Custom…".to_string(),
            };
            let mut heading_options: Vec<MenuOption> = HEADING_PRESETS
                .iter()
                .enumerate()
                .map(|(i, (_, label))| {
                    (
                        label.to_string(),
                        self.heading == Some(i),
                        Box::new(move |d: &mut Self, _: &mut Context<Self>| d.heading = Some(i))
                            as MenuAction,
                    )
                })
                .collect();
            heading_options.push((
                "Custom…".into(),
                self.heading.is_none(),
                Box::new(|d: &mut Self, _: &mut Context<Self>| d.heading = None),
            ));
            let template = self.heading_template(cx);
            let mut rows = vec![
                inset_row(theme)
                    .child(crate::ui::row_label(
                        theme,
                        "Chapter headings",
                        (!template.is_empty()).then_some(
                            "Innermost folders are chapters, or each writing if there are no folders.",
                        ),
                    ))
                    .child(self.select(Menu::Heading, heading_label, heading_options, theme, cx))
                    .into_any_element(),
            ];
            if self.heading.is_none() {
                rows.push(
                    inset_row(theme)
                        .flex_col()
                        .items_stretch()
                        .gap(px(4.))
                        .child(field_box(&self.custom_heading, 0., theme))
                        .child(
                            div().meta(theme).child(
                                "{n} 3, {word} Three, {roman} III, {title} the folder name.",
                            ),
                        )
                        .into_any_element(),
                );
            }
            rows.push(Self::check_row(
                "writing-titles",
                self.writing_titles,
                "Use writing titles as headings",
                None,
                |d| d.writing_titles = !d.writing_titles,
                theme,
                cx,
            ));
            rows.push(Self::check_row(
                "page-breaks",
                self.chapter_page_breaks,
                "Start each top-level folder on a new page",
                None,
                |d| d.chapter_page_breaks = !d.chapter_page_breaks,
                theme,
                cx,
            ));
            if self.has_contents() {
                rows.push(Self::check_row(
                    "toc",
                    self.table_of_contents,
                    "Table of contents after the title page",
                    None,
                    |d| d.table_of_contents = !d.table_of_contents,
                    theme,
                    cx,
                ));
            }
            rows.push(Self::field_row(
                "Between writings",
                &self.separator,
                120.,
                theme,
            ));
            sections.push(section(
                "Chapters",
                inset_group(theme, rows).into_any_element(),
                theme,
            ));
        }

        if self.has_running_head() {
            let mut rows = Vec::new();
            if script || FORMATS[self.format].id == "pdf" {
                let options = [("a4", "A4"), ("letter", "US Letter")]
                    .into_iter()
                    .map(|(id, label)| {
                        (
                            label.to_string(),
                            self.page_size == id,
                            Box::new(move |d: &mut Self, _: &mut Context<Self>| d.page_size = id)
                                as MenuAction,
                        )
                    })
                    .collect();
                let label = if self.page_size == "letter" {
                    "US Letter"
                } else {
                    "A4"
                };
                rows.push(
                    inset_row(theme)
                        .child(div().flex_1().child("Page size"))
                        .child(self.select(Menu::PageSize, label.into(), options, theme, cx))
                        .into_any_element(),
                );
            }
            if !script {
                rows.push(Self::check_row(
                    "manuscript",
                    self.manuscript_format,
                    "Standard manuscript format",
                    Some("Times New Roman 12pt, double spaced, indented paragraphs.".into()),
                    |d| d.manuscript_format = !d.manuscript_format,
                    theme,
                    cx,
                ));
                let author = self.author.read(cx).text().trim().to_string();
                let title = self.title.read(cx).text().trim().to_string();
                let head = [
                    author.split_whitespace().last().unwrap_or("").to_string(),
                    title.to_uppercase(),
                ]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" / ");
                let hint = if head.is_empty() {
                    "Page number at the top of each page.".to_string()
                } else {
                    format!("{head} / page at the top of each page.")
                };
                rows.push(Self::check_row(
                    "running-head",
                    self.running_head,
                    "Running head",
                    Some(hint),
                    |d| d.running_head = !d.running_head,
                    theme,
                    cx,
                ));
            }
            sections.push(section(
                "Page",
                inset_group(theme, rows).into_any_element(),
                theme,
            ));
        }

        div()
            .id("export-options")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(16.))
            .children(sections)
            .into_any_element()
    }

    fn render_contents(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let (included, total) = self.counts();
        let matter_count = self.matter.iter().filter(|m| m.enabled).count();
        let mut tabs = segmented(theme).w_full();
        for (panel, label, detail) in [
            (Panel::Contents, "Contents", format!("{included}/{total}")),
            (
                Panel::Matter,
                "Front & back matter",
                if matter_count > 0 {
                    matter_count.to_string()
                } else {
                    String::new()
                },
            ),
        ] {
            tabs = tabs.child(
                seg_button(label, self.panel == panel, theme)
                    .flex_1()
                    .child(label)
                    .child(div().text_color(c.muted_foreground).child(detail))
                    .on_click(cx.listener(move |d, _, _, cx| {
                        d.panel = panel;
                        cx.notify();
                    })),
            );
        }
        let body = match self.panel {
            Panel::Contents => self.render_outline(theme, cx),
            Panel::Matter => self.render_matter(theme, cx),
        };
        div()
            .w(px(340.))
            .flex_none()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(12.))
            .rounded(px(theme.layout().radius_group))
            .bg(c.card)
            .border_1()
            .border_color(c.hair)
            .child(tabs)
            .child(body)
            .into_any_element()
    }

    fn render_outline(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let mut statuses: Vec<(String, String, usize)> = Vec::new();
        for status in self.status_of.values() {
            let key = status.to_lowercase();
            match statuses.iter_mut().find(|(k, ..)| *k == key) {
                Some(entry) => entry.2 += 1,
                None => statuses.push((key, status.clone(), 1)),
            }
        }
        statuses.sort();
        let filter = (!statuses.is_empty()).then(|| {
            let mut chips = div().flex().flex_wrap().gap(px(4.));
            for (key, label, count) in statuses {
                let on = self.exclude_statuses.contains(&key);
                chips = chips.child(
                    crate::ui::chip(SharedString::from(format!("status-{key}")), on, theme)
                        .when(on, |chip| {
                            chip.font_weight(FontWeight::MEDIUM)
                                .child(div().flex_none().size(px(6.)).rounded_full().bg(c.primary))
                        })
                        .when(!on, |chip| chip.text_color(c.muted_foreground))
                        .child(label)
                        .child(div().opacity(0.6).child(count.to_string()))
                        .on_click(cx.listener(move |d, _, _, cx| {
                            if let Some(i) = d.exclude_statuses.iter().position(|s| *s == key) {
                                d.exclude_statuses.remove(i);
                            } else {
                                d.exclude_statuses.push(key.clone());
                            }
                            cx.notify();
                        })),
                );
            }
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().meta(theme).child("Leave out writings marked"))
                .child(chips)
        });

        let matter_use = self.matter_use();
        let mut list = div()
            .id("export-outline")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(2.))
            .text_size(px(13.));
        for entry in &self.outline {
            let parent = memoire_core::name::dir(&entry.path);
            let parent_out = manuscript::is_excluded(parent, &self.excluded);
            let own_out = self.excluded.contains(&entry.path);
            let status_out = !entry.folder
                && !parent_out
                && !own_out
                && self.is_left_out(&entry.path, &matter_use);
            let note = if entry.folder {
                None
            } else {
                matter_use
                    .get(entry.path.as_str())
                    .map(|page| format!("Used as {page}"))
                    .or_else(|| self.status_of.get(&entry.path).cloned())
            };
            let path = entry.path.clone();
            list = list.child(
                div()
                    .id(SharedString::from(format!("entry-{}", entry.path)))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .py(px(2.))
                    .pl(px((entry.depth as f32 - 1.) * 16.))
                    .when(parent_out || status_out, |r| r.opacity(0.5))
                    .when(!parent_out, |r| {
                        r.cursor_pointer().on_click(cx.listener(move |d, _, _, cx| {
                            d.toggle_excluded(&path);
                            cx.notify();
                        }))
                    })
                    .child(checkbox(!own_out, theme))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .when(entry.folder, |l| l.font_weight(FontWeight::MEDIUM))
                            .child(entry.label.clone()),
                    )
                    .children(note.map(|note| {
                        div()
                            .ml_auto()
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(c.muted_foreground)
                            .child(note)
                    })),
            );
        }
        if self.outline.is_empty() {
            list = list.child(
                div()
                    .meta(theme)
                    .child("This folder has no writings in it yet."),
            );
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(12.))
            .children(filter)
            .child(list)
            .into_any_element()
    }

    fn render_matter(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let files: Vec<(String, String)> = self
            .outline
            .iter()
            .filter(|e| !e.folder)
            .map(|e| (e.path.clone(), e.label.clone()))
            .collect();
        let mut body = div()
            .id("export-matter")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(div().meta(theme).child(
                "Pages before and after the chapters, each on its own. Write them here or use a writing from the binder; {year}, {author} and {title} are filled in.",
            ));
        for front in [true, false] {
            body = body.child(
                div()
                    .mt(px(4.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.muted_foreground)
                    .child(if front {
                        "Before the contents"
                    } else {
                        "After the last chapter"
                    }),
            );
            for (i, ((_, place, label, _), slot)) in MATTER.iter().zip(&self.matter).enumerate() {
                if *place != front {
                    continue;
                }
                let toggle = div()
                    .id(SharedString::from(format!("matter-{i}")))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor_pointer()
                    .child(checkbox(slot.enabled, theme))
                    .child(label.to_string())
                    .on_click(cx.listener(move |d, _, window, cx| {
                        let slot = &mut d.matter[i];
                        slot.enabled = !slot.enabled;
                        let (enabled, from_writing) = (slot.enabled, !slot.name.is_empty());
                        let field = d.matter_text[i].clone();
                        if enabled && !from_writing {
                            if i == 0 && field.read(cx).text().is_empty() {
                                field.update(cx, |f, cx| f.set_text(MATTER[0].3, cx));
                            }
                            field.focus_handle(cx).focus(window, cx);
                        }
                        cx.notify();
                    }));
                let source = slot.enabled.then(|| {
                    let mut options: Vec<MenuOption> = vec![(
                        "Write here".into(),
                        slot.name.is_empty(),
                        Box::new(move |d: &mut Self, _: &mut Context<Self>| {
                            d.matter[i].name.clear();
                        }),
                    )];
                    for (path, label) in &files {
                        let path = path.clone();
                        options.push((
                            label.clone(),
                            slot.name == path,
                            Box::new(move |d: &mut Self, _: &mut Context<Self>| {
                                d.matter[i].name = path.clone();
                            }),
                        ));
                    }
                    let current = files
                        .iter()
                        .find(|(p, _)| *p == slot.name)
                        .map_or("Write here".to_string(), |(_, l)| l.clone());
                    self.select(Menu::Matter(i), current, options, theme, cx)
                });
                let text = (slot.enabled && slot.name.is_empty()).then(|| {
                    div()
                        .p(px(8.))
                        .rounded(px(6.))
                        .bg(c.fill)
                        .text_size(px(13.))
                        .line_height(px(13. * 1.45))
                        .child(self.matter_text[i].clone())
                });
                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .text_size(px(13.))
                                .child(toggle)
                                .children(source),
                        )
                        .children(text),
                );
            }
        }
        body.into_any_element()
    }
}

impl Focusable for ExportDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ExportDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let library = self.library.clone();
        let theme = theme::theme(cx);
        let c = theme.colors();
        let show_contents = !self.single() && !self.outline.is_empty();
        let busy = matches!(self.status, Status::Busy);
        let (included, total) = self.counts();

        let header =
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(17.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Export"),
                )
                .child(div().meta(&theme).child(
                    "Combine writings into one file for sharing, submitting, or publishing.",
                ));

        let footer: AnyElement = match &self.status {
            Status::Done(path) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let folder = path
                    .parent()
                    .and_then(|p| p.file_name())
                    .map_or("your home folder".into(), |n| {
                        n.to_string_lossy().into_owned()
                    });
                let reveal = path.clone();
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(icon(IconName::Check, 16., 2.).text_color(c.success))
                            .child(div().truncate().child(if crate::files::CAN_REVEAL {
                                format!("Exported “{name}” to {folder}.")
                            } else {
                                format!("Downloaded “{name}”.")
                            })),
                    )
                    .when(crate::files::CAN_REVEAL, |row| {
                        row.child(
                            button(
                                "show",
                                None,
                                "Show in folder",
                                ButtonKind::Secondary,
                                true,
                                &theme,
                            )
                            .on_click(move |_, _, cx| cx.reveal_path(&reveal)),
                        )
                    })
                    .child(
                        button("done", None, "Done", ButtonKind::Primary, true, &theme)
                            .on_click(cx.listener(|d, _, _, cx| d.close(cx))),
                    )
                    .into_any_element()
            }
            _ => {
                let message = match &self.status {
                    Status::Failed(error) => Some(
                        div()
                            .min_w_0()
                            .text_color(c.destructive)
                            .child(error.clone()),
                    ),
                    _ if !self.single() && total > 0 => Some(
                        div()
                            .meta(&theme)
                            .child(format!("{included} of {total} writings")),
                    ),
                    _ => None,
                };
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().children(message))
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
                            "export",
                            None,
                            if busy { "Exporting…" } else { "Export" },
                            ButtonKind::Primary,
                            !busy && !self.scopes.is_empty(),
                            &theme,
                        )
                        .on_click(cx.listener(|d, _, _, cx| d.run_export(cx))),
                    )
                    .into_any_element()
            }
        };

        let body: AnyElement = if self.scopes.is_empty() {
            div()
                .text_color(c.muted_foreground)
                .child("Nothing to export yet. Write something first, or put this writing in a binder to export several together.")
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .gap(px(24.))
                .child(self.render_options(&library, &theme, cx))
                .children(show_contents.then(|| self.render_contents(&theme, cx)))
                .into_any_element()
        };

        let height = (window.viewport_size().height * 0.85).min(px(760.));
        div()
            .id("export-dialog")
            .key_context("ExportDialog")
            .track_focus(&self.focus)
            .occlude()
            .on_action(cx.listener(|d, _: &crate::shell::Escape, _, cx| {
                if d.menu.take().is_none() {
                    d.close(cx);
                }
                cx.notify();
            }))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w(px(if show_contents { 820. } else { 460. }))
            .max_w_full()
            .when(show_contents, |d| d.h(height))
            .max_h(height)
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

fn menu_key(menu: Menu) -> String {
    match menu {
        Menu::Scope => "scope".into(),
        Menu::Heading => "heading".into(),
        Menu::PageSize => "page-size".into(),
        Menu::Matter(i) => format!("matter-{i}"),
    }
}

fn book_title(library: &Library, path: &str) -> String {
    let title = library.title_of(path);
    if memoire_core::titles::is_untitled(&title) {
        String::new()
    } else {
        title
    }
}

fn section(label: &'static str, content: AnyElement, theme: &Theme) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .mb(px(6.))
                .ml(px(2.))
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.colors().muted_foreground)
                .child(label),
        )
        .child(content)
        .into_any_element()
}

fn field_box(field: &Entity<TextField>, width: f32, theme: &Theme) -> AnyElement {
    crate::ui::field_well(field, theme)
        .h(px(26.))
        .when(width > 0., |b| b.w(px(width)).flex_none())
        .into_any_element()
}

fn matter_kind(id: &str) -> MatterKind {
    match id {
        "copyright" => MatterKind::Copyright,
        "dedication" => MatterKind::Dedication,
        "epigraph" => MatterKind::Epigraph,
        "foreword" => MatterKind::Foreword,
        "afterword" => MatterKind::Afterword,
        "acknowledgments" => MatterKind::Acknowledgments,
        _ => MatterKind::AboutTheAuthor,
    }
}

fn strings(list: &[Value]) -> Vec<String> {
    list.iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

fn default_page_size() -> &'static str {
    let lang = std::env::var("LC_ALL")
        .or_else(|_| std::env::var("LC_PAPER"))
        .or_else(|_| std::env::var("LANG"))
        .unwrap_or_default();
    let region = lang
        .split(['.', '@'])
        .next()
        .and_then(|l| l.split(['_', '-']).nth(1))
        .unwrap_or("");
    if matches!(region, "US" | "CA") {
        "letter"
    } else {
        "a4"
    }
}

fn language() -> String {
    let lang = std::env::var("LANG").unwrap_or_default();
    let code = lang
        .split(['_', '-', '.'])
        .next()
        .unwrap_or("")
        .to_lowercase();
    if code.is_empty() || code == "c" || code == "posix" {
        "en".into()
    } else {
        code
    }
}
