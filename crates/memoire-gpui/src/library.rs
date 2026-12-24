//! The library sidebar (`binder-sidebar.svelte`): home and search, the shared
//! codex, the binders with their writing counts, then the trash and settings.
//! Docked as a well beside the paper from 1024px wide.

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Entity, FontWeight, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, ParentElement, Pixels, Point, Rgba, SharedString,
    StatefulInteractiveElement, Styled, WeakEntity, Window, anchored, deferred, div, px,
};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use web_time::{Duration, SystemTime, UNIX_EPOCH};

use crate::icons::{IconName, icon};
use crate::shell::Shell;
use crate::store::Store;
use crate::theme::{self, Colors, Theme};
use crate::ui::Chrome;
use crate::ui::field::TextField;

/// One writing in the library.
pub struct Writing {
    /// Its path inside the library, as the history index and `lastWriting`
    /// name it: `Test Books/The Odyssey.md`.
    pub name: String,
    pub path: PathBuf,
    pub binder: Option<String>,
    /// When the writer last saved it.
    pub edited: SystemTime,
    /// Its `status` and `order` from the front matter.
    pub status: Option<String>,
    pub order: Option<String>,
    /// Its opening words, for the page its tile draws.
    pub opening: String,
    /// Its binder's export leaves it out, by name or by status.
    pub left_out: bool,
    pub words: usize,
}

impl Writing {
    /// The file name without `.md`, which is the writing's title.
    pub fn title(&self) -> String {
        let file = self.name.rsplit('/').next().unwrap_or(&self.name);
        file.strip_suffix(".md").unwrap_or(file).to_string()
    }
}

/// Every writing, most recently edited first, and the binders (top-level
/// folders) with how many writings each holds anywhere inside it, as
/// `fileManager` counts them.
#[derive(Default)]
pub struct Library {
    pub writings: Vec<Writing>,
    pub binders: Vec<(String, usize)>,
    /// Every folder, binders included, content-relative.
    pub folders: Vec<String>,
    /// Folders their binder's export leaves out.
    pub left_out: std::collections::HashSet<String>,
}

impl Library {
    /// The writings in `content_dir`, dated by their versions in `history_dir`.
    /// `exclude_statuses` are the writer's own, for binders with none saved.
    pub fn load(
        content_dir: Option<&Path>,
        history_dir: Option<&Path>,
        exclude_statuses: &[String],
    ) -> Self {
        let Some(dir) = content_dir else {
            return Self::default();
        };
        let edits = history_dir.map(last_edits).unwrap_or_default();
        let mut writings: Vec<Writing> = memoire_core::fs::get_recent(dir)
            .unwrap_or_default()
            .into_iter()
            .map(|file| {
                let edited = edits
                    .get(&file.name)
                    .copied()
                    .unwrap_or(UNIX_EPOCH + Duration::from_secs(file.last_modified));
                let text = memoire_core::disk::read_to_string(&file.path).unwrap_or_default();
                let matter = |key| memoire_core::export::front_matter_value(&text, key);
                let body = memoire_core::export::strip_front_matter(&text);
                Writing {
                    binder: file.folder,
                    status: matter("status"),
                    order: matter("order"),
                    opening: crate::editor::first_words(body, OPENING),
                    words: crate::editor::text::markdown_word_count(body),
                    name: file.name,
                    path: file.path,
                    edited,
                    left_out: false,
                }
            })
            .collect();
        writings.sort_by_key(|w| std::cmp::Reverse(w.edited));
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for writing in &writings {
            if let Some(binder) = &writing.binder {
                *counts.entry(binder).or_default() += 1;
            }
        }
        let binders = memoire_core::fs::list_binders(dir)
            .unwrap_or_default()
            .into_iter()
            .map(|name| {
                let count = counts.get(name.as_str()).copied().unwrap_or(0);
                (name, count)
            })
            .collect();
        let folders = memoire_core::fs::list_folders(dir).unwrap_or_default();
        let mut library = Self {
            writings,
            binders,
            folders,
            left_out: Default::default(),
        };
        library.mark_left_out(dir, exclude_statuses);
        library
    }

