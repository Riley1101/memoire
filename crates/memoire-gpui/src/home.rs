//! Home and the binders, as folders and pages. Home shows the binders, then
//! the writings edited last; a binder or a folder in one shows its folders,
//! then its writings in book order. A page opens its writing, a folder opens
//! itself; dropping a page on a folder moves the writing there. A right click
//! on a tile acts on it. The … in the bar and a right click on the space
//! around the tiles open the same menu: how a binder is shown, then making,
//! importing and exporting here.
//!
//! A binder can show all its scenes as cards instead, part by part, each page
//! with its synopsis on it; each binder remembers which it shows. There pages drag from part to part and parts drag
//! into a new order.
//!
//! Keys (bound in `keymap`): arrows move between tiles, ↵ opens, ⌫ or esc
//! goes up a level, F2 renames, Delete moves to the trash.

use chrono::{DateTime, Local};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, FontWeight, Hsla, IntoElement,
    MouseButton, MouseDownEvent, ParentElement, Pixels, Point, Render, SharedString, Styled,
    Subscription, WeakEntity, Window, anchored, deferred, div, prelude::*, px,
};
use std::rc::Rc;
use web_time::SystemTime;

use crate::icons::{IconName, icon};
use crate::library::{Library, Writing, binder_colour};
use crate::shell::Shell;
use crate::stats::words_label;
use crate::store::{Store, key};
use crate::theme::{self, Theme};
use crate::tiles;
pub use crate::time::when;
use crate::ui::field::{FieldEvent, TextField};
use crate::ui::{Chrome, tb_btn};

const RECENT: usize = 10;
const FOLDER_TILE: f32 = 200.;
const PAGE_TILE: f32 = 140.;
const SCENE_TILE: f32 = 196.;
const GAP: f32 = 12.;

gpui::actions!(
    home,
    [
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        OpenSelected,
        ParentFolder,
        RenameSelected,
        MoveToTrash,
        NewFolder,
    ]
);

#[derive(Clone, Debug, PartialEq)]
pub enum Tile {
    Folder(String),
    Writing(String),
}

#[derive(Clone)]
pub struct Dragged {
    pub name: String,
    pub title: String,
}

#[derive(Clone)]
struct DraggedPart {
    path: String,
    label: String,
}

struct Group {
    path: String,
    label: Option<String>,
    depth: usize,
    names: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum SpaceMenu {
    At(Point<Pixels>),
    Bar,
}

enum SpaceItem {
    View(bool),
    Act(Box<dyn gpui::Action>),
}

pub struct Ghost(String);

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let c = theme.colors();
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(8.))
            .glass(&theme)
            .border_1()
            .border_color(c.primary)
            .font_family(theme::system_ui())
            .text_size(px(13.))
            .text_color(c.foreground)
            .child(icon(IconName::FileText, 14., 1.7).text_color(c.muted_foreground))
            .child(self.0.clone())
    }
}

struct Rename {
    tile: Tile,
    field: Entity<TextField>,
    _events: Subscription,
}

pub struct HomeScreen {
    library: Rc<Library>,
    shell: WeakEntity<Shell>,
    focus: FocusHandle,
    dir: Option<String>,
    selected: Option<usize>,
    hovered: Option<usize>,
    menu: Option<(usize, Point<Pixels>)>,
    space_menu: Option<SpaceMenu>,
    more_closed_at: Option<Point<Pixels>>,
    fold: Option<Point<Pixels>>,
    fold_closed_at: Option<Point<Pixels>>,
    drop_at: Option<(usize, bool)>,
    part_drop_at: Option<(usize, bool)>,
    cards: bool,
    renaming: Option<Rename>,
}

impl HomeScreen {
    pub fn new(library: Rc<Library>, shell: WeakEntity<Shell>, cx: &mut Context<Self>) -> Self {
        Self {
            library,
            shell,
            focus: cx.focus_handle(),
            dir: None,
            selected: None,
            hovered: None,
            menu: None,
            space_menu: None,
            more_closed_at: None,
            fold: None,
            fold_closed_at: None,
            drop_at: None,
            part_drop_at: None,
            cards: false,
            renaming: None,
        }
    }

    pub fn set_library(&mut self, library: Rc<Library>, cx: &mut Context<Self>) {
        while let Some(dir) = &self.dir {
            if library.folders.iter().any(|f| f == dir) {
                break;
            }
            self.dir = parent(dir);
        }
        self.library = library;
        self.cards = self.shows_cards(cx);
        self.selected = None;
        self.hovered = None;
        self.menu = None;
        self.space_menu = None;
        self.fold = None;
        cx.notify();
    }

    pub fn show(&mut self, dir: Option<String>, cx: &mut Context<Self>) {
        self.dir = dir;
        self.cards = self.shows_cards(cx);
        self.selected = None;
        self.hovered = None;
        self.menu = None;
        self.space_menu = None;
        self.fold = None;
        self.renaming = None;
        cx.notify();
    }

    pub fn dir(&self) -> Option<&str> {
        self.dir.as_deref()
    }

    #[cfg(test)]
    pub fn cards(&self) -> bool {
        self.cards
    }

    pub fn binder(&self) -> Option<&str> {
        self.dir.as_deref().map(memoire_core::name::top)
    }

    fn groups(&self) -> Option<Vec<Group>> {
        let dir = self.dir.as_ref().filter(|_| self.cards)?;
        let mut groups = vec![Group {
            path: dir.clone(),
            label: None,
            depth: 0,
            names: Vec::new(),
        }];
        for entry in self.library.outline(dir).iter() {
            if entry.folder {
                groups.push(Group {
                    path: entry.path.clone(),
                    label: Some(entry.label.clone()),
                    depth: entry.depth,
                    names: Vec::new(),
                });
            } else if let Some(group) = groups.last_mut() {
                group.names.push(entry.path.clone());
            }
        }
        groups.retain(|group| group.label.is_some() || !group.names.is_empty());
        Some(groups)
    }

