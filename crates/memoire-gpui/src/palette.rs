//! The command menu, ⌘K from anywhere: go to a writing, find
//! one by what's in it, make a new one, or run one of the open writing's
//! commands. The shell owns it and carries out what is chosen.

use gpui::{
    AnyElement, App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla,
    InteractiveElement, IntoElement, ParentElement, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, Window, div, prelude::*, px,
};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use crate::icons::{IconName, icon};
use crate::library::{self, Library};
use crate::store::Store;
use crate::theme::{self, Theme};
use crate::ui::Chrome;
use crate::ui::field::{FieldEvent, TextField};

const RECENT_LIMIT: usize = 8;
const TITLE_LIMIT: usize = 40;
const CONTENT_LIMIT: usize = 8;
const MIN_CONTENT_QUERY: usize = 3;
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(180);

#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    Open(String),
    Create(String),
    NewWriting,
    NewScreenplay,
    GoHome,
    GoBack,
    GoForward,
    CloseWriting,
    Save,
    ToggleLibrary,
    ToggleBook,
    ToggleHistory,
    ToggleScene,
    #[cfg(feature = "desktop")]
    ToggleAssistant,
    #[cfg(feature = "desktop")]
    ReadAs(memoire_ai::Mode),
    ToggleFocusMode,
    ToggleSpellcheck,
    InsertImage,
    Find(bool),
    Trash,
    OpenTrash,
    OpenCodex,
    Settings,
    Shortcuts,
    Export,
    Import,
    Publish,
    #[cfg(feature = "desktop")]
    Update,
    Move {
        name: String,
        folder: bool,
        to: String,
    },
    SetStatus {
        name: String,
        status: String,
    },
}

pub enum Mode {
    Commands,
    Move { name: String, folder: bool },
    Status { name: String, current: String },
}

pub enum PaletteEvent {
    Chose(Choice),
    Close,
}

struct Row {
    group: &'static str,
    icon: IconName,
    label: String,
    detail: Option<String>,
    dot: Option<Hsla>,
    choice: Choice,
}

#[derive(Clone)]
struct Hit {
    name: String,
    preview: String,
}

pub struct Palette {
    mode: Mode,
    field: Entity<TextField>,
    library: Rc<Library>,
    open: Option<String>,
    target: String,
    selected: usize,
    scroll: ScrollHandle,
    hits: Vec<Hit>,
    hits_for: String,
    searching: bool,
    search: Option<Task<()>>,
    _field: Subscription,
}

impl EventEmitter<PaletteEvent> for Palette {}

impl Palette {
    pub fn new(
        library: Rc<Library>,
        open: Option<String>,
        binder: Option<String>,
        mode: Mode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = match &mode {
            Mode::Move { name, .. } => format!("Move “{}” to…", memoire_core::name::title(name)),
            Mode::Status { name, .. } => {
                format!("Status of “{}”…", memoire_core::name::title(name))
            }
            Mode::Commands if open.is_some() => "What would you like to do?".into(),
            Mode::Commands => "Go to a writing, or type a new title…".into(),
        };
        let field = cx.new(|cx| TextField::new(placeholder, cx));
        let subscription = cx.subscribe_in(&field, window, Self::field_event);
        let target = match &open {
            Some(name) => memoire_core::name::dir(name).to_string(),
            None => binder.unwrap_or_default(),
        };
        Self {
            mode,
            field,
            library,
            open,
            target,
            selected: 0,
            scroll: ScrollHandle::new(),
            hits: Vec::new(),
            hits_for: String::new(),
            searching: false,
            search: None,
            _field: subscription,
        }
    }

    pub fn target(&self) -> &str {
        &self.target
    }

    fn query(&self, cx: &App) -> String {
        self.field.read(cx).text().trim().to_string()
    }

