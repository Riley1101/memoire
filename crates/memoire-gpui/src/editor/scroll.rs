//! Where a writing sits in the list that scrolls it. On its own it has a list
//! to itself; in a binder's manuscript every writing shares one, and each keeps
//! to its own run of items there. Item numbers here are always the writing's
//! own: its header is 0, its first block 1.
//!
//! In a manuscript a long writing is folded to its first items. The rest stay
//! in the list but take no room, until something scrolls to one of them.

use gpui::{Bounds, ListAlignment, ListOffset, ListState, Pixels, px};
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

const OVERDRAW: Pixels = px(800.);

pub type Runs = Rc<RefCell<Vec<usize>>>;

pub const BOOK_HEADER: usize = 1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub item: usize,
    pub offset: Pixels,
}

#[derive(Clone)]
pub struct Scroll {
    list: ListState,
    run: Option<(Runs, usize)>,
    fold: Rc<Cell<Option<usize>>>,
}

pub fn new_list(items: usize) -> ListState {
    ListState::new(items, ListAlignment::Top, OVERDRAW)
}

impl Scroll {
    pub fn alone(items: usize) -> Self {
        Self {
            list: new_list(items),
            run: None,
            fold: Rc::default(),
        }
    }

    pub fn shared(list: ListState, runs: Runs, at: usize, fold: Option<usize>) -> Self {
        Self {
            list,
            run: Some((runs, at)),
            fold: Rc::new(Cell::new(fold)),
        }
    }

    pub fn is_shared(&self) -> bool {
        self.run.is_some()
    }

    pub fn list(&self) -> &ListState {
        &self.list
    }

    fn base(&self) -> usize {
        self.run.as_ref().map_or(0, |(runs, at)| {
            BOOK_HEADER + runs.borrow()[..*at].iter().sum::<usize>()
        })
    }

    pub fn fold(&self) -> Option<usize> {
        self.fold.get()
    }

    pub fn set_fold(&self, last: Option<usize>) {
        if self.fold.replace(last) != last
            && let Some((runs, at)) = &self.run
        {
            let count = runs.borrow()[*at];
            self.remeasure_items(0..count);
        }
    }

    pub fn hides(&self, item: usize) -> bool {
        self.fold.get().is_some_and(|last| item > last)
    }

    pub fn unfold_to(&self, item: usize) {
        if self.hides(item) {
            self.set_fold(None);
        }
    }

    pub fn splice(&self, range: Range<usize>, count: usize) {
        if let Some(last) = self.fold.get()
            && range.start <= last
        {
            let shown = range.end.min(last + 1) - range.start;
            self.fold.set(Some(last + count - shown));
        }
        let base = self.base();
        self.list
            .splice(base + range.start..base + range.end, count);
        if let Some((runs, at)) = &self.run {
            let run = &mut runs.borrow_mut()[*at];
            *run = *run + count - range.len();
        }
    }

    pub fn remeasure_items(&self, range: Range<usize>) {
        let base = self.base();
        self.list
            .remeasure_items(base + range.start..base + range.end);
    }

    pub fn remeasure(&self) {
        self.list.remeasure();
    }

    pub fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.list.viewport_bounds()
    }

    pub fn bounds_for_item(&self, item: usize) -> Option<Bounds<Pixels>> {
        self.list.bounds_for_item(self.base() + item)
    }

    pub fn is_above(&self, item: usize) -> bool {
        self.base() + item < self.list.logical_scroll_top().item_ix
    }

    pub fn scroll_by(&self, distance: Pixels) {
        self.list.scroll_by(distance);
    }

    pub fn scroll_to(&self, item: usize, offset: Pixels) {
        self.unfold_to(item);
        self.list.scroll_to(ListOffset {
            item_ix: self.base() + item,
            offset_in_item: offset,
        });
    }

    pub fn scroll_to_reveal_item(&self, item: usize) {
        self.unfold_to(item);
        self.list.scroll_to_reveal_item(self.base() + item);
    }

    pub fn spot(&self, items: usize) -> Spot {
        let top = self.list.logical_scroll_top();
        let base = self.base();
        if top.item_ix > base && top.item_ix < base + items {
            return Spot {
                item: top.item_ix - base,
                offset: top.offset_in_item,
            };
        }
        let view = self.viewport_bounds();
        let gap = self
            .bounds_for_item(1)
            .map_or(px(0.), |first| first.top() - view.top());
        Spot {
            item: 1,
            offset: -gap.max(px(0.)),
        }
    }

    pub fn land(&self, spot: Spot) {
        self.scroll_to(spot.item, spot.offset);
    }
}
