//! Home and the binders, as folders and pages. Home shows the binders, then
//! the writings edited last; a binder or a folder in one shows its folders,
//! then its writings in book order. A page opens its writing, a folder opens
//! itself; dropping a page on a folder moves the writing there.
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
use std::time::SystemTime;

use crate::icons::{IconName, icon};
use crate::library::{Library, Writing, binder_colour};
use crate::shell::Shell;
use crate::store::Store;
use crate::theme::{self, Theme};
use crate::tiles;
use crate::ui::field::{FieldEvent, TextField};
use crate::ui::{Chrome, tb_btn};

/// How many writings Home shows under the binders.
const RECENT: usize = 10;
/// A tile's width, round its picture.
const FOLDER_TILE: f32 = 200.;
const PAGE_TILE: f32 = 140.;
const GAP: f32 = 12.;

gpui::actions!(
    home,
    [
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        OpenSelected,
        /// Up to the folder this one is in.
        ParentFolder,
        RenameSelected,
        MoveToTrash,
        NewFolder,
    ]
);

/// Something on the screen a writer can open: a binder or folder by its
/// content-relative path, or a writing by its name.
#[derive(Clone, Debug, PartialEq)]
pub enum Tile {
    Folder(String),
    Writing(String),
}

/// A writing being dragged to a folder.
#[derive(Clone)]
pub struct Dragged {
    pub name: String,
    pub title: String,
}