    fn field_event(
        &mut self,
        _: &Entity<TextField>,
        event: &FieldEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FieldEvent::Changed => {
                self.selected = 0;
                self.scroll.scroll_to_item(0);
                self.search_contents(cx);
                cx.notify();
            }
            FieldEvent::Up | FieldEvent::Down => {
                let n = self.rows(cx).len();
                if n > 0 {
                    self.selected = if *event == FieldEvent::Down {
                        (self.selected + 1) % n
                    } else {
                        (self.selected + n - 1) % n
                    };
                    self.scroll.scroll_to_item(self.selected);
                    cx.notify();
                }
            }
            FieldEvent::Submit => {
                if let Some(row) = self.rows(cx).into_iter().nth(self.selected) {
                    cx.emit(PaletteEvent::Chose(row.choice));
                }
            }
            FieldEvent::Cancel => cx.emit(PaletteEvent::Close),
            FieldEvent::Next => {}
        }
    }

    fn search_contents(&mut self, cx: &mut Context<Self>) {
        let query = self.query(cx);
        if !matches!(self.mode, Mode::Commands) {
            return;
        }
        if query.chars().count() < MIN_CONTENT_QUERY {
            self.search = None;
            self.searching = false;
            self.hits.clear();
            return;
        }
        self.searching = true;
        let files: Vec<(String, PathBuf)> = self
            .library
            .writings
            .iter()
            .map(|w| (w.name.clone(), w.path.clone()))
            .collect();
        self.search = Some(cx.spawn(async move |palette, cx| {
            cx.background_executor().timer(SEARCH_DEBOUNCE).await;
            let term = query.clone();
            let hits = cx
                .background_executor()
                .spawn(async move { search(&term, files) })
                .await;
            let _ = palette.update(cx, |palette, cx| {
                palette.hits = hits;
                palette.hits_for = query;
                palette.searching = false;
                cx.notify();
            });
        }));
    }

    fn rows(&self, cx: &App) -> Vec<Row> {
        match &self.mode {
            Mode::Commands => self.command_rows(cx),
            Mode::Move { name, folder } => self.move_rows(name, *folder, cx),
            Mode::Status { name, current } => self.status_rows(name, current, cx),
        }
    }

    fn move_rows(&self, name: &str, folder: bool, cx: &App) -> Vec<Row> {
        let lower = self.query(cx).to_lowercase();
        let store = cx.global::<Store>();
        let colors = theme::theme(cx).colors();
        let here = memoire_core::name::dir(name);
        let inside = |dir: &str| folder && (dir == name || dir.starts_with(&format!("{name}/")));
        let mut dirs: Vec<&str> = self
            .library
            .folders
            .iter()
            .map(String::as_str)
            .filter(|dir| !inside(dir))
            .collect();
        dirs.sort_by_key(|dir| dir.to_lowercase());
        let mut rows = Vec::new();
        let mut place = |dir: &str, label: String, icon: IconName, dot: Option<Hsla>| {
            if !lower
                .split_whitespace()
                .all(|q| label.to_lowercase().contains(q) || dir.to_lowercase().contains(q))
            {
                return;
            }
            let detail = if dir == here {
                Some("already here".to_string())
            } else {
                dir.rsplit_once('/')
                    .map(|(parent, _)| parent.replace('/', " / "))
            };
            rows.push(Row {
                group: "Move to",
                icon,
                label,
                detail,
                dot,
                choice: Choice::Move {
                    name: name.to_string(),
                    folder,
                    to: dir.to_string(),
                },
            });
        };
        place("", "Top level".into(), IconName::House, None);
        for dir in dirs {
            let label = memoire_core::name::base(dir).to_string();
            let binder = memoire_core::name::top(dir);
            let dot = library::binder_colour(binder, store, colors).into();
            place(dir, label, IconName::Folder, Some(dot));
        }
        rows
    }

    fn status_rows(&self, name: &str, current: &str, cx: &App) -> Vec<Row> {
        let query = self.query(cx);
        let lower = query.to_lowercase();
        let colors = theme::theme(cx).colors();
        let row = |label: String, status: String, detail: Option<String>, dot| Row {
            group: "Status",
            icon: IconName::Circle,
            label,
            detail,
            dot,
            choice: Choice::SetStatus {
                name: name.to_string(),
                status,
            },
        };
        let mut rows: Vec<Row> = crate::scene::STATUS_PRESETS
            .iter()
            .filter(|p| p.to_lowercase().contains(&lower))
            .map(|p| {
                let detail = (*p == current).then(|| "now".to_string());
                let dot = Some(crate::scene::status_colour(p, colors));
                row(p.to_string(), p.to_string(), detail, dot)
            })
            .collect();
        let typed = sanitize_status(&query);
        let known = crate::scene::STATUS_PRESETS
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&typed));
        if !typed.is_empty() && !known {
            rows.push(row(format!("Set “{typed}”"), typed, None, None));
        }
        if !current.is_empty() && query.is_empty() {
            rows.push(row("No status".into(), String::new(), None, None));
        }
        rows
    }

    fn command_rows(&self, cx: &App) -> Vec<Row> {
        let query = self.query(cx);
        let lower = query.to_lowercase();
        let store = cx.global::<Store>();
        let colors = theme::theme(cx).colors();
        let mut rows = Vec::new();
        let matches = |words: &str| lower.split_whitespace().all(|q| words.contains(q));
        let screenplays = cx
            .try_global::<Store>()
            .is_some_and(super::store::Store::screenplays);

        if self.open.is_some() {
            let commands = [
                (
                    IconName::House,
                    "Close and go home",
                    "home leave close :q",
                    crate::keymap::hint(&crate::shell::GoHome, cx),
                    Choice::GoHome,
                ),
                (
                    IconName::ArrowLeft,
                    "Back to its folder",
                    "back folder binder up return",
                    crate::keymap::hint(&crate::shell::CloseWriting, cx),
                    Choice::CloseWriting,
                ),
                (
                    IconName::Save,
                    "Save now",
                    "save write :w",
                    crate::keymap::hint(&crate::editor::Save, cx),
                    Choice::Save,
                ),
                (
                    IconName::BookOpen,
                    "Manuscript or only this writing",
                    "manuscript book binder whole all scenes scrivenings zoom continuous",
                    crate::keymap::hint(&crate::shell::ToggleBook, cx),
                    Choice::ToggleBook,
                ),
                (
                    IconName::History,
                    "Show or hide history",
                    "history versions restore go back",
                    crate::keymap::hint(&crate::shell::ToggleHistory, cx),
                    Choice::ToggleHistory,
                ),
                (
                    IconName::TextSearch,
                    "Find in this writing",
                    "find search look for locate",
                    crate::keymap::hint(&crate::find_bar::OpenFind, cx),
                    Choice::Find(false),
                ),
                (
                    IconName::Replace,
                    "Find and replace",
                    "replace substitute change rename all",
                    crate::keymap::hint(&crate::find_bar::OpenReplace, cx),
                    Choice::Find(true),
                ),
                (
                    IconName::Image,
                    "Insert image…",
                    "image picture photo figure insert add",
                    None,
                    Choice::InsertImage,
                ),
                (
                    IconName::Focus,
                    "Focus mode",
                    "focus zen distraction free typewriter dim",
                    crate::keymap::hint(&crate::shell::ToggleFocusMode, cx),
                    Choice::ToggleFocusMode,
                ),
                (
                    IconName::SpellCheck,
                    if store.writing_flag("spellcheck", true) {
                        "Turn spellcheck off"
                    } else {
                        "Turn spellcheck on"
                    },
                    "spellcheck spelling dictionary typos",
                    None,
                    Choice::ToggleSpellcheck,
                ),
                (
                    IconName::PanelRight,
                    "Show or hide the scene panel",
                    "scene panel outline synopsis status backlinks",
                    crate::keymap::hint(&crate::shell::ToggleScene, cx),
                    Choice::ToggleScene,
                ),
                (
                    IconName::PanelLeft,
                    "Show or hide the library",
                    "library sidebar binders panel",
                    crate::keymap::hint(&crate::shell::ToggleLibrary, cx),
                    Choice::ToggleLibrary,
                ),
                (
                    IconName::Share,
                    "Export…",
                    "export compile word docx pdf epub html markdown",
                    crate::keymap::hint(&crate::shell::Export, cx),
                    Choice::Export,
                ),
            ];
            #[cfg(feature = "desktop")]
            let commands = commands.into_iter().chain(companion_commands(cx));
            for (glyph, label, words, keys, choice) in commands {
                if matches(&format!("{label} {words}").to_lowercase()) {
                    rows.push(Row {
                        group: "This writing",
                        icon: glyph,
                        label: label.into(),
                        detail: keys,
                        dot: None,
                        choice,
                    });
                }
            }
            if !query.is_empty() && matches("move to trash delete remove bin") {
                rows.push(Row {
                    group: "This writing",
                    icon: IconName::Trash2,
                    label: "Move to trash".into(),
                    detail: None,
                    dot: None,
                    choice: Choice::Trash,
                });
            }
        }
        for (icon, label, words, action, choice) in [
            (
                IconName::ArrowLeft,
                "Back",
                "go back previous place",
                &crate::shell::GoBack as &dyn gpui::Action,
                Choice::GoBack,
            ),
            (
                IconName::ArrowRight,
                "Forward",
                "go forward next place",
                &crate::shell::GoForward,
                Choice::GoForward,
            ),
        ] {
            if !query.is_empty() && matches(words) {
                rows.push(Row {
                    group: "Library",
                    icon,
                    label: label.into(),
                    detail: crate::keymap::hint(action, cx),
                    dot: None,
                    choice,
                });
            }
        }
        if !query.is_empty() && matches("recently deleted trash restore recover undo bin") {
            rows.push(Row {
                group: "Library",
                icon: IconName::Trash2,
                label: "Recently deleted".into(),
                detail: None,
                dot: None,
                choice: Choice::OpenTrash,
            });
        }

        if !query.is_empty()
            && matches("codex characters people places locations factions items world wiki")
        {
            rows.push(Row {
                group: "Library",
                icon: IconName::BookUser,
                label: "Codex".into(),
                detail: None,
                dot: None,
                choice: Choice::OpenCodex,
            });
        }

        if self.open.is_none()
            && !self.target.is_empty()
            && !query.is_empty()
            && matches("open manuscript book whole binder all scenes scrivenings continuous")
        {
            rows.push(Row {
                group: "Library",
                icon: IconName::BookOpen,
                label: "Open manuscript".into(),
                detail: crate::keymap::hint(&crate::shell::ToggleBook, cx),
                dot: None,
                choice: Choice::ToggleBook,
            });
        }

        if self.open.is_none()
            && !query.is_empty()
            && matches("export compile binder word docx pdf epub html markdown")
        {
            rows.push(Row {
                group: "Library",
                icon: IconName::Share,
                label: if self.target.is_empty() {
                    "Export…".into()
                } else {
                    format!("Export {}…", self.target)
                },
                detail: crate::keymap::hint(&crate::shell::Export, cx),
                dot: None,
                choice: Choice::Export,
            });
        }
        if !query.is_empty()
            && matches("import word docx scrivener scriv rtf markdown text obsidian vault")
        {
            rows.push(Row {
                group: "Library",
                icon: IconName::FileInput,
                label: "Import…".into(),
                detail: crate::keymap::hint(&crate::shell::Import, cx),
                dot: None,
                choice: Choice::Import,
            });
        }
        if cfg!(feature = "desktop")
            && !query.is_empty()
            && matches("publish sync push upload backup cloud github dropbox")
        {
            rows.push(Row {
                group: "Library",
                icon: IconName::UploadCloud,
                label: "Publish".into(),
                detail: Some("to cloud sync".into()),
                dot: None,
                choice: Choice::Publish,
            });
        }
        #[cfg(feature = "desktop")]
        if !query.is_empty() && matches("update upgrade version new release restart") {
            let ready = crate::updater::updater(cx)
                .is_some_and(|updater| updater.read(cx).status == crate::updater::Status::Ready);
            rows.push(Row {
                group: "Library",
                icon: IconName::RefreshCw,
                label: if ready {
                    "Restart to update"
                } else {
                    "Check for updates"
                }
                .into(),
                detail: Some(format!("Memoire {}", crate::updater::VERSION)),
                dot: None,
                choice: Choice::Update,
            });
        }
        if !query.is_empty()
            && matches("settings preferences options theme dark light appearance accent style")
        {
            rows.push(Row {
                group: "Library",
                icon: IconName::Settings,
                label: "Settings".into(),
                detail: crate::keymap::hint(&crate::shell::OpenSettings, cx),
                dot: None,
                choice: Choice::Settings,
            });
        }
        if !query.is_empty() && matches("keyboard shortcuts keys hotkeys keybindings help") {
            rows.push(Row {
                group: "Library",
                icon: IconName::Keyboard,
                label: "Keyboard shortcuts".into(),
                detail: crate::keymap::hint(&crate::shell::ShowShortcuts, cx),
                dot: None,
                choice: Choice::Shortcuts,
            });
        }

        let writings: Vec<_> = if query.is_empty() {
            self.library.writings.iter().take(RECENT_LIMIT).collect()
        } else {
            self.library
                .writings
                .iter()
                .filter(|w| {
                    format!("{} {}", w.title(), w.binder.as_deref().unwrap_or(""))
                        .to_lowercase()
                        .contains(&lower)
                })
                .take(TITLE_LIMIT)
                .collect()
        };
        let group = if query.is_empty() {
            "Recent"
        } else {
            "Writings"
        };
        for w in &writings {
            let folder = memoire_core::name::parent(&w.name).map(str::to_string);
            let (detail, dot) = match (&folder, &w.binder) {
                (Some(folder), Some(binder)) => (
                    Some(folder.clone()),
                    Some(library::binder_colour(binder, store, colors).into()),
                ),
                _ => (Some(crate::home::when(w.edited)), None),
            };
            rows.push(Row {
                group,
                icon: IconName::FileText,
                label: w.title(),
                detail,
                dot,
                choice: Choice::Open(w.name.clone()),
            });
        }

        if self.hits_for == query {
            for hit in &self.hits {
                if writings.iter().any(|w| w.name == hit.name) {
                    continue;
                }
                rows.push(Row {
                    group: "In your writing",
                    icon: IconName::FileText,
                    label: memoire_core::name::title(&hit.name).to_string(),
                    detail: Some(format!("“{}”", hit.preview)),
                    dot: None,
                    choice: Choice::Open(hit.name.clone()),
                });
            }
        }

        let title = sanitize_title(&query);
        let taken = self
            .library
            .writings
            .iter()
            .any(|w| w.title().eq_ignore_ascii_case(&title));
        if !title.is_empty() && !query.starts_with(':') && !taken {
            rows.push(Row {
                group: "Create",
                icon: IconName::CirclePlus,
                label: format!("Create “{title}”"),
                detail: Some(format!("in {}", self.target_label())),
                dot: None,
                choice: Choice::Create(title),
            });
        }

        if matches(
            &format!("new writing blank create :n in {}", self.target_label()).to_lowercase(),
        ) {
            rows.push(Row {
                group: "Actions",
                icon: IconName::CirclePlus,
                label: format!("New writing in {}", self.target_label()),
                detail: crate::keymap::hint(&crate::shell::NewWriting, cx),
                dot: None,
                choice: Choice::NewWriting,
            });
        }
        if screenplays
            && matches(
                &format!(
                    "new screenplay script film fountain create in {}",
                    self.target_label()
                )
                .to_lowercase(),
            )
        {
            rows.push(Row {
                group: "Actions",
                icon: IconName::CirclePlus,
                label: format!("New screenplay in {}", self.target_label()),
                detail: None,
                dot: None,
                choice: Choice::NewScreenplay,
            });
        }
        rows
    }

    fn target_label(&self) -> &str {
        if self.target.is_empty() {
            "top level"
        } else {
            &self.target
        }
    }

    fn render_row(&self, ix: usize, row: Row, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let selected = ix == self.selected;
        let choice = row.choice.clone();
        div()
            .id(ix)
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(36.))
            .px(px(10.))
            .rounded(px(8.))
            .when(selected, |r| r.bg(c.selection))
            .when(!selected, |r| r.hover(|r| r.bg(c.fill)))
            .child(icon(row.icon, 16., 1.7).text_color(c.muted_foreground))
            .child(div().flex_shrink(1.).min_w_0().truncate().child(row.label))
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .flex_none()
                    .max_w(relative_45())
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(c.muted_foreground)
                    .children(
                        row.dot
                            .map(|dot| div().flex_none().size(px(8.)).rounded(px(2.)).bg(dot)),
                    )
                    .children(row.detail.map(|d| div().min_w_0().truncate().child(d))),
            )
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(PaletteEvent::Chose(choice.clone()));
            }))
            .into_any_element()
    }
}

