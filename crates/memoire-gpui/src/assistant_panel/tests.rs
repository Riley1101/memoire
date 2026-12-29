use super::found::progress;
use super::talk::Reading;
use super::trail::Mark;
use super::*;
use crate::local_ai::{self, LocalAi};
use crate::store::Store;
use gpui::{TestAppContext, VisualTestContext};
use memoire_ai::local::Status;
use memoire_ai::{FixKind, MarginNote, MechanicalFix, NoteKind, Step, StepEnd, StepKind};

const TEXT: &str = "Their was a map.\n\nNobody read the map.";

type Opened<'a> = (
    Entity<AssistantPanel>,
    Entity<EditorView>,
    Entity<OpenNotes>,
    &'a mut VisualTestContext,
);

fn writing(name: &str, cx: &mut App) -> (Entity<EditorView>, Entity<OpenNotes>) {
    let editor = cx.new(|cx| EditorView::new(editor_core::parse(name, TEXT), None, cx));
    let notes = cx.new(|cx| OpenNotes::new(name.into(), editor.clone(), cx));
    (editor, notes)
}

fn open(cx: &mut TestAppContext) -> Opened<'_> {
    let (editor, notes) = cx.update(|cx| {
        cx.set_global(Store::default());
        theme::refresh(cx);
        crate::toast::init(cx);
        writing("One.md", cx)
    });
    let shown = (editor.clone(), notes.clone());
    let (panel, cx) = cx.add_window_view(|window, cx| {
        let mut panel = AssistantPanel::new(None, window, cx);
        panel.show_writing("One.md".into(), &shown.0, &shown.1, cx);
        panel
    });
    (panel, editor, notes, cx)
}

fn asked(mode: Mode, typed: &str) -> Request {
    Request {
        mode,
        typed: typed.into(),
        topic: None,
        round: 0,
    }
}

fn start(
    panel: &Entity<AssistantPanel>,
    editor: &Entity<EditorView>,
    mode: Mode,
    cx: &mut VisualTestContext,
) {
    let from = editor.read_with(cx, |editor, _| editor.passage_start(AROUND_CARET));
    panel.update(cx, |panel, _| {
        let conversation = panel.conversations.entry("One.md".into()).or_default();
        conversation.ask(asked(mode, "What now?"), from);
        conversation.running = Some(Task::ready(()));
    });
}

fn text(delta: &str) -> AgentEvent {
    AgentEvent::Text {
        author: "chat".into(),
        delta: delta.into(),
    }
}

fn fix(original: &str, replacement: &str) -> AgentEvent {
    AgentEvent::Fix(MechanicalFix {
        original: original.into(),
        replacement: replacement.into(),
        kind: FixKind::Spelling,
        reason: "Homophone.".into(),
    })
}

fn note() -> AgentEvent {
    AgentEvent::Note(MarginNote {
        anchor: "read the map".into(),
        kind: NoteKind::Question,
        body: "Whose map?".into(),
        why: Some("It has no owner yet.".into()),
    })
}

fn step(id: u32, kind: StepKind, about: &str, end: Option<StepEnd>) -> AgentEvent {
    AgentEvent::Step(Step {
        id,
        kind,
        about: about.into(),
        end,
    })
}

fn worked(detail: &str, passages: Vec<Passage>) -> Option<StepEnd> {
    Some(StepEnd {
        worked: true,
        detail: detail.into(),
        entry: None,
        passages,
    })
}

fn thought(delta: &str) -> AgentEvent {
    AgentEvent::Thought {
        delta: delta.into(),
    }
}

fn trail(panel: &AssistantPanel) -> Trail {
    let items = panel.conversations["One.md"].items.iter().rev();
    let mut trails = items.filter_map(|item| match item {
        Item::Trail(trail) => Some(trail.clone()),
        _ => None,
    });
    trails.next().expect("there is a trail")
}

fn has_earlier(panel: &AssistantPanel, cx: &App) -> bool {
    let notes = panel.notes.upgrade().expect("a writing is open");
    !panel.earlier(&notes.read(cx).shown(cx)).is_empty()
}

fn readings(panel: &AssistantPanel) -> Vec<Reading> {
    panel.conversations["One.md"]
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Reading(reading) => Some(reading.clone()),
            _ => None,
        })
        .collect()
}

#[gpui::test]
fn a_reply_streams_into_one_piece_and_draws(cx: &mut TestAppContext) {
    let (panel, editor, _notes, cx) = open(cx);
    start(&panel, &editor, Mode::Chat, cx);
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
            step(0, StepKind::Recall, "map", None),
            step(
                0,
                StepKind::Recall,
                "map",
                worked("1 passage", vec![passage]),
            ),
            text("\nOne "),
            text("slip."),
            AgentEvent::Done,
        ] {
            panel.receive("One.md", event, cx);
        }
        let items = &panel.conversations["One.md"].items;
        assert_eq!(items.len(), 3);
        assert_eq!(items[2], Item::Text("One slip.".into()));
        assert!(!panel.running());
    });
    cx.run_until_parked();
}

