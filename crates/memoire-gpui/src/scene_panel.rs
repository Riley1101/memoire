//! The scene panel: the open writing's status and synopsis, the codex entries
//! it names, the names it uses that have no entry yet, and the writings that
//! link to it. A name opens its entry here, beside the writing, with every
//! place it is mentioned a click away; so do the results of a codex check.
//! The writing's headings are on the contents rail (`toc_rail.rs`).

mod check;
mod entry;
mod header;
mod names;

use editor_core::{BlockId, Position};
use gpui::{
    AnyElement, App, AppContext, Context, ElementId, Empty, Entity, EventEmitter, Focusable,
    InteractiveElement, IntoElement, ParentElement, Pixels, Point, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, Window, div, prelude::*, px,
};
use memoire_core::codex::{self, NameCandidate};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use crate::editor::EditorView;
use crate::icons::{IconName, icon};
use crate::library::head;
use crate::scene::{self, Backlink};
use crate::store::{Store, key};
use crate::theme::{self, Theme};
use crate::ui::Chrome;
use crate::ui::field::{FieldEvent, TextField};
use check::Checking;
use entry::OpenEntry;
use names::Adding;

const DEFAULT_WIDTH: f32 = 300.;
const MIN_WIDTH: f32 = 260.;
const MAX_WIDTH: f32 = 420.;
const SAVE_WIDTH_DELAY: Duration = Duration::from_millis(300);
const UNKNOWN_MIN_COUNT: usize = 3;

pub enum SceneEvent {
    OpenWriting(String),
    OpenEntry(String),
    Jumped,
}

enum View {
    Scene,
    Entry(OpenEntry),
    Check,
}

type UnknownHere = (Rc<str>, Rc<[NameCandidate]>);

struct ResizeHandle;

pub struct ScenePanel {
    editor: Entity<EditorView>,
    content_dir: Option<PathBuf>,
    binder: Option<String>,
    view: View,
    width: f32,
    backlinks: Vec<Backlink>,
    unknown: Vec<NameCandidate>,
    unknown_here: RefCell<Option<UnknownHere>>,
    adding: Option<Adding>,
    checking: Option<Checking>,
    status_menu: bool,
    menu_closed_at: Option<Point<Pixels>>,
    custom_status: Option<(Entity<TextField>, [Subscription; 2])>,
    synopsis: Entity<TextField>,
    synopsis_edited: bool,
    _subscriptions: Vec<Subscription>,
    _scan: Task<()>,
    _save_width: Option<Task<()>>,
}

impl EventEmitter<SceneEvent> for ScenePanel {}

pub fn saved_width(store: &Store) -> f32 {
    store
        .get(key::SCENE_WIDTH)
        .and_then(|width| width.parse().ok())
        .unwrap_or(DEFAULT_WIDTH)
        .clamp(MIN_WIDTH, MAX_WIDTH)
}

impl ScenePanel {
    pub fn new(
        editor: Entity<EditorView>,
        content_dir: Option<PathBuf>,
        name: String,
        files: Vec<(String, PathBuf)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let binder = memoire_core::name::binder(&name).map(str::to_string);
        let text = editor.read(cx).meta().get("synopsis").to_string();
        let synopsis = cx.new(|cx| {
            let mut field = TextField::multiline("What happens here, in a line or two", 1, cx);
            field.set_text(&text, cx);
            field
        });
        let subscriptions = vec![
            cx.observe(&editor, |panel, _, cx| {
                panel.refresh_mentions(cx);
                cx.notify();
            }),
            cx.subscribe_in(&synopsis, window, Self::synopsis_event),
            cx.on_blur(&synopsis.focus_handle(cx), window, |panel, _, cx| {
                panel.save_synopsis(cx);
            }),
        ];
        let scan = Self::scan(&editor, binder.as_deref(), name, files, cx);
        Self {
            editor,
            content_dir,
            binder,
            view: View::Scene,
            width: saved_width(cx.global::<Store>()),
            backlinks: Vec::new(),
            unknown: Vec::new(),
            unknown_here: RefCell::default(),
            adding: None,
            checking: None,
            status_menu: false,
            menu_closed_at: None,
            custom_status: None,
            synopsis,
            synopsis_edited: false,
            _subscriptions: subscriptions,
            _scan: scan,
            _save_width: None,
        }
    }

    fn scan(
        editor: &Entity<EditorView>,
        binder: Option<&str>,
        name: String,
        files: Vec<(String, PathBuf)>,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let entities = editor.read(cx).codex_entries();
        let binder_prefix = binder.map(|binder| format!("{binder}/"));
        cx.spawn(async move |panel, cx| {
            let (backlinks, unknown) = cx
                .background_executor()
                .spawn(async move {
                    let texts: Vec<(String, String)> = files
                        .into_iter()
                        .filter_map(|(name, path)| {
                            Some((name, memoire_core::disk::read_to_string(path).ok()?))
                        })
                        .collect();
                    let related: Vec<(String, String)> = texts
                        .iter()
                        .filter(|(other, _)| match &binder_prefix {
                            Some(prefix) => {
                                other.starts_with(prefix) && !codex::is_codex_name(other)
                            }
                            None => *other == name,
                        })
                        .cloned()
                        .collect();
                    let unknown = codex::unknown_names(&entities, &related, UNKNOWN_MIN_COUNT);
                    (scene::backlinks(&name, texts), unknown)
                })
                .await;
            let _ = panel.update(cx, |panel, cx| {
                panel.backlinks = backlinks;
                panel.unknown = unknown;
                panel.unknown_here.take();
                cx.notify();
            });
        })
    }

