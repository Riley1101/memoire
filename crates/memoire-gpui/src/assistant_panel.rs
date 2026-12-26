//! The companion, beside the page: ask it about the writing, or have it read
//! as a proofreader, for clarity, as a story, a poem or an essay. It answers
//! with notes, questions, mechanical fixes and passages found elsewhere in the
//! library. A note leads back to the words it is about. Nothing here goes into
//! the writing: the words stay the writer's.
//!
//! The shell keeps one panel for the whole window. Each writing has its own
//! conversation, which carries on while another writing is open and lasts
//! until the app quits.

use editor_core::Position;
use gpui::{
    AnyElement, App, AppContext, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, InteractiveElement, IntoElement, ParentElement, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, WeakEntity, Window, div, prelude::*,
    px,
};
use memoire_ai::index::Index;
use memoire_ai::provider::Settings;
use memoire_ai::{
    AgentEvent, AgentRequest, Assistant, CodexEntry, FixKind, MarginNote, MechanicalFix, Mode,
    NoteKind, Passage, Selection, WritingContext,
};
use memoire_core::codex;
use std::collections::HashMap;
use std::path::PathBuf;

use crate::editor::EditorView;
use crate::library::head;
use crate::scene_panel;
use crate::store::Store;
use crate::theme::{self, Theme};
use crate::toast::{self, Toast};
use crate::ui::field::{FieldEvent, TextField};
use crate::ui::{ButtonKind, Chrome, button, chip, field_well};

const AROUND_CARET: usize = 9_000;
const SELECTION_LIMIT: usize = 12_000;
const NEAR_BOTTOM: f32 = 48.;
const PREVIEW_CHARS: usize = 160;

const READERS: [Mode; 5] = [
    Mode::Proofread,
    Mode::Clarity,
    Mode::Story,
    Mode::Poem,
    Mode::Essay,
];

pub enum AssistantEvent {
    OpenWriting(String),
    OpenEntry(String),
    Jumped,
    Leave,
}

#[derive(Debug, Clone, PartialEq)]
enum Item {
    Asked(String),
    Text(String),
    Note(MarginNote, Position),
    Fix(MechanicalFix, Position),
    Question(String),
    Recall(String, Vec<Passage>),
    Status(String),
    Error(String),
}

struct Conversation {
    items: Vec<Item>,
    mode: Mode,
    from: Option<Position>,
    running: Option<Task<()>>,
}

impl Default for Conversation {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            mode: Mode::Chat,
            from: None,
            running: None,
        }
    }
}

impl Conversation {
    fn receive(&mut self, event: AgentEvent) {
        let from = self.from;
        match event {
            AgentEvent::Text { delta, .. } => match self.items.last_mut() {
                Some(Item::Text(text)) => text.push_str(&delta),
                _ if delta.trim().is_empty() => {}
                _ => self.items.push(Item::Text(delta.trim_start().into())),
            },
            AgentEvent::Note(note) => self.items.extend(from.map(|from| Item::Note(note, from))),
            AgentEvent::Fix(fix) => self.items.extend(from.map(|from| Item::Fix(fix, from))),
            AgentEvent::Question { text } => self.items.push(Item::Question(text)),
            AgentEvent::Recall { query, passages } => {
                self.items.push(Item::Recall(query, passages));
            }
            AgentEvent::Done => {
                self.running = None;
                if matches!(self.items.last(), Some(Item::Asked(_))) {
                    self.items
                        .push(Item::Status("Nothing to point out.".into()));
                }
            }
            AgentEvent::Error { message } => {
                self.running = None;
                self.items.push(Item::Error(message));
            }
        }
    }
}

pub struct AssistantPanel {
    assistant: Assistant,
    name: String,
    editor: WeakEntity<EditorView>,
    conversations: HashMap<String, Conversation>,
    field: Entity<TextField>,
    scroll: ScrollHandle,
    _field_events: Subscription,
    _editor_changes: Option<Subscription>,
}

impl EventEmitter<AssistantEvent> for AssistantPanel {}

impl Focusable for AssistantPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

fn request_for(mode: Mode) -> &'static str {
    match mode {
        Mode::Proofread => "Proofread this.",
        Mode::Clarity => "Where is this unclear?",
        Mode::Story => "Read this as a story.",
        Mode::Poem => "Read this as a poem.",
        Mode::Essay => "Read this as an essay.",
        Mode::Notes | Mode::Chat => "Read this.",
    }
}

fn note_label(kind: NoteKind) -> &'static str {
    match kind {
        NoteKind::Question => "Question",
        NoteKind::Observation => "Observation",
        NoteKind::Continuity => "Continuity",
        NoteKind::Craft => "Craft",
        NoteKind::Argument => "Argument",
    }
}