    /// Marks what each binder's export leaves out, as the export dialog
    /// reads its book settings: writings (or folders) unticked there, and
    /// writings whose status it leaves out.
    fn mark_left_out(&mut self, dir: &Path, exclude_statuses: &[String]) {
        for (binder, _) in &self.binders {
            let saved = memoire_core::export::read_compile_settings(dir, binder)
                .ok()
                .flatten()
                .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok())
                .unwrap_or_default();
            let strings = |key: &str| -> Option<Vec<String>> {
                saved[key].as_array().map(|list| {
                    list.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
            };
            let statuses: Vec<String> = strings("excludeStatuses")
                .unwrap_or_else(|| exclude_statuses.to_vec())
                .iter()
                .map(|s| s.trim().to_lowercase())
                .collect();
            let excluded: std::collections::HashSet<String> = strings("excluded")
                .unwrap_or_default()
                .iter()
                .map(|p| format!("{binder}/{p}"))
                .collect();
            if statuses.is_empty() && excluded.is_empty() {
                continue;
            }
            for folder in &self.folders {
                if folder.starts_with(&format!("{binder}/"))
                    && crate::manuscript::is_excluded(folder, &excluded)
                {
                    self.left_out.insert(folder.clone());
                }
            }
            for writing in &mut self.writings {
                if writing.binder.as_ref() != Some(binder) {
                    continue;
                }
                writing.left_out = crate::manuscript::is_excluded(&writing.name, &excluded)
                    || writing
                        .status
                        .as_ref()
                        .is_some_and(|s| statuses.contains(&s.trim().to_lowercase()));
            }
        }
    }

    pub fn find(&self, name: &str) -> Option<&Writing> {
        self.writings.iter().find(|w| w.name == name)
    }

    /// What sits directly in `dir`: its folders by name, then its writings
    /// in book order, as the export lists them.
    pub fn children(&self, dir: &str) -> (Vec<&str>, Vec<&Writing>) {
        let entries = crate::manuscript::outline(
            self.writings.iter().map(|w| w.name.as_str()),
            self.folders.iter().map(String::as_str),
            dir,
            |name| self.find(name).and_then(|w| w.order.clone()),
        );
        let mut folders = Vec::new();
        let mut writings = Vec::new();
        for entry in entries.iter().filter(|e| e.depth == 1) {
            if entry.folder {
                if let Some(f) = self.folders.iter().find(|f| **f == entry.path) {
                    folders.push(f.as_str());
                }
            } else if let Some(w) = self.find(&entry.path) {
                writings.push(w);
            }
        }
        (folders, writings)
    }

    /// The writings anywhere inside `dir`.
    pub fn inside<'a>(&'a self, dir: &'a str) -> impl Iterator<Item = &'a Writing> + 'a {
        self.writings.iter().filter(move |w| {
            w.name
                .strip_prefix(dir)
                .is_some_and(|rest| rest.starts_with('/'))
        })
    }
}

/// How much of a writing's opening its page shows.
const OPENING: usize = 240;

/// When each writing was last saved by the writer: its version history's
/// file is rewritten on every save, while the writing's own file is also
/// touched by sync, which would make every writing look edited today.
fn last_edits(history: &Path) -> HashMap<String, SystemTime> {
    let index: HashMap<String, String> =
        memoire_core::disk::read_to_string(history.join("index.json"))
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
    index
        .into_iter()
        .filter_map(|(name, id)| {
            let modified = memoire_core::disk::metadata(history.join(format!("{id}.json")))
                .and_then(|m| m.modified())
                .ok()?;
            Some((name, modified))
        })
        .collect()
}

/// A binder's colour: the writer's pick (`binderColours`), or one hashed
/// from the name so it stays put between launches (`AppState.binderColour`).
pub fn binder_colour(name: &str, store: &Store, c: &Colors) -> Rgba {
    const PALETTE: [&str; 6] = ["teal", "primary", "info", "success", "warning", "accent"];
    let chosen = store
        .get("binderColours")
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
        .and_then(|map| map.get(name)?.as_str().map(str::to_string));
    let colour = chosen.unwrap_or_else(|| {
        // JavaScript's charCodeAt counts UTF-16 units.
        let hash = name
            .encode_utf16()
            .fold(0u32, |h, unit| h.wrapping_mul(31).wrapping_add(unit as u32));
        PALETTE[hash as usize % PALETTE.len()].to_string()
    });
    match colour.as_str() {
        "teal" => c.binder_teal,
        "info" => c.binder_slate,
        "success" => c.binder_sage,
        "warning" => c.binder_ochre,
        "accent" => c.binder_plum,
        _ => c.binder_clay,
    }
}