fn relative_45() -> gpui::DefiniteLength {
    gpui::relative(0.45)
}

impl Focusable for Palette {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl Render for Palette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let c = theme.colors();
        let rows = self.rows(cx);
        let query = self.query(cx);
        self.selected = self.selected.min(rows.len().saturating_sub(1));

        let mut list: Vec<AnyElement> = Vec::new();
        let mut group = "";
        let mut row_items = Vec::new();
        for (ix, row) in rows.into_iter().enumerate() {
            if row.group != group {
                group = row.group;
                row_items.push(None);
                list.push(
                    div()
                        .px(px(10.))
                        .pt(px(8.))
                        .pb(px(4.))
                        .meta(&theme)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(group)
                        .into_any_element(),
                );
            }
            row_items.push(Some(ix));
            list.push(self.render_row(ix, row, &theme, cx));
        }
        if self.searching && query.chars().count() >= MIN_CONTENT_QUERY {
            list.push(
                div()
                    .px(px(10.))
                    .py(px(8.))
                    .meta(&theme)
                    .child("Searching your writing…")
                    .into_any_element(),
            );
        }
        if list.is_empty() {
            list.push(
                div()
                    .py(px(40.))
                    .flex()
                    .justify_center()
                    .text_color(c.muted_foreground)
                    .child(SharedString::from(format!("Nothing matches “{query}”.")))
                    .into_any_element(),
            );
        }
        if let Some(child) = row_items.iter().position(|r| *r == Some(self.selected)) {
            self.scroll.scroll_to_item(child);
        }

