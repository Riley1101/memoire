use super::*;
use crate::store::Store;
use crate::theme;
use gpui::{TestAppContext, VisualTestContext};
use memoire_ai::{FixKind, MarginNote, MechanicalFix, NoteKind};

const TEXT: &str = "Their was a map. Their was a bell.\n\nNobody read the map.";

fn set_up(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Store::default());
        theme::refresh(cx);
        crate::toast::init(cx);
        cx.set_global(Saves(NoteStore::in_memory().unwrap()));
    });
}

fn open(cx: &mut TestAppContext) -> (Entity<Margin>, Entity<EditorView>, &mut VisualTestContext) {
    set_up(cx);
    let editor = cx.new(|cx| EditorView::new(editor_core::parse("One.md", TEXT), None, cx));
    let shown = editor.clone();
    let (margin, cx) =
        cx.add_window_view(|window, cx| Margin::new("One.md".into(), shown, None, window, cx));
    (margin, editor, cx)
}

fn start(margin: &mut Margin, mode: Mode, cx: &mut Context<Margin>) {
    let from = margin.editor.read(cx).passage_start(9_000);
    margin.begin(mode, from, Task::ready(()));
}

fn fix(original: &str, replacement: &str) -> AgentEvent {
    AgentEvent::Fix(MechanicalFix {
        original: original.into(),
        replacement: replacement.into(),
        kind: FixKind::Spelling,
        reason: "Homophone.".into(),
    })
}

fn note(anchor: &str) -> AgentEvent {
    AgentEvent::Note(MarginNote {
        anchor: anchor.into(),
        kind: NoteKind::Question,
        body: "Whose map?".into(),
        why: None,
    })
}

#[gpui::test]
fn accepting_skipping_and_finishing_clears_the_margin(cx: &mut TestAppContext) {
    let (margin, editor, cx) = open(cx);
    margin.update(cx, |margin, cx| {
        start(margin, Mode::Proofread, cx);
        margin.receive(note("read the map"), cx);
        margin.receive(fix("Their was", "There was"), cx);
        margin.receive(fix("Their was", "There was"), cx);
        margin.receive(note("words that aren't there"), cx);
        margin.receive(AgentEvent::Done, cx);
        let shown = margin.shown(cx);
        assert_eq!(shown, [2, 3, 1], "in the order of the page");

        margin.step(true, cx);
        margin.accept(2, cx);
        assert!(
            margin
                .editor
                .read(cx)
                .plain_text()
                .starts_with("There was a map. Their")
        );
        assert_eq!(margin.current, Some(3));
        margin.close(3, cx);
        assert_eq!(margin.current, Some(1));
        margin.close(1, cx);
        assert!(margin.outcome == Some(Outcome::AllClear) && margin.current.is_none());

        start(margin, Mode::Proofread, cx);
        margin.receive(fix("Their was", "There was"), cx);
        margin.receive(AgentEvent::Done, cx);
        assert!(margin.shown(cx).is_empty(), "it was skipped before");
        assert!(margin.outcome == Some(Outcome::NothingFound));
    });
    cx.run_until_parked();
    editor.read_with(cx, |editor, _| {
        assert!(editor.plain_text().contains("Their was a bell."));
    });
}

#[gpui::test]
fn open_notes_are_there_again_next_time(cx: &mut TestAppContext) {
    let (margin, editor, cx) = open(cx);
    margin.update(cx, |margin, cx| {
        start(margin, Mode::Story, cx);
        margin.receive(note("Nobody read"), cx);
        margin.receive(fix("Their was", "There was"), cx);
        margin.close(2, cx);
    });
    cx.update(|_, cx| renamed("One.md", "Two.md", false, cx));
    let again = cx.update(|window, cx| {
        let editor = cx.new(|cx| EditorView::new(editor_core::parse("Two.md", TEXT), None, cx));
        cx.new(|cx| Margin::new("Two.md".into(), editor, None, window, cx))
    });
    again.read_with(cx, |margin, cx| {
        assert_eq!(margin.shown(cx).len(), 1);
        assert_eq!(margin.notes[0].words(), "Nobody read");
        assert_eq!(margin.skipped.len(), 1);
    });
    drop(editor);
}