fn fix_label(kind: FixKind) -> &'static str {
    match kind {
        FixKind::Spelling => "Spelling",
        FixKind::Grammar => "Grammar",
        FixKind::Punctuation => "Punctuation",
        FixKind::Citation => "Citation",
    }
}

fn preview(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(PREVIEW_CHARS) {
        Some((cut, _)) => format!("{}…", &line[..cut]),
        None => line,
    }
}

fn snapshot(name: &str, editor: &EditorView) -> WritingContext {
    let entries = editor.named_entries();
    WritingContext {
        writing_id: name.to_string(),
        title: memoire_core::name::title(name).to_string(),
        binder: memoire_core::name::binder(name).map(str::to_string),
        selection: editor.selected_text().map(|text| Selection { text }),
        window: editor.text_around_caret(AROUND_CARET),
        synopsis: Some(editor.meta().get("synopsis").to_string()).filter(|s| !s.is_empty()),
        codex: entries
            .iter()
            .map(|(entry, _)| CodexEntry {
                name: entry.name.clone(),
                kind: format!("{:?}", entry.kind).to_lowercase(),
                summary: entry.summary.clone(),
            })
            .collect(),
        sheets: entries.iter().map(|(entry, _)| entry.clone()).collect(),
        ..WritingContext::default()
    }
}