/// `.sb-head`: a section's small label.
pub(crate) fn head(theme: &Theme, label: &'static str) -> Div {
    let c = theme.colors();
    let l = theme.layout();
    div()
        .flex()
        .items_center()
        .pt(px(l.section_pad_top))
        .px(px(l.row_pad_x))
        .pb(px(6.))
        .text_size(px(12.))
        .line_height(px(16.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c.muted_foreground)
        .child(label)
}

/// `.sb-row`: one line of the panel, with its icon or swatch in front.
pub(crate) fn row(
    theme: &Theme,
    id: impl Into<SharedString>,
    lead: AnyElement,
    label: String,
) -> gpui::Stateful<Div> {
    let label = div().flex_1().min_w_0().truncate().child(label);
    row_with(theme, id, lead, label.into_any_element())
}

/// A [`row`] whose label is any element: the field renaming it.
fn row_with(
    theme: &Theme,
    id: impl Into<SharedString>,
    lead: AnyElement,
    label: AnyElement,
) -> gpui::Stateful<Div> {
    let c = theme.colors();
    let l = theme.layout();
    let fill = c.fill;
    div()
        .id(gpui::ElementId::Name(id.into()))
        .flex()
        .items_center()
        .gap(px(l.row_gap))
        .w_full()
        .h(px(l.row_height))
        .px(px(l.row_pad_x))
        .rounded(px(7.))
        .text_color(c.foreground)
        .hover(move |s| s.bg(fill))
        .child(lead)
        .child(label)
}

pub(crate) fn row_icon(theme: &Theme, name: IconName) -> AnyElement {
    icon(name, 16., 1.7)
        .flex_none()
        .text_color(theme.colors().primary)
        .into_any_element()
}

pub use crate::writing::{DOCK_WIDTH, docked_beside_writing};

/// Where the window is, for the row that shows as current.
#[derive(Clone, Copy, PartialEq)]
pub enum Place<'a> {
    /// Home, or the binder or folder showing.
    Home(Option<&'a str>),
    /// The open writing, by its name in the library.
    Writing(&'a str),
    /// Recently deleted.
    Trash,
    Codex,
}

/// Something in the library sidebar: a binder or folder by its path, or a
/// writing by its name.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Folder(String),
    Writing(String),
}

impl Entry {
    pub fn path(&self) -> &str {
        match self {
            Self::Folder(path) | Self::Writing(path) => path,
        }
    }

    pub fn is_folder(&self) -> bool {
        matches!(self, Self::Folder(_))
    }
}

/// What an item of the sidebar's right-click menu does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MenuAct {
    Open,
    Favourite,
    NewWriting,
    NewScreenplay,
    NewFolder,
    Rename,
    Duplicate,
    Move,
    Status,
    Reveal,
    Trash,
}

/// Where the sidebar keeps what the writer set in it.
const SIDEBAR_KEY: &str = "sidebar";

/// The sidebar's own state: the folders opened or closed by their chevron,
/// the sections put away, the favourites (kept in the store), and the
/// right-click menu and rename while they show.
#[derive(Default)]
pub struct SidebarUi {
    pub folds: HashMap<String, bool>,
    pub binders_hidden: bool,
    pub favourites_hidden: bool,
    /// In the order they were added.
    pub favourites: Vec<Entry>,
    pub menu: Option<(Entry, Point<Pixels>)>,
    /// Whether that menu offers a new screenplay, as of when it opened.
    pub screenplays: bool,
    pub renaming: Option<(Entry, Entity<TextField>)>,
}

impl SidebarUi {
    pub fn load(store: &Store) -> Self {
        let saved = store.object(SIDEBAR_KEY);
        let flag = |key: &str| saved.get(key).and_then(Value::as_bool).unwrap_or(false);
        let folds = saved
            .get("folds")
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .filter_map(|(path, open)| Some((path.clone(), open.as_bool()?)))
                    .collect()
            })
            .unwrap_or_default();
        let favourites = saved
            .get("favourites")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|item| {
                        let path = item.get("path")?.as_str()?.to_string();
                        let folder = item.get("folder").and_then(Value::as_bool);
                        Some(if folder.unwrap_or(false) {
                            Entry::Folder(path)
                        } else {
                            Entry::Writing(path)
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            folds,
            binders_hidden: flag("bindersHidden"),
            favourites_hidden: flag("favouritesHidden"),
            favourites,
            menu: None,
            screenplays: false,
            renaming: None,
        }
    }

    pub fn save(&self, store: &mut Store) {
        let folds: serde_json::Map<String, Value> = self
            .folds
            .iter()
            .map(|(path, open)| (path.clone(), Value::Bool(*open)))
            .collect();
        let favourites: Vec<Value> = self
            .favourites
            .iter()
            .map(|e| serde_json::json!({ "path": e.path(), "folder": e.is_folder() }))
            .collect();
        let saved = serde_json::json!({
            "folds": folds,
            "bindersHidden": self.binders_hidden,
            "favouritesHidden": self.favourites_hidden,
            "favourites": favourites,
        });
        store.set(SIDEBAR_KEY, saved.to_string());
    }

    pub fn is_favourite(&self, entry: &Entry) -> bool {
        self.favourites.contains(entry)
    }

    pub fn toggle_favourite(&mut self, entry: Entry) {
        match self.favourites.iter().position(|e| *e == entry) {
            Some(i) => {
                self.favourites.remove(i);
            }
            None => self.favourites.push(entry),
        }
    }

    /// `from` (a folder with `folder`) moved to `to`: its favourites and
    /// folds, and those of everything in it, follow.
    pub fn follow(&mut self, from: &str, to: &str, folder: bool) {
        let moved = |path: &str| -> Option<String> {
            if path == from {
                Some(to.to_string())
            } else if folder {
                path.strip_prefix(from)
                    .filter(|rest| rest.starts_with('/'))
                    .map(|rest| format!("{to}{rest}"))
            } else {
                None
            }
        };
        for entry in &mut self.favourites {
            let (Entry::Folder(path) | Entry::Writing(path)) = entry;
            if let Some(to) = moved(path) {
                *path = to;
            }
        }
        if folder {
            self.folds = self
                .folds
                .drain()
                .map(|(path, open)| (moved(&path).unwrap_or(path), open))
                .collect();
        }
    }

    /// `path` (a folder with `folder`) went to the trash: it, and what was
    /// in it, are no longer favourites.
    pub fn forget(&mut self, path: &str, folder: bool) {
        let gone = |p: &str| {
            p == path || (folder && p.strip_prefix(path).is_some_and(|r| r.starts_with('/')))
        };
        self.favourites.retain(|e| !gone(e.path()));
        if folder {
            self.folds.retain(|p, _| !gone(p));
        }
    }
}