    fn shows_cards(&self, cx: &App) -> bool {
        let Some((binder, store)) = self.binder().zip(cx.try_global::<Store>()) else {
            return false;
        };
        store.object(key::CARDS).get(binder) == Some(&true.into())
    }

    fn show_cards(&mut self, cards: bool, cx: &mut Context<Self>) {
        let Some(binder) = self.binder().map(str::to_string) else {
            return;
        };
        self.cards = cards;
        cx.update_global::<Store, _>(|store, _| store.set_in(key::CARDS, &binder, cards.into()));
        self.selected = None;
        self.hovered = None;
        self.menu = None;
        self.renaming = None;
        cx.notify();
    }

    fn tiles(&self) -> (Vec<Tile>, Vec<Tile>) {
        let library = &self.library;
        if let Some(groups) = self.groups() {
            let names = groups.into_iter().flat_map(|group| group.names);
            return (Vec::new(), names.map(Tile::Writing).collect());
        }
        match &self.dir {
            None => (
                library
                    .binders
                    .iter()
                    .map(|(name, _)| Tile::Folder(name.clone()))
                    .collect(),
                library
                    .writings
                    .iter()
                    .take(RECENT)
                    .map(|w| Tile::Writing(w.name.clone()))
                    .collect(),
            ),
            Some(dir) => {
                let (folders, writings) = library.children(dir);
                (
                    folders
                        .into_iter()
                        .map(|f| Tile::Folder(f.to_string()))
                        .collect(),
                    writings
                        .into_iter()
                        .map(|w| Tile::Writing(w.name.clone()))
                        .collect(),
                )
            }
        }
    }

    fn all_tiles(&self) -> Vec<Tile> {
        let (folders, writings) = self.tiles();
        folders.into_iter().chain(writings).collect()
    }

    fn with_shell(
        &self,
        window: &mut Window,
        cx: &mut App,
        f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
    ) {
        let shell = self.shell.clone();
        window.defer(cx, move |window, cx| {
            shell.update(cx, |shell, cx| f(shell, window, cx)).ok();
        });
    }

    fn open(&mut self, tile: &Tile, window: &mut Window, cx: &mut Context<Self>) {
        match tile {
            Tile::Folder(path) => {
                let path = path.clone();
                self.with_shell(window, cx, move |shell, window, cx| {
                    shell.go_home(Some(path), window, cx);
                });
            }
            Tile::Writing(name) => {
                let Some(writing) = self.library.find(name) else {
                    return;
                };
                let (path, name) = (writing.path.clone(), writing.name.clone());
                self.with_shell(window, cx, move |shell, window, cx| {
                    shell.open(path, name, window, cx);
                });
            }
        }
    }