impl AssistantPanel {
    pub fn new(content_dir: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| TextField::new("Ask about this writing", cx));
        let field_events = cx.subscribe_in(&field, window, |panel, _, event, _, cx| match event {
            FieldEvent::Submit => panel.submit(cx),
            FieldEvent::Cancel => cx.emit(AssistantEvent::Leave),
            _ => {}
        });
        let assistant = match (content_dir, Index::default_path()) {
            (Some(dir), Some(index)) => Assistant::default().with_library(dir, index),
            _ => Assistant::default(),
        };
        Self {
            assistant,
            name: String::new(),
            editor: WeakEntity::new_invalid(),
            conversations: HashMap::new(),
            field,
            scroll: ScrollHandle::new(),
            _field_events: field_events,
            _editor_changes: None,
        }
    }

    pub fn show_writing(
        &mut self,
        name: String,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
        if self.name != name {
            self.field.update(cx, |field, cx| field.set_text("", cx));
        }
        self.name = name;
        self.editor = editor.downgrade();
        self._editor_changes = Some(cx.observe(editor, |_, _, cx| cx.notify()));
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    pub fn read_as(&mut self, mode: Mode, cx: &mut Context<Self>) {
        self.ask(mode, request_for(mode).to_string(), cx);
    }

    fn running(&self) -> bool {
        self.conversations
            .get(&self.name)
            .is_some_and(|c| c.running.is_some())
    }

    fn mode(&self) -> Mode {
        self.conversations
            .get(&self.name)
            .map_or(Mode::Chat, |c| c.mode)
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let message = self.field.read(cx).text().trim().to_string();
        if message.is_empty() || self.running() || !crate::ai::available(cx) {
            return;
        }
        self.field.update(cx, |field, cx| field.set_text("", cx));
        self.ask(self.mode(), message, cx);
    }

    fn ask(&mut self, mode: Mode, message: String, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        if self.running() || !crate::ai::available(cx) {
            return;
        }
        let editor = editor.read(cx);
        let from = editor.selected_text().map(|_| editor.selection_start());
        let context = snapshot(&self.name, editor);
        let from = from.or_else(|| editor.paragraphs().first().map(|b| Position::new(*b, 0)));
        let nothing_to_read = context.passage().trim().is_empty() && mode != Mode::Chat;

        let conversation = self.conversations.entry(self.name.clone()).or_default();
        conversation.mode = mode;
        conversation.from = from;
        conversation.items.push(Item::Asked(message.clone()));
        self.scroll.scroll_to_bottom();
        cx.notify();
        if nothing_to_read {
            conversation.items.push(Item::Status(
                "There's nothing written here to read yet.".into(),
            ));
            return;
        }

        let config = crate::sync::sync(cx).and_then(|sync| sync.read(cx).config.clone());
        let settings = match Settings::from_config(config.as_ref()) {
            Ok(settings) => settings,
            Err(error) => {
                conversation.items.push(Item::Error(error.to_string()));
                return;
            }
        };
        let mut run = self.assistant.run(
            settings,
            AgentRequest {
                mode,
                message,
                context,
            },
        );
        let name = self.name.clone();
        conversation.running = Some(cx.spawn(async move |panel, cx| {
            while let Some(event) = run.next().await {
                let last = matches!(event, AgentEvent::Done | AgentEvent::Error { .. });
                let shown = panel.update(cx, |panel, cx| panel.receive(&name, event, cx));
                if last || shown.is_err() {
                    break;
                }
            }
        }));
    }

    fn receive(&mut self, name: &str, event: AgentEvent, cx: &mut Context<Self>) {
        let Some(conversation) = self.conversations.get_mut(name) else {
            return;
        };
        conversation.receive(event);
        if name == self.name {
            let left = self.scroll.max_offset().y + self.scroll.offset().y;
            if left <= px(NEAR_BOTTOM) {
                self.scroll.scroll_to_bottom();
            }
            cx.notify();
        }
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(conversation) = self.conversations.get_mut(&self.name)
            && conversation.running.take().is_some()
        {
            conversation.items.push(Item::Status("Stopped.".into()));
            cx.notify();
        }
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        self.conversations.remove(&self.name);
        self.assistant.forget(&self.name);
        cx.notify();
    }

    fn jump(&self, quote: &str, from: Position, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        let Some(at) = editor.read(cx).find_quote(quote, from) else {
            toast::show(Toast::error("Those words aren't on the page any more"), cx);
            return;
        };
        editor.update(cx, |editor, cx| editor.reveal(at, window, cx));
        cx.emit(AssistantEvent::Jumped);
    }

    fn scope(&self, cx: &App) -> String {
        let Some(editor) = self.editor.upgrade() else {
            return String::new();
        };
        let editor = editor.read(cx);
        match editor.selection_word_count() {
            0 if editor.plain_text().len() <= AROUND_CARET => "Reads the whole writing".into(),
            0 => "Reads the text around your caret".into(),
            words => {
                let long = editor
                    .selected_text()
                    .is_some_and(|text| text.chars().count() > SELECTION_LIMIT);
                let unit = if words == 1 { "word" } else { "words" };
                if long {
                    format!("Reads the start of your selection ({words} {unit} is too long)")
                } else {
                    format!("Reads your selection, {words} {unit}")
                }
            }
        }
    }

    fn render_chips(&self, ready: bool, theme: &Theme, cx: &Context<Self>) -> impl IntoElement {
        let current = self.mode();
        let ask = chip("ask", current == Mode::Chat, theme)
            .child("Ask")
            .on_click(cx.listener(|panel, _, window, cx| {
                if !panel.running() {
                    let name = panel.name.clone();
                    panel.conversations.entry(name).or_default().mode = Mode::Chat;
                }
                panel.field.focus_handle(cx).focus(window, cx);
                cx.notify();
            }));
        div()
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .px(px(theme.layout().row_pad_x))
            .when(!ready, |chips| chips.opacity(0.5))
            .child(ask)
            .children(READERS.into_iter().map(|mode| {
                chip(mode.key(), current == mode, theme)
                    .child(mode.label())
                    .on_click(cx.listener(move |panel, _, _, cx| panel.read_as(mode, cx)))
            }))
    }

    fn render_item(i: usize, item: &Item, theme: &Theme, cx: &Context<Self>) -> AnyElement {
        let c = theme.colors();
        let muted = c.muted_foreground;
        let text = |text: &str| {
            div()
                .px(px(theme.layout().row_pad_x))
                .child(text.trim_end().to_string())
        };
        match item {
            Item::Asked(message) => text(message)
                .mt(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .into_any_element(),
            Item::Text(reply) => text(reply).into_any_element(),
            Item::Status(status) => text(status).text_color(muted).into_any_element(),
            Item::Error(message) => text(message).text_color(c.destructive).into_any_element(),
            Item::Question(question) => card(i, "Question", theme)
                .child(question.clone())
                .into_any_element(),
            Item::Note(note, from) => {
                Self::quoted(i, note_label(note.kind), &note.anchor, *from, theme, cx)
                    .child(note.body.clone())
                    .children(
                        note.why
                            .clone()
                            .map(|why| div().text_color(muted).child(why)),
                    )
                    .into_any_element()
            }
            Item::Fix(fix, from) => {
                let replacement = if fix.replacement.is_empty() {
                    "Take it out".to_string()
                } else {
                    format!("→ {}", fix.replacement)
                };
                Self::quoted(i, fix_label(fix.kind), &fix.original, *from, theme, cx)
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(replacement))
                    .child(div().text_color(muted).child(fix.reason.clone()))
                    .into_any_element()
            }
            Item::Recall(query, passages) => div()
                .child(
                    text(&match passages.len() {
                        0 => format!("Found nothing for “{query}”"),
                        _ => format!("Found for “{query}”"),
                    })
                    .text_color(muted),
                )
                .children(passages.iter().enumerate().map(|(n, passage)| {
                    let writing = passage.writing.clone();
                    let place = match passage.section.as_str() {
                        "" => passage.title.clone(),
                        section => format!("{} · {section}", passage.title),
                    };
                    card(SharedString::from(format!("recall-{i}-{n}")), place, theme)
                        .cursor_pointer()
                        .child(div().text_color(muted).child(preview(&passage.text)))
                        .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                            cx.emit(if codex::is_codex_name(&writing) {
                                AssistantEvent::OpenEntry(writing.clone())
                            } else {
                                AssistantEvent::OpenWriting(writing.clone())
                            });
                        }))
                }))
                .into_any_element(),
        }
    }

    fn quoted(
        i: usize,
        label: &'static str,
        quote: &str,
        from: Position,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let words = quote.to_string();
        card(i, label, theme)
            .cursor_pointer()
            .child(
                div()
                    .pl(px(8.))
                    .border_l_2()
                    .border_color(theme.colors().primary)
                    .text_color(theme.colors().muted_foreground)
                    .child(preview(quote)),
            )
            .on_click(cx.listener(move |panel, _: &ClickEvent, window, cx| {
                panel.jump(&words, from, window, cx);
            }))
    }

    fn render_footer(&self, ready: bool, theme: &Theme, cx: &Context<Self>) -> AnyElement {
        let muted = theme.colors().muted_foreground;
        if !ready {
            return div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(8.))
                .child(
                    div()
                        .text_color(muted)
                        .child("The companion needs AI turned on and an OpenRouter key."),
                )
                .child(
                    button(
                        "assistant-turn-on",
                        None,
                        "Turn on AI",
                        ButtonKind::Primary,
                        true,
                        theme,
                    )
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(crate::actions::OpenAiSettings), cx);
                    }),
                )
                .into_any_element();
        }
        let running = self.running();
        let started = self
            .conversations
            .get(&self.name)
            .is_some_and(|c| !c.items.is_empty());
        let small = |id: &'static str, label: &'static str| {
            button(id, None, label, ButtonKind::Ghost, true, theme)
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .min_h(px(28.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.))
                            .text_color(muted)
                            .child(if running {
                                "Reading…".to_string()
                            } else {
                                self.scope(cx)
                            }),
                    )
                    .when(running, |row| {
                        row.child(
                            small("assistant-stop", "Stop")
                                .on_click(cx.listener(|panel, _, _, cx| panel.stop(cx))),
                        )
                    })
                    .when(started && !running, |row| {
                        row.child(
                            small("assistant-clear", "Clear")
                                .on_click(cx.listener(|panel, _, _, cx| panel.clear(cx))),
                        )
                    }),
            )
            .child(field_well(&self.field, theme))
            .into_any_element()
    }
}