/// Where Publish goes, and how it stands: the sidebar's sync button.
#[derive(Clone)]
pub struct SyncTarget {
    pub provider: memoire_core::config::SyncProvider,
    pub label: &'static str,
    /// Signed in, with a repository or folder chosen.
    pub ready: bool,
    /// Files a publish would send.
    pub pending: usize,
    pub busy: bool,
}

pub fn sidebar(
    library: &Library,
    theme: &Theme,
    store: &Store,
    place: Place,
    ui: &SidebarUi,
    sync: Option<SyncTarget>,
    shell: WeakEntity<Shell>,
    // The command menu's key, shown on the search row.
    palette_key: &str,
) -> Div {
    let search = {
        let shell = shell.clone();
        move |_: &gpui::ClickEvent, window: &mut gpui::Window, cx: &mut gpui::App| {
            shell
                .update(cx, |shell, cx| shell.open_palette(window, cx))
                .ok();
        }
    };
    let trash = {
        let shell = shell.clone();
        move |_: &gpui::ClickEvent, window: &mut gpui::Window, cx: &mut gpui::App| {
            shell
                .update(cx, |shell, cx| shell.open_trash(window, cx))
                .ok();
        }
    };
    let settings = {
        let shell = shell.clone();
        move |_: &gpui::ClickEvent, window: &mut gpui::Window, cx: &mut gpui::App| {
            shell
                .update(cx, |shell, cx| shell.open_settings(window, cx))
                .ok();
        }
    };
    let go = {
        let shell = shell.clone();
        move |dir: Option<String>| {
            let shell = shell.clone();
            move |_: &gpui::ClickEvent, window: &mut gpui::Window, cx: &mut gpui::App| {
                shell
                    .update(cx, |shell, cx| shell.go_home(dir.clone(), window, cx))
                    .ok();
            }
        }
    };
    let c = theme.colors();
    let l = theme.layout();
    let foreground = c.foreground;

    let top = div()
        .id("search")
        .flex()
        .items_center()
        .gap(px(l.control_gap))
        .h(px(l.field_height))
        .px(px(l.row_pad_x))
        .rounded(px(l.radius_field))
        .sunken(theme)
        .text_color(c.muted_foreground)
        .hover(move |s| s.text_color(foreground))
        .on_click(search)
        .child(
            icon(IconName::Search, 14., 1.8)
                .flex_none()
                .text_color(c.muted_foreground),
        )
        .child(div().flex_1().truncate().child("Search"))
        .child(
            div()
                .flex_none()
                .text_size(px(12.))
                .text_color(c.muted_foreground)
                .child(palette_key.to_string()),
        );

    let current = match place {
        Place::Home(dir) => dir,
        Place::Writing(name) => name.rsplit_once('/').map(|(dir, _)| dir),
        Place::Trash | Place::Codex => None,
    };
    let open_writing = match place {
        Place::Writing(name) => Some(name),
        _ => None,
    };
    let mut home = row(
        theme,
        "home",
        row_icon(theme, IconName::House),
        "Home".into(),
    )
    .on_click(go(None));
    if place == Place::Home(None) {
        home = home.raised(theme).font_weight(FontWeight::MEDIUM);
    }

    let mut codex = row(
        theme,
        "codex",
        row_icon(theme, IconName::BookUser),
        "Codex".into(),
    )
    .on_click({
        let shell = shell.clone();
        move |_, window, cx| {
            shell
                .update(cx, |shell, cx| shell.open_codex(window, cx))
                .ok();
        }
    });
    if place == Place::Codex {
        codex = codex.raised(theme).font_weight(FontWeight::MEDIUM);
    }

    let rows = Rows {
        theme,
        store,
        library,
        ui,
        shell: shell.clone(),
        current,
        open_writing,
        at_home: matches!(place, Place::Home(_)),
    };
    let mut nav = div()
        .flex()
        .flex_col()
        .gap(px(1.))
        .pt(px(8.))
        .pb(px(12.))
        .child(home)
        .child(codex);

    // The favourites, in the order they were added; gone ones are skipped.
    let favourites: Vec<AnyElement> = ui
        .favourites
        .iter()
        .filter_map(|entry| match entry {
            Entry::Folder(path) => library
                .folders
                .contains(path)
                .then(|| rows.folder_row(path, 0, None, true)),
            Entry::Writing(name) => library
                .find(name)
                .map(|writing| rows.writing_row(writing, 0, true)),
        })
        .collect();
    if !favourites.is_empty() {
        let hidden = ui.favourites_hidden;
        nav = nav.child(section_head(
            theme,
            "favourites",
            "Favourites",
            hidden,
            None,
            rows.shell_do(|shell, _, cx| shell.toggle_section(true, cx)),
        ));
        if !hidden {
            nav = nav.children(favourites);
        }
    }

    // The binders, the folders opened in them, and an open folder's
    // writings under its folders.
    let collapse_all = (!ui.binders_hidden && !library.folders.is_empty()).then(|| {
        let fill = c.fill;
        let shell = shell.clone();
        div()
            .id("collapse-folders")
            .flex()
            .items_center()
            .justify_center()
            .size(px(18.))
            .rounded(px(4.))
            .hover(move |s| s.bg(fill))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                shell
                    .update(cx, |shell, cx| shell.collapse_folders(cx))
                    .ok();
            })
            .child(icon(IconName::ChevronsDownUp, 12., 2.).text_color(c.muted_foreground))
            .into_any_element()
    });
    nav = nav.child(section_head(
        theme,
        "binders",
        "Binders",
        ui.binders_hidden,
        collapse_all,
        rows.shell_do(|shell, _, cx| shell.toggle_section(false, cx)),
    ));
    if !ui.binders_hidden {
        let mut stack: Vec<(Entry, usize)> = library
            .binders
            .iter()
            .rev()
            .map(|(name, _)| (Entry::Folder(name.clone()), 0))
            .collect();
        while let Some((entry, depth)) = stack.pop() {
            match entry {
                Entry::Writing(name) => {
                    if let Some(writing) = library.find(&name) {
                        nav = nav.child(rows.writing_row(writing, depth, false));
                    }
                }
                Entry::Folder(path) => {
                    let open = rows.is_open(&path);
                    let (folders, writings) = library.children(&path);
                    let has_any = !folders.is_empty() || !writings.is_empty();
                    nav = nav.child(rows.folder_row(&path, depth, has_any.then_some(open), false));
                    if open && has_any {
                        for writing in writings.into_iter().rev() {
                            stack.push((Entry::Writing(writing.name.clone()), depth + 1));
                        }
                        for folder in folders.into_iter().rev() {
                            stack.push((Entry::Folder(folder.to_string()), depth + 1));
                        }
                    }
                }
            }
        }
    }
    let menu = sidebar_menu(ui, theme, &shell);

    // The footer: settings, the trash and cloud sync as one strip of
    // icons. Sync wears its state as a badge: changes to publish, or a dot
    // while it's not set up; a click publishes, or opens its settings.
    let sync_button = sync
        .filter(|t| t.provider != memoire_core::config::SyncProvider::None)
        .map(|t| {
            let tip = match (t.ready, t.busy, t.pending) {
                (false, _, _) => format!("{} not set up", t.label),
                (true, true, _) => format!("Publishing to {}…", t.label),
                (true, false, 0) => format!("Synced to {}", t.label),
                (true, false, 1) => format!("Publish 1 change to {}", t.label),
                (true, false, n) => format!("Publish {n} changes to {}", t.label),
            };
            let shell = shell.clone();
            let badge = if !t.ready {
                Some(div().size(px(7.)).rounded_full().bg(c.warning))
            } else if t.pending > 0 && !t.busy {
                Some(
                    div()
                        .px(px(4.))
                        .rounded_full()
                        .bg(c.primary)
                        .text_color(c.primary_foreground)
                        .text_size(px(9.5))
                        .line_height(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(t.pending.min(99).to_string()),
                )
            } else {
                None
            };
            div()
                .relative()
                .child(
                    crate::ui::tb_btn("sync", IconName::Cloud, tip)
                        .on_click(move |_, window, cx| {
                            if t.ready {
                                #[cfg(feature = "desktop")]
                                if let Some(sync) = crate::sync::sync(cx) {
                                    sync.update(cx, |sync, cx| sync.publish(cx));
                                }
                            } else {
                                shell
                                    .update(cx, |shell, cx| shell.open_sync_settings(window, cx))
                                    .ok();
                            }
                        })
                        .render(theme),
                )
                .children(
                    badge.map(|badge| div().absolute().top(px(2.)).right(px(1.)).child(badge)),
                )
        });
    let bottom = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .mt(px(8.))
        .pt(px(8.))
        .border_t_1()
        .border_color(c.hair)
        .child(
            crate::ui::tb_btn("settings", IconName::Settings, "Settings")
                .on_click(settings)
                .render(theme),
        )
        .child(
            crate::ui::tb_btn("trash", IconName::Trash2, "Recently deleted")
                .pressed(place == Place::Trash)
                .on_click(trash)
                .render(theme),
        )
        .children(sync_button);

    div()
        .well(theme)
        .flex()
        .flex_col()
        .w(px(264.))
        .flex_none()
        .h_full()
        .p(px(12.))
        .rounded(px(l.radius_group))
        .font_family(theme::system_ui())
        .text_size(px(13.))
        .line_height(px(13. * 1.4))
        .child(top)
        .child(
            div()
                .id("library-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(nav),
        )
        .child(bottom)
        .children(menu)
}

/// A section's head (`.sb-head`) that puts the section away or brings it
/// back, with `extra` showing on hover.
fn section_head(
    theme: &Theme,
    id: &str,
    label: &'static str,
    hidden: bool,
    extra: Option<AnyElement>,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let c = theme.colors();
    let l = theme.layout();
    let group = SharedString::from(format!("head-{id}"));
    div()
        .id(gpui::ElementId::Name(format!("head:{id}").into()))
        .group(group.clone())
        .flex()
        .items_center()
        .gap(px(4.))
        .pt(px(l.section_pad_top))
        .px(px(l.row_pad_x))
        .pb(px(6.))
        .text_size(px(12.))
        .line_height(px(16.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c.muted_foreground)
        .cursor_pointer()
        .on_click(on_toggle)
        .child(div().flex_1().child(label))
        .children(extra.map(|extra| {
            div()
                .opacity(0.)
                .group_hover(group, |s| s.opacity(1.))
                .child(extra)
        }))
        .child(
            icon(
                if hidden {
                    IconName::ChevronRight
                } else {
                    IconName::ChevronDown
                },
                12.,
                2.,
            )
            .text_color(c.placeholder),
        )
        .into_any_element()
}

/// The right-click menu over a sidebar row.
fn sidebar_menu(ui: &SidebarUi, theme: &Theme, shell: &WeakEntity<Shell>) -> Option<AnyElement> {
    let (entry, at) = ui.menu.as_ref()?;
    let folder = entry.is_folder();
    let favourite = if ui.is_favourite(entry) {
        "Remove from favourites"
    } else {
        "Add to favourites"
    };
    let mut items: Vec<(&str, MenuAct)> =
        vec![("Open", MenuAct::Open), (favourite, MenuAct::Favourite)];
    if folder {
        items.push(("New writing here", MenuAct::NewWriting));
        if ui.screenplays {
            items.push(("New screenplay here", MenuAct::NewScreenplay));
        }
        items.push(("New folder here", MenuAct::NewFolder));
    }
    items.push(("Rename", MenuAct::Rename));
    if !folder {
        items.push(("Duplicate", MenuAct::Duplicate));
    }
    items.push(("Move to…", MenuAct::Move));
    if !folder {
        items.push(("Set status…", MenuAct::Status));
    }
    if crate::files::CAN_REVEAL {
        items.push(("Show in folder", MenuAct::Reveal));
    }
    items.push(("Move to trash", MenuAct::Trash));
    let mut list = crate::ui::menu(theme)
        .id("sidebar-menu")
        .occlude()
        .on_mouse_down_out({
            let shell = shell.clone();
            move |_, _, cx| {
                shell
                    .update(cx, |shell, cx| shell.close_sidebar_menu(cx))
                    .ok();
            }
        });
    for (i, (label, act)) in items.into_iter().enumerate() {
        let danger = act == MenuAct::Trash;
        if danger {
            list = list.child(crate::ui::menu_rule(theme));
        }
        let shell = shell.clone();
        let entry = entry.clone();
        list = list.child(crate::ui::menu_item(i, label, "", danger, theme).on_click(
            move |_, window, cx| {
                shell
                    .update(cx, |shell, cx| {
                        shell.sidebar_act(act, entry.clone(), window, cx)
                    })
                    .ok();
            },
        ));
    }
    Some(
        deferred(anchored().position(*at).snap_to_window().child(list))
            .with_priority(1)
            .into_any_element(),
    )
}

/// What the sidebar's rows are drawn from.
struct Rows<'a> {
    theme: &'a Theme,
    store: &'a Store,
    library: &'a Library,
    ui: &'a SidebarUi,
    shell: WeakEntity<Shell>,
    /// The binder or folder showing, or holding the open writing.
    current: Option<&'a str>,
    open_writing: Option<&'a str>,
    /// Home or a folder is showing, rather than a writing or another screen.
    at_home: bool,
}

impl Rows<'_> {
    /// Opened or closed by its chevron, or else open on the way to where
    /// the window is.
    fn is_open(&self, path: &str) -> bool {
        let on_the_way = self
            .current
            .is_some_and(|dir| dir == path || dir.starts_with(&format!("{path}/")));
        self.ui.folds.get(path).copied().unwrap_or(on_the_way)
    }

    fn shell_do(
        &self,
        f: impl Fn(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let shell = self.shell.clone();
        move |_, window, cx| {
            shell.update(cx, |shell, cx| f(shell, window, cx)).ok();
        }
    }

    fn menu_on(&self, entry: Entry) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        let shell = self.shell.clone();
        move |event, _, cx| {
            cx.stop_propagation();
            shell
                .update(cx, |shell, cx| {
                    shell.open_sidebar_menu(entry.clone(), event.position, cx)
                })
                .ok();
        }
    }

    fn indent(&self, depth: usize) -> Pixels {
        px(self.theme.layout().row_pad_x + depth as f32 * 14.)
    }

    /// A favourite's star, where a folder's chevron goes.
    fn star(&self) -> AnyElement {
        icon(IconName::Star, 12., 2.)
            .text_color(self.theme.colors().warning)
            .into_any_element()
    }

    fn spacer() -> AnyElement {
        div().w(px(12.)).flex_none().into_any_element()
    }

    /// The row's name, or the field renaming it: and whether it's that.
    fn label(&self, entry: &Entry, name: String) -> (AnyElement, bool) {
        let Some((_, field)) = self.ui.renaming.as_ref().filter(|(e, _)| e == entry) else {
            let label = div().flex_1().min_w_0().truncate().child(name);
            return (label.into_any_element(), false);
        };
        let c = self.theme.colors();
        let shell = self.shell.clone();
        let typed = field.clone();
        // A click anywhere else keeps the name typed, as Finder does.
        let editor = div()
            .id("sidebar-rename")
            .flex()
            .items_center()
            .flex_1()
            .min_w_0()
            .h(px(22.))
            .px(px(4.))
            .rounded(px(5.))
            .bg(c.page)
            .border_1()
            .border_color(c.ring)
            .on_mouse_down_out(move |_, window, cx| {
                let text = typed.read(cx).text().trim().to_string();
                shell
                    .update(cx, |shell, cx| {
                        shell.finish_sidebar_rename(text, window, cx)
                    })
                    .ok();
            })
            .child(field.clone());
        (editor.into_any_element(), true)
    }

    fn menu_open_on(&self, entry: &Entry) -> bool {
        self.ui.menu.as_ref().is_some_and(|(e, _)| e == entry)
    }

    fn writing_row(&self, writing: &Writing, depth: usize, favourite: bool) -> AnyElement {
        let c = self.theme.colors();
        let entry = Entry::Writing(writing.name.clone());
        let binder = writing.binder.as_deref().unwrap_or_default();
        let colour = binder_colour(binder, self.store, c);
        let lead = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .child(if favourite {
                self.star()
            } else {
                Self::spacer()
            })
            .child(icon(IconName::FileText, 15., 1.8).text_color(colour))
            .into_any_element();
        let (label, renaming) = self.label(&entry, writing.title());
        let id = format!(
            "{}writing:{}",
            if favourite { "fav:" } else { "" },
            writing.name
        );
        let mut row = row_with(self.theme, id, lead, label)
            .pl(self.indent(depth))
            .on_mouse_down(MouseButton::Right, self.menu_on(entry.clone()));
        if !renaming {
            let (path, name) = (writing.path.clone(), writing.name.clone());
            row = row.on_click(self.shell_do(move |shell, window, cx| {
                shell.open(path.clone(), name.clone(), window, cx)
            }));
        }
        if writing.left_out {
            row = row.text_color(c.muted_foreground);
        }
        if self.open_writing == Some(writing.name.as_str()) {
            row = row.raised(self.theme).font_weight(FontWeight::MEDIUM);
        } else if self.menu_open_on(&entry) {
            row = row.bg(c.fill);
        }
        row.into_any_element()
    }

    /// A binder or folder. `open` is how its chevron shows, or none when
    /// there is nothing in it to show; a favourite has its star instead.
    fn folder_row(
        &self,
        path: &str,
        depth: usize,
        open: Option<bool>,
        favourite: bool,
    ) -> AnyElement {
        let c = self.theme.colors();
        let entry = Entry::Folder(path.to_string());
        let binder = path.split('/').next().unwrap_or(path);
        let colour = binder_colour(binder, self.store, c);
        let slot = match (favourite, open) {
            (true, _) => self.star(),
            (false, None) => Self::spacer(),
            (false, Some(open)) => {
                let shell = self.shell.clone();
                let target = path.to_string();
                div()
                    .id(gpui::ElementId::Name(format!("fold:{path}").into()))
                    .flex_none()
                    .rounded(px(3.))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        shell
                            .update(cx, |shell, cx| {
                                shell.toggle_folder(target.clone(), open, cx)
                            })
                            .ok();
                    })
                    .child(
                        icon(
                            if open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            },
                            12.,
                            2.,
                        )
                        .text_color(c.placeholder),
                    )
                    .into_any_element()
            }
        };
        let lead = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .child(slot)
            .child(icon(IconName::Folder, 15., 1.8).text_color(colour))
            .into_any_element();
        let name = path.rsplit('/').next().unwrap_or(path).to_string();
        let (label, renaming) = self.label(&entry, name);
        let id = format!("{}dir:{path}", if favourite { "fav:" } else { "" });
        let target = path.to_string();
        let drop_shell = self.shell.clone();
        let drop_fill = c.selection;
        let mut row = row_with(self.theme, id, lead, label)
            .pl(self.indent(depth))
            .on_mouse_down(MouseButton::Right, self.menu_on(entry.clone()))
            .drag_over::<crate::home::Dragged>(move |s, _, _, _| s.bg(drop_fill))
            .on_drop(move |dragged: &crate::home::Dragged, _, cx| {
                drop_shell
                    .update(cx, |shell, cx| {
                        shell.move_writing(&dragged.name, &target, cx)
                    })
                    .ok();
            });
        if !renaming {
            let path = path.to_string();
            // In the tree a click opens the folder and shows it, or closes
            // it back; a favourite only shows it.
            row = row.on_click(self.shell_do(move |shell, window, cx| {
                let open_now = open.unwrap_or(false);
                if !favourite && open.is_some() {
                    shell.toggle_folder(path.clone(), open_now, cx);
                }
                if favourite || !open_now {
                    shell.go_home(Some(path.clone()), window, cx);
                }
            }));
        }
        if self.at_home && self.current == Some(path) {
            row = row.raised(self.theme).font_weight(FontWeight::MEDIUM);
        } else if self.menu_open_on(&entry) {
            row = row.bg(c.fill);
        }
        let count = self.library.inside(path).count();
        row.child(
            div()
                .ml_auto()
                .text_size(px(12.))
                .text_color(c.muted_foreground)
                .child(count.to_string()),
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, Library, SidebarUi};
    use crate::store::Store;

    #[test]
    fn the_sidebar_keeps_its_favourites_and_folds() {
        let mut ui = SidebarUi::default();
        ui.toggle_favourite(Entry::Writing("Novel/One.md".into()));
        ui.toggle_favourite(Entry::Folder("Novel/Notes".into()));
        ui.folds.insert("Novel".into(), false);
        ui.binders_hidden = true;
        let mut store = Store::default();
        ui.save(&mut store);
        let back = SidebarUi::load(&store);
        assert_eq!(back.favourites, ui.favourites);
        assert_eq!(back.folds.get("Novel"), Some(&false));
        assert!(back.binders_hidden);
        assert!(!back.favourites_hidden);
        // A second toggle takes it out again.
        ui.toggle_favourite(Entry::Writing("Novel/One.md".into()));
        assert_eq!(ui.favourites, vec![Entry::Folder("Novel/Notes".into())]);
    }

    #[test]
    fn favourites_follow_a_move_and_leave_with_the_trash() {
        let mut ui = SidebarUi::default();
        ui.favourites = vec![
            Entry::Writing("Novel/Notes/Idea.md".into()),
            Entry::Folder("Novel/Notes".into()),
            Entry::Writing("Novel/Notesy.md".into()),
        ];
        ui.folds.insert("Novel/Notes".into(), true);
        ui.follow("Novel/Notes", "Novel/Ideas", true);
        assert_eq!(
            ui.favourites,
            vec![
                Entry::Writing("Novel/Ideas/Idea.md".into()),
                Entry::Folder("Novel/Ideas".into()),
                // Only what's inside the folder, not names that start alike.
                Entry::Writing("Novel/Notesy.md".into()),
            ]
        );
        assert_eq!(ui.folds.get("Novel/Ideas"), Some(&true));
        ui.follow("Novel/Notesy.md", "Novel/Notes.md", false);
        assert_eq!(ui.favourites[2], Entry::Writing("Novel/Notes.md".into()));
        ui.forget("Novel/Ideas", true);
        assert_eq!(ui.favourites, vec![Entry::Writing("Novel/Notes.md".into())]);
        assert!(ui.folds.is_empty());
    }

    #[test]
    fn what_a_binders_export_leaves_out_is_marked() {
        let root = std::env::temp_dir().join(format!("memoire-left-out-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Novel/Notes")).unwrap();
        let write = |name: &str, text: &str| std::fs::write(root.join(name), text).unwrap();
        write("Novel/One.md", "One.");
        write("Novel/Two.md", "---\nstatus: \"To Do\"\n---\n\nTwo.");
        write("Novel/Notes/Idea.md", "Idea.");
        write("Loose.md", "---\nstatus: To Do\n---\n\nLoose.");
        write(
            "Novel/.compile.json",
            r#"{"excludeStatuses":["to do"],"excluded":["Notes"]}"#,
        );
        let library = Library::load(Some(&root), None, &[]);
        let left_out = |name: &str| library.find(name).unwrap().left_out;
        assert!(!left_out("Novel/One.md"));
        assert!(left_out("Novel/Two.md"));
        assert!(left_out("Novel/Notes/Idea.md"));
        // Outside any binder there is no book to leave it out of.
        assert!(!left_out("Loose.md"));
        assert!(library.left_out.contains("Novel/Notes"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
