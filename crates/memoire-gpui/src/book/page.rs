//! Drawing the manuscript: its title, the parts and the line between scenes,
//! each scene's paragraphs, and the row that shows more or less of a long one.

use super::*;
use crate::editor::{BookPage, Frame};
use crate::icons::{IconName, icon};
use crate::scene::status_colour;
use crate::stats::grouped;
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, MouseMoveEvent,
    ParentElement, Render, StatefulInteractiveElement, Styled, WeakEntity, div, prelude::*,
};

struct Drawing {
    page: Rc<BookPage>,
    binder: String,
    scenes: Vec<(Rc<Leaf>, Entity<EditorView>)>,
    starts: Vec<usize>,
    end: usize,
    active: usize,
    frames: HashMap<usize, Rc<Frame>>,
    drawn: Rc<RefCell<BTreeSet<usize>>>,
    book: WeakEntity<BookView>,
}

impl Drawing {
    fn item(&mut self, ix: usize, window: &mut Window, cx: &mut App) -> AnyElement {
        if ix < BOOK_HEADER {
            let count = match self.scenes.len() {
                1 => "1 writing".to_string(),
                n => format!("{n} writings"),
            };
            let title = self.page.title(&self.binder, &count);
            return self.page.sheet(title, true, false);
        }
        if ix >= self.end {
            return self.page.sheet(self.page.footer(), false, true);
        }
        let i = self.starts.partition_point(|start| *start <= ix) - 1;
        self.scene_item(i, ix - self.starts[i], window, cx)
    }

    fn scene_item(
        &mut self,
        i: usize,
        item: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let (leaf, editor) = self.scenes[i].clone();
        let blocks = editor.read(cx).block_count();
        if item <= blocks && editor.read(cx).scroll().hides(item) {
            return div().into_any_element();
        }
        self.drawn.borrow_mut().insert(i);
        let content = if item == 0 {
            self.seam(i, &leaf)
        } else if item > blocks {
            self.more_or_less(i, editor.read(cx))
        } else {
            let frame = self.frame(i, &editor, window, cx);
            self.block(i, item, editor.read(cx), &frame, cx)
        };
        editor.read(cx).note_drawn(item);
        self.page.sheet(content, false, false)
    }

    fn frame(
        &mut self,
        i: usize,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut App,
    ) -> Rc<Frame> {
        let (page, active) = (&self.page, i == self.active);
        self.frames
            .entry(i)
            .or_insert_with(|| {
                editor.update(cx, |editor, cx| editor.frame(active, page, window, cx))
            })
            .clone()
    }

    fn block(
        &self,
        i: usize,
        item: usize,
        editor: &EditorView,
        frame: &Frame,
        cx: &App,
    ) -> AnyElement {
        let block = editor.draw_block(item - 1, frame, &self.page, cx);
        let last_shown = editor.scroll().fold() == Some(item);
        let has_caret = i == self.active && editor.caret_item() == Some(item);
        if last_shown && !has_caret {
            self.page.faded(block)
        } else {
            block
        }
    }

    fn more_or_less(&self, i: usize, editor: &EditorView) -> AnyElement {
        let folded = editor.scroll().fold().is_some();
        let hidden = editor.hidden_words();
        let label = if hidden > 0 {
            format!("Continue reading, {} more words", grouped(hidden))
        } else if !folded && editor.fold_at().is_some() {
            "Show less".to_string()
        } else {
            return div().into_any_element();
        };
        let page = &self.page;
        let c = page.theme.colors();
        let foreground = c.foreground;
        let glyph = if folded {
            IconName::ChevronDown
        } else {
            IconName::ChevronUp
        };
        let book = self.book.clone();
        let row = div()
            .id(("more", i))
            .debug_selector(move || format!("more-{i}"))
            .flex()
            .items_center()
            .gap(px(5.))
            .cursor_pointer()
            .font_family(theme::system_ui())
            .text_size(px(12.))
            .line_height(px(16.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(c.muted_foreground)
            .hover(move |s| s.text_color(foreground))
            .child(label)
            .child(icon(glyph, 12., 2.).text_color(c.muted_foreground))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                book.update(cx, |book, cx| book.fold(i, !folded, cx)).ok();
            });
        div()
            .flex()
            .pt(px(0.75 * page.theme.rem()))
            .child(row)
            .into_any_element()
    }