#[gpui::test]
fn only_a_silent_reading_shows_what_it_said(cx: &mut TestAppContext) {
    let (margin, _, cx) = open(cx);
    let said = |delta: &str| AgentEvent::Text {
        author: "story".into(),
        delta: delta.into(),
    };
    margin.update(cx, |margin, cx| {
        start(margin, Mode::Story, cx);
        margin.receive(said("Quiet, and it works."), cx);
        margin.receive(AgentEvent::Done, cx);
        assert!(matches!(margin.notes[0].remark, Remark::Overall(_)));
        start(margin, Mode::Story, cx);
        margin.receive(note("read the map"), cx);
        margin.receive(said("One note."), cx);
        margin.receive(AgentEvent::Done, cx);
        assert_eq!(margin.notes.len(), 2);
        start(margin, Mode::Story, cx);
        margin.receive(note("read the map"), cx);
        margin.receive(said("The same note."), cx);
        margin.receive(AgentEvent::Done, cx);
        assert_eq!(margin.notes.len(), 2, "a repeat adds nothing");
    });
    cx.run_until_parked();
}

#[gpui::test]
fn without_ai_a_reading_asks_to_be_set_up_and_a_failure_is_shown(cx: &mut TestAppContext) {
    let (margin, _, cx) = open(cx);
    margin.update(cx, |margin, cx| {
        margin.read(Mode::Proofread, cx);
        assert!(margin.reading.is_none() && margin.popup == Some(Popup::SetUp));
        start(margin, Mode::Proofread, cx);
        let error = AgentEvent::Error {
            message: "402".into(),
            problem: Problem::Credit,
        };
        margin.receive(error, cx);
        assert!(margin.reading.is_none());
        assert!(margin.popup == Some(Popup::Failed(Problem::Credit, "402".into())));
    });
}

#[test]
fn craft_is_guessed_from_the_shape_of_the_writing() {
    assert_eq!(craft_for("INT. ROOM", true), Mode::Story);
    let poem = "The bell is cold\nthe rope is wet\nno hand has come\nto ring it yet";
    assert_eq!(craft_for(poem, false), Mode::Poem);
    let essay = "As shown (Smith, 2019), maps mislead. Others differ (Jones 2021).";
    assert_eq!(craft_for(essay, false), Mode::Essay);
    let story = "“Is it you?”\n“Yes.”\n“Come in.”\n“I can't.”";
    assert_eq!(craft_for(story, false), Mode::Story);
}

#[gpui::test]
fn on_the_writing_screen_cards_sit_level_with_their_words(cx: &mut TestAppContext) {
    set_up(cx);
    let (screen, cx) = cx.add_window_view(|window, cx| {
        let editor = cx.new(|cx| EditorView::new(editor_core::parse("One.md", TEXT), None, cx));
        let shown = editor.clone();
        let margin = cx.new(|cx| Margin::new("One.md".into(), shown, None, window, cx));
        let mut screen = crate::writing::WritingScreen::new(editor, cx);
        screen.set_margin(margin, cx);
        screen
    });
    let (margin, editor) = screen.read_with(cx, |screen, _| {
        (screen.margin().unwrap().clone(), screen.editor().clone())
    });
    margin.update(cx, |margin, cx| {
        start(margin, Mode::Story, cx);
        margin.receive(fix("Their was", "There was"), cx);
        margin.receive(note("read the map"), cx);
        margin.receive(AgentEvent::Done, cx);
    });
    let ids = margin.read_with(cx, Margin::shown);
    for (width, cards) in [(1500., true), (620., false)] {
        cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(900.)));
        cx.run_until_parked();
        margin.update(cx, |margin, cx| {
            assert_eq!(margin.gutter(cx) > 0., cards, "at {width}");
            margin.choose(Some(ids[1]), cx);
        });
        cx.run_until_parked();
        let words = editor
            .read_with(cx, |editor, _| editor.mark_bounds(ids[1]))
            .expect("the words are on screen");
        let card = cx.debug_bounds("lit-note").expect("the note is on screen");
        if cards {
            assert!(card.left() > words.right(), "beside the text");
            assert!((card.top() - words.top()).abs() < gpui::px(10.), "level");
        } else {
            assert!(card.top() >= words.bottom(), "below its words");
        }
        assert!(card.right() <= gpui::px(width), "inside the window");
    }
}
