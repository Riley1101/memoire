use memoire_core::codex::{EntityKind, MatchMode};
use std::collections::HashMap;

use super::*;
use crate::kinds::KINDS;
use crate::toast::{self, Toast};
use crate::ui::{ButtonKind, button, field_well, seg_button, segmented};

const UNKNOWN_SHOWN: usize = 5;

pub(super) struct Adding {
    found: Option<String>,
    pub(super) name: Entity<TextField>,
    kind: EntityKind,
    _subscription: Subscription,
}

fn name_probe(name: &str) -> codex::Entity {
    codex::Entity {
        path: String::new(),
        scope: None,
        name: name.to_string(),
        kind: EntityKind::Character,
        aliases: Vec::new(),
        summary: String::new(),
        fields: Vec::new(),
        relationships: Vec::new(),
        match_mode: MatchMode::CaseSensitive,
        pinned: false,
        notes: String::new(),
    }
}

impl ScenePanel {
    pub(super) fn start_adding(
        &mut self,
        found: Option<&NameCandidate>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = cx.new(|cx| {
            let mut field = TextField::new("Name", cx);
            field.set_text(found.map_or("", |n| &n.name), cx);
            field
        });
        let subscription =
            cx.subscribe_in(&name, window, |panel, _, event, window, cx| match event {
                FieldEvent::Changed => cx.notify(),
                FieldEvent::Submit => panel.add_entry(window, cx),
                FieldEvent::Cancel => panel.stop_adding(window, cx),
                _ => {}
            });
        name.focus_handle(cx).focus(window, cx);
        self.adding = Some(Adding {
            found: found.map(|n| n.name.clone()),
            name,
            kind: found.map_or(EntityKind::Character, |n| n.kind),
            _subscription: subscription,
        });
        cx.notify();
    }

