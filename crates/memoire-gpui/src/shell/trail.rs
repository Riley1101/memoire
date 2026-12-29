//! Where the writer has been: back, forward, and the place to open at next
//! launch.
//!
//! A stop is names and positions, never a live screen. The shell compares where
//! it is with where it was once a change has settled, so leaving a writing only
//! to open it again (a rename, an older version) is not a move. What a stop
//! remembers of the caret is taken as the screen is left (`mark_leaving`).
//!
//! Settings and the trash are not stops: going back from them returns to what
//! they were opened over. The codex is one, but not a place to open at launch.
//!
//! The arrow on every screen goes back and says where to. A screen can't ask
//! while it is being drawn (the shell would read it), so the names are worked
//! out after each change and kept (`name_the_way`).

use super::*;
use crate::book::leaves;
use crate::editor::Spot;
use memoire_core::name;
use serde_json::{Value, json};

const LONGEST: usize = 50;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Stop {
    Home {
        dir: Option<String>,
    },
    Writing {
        name: String,
        at: Option<(CaretPlace, Spot)>,
    },
    Book {
        binder: String,
        at: Option<(String, Spot)>,
    },
    Codex {
        binder: Option<String>,
        writing: Option<String>,
        entry: Option<String>,
    },
}

impl Stop {
    fn same_screen(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Home { dir: a }, Self::Home { dir: b }) => a == b,
            (Self::Writing { name: a, .. }, Self::Writing { name: b, .. }) => a == b,
            (Self::Book { binder: a, .. }, Self::Book { binder: b, .. }) => a == b,
            (Self::Codex { .. }, Self::Codex { .. }) => true,
            _ => false,
        }
    }

    fn same_view(&self, other: &Self) -> bool {
        let scene = |stop: &Self| match stop {
            Self::Book { at, .. } => at.as_ref().map(|(name, _)| name.clone()),
            _ => None,
        };
        self.same_screen(other) && scene(self) == scene(other)
    }

    fn follow(&mut self, from: &str, to: &str, folder: bool) {
        let paths = match self {
            Self::Home { dir } => [dir.as_mut(), None, None],
            Self::Writing { name, .. } => [Some(name), None, None],
            Self::Book { binder, at } => [Some(binder), at.as_mut().map(|(name, _)| name), None],
            Self::Codex {
                binder,
                writing,
                entry,
            } => [binder.as_mut(), writing.as_mut(), entry.as_mut()],
        };
        for path in paths.into_iter().flatten() {
            match path.strip_prefix(from) {
                Some("") => *path = to.to_string(),
                Some(rest) if folder && rest.starts_with('/') => *path = format!("{to}{rest}"),
                _ => {}
            }
        }
    }

    fn label(&self, from: Option<&Self>) -> String {
        match self {
            Self::Home { dir: None } => "Home".into(),
            Self::Home { dir: Some(dir) } => name::base(dir).into(),
            Self::Writing { name, .. } => name::title(name).into(),
            Self::Book { at, .. } => match at {
                Some((scene, _)) if from.is_some_and(|from| self.same_screen(from)) => {
                    name::title(scene).into()
                }
                _ => "Manuscript".into(),
            },
            Self::Codex { .. } => "Codex".into(),
        }
    }

    fn to_json(&self) -> Option<Value> {
        match self {
            Self::Home { dir } => Some(json!({ "home": dir })),
            Self::Writing { name, at } => {
                let mut value = json!({ "writing": name });
                if let Some((caret, spot)) = at {
                    value["block"] = caret.block.into();
                    value["offset"] = caret.offset.into();
                    put_spot(&mut value, *spot);
                }
                Some(value)
            }
            Self::Book { binder, at } => {
                let mut value = json!({ "book": binder });
                if let Some((name, spot)) = at {
                    value["scene"] = name.as_str().into();
                    put_spot(&mut value, *spot);
                }
                Some(value)
            }
            Self::Codex { .. } => None,
        }
    }

    fn from_json(value: &Value) -> Option<Self> {
        let text = |key: &str| value.get(key)?.as_str().map(str::to_string);
        let number = |key: &str| usize::try_from(value.get(key)?.as_u64()?).ok();
        let spot = || {
            Some(Spot {
                item: number("item")?,
                offset: px(value.get("scroll")?.as_f64()? as f32),
            })
        };
        if let Some(name) = text("writing") {
            let caret = || {
                Some(CaretPlace {
                    block: number("block")?,
                    offset: number("offset")?,
                })
            };
            return Some(Self::Writing {
                name,
                at: caret().zip(spot()),
            });
        }
        if let Some(binder) = text("book") {
            return Some(Self::Book {
                binder,
                at: text("scene").zip(spot()),
            });
        }
        value.get("home").map(|_| Self::Home { dir: text("home") })
    }

    fn last(store: &Store) -> Option<Self> {
        match store.get(key::LAST_PLACE) {
            Some(raw) => Self::from_json(&serde_json::from_str(raw).ok()?),
            None => store.get(key::LAST_WRITING).map(|name| Self::Writing {
                name: name.to_string(),
                at: None,
            }),
        }
    }
}

