//! The scene panel (`[lexical]/+page.svelte`'s inspector): the open writing's
//! status and synopsis, its contents, the codex entries it names and the
//! names it uses that have no entry yet, and the writings that link to it.
//! Margin notes wait for that feature.

use gpui::{
    AnyElement, AppContext, Context, Entity, EventEmitter, Focusable, FontWeight,
    InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, StyledText, Subscription, Task, Window, div, prelude::*,
    px,
};
use memoire_core::codex::{self, EntityKind, MatchMode, NameCandidate};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use crate::editor::{EditorView, OpenCodexEntry, OpenWriting};
use crate::scene::{self, Backlink, STATUS_PRESETS};
use crate::theme::{self, Theme};
use crate::toast::{self, Toast};
use crate::ui::Chrome;
use crate::ui::field::{FieldEvent, TextField};

/// Untouched, the panel takes this share of the window, within these bounds.
const SHARE: f32 = 0.3;
const MIN_WIDTH: f32 = 240.;
const MAX_WIDTH: f32 = 720.;

/// The text counted, the names counted in it, and each name's count by index.
type UnknownHere = (Rc<str>, Vec<String>, HashMap<usize, usize>);

pub struct ScenePanel {
    editor: Entity<EditorView>,
    content_dir: Option<PathBuf>,
    /// The binder the writing is in.
    binder: Option<String>,
    /// `None` until the first scan finishes.
    backlinks: Option<Vec<Backlink>>,
    /// Names the binder's writing uses often that no entry has; `None`
    /// until the first scan finishes.
    unknown: Option<Vec<NameCandidate>>,
    /// How often the scene uses each of the names shown from `unknown`, for
    /// the text and names counted: drawing asks on every frame.
    unknown_here: RefCell<Option<UnknownHere>>,
    /// Adding one of them to the codex.
    adding: Option<Adding>,
    /// The assistant checking the scene against the codex.
    continuity: Option<Checking>,
    /// The custom status field, while it's asked for.
    custom: Option<(Entity<TextField>, [Subscription; 2])>,
    synopsis: Entity<TextField>,
    _subscriptions: Vec<Subscription>,
    _scan: Task<()>,
}

/// The little form that adds a name to the codex: what to call it, and what
/// kind of thing it is.
struct Adding {
    /// The name as the writing uses it, to leave alone if it isn't one.
    found: String,
    name: Entity<TextField>,
    kind: EntityKind,
    _subscription: Subscription,
}