fn card(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .raised(theme)
        .flex()
        .flex_col()
        .gap(px(6.))
        .p(px(10.))
        .rounded(px(10.))
        .child(
            div()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(label.into()),
        )
}

impl Render for AssistantPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let ready = crate::ai::available(cx);
        let items: &[Item] = self
            .conversations
            .get(&self.name)
            .map_or(&[], |c| c.items.as_slice());
        let body = if items.is_empty() {
            div()
                .px(px(theme.layout().row_pad_x))
                .text_color(theme.colors().muted_foreground)
                .child(
                    "Pick a way to read, or ask a question. The companion points things out; \
                     the writing stays yours. What it reads is sent to OpenRouter.",
                )
        } else {
            div().flex().flex_col().gap(px(8.)).children(
                items
                    .iter()
                    .enumerate()
                    .map(|(i, item)| Self::render_item(i, item, &theme, cx)),
            )
        };
        div()
            .id("assistant-panel")
            .well(&theme)
            .flex()
            .flex_col()
            .flex_none()
            .w(px(scene_panel::saved_width(cx.global::<Store>())))
            .h_full()
            .rounded(px(12.))
            .font_family(theme::system_ui())
            .text_size(px(13.))
            .line_height(px(18.))
            .child(
                div()
                    .px(px(12.))
                    .pt(px(12.))
                    .pb(px(10.))
                    .child(head(&theme, "Companion"))
                    .child(self.render_chips(ready, &theme, cx)),
            )
            .child(
                div()
                    .id("assistant-conversation")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .px(px(12.))
                    .pb(px(12.))
                    .child(body),
            )
            .child(
                div()
                    .px(px(12. + theme.layout().row_pad_x))
                    .pt(px(8.))
                    .pb(px(14.))
                    .child(self.render_footer(ready, &theme, cx)),
            )
    }
}

#[cfg(test)]
mod tests;