/// What follows the pointer while a page is dragged.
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
    /// The binder or folder showing; Home when none.
    dir: Option<String>,
    /// The tile the keys are on.
    selected: Option<usize>,
    /// The tile under the pointer, which shows its word count.
    hovered: Option<usize>,
    /// The ⋯ menu: which tile, and where it opens.
    menu: Option<(usize, Point<Pixels>)>,
    /// The trail's "…" menu, where it opens; and where the press that
    /// closed it from outside was, so that press doesn't reopen it.
    fold: Option<Point<Pixels>>,
    fold_closed_at: Option<Point<Pixels>>,
    /// While a page is dragged over another in a binder: that page's tile,
    /// and whether it would go before it.
    drop_at: Option<(usize, bool)>,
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
            fold: None,
            fold_closed_at: None,
            drop_at: None,
            renaming: None,
        }
    }

    pub fn set_library(&mut self, library: Rc<Library>, cx: &mut Context<Self>) {
        // A folder that went away (renamed, trashed) leaves for the one above.
        while let Some(dir) = &self.dir {
            if library.folders.iter().any(|f| f == dir) {
                break;
            }
            self.dir = parent(dir);
        }
        self.library = library;
        self.selected = None;
        self.hovered = None;
        self.menu = None;
        self.fold = None;
        cx.notify();
    }

    /// Shows a binder or a folder in one, or Home.
    pub fn show(&mut self, dir: Option<String>, cx: &mut Context<Self>) {
        self.dir = dir;
        self.selected = None;
        self.hovered = None;
        self.menu = None;
        self.fold = None;
        self.renaming = None;
        cx.notify();
    }

    /// The binder or folder showing, if not Home.
    pub fn dir(&self) -> Option<&str> {
        self.dir.as_deref()
    }

    /// The binder showing, or holding the folder showing.
    pub fn binder(&self) -> Option<&str> {
        self.dir
            .as_deref()
            .map(|d| d.split('/').next().unwrap_or(d))
    }

    /// Folders first, then writings, as they're drawn.
    fn tiles(&self) -> (Vec<Tile>, Vec<Tile>) {
        let library = &self.library;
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

    /// Asks the shell to do something once this screen is done updating:
    /// most of what it does comes back here (a reload, a new place).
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
                    shell.go_home(Some(path), window, cx)
                });
            }
            Tile::Writing(name) => {
                let Some(writing) = self.library.find(name) else {
                    return;
                };
                let (path, name) = (writing.path.clone(), writing.name.clone());
                self.with_shell(window, cx, move |shell, window, cx| {
                    shell.open(path, name, window, cx)
                });
            }
        }
    }

    fn up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dir) = &self.dir {
            let target = parent(dir);
            self.with_shell(window, cx, move |shell, window, cx| {
                shell.go_home(target, window, cx)
            });
        }
    }

    fn start_rename(&mut self, tile: Tile, window: &mut Window, cx: &mut Context<Self>) {
        let current = match &tile {
            Tile::Folder(path) => path.rsplit('/').next().unwrap_or(path).to_string(),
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
        field.update(cx, |field, cx| field.select_all_text(cx));
        self.renaming = Some(Rename {
            tile,
            field,
            _events: events,
        });
        self.menu = None;
        cx.notify();
    }

    /// Gives the tile being renamed the name typed, unless it's empty.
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
            shell.trash_item(&name, folder, cx)
        });
    }

    /// A copy beside it, which then has the keys.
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
            shell.pick_move(name, folder, window, cx)
        });
    }

    fn pick_status(&mut self, tile: &Tile, window: &mut Window, cx: &mut Context<Self>) {
        let Tile::Writing(name) = tile else { return };
        let name = name.clone();
        self.with_shell(window, cx, move |shell, window, cx| {
            shell.pick_status(name, window, cx)
        });
    }

    /// Puts the keys on `tile`, if it's showing.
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

    /// The selected tile, unless a name is being typed: then the keys are
    /// the field's.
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

    /// An arrow key: the first tile, or the next one that way.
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
    /// Esc shuts an open menu, or else goes up a folder.
    fn escape(&mut self, _: &crate::shell::Escape, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_some() || self.fold.is_some() {
            self.menu = None;
            self.fold = None;
            cx.notify();
        } else {
            self.parent_folder(&ParentFolder, window, cx);
        }
    }
    /// ⇧⌘N: a new folder here, its name ready to type.
    fn new_folder(&mut self, _: &NewFolder, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self.dir.clone();
        let home = cx.entity();
        self.with_shell(window, cx, move |shell, window, cx| {
            if let Some(path) = shell.new_folder(dir.as_deref(), cx) {
                home.update(cx, |home, cx| {
                    home.start_rename(Tile::Folder(path), window, cx)
                });
            }
        });
    }

    /// The tile an arrow key moves to: along the row, or to the nearest one
    /// in the row above or below, across the folders and the pages.
    fn step(&self, from: usize, key: &str, window: &Window) -> usize {
        let (folders, writings) = self.tiles();
        let count = folders.len() + writings.len();
        match key {
            "left" => return from.saturating_sub(1),
            "right" => return (from + 1).min(count - 1),
            _ => {}
        }
        // Each tile's (row, middle) as the grid wraps them.
        let width = f32::from(window.viewport_size().width) - 264. - 36. - 2. * 36.;
        let per_row = |tile: f32| (((width + GAP) / (tile + GAP)).floor() as usize).max(1);
        let mut places = Vec::with_capacity(count);
        let mut row = 0;
        for (len, tile) in [(folders.len(), FOLDER_TILE), (writings.len(), PAGE_TILE)] {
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

    // ----- drawing -------------------------------------------------------

    /// `narrow`: the library doesn't fit beside home, so a button opens it.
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
                                shell.go_home(target, window, cx)
                            });
                        }))
                };
                let slash = || div().flex_none().text_color(c.placeholder).child("/");
                // Past three, the middle folds into a "…" that lists it.
                let last = parts.len() - 1;
                let folded = parts.len() > 3;
                for (i, part) in parts.iter().enumerate() {
                    // The "…" stands for 1..last - 1, at 1.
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
                                // Room for the pressed fill, not more gap.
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

        let in_dir = self.dir.clone();
        let import = tb_btn(
            "import",
            IconName::FileInput,
            crate::keymap::with_hint("Import…", &crate::shell::Import, cx),
        )
        .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::shell::Import), cx))
        .render(theme);
        let export = self.dir.is_some().then(|| {
            tb_btn("export", IconName::Share, "Export…")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.with_shell(window, cx, move |shell, window, cx| {
                        shell.open_export(window, cx)
                    });
                }))
                .render(theme)
        });
        let folder_tip = crate::keymap::with_hint(
            if self.dir.is_some() {
                "New folder"
            } else {
                "New binder"
            },
            &NewFolder,
            cx,
        );
        let new_folder = tb_btn("new-folder", IconName::FolderPlus, folder_tip)
            .on_click(cx.listener(|this, _, window, cx| this.new_folder(&NewFolder, window, cx)))
            .render(theme);
        let writing_tip = crate::keymap::with_hint("New writing", &crate::shell::NewWriting, cx);
        let new_writing = tb_btn("new-writing", IconName::SquarePen, writing_tip)
            .accent(true)
            .on_click(cx.listener(move |this, _, window, cx| {
                let dir = in_dir.clone().unwrap_or_default();
                this.with_shell(window, cx, move |shell, window, cx| {
                    shell.create(&dir, "Untitled", window, cx)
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
            .children(narrow.then(|| {
                tb_btn(
                    "library",
                    IconName::PanelLeft,
                    crate::keymap::with_hint("Library", &crate::shell::ToggleLibrary, cx),
                )
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(crate::shell::ToggleLibrary), cx)
                })
                .render(theme)
            }))
            .child(crumbs.flex_1())
            .child(import)
            .children(export)
            .child(new_folder)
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

    /// A tile's frame: its highlight, hover, click, right-click and menu.
    fn tile_frame(
        &self,
        index: usize,
        tile: &Tile,
        width: f32,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let c = theme.colors();
        // Selected wears a ring, hovered only the fill, so the two read
        // apart; the ⋯ button shows on either.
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
            // The ⋯ button, on the tile the pointer is over.
            .when(lit, |d| {
                let (fill, well_shade) = (c.fill, c.well_shade);
                let lifted = Hsla::from(c.riser).blend(crate::ui::mix(c.foreground.into(), 4.));
                d.child(
                    div()
                        .id(SharedString::from(format!("more-{index}")))
                        .absolute()
                        .top(px(8.))
                        .right(px(8.))
                        .size(px(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(7.))
                        .raised(theme)
                        .hover(move |s| s.bg(lifted))
                        .active(move |s| {
                            s.bg(fill)
                                .shadow(vec![crate::ui::shadow(0., 1., 2., 0., well_shade, true)])
                        })
                        .child(icon(IconName::Ellipsis, 14., 2.).text_color(c.muted_foreground))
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

    /// The tile's name, or the field renaming it.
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
            // A click anywhere else keeps the name typed, as Finder does.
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
        let binder = path.split('/').next().unwrap_or(path);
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
        let label = path.rsplit('/').next().unwrap_or(path).to_string();
        let target = path.to_string();
        let drop_fill = c.selection;
        self.tile_frame(index, &tile, FOLDER_TILE, theme, cx)
            .drag_over::<Dragged>(move |s, _, _, _| s.bg(drop_fill))
            .on_drop(cx.listener(move |this, dragged: &Dragged, window, cx| {
                let (name, target) = (dragged.name.clone(), target.clone());
                this.with_shell(window, cx, move |shell, _, cx| {
                    shell.move_writing(&name, &target, cx)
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
        let mut meta = Vec::new();
        if self.dir.is_none() {
            meta.extend(writing.binder.clone());
        }
        // The pointer swaps when it was edited for how long it is.
        if hovered {
            meta.push(words_label(writing.words));
            if writing.left_out {
                meta.push("not exported".into());
            }
        } else if self.dir.is_none() {
            meta.push(when(writing.edited));
        }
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
            .tile_frame(index, &tile, PAGE_TILE, theme, cx)
            .on_drag(dragged, |dragged, _, _, cx| {
                cx.new(|_| Ghost(dragged.title.clone()))
            });
        // In a binder, pages dropped on pages change the book's order.
        if let Some(dir) = self.dir.clone() {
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
                    let (dir, moved, target) = (dir.clone(), dragged.name.clone(), target.clone());
                    this.with_shell(window, cx, move |shell, _, cx| {
                        shell.reorder(&dir, &moved, &target, before, cx)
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
                // In the gap between the tiles.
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
                tiles::page(&title, &writing.opening, theme),
                writing.left_out,
                theme,
            ))
            .child(self.name_line(&tile, title, dot, theme, cx))
            .child(Self::meta_line(meta.join(" · "), theme))
            .into_any_element()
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
        if writing {
            items.push((
                "Duplicate",
                String::new(),
                false,
                |this, tile, window, cx| this.duplicate(tile, window, cx),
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
        items.push((
            "Show in folder",
            String::new(),
            false,
            |this, tile, window, cx| this.reveal(tile, window, cx),
        ));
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
    /// The folders the trail folded away, under its "…".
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
                            shell.go_home(Some(target), window, cx)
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

/// What the export leaves out shows faded, as in its contents: under a
/// wash of the page, since opacity would show its layers through each other.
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

/// The folder above `dir`, or Home above a binder.
fn parent(dir: &str) -> Option<String> {
    dir.rsplit_once('/').map(|(up, _)| up.to_string())
}

fn writings_label(count: usize) -> String {
    match count {
        1 => "1 writing".into(),
        n => format!("{n} writings"),
    }
}

pub fn words_label(words: usize) -> String {
    match words {
        1 => "1 word".into(),
        _ => format!("{} words", crate::stats::grouped(words)),
    }
}

/// A folder's badge: "Edited 2h" today, else the day it was.
fn edited_badge(time: SystemTime) -> String {
    let then: DateTime<Local> = time.into();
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

/// When, as a person says it: "40 min ago", "yesterday", "Monday", "Dec 9".
pub fn when(time: std::time::SystemTime) -> String {
    let then: DateTime<Local> = time.into();
    let now = Local::now();
    let minutes = (now - then).num_minutes();
    let days = (now.date_naive() - then.date_naive()).num_days();
    match () {
        _ if minutes < 1 => "just now".into(),
        _ if minutes < 60 => format!("{minutes} min ago"),
        _ if days == 0 && minutes < 120 => "an hour ago".into(),
        _ if days == 0 => format!("{} hours ago", minutes / 60),
        _ if days == 1 => "yesterday".into(),
        _ if days < 7 => then.format("%A").to_string(),
        _ if then.format("%Y").to_string() == now.format("%Y").to_string() => {
            then.format("%b %-d").to_string()
        }
        _ => then.format("%b %-d, %Y").to_string(),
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
        // Home heads its binders and its recent writings. In a folder the
        // tiles' look tells folders from writings, and with one kind the
        // grid speaks for itself, so neither is headed.
        let headed = self.dir.is_none() && !folders.is_empty() && !writings.is_empty();
        body = body.when(!headed, |b| b.pt(px(20.)));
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
        if !writings.is_empty() {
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
        if folders.is_empty() && writings.is_empty() {
            let empty = if self.dir.is_some() {
                "Nothing here yet. New makes a writing."
            } else {
                "No binders yet. The folder button makes one."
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
            // Files and folders dropped here open import, ready to go in
            // where home is showing.
            .on_drop(
                cx.listener(|this, paths: &gpui::ExternalPaths, window, cx| {
                    let paths = paths.paths().to_vec();
                    this.with_shell(window, cx, move |shell, window, cx| {
                        shell.open_import(paths, window, cx)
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
                    .child(body),
            )
            .children(menu)
            .children(fold)
    }
}

#[cfg(test)]
mod tests {
    use super::{parent, when, words_label};
    use std::time::{Duration, SystemTime};

    #[test]
    fn times_read_as_a_person_says_them() {
        let ago = |secs: u64| when(SystemTime::now() - Duration::from_secs(secs));
        assert_eq!(ago(10), "just now");
        assert_eq!(ago(40 * 60), "40 min ago");
        assert!(ago(400 * 24 * 3600).contains(", "));
    }

    #[test]
    fn word_counts_group_thousands() {
        assert_eq!(words_label(1), "1 word");
        assert_eq!(words_label(640), "640 words");
        assert_eq!(words_label(18430), "18,430 words");
        assert_eq!(words_label(1234567), "1,234,567 words");
    }

    #[test]
    fn a_folder_goes_up_to_its_binder_then_home() {
        assert_eq!(parent("Novel/Part 1").as_deref(), Some("Novel"));
        assert_eq!(parent("Novel"), None);
    }
}