        div()
            .id("palette")
            .occlude()
            .flex()
            .flex_col()
            .w(px(560.))
            .max_w_full()
            .rounded(px(12.))
            .glass(&theme)
            .text_size(px(14.))
            .line_height(px(20.))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h(px(48.))
                    .px(px(16.))
                    .border_b_1()
                    .border_color(c.hair)
                    .text_size(px(15.))
                    .child(icon(IconName::Search, 16., 1.7).text_color(c.muted_foreground))
                    .child(self.field.clone()),
            )
            .child(
                div()
                    .id("palette-list")
                    .max_h(px(420.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .p(px(6.))
                    .children(list),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .h(px(36.))
                    .px(px(18.))
                    .border_t_1()
                    .border_color(c.hair)
                    .meta(&theme)
                    .child(match self.mode {
                        Mode::Commands => "↵ Open",
                        Mode::Move { .. } => "↵ Choose",
                        Mode::Status { .. } => "↵ Set",
                    })
                    .child("↑↓ Select")
                    .child(div().ml_auto().truncate().child(match self.mode {
                        Mode::Commands => "Type to search writings and commands",
                        Mode::Move { .. } => "Type to find a folder",
                        Mode::Status { .. } => "Type a status of your own",
                    })),
            )
    }
}

fn search(query: &str, files: Vec<(String, PathBuf)>) -> Vec<Hit> {
    use memoire_core::search::{SearchOptions, build_regex, search_contents};
    let options = SearchOptions {
        case_sensitive: false,
        whole_word: false,
        regex: false,
    };
    let Ok(regex) = build_regex(query, &options) else {
        return Vec::new();
    };
    let mut contents: Vec<(String, String)> = files
        .into_iter()
        .filter_map(|(name, path)| Some((name, memoire_core::disk::read_to_string(path).ok()?)))
        .collect();
    contents.sort_by(|a, b| a.0.cmp(&b.0));
    search_contents(&regex, contents)
        .files
        .into_iter()
        .filter_map(|file| {
            let hit = file
                .matches
                .iter()
                .find(|m| !m.meta)
                .or(file.matches.first())?;
            Some(Hit {
                name: file.name,
                preview: hit.preview.clone(),
            })
        })
        .take(CONTENT_LIMIT)
        .collect()
}

