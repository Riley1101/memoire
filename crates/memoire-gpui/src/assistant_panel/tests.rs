use super::*;
use gpui::{TestAppContext, VisualTestContext};
use memoire_ai::FixKind;

const TEXT: &str = "Their was a map.\n\nNobody read the map.";

fn open(
    cx: &mut TestAppContext,
) -> (
    Entity<AssistantPanel>,
    Entity<EditorView>,
    &mut VisualTestContext,
) {
    cx.update(|cx| {
        cx.set_global(Store::default());
        theme::refresh(cx);
        crate::toast::init(cx);
    });
    let document = editor_core::parse("One.md", TEXT);
    let editor = cx.new(|cx| EditorView::new(document, None, cx));
    let shown = editor.clone();
    let (panel, cx) = cx.add_window_view(|window, cx| {
        let mut panel = AssistantPanel::new(None, window, cx);
        panel.show_writing("One.md".into(), &shown, cx);
        panel
    });
    (panel, editor, cx)
}

fn start(panel: &Entity<AssistantPanel>, editor: &Entity<EditorView>, cx: &mut VisualTestContext) {
    let first = editor.read_with(cx, |editor, _| editor.paragraphs()[0]);
    panel.update(cx, |panel, _| {
        let conversation = panel.conversations.entry("One.md".into()).or_default();
        conversation.from = Some(Position::new(first, 0));
        conversation.running = Some(Task::ready(()));
        conversation.items.push(Item::Asked("Read this.".into()));
    });
}

fn text(delta: &str) -> AgentEvent {
    AgentEvent::Text {
        author: "chat".into(),
        delta: delta.into(),
    }
}

fn fix() -> MechanicalFix {
    MechanicalFix {
        original: "Their was".into(),
        replacement: "There was".into(),
        kind: FixKind::Spelling,
        reason: "Homophone.".into(),
    }
}

#[gpui::test]
fn a_reply_streams_into_one_piece_and_draws(cx: &mut TestAppContext) {
    let (panel, editor, cx) = open(cx);
    start(&panel, &editor, cx);
    let passage = Passage {
        writing: "Two.md".into(),
        title: "Two".into(),
        section: String::new(),
        text: "The map again.".into(),
        start_line: 1,
        end_line: 1,
    };
    panel.update(cx, |panel, cx| {
        for event in [
            AgentEvent::Fix(fix()),
            AgentEvent::Recall {
                query: "map".into(),
                passages: vec![passage],
            },
            text("\nOne "),
            text("slip."),
            AgentEvent::Done,
        ] {
            panel.receive("One.md", event, cx);
        }
        let items = &panel.conversations["One.md"].items;
        assert_eq!(items.len(), 4);
        assert_eq!(items[3], Item::Text("One slip.".into()));
        assert!(!panel.running());
    });
    cx.run_until_parked();
}

#[gpui::test]
fn an_empty_reading_and_a_stopped_one_say_so(cx: &mut TestAppContext) {
    let (panel, editor, cx) = open(cx);
    let last = |cx: &mut VisualTestContext| {
        panel.read_with(cx, |panel, _| {
            panel.conversations["One.md"].items.last().cloned().unwrap()
        })
    };
    start(&panel, &editor, cx);
    panel.update(cx, |panel, cx| {
        panel.receive("One.md", AgentEvent::Done, cx);
    });
    assert_eq!(last(cx), Item::Status("Nothing to point out.".into()));
    start(&panel, &editor, cx);
    panel.update(cx, AssistantPanel::stop);
    assert_eq!(last(cx), Item::Status("Stopped.".into()));
}

#[gpui::test]
fn a_note_leads_to_its_words_and_leaves_them_alone(cx: &mut TestAppContext) {
    let (panel, editor, cx) = open(cx);
    let blocks = editor.read_with(cx, |editor, _| editor.paragraphs());
    panel.update_in(cx, |panel, window, cx| {
        panel.jump("read the map", Position::new(blocks[0], 0), window, cx);
    });
    editor.read_with(cx, |editor, _| {
        assert_eq!(editor.selection_start(), Position::new(blocks[1], 7));
        assert_eq!(&*editor.plain_text(), TEXT);
    });
}

#[gpui::test]
fn each_writing_keeps_its_own_conversation(cx: &mut TestAppContext) {
    let (panel, editor, cx) = open(cx);
    start(&panel, &editor, cx);
    panel.update(cx, |panel, cx| {
        panel.show_writing("Two.md".into(), &editor, cx);
        assert!(!panel.running());
        panel.receive("One.md", text("Still here."), cx);
        assert!(!panel.conversations.contains_key("Two.md"));
        panel.show_writing("One.md".into(), &editor, cx);
        assert!(panel.running());
        assert_eq!(panel.conversations["One.md"].items.len(), 2);
        panel.clear(cx);
        assert!(panel.conversations.is_empty());
    });
}

#[gpui::test]
fn the_snapshot_has_the_writing_and_nothing_runs_without_ai(cx: &mut TestAppContext) {
    let (panel, editor, cx) = open(cx);
    editor.read_with(cx, |editor, _| {
        let context = snapshot("Novel/One.md", editor);
        assert_eq!(context.title, "One");
        assert_eq!(context.binder.as_deref(), Some("Novel"));
        assert_eq!(context.window, TEXT);
        assert!(context.selection.is_none());
    });
    panel.update(cx, |panel, cx| {
        panel.ask("Who is Ilse?".into(), cx);
        assert!(panel.conversations.is_empty());
    });
}

#[gpui::test]
fn a_reply_carries_the_note_it_is_about(cx: &mut TestAppContext) {
    let (panel, editor, cx) = open(cx);
    panel.update(cx, |panel, cx| {
        panel.talk_about("a map".into(), "Whose map?".into(), cx);
        let asked = panel.topic.as_ref().unwrap().asked("Ilse's.");
        assert_eq!(
            asked,
            "You left me this note on “a map”: “Whose map?”\n\nIlse's."
        );
        panel.show_writing("Two.md".into(), &editor, cx);
        assert!(panel.topic.is_none());
    });
    cx.run_until_parked();
}