fn put_spot(value: &mut Value, spot: Spot) {
    value["item"] = spot.item.into();
    value["scroll"] = f32::from(spot.offset).into();
}

pub(super) struct Trail {
    back: Vec<Stop>,
    forward: Vec<Stop>,
    current: Stop,
    leaving: Option<Stop>,
    back_to: Option<String>,
    up_to: Option<String>,
}

impl Default for Trail {
    fn default() -> Self {
        Self {
            back: Vec::new(),
            forward: Vec::new(),
            current: Stop::Home { dir: None },
            leaving: None,
            back_to: None,
            up_to: None,
        }
    }
}

impl Trail {
    fn left(&self) -> &Stop {
        self.leaving.as_ref().unwrap_or(&self.current)
    }

    fn record(&mut self, stop: Stop) {
        self.forward.clear();
        push(&mut self.back, stop);
    }

    fn move_to(&mut self, now: Stop) -> Stop {
        let was = std::mem::replace(&mut self.current, now);
        self.leaving.take().unwrap_or(was)
    }

    pub(super) fn follow(&mut self, from: &str, to: &str, folder: bool) {
        let kept = self.back.iter_mut().chain(&mut self.forward);
        for stop in kept.chain([&mut self.current]).chain(&mut self.leaving) {
            stop.follow(from, to, folder);
        }
    }
}

fn push(stops: &mut Vec<Stop>, stop: Stop) {
    if stops.last().is_some_and(|last| last.same_view(&stop)) {
        stops.pop();
    }
    stops.push(stop);
    if stops.len() > LONGEST {
        stops.remove(0);
    }
}

fn keep(stop: &Stop, cx: &mut App) {
    if let Some(value) = stop.to_json().filter(|_| cx.has_global::<Store>()) {
        cx.update_global::<Store, _>(|store, _| store.set(key::LAST_PLACE, value.to_string()));
    }
}

pub(super) fn last_place_moved(from: &str, to: &str, folder: bool, cx: &mut App) {
    if let Some(mut stop) = Stop::last(cx.global::<Store>()) {
        let was = stop.clone();
        stop.follow(from, to, folder);
        if stop != was {
            keep(&stop, cx);
        }
    }
}

impl Shell {
    pub(super) fn here(&self, cx: &App) -> Option<Stop> {
        match &self.page {
            Some(Page::Settings(_) | Page::Trash { .. }) => return None,
            Some(Page::Codex { screen, .. }) => {
                let codex = screen.read(cx);
                return Some(Stop::Codex {
                    binder: codex.binder().map(str::to_string),
                    writing: codex.writing().map(str::to_string),
                    entry: codex.showing(),
                });
            }
            None => {}
        }
        if let Some(book) = self.book_view() {
            let book = book.read(cx);
            return Some(Stop::Book {
                binder: book.binder().to_string(),
                at: Some(book.place(cx)),
            });
        }
        if let (Some(screen), Some(name)) = (&self.writing, &self.open_name) {
            let editor = screen.read(cx).editor().read(cx);
            return Some(Stop::Writing {
                name: name.clone(),
                at: Some((editor.place(), editor.spot())),
            });
        }
        Some(Stop::Home {
            dir: self.home.read(cx).dir().map(str::to_string),
        })
    }