#[gpui::test]
fn one_line_says_what_goes_on_and_a_click_opens_all_of_it(cx: &mut TestAppContext) {
    let (panel, editor, _notes, cx) = open(cx);
    start(&panel, &editor, Mode::Chat, cx);
    let long = Passage {
        writing: "Two.md".into(),
        title: "Two".into(),
        section: String::new(),
        text: "The map again. ".repeat(100),
        start_line: 1,
        end_line: 1,
    };
    let going = |panel: &AssistantPanel| panel.conversations["One.md"].is_going(1);
    panel.update(cx, |panel, cx| {
        let mut hear = |event| panel.receive("One.md", event, cx);
        hear(step(0, StepKind::Page, "the passage", worked("", vec![])));
        hear(thought("\n\nWhose "));
        hear(thought("map?"));
        hear(text("Let me look."));
        hear(step(1, StepKind::Recall, "map", None));
        assert_eq!(trail(panel).now(), "Searching your library for “map”…");
        assert!(going(panel));
        panel.receive(
            "One.md",
            step(1, StepKind::Recall, "map", worked("1 passage", vec![long])),
            cx,
        );
        assert_eq!(trail(panel).now(), "Thinking…");
        assert!(going(panel));
        panel.receive("One.md", text("It's hers."), cx);
        assert!(!going(panel), "the answer is coming");
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("trail-marks").is_none());
    let line = cx.debug_bounds("trail-line").unwrap();
    cx.simulate_click(line.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    let marks = cx.debug_bounds("trail-marks").expect("it is open");
    let window = cx.update(|window, _| window.viewport_size());
    assert!(marks.size.height > px(60.) && marks.right() <= window.width);
    panel.update(cx, |panel, cx| {
        panel.receive("One.md", AgentEvent::Done, cx);
        let talk = &panel.conversations["One.md"];
        assert_eq!(talk.items.len(), 3);
        let said = "Let me look.\n\nIt's hers.";
        assert_eq!(talk.items[2], Item::Text(said.into()));
        assert_eq!(
            talk.earlier()[0].answered,
            said,
            "only what it said goes back"
        );
        let trail = trail(panel);
        assert_eq!(trail.summary(), "Searched your library");
        assert_eq!(trail.marks[1], Mark::Thought("Whose map?".into()));

        let saved = serde_json::to_string(&talk.saved()).unwrap();
        assert!(!saved.contains("Whose map?"), "thinking isn't kept");
        assert!(saved.contains("1 passage") && saved.len() < 2_000);
    });
}

#[gpui::test]
fn a_step_cut_short_says_so(cx: &mut TestAppContext) {
    let (panel, editor, _notes, cx) = open(cx);
    for mode in [Mode::Chat, Mode::Story] {
        start(&panel, &editor, mode, cx);
        panel.update(cx, |panel, cx| {
            panel.receive("One.md", step(0, StepKind::Sheet, "Ilse", None), cx);
            panel.stop(cx);
            let Mark::Step(step) = &trail(panel).marks[0] else {
                panic!("it's a step");
            };
            assert_eq!(super::trail::told(step), "Looked for a sheet for Ilse");
            assert_eq!(step.end.as_ref().unwrap().detail, "Stopped");
        });
    }
    let from = editor.read_with(cx, |editor, _| editor.passage_start(AROUND_CARET));
    let mut talk = Conversation::default();
    talk.ask(asked(Mode::Chat, "Whose map?"), from);
    talk.receive(step(0, StepKind::Recall, "map", None));
    let kept = Conversation::from_saved(talk.saved(), from);
    assert_eq!(kept.items.last(), Some(&Item::Status("Stopped.".into())));
    talk.receive(AgentEvent::Done);
    let nothing = Item::Status("Nothing to add.".into());
    assert_eq!(talk.items.last(), Some(&nothing));
}

#[gpui::test]
fn a_reading_gathers_its_notes_and_opens_the_one_picked(cx: &mut TestAppContext) {
    let (panel, editor, notes, cx) = open(cx);
    start(&panel, &editor, Mode::Story, cx);
    panel.update(cx, |panel, cx| {
        panel.receive("One.md", fix("Their was", "There was"), cx);
        panel.receive("One.md", note(), cx);
        let question = AgentEvent::Question {
            text: "Who made it?".into(),
        };
        panel.receive("One.md", question, cx);
        panel.receive("One.md", note(), cx);
        panel.receive("One.md", AgentEvent::Done, cx);
        let reading = &readings(panel)[0];
        assert_eq!((reading.found, reading.known), (3, 1));
        assert!(reading.finished);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("open-note").is_none());
    notes.update(cx, |notes, cx| notes.step(true, cx));
    cx.run_until_parked();
    let opened = cx.debug_bounds("open-note").expect("the note is open");
    let window = cx.update(|window, _| window.viewport_size());
    assert!(opened.left() >= px(0.) && opened.right() <= window.width);
    assert!(opened.bottom() <= window.height);
}

#[gpui::test]
fn what_a_reply_cost_shows_while_the_pointer_is_on_it(cx: &mut TestAppContext) {
    let (panel, editor, _notes, cx) = open(cx);
    let used = Usage {
        input: 9_000,
        ..Usage::call(Some(0.004))
    };
    start(&panel, &editor, Mode::Chat, cx);
    panel.update(cx, |panel, cx| {
        panel.receive("One.md", text("Stopped half"), cx);
        panel.stop(cx);
    });
    start(&panel, &editor, Mode::Story, cx);
    panel.update(cx, |panel, cx| {
        for event in [text("One slip."), AgentEvent::Usage(used), AgentEvent::Done] {
            panel.receive("One.md", event, cx);
        }
        let conversation = &panel.conversations["One.md"];
        let end = conversation.items.len() - 1;
        let costs: Vec<bool> = (0..=end)
            .map(|item| conversation.cost_of(item) == Some((end, used)))
            .collect();
        assert_eq!(costs, [false, false, false, false, true, true]);
        assert_eq!(panel.hovered, None);
    });
    cx.run_until_parked();
    let line = cx.debug_bounds("reply-cost").expect("its room is kept");
    let none = gpui::Modifiers::none();
    cx.simulate_mouse_move(line.center(), None, none);
    cx.run_until_parked();
    panel.read_with(cx, |panel, _| assert_eq!(panel.hovered, Some(5)));
    assert_eq!(cx.debug_bounds("reply-cost"), Some(line), "nothing moves");
    cx.simulate_mouse_move(gpui::point(px(1.), px(1.)), None, none);
    cx.run_until_parked();
    panel.read_with(cx, |panel, _| assert_eq!(panel.hovered, None));
}

#[gpui::test]
fn notes_left_by_a_question_get_a_block_of_their_own(cx: &mut TestAppContext) {
    let (panel, editor, _notes, cx) = open(cx);
    start(&panel, &editor, Mode::Chat, cx);
    panel.update(cx, |panel, cx| {
        panel.receive("One.md", note(), cx);
        panel.receive("One.md", AgentEvent::Done, cx);
        let readings = readings(panel);
        assert_eq!(readings.len(), 1);
        assert_eq!((readings[0].mode, readings[0].found), (Mode::Chat, 1));
    });
    cx.run_until_parked();
}

#[gpui::test]
fn all_notes_are_listed_once_and_stay_live(cx: &mut TestAppContext) {
    let (panel, editor, notes, cx) = open(cx);
    let hear = |mode, events: Vec<AgentEvent>, cx: &mut VisualTestContext| {
        start(&panel, &editor, mode, cx);
        panel.update(cx, |panel, cx| {
            for event in events {
                panel.receive("One.md", event, cx);
            }
        });
        cx.run_until_parked();
    };
    let groups = |cx: &mut VisualTestContext| {
        panel.read_with(cx, |panel, cx| {
            let groups = panel.listed_groups(&notes.read(cx).shown(cx)).into_iter();
            groups
                .map(|(name, ids)| (name, ids.len()))
                .collect::<Vec<_>>()
        })
    };
    let done = || AgentEvent::Done;
    hear(Mode::Story, vec![note(), done()], cx);
    hear(Mode::Proofread, vec![fix("Their", "There"), done()], cx);
    assert!(groups(cx).is_empty(), "nobody asked yet");
    let list = || vec![AgentEvent::ListNotes, AgentEvent::ListNotes, done()];
    hear(Mode::Chat, list(), cx);
    assert_eq!(groups(cx), [("Story", 1), ("Proofread", 1)]);
    panel.read_with(cx, |panel, _| {
        let items = &panel.conversations["One.md"].items;
        assert_eq!(items.last(), Some(&Item::AllNotes), "once, and no more");
        assert_eq!(items.iter().filter(|i| **i == Item::AllNotes).count(), 1);
    });
    assert!(cx.debug_bounds("all-notes").is_some());

    notes.update(cx, |notes, cx| notes.step(true, cx));
    cx.run_until_parked();
    let opened = cx.debug_bounds("open-note").expect("it opens in the list");
    let listed = cx.debug_bounds("all-notes").unwrap();
    assert!(opened.top() > listed.top() && opened.bottom() <= listed.bottom());

    hear(Mode::Proofread, vec![fix("Nobody", "No body"), done()], cx);
    assert_eq!(groups(cx), [("Story", 1), ("Proofread", 1)]);
    hear(Mode::Chat, list(), cx);
    assert_eq!(groups(cx), [("Story", 1), ("Proofread", 2)]);

    notes.update(cx, |notes, cx| {
        let id = notes.shown(cx)[0].id;
        notes.close(id, cx);
    });
    cx.run_until_parked();
    assert_eq!(groups(cx), [("Story", 1), ("Proofread", 1)]);
    panel.update(cx, |panel, cx| {
        panel.clear(cx);
        assert!(has_earlier(panel, cx));
    });
}

#[gpui::test]
fn a_note_far_down_the_list_is_scrolled_to(cx: &mut TestAppContext) {
    let (panel, editor, notes, cx) = open(cx);
    start(&panel, &editor, Mode::Story, cx);
    panel.update(cx, |panel, cx| {
        for n in 0..60 {
            let text = format!("Question {n}?");
            panel.receive("One.md", AgentEvent::Question { text }, cx);
        }
        panel.receive("One.md", note(), cx);
        panel.receive("One.md", AgentEvent::Done, cx);
    });
    start(&panel, &editor, Mode::Chat, cx);
    panel.update(cx, |panel, cx| {
        panel.receive("One.md", AgentEvent::ListNotes, cx);
        panel.receive("One.md", AgentEvent::Done, cx);
    });
    cx.run_until_parked();
    let (first, last) = notes.read_with(cx, |notes, cx| {
        let shown = notes.shown(cx);
        (shown[0].id, shown[shown.len() - 1].id)
    });
    for id in [last, first] {
        notes.update(cx, |notes, cx| notes.go_to(Some(id), cx));
        cx.run_until_parked();
        let view = panel.read_with(cx, |panel, _| panel.scroll.bounds());
        let opened = cx.debug_bounds("open-note").unwrap();
        assert!(
            opened.top() >= view.top() && opened.bottom() <= view.bottom(),
            "{opened:?} in {view:?}"
        );
    }
}

#[gpui::test]
fn notes_for_a_closed_writing_wait_until_it_is_open(cx: &mut TestAppContext) {
    let (panel, editor, notes, cx) = open(cx);
    start(&panel, &editor, Mode::Story, cx);
    let (two, two_notes) = cx.update(|_, cx| writing("Two.md", cx));
    panel.update(cx, |panel, cx| {
        panel.show_writing("Two.md".into(), &two, &two_notes, cx);
        assert!(!panel.running());
        panel.receive("One.md", note(), cx);
        panel.receive("One.md", text("Still here."), cx);
        assert!(!panel.conversations.contains_key("Two.md"));
        assert!(notes.read(cx).shown(cx).is_empty());
        assert!(two_notes.read(cx).shown(cx).is_empty());
    });
    let (again, again_notes) = cx.update(|_, cx| writing("One.md", cx));
    panel.update(cx, |panel, cx| {
        panel.show_writing("One.md".into(), &again, &again_notes, cx);
        assert!(panel.running());
        assert_eq!(again_notes.read(cx).shown(cx).len(), 1);
        assert_eq!(readings(panel)[0].found, 1);
        panel.stop(cx);
        panel.clear(cx);
        assert!(panel.conversations.is_empty());
        assert!(has_earlier(panel, cx), "clearing the talk keeps the notes");
    });
    cx.run_until_parked();
}

#[gpui::test]
fn a_reader_is_picked_for_one_message(cx: &mut TestAppContext) {
    let (panel, editor, notes, cx) = open(cx);
    panel.update(cx, |panel, cx| {
        assert_eq!(
            panel.readers(),
            [Mode::Proofread, Mode::Clarity, Mode::Story]
        );
        panel.pick(Some(Mode::Poem), cx);
        assert_eq!(panel.readers().len(), 4);
        panel.all_readers = true;
        assert_eq!(panel.readers().len(), 5);
    });
    start(&panel, &editor, Mode::Chat, cx);
    panel.update(cx, |panel, cx| {
        panel.receive("One.md", note(), cx);
    });
    let id = notes.read_with(cx, |notes, cx| notes.shown(cx)[0].id);
    panel.update_in(cx, |panel, window, cx| {
        panel.reply(id, window, cx);
        assert!(panel.reader.is_none() && panel.topic.is_some());
        panel.pick(Some(Mode::Clarity), cx);
        assert!(panel.topic.is_none());
    });
    cx.run_until_parked();
}

#[gpui::test]
fn stopping_and_failing_end_the_run_and_nothing_runs_without_ai(cx: &mut TestAppContext) {
    let (panel, editor, _notes, cx) = open(cx);
    start(&panel, &editor, Mode::Chat, cx);
    panel.update(cx, |panel, cx| {
        panel.stop(cx);
        let last = panel.conversations["One.md"].items.last();
        assert_eq!(last, Some(&Item::Status("Stopped.".into())));
    });
    start(&panel, &editor, Mode::Proofread, cx);
    panel.update(cx, |panel, cx| {
        panel.receive(
            "One.md",
            step(0, StepKind::Page, "it", worked("", vec![])),
            cx,
        );
        let error = AgentEvent::Error {
            message: "402".into(),
            problem: Problem::Credit,
        };
        panel.receive("One.md", error, cx);
        assert!(!panel.running());
        assert!(readings(panel).is_empty(), "only the failure is shown");
        let before = panel.conversations["One.md"].items.len();
        panel.try_again(cx);
        assert_eq!(panel.conversations["One.md"].items.len(), before);
        panel.read_as(Mode::Story, cx);
        assert_eq!(panel.reader, Some(Mode::Story), "picked, not sent");
    });
    cx.run_until_parked();
}

#[gpui::test]
fn a_run_follows_its_writing_to_a_new_name_and_can_be_stopped(cx: &mut TestAppContext) {
    let (panel, editor, _notes, cx) = open(cx);
    start(&panel, &editor, Mode::Chat, cx);
    panel.update(cx, |panel, cx| {
        panel.conversations.get_mut("One.md").unwrap().run = 1;
        panel.renamed("Novel", "Book", true);
        assert_eq!(panel.name_of(1).as_deref(), Some("One.md"));
        panel.renamed("One.md", "Two.md", false);
        assert_eq!(panel.name_of(1).as_deref(), Some("Two.md"));
        assert!(panel.running());
        panel.stop_all(cx);
        assert!(!panel.running());
    });
}

#[gpui::test]
fn a_talk_is_there_after_a_restart_and_goes_with_the_next_question(cx: &mut TestAppContext) {
    cx.update(crate::open_notes::pretend_saves);
    let (panel, editor, notes, cx) = open(cx);
    start(&panel, &editor, Mode::Chat, cx);
    panel.update(cx, |panel, cx| {
        panel.receive("One.md", text("Nobody's yet."), cx);
        panel.receive("One.md", AgentEvent::Done, cx);
    });
    start(&panel, &editor, Mode::Story, cx);
    panel.update(cx, |panel, cx| {
        panel.receive("One.md", note(), cx);
        panel.receive("One.md", text("Mind the map."), cx);
        panel.receive("One.md", AgentEvent::Done, cx);
    });
    let before = panel.read_with(cx, |panel, _| panel.conversations["One.md"].items.clone());
    panel.update(cx, |panel, cx| {
        panel.conversations.clear();
        panel.name.clear();
        panel.show_writing("One.md".into(), &editor, &notes, cx);
        let talk = &panel.conversations["One.md"];
        assert_eq!(talk.items, before);
        let turn = memoire_ai::Turn {
            asked: "What now?".into(),
            answered: "Nobody's yet.".into(),
        };
        assert_eq!(talk.earlier(), [turn], "a reading isn't part of the talk");
        assert!(!has_earlier(panel, cx), "its notes are still its own");

        panel.clear(cx);
        assert!(panel.conversations.is_empty());
        assert!(panel.can_put_back());
        panel.name = "Two.md".into();
        assert!(!panel.can_put_back(), "only where it was cleared");
        panel.name = "One.md".into();
        panel.put_back(cx);
        assert_eq!(panel.conversations.len(), 1, "clearing can be undone");
        assert!(!panel.can_put_back());
        panel.clear(cx);
        panel.name.clear();
        panel.show_writing("One.md".into(), &editor, &notes, cx);
        assert!(panel.conversations.is_empty());
    });
}

#[gpui::test]
fn a_part_that_cannot_be_read_back_does_not_lose_the_rest(cx: &mut TestAppContext) {
    let (_panel, editor, _notes, cx) = open(cx);
    let from = editor.read_with(cx, |editor, _| editor.passage_start(AROUND_CARET));
    let mut talk = Conversation::default();
    talk.ask(asked(Mode::Chat, "Whose map?"), from);
    talk.receive(text("Nobody's yet."));
    talk.receive(AgentEvent::Usage(Usage::call(Some(1.))));
    talk.receive(AgentEvent::Done);
    let mut saved = serde_json::to_value(talk.saved()).unwrap();
    let unknown = serde_json::json!({ "Drawing": 1 });
    saved["items"].as_array_mut().unwrap().insert(0, unknown);
    saved["waiting"] = serde_json::json!([[1, "nonsense"]]);
    let saved = serde_json::from_value(saved).unwrap();
    let kept = Conversation::from_saved(saved, from);
    assert_eq!(kept.items.len(), 3);
    assert!(matches!(&kept.items[0], Item::Status(said) if said.contains("couldn't be read")));
    assert_eq!(kept.items[2], Item::Text("Nobody's yet.".into()));
    assert!(kept.waiting.is_empty());
}

#[gpui::test]
fn being_signed_out_elsewhere_is_noticed(cx: &mut TestAppContext) {
    let (panel, editor, _notes, cx) = open(cx);
    for (which, busy, signed_out) in [
        (Local::Claude, Problem::ClaudeBusy, Problem::SignIn),
        (Local::Codex, Problem::CodexBusy, Problem::CodexSignIn),
    ] {
        cx.update(|_, cx| {
            let ready = LocalAi::found(which, local_ai::signed_in(None));
            local_ai::pretend(ready, cx);
        });
        start(&panel, &editor, Mode::Chat, cx);
        panel.update(cx, |panel, cx| {
            let error = |problem| AgentEvent::Error {
                message: "no".into(),
                problem,
            };
            let ai = local_ai::get(which, cx).unwrap();
            panel.receive("One.md", error(busy), cx);
            assert!(!ai.read(cx).is_checking());
            panel.receive("One.md", error(signed_out), cx);
            assert!(ai.read(cx).is_checking());
            ai.update(cx, |ai, _| ai.stop_checking());
        });
    }
}

#[gpui::test]
fn a_long_talk_keeps_its_last_turns_and_their_costs(cx: &mut TestAppContext) {
    let (panel, editor, _notes, cx) = open(cx);
    let from = editor.read_with(cx, |editor, _| editor.passage_start(AROUND_CARET));
    let mut talk = Conversation::default();
    for n in 0..60 {
        talk.ask(asked(Mode::Chat, &n.to_string()), from);
        talk.receive(text("Yes."));
        talk.receive(AgentEvent::Usage(Usage::call(Some(f64::from(n)))));
        talk.receive(AgentEvent::Done);
    }
    let kept = Conversation::from_saved(talk.saved(), from);
    assert_eq!(kept.items.len(), 100);
    assert_eq!(kept.items[0], Item::Asked(asked(Mode::Chat, "10")));
    assert_eq!(kept.cost_of(0), None);
    assert_eq!(kept.cost_of(1).unwrap().1.cost, 10.);
    talk.ask(asked(Mode::Chat, "Cut off"), from);
    let kept = Conversation::from_saved(talk.saved(), from);
    assert_eq!(kept.items.last(), Some(&Item::Status("Stopped.".into())));
    drop(panel);
}

#[gpui::test]
fn a_click_on_the_talk_moves_the_cursor_and_one_on_a_note_does_not(cx: &mut TestAppContext) {
    let (panel, editor, notes, cx) = open(cx);
    start(&panel, &editor, Mode::Chat, cx);
    panel.update(cx, |panel, cx| panel.receive("One.md", note(), cx));
    notes.update(cx, |notes, cx| {
        let id = notes.shown(cx)[0].id;
        notes.choose(Some(id), cx);
    });
    cx.update(gpui::Window::blur);
    cx.run_until_parked();
    let inside = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| panel.focus_handle(cx).is_focused(window))
    };
    let none = gpui::Modifiers::none();
    let note = cx.debug_bounds("open-note").unwrap();
    cx.simulate_click(note.center(), none);
    assert!(!inside(cx));
    cx.simulate_click(gpui::point(note.center().x, note.bottom() + px(60.)), none);
    assert!(inside(cx));
}

#[gpui::test]
fn a_message_not_sent_waits_for_its_writing(cx: &mut TestAppContext) {
    let (panel, editor, notes, cx) = open(cx);
    let (two, two_notes) = cx.update(|_, cx| writing("Two.md", cx));
    let typed = |panel: &AssistantPanel, cx: &App| panel.field.read(cx).text().to_string();
    panel.update(cx, |panel, cx| {
        panel
            .field
            .update(cx, |field, cx| field.set_text("Whose map?", cx));
        panel.pick(Some(Mode::Story), cx);
        panel.show_writing("Two.md".into(), &two, &two_notes, cx);
        assert_eq!((typed(panel, cx).as_str(), panel.reader), ("", None));
        panel.renamed("One.md", "Three.md", false);
        panel.show_writing("Three.md".into(), &editor, &notes, cx);
        assert_eq!(typed(panel, cx), "Whose map?");
        assert_eq!(panel.reader, Some(Mode::Story));
        assert!(panel.drafts.is_empty());
    });
}

#[test]
fn a_message_carries_its_reader_or_the_note_it_is_about() {
    assert_eq!(asked(Mode::Chat, "Who is Ilse?").message(), "Who is Ilse?");
    assert_eq!(asked(Mode::Proofread, "").message(), "Proofread this.");
    assert_eq!(
        asked(Mode::Poem, "the last line").message(),
        "Read this as a poem. In particular: the last line"
    );
    let mut reply = asked(Mode::Chat, "Ilse's.");
    reply.topic = Some(Topic {
        words: "a map".into(),
        body: "Whose map?".into(),
    });
    assert_eq!(
        reply.message(),
        "You left me this note on “a map”: “Whose map?”\n\nIlse's."
    );
}

#[test]
fn a_block_says_how_far_along_it_is() {
    let reading = |mode, found, known, finished| Reading {
        id: 1,
        mode,
        found,
        known,
        finished,
    };
    let story = reading(Mode::Story, 3, 0, true);
    assert_eq!(progress(&story, 0, true), "Reading…");
    assert_eq!(progress(&story, 1, false), "1 note");
    assert_eq!(progress(&story, 0, false), "✓ All 3 done");
    let fixes = reading(Mode::Proofread, 2, 0, true);
    assert_eq!(progress(&fixes, 2, false), "2 fixes");
    let nothing = reading(Mode::Story, 0, 0, true);
    assert_eq!(progress(&nothing, 0, false), "✓ Nothing to point out");
    let stopped = reading(Mode::Story, 0, 0, false);
    assert_eq!(progress(&stopped, 0, false), "Stopped");
    let known = reading(Mode::Story, 0, 2, true);
    assert_eq!(progress(&known, 0, false), "✓ Nothing new");
}

#[gpui::test]
fn the_snapshot_has_the_writing(cx: &mut TestAppContext) {
    let (_, editor, _, cx) = open(cx);
    editor.read_with(cx, |editor, _| {
        let context = snapshot("Novel/One.md", editor);
        assert_eq!(context.title, "One");
        assert_eq!(context.binder.as_deref(), Some("Novel"));
        assert_eq!(context.window, TEXT);
        assert!(context.selection.is_none());
    });
}

#[gpui::test]
fn what_the_companion_is_always_told_comes_before_what_is_named(cx: &mut TestAppContext) {
    let (_, editor, _, cx) = open(cx);
    let entry = |name: &str, pinned: bool| {
        let path = format!("Novel/Codex/Characters/{name}.md");
        let mut entry = memoire_core::codex::parse_entity(&path, "---\ntype: character\n---\n");
        entry.name = name.into();
        entry.pinned = pinned;
        entry
    };
    let first = TEXT.split_whitespace().nth(1).unwrap();
    editor.update(cx, |editor, cx| {
        editor.set_codex(vec![entry(first, false), entry("Zzyzx", true)], cx);
        let context = snapshot("Novel/One.md", editor);
        let told: Vec<_> = context.codex.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(told, ["Zzyzx", first]);
        assert_eq!(context.codex[0].kind, "character");
        assert_eq!(context.sheets.len(), 1, "only what is named is checked");
    });
}

impl AssistantPanel {
    pub(crate) fn talks(&self) -> Vec<(String, bool)> {
        self.conversations
            .iter()
            .map(|(name, talk)| (name.clone(), talk.running.is_some()))
            .collect()
    }

    pub(crate) fn pretend_reply(&mut self, name: &str, said: &str, cx: &mut Context<Self>) {
        let conversation = self.conversations.entry(name.into()).or_default();
        if conversation.running.is_none() {
            let from = self.editor.upgrade().unwrap().read(cx).passage_start(9_000);
            conversation.ask(asked(Mode::Chat, "What now?"), from);
            conversation.running = Some(Task::ready(()));
        }
        self.receive(name, text(said), cx);
    }
}

#[gpui::test]
fn the_set_up_card_keeps_the_choice_until_it_is_turned_on(cx: &mut TestAppContext) {
    let signed_out = LocalAi::found(Local::Codex, Status::SignedOut);
    cx.update(|cx| local_ai::pretend(signed_out, cx));
    let (panel, _, _, cx) = open(cx);
    for engine in [
        AiProvider::Claude,
        AiProvider::Codex,
        AiProvider::OpenRouter,
    ] {
        panel.update(cx, |panel, cx| {
            panel.engine = Some(engine);
            cx.notify();
        });
        cx.run_until_parked();
        panel.read_with(cx, |panel, cx| assert_eq!(panel.engine(cx), engine));
    }
    panel.update_in(cx, |panel, window, cx| {
        panel.engine = Some(AiProvider::Codex);
        panel.turn_on(window, cx);
        assert_eq!(panel.engine, Some(AiProvider::Codex), "not signed in yet");
    });
}

fn read_in_full(
    panel: &Entity<AssistantPanel>,
    editor: &Entity<EditorView>,
    cx: &mut VisualTestContext,
) {
    let place = editor.read_with(cx, |editor, _| editor.passage(AROUND_CARET));
    panel.update(cx, |panel, _| {
        let conversation = panel.conversations.entry("One.md".into()).or_default();
        conversation.full = Some(FullRead::new(Mode::Story, "pace".into(), place));
    });
}

fn next_read(
    panel: &Entity<AssistantPanel>,
    editor: &Entity<EditorView>,
    events: Vec<AgentEvent>,
    cx: &mut VisualTestContext,
) -> Request {
    let from = editor.read_with(cx, |editor, _| editor.passage_start(AROUND_CARET));
    let request = panel.update(cx, |panel, cx| {
        let request = panel.full().unwrap().request(String::new()).unwrap();
        let conversation = panel.conversations.get_mut("One.md").unwrap();
        conversation.ask(request.clone(), from);
        conversation.running = Some(Task::ready(()));
        for event in events {
            panel.receive("One.md", event, cx);
        }
        request
    });
    cx.run_until_parked();
    request
}

fn told(panel: &Entity<AssistantPanel>, cx: &mut VisualTestContext) -> String {
    panel.read_with(cx, |panel, _| panel.full().unwrap().told().join("\n"))
}

#[gpui::test]
fn a_full_read_waits_after_each_reader_and_tells_the_next(cx: &mut TestAppContext) {
    let (panel, editor, notes, cx) = open(cx);
    read_in_full(&panel, &editor, cx);
    let first = next_read(&panel, &editor, vec![note(), AgentEvent::Done], cx);
    assert_eq!((first.mode, first.round), (Mode::Story, 1));
    panel.read_with(cx, |panel, _| assert!(!panel.running(), "it waits"));

    let id = notes.read_with(cx, |notes, cx| notes.shown(cx)[0].id);
    notes.update(cx, |notes, cx| notes.leave_on_purpose(id, cx));
    cx.run_until_parked();
    let heard = told(&panel, cx);
    assert!(heard.starts_with("The writer asked this full read to look at: pace"));
    assert!(heard.contains("Story noted on “read the map”: Whose map?"));
    assert!(heard.contains("meant it"));

    start(&panel, &editor, Mode::Chat, cx);
    panel.update(cx, |panel, cx| {
        panel.receive("One.md", AgentEvent::Done, cx);
    });
    assert!(told(&panel, cx).contains("The writer said: What now?"));

    let again = next_read(&panel, &editor, vec![AgentEvent::Done], cx);
    assert_eq!((again.mode, again.round), (Mode::Story, 2));
    assert!(again.message().contains("You have read this before"));
    assert!(!first.message().contains("You have read this before"));

    panel.update(cx, |panel, cx| panel.with_full(cx, |full| full.at += 1));
    let next = next_read(&panel, &editor, vec![AgentEvent::Done], cx);
    assert_eq!((next.mode, next.round), (Mode::Clarity, 1));
}

#[gpui::test]
fn a_note_put_back_is_no_longer_settled(cx: &mut TestAppContext) {
    let (panel, editor, notes, cx) = open(cx);
    read_in_full(&panel, &editor, cx);
    next_read(&panel, &editor, vec![note(), AgentEvent::Done], cx);
    let id = notes.read_with(cx, |notes, cx| notes.shown(cx)[0].id);
    notes.update(cx, |notes, cx| notes.leave_on_purpose(id, cx));
    cx.run_until_parked();
    let settled = panel.read_with(cx, |panel, _| panel.full().unwrap().settled.clone());
    assert_eq!(settled.len(), 1);
    notes.update(cx, |_, cx| {
        cx.emit(Settling::Reopened(settled[0].clone()));
    });
    cx.run_until_parked();
    panel.read_with(cx, |panel, _| {
        assert!(panel.full().unwrap().settled.is_empty());
    });
}

#[gpui::test]
fn a_read_that_failed_with_nothing_said_does_not_count(cx: &mut TestAppContext) {
    let (panel, editor, _notes, cx) = open(cx);
    read_in_full(&panel, &editor, cx);
    let error = AgentEvent::Error {
        problem: Problem::Other,
        message: "No.".into(),
    };
    next_read(&panel, &editor, vec![error], cx);
    panel.read_with(cx, |panel, _| {
        let full = panel.full().unwrap();
        assert_eq!(full.rounds(Mode::Story), 0);
        assert_eq!(full.request(String::new()).unwrap().round, 1);
    });
}

#[gpui::test]
fn a_full_read_is_there_after_a_restart(cx: &mut TestAppContext) {
    let (panel, editor, _notes, cx) = open(cx);
    read_in_full(&panel, &editor, cx);
    next_read(&panel, &editor, vec![note(), AgentEvent::Done], cx);
    let from = editor.read_with(cx, |editor, _| editor.passage_start(AROUND_CARET));
    let restored =
        |saved, from| Conversation::from_saved(serde_json::from_value(saved).unwrap(), from);
    panel.read_with(cx, |panel, _| {
        let talk = &panel.conversations["One.md"];
        let mut saved = serde_json::to_value(talk.saved()).unwrap();
        let back = restored(saved.clone(), from);
        assert_eq!(back.full, talk.full);
        assert!(back.full.is_some());
        saved["full"] = "not one".into();
        let back = restored(saved.clone(), from);
        assert!(back.full.is_none() && !back.items.is_empty());
        saved.as_object_mut().unwrap().remove("full");
        let back = restored(saved, from);
        assert!(back.full.is_none() && !back.items.is_empty());
    });
}

#[gpui::test]
fn a_full_read_is_picked_and_ended_by_a_click(cx: &mut TestAppContext) {
    cx.update(|cx| local_ai::pretend(LocalAi::found(Local::Claude, Status::SignedOut), cx));
    let (panel, editor, _notes, cx) = open(cx);
    read_in_full(&panel, &editor, cx);
    next_read(&panel, &editor, vec![note(), AgentEvent::Done], cx);
    cx.run_until_parked();
    assert!(cx.debug_bounds("full-steps").is_some());
    assert!(cx.debug_bounds("full-next").is_some());
    panel.update(cx, |panel, cx| {
        panel.with_full(cx, |full| full.at = full.readers.len());
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("full-next").is_none(), "nobody is left");
    panel.update(cx, AssistantPanel::end_full);
    cx.run_until_parked();
    assert!(cx.debug_bounds("full-steps").is_none());
    panel.update(cx, |panel, cx| {
        panel.pick_whole(true, cx);
        assert!(panel.whole);
        panel.pick(Some(Mode::Poem), cx);
        assert!(!panel.whole, "one or the other");
    });
}

#[test]
fn a_full_read_ends_with_what_each_reader_came_to() {
    use super::full_read::tally;
    let story = tally(Mode::Story, 2, 4, 0);
    assert_eq!(story, "Story: 2 reads, 4 notes, all settled");
    let clarity = tally(Mode::Clarity, 1, 3, 1);
    assert_eq!(clarity, "Clarity: 1 read, 3 notes, 1 open");
    let proof = tally(Mode::Proofread, 1, 0, 0);
    assert_eq!(proof, "Proofread: 1 read, nothing to point out");
    assert_eq!(tally(Mode::Poem, 0, 0, 0), "Poem: not read");
}

#[gpui::test]
fn a_read_stopped_before_it_found_anything_starts_over(cx: &mut TestAppContext) {
    let (panel, editor, _notes, cx) = open(cx);
    read_in_full(&panel, &editor, cx);
    next_read(&panel, &editor, Vec::new(), cx);
    panel.update(cx, |panel, cx| {
        let saved = panel.conversations["One.md"].saved();
        panel.stop(cx);
        let round = |full: &FullRead| full.request(String::new()).unwrap().round;
        assert_eq!(round(panel.full().unwrap()), 1);
        let from = editor.read(cx).passage_start(AROUND_CARET);
        let back = Conversation::from_saved(saved, from);
        assert_eq!(
            round(&back.full.unwrap()),
            1,
            "so does one cut off by quitting"
        );
    });
    cx.run_until_parked();
}

#[gpui::test]
fn a_retried_or_long_message_leaves_room_for_the_rest(cx: &mut TestAppContext) {
    let (panel, editor, _notes, cx) = open(cx);
    read_in_full(&panel, &editor, cx);
    panel.update(cx, |panel, cx| {
        panel.with_full(cx, |full| {
            full.say("Leave it.".into());
            full.say("Leave it.".into());
            assert_eq!(full.said.len(), 1);
            full.say("é".repeat(5_000));
            assert!(full.said[1].len() < 400);
        });
    });
}

#[gpui::test]
fn a_reader_that_cannot_be_called_leaves_the_full_read_where_it_was(cx: &mut TestAppContext) {
    let (panel, editor, _notes, cx) = open(cx);
    read_in_full(&panel, &editor, cx);
    next_read(&panel, &editor, vec![note(), AgentEvent::Done], cx);
    panel.update(cx, |panel, cx| {
        panel.call_next(cx);
        assert_eq!(
            panel.full().unwrap().reader(),
            Some(Mode::Story),
            "AI is off"
        );
    });
    cx.run_until_parked();
}

#[test]
fn a_second_proofread_is_asked_about_fixes_not_notes() {
    let again = |mode| Request {
        round: 2,
        ..asked(mode, "")
    };
    let proofread = again(Mode::Proofread).message();
    assert!(proofread.contains("turned down") && !proofread.contains("notes"));
    assert!(again(Mode::Clarity).message().contains("three at most"));
}
