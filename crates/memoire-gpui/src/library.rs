//! The library sidebar (`binder-sidebar.svelte`): home and search, the shared
//! codex, the binders with their writing counts, then the trash and settings.
//! Docked as a well beside the paper from 1024px wide.

use gpui::{
    AnyElement, AppContext, Div, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    Rgba, SharedString, StatefulInteractiveElement, Styled, WeakEntity, div, px,
};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::icons::{IconName, icon};
use crate::shell::Shell;
use crate::store::Store;
use crate::theme::{self, Colors, Theme};
use crate::ui::{Chrome, Tooltip};

/// One writing in the library.
pub struct Writing {
    /// Its path inside the library, as the history index and `lastWriting`
    /// name it: `Test Books/The Odyssey.md`.
    pub name: String,
    pub path: PathBuf,
    pub binder: Option<String>,
    /// When the writer last saved it.
    pub edited: SystemTime,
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
}

impl Library {
    pub fn load(content_dir: Option<&Path>) -> Self {
        let Some(dir) = content_dir else {
            return Self::default();
        };
        let edits = last_edits();
        let mut writings: Vec<Writing> = memoire_core::fs::get_recent(dir)
            .unwrap_or_default()
            .into_iter()
            .map(|file| {
                let edited = edits
                    .get(&file.name)
                    .copied()
                    .unwrap_or(UNIX_EPOCH + Duration::from_secs(file.last_modified));
                Writing {
                    binder: file.folder,
                    name: file.name,
                    path: file.path,
                    edited,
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
        Self { writings, binders }
    }

    pub fn find(&self, name: &str) -> Option<&Writing> {
        self.writings.iter().find(|w| w.name == name)
    }
}

/// When each writing was last saved by the writer: its version history's
/// file is rewritten on every save, while the writing's own file is also
/// touched by sync, which would make every writing look edited today.
fn last_edits() -> HashMap<String, SystemTime> {
    let Ok(history) = memoire_core::utils::get_app_dir().map(|dir| dir.join("history")) else {
        return HashMap::new();
    };
    let index: HashMap<String, String> = std::fs::read_to_string(history.join("index.json"))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    index
        .into_iter()
        .filter_map(|(name, id)| {
            let modified = std::fs::metadata(history.join(format!("{id}.json")))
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
fn head(theme: &Theme, label: &'static str) -> Div {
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
fn row(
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

fn row_icon(theme: &Theme, name: IconName) -> AnyElement {
    icon(name, 16., 1.7)
        .flex_none()
        .text_color(theme.colors().primary)
        .into_any_element()
}

/// `.binder-dot`.
fn swatch(color: impl Into<Hsla>) -> AnyElement {
    div()
        .size(px(10.))
        .rounded(px(3.))
        .flex_none()
        .bg(color.into())
        .into_any_element()
}

/// Whether the library panel docks beside a writing: the writer opened it
/// (`libraryOpen`), and the window is wide enough. Narrower, the web app
/// opens it as a sheet instead (not ported yet). Home always docks it.
pub fn docked_beside_writing(store: &Store, window: &gpui::Window) -> bool {
    store.get("libraryOpen") == Some("true") && window.viewport_size().width >= px(1024.)
}

/// Where the window is, for the row that shows as current.
#[derive(Clone, Copy, PartialEq)]
pub enum Place<'a> {
    /// Home, showing every writing or one binder's.
    Home(Option<&'a str>),
    Writing,
}

/// `.raised`: the current row, a chip rising out of the well.
fn raised<E: Styled>(element: E, theme: &Theme) -> E {
    let c = theme.colors();
    element.bg(c.riser).shadow(vec![
        gpui::BoxShadow {
            color: crate::ui::mix(gpui::black(), 12.),
            offset: gpui::point(px(0.), px(1.)),
            blur_radius: px(2.),
            spread_radius: px(0.),
            inset: false,
        },
        gpui::BoxShadow {
            color: c.well_lip.into(),
            offset: gpui::point(px(0.), px(1.)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: true,
        },
    ])
}

pub fn sidebar(
    library: &Library,
    theme: &Theme,
    store: &Store,
    place: Place,
    shell: WeakEntity<Shell>,
) -> Div {
    let search = {
        let shell = shell.clone();
        move |_: &gpui::ClickEvent, window: &mut gpui::Window, cx: &mut gpui::App| {
            shell
                .update(cx, |shell, cx| shell.open_palette(window, cx))
                .ok();
        }
    };
    let go = move |binder: Option<String>| {
        let shell = shell.clone();
        move |_: &gpui::ClickEvent, window: &mut gpui::Window, cx: &mut gpui::App| {
            shell
                .update(cx, |shell, cx| shell.go_home(binder.clone(), window, cx))
                .ok();
        }
    };
    let c = theme.colors();
    let l = theme.layout();
    let fill = c.fill;
    let foreground = c.foreground;

    // Home beside search: the way back to every writing next to the way to
    // find one. `.field` wells, the home one square.
    let field = |id: &'static str| {
        div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(l.control_gap))
            .h(px(l.field_height))
            .rounded(px(l.radius_field))
            .bg(c.fill)
            .shadow(vec![gpui::BoxShadow {
                color: c.well_shade.into(),
                offset: gpui::point(px(0.), px(1.)),
                blur_radius: px(2.),
                spread_radius: px(0.),
                inset: true,
            }])
            .text_color(c.muted_foreground)
            .hover(move |s| s.text_color(foreground))
    };
    let home_tip: SharedString = format!("All writings · {}", library.writings.len()).into();
    let mut home = field("home")
        .w(px(l.field_height))
        .flex_none()
        .justify_center()
        .on_click(go(None))
        .tooltip(move |_, cx| cx.new(|_| Tooltip(home_tip.clone())).into());
    let on_home = place == Place::Home(None);
    if on_home {
        home = raised(home, theme).text_color(foreground);
    }
    // An icon takes its own colour, not its button's.
    let home_icon = if on_home {
        c.foreground
    } else {
        c.muted_foreground
    };
    let top = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(home.child(icon(IconName::House, 16., 1.7).text_color(home_icon)))
        .child(
            field("search")
                .on_click(search)
                .flex_1()
                .min_w_0()
                .px(px(l.row_pad_x))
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
                        .child(crate::writing::shortcut("K")),
                ),
        );

    let mut nav = div()
        .flex()
        .flex_col()
        .pb(px(12.))
        .child(head(theme, "Library"))
        .child(row(
            theme,
            "codex",
            row_icon(theme, IconName::BookUser),
            "Shared codex".into(),
        ))
        .child(
            head(theme, "Binders").child(
                div()
                    .id("new-binder")
                    .ml_auto()
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .text_color(c.muted_foreground)
                    .hover(move |s| s.bg(fill).text_color(foreground))
                    .child(icon(IconName::Plus, 14., 1.8)),
            ),
        );
    for (name, count) in &library.binders {
        let current = place == Place::Home(Some(name.as_str()));
        // Choosing the binder that's showing goes back to every writing.
        let target = (!current).then(|| name.clone());
        let mut binder = row(
            theme,
            format!("binder:{name}"),
            swatch(binder_colour(name, store, c)),
            name.clone(),
        )
        .on_click(go(target));
        if current {
            binder = raised(binder, theme).font_weight(FontWeight::MEDIUM);
        }
        nav = nav.child(
            binder.child(
                div()
                    .ml_auto()
                    .text_size(px(12.))
                    .text_color(c.muted_foreground)
                    .child(count.to_string()),
            ),
        );
    }

    let bottom = div()
        .flex()
        .flex_col()
        .gap(px(1.))
        .pt(px(8.))
        .flex_none()
        .child(row(
            theme,
            "trash",
            row_icon(theme, IconName::Trash2),
            "Recently deleted".into(),
        ))
        .child(row(
            theme,
            "settings",
            row_icon(theme, IconName::Settings),
            "Settings".into(),
        ));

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