    fn seam(&self, i: usize, leaf: &Rc<Leaf>) -> AnyElement {
        let page = &self.page;
        let theme = &page.theme;
        let c = theme.colors();
        let rem = theme.rem();
        let muted = c.muted_foreground;
        let foreground = c.foreground;
        let (open, book) = (leaf.clone(), self.book.clone());
        let row = div()
            .relative()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(20.))
            .font_family(theme::system_ui())
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(muted)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(leaf.label.clone()),
            )
            .children(leaf.status.as_deref().map(|status| {
                div()
                    .flex_none()
                    .size(px(7.))
                    .rounded_full()
                    .bg(status_colour(status, c))
            }))
            .child(div().flex_1().min_w(px(16.)).h(px(1.)).bg(c.hair))
            .child(
                div()
                    .id(("open-alone", i))
                    .debug_selector(move || format!("open-alone-{i}"))
                    .absolute()
                    .right_0()
                    .pl(px(8.))
                    .bg(page.ground())
                    .cursor_pointer()
                    .opacity(0.)
                    .group_hover("seam", |s| s.opacity(1.))
                    .hover(move |s| s.text_color(foreground))
                    .child("Open alone")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        let name = open.name.clone();
                        book.update(cx, |_, cx| cx.emit(BookEvent::OpenAlone(name)))
                            .ok();
                    }),
            );
        let above = match (i, leaf.parts.is_empty()) {
            (0, _) => 0.,
            (_, true) => 3.5 * rem,
            (_, false) => 2.5 * rem,
        };
        div()
            .id(("seam", i))
            .debug_selector(move || format!("seam-{i}"))
            .group("seam")
            .cursor_default()
            .pt(px(above))
            .pb(px(0.25 * rem))
            .children(
                leaf.parts
                    .iter()
                    .map(|part| page.part(&part.label, part.depth.min(3) as u8)),
            )
            .when(!leaf.parts.is_empty(), |seam| {
                seam.child(div().h(px(1.75 * rem)))
            })
            .child(row)
            .into_any_element()
    }
}

impl BookView {
    fn drawing(&self, page: Rc<BookPage>, cx: &Context<Self>) -> Drawing {
        let starts = self.starts(cx);
        let last = self.scenes.last().map(|s| s.editor.read(cx).item_count());
        Drawing {
            page,
            binder: self.binder.clone(),
            scenes: self
                .scenes
                .iter()
                .map(|scene| (scene.leaf.clone(), scene.editor.clone()))
                .collect(),
            end: starts.last().copied().unwrap_or(BOOK_HEADER) + last.unwrap_or(0),
            starts,
            active: self.active,
            frames: HashMap::new(),
            drawn: self.drawn.clone(),
            book: cx.weak_entity(),
        }
    }

    fn begin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_focus(window, cx);
        let page_width = theme::theme(cx).page_width;
        if self.page_width != page_width {
            self.page_width = page_width;
            self.list.remeasure();
        }
        self.active_editor().clone().update(cx, |editor, cx| {
            editor.begin(window, cx);
            editor.clear_laid();
        });
        for i in std::mem::take(&mut *self.drawn.borrow_mut()) {
            if let Some(scene) = self.scenes.get(i) {
                scene.editor.read(cx).clear_laid();
            }
        }
        if self.list.viewport_bounds().size.width == px(0.) {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
    }

    fn overlays(&self, page: &BookPage, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hovered = self.hovered.filter(|i| *i != self.active);
        [Some(self.active), hovered]
            .into_iter()
            .flatten()
            .filter_map(|i| self.scenes.get(i))
            .flat_map(|scene| {
                scene
                    .editor
                    .update(cx, |editor, cx| editor.overlays(&page.theme, cx))
            })
            .collect()
    }
}

impl Render for BookView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.begin(window, cx);
        let page = Rc::new(BookPage::new(theme::theme(cx), &self.list, window));
        let mut drawing = self.drawing(page.clone(), cx);
        let list = page.list(&self.list, move |ix, window, cx| {
            drawing.item(ix, window, cx)
        });
        let overlays = self.overlays(&page, cx);
        self.active_editor()
            .clone()
            .update(cx, |editor, cx| editor.wire(div().id("book"), cx))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::right_click))
            .on_mouse_move(cx.listener(|book, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button.is_none() {
                    book.hover(event.position, cx);
                }
            }))
            .on_hover(cx.listener(|book, hovered: &bool, _, cx| {
                if !*hovered {
                    book.pointer_left(cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .size_full()
            .text_color(page.body_color())
            .font_family(theme::SERIF)
            .child(list)
            .children(overlays)
    }
}