    fn up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dir) = &self.dir {
            let target = parent(dir);
            self.with_shell(window, cx, move |shell, window, cx| {
                shell.go_home(target, window, cx);
            });
        }
    }

    fn start_rename(&mut self, tile: Tile, window: &mut Window, cx: &mut Context<Self>) {
        let current = match &tile {
            Tile::Folder(path) => memoire_core::name::base(path).to_string(),
            Tile::Writing(name) => crate::manuscript::label_of(name),
        };
        let field = cx.new(|cx| {
            let mut field = TextField::new("Name", cx);
            field.set_text(&current, cx);
            field
        });
        let events = cx.subscribe_in(
            &field,
            window,
            |this, field, event, window, cx| match event {
                FieldEvent::Submit => {
                    let text = field.read(cx).text().trim().to_string();
                    this.finish_rename(text, window, cx);
                }
                FieldEvent::Cancel => {
                    this.renaming = None;
                    this.focus.focus(window, cx);
                    cx.notify();
                }
                _ => {}
            },
        );
        field.focus_handle(cx).focus(window, cx);
        field.update(cx, super::ui::field::TextField::select_all_text);
        self.renaming = Some(Rename {
            tile,
            field,
            _events: events,
        });
        self.menu = None;
        cx.notify();
    }

    fn finish_rename(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.renaming.take() else {
            return;
        };
        if !text.is_empty() {
            self.with_shell(window, cx, move |shell, _, cx| match rename.tile {
                Tile::Folder(path) => shell.rename_folder(&path, &text, cx),
                Tile::Writing(name) => shell.rename_writing(&name, &text, cx),
            });
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn trash(&mut self, tile: &Tile, window: &mut Window, cx: &mut Context<Self>) {
        let (name, folder) = match tile {
            Tile::Folder(path) => (path.clone(), true),
            Tile::Writing(name) => (name.clone(), false),
        };
        self.with_shell(window, cx, move |shell, _, cx| {
            shell.trash_item(&name, folder, cx);
        });
    }

    fn duplicate(&mut self, tile: &Tile, window: &mut Window, cx: &mut Context<Self>) {
        let Tile::Writing(name) = tile else { return };
        let name = name.clone();
        let home = cx.entity();
        self.with_shell(window, cx, move |shell, _, cx| {
            if let Some(copy) = shell.duplicate(&name, cx) {
                home.update(cx, |home, cx| home.select(&Tile::Writing(copy), cx));
            }
        });
    }

    fn pick_move(&mut self, tile: &Tile, window: &mut Window, cx: &mut Context<Self>) {
        let (name, folder) = match tile {
            Tile::Folder(path) => (path.clone(), true),
            Tile::Writing(name) => (name.clone(), false),
        };
        self.with_shell(window, cx, move |shell, window, cx| {
            shell.pick_move(name, folder, window, cx);
        });
    }

    fn pick_status(&mut self, tile: &Tile, window: &mut Window, cx: &mut Context<Self>) {
        let Tile::Writing(name) = tile else { return };
        let name = name.clone();
        self.with_shell(window, cx, move |shell, window, cx| {
            shell.pick_status(name, window, cx);
        });
    }

    fn open_manuscript(&mut self, tile: &Tile, window: &mut Window, cx: &mut Context<Self>) {
        let (binder, at) = match tile {
            Tile::Folder(path) => (path.clone(), None),
            Tile::Writing(name) => match memoire_core::name::binder(name) {
                Some(binder) => (binder.to_string(), Some(name.clone())),
                None => return,
            },
        };
        self.with_shell(window, cx, move |shell, window, cx| {
            shell.open_manuscript(&binder, at.as_deref(), window, cx);
        });
    }

    fn export(&mut self, tile: &Tile, window: &mut Window, cx: &mut Context<Self>) {
        let Tile::Folder(path) = tile else { return };
        let path = path.clone();
        self.with_shell(window, cx, move |shell, window, cx| {
            shell.export_folder(&path, window, cx);
        });
    }

    fn select(&mut self, tile: &Tile, cx: &mut Context<Self>) {
        self.selected = self.all_tiles().iter().position(|t| t == tile);
        cx.notify();
    }

    fn reveal(&self, tile: &Tile, window: &mut Window, cx: &mut App) {
        let path = match tile {
            Tile::Folder(path) => path,
            Tile::Writing(name) => name,
        };
        let path = path.clone();
        self.with_shell(window, cx, move |shell, _, cx| shell.reveal(&path, cx));
    }

    fn selected_tile(&self, cx: &mut Context<Self>) -> Option<Tile> {
        if self.renaming.is_some() {
            cx.propagate();
            return None;
        }
        let tile = self.selected.and_then(|i| self.all_tiles().get(i).cloned());
        if tile.is_none() {
            cx.propagate();
        }
        tile
    }

    fn move_selection(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.renaming.is_some() || self.all_tiles().is_empty() {
            return cx.propagate();
        }
        self.selected = Some(match self.selected {
            Some(current) => self.step(current, key, window),
            None => 0,
        });
        cx.notify();
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection("left", window, cx);
    }
    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection("right", window, cx);
    }
    fn select_up(&mut self, _: &SelectUp, window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection("up", window, cx);
    }
    fn select_down(&mut self, _: &SelectDown, window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection("down", window, cx);
    }
    fn open_selected(&mut self, _: &OpenSelected, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tile) = self.selected_tile(cx) {
            self.open(&tile, window, cx);
        }
    }
    fn rename(&mut self, _: &RenameSelected, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tile) = self.selected_tile(cx) {
            self.start_rename(tile, window, cx);
        }
    }
    fn move_to_trash(&mut self, _: &MoveToTrash, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tile) = self.selected_tile(cx) {
            self.trash(&tile, window, cx);
        }
    }
    fn parent_folder(&mut self, _: &ParentFolder, window: &mut Window, cx: &mut Context<Self>) {
        if self.renaming.is_some() || self.dir.is_none() {
            return cx.propagate();
        }
        self.up(window, cx);
    }
    fn escape(&mut self, _: &crate::shell::Escape, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_some() || self.space_menu.is_some() || self.fold.is_some() {
            self.menu = None;
            self.space_menu = None;
            self.fold = None;
            cx.notify();
        } else {
            self.parent_folder(&ParentFolder, window, cx);
        }
    }
    fn new_folder(&mut self, _: &NewFolder, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self.dir.clone();
        let home = cx.entity();
        self.with_shell(window, cx, move |shell, window, cx| {
            if let Some(path) = shell.new_folder(dir.as_deref(), cx) {
                home.update(cx, |home, cx| {
                    home.start_rename(Tile::Folder(path), window, cx);
                });
            }
        });
    }

    fn step(&self, from: usize, key: &str, window: &Window) -> usize {
        let (folders, writings) = self.tiles();
        let count = folders.len() + writings.len();
        match key {
            "left" => return from.saturating_sub(1),
            "right" => return (from + 1).min(count - 1),
            _ => {}
        }
        let width = f32::from(window.viewport_size().width) - 264. - 36. - 2. * 36.;
        let per_row = |tile: f32| (((width + GAP) / (tile + GAP)).floor() as usize).max(1);
        let mut places = Vec::with_capacity(count);
        let mut row = 0;
        let runs = match self.groups() {
            Some(groups) => groups
                .iter()
                .map(|group| (group.names.len(), SCENE_TILE))
                .collect(),
            None => vec![(folders.len(), FOLDER_TILE), (writings.len(), PAGE_TILE)],
        };
        for (len, tile) in runs {
            let cols = per_row(tile);
            for i in 0..len {
                places.push((row + i / cols, (i % cols) as f32 * (tile + GAP) + tile / 2.));
            }
            row += len.div_ceil(cols);
        }
        let (r, x) = places[from];
        let target = if key == "up" {
            r.checked_sub(1)
        } else {
            Some(r + 1)
        };
        let Some(target) = target else {
            return from;
        };
        places
            .iter()
            .enumerate()
            .filter(|(_, (row, _))| *row == target)
            .min_by(|a, b| (a.1.1 - x).abs().total_cmp(&(b.1.1 - x).abs()))
            .map_or(from, |(i, _)| i)
    }

    fn top_bar(&self, narrow: bool, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let l = theme.layout();
        let mut crumbs = div().flex().items_center().gap(px(6.)).min_w_0();
        match &self.dir {
            None => {
                crumbs = crumbs.child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c.foreground)
                        .child("Home"),
                );
            }
            Some(dir) => {
                let parts: Vec<&str> = dir.split('/').collect();
                let link = |id: SharedString, label: String, target: Option<String>| {
                    let foreground = c.foreground;
                    div()
                        .id(id)
                        .flex_none()
                        .text_color(c.muted_foreground)
                        .cursor_pointer()
                        .hover(move |s| s.text_color(foreground))
                        .child(label)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let target = target.clone();
                            this.with_shell(window, cx, move |shell, window, cx| {
                                shell.go_home(target, window, cx);
                            });
                        }))
                };
                let slash = || div().flex_none().text_color(c.placeholder).child("/");
                let last = parts.len() - 1;
                let folded = parts.len() > 3;
                for (i, part) in parts.iter().enumerate() {
                    if folded && i > 1 && i < last - 1 {
                        continue;
                    }
                    if i > 0 {
                        crumbs = crumbs.child(slash());
                    }
                    if i == last {
                        crumbs = crumbs.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c.foreground)
                                .child(part.to_string()),
                        );
                    } else if folded && i == 1 {
                        let foreground = c.foreground;
                        crumbs = crumbs.child(
                            div()
                                .id("crumb-fold")
                                .flex_none()
                                .px(px(4.))
                                .mx(px(-4.))
                                .rounded(px(4.))
                                .text_color(c.muted_foreground)
                                .cursor_pointer()
                                .hover(move |s| s.text_color(foreground))
                                .when(self.fold.is_some(), |s| s.bg(c.fill))
                                .child("…")
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, event: &MouseDownEvent, _, cx| {
                                        if this.fold_closed_at.take() == Some(event.position) {
                                            return;
                                        }
                                        this.fold = match this.fold {
                                            Some(_) => None,
                                            None => Some(event.position),
                                        };
                                        cx.notify();
                                    }),
                                ),
                        );
                    } else {
                        let target = parts[..=i].join("/");
                        crumbs = crumbs.child(link(
                            format!("crumb-{i}").into(),
                            part.to_string(),
                            Some(target),
                        ));
                    }
                }
            }
        }

        let back = self
            .shell
            .upgrade()
            .and_then(|shell| shell.read(cx).been_before())
            .map(|place| {
                let tip = crate::keymap::with_hint(
                    &format!("Back to {place}"),
                    &crate::shell::GoBack,
                    cx,
                );
                div().debug_selector(|| "home-back".into()).child(
                    tb_btn("back", IconName::ArrowLeft, tip)
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(crate::shell::GoBack), cx);
                        })
                        .render(theme),
                )
            });
        let in_dir = self.dir.clone();
        let more = div()
            .relative()
            .flex_none()
            .child(
                div()
                    .debug_selector(|| "home-more".into())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            if this.more_closed_at.take() == Some(event.position) {
                                return;
                            }
                            this.focus.focus(window, cx);
                            this.space_menu = match this.space_menu {
                                Some(SpaceMenu::Bar) => None,
                                _ => Some(SpaceMenu::Bar),
                            };
                            cx.notify();
                        }),
                    )
                    .child(
                        tb_btn("more", IconName::Ellipsis, "More")
                            .pressed(self.space_menu == Some(SpaceMenu::Bar))
                            .render(theme),
                    ),
            )
            .children((self.space_menu == Some(SpaceMenu::Bar)).then(|| {
                div()
                    .absolute()
                    .top(px(l.field_height + 6.))
                    .right_0()
                    .child(
                        deferred(
                            anchored()
                                .anchor(gpui::Anchor::TopRight)
                                .snap_to_window()
                                .child(self.space_list(theme, cx)),
                        )
                        .with_priority(1),
                    )
            }));
        let writing_tip = crate::keymap::with_hint("New writing", &crate::shell::NewWriting, cx);
        let new_writing = tb_btn("new-writing", IconName::SquarePen, writing_tip)
            .accent(true)
            .on_click(cx.listener(move |this, _, window, cx| {
                let dir = in_dir.clone().unwrap_or_default();
                this.with_shell(window, cx, move |shell, window, cx| {
                    shell.create(&dir, "Untitled", window, cx);
                });
            }))
            .render(theme);

        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(l.toolbar_height))
            .pl(px(l.toolbar_pad_left))
            .pr(px(l.toolbar_pad_right))
            .text_size(px(13.))
            .children(back)
            .children(narrow.then(|| {
                tb_btn(
                    "library",
                    IconName::PanelLeft,
                    crate::keymap::with_hint("Library", &crate::shell::ToggleLibrary, cx),
                )
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(crate::shell::ToggleLibrary), cx);
                })
                .render(theme)
            }))
            .child(crumbs.flex_1())
            .child(more)
            .child(new_writing)
            .into_any_element()
    }

    fn section(theme: &Theme, title: &str, count: Option<usize>) -> AnyElement {
        let c = theme.colors();
        div()
            .flex()
            .items_baseline()
            .gap(px(8.))
            .mb(px(10.))
            .child(
                div()
                    .text_size(px(17.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.heading_foreground)
                    .child(title.to_string()),
            )
            .children(count.map(|n| {
                div()
                    .text_size(px(12.))
                    .text_color(c.placeholder)
                    .child(n.to_string())
            }))
            .into_any_element()
    }

    fn tile_frame(
        &self,
        index: usize,
        tile: &Tile,
        width: f32,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let c = theme.colors();
        let selected = self.selected == Some(index) || self.menu.is_some_and(|(i, _)| i == index);
        let lit = selected || self.hovered == Some(index);
        let open = tile.clone();
        let menu_at = move |this: &mut Self, at: Point<Pixels>, cx: &mut Context<Self>| {
            this.menu = Some((index, at));
            this.selected = Some(index);
            cx.notify();
        };
        div()
            .id(SharedString::from(format!("tile-{index}")))
            .debug_selector(move || format!("tile-{index}"))
            .relative()
            .flex()
            .flex_col()
            .items_center()
            .w(px(width))
            .pt(px(12.))
            .pb(px(10.))
            .px(px(8.))
            .rounded(px(14.))
            .border_2()
            .border_color(if selected {
                crate::ui::mix(c.primary.into(), 45.)
            } else {
                gpui::transparent_black()
            })
            .when(self.hovered == Some(index), |d| d.bg(c.fill))
            .cursor_pointer()
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                let now = if *hovered {
                    Some(index)
                } else if this.hovered == Some(index) {
                    None
                } else {
                    this.hovered
                };
                if now != this.hovered {
                    this.hovered = now;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.selected = Some(index);
                this.open(&open, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    menu_at(this, event.position, cx);
                    cx.stop_propagation();
                }),
            )
            .when(lit, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(8.))
                        .right(px(8.))
                        .child(
                            crate::ui::tb_btn(
                                SharedString::from(format!("more-{index}")),
                                IconName::Ellipsis,
                                "More",
                            )
                            .small(),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                menu_at(this, event.position, cx);
                                cx.stop_propagation();
                            }),
                        ),
                )
            })
    }

    fn name_line(
        &self,
        tile: &Tile,
        label: String,
        dot: Option<Hsla>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors();
        if let Some(rename) = self.renaming.as_ref().filter(|r| r.tile == *tile) {
            let field = rename.field.clone();
            return div()
                .id("rename")
                .mt(px(6.))
                .w_full()
                .px(px(6.))
                .py(px(2.))
                .rounded(px(6.))
                .bg(c.page)
                .border_1()
                .border_color(c.ring)
                .text_size(px(13.5))
                .on_mouse_down_out(cx.listener(move |this, _, window, cx| {
                    let text = field.read(cx).text().trim().to_string();
                    this.finish_rename(text, window, cx);
                }))
                .child(rename.field.clone())
                .into_any_element();
        }
        div()
            .mt(px(8.))
            .max_w_full()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .children(dot.map(|dot| div().flex_none().size(px(7.)).rounded_full().bg(dot)))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.foreground)
                    .child(label),
            )
            .into_any_element()
    }

    fn meta_line(text: String, theme: &Theme) -> AnyElement {
        div()
            .mt(px(2.))
            .max_w_full()
            .h(px(16.))
            .truncate()
            .text_size(px(12.))
            .text_color(theme.colors().muted_foreground)
            .child(text)
            .into_any_element()
    }

    fn folder_tile(
        &self,
        index: usize,
        path: &str,
        theme: &Theme,
        store: &Store,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors();
        let library = &self.library;
        let binder = memoire_core::name::top(path);
        let colour: Hsla = binder_colour(binder, store, c).into();
        let count = library.inside(path).count();
        let words: usize = library.inside(path).map(|w| w.words).sum();
        let edited = library.inside(path).map(|w| w.edited).max();
        let badge = edited.map(edited_badge);
        let hovered = self.hovered == Some(index);
        let mut meta = writings_label(count);
        if hovered && count > 0 {
            meta.push_str(&format!(" · {}", words_label(words)));
        }
        let tile = Tile::Folder(path.to_string());
        let label = memoire_core::name::base(path).to_string();
        let target = path.to_string();
        let drop_fill = c.selection;
        self.tile_frame(index, &tile, FOLDER_TILE, theme, cx)
            .drag_over::<Dragged>(move |s, _, _, _| s.bg(drop_fill))
            .on_drop(cx.listener(move |this, dragged: &Dragged, window, cx| {
                let (name, target) = (dragged.name.clone(), target.clone());
                this.with_shell(window, cx, move |shell, _, cx| {
                    shell.move_writing(&name, &target, cx);
                });
            }))
            .child(faded(
                tiles::folder(colour, theme, count.min(2), badge),
                self.library.left_out.contains(path),
                theme,
            ))
            .child(self.name_line(&tile, label, None, theme, cx))
            .child(Self::meta_line(meta, theme))
            .into_any_element()
    }

    fn details(&self, writing: &Writing, hovered: bool) -> Vec<String> {
        let words = words_label(writing.words);
        let left_out = (hovered && writing.left_out).then(|| "not exported".to_string());
        let mut details = Vec::new();
        if self.dir.is_some() && self.cards {
            details.extend(writing.status.clone().filter(|status| !status.is_empty()));
            if writing.words > 0 || details.is_empty() {
                details.push(words);
            }
        } else {
            let at_home = self.dir.is_none();
            details.extend(writing.binder.clone().filter(|_| at_home));
            if hovered {
                details.push(words);
            } else if at_home {
                details.push(when(writing.edited));
            }
        }
        details.extend(left_out);
        details
    }

    fn page_tile(
        &self,
        index: usize,
        writing: &Writing,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors();
        let hovered = self.hovered == Some(index);
        let title = writing.title();
        let scene = self.dir.is_some() && self.cards;
        let meta = self.details(writing, hovered);
        let dot = writing
            .status
            .as_deref()
            .map(|status| crate::scene::status_colour(status, c));
        let tile = Tile::Writing(writing.name.clone());
        let dragged = Dragged {
            name: writing.name.clone(),
            title: title.clone(),
        };
        let mut frame = self
            .tile_frame(
                index,
                &tile,
                if scene { SCENE_TILE } else { PAGE_TILE },
                theme,
                cx,
            )
            .on_drag(dragged, |dragged, _, _, cx| {
                cx.new(|_| Ghost(dragged.title.clone()))
            });
        if self.dir.is_some() {
            let target = writing.name.clone();
            let this_page = target.clone();
            frame = frame
                .on_drag_move(cx.listener(
                    move |this, event: &gpui::DragMoveEvent<Dragged>, _, cx| {
                        let over = event.bounds.contains(&event.event.position)
                            && event.drag(cx).name != this_page;
                        let now = if over {
                            let middle = event.bounds.center().x;
                            Some((index, event.event.position.x < middle))
                        } else if this.drop_at.is_some_and(|(i, _)| i == index) {
                            None
                        } else {
                            this.drop_at
                        };
                        if now != this.drop_at {
                            this.drop_at = now;
                            cx.notify();
                        }
                    },
                ))
                .on_drop(cx.listener(move |this, dragged: &Dragged, window, cx| {
                    let Some((_, before)) = this.drop_at.take() else {
                        return;
                    };
                    cx.notify();
                    let (moved, target) = (dragged.name.clone(), target.clone());
                    this.with_shell(window, cx, move |shell, _, cx| {
                        shell.place_beside(&moved, &target, before, cx);
                    });
                }));
            if let Some((_, before)) = self.drop_at.filter(|(i, _)| *i == index) {
                let bar = div()
                    .absolute()
                    .top(px(12.))
                    .bottom(px(12.))
                    .w(px(3.))
                    .rounded(px(2.))
                    .bg(c.primary);
                let bar = if before {
                    bar.left(px(-GAP / 2. - 3.5))
                } else {
                    bar.right(px(-GAP / 2. - 3.5))
                };
                frame = frame.child(bar);
            }
        }
        frame
            .child(faded(
                if scene {
                    tiles::scene(&writing.synopsis, &writing.opening, theme)
                } else {
                    tiles::page(&title, &writing.opening, theme)
                },
                writing.left_out,
                theme,
            ))
            .child(self.name_line(&tile, title, dot, theme, cx))
            .child(Self::meta_line(meta.join(" · "), theme))
            .into_any_element()
    }

    fn part_head(
        &self,
        i: usize,
        group: &Group,
        label: &str,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors();
        let words: usize = group
            .names
            .iter()
            .filter_map(|name| self.library.find(name))
            .map(|w| w.words)
            .sum();
        let count = format!(
            "{}, {}",
            writings_label(group.names.len()),
            words_label(words)
        );
        let (path, into, beside) = (group.path.clone(), group.path.clone(), group.path.clone());
        let dragged = DraggedPart {
            path: path.clone(),
            label: label.to_string(),
        };
        let fill = c.selection;
        let mut head = div()
            .id(("part", i))
            .debug_selector(move || format!("part-{i}"))
            .relative()
            .flex()
            .items_baseline()
            .gap(px(8.))
            .mt(px(if i == 0 { 0. } else { 22. }))
            .mb(px(8.))
            .ml(px(group.depth.saturating_sub(1) as f32 * 14.))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(8.))
            .cursor_grab()
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.heading_foreground)
                    .child(label.to_string()),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(c.muted_foreground)
                    .child(count),
            )
            .on_drag(dragged, |dragged, _, _, cx| {
                cx.new(|_| Ghost(dragged.label.clone()))
            })
            .drag_over::<Dragged>(move |s, _, _, _| s.bg(fill))
            .on_drop(cx.listener(move |this, dragged: &Dragged, window, cx| {
                let (name, into) = (dragged.name.clone(), into.clone());
                this.with_shell(window, cx, move |shell, _, cx| {
                    shell.move_writing(&name, &into, cx);
                });
            }))
            .on_drag_move(cx.listener(
                move |this, event: &gpui::DragMoveEvent<DraggedPart>, _, cx| {
                    let moved = &event.drag(cx).path;
                    let over = event.bounds.contains(&event.event.position)
                        && *moved != path
                        && parent(moved) == parent(&path);
                    let now = if over {
                        Some((i, event.event.position.y < event.bounds.center().y))
                    } else if this.part_drop_at.is_some_and(|(at, _)| at == i) {
                        None
                    } else {
                        this.part_drop_at
                    };
                    if now != this.part_drop_at {
                        this.part_drop_at = now;
                        cx.notify();
                    }
                },
            ))
            .on_drop(cx.listener(move |this, dragged: &DraggedPart, window, cx| {
                let Some((_, before)) = this.part_drop_at.take() else {
                    return;
                };
                cx.notify();
                let (moved, target) = (dragged.path.clone(), beside.clone());
                this.with_shell(window, cx, move |shell, _, cx| {
                    shell.reorder_parts(&moved, &target, before, cx);
                });
            }));
        if let Some((_, before)) = self.part_drop_at.filter(|(at, _)| *at == i) {
            let bar = div()
                .absolute()
                .left_0()
                .right_0()
                .h(px(3.))
                .rounded(px(2.))
                .bg(c.primary);
            head = head.child(if before {
                bar.top(px(-3.))
            } else {
                bar.bottom(px(-3.))
            });
        }
        head.into_any_element()
    }

    fn card_groups(&self, groups: &[Group], theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let library = self.library.clone();
        let mut body = div().flex().flex_col();
        let mut index = 0;
        for (i, group) in groups.iter().enumerate() {
            if let Some(label) = &group.label {
                body = body.child(self.part_head(i, group, label, theme, cx));
            }
            let mut grid = div().flex().flex_wrap().gap(px(GAP));
            for name in &group.names {
                if let Some(writing) = library.find(name) {
                    grid = grid.child(self.page_tile(index, writing, theme, cx));
                }
                index += 1;
            }
            body = body.child(grid);
        }
        body.into_any_element()
    }

    fn menu(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (index, at) = self.menu?;
        let tile = self.all_tiles().get(index)?.clone();
        let mut list = crate::ui::menu(theme)
            .id("tile-menu")
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }));
        type Act = fn(&mut HomeScreen, &Tile, &mut Window, &mut Context<HomeScreen>);
        let writing = matches!(tile, Tile::Writing(_));
        let key = |action: &dyn gpui::Action| crate::keymap::hint(action, cx).unwrap_or_default();
        let mut items: Vec<(&str, String, bool, Act)> = vec![
            (
                "Open",
                key(&OpenSelected),
                false,
                |this, tile, window, cx| this.open(tile, window, cx),
            ),
            (
                "Rename",
                key(&RenameSelected),
                false,
                |this, tile, window, cx| this.start_rename(tile.clone(), window, cx),
            ),
        ];
        if writing && self.dir.is_some() {
            items.insert(
                1,
                (
                    "Open in manuscript",
                    String::new(),
                    false,
                    |this, tile, window, cx| this.open_manuscript(tile, window, cx),
                ),
            );
        }
        if writing {
            items.push((
                "Duplicate",
                String::new(),
                false,
                |this, tile, window, cx| this.duplicate(tile, window, cx),
            ));
        }
        if !writing {
            if let Tile::Folder(path) = &tile
                && !path.contains('/')
            {
                items.push((
                    "Open manuscript",
                    key(&crate::shell::ToggleBook),
                    false,
                    |this, tile, window, cx| this.open_manuscript(tile, window, cx),
                ));
            }
            items.push((
                "Export…",
                String::new(),
                false,
                |this, tile, window, cx| {
                    this.export(tile, window, cx);
                },
            ));
        }
        items.push((
            "Move to…",
            String::new(),
            false,
            |this, tile, window, cx| this.pick_move(tile, window, cx),
        ));
        if writing {
            items.push((
                "Set status…",
                String::new(),
                false,
                |this, tile, window, cx| this.pick_status(tile, window, cx),
            ));
        }
        if crate::files::CAN_REVEAL {
            items.push((
                "Show in folder",
                String::new(),
                false,
                |this, tile, window, cx| this.reveal(tile, window, cx),
            ));
        }
        items.push((
            "Move to trash",
            key(&MoveToTrash),
            true,
            |this, tile, window, cx| this.trash(tile, window, cx),
        ));
        for (i, (label, key, danger, act)) in items.into_iter().enumerate() {
            if danger {
                list = list.child(crate::ui::menu_rule(theme));
            }
            let tile = tile.clone();
            list = list.child(crate::ui::menu_item(i, label, key, danger, theme).on_click(
                cx.listener(move |this, _, window, cx| {
                    this.menu = None;
                    act(this, &tile, window, cx);
                    cx.notify();
                }),
            ));
        }
        Some(
            deferred(anchored().position(at).snap_to_window().child(list))
                .with_priority(1)
                .into_any_element(),
        )
    }
}