    fn is_at(&self, stop: &Stop, cx: &App) -> bool {
        if self.page.is_some() {
            return matches!(
                (&self.page, stop),
                (Some(Page::Codex { .. }), Stop::Codex { .. })
            );
        }
        match stop {
            Stop::Codex { .. } => false,
            Stop::Book { binder, .. } => self
                .book_view()
                .is_some_and(|book| book.read(cx).binder() == binder),
            Stop::Writing { name, .. } => {
                self.book.is_none() && self.open_name.as_ref() == Some(name)
            }
            Stop::Home { dir } => {
                self.writing.is_none() && self.home.read(cx).dir() == dir.as_deref()
            }
        }
    }

    pub(super) fn mark_leaving(&mut self, cx: &App) {
        if self.trail.leaving.is_none() {
            self.trail.leaving = self.here(cx);
        }
    }

    pub(super) fn record_jump(&mut self, cx: &App) {
        if let Some(here) = self.here(cx) {
            self.trail.record(here);
        }
    }

    pub(super) fn follow_moves(&mut self, cx: &mut Context<Self>) {
        self.record_move(cx);
        self.name_the_way(cx);
    }

    fn name_the_way(&mut self, cx: &App) {
        let here = self.here(cx);
        let label = |stop: &Stop| stop.label(here.as_ref());
        let over = here.is_none().then(|| self.trail.left());
        let back_to = over
            .into_iter()
            .chain(self.trail.back.iter().rev())
            .find(|stop| {
                !here.as_ref().is_some_and(|here| here.same_view(stop)) && self.reachable(stop)
            })
            .map(label);
        let up_to = self.above(cx).as_ref().map(label);
        self.trail.back_to = back_to;
        self.trail.up_to = up_to;
    }

    pub(crate) fn been_before(&self) -> Option<String> {
        self.trail.back_to.clone()
    }

    pub(crate) fn back_leads_to(&self) -> String {
        let Trail { back_to, up_to, .. } = &self.trail;
        back_to
            .as_ref()
            .or(up_to.as_ref())
            .map_or_else(|| "Home".into(), String::clone)
    }

    fn record_move(&mut self, cx: &mut Context<Self>) {
        if matches!(self.page, Some(Page::Settings(_) | Page::Trash { .. })) {
            return;
        }
        if self.is_at(&self.trail.current, cx) {
            self.trail.leaving = None;
            return;
        }
        let Some(now) = self.here(cx) else {
            return;
        };
        let was = self.trail.move_to(now.clone());
        keep(&was, cx);
        keep(&now, cx);
        self.trail.record(was);
    }

    fn settle(&mut self, cx: &mut Context<Self>) {
        if let Some(now) = self.here(cx) {
            let was = self.trail.move_to(now.clone());
            keep(&was, cx);
            keep(&now, cx);
        }
    }

    pub(super) fn opened_over(&self, cx: &App) -> Stop {
        self.here(cx).unwrap_or_else(|| self.trail.left().clone())
    }

    fn reachable(&self, stop: &Stop) -> bool {
        match stop {
            Stop::Home { dir: None } => true,
            Stop::Home { dir: Some(dir) } => self.library.folders.iter().any(|f| f == dir),
            Stop::Writing { name, .. } => self.library.find(name).is_some(),
            Stop::Book { binder, .. } => !leaves(&self.library, binder).is_empty(),
            Stop::Codex { .. } => self.content_dir.is_some(),
        }
    }

