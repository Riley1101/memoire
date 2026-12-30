//! A binder's manuscript: every writing in it on one page, in book order, each
//! still its own file with its own editor, saving and undo. The editors share
//! one list, so only what is on screen is drawn.
//!
//! Two scenes matter at a time. The active one holds the caret and takes the
//! keys. The current one is what the toolbar and the side panel are about: it
//! follows the caret while writing and the page while scrolling, so scrolling
//! past a scene never moves the caret into it.
//!
//! A long scene shows only its first paragraphs until it is asked for more, or
//! the caret goes past them.

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, ListState, MouseDownEvent,
    MouseUpEvent, Pixels, Point, Subscription, Task, Window, px,
};
use memoire_core::name;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use std::time::Duration;

use crate::editor::{BOOK_HEADER, Edge, EditorView, Runs, SaveStatus, Scroll, Spot, new_list};
use crate::library::Library;
use crate::theme::{self, PageWidth};

const FOLLOW_DELAY: Duration = Duration::from_millis(120);
const READING_LINE: f32 = 0.25;

#[derive(Clone, Debug, PartialEq)]
pub struct Leaf {
    pub name: String,
    pub label: String,
    pub status: Option<String>,
    pub parts: Vec<Part>,
    pub depth: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub label: String,
    pub depth: usize,
}

pub fn leaves(library: &Library, binder: &str) -> Vec<Leaf> {
    let mut waiting: Vec<Part> = Vec::new();
    let mut leaves = Vec::new();
    for entry in library.outline(binder).iter().cloned() {
        if entry.folder {
            waiting.retain(|part| part.depth < entry.depth);
            waiting.push(Part {
                label: entry.label,
                depth: entry.depth,
            });
        } else {
            leaves.push(Leaf {
                status: library.find(&entry.path).and_then(|w| w.status.clone()),
                name: entry.path,
                label: entry.label,
                parts: std::mem::take(&mut waiting),
                depth: entry.depth,
            });
        }
    }
    leaves
}

pub enum BookEvent {
    Moved(String),
    OpenAlone(String),
}

impl EventEmitter<BookEvent> for BookView {}

struct Scene {
    leaf: Rc<Leaf>,
    editor: Entity<EditorView>,
    _events: [Subscription; 2],
}

pub struct BookView {
    binder: String,
    scenes: Vec<Scene>,
    list: ListState,
    active: usize,
    current: usize,
    caret: Option<(editor_core::SelectionRange, u64)>,
    drawn: Rc<RefCell<BTreeSet<usize>>>,
    hovered: Option<usize>,
    follow: Option<Task<()>>,
    held: bool,
    focus_mode: bool,
    page_width: PageWidth,
    kept: Option<Kept>,
}

struct Kept {
    name: String,
    spot: Spot,
    caret: (editor_core::SelectionRange, u64),
}