impl HomeScreen {
    fn space_menu(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(SpaceMenu::At(at)) = self.space_menu else {
            return None;
        };
        Some(
            deferred(
                anchored()
                    .position(at)
                    .snap_to_window()
                    .child(self.space_list(theme, cx)),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    fn space_groups(&self, cx: &App) -> Vec<Vec<(&'static str, SpaceItem)>> {
        let act = |action: Box<dyn gpui::Action>| SpaceItem::Act(action);
        let inside = self.dir.is_some();
        let mut groups = Vec::new();
        if inside {
            groups.push(vec![
                ("Folders", SpaceItem::View(false)),
                ("Cards", SpaceItem::View(true)),
                ("Open manuscript", act(Box::new(crate::shell::ToggleBook))),
            ]);
        }
        let mut making = vec![("New writing", act(Box::new(crate::shell::NewWriting)))];
        if cx.global::<Store>().screenplays() {
            making.push(("New screenplay", act(Box::new(crate::shell::NewScreenplay))));
        }
        making.push((
            if inside { "New folder" } else { "New binder" },
            act(Box::new(NewFolder)),
        ));
        groups.push(making);
        let mut moving = vec![("Import…", act(Box::new(crate::shell::Import)))];
        if inside {
            moving.push(("Export…", act(Box::new(crate::shell::Export))));
        }
        groups.push(moving);
        groups
    }

    fn space_list(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let inside = self.dir.is_some();
        let mut list = crate::ui::menu(theme)
            .id("space-menu")
            .occlude()
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                if this.space_menu.take() == Some(SpaceMenu::Bar) {
                    this.more_closed_at = Some(event.position);
                }
                cx.notify();
            }));
        for (g, group) in self.space_groups(cx).into_iter().enumerate() {
            if g > 0 {
                list = list.child(crate::ui::menu_rule(theme));
            }
            for (label, item) in group {
                let (key, checked) = match &item {
                    SpaceItem::View(cards) => (None, self.cards == *cards),
                    SpaceItem::Act(action) => (crate::keymap::hint(action.as_ref(), cx), false),
                };
                let row = div()
                    .flex()
                    .items_center()
                    .children(inside.then(|| {
                        div().flex_none().w(px(20.)).children(
                            checked.then(|| icon(IconName::Check, 13., 1.9).text_color(c.primary)),
                        )
                    }))
                    .child(label);
                list = list.child(
                    crate::ui::menu_item(label, row, key.unwrap_or_default(), false, theme)
                        .debug_selector(|| format!("space-{label}"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.space_menu = None;
                            match &item {
                                SpaceItem::View(cards) => this.show_cards(*cards, cx),
                                SpaceItem::Act(action) => {
                                    window.dispatch_action(action.boxed_clone(), cx);
                                }
                            }
                            cx.notify();
                        })),
                );
            }
        }
        list.into_any_element()
    }

    fn fold_menu(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.fold?;
        let parts: Vec<&str> = self.dir.as_deref()?.split('/').collect();
        let mut list = crate::ui::menu(theme)
            .id("fold-menu")
            .occlude()
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                this.fold = None;
                this.fold_closed_at = Some(event.position);
                cx.notify();
            }));
        for i in 1..parts.len().saturating_sub(2) {
            let target = parts[..=i].join("/");
            list = list.child(
                crate::ui::menu_item(i, parts[i].to_string(), "", false, theme).on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.fold = None;
                        let target = target.clone();
                        this.with_shell(window, cx, move |shell, window, cx| {
                            shell.go_home(Some(target), window, cx);
                        });
                    }),
                ),
            );
        }
        Some(
            deferred(
                anchored()
                    .position(at + gpui::point(px(-12.), px(14.)))
                    .snap_to_window()
                    .child(list),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

impl Focusable for HomeScreen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn faded(tile: impl IntoElement, faded: bool, theme: &Theme) -> AnyElement {
    if !faded {
        return tile.into_any_element();
    }
    let page: Hsla = theme.colors().page.into();
    div()
        .relative()
        .child(tile)
        .child(div().absolute().inset_0().bg(page.opacity(0.6)))
        .into_any_element()
}

fn parent(dir: &str) -> Option<String> {
    memoire_core::name::parent(dir).map(str::to_string)
}

fn writings_label(count: usize) -> String {
    match count {
        1 => "1 writing".into(),
        n => format!("{n} writings"),
    }
}

fn edited_badge(time: SystemTime) -> String {
    let then: DateTime<Local> = crate::time::local(time);
    let now = Local::now();
    let minutes = (now - then).num_minutes().max(0);
    if now.date_naive() == then.date_naive() {
        return match minutes {
            0 => "Edited now".into(),
            m if m < 60 => format!("Edited {m}m"),
            m => format!("Edited {}h", m / 60),
        };
    }
    let days = (now.date_naive() - then.date_naive()).num_days();
    if days < 7 {
        then.format("%a").to_string()
    } else {
        then.format("%b %-d").to_string()
    }
}

impl Render for HomeScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let c = theme.colors();
        let l = theme.layout();
        let store = cx.global::<Store>().clone();
        let (folders, writings) = self.tiles();

        let mut body = div().flex().flex_col().px(px(36.)).pt(px(8.)).pb(px(48.));
        let headed = self.dir.is_none() && !folders.is_empty() && !writings.is_empty();
        body = body.when(!headed, |b| b.pt(px(20.)));
        let groups = self.groups();
        if let Some(groups) = &groups {
            body = body.child(self.card_groups(groups, &theme, cx));
        }
        if !folders.is_empty() {
            let mut grid = div().flex().flex_wrap().gap(px(GAP)).mb(px(26.));
            for (i, tile) in folders.iter().enumerate() {
                if let Tile::Folder(path) = tile {
                    grid = grid.child(self.folder_tile(i, path, &theme, &store, cx));
                }
            }
            body = body
                .when(headed, |b| {
                    b.child(Self::section(&theme, "Binders", Some(folders.len())))
                })
                .child(grid);
        }
        if !writings.is_empty() && groups.is_none() {
            let mut grid = div().flex().flex_wrap().gap(px(GAP));
            let library = self.library.clone();
            for (i, tile) in writings.iter().enumerate() {
                if let Tile::Writing(name) = tile
                    && let Some(writing) = library.find(name)
                {
                    grid = grid.child(self.page_tile(folders.len() + i, writing, &theme, cx));
                }
            }
            body = body
                .when(headed, |b| b.child(Self::section(&theme, "Recent", None)))
                .child(grid);
        }
        if folders.is_empty() && writings.is_empty() && groups.is_none_or(|g| g.is_empty()) {
            let empty = if self.dir.is_some() {
                "Nothing here yet. The pen starts a writing, the … menu has the rest."
            } else {
                "No binders yet. Make one from the … menu, or right-click here."
            };
            body = body.child(
                div()
                    .pt(px(48.))
                    .text_color(c.muted_foreground)
                    .child(empty),
            );
        }

        let narrow = window.viewport_size().width < px(crate::library::DOCK_WIDTH);
        let top = self.top_bar(narrow, &theme, cx);
        let menu = self.menu(&theme, cx);
        let space = self.space_menu(&theme, cx);
        let fold = self.fold_menu(&theme, cx);
        div()
            .id("home")
            .key_context("Home")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::open_selected))
            .on_action(cx.listener(Self::rename))
            .on_action(cx.listener(Self::move_to_trash))
            .on_action(cx.listener(Self::parent_folder))
            .on_action(cx.listener(Self::escape))
            .on_action(cx.listener(Self::new_folder))
            .on_drop(
                cx.listener(|this, paths: &gpui::ExternalPaths, window, cx| {
                    let paths = paths.paths().to_vec();
                    this.with_shell(window, cx, move |shell, window, cx| {
                        shell.open_import(paths, window, cx);
                    });
                }),
            )
            .lifted(&theme)
            .drag_over::<gpui::ExternalPaths>({
                let lit = Hsla::from(c.page).blend(crate::ui::mix(c.primary.into(), 8.));
                move |s, _, _, _| s.bg(lit)
            })
            .h_full()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(l.radius_group))
            .font_family(theme::system_ui())
            .text_size(px(13.))
            .text_color(c.foreground)
            .child(top)
            .child(
                div()
                    .id("home-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .debug_selector(|| "home-space".into())
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            this.focus.focus(window, cx);
                            this.selected = None;
                            this.space_menu = Some(SpaceMenu::At(event.position));
                            cx.notify();
                        }),
                    )
                    .child(body),
            )
            .children(menu)
            .children(space)
            .children(fold)
    }
}

#[cfg(test)]
mod tests {
    use super::{parent, when};
    use web_time::{Duration, SystemTime};

    #[test]
    fn times_read_as_a_person_says_them() {
        let ago = |secs: u64| when(SystemTime::now() - Duration::from_secs(secs));
        assert_eq!(ago(10), "just now");
        assert_eq!(ago(40 * 60), "40 min ago");
        assert!(ago(400 * 24 * 3600).contains(", "));
    }

    #[test]
    fn a_folder_goes_up_to_its_binder_then_home() {
        assert_eq!(parent("Novel/Part 1").as_deref(), Some("Novel"));
        assert_eq!(parent("Novel"), None);
    }
}