/// A continuity check under way, or what it found.
enum Checking {
    Running(#[allow(dead_code)] Task<()>),
    Done(Vec<codex::Clash>),
}

const KINDS: [EntityKind; 4] = [
    EntityKind::Character,
    EntityKind::Location,
    EntityKind::Faction,
    EntityKind::Item,
];

impl EventEmitter<OpenWriting> for ScenePanel {}

impl ScenePanel {
    pub fn new(
        editor: Entity<EditorView>,
        content_dir: Option<PathBuf>,
        name: String,
        files: Vec<(String, PathBuf)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let binder = name.split_once('/').map(|(b, _)| b.to_string());
        let entities = editor.read(cx).codex_entries();
        let synopsis = cx.new(|cx| TextField::new("What happens here, in a line or two", cx));
        let focus = synopsis.focus_handle(cx);
        let subscriptions = vec![
            // Headings and metadata follow the writing.
            cx.observe(&editor, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &synopsis,
                window,
                |panel, _, event, window, cx| match event {
                    FieldEvent::Submit => panel.editor.focus_handle(cx).focus(window, cx),
                    FieldEvent::Cancel => {
                        let text = panel.editor.read(cx).meta().get("synopsis").to_string();
                        panel.synopsis.update(cx, |f, cx| f.set_text(&text, cx));
                        panel.editor.focus_handle(cx).focus(window, cx);
                    }
                    _ => {}
                },
            ),
            cx.on_focus(&focus, window, |panel, _, cx| {
                let text = panel.editor.read(cx).meta().get("synopsis").to_string();
                panel.synopsis.update(cx, |f, cx| f.set_text(&text, cx));
                cx.notify();
            }),
            cx.on_blur(&focus, window, |panel, _, cx| {
                let text = panel.synopsis.read(cx).text().to_string();
                panel
                    .editor
                    .update(cx, |editor, cx| editor.set_meta("synopsis", &text, cx));
                cx.notify();
            }),
        ];
        // Links into this writing, and names its binder uses that have no
        // entry, read off the thread.
        let in_binder = binder.as_ref().map(|b| format!("{b}/"));
        let scan = cx.spawn(async move |panel, cx| {
            let (links, unknown) = cx
                .background_executor()
                .spawn(async move {
                    let texts: Vec<(String, String)> = files
                        .into_iter()
                        .filter_map(|(name, path)| {
                            Some((name, std::fs::read_to_string(path).ok()?))
                        })
                        .collect();
                    let binder_texts: Vec<(String, String)> = texts
                        .iter()
                        .filter(|(n, _)| {
                            in_binder
                                .as_ref()
                                .is_some_and(|b| n.starts_with(b.as_str()))
                                && !codex::is_codex_name(n)
                        })
                        .cloned()
                        .collect();
                    let unknown = codex::unknown_names(&entities, &binder_texts, 3);
                    (scene::backlinks(&name, texts), unknown)
                })
                .await;
            let _ = panel.update(cx, |panel, cx| {
                panel.backlinks = Some(links);
                panel.unknown = Some(unknown);
                cx.notify();
            });
        });
        Self {
            editor,
            content_dir,
            binder,
            backlinks: None,
            unknown: None,
            unknown_here: RefCell::default(),
            adding: None,
            continuity: None,
            custom: None,
            synopsis,
            _subscriptions: subscriptions,
            _scan: scan,
        }
    }

    fn set_status(&mut self, status: &str, cx: &mut Context<Self>) {
        self.custom = None;
        self.editor
            .update(cx, |editor, cx| editor.set_meta("status", status, cx));
        cx.notify();
    }

