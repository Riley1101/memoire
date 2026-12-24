//! The library sidebar (`binder-sidebar.svelte`): home and search, the shared
//! codex, the binders with their writing counts, then the trash and settings.
//! Docked as a well beside the paper from 1024px wide.

use gpui::{
    AnyElement, Div, FontWeight, InteractiveElement, IntoElement, ParentElement, Rgba,
    SharedString, StatefulInteractiveElement, Styled, WeakEntity, div, px,
};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use web_time::{Duration, SystemTime, UNIX_EPOCH};

use crate::icons::{IconName, icon};
use crate::shell::Shell;
use crate::store::Store;
use crate::theme::{self, Colors, Theme};
use crate::ui::Chrome;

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
        .child(div().flex_1().min_w_0().truncate().child(label))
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
    // Folders the writer opened or closed by their chevron.
    folds: &HashMap<String, bool>,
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

    let mut nav = div()
        .flex()
        .flex_col()
        .gap(px(1.))
        .pt(px(8.))
        .pb(px(12.))
        .child(home)
        .child(codex)
        .child(head(theme, "Binders"));
    // Each binder, and the folders down to the one showing, opened; the
    // writer opens or closes any other by its chevron, and an open folder
    // lists its writings under its folders.
    enum Item<'a> {
        Folder(String),
        Writing(&'a Writing),
    }
    let mut stack: Vec<(Item, usize)> = library
        .binders
        .iter()
        .rev()
        .map(|(name, _)| (Item::Folder(name.clone()), 0))
        .collect();
    while let Some((item, depth)) = stack.pop() {
        let indent = px(l.row_pad_x + depth as f32 * 14.);
        let path = match item {
            Item::Folder(path) => path,
            Item::Writing(writing) => {
                let binder = writing.binder.as_deref().unwrap_or_default();
                let colour = binder_colour(binder, store, c);
                let lead = div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .child(div().w(px(12.)).flex_none())
                    .child(icon(IconName::FileText, 15., 1.8).text_color(colour))
                    .into_any_element();
                let open = {
                    let shell = shell.clone();
                    let path = writing.path.clone();
                    let name = writing.name.clone();
                    move |_: &gpui::ClickEvent, window: &mut gpui::Window, cx: &mut gpui::App| {
                        shell
                            .update(cx, |shell, cx| {
                                shell.open(path.clone(), name.clone(), window, cx)
                            })
                            .ok();
                    }
                };
                let mut entry = row(
                    theme,
                    format!("writing:{}", writing.name),
                    lead,
                    writing.title(),
                )
                .pl(indent)
                .on_click(open);
                if writing.left_out {
                    entry = entry.text_color(c.muted_foreground);
                }
                if open_writing == Some(writing.name.as_str()) {
                    entry = entry.raised(theme).font_weight(FontWeight::MEDIUM);
                }
                nav = nav.child(entry);
                continue;
            }
        };
        let binder = path.split('/').next().unwrap_or(&path);
        let colour = binder_colour(binder, store, c);
        let on_the_way =
            current.is_some_and(|dir| dir == path || dir.starts_with(&format!("{path}/")));
        let open = folds.get(&path).copied().unwrap_or(on_the_way);
        let here = matches!(place, Place::Home(_)) && current == Some(path.as_str());
        let count = library.inside(&path).count();
        let name = path.rsplit('/').next().unwrap_or(&path).to_string();
        let (folders, writings) = library.children(&path);
        let chevron = if folders.is_empty() && writings.is_empty() {
            div().w(px(12.)).flex_none().into_any_element()
        } else {
            let shell = shell.clone();
            let target = path.clone();
            let placeholder = c.placeholder;
            div()
                .id(gpui::ElementId::Name(format!("fold:{path}").into()))
                .flex_none()
                .rounded(px(3.))
                .text_color(placeholder)
                .hover(move |s| s.text_color(foreground))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    shell
                        .update(cx, |shell, cx| shell.toggle_folder(target.clone(), open, cx))
                        .ok();
                })
                .child(icon(
                    if open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    },
                    12.,
                    2.,
                ))
                .into_any_element()
        };
        let lead = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .child(chevron)
            .child(icon(IconName::Folder, 15., 1.8).text_color(colour))
            .into_any_element();
        let target = path.clone();
        let drop_shell = shell.clone();
        let drop_fill = c.selection;
        let mut entry = row(theme, format!("dir:{path}"), lead, name)
            .pl(indent)
            .on_click(go(Some(path.clone())))
            .drag_over::<crate::home::Dragged>(move |s, _, _, _| s.bg(drop_fill))
            .on_drop(move |dragged: &crate::home::Dragged, _, cx| {
                drop_shell
                    .update(cx, |shell, cx| {
                        shell.move_writing(&dragged.name, &target, cx)
                    })
                    .ok();
            });
        if here {
            entry = entry.raised(theme).font_weight(FontWeight::MEDIUM);
        }
        nav = nav.child(
            entry.child(
                div()
                    .ml_auto()
                    .text_size(px(12.))
                    .text_color(c.muted_foreground)
                    .child(count.to_string()),
            ),
        );
        if open {
            for writing in writings.into_iter().rev() {
                stack.push((Item::Writing(writing), depth + 1));
            }
            for folder in folders.into_iter().rev() {
                stack.push((Item::Folder(folder.to_string()), depth + 1));
            }
        }
    }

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
}

#[cfg(test)]
mod tests {
    use super::Library;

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