    fn stop_adding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.adding = None;
        self.focus_editor(window, cx);
        cx.notify();
    }

    pub(super) fn add_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(adding), Some(dir)) = (&self.adding, &self.content_dir) else {
            return;
        };
        let name = adding.name.read(cx).text().trim().to_string();
        if name.is_empty() {
            return;
        }
        let found = adding.found.clone();
        let input = codex::EntityInput {
            scope: self.binder.clone(),
            name: name.clone(),
            kind: adding.kind,
            aliases: found.iter().filter(|f| **f != name).cloned().collect(),
            summary: String::new(),
            fields: Vec::new(),
            relationships: Vec::new(),
            match_mode: MatchMode::CaseSensitive,
            pinned: false,
            notes: String::new(),
        };
        if let Err(error) = codex::save_entity(dir, &input, None) {
            toast::error(format!("Couldn't add “{name}”"), error, cx);
            return;
        }
        if let Ok(entities) = codex::list_entities(dir, self.binder.as_deref()) {
            self.editor
                .update(cx, |editor, cx| editor.set_codex(entities, cx));
        }
        self.forget_unknown(found.as_deref().unwrap_or(&name));
        self.stop_adding(window, cx);
        toast::show(Toast::success(format!("Added “{name}” to the codex")), cx);
    }

    fn ignore_name(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        crate::codex::ignore(name, cx);
        self.forget_unknown(name);
        self.stop_adding(window, cx);
    }

    fn forget_unknown(&mut self, name: &str) {
        self.unknown.retain(|n| n.name != name);
        self.unknown_here.take();
    }

    pub(super) fn unknown_here(&self, cx: &App) -> Rc<[NameCandidate]> {
        if self.unknown.is_empty() {
            return Rc::default();
        }
        let text = self.editor.read(cx).plain_text();
        if let Some((seen, here)) = &*self.unknown_here.borrow()
            && Rc::ptr_eq(seen, &text)
        {
            return here.clone();
        }
        let ignored = crate::codex::ignored(cx);
        let probes: Vec<_> = self.unknown.iter().map(|n| name_probe(&n.name)).collect();
        let counts: HashMap<usize, usize> = codex::Matcher::new(&probes).counts(&text);
        let here: Rc<[NameCandidate]> = self
            .unknown
            .iter()
            .enumerate()
            .filter(|(_, n)| !ignored.contains(&n.name))
            .filter_map(|(i, n)| {
                Some(NameCandidate {
                    count: *counts.get(&i)?,
                    ..n.clone()
                })
            })
            .collect();
        *self.unknown_here.borrow_mut() = Some((text, here.clone()));
        here
    }

    pub(super) fn render_names(&self, theme: &Theme, cx: &Context<Self>) -> impl IntoElement {
        let editor = self.editor.read(cx);
        let named = editor.named_entries();
        let groups = KINDS.iter().filter_map(|(kind, _, plural, _)| {
            let rows: Vec<_> = named
                .iter()
                .enumerate()
                .filter(|(_, (entry, _))| entry.kind == *kind)
                .map(|(i, (entry, count))| {
                    let path = entry.path.clone();
                    row(("named", i), theme)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(entry.name.clone()),
                        )
                        .child(count_label(*count, theme))
                        .on_click(cx.listener(move |panel, _, _, cx| {
                            panel.open_entry(path.clone(), cx);
                        }))
                })
                .collect();
            (!rows.is_empty()).then(|| {
                div()
                    .child(note(*plural, theme).text_size(px(12.)).pt(px(8.)))
                    .children(rows)
            })
        });
        let adding_blank = self.adding.as_ref().filter(|a| a.found.is_none());
        div()
            .child(head(theme, "In this scene"))
            .children(groups)
            .when(named.is_empty(), |section| {
                section.child(note(
                    if editor.has_codex_entries() {
                        "Nobody and nothing from the codex is named here yet."
                    } else {
                        "People and places from your codex show up here as you name them."
                    },
                    theme,
                ))
            })
            .when(
                !editor.has_codex_entries() && self.adding.is_none() && self.content_dir.is_some(),
                |section| {
                    section.child(
                        div()
                            .flex()
                            .px(px(theme.layout().row_pad_x))
                            .pt(px(10.))
                            .child(
                                button(
                                    "new-entry",
                                    None,
                                    "New codex entry",
                                    ButtonKind::Secondary,
                                    true,
                                    theme,
                                )
                                .on_click(cx.listener(
                                    |panel, _, window, cx| panel.start_adding(None, window, cx),
                                )),
                            ),
                    )
                },
            )
            .children(adding_blank.map(|adding| Self::render_adding(adding, theme, cx)))
    }

    pub(super) fn render_unknown(&self, theme: &Theme, cx: &Context<Self>) -> Option<AnyElement> {
        let unknown = self.unknown_here(cx);
        if unknown.is_empty() || self.content_dir.is_none() {
            return None;
        }
        let rows = unknown
            .iter()
            .take(UNKNOWN_SHOWN)
            .enumerate()
            .map(|(i, candidate)| {
                if let Some(adding) = &self.adding
                    && adding.found.as_ref() == Some(&candidate.name)
                {
                    return Self::render_adding(adding, theme, cx);
                }
                let name = candidate.name.clone();
                let candidate = candidate.clone();
                row(("unknown", i), theme)
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .child(count_label(candidate.count, theme))
                    .child(div().text_color(theme.colors().primary).child("Add"))
                    .on_click(cx.listener(move |panel, _, window, cx| {
                        panel.start_adding(Some(&candidate), window, cx);
                    }))
                    .into_any_element()
            });
        Some(
            div()
                .child(head(theme, "Not in the codex yet"))
                .children(rows)
                .into_any_element(),
        )
    }

    fn render_adding(adding: &Adding, theme: &Theme, cx: &Context<Self>) -> AnyElement {
        let kinds = KINDS.iter().enumerate().map(|(i, (kind, label, ..))| {
            seg_button(("add-kind", i), adding.kind == *kind, theme)
                .px(px(8.))
                .child(*label)
                .on_click(cx.listener(|panel, _, _, cx| {
                    if let Some(adding) = &mut panel.adding {
                        adding.kind = *kind;
                        cx.notify();
                    }
                }))
        });
        let named = !adding.name.read(cx).text().trim().is_empty();
        let not_a_name = adding.found.clone().map(|name| {
            button(
                "not-a-name",
                None,
                "Not a name",
                ButtonKind::Ghost,
                true,
                theme,
            )
            .text_color(theme.colors().muted_foreground)
            .on_click(cx.listener(move |panel, _, window, cx| {
                panel.ignore_name(&name, window, cx);
            }))
        });
        div()
            .raised(theme)
            .flex()
            .flex_col()
            .gap(px(8.))
            .my(px(6.))
            .p(px(8.))
            .rounded(px(10.))
            .child(field_well(&adding.name, theme))
            .child(
                div()
                    .flex()
                    .child(segmented(theme).flex_shrink(1.).flex_wrap().children(kinds)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .children(not_a_name)
                    .child(div().flex_1())
                    .child(
                        button("cancel-add", None, "Cancel", ButtonKind::Ghost, true, theme)
                            .on_click(cx.listener(|panel, _, window, cx| {
                                panel.stop_adding(window, cx);
                            })),
                    )
                    .child(
                        button(
                            "confirm-add",
                            None,
                            "Add",
                            ButtonKind::Primary,
                            named,
                            theme,
                        )
                        .on_click(cx.listener(|panel, _, window, cx| {
                            panel.add_entry(window, cx);
                        })),
                    ),
            )
            .into_any_element()
    }
}

fn count_label(count: usize, theme: &Theme) -> impl IntoElement {
    div()
        .flex_none()
        .text_color(theme.colors().muted_foreground)
        .child(count.to_string())
}