    /// "Custom…": a field for a status of the writer's own.
    fn start_custom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| TextField::new("Name this status", cx));
        let status = self.editor.read(cx).meta().get("status").to_string();
        field.update(cx, |f, cx| f.set_text(&status, cx));
        let subscription =
            cx.subscribe_in(
                &field,
                window,
                |panel, field, event, window, cx| match event {
                    FieldEvent::Submit => {
                        let text = field.read(cx).text().to_string();
                        panel.set_status(&text, cx);
                        panel.editor.focus_handle(cx).focus(window, cx);
                    }
                    FieldEvent::Cancel => {
                        panel.custom = None;
                        panel.editor.focus_handle(cx).focus(window, cx);
                        cx.notify();
                    }
                    _ => {}
                },
            );
        // Clicking away keeps what was typed, as the synopsis does.
        let blur = cx.on_blur(&field.focus_handle(cx), window, |panel, _, cx| {
            if let Some((field, _)) = &panel.custom {
                let text = field.read(cx).text().to_string();
                panel.set_status(&text, cx);
            }
        });
        field.focus_handle(cx).focus(window, cx);
        self.custom = Some((field, [subscription, blur]));
        cx.notify();
    }

    /// The form for adding `name` to the codex, its name field ready.
    fn start_adding(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| {
            let mut field = TextField::new("Name", cx);
            field.set_text(name, cx);
            field
        });
        let subscription =
            cx.subscribe_in(&field, window, |panel, _, event, window, cx| match event {
                FieldEvent::Submit => panel.add(window, cx),
                FieldEvent::Cancel => panel.stop_adding(window, cx),
                _ => {}
            });
        field.focus_handle(cx).focus(window, cx);
        self.adding = Some(Adding {
            found: name.to_string(),
            name: field,
            kind: EntityKind::Character,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Files the name being added in the binder's codex, and has the writing
    /// find it from now on.
    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(adding), Some(dir)) = (&self.adding, &self.content_dir) else {
            return;
        };
        let name = adding.name.read(cx).text().trim().to_string();
        if name.is_empty() {
            return;
        }
        let input = codex::EntityInput {
            scope: self.binder.clone(),
            name: name.clone(),
            kind: adding.kind,
            aliases: Vec::new(),
            summary: String::new(),
            fields: Vec::new(),
            relationships: Vec::new(),
            match_mode: MatchMode::CaseSensitive,
            pinned: false,
            notes: String::new(),
        };
        match codex::save_entity(dir, &input, None) {
            Ok(_) => {
                if let Ok(entities) = codex::list_entities(dir, self.binder.as_deref()) {
                    self.editor
                        .update(cx, |editor, cx| editor.set_codex(entities, cx));
                }
                if let Some(unknown) = &mut self.unknown {
                    unknown.retain(|n| n.name != name);
                }
                self.adding = None;
                self.editor.focus_handle(cx).focus(window, cx);
                toast::show(Toast::success(format!("Added “{name}” to the codex")), cx);
            }
            Err(error) => toast::show(
                Toast::error(format!("Couldn't add “{name}”")).description(error),
                cx,
            ),
        }
        cx.notify();
    }

    fn stop_adding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.adding = None;
        self.editor.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// How often `text` uses each of `candidates`, by index; counted again
    /// only when the text or the names change.
    fn unknown_here(&self, candidates: &[&NameCandidate], text: Rc<str>) -> HashMap<usize, usize> {
        let names: Vec<String> = candidates.iter().map(|n| n.name.clone()).collect();
        if let Some((seen, of, here)) = &*self.unknown_here.borrow()
            && Rc::ptr_eq(seen, &text)
            && *of == names
        {
            return here.clone();
        }
        let probes: Vec<codex::Entity> = candidates
            .iter()
            .map(|n| codex::Entity {
                path: n.name.clone(),
                scope: None,
                name: n.name.clone(),
                kind: EntityKind::Character,
                aliases: Vec::new(),
                summary: String::new(),
                fields: Vec::new(),
                relationships: Vec::new(),
                match_mode: MatchMode::CaseSensitive,
                pinned: false,
                notes: String::new(),
            })
            .collect();
        let here = codex::Matcher::new(&probes).counts(&text);
        *self.unknown_here.borrow_mut() = Some((text, names, here.clone()));
        here
    }

    /// Who and what the scene names, as chips that open their sheets; the
    /// names the binder uses often that have no entry, as dashed chips that
    /// add one; and a way to check the scene against the codex.
    fn render_codex(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = theme.colors();
        let l = theme.layout();
        let editor = self.editor.read(cx);
        if !editor.has_codex_entries() {
            return None;
        }
        let named = editor.named_entries();
        let chip = |id: SharedString| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(6.))
                .max_w_full()
                .h(px(l.control_height - 4.))
                .px(px(l.control_pad_x))
                .rounded_full()
                .text_size(px(12.))
                .text_color(c.muted_foreground)
                .cursor_pointer()
        };
        let mut chips: Vec<AnyElement> = named
            .iter()
            .take(16)
            .enumerate()
            .map(|(i, (entity, n))| {
                let path = entity.path.clone();
                let about: SharedString = entity.summary.trim().to_string().into();
                chip(SharedString::from(format!("named-{i}")))
                    .bg(c.fill)
                    .hover(|r| r.bg(c.selection).text_color(c.foreground))
                    .child(div().truncate().child(entity.name.clone()))
                    .child(div().text_color(c.placeholder).child(n.to_string()))
                    .when(!about.is_empty(), |chip| {
                        chip.tooltip(move |_, cx| {
                            cx.new(|_| crate::ui::Tooltip(about.clone())).into()
                        })
                    })
                    .on_click(cx.listener(move |panel, _, _, cx| {
                        let path = path.clone();
                        panel
                            .editor
                            .update(cx, |_, cx| cx.emit(OpenCodexEntry(path)));
                    }))
                    .into_any_element()
            })
            .collect();

        // Names with no entry that this scene uses, as the writing stands.
        let ignored = crate::codex::ignored(cx);
        let candidates: Vec<&NameCandidate> = self
            .unknown
            .iter()
            .flatten()
            .filter(|n| !ignored.contains(&n.name))
            .take(12)
            .collect();
        let here = if candidates.is_empty() {
            HashMap::new()
        } else {
            self.unknown_here(&candidates, editor.plain_text())
        };
        for (i, n) in candidates
            .iter()
            .enumerate()
            .filter(|(i, _)| here.contains_key(i))
            .take(4)
        {
            let add = n.name.clone();
            let tip: SharedString =
                format!("Not in the codex yet. Named {} times in all.", n.count).into();
            chips.push(
                chip(SharedString::from(format!("unknown-{i}")))
                    .border_1()
                    .border_dashed()
                    .border_color(c.hair)
                    .hover(|r| r.text_color(c.foreground))
                    .child(div().truncate().child(n.name.clone()))
                    .child(div().text_color(c.primary).child("+"))
                    .tooltip(move |_, cx| cx.new(|_| crate::ui::Tooltip(tip.clone())).into())
                    .on_click(
                        cx.listener(move |panel, _, window, cx| {
                            panel.start_adding(&add, window, cx)
                        }),
                    )
                    .into_any_element(),
            );
        }

        let body = if chips.is_empty() {
            empty("No codex names here yet", theme)
        } else {
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .px(px(12.))
                .pb(px(10.))
                .children(chips)
                .into_any_element()
        };
        Some(
            div()
                .flex()
                .flex_col()
                .child(heading("In this scene", theme))
                .child(body)
                .children(
                    self.adding
                        .as_ref()
                        .map(|adding| self.render_adding(adding, theme, cx)),
                )
                .children(
                    (!named.is_empty())
                        .then(|| self.render_continuity(theme, cx))
                        .flatten(),
                )
                .into_any_element(),
        )
    }

    fn render_adding(&self, adding: &Adding, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let mut kinds = crate::ui::segmented(theme);
        for (i, kind) in KINDS.into_iter().enumerate() {
            kinds = kinds.child(
                crate::ui::seg_button(("add-kind", i), adding.kind == kind, theme)
                    .text_size(px(12.))
                    .child(crate::codex::kind_info(kind).0)
                    .on_click(cx.listener(move |panel, _, _, cx| {
                        if let Some(adding) = &mut panel.adding {
                            adding.kind = kind;
                        }
                        cx.notify();
                    })),
            );
        }
        let named = !adding.name.read(cx).text().trim().is_empty();
        let skip = adding.found.clone();
        div()
            .raised(theme)
            .flex()
            .flex_col()
            .gap(px(8.))
            .mx(px(12.))
            .mb(px(12.))
            .p(px(10.))
            .rounded(px(10.))
            .text_size(px(13.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .bg(c.fill)
                    .overflow_hidden()
                    .child(adding.name.clone()),
            )
            .child(div().flex().child(kinds))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        crate::ui::button(
                            "skip-name",
                            None,
                            "Not a name",
                            crate::ui::ButtonKind::Ghost,
                            true,
                            theme,
                        )
                        .text_color(c.muted_foreground)
                        .on_click(cx.listener(
                            move |panel, _, window, cx| {
                                crate::codex::ignore(&skip, cx);
                                panel.stop_adding(window, cx);
                            },
                        )),
                    )
                    .child(div().flex_1())
                    .child(
                        crate::ui::button(
                            "cancel-add",
                            None,
                            "Cancel",
                            crate::ui::ButtonKind::Ghost,
                            true,
                            theme,
                        )
                        .on_click(
                            cx.listener(|panel, _, window, cx| panel.stop_adding(window, cx)),
                        ),
                    )
                    .child(
                        crate::ui::button(
                            "confirm-add",
                            None,
                            "Add",
                            crate::ui::ButtonKind::Primary,
                            named,
                            theme,
                        )
                        .when(named, |b| {
                            b.on_click(cx.listener(|panel, _, window, cx| panel.add(window, cx)))
                        }),
                    ),
            )
            .into_any_element()
    }

    /// Asks the assistant whether the scene, as it stands, contradicts the
    /// sheets of the entries it names.
    fn check_continuity(&mut self, cx: &mut Context<Self>) {
        let editor = self.editor.read(cx);
        let entities: Vec<codex::Entity> =
            editor.named_entries().into_iter().map(|(e, _)| e).collect();
        let message = codex::continuity_message(&entities, &editor.plain_text());
        let task = cx.spawn(async move |panel, cx| {
            let reply = crate::ai::complete(
                memoire_core::prompts::CODEX_CONTINUITY_PROMPT,
                message,
            )
            .await
            .and_then(|reply| {
                memoire_core::providers::parse_json_reply::<codex::Continuity>(&reply).map_err(
                    |_| {
                        "The model's answer couldn't be read. Try again, or use a larger model."
                            .to_string()
                    },
                )
            });
            let _ = panel.update(cx, |panel, cx| {
                match reply {
                    Ok(found) => panel.continuity = Some(Checking::Done(found.clashes)),
                    Err(error) => {
                        panel.continuity = None;
                        toast::show(
                            Toast::error("Couldn't check the scene").description(error),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        });
        self.continuity = Some(Checking::Running(task));
        cx.notify();
    }

    /// The continuity check as a line of text: the way to run it, then what
    /// it found, each clash opening its sheet.
    fn render_continuity(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !crate::ai::available() {
            return None;
        }
        let c = theme.colors();
        let named = self.editor.read(cx).named_entries();
        let link = |label: &'static str, cx: &mut Context<Self>| {
            div()
                .id("check-continuity")
                .text_size(px(12.))
                .text_color(c.primary)
                .cursor_pointer()
                .hover(|s| s.underline())
                .child(label)
                .on_click(cx.listener(|panel, _, _, cx| panel.check_continuity(cx)))
        };
        let body = match &self.continuity {
            None => div().child(link("Check against the codex", cx)),
            Some(Checking::Running(_)) => {
                div().meta(theme).child("Reading the scene and the sheets…")
            }
            Some(Checking::Done(clashes)) => div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .when(clashes.is_empty(), |d| {
                    d.child(
                        div()
                            .meta(theme)
                            .child("Nothing here contradicts the codex."),
                    )
                })
                .children(clashes.iter().enumerate().map(|(i, clash)| {
                    let path = named
                        .iter()
                        .map(|(e, _)| e)
                        .find(|e| e.name.eq_ignore_ascii_case(clash.entry.trim()))
                        .map(|e| e.path.clone());
                    let fill = c.fill;
                    div()
                        .id(("clash", i))
                        .ml(px(-6.))
                        .px(px(6.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .text_size(px(13.))
                        .text_color(c.foreground)
                        .child(StyledText::new(format!(
                            "{}: the sheet says “{}”; ¶ {} says “{}”.",
                            clash.entry, clash.sheet, clash.paragraph, clash.writing
                        )))
                        .when_some(path, |d, path| {
                            d.cursor_pointer()
                                .hover(move |s| s.bg(fill))
                                .on_click(cx.listener(move |panel, _, _, cx| {
                                    let path = path.clone();
                                    panel
                                        .editor
                                        .update(cx, |_, cx| cx.emit(OpenCodexEntry(path)));
                                }))
                        })
                }))
                .child(link("Check again", cx)),
        };
        Some(div().px(px(16.)).pb(px(12.)).child(body).into_any_element())
    }

    /// The status as a row of chips: one click sets it, a second clears
    /// it. A status of the writer's own shows as a chip of its own, and
    /// "+" asks for one.
    fn render_status(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let status = self.editor.read(cx).meta().get("status").to_string();
        let custom = (!status.is_empty() && !STATUS_PRESETS.contains(&status.as_str()))
            .then(|| status.clone());
        let chip = |id: SharedString, text: String, on: bool| {
            let tone = scene::status_colour(&text, c);
            let toned = tone.a >= 1.;
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(24.))
                .px(px(9.))
                .rounded_full()
                .text_size(px(12.))
                .border_1()
                .map(|chip| {
                    if on {
                        chip.bg(if toned {
                            tone.opacity(0.15)
                        } else {
                            c.fill.into()
                        })
                        .border_color(gpui::transparent_black())
                        .text_color(if toned { tone } else { c.foreground.into() })
                        .font_weight(FontWeight::MEDIUM)
                        .child(div().flex_none().size(px(6.)).rounded_full().bg(tone))
                    } else {
                        chip.border_color(c.hair)
                            .text_color(c.muted_foreground)
                            .hover(|r| r.bg(c.fill).text_color(c.foreground))
                    }
                })
                .child(text)
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .children(STATUS_PRESETS.iter().map(|preset| {
                        let on = status == *preset;
                        chip(SharedString::from(*preset), preset.to_string(), on).on_click(
                            cx.listener(move |panel, _, _, cx| {
                                panel.set_status(if on { "" } else { preset }, cx)
                            }),
                        )
                    }))
                    .children(custom.map(|text| {
                        chip("custom-status".into(), text, true)
                            .on_click(cx.listener(|panel, _, _, cx| panel.set_status("", cx)))
                    }))
                    .child(
                        chip("custom".into(), "+".into(), false)
                            .tooltip(|_, cx| {
                                cx.new(|_| crate::ui::Tooltip("A status of your own".into()))
                                    .into()
                            })
                            .on_click(
                                cx.listener(|panel, _, window, cx| panel.start_custom(window, cx)),
                            ),
                    ),
            )
            .children(self.custom.as_ref().map(|(field, _)| {
                div()
                    .raised(theme)
                    .flex()
                    .items_center()
                    .h(px(32.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .text_size(px(14.))
                    .child(field.clone())
            }))
            .into_any_element()
    }

    /// The synopsis as text on the panel, not a box: read wrapped, edited
    /// on one line.
    fn render_synopsis(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors();
        let editing = self.synopsis.focus_handle(cx).is_focused(window);
        let text = self.editor.read(cx).meta().get("synopsis").to_string();
        let empty = text.is_empty();
        let focus = self.synopsis.focus_handle(cx);
        div()
            .id("synopsis")
            .min_h(px(22.))
            .font_family(theme::SERIF)
            .text_size(px(15.))
            .line_height(px(22.))
            .cursor_text()
            .map(|body| {
                if editing {
                    body.child(self.synopsis.clone())
                } else if empty {
                    body.italic()
                        .text_color(c.placeholder)
                        .child("What happens here, in a line or two")
                } else {
                    body.text_color(c.foreground).child(text)
                }
            })
            .on_click(move |_, window, cx| focus.focus(window, cx))
            .into_any_element()
    }

    /// The writing's headings, two levels deep; the one in view is marked
    /// by a hairline.
    fn render_contents(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let editor = self.editor.read(cx);
        let headings = editor.headings();
        if headings.is_empty() {
            return empty("No headings yet", theme);
        }
        let in_view = editor.heading_in_view(&headings);
        let top = headings.iter().map(|h| h.level).min().unwrap_or(1);
        // The heading in view, or the shown one it falls under.
        let active = in_view.and_then(|i| (0..=i).rev().find(|&j| headings[j].level <= top + 1));
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(16.))
            .pb(px(24.))
            .children(
                headings
                    .into_iter()
                    .enumerate()
                    .filter(|(_, heading)| heading.level <= top + 1)
                    .map(|(i, heading)| {
                        let id = heading.id;
                        let on = Some(i) == active;
                        div()
                            .id(("heading", i))
                            .truncate()
                            .rounded_r(px(4.))
                            .py(px(4.))
                            .pr(px(8.))
                            .pl(px(10. + (heading.level - top) as f32 * 12.))
                            .border_l_2()
                            .border_color(if on {
                                c.primary.into()
                            } else {
                                gpui::transparent_black()
                            })
                            .text_size(px(14.))
                            .text_color(if on { c.foreground } else { c.muted_foreground })
                            .hover(|r| r.bg(c.fill).text_color(c.foreground))
                            .child(heading.text)
                            .on_click(cx.listener(move |panel, _, window, cx| {
                                panel
                                    .editor
                                    .update(cx, |editor, cx| editor.reveal_heading(id, window, cx));
                            }))
                    }),
            )
            .into_any_element()
    }

    fn render_backlinks(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let l = theme.layout();
        match &self.backlinks {
            None => div().into_any_element(),
            Some(links) if links.is_empty() => empty("No writings link here", theme),
            Some(links) => div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .px(px(12.))
                .pb(px(16.))
                .children(links.iter().enumerate().map(|(i, link)| {
                    let name = link.name.clone();
                    let folder = (!link.folder.is_empty()).then(|| format!("{} / ", link.folder));
                    div()
                        .id(("backlink", i))
                        .flex()
                        .items_center()
                        .max_w_full()
                        .h(px(l.control_height - 4.))
                        .px(px(l.control_pad_x))
                        .rounded_full()
                        .bg(c.fill)
                        .text_size(px(12.))
                        .text_color(c.muted_foreground)
                        .hover(|r| r.bg(c.selection).text_color(c.foreground))
                        .child(
                            div()
                                .truncate()
                                .children(folder)
                                .child(SharedString::from(link.title.clone())),
                        )
                        .on_click(
                            cx.listener(move |_, _, _, cx| cx.emit(OpenWriting(name.clone()))),
                        )
                }))
                .into_any_element(),
        }
    }
}

fn heading(text: &'static str, theme: &Theme) -> impl IntoElement {
    div()
        .pt(px(14.))
        .px(px(14.))
        .pb(px(6.))
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.colors().muted_foreground)
        .child(text)
}

fn empty(text: &'static str, theme: &Theme) -> AnyElement {
    div()
        .px(px(24.))
        .pb(px(16.))
        .text_size(px(14.))
        .text_color(theme.colors().muted_foreground)
        .child(text)
        .into_any_element()
}

/// The panel's width for a window this wide.
pub fn width(window_width: f32) -> f32 {
    (window_width * SHARE).clamp(MIN_WIDTH, MAX_WIDTH).round()
}

impl Render for ScenePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let w = width(f32::from(window.viewport_size().width));
        div()
            .id("scene-panel")
            .well(&theme)
            .flex_none()
            .w(px(w))
            .h_full()
            .rounded(px(12.))
            .overflow_y_scroll()
            .font_family(theme::system_ui())
            .pb(px(12.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .pt(px(16.))
                    .px(px(16.))
                    .pb(px(10.))
                    .child(self.render_status(&theme, cx))
                    .child(self.render_synopsis(&theme, window, cx)),
            )
            .child(heading("Contents", &theme))
            .child(self.render_contents(&theme, cx))
            .children(self.render_codex(&theme, cx))
            .child(heading("Referenced by", &theme))
            .child(self.render_backlinks(&theme, cx))
    }
}