impl BookView {
    pub fn new(
        binder: String,
        scenes: Vec<(Leaf, Entity<EditorView>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let scenes = scenes
            .into_iter()
            .map(|(leaf, editor)| Self::scene(leaf, editor, window, cx))
            .collect();
        let mut book = Self {
            binder,
            scenes,
            list: new_list(0),
            active: 0,
            current: 0,
            caret: None,
            drawn: Rc::default(),
            hovered: None,
            follow: None,
            held: false,
            focus_mode: false,
            page_width: theme::theme(cx).page_width,
            kept: None,
        };
        book.arrange(cx);
        book
    }

    fn scene(
        leaf: Leaf,
        editor: Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Scene {
        let events = [
            cx.observe(&editor, Self::editor_changed),
            cx.subscribe_in(&editor, window, |book, editor, edge: &Edge, window, cx| {
                book.cross(editor, edge, window, cx);
            }),
        ];
        Scene {
            leaf: Rc::new(leaf),
            editor,
            _events: events,
        }
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        let counts: Vec<usize> = self
            .scenes
            .iter()
            .map(|scene| scene.editor.read(cx).item_count())
            .collect();
        let total = BOOK_HEADER + counts.iter().sum::<usize>() + 1;
        let runs: Runs = Rc::new(RefCell::new(counts));
        self.list = new_list(total);
        for (i, scene) in self.scenes.iter().enumerate() {
            let (list, runs) = (self.list.clone(), runs.clone());
            scene.editor.update(cx, |editor, cx| {
                let fold = if editor.scroll().is_shared() {
                    editor.scroll().fold()
                } else {
                    editor.fold_at()
                };
                editor.share_list(Scroll::shared(list, runs, i, fold), cx);
            });
        }
        let book = cx.weak_entity();
        self.list.set_scroll_handler(move |_, _, cx| {
            book.update(cx, Self::scrolled).ok();
        });
        cx.notify();
    }

    pub fn binder(&self) -> &str {
        &self.binder
    }

    pub fn has(&self, name: &str) -> bool {
        self.index_of(name).is_some()
    }

    pub fn has_inside(&self, path: &str, folder: bool) -> bool {
        self.leaves()
            .any(|leaf| leaf.name == path || (folder && name::is_within(&leaf.name, path)))
    }

    fn index_of(&self, name: &str) -> Option<usize> {
        self.scenes.iter().position(|scene| scene.leaf.name == name)
    }

    pub fn editor(&self, name: &str) -> Option<&Entity<EditorView>> {
        self.index_of(name).map(|i| &self.scenes[i].editor)
    }

    pub fn active_editor(&self) -> &Entity<EditorView> {
        &self.scenes[self.active].editor
    }

    pub fn current_name(&self) -> &str {
        &self.scenes[self.current].leaf.name
    }

    pub fn current(&self) -> usize {
        self.current
    }

    pub fn leaves(&self) -> impl Iterator<Item = &Leaf> {
        self.scenes.iter().map(|scene| &*scene.leaf)
    }

    pub fn word_count(&self, cx: &App) -> usize {
        self.scenes
            .iter()
            .map(|scene| scene.editor.read(cx).word_count())
            .sum()
    }

    pub fn failed(&self, cx: &App) -> Option<(Entity<EditorView>, String)> {
        self.scenes
            .iter()
            .find_map(|scene| match scene.editor.read(cx).save_status() {
                SaveStatus::Failed(error) => Some((scene.editor.clone(), error)),
                _ => None,
            })
    }

    pub fn save(&self, cx: &mut Context<Self>) -> bool {
        let mut saved = true;
        for scene in &self.scenes {
            saved &= scene.editor.update(cx, EditorView::save_if_dirty);
        }
        saved
    }

    pub fn set_focus_mode(&mut self, on: bool, cx: &mut Context<Self>) {
        self.focus_mode = on;
        for scene in &self.scenes {
            scene
                .editor
                .update(cx, |editor, cx| editor.set_focus_mode(on, cx));
        }
        cx.notify();
    }

    pub fn hold(&mut self, held: bool, cx: &mut Context<Self>) {
        self.held = held;
        if held {
            self.make_active(self.current, cx);
        }
    }

    pub fn place(&self, cx: &App) -> (String, Spot) {
        let scene = &self.scenes[self.current];
        (scene.leaf.name.clone(), scene.editor.read(cx).spot())
    }

    pub fn return_to(
        &mut self,
        name: &str,
        spot: Option<Spot>,
        keep_caret: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(i) = self.index_of(name) else {
            return;
        };
        self.make_active(i, cx);
        let editor = self.scenes[i].editor.clone();
        let spot = spot.filter(|spot| !editor.read(cx).scroll().hides(spot.item));
        editor.update(cx, |editor, cx| match spot {
            Some(spot) => {
                if !keep_caret {
                    editor.caret_to_spot(spot, cx);
                }
                editor.land(spot, cx);
            }
            None => {
                if !keep_caret {
                    editor.come_in(true, None, cx);
                }
                editor.scroll_to_header(cx);
            }
        });
        self.caret = Some(editor.read(cx).caret_state());
        editor.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub fn keep_place(&mut self, name: &str, spot: Spot, cx: &App) {
        self.kept = self.editor(name).map(|editor| Kept {
            name: name.to_string(),
            spot,
            caret: editor.read(cx).caret_state(),
        });
    }

    pub fn kept_place(&self, name: &str, cx: &App) -> Option<Spot> {
        let kept = self.kept.as_ref().filter(|kept| kept.name == name)?;
        let editor = self.editor(name)?.read(cx);
        (editor.scroll().hides(kept.spot.item) && editor.caret_state() == kept.caret)
            .then_some(kept.spot)
    }

    fn fold(&mut self, i: usize, folded: bool, cx: &mut Context<Self>) {
        let Some(scene) = self.scenes.get(i) else {
            return;
        };
        scene.editor.clone().update(cx, |editor, cx| {
            let begun_above = editor.scroll().is_above(0);
            editor.set_folded(folded, cx);
            if folded && editor.caret_hidden() {
                editor.come_in(true, None, cx);
            }
            if folded && begun_above {
                editor.scroll_to_header(cx);
            }
            editor.hold_still();
        });
        cx.notify();
    }

    pub fn holds_caret(&self, name: &str) -> bool {
        self.scenes[self.active].leaf.name == name
    }

    pub fn contains(&self, editor: &Entity<EditorView>) -> bool {
        self.scenes.iter().any(|scene| scene.editor == *editor)
    }

    pub fn editors(&self) -> HashMap<String, Entity<EditorView>> {
        self.scenes
            .iter()
            .map(|scene| (scene.leaf.name.clone(), scene.editor.clone()))
            .collect()
    }

    pub fn show_top(&mut self, cx: &mut Context<Self>) {
        self.list.scroll_to(gpui::ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        });
        cx.notify();
    }

    pub fn release(&mut self, name: &str, cx: &mut Context<Self>) -> Option<Entity<EditorView>> {
        let editor = self.editor(name)?.clone();
        editor.update(cx, |editor, _| editor.own_list());
        Some(editor)
    }

    pub fn replace(
        &mut self,
        name: &str,
        editor: Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(i) = self.index_of(name) else {
            return;
        };
        let old = self.scenes[i].editor.read(cx);
        let (spot, folded) = (old.spot(), old.scroll().fold().is_some());
        let leaf = (*self.scenes[i].leaf).clone();
        editor.update(cx, |editor, cx| editor.set_focus_mode(self.focus_mode, cx));
        self.scenes[i] = Self::scene(leaf, editor, window, cx);
        self.arrange(cx);
        if !folded {
            self.fold(i, false, cx);
        }
        self.return_to(name, Some(spot), true, window, cx);
    }

    pub fn follow_library(&mut self, mut leaves: Vec<Leaf>, cx: &mut Context<Self>) {
        leaves.retain(|leaf| self.has(&leaf.name));
        if self.leaves().eq(leaves.iter()) {
            return;
        }
        let same_order = leaves
            .iter()
            .map(|leaf| &leaf.name)
            .eq(self.scenes.iter().map(|scene| &scene.leaf.name));
        let (name, spot) = self.place(cx);
        let caret = self.scenes[self.active].leaf.name.clone();
        let mut old: HashMap<String, Scene> = self
            .scenes
            .drain(..)
            .map(|scene| (scene.leaf.name.clone(), scene))
            .collect();
        for leaf in leaves {
            if let Some(mut scene) = old.remove(&leaf.name) {
                scene.leaf = Rc::new(leaf);
                self.scenes.push(scene);
            }
        }
        if same_order {
            cx.notify();
            return;
        }
        let mut unsaved: Vec<Scene> = old
            .into_values()
            .filter(|scene| scene.editor.read(cx).is_dirty())
            .collect();
        unsaved.sort_by(|a, b| a.leaf.name.cmp(&b.leaf.name));
        self.scenes.append(&mut unsaved);
        self.drawn.borrow_mut().clear();
        self.hovered = None;
        self.current = self.index_of(&name).unwrap_or(0);
        self.active = self.index_of(&caret).unwrap_or(self.current);
        self.arrange(cx);
        let editor = self.scenes[self.current].editor.clone();
        if self.current_name() == name {
            editor.update(cx, |editor, cx| editor.land(spot, cx));
        } else {
            editor.update(cx, EditorView::scroll_to_header);
            cx.emit(BookEvent::Moved(self.current_name().to_string()));
        }
    }

    fn editor_changed(&mut self, editor: Entity<EditorView>, cx: &mut Context<Self>) {
        if editor == *self.active_editor() {
            let caret = Some(editor.read(cx).caret_state());
            if caret != self.caret {
                self.caret = caret;
                self.follow = None;
                self.make_current(self.active, cx);
            }
        }
        cx.notify();
    }

    fn make_active(&mut self, i: usize, cx: &mut Context<Self>) {
        self.follow = None;
        if i != self.active {
            self.active_editor().update(cx, EditorView::deselect);
            self.active = i;
        }
        self.caret = Some(self.active_editor().read(cx).caret_state());
        self.make_current(i, cx);
        cx.notify();
    }

    fn make_current(&mut self, i: usize, cx: &mut Context<Self>) {
        if i != self.current {
            self.current = i;
            cx.emit(BookEvent::Moved(self.current_name().to_string()));
            cx.notify();
        }
    }

    fn scrolled(&mut self, cx: &mut Context<Self>) {
        if let Some(scene) = self.hovered.and_then(|i| self.scenes.get(i)) {
            scene.editor.update(cx, EditorView::clear_hover);
        }
        if self.held {
            return;
        }
        self.follow = Some(cx.spawn(async move |book, cx| {
            cx.background_executor().timer(FOLLOW_DELAY).await;
            let _ = book.update(cx, |book, cx| {
                let i = book.in_view(cx);
                book.make_current(i, cx);
            });
        }));
    }

    fn in_view(&self, cx: &App) -> usize {
        let view = self.list.viewport_bounds();
        self.scene_at(view.top() + view.size.height * READING_LINE, cx)
    }

    fn starts(&self, cx: &App) -> Vec<usize> {
        let mut next = BOOK_HEADER;
        self.scenes
            .iter()
            .map(|scene| {
                let start = next;
                next += scene.editor.read(cx).item_count();
                start
            })
            .collect()
    }

    fn scene_at(&self, y: Pixels, cx: &App) -> usize {
        let starts = self.starts(cx);
        let top = self.list.logical_scroll_top().item_ix;
        let first = starts.partition_point(|start| *start < top).max(1) - 1;
        let begins_above = |start: &&usize| {
            self.list
                .bounds_for_item(**start)
                .is_some_and(|header| header.top() <= y)
        };
        first
            + starts
                .iter()
                .skip(first + 1)
                .take_while(begins_above)
                .count()
    }

    fn cross(
        &mut self,
        from: &Entity<EditorView>,
        edge: &Edge,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self.scenes.iter().position(|scene| scene.editor == *from) else {
            return;
        };
        let to = if edge.forward {
            Some(at + 1).filter(|to| *to < self.scenes.len())
        } else {
            at.checked_sub(1)
        };
        let Some(to) = to else { return };
        self.make_active(to, cx);
        let editor = self.active_editor().clone();
        editor.update(cx, |editor, cx| editor.come_in(edge.forward, edge.x, cx));
        editor.focus_handle(cx).focus(window, cx);
    }

    fn follow_focus(&mut self, window: &Window, cx: &mut Context<Self>) {
        let focused = self
            .scenes
            .iter()
            .position(|scene| scene.editor.focus_handle(cx).is_focused(window));
        if let Some(i) = focused.filter(|i| *i != self.active) {
            self.make_active(i, cx);
        }
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.prevent_default();
        self.make_active(self.scene_at(event.position.y, cx), cx);
        let editor = self.active_editor().clone();
        editor.update(cx, |editor, cx| editor.mouse_down(event, window, cx));
    }

    fn right_click(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.prevent_default();
        self.make_active(self.scene_at(event.position.y, cx), cx);
        let editor = self.active_editor().clone();
        editor.update(cx, |editor, cx| editor.right_click(event, window, cx));
    }

    fn mouse_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.active_editor().clone();
        editor.update(cx, |editor, cx| editor.mouse_up(event, window, cx));
    }

    fn hover(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let i = self.scene_at(at.y, cx);
        if self.hovered != Some(i) {
            self.pointer_left(cx);
            self.hovered = Some(i);
        }
        let editor = self.scenes[i].editor.clone();
        editor.update(cx, |editor, cx| editor.hover_mentions(at, cx));
    }

    fn pointer_left(&mut self, cx: &mut Context<Self>) {
        if let Some(scene) = self.hovered.take().and_then(|i| self.scenes.get(i)) {
            scene.editor.update(cx, EditorView::pointer_left);
        }
    }
}

impl Focusable for BookView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.active_editor().focus_handle(cx)
    }
}

mod page;
#[cfg(test)]
mod tests;