    fn visit(&mut self, stop: &Stop, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match stop {
            Stop::Home { dir } => self.go_home(dir.clone(), window, cx),
            Stop::Writing { name, at } => {
                let in_book = self.book_view().is_some_and(|book| book.read(cx).has(name));
                if in_book {
                    self.open_alone(name, window, cx);
                } else {
                    self.open_named(name, window, cx);
                }
                if self.is_at(stop, cx)
                    && let Some((caret, spot)) = *at
                    && let Some(screen) = &self.writing
                {
                    let editor = screen.read(cx).editor().clone();
                    editor.update(cx, |editor, cx| {
                        editor.return_to(caret, window, cx);
                        editor.land(spot, cx);
                    });
                }
            }
            Stop::Book { binder, at } => {
                if !self.is_at(stop, cx) {
                    self.open_manuscript(binder, None, window, cx);
                }
                if self.is_at(stop, cx)
                    && let Some((name, spot)) = at
                    && let Some(book) = self.book_view().cloned()
                {
                    book.update(cx, |book, cx| {
                        book.return_to(name, Some(*spot), false, window, cx);
                    });
                }
            }
            Stop::Codex {
                binder,
                writing,
                entry,
            } => {
                self.open_codex_for(binder.clone(), writing.clone(), window, cx);
                if let (Some(entry), Some(Page::Codex { screen, .. })) = (entry, &self.page) {
                    screen.update(cx, |codex, cx| codex.show_entry(entry, window, cx));
                }
            }
        }
        self.is_at(stop, cx)
    }

    fn save_before_moving(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(Page::Codex { screen, .. }) = &self.page {
            return screen.update(cx, CodexScreen::save);
        }
        self.save_writing(cx)
    }

    fn travel(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.save_before_moving(cx) {
            return true;
        }
        let here = self.here(cx);
        let from = self.opened_over(cx);
        if here.is_none() && !forward && self.reachable(&from) {
            if self.visit(&from, window, cx) {
                self.settle(cx);
            }
            return true;
        }
        loop {
            let stops = if forward {
                &mut self.trail.forward
            } else {
                &mut self.trail.back
            };
            let Some(stop) = stops.pop() else {
                return false;
            };
            let already = here.as_ref().is_some_and(|here| here.same_view(&stop));
            if already || !self.reachable(&stop) {
                continue;
            }
            self.arrive(&stop, from, forward, window, cx);
            return true;
        }
    }

    fn arrive(
        &mut self,
        stop: &Stop,
        from: Stop,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.visit(stop, window, cx) {
            let behind = if forward {
                &mut self.trail.back
            } else {
                &mut self.trail.forward
            };
            push(behind, from);
            self.settle(cx);
        }
    }

    fn above(&self, cx: &App) -> Option<Stop> {
        let dir = match self.here(cx)? {
            Stop::Home { dir } => name::parent(&dir?).map(str::to_string),
            Stop::Writing { name, .. } => name::parent(&name).map(str::to_string),
            Stop::Book { binder, .. } => Some(binder),
            Stop::Codex { .. } => self.home.read(cx).dir().map(str::to_string),
        };
        Some(Stop::Home { dir })
    }

    pub fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.travel(false, window, cx) {
            return;
        }
        if let Some(above) = self.above(cx) {
            let from = self.opened_over(cx);
            self.arrive(&above, from, false, window, cx);
        }
    }

    pub fn go_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.travel(true, window, cx);
    }

    pub fn close_writing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.page, Some(Page::Codex { .. })) {
            self.go_back(window, cx);
        } else if self.writing.is_some()
            && let Some(Stop::Home { dir }) = self.above(cx)
        {
            self.go_home(dir, window, cx);
        }
    }

    pub fn reopen_last(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let last = Stop::last(cx.global::<Store>());
        if let Some(stop) = last.filter(|stop| self.reachable(stop))
            && self.visit(&stop, window, cx)
        {
            self.settle(cx);
        }
    }

    pub fn leave_for_good(&mut self, cx: &mut Context<Self>) -> Result<(), SaveFailed> {
        let last = self.opened_over(cx);
        self.leave_writing(cx)?;
        keep(&last, cx);
        if self.page.is_none() {
            let home = Stop::Home {
                dir: self.home.read(cx).dir().map(str::to_string),
            };
            self.trail.move_to(home);
            self.trail.record(last);
        }
        Ok(())
    }
}