pub fn sanitize_title(text: &str) -> String {
    let kept: String = text
        .chars()
        .filter(|c| {
            !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && !c.is_control()
        })
        .collect();
    let words = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = words.trim_end_matches('.');
    trimmed
        .chars()
        .take(80)
        .collect::<String>()
        .trim()
        .to_string()
}

fn sanitize_status(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(40)
        .collect()
}

#[cfg(feature = "desktop")]
type Command = (IconName, &'static str, &'static str, Option<String>, Choice);

#[cfg(feature = "desktop")]
fn companion_commands(cx: &App) -> Vec<Command> {
    use memoire_ai::Mode as Reader;
    let mut commands = vec![(
        IconName::MessageSquareText,
        "Show or hide the companion",
        "companion assistant ai ask chat panel",
        crate::keymap::hint(&crate::shell::ToggleAssistant, cx),
        Choice::ToggleAssistant,
    )];
    if crate::ai::available(cx) {
        commands.extend(
            [
                (
                    "Proofread",
                    "ai companion spelling grammar punctuation typos check",
                    Reader::Proofread,
                ),
                (
                    "Check clarity",
                    "ai companion clear confusing read",
                    Reader::Clarity,
                ),
                (
                    "Read as a story",
                    "ai companion scene fiction pacing continuity craft",
                    Reader::Story,
                ),
                (
                    "Read as a poem",
                    "ai companion poetry metre meter rhyme sound",
                    Reader::Poem,
                ),
                (
                    "Read as an essay",
                    "ai companion academic argument evidence citation",
                    Reader::Essay,
                ),
            ]
            .map(|(label, words, reader)| {
                (
                    IconName::MessageSquareText,
                    label,
                    words,
                    None,
                    Choice::ReadAs(reader),
                )
            }),
        );
    }
    commands
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_status_is_one_tidy_line() {
        assert_eq!(super::sanitize_status("  Beta   read \n"), "Beta read");
        assert_eq!(super::sanitize_status(&"x".repeat(60)).len(), 40);
    }

    #[test]
    fn titles_are_safe_file_names() {
        assert_eq!(sanitize_title("  A  new/day:  "), "A newday");
        assert_eq!(sanitize_title("Ends..."), "Ends");
        assert_eq!(sanitize_title("   "), "");
    }
}