    fn show(&mut self, view: View, cx: &mut Context<Self>) {
        self.view = view;
        cx.notify();
    }

    fn focus_editor(&self, window: &mut Window, cx: &mut App) {
        self.editor.focus_handle(cx).focus(window, cx);
    }

    fn jump(&self, block: BlockId, offset: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| {
            editor.reveal(Position::new(block, offset), window, cx);
        });
        cx.emit(SceneEvent::Jumped);
    }

    fn resize(&mut self, width: f32, cx: &mut Context<Self>) {
        let width = width.clamp(MIN_WIDTH, MAX_WIDTH).round();
        if self.width == width {
            return;
        }
        self.width = width;
        self._save_width = Some(cx.spawn(async move |_, cx| {
            cx.background_executor().timer(SAVE_WIDTH_DELAY).await;
            cx.update_global::<Store, _>(|store, _| {
                store.set(key::SCENE_WIDTH, width.to_string());
            });
        }));
        cx.notify();
    }

    fn back_row(theme: &Theme, cx: &Context<Self>) -> impl IntoElement {
        let muted = theme.colors().muted_foreground;
        row("back-to-scene", theme)
            .text_color(muted)
            .child(icon(IconName::ArrowLeft, 14., 1.8).text_color(muted))
            .child("In this scene")
            .on_click(cx.listener(|panel, _, _, cx| panel.show(View::Scene, cx)))
    }

    fn render_backlinks(&self, theme: &Theme, cx: &Context<Self>) -> Option<AnyElement> {
        if self.backlinks.is_empty() {
            return None;
        }
        let muted = theme.colors().muted_foreground;
        let rows = self.backlinks.iter().enumerate().map(|(i, link)| {
            let name = link.name.clone();
            row(("backlink", i), theme)
                .child(div().min_w_0().truncate().child(link.title.clone()))
                .when(!link.folder.is_empty(), |row| {
                    row.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(muted)
                            .child(link.folder.clone()),
                    )
                })
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(SceneEvent::OpenWriting(name.clone()));
                }))
        });
        Some(
            div()
                .child(head(theme, "Referenced by"))
                .children(rows)
                .into_any_element(),
        )
    }
}

fn row(id: impl Into<ElementId>, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    let fill = theme.colors().fill;
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(8.))
        .min_h(px(30.))
        .px(px(theme.layout().row_pad_x))
        .rounded(px(7.))
        .cursor_pointer()
        .hover(move |row| row.bg(fill))
}

fn link(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .text_color(theme.colors().primary)
        .cursor_pointer()
        .hover(gpui::Styled::underline)
        .child(label.into())
}

fn note(text: impl Into<SharedString>, theme: &Theme) -> gpui::Div {
    div()
        .px(px(theme.layout().row_pad_x))
        .text_color(theme.colors().muted_foreground)
        .child(text.into())
}

impl Render for ScenePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let (id, body, footer) = match &self.view {
            View::Scene => (
                "scene-view",
                div()
                    .child(self.render_status(&theme, cx))
                    .child(self.render_synopsis(&theme, window, cx))
                    .child(self.render_names(&theme, cx))
                    .children(self.render_unknown(&theme, cx))
                    .children(self.render_backlinks(&theme, cx)),
                self.render_check_link(&theme, cx),
            ),
            View::Entry(open) => (
                "entry-view",
                div()
                    .child(Self::back_row(&theme, cx))
                    .children(self.render_entry(open, &theme, cx)),
                Some(Self::render_entry_footer(open, &theme, cx)),
            ),
            View::Check => (
                "check-view",
                div()
                    .child(Self::back_row(&theme, cx))
                    .children(self.render_check(&theme, cx)),
                self.render_check_again(&theme, cx),
            ),
        };
        div()
            .id("scene-panel")
            .well(&theme)
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(self.width))
            .h_full()
            .rounded(px(12.))
            .font_family(theme::system_ui())
            .text_size(px(13.))
            .line_height(px(18.))
            .on_drag_move(
                cx.listener(|panel, event: &gpui::DragMoveEvent<ResizeHandle>, _, cx| {
                    let width = event.bounds.right() - event.event.position.x;
                    panel.resize(f32::from(width), cx);
                }),
            )
            .child(
                div()
                    .id(id)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(12.))
                    .child(body),
            )
            .children(footer.map(|footer| {
                div()
                    .flex()
                    .px(px(12. + theme.layout().row_pad_x))
                    .pt(px(8.))
                    .pb(px(14.))
                    .child(footer)
            }))
            .child(
                div()
                    .id("scene-resize")
                    .absolute()
                    .left(px(-4.))
                    .top_0()
                    .bottom_0()
                    .w(px(8.))
                    .cursor(gpui::CursorStyle::ResizeLeftRight)
                    .on_drag(ResizeHandle, |_, _, _, cx| cx.new(|_| Empty)),
            )
    }
}

#[cfg(test)]
mod tests;
