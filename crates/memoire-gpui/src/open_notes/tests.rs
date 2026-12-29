use super::*;
use gpui::{AppContext, TestAppContext};
use memoire_ai::{FixKind, MarginNote, MechanicalFix, NoteKind};

const TEXT: &str = "Their was a map. Their was a bell.\n\nNobody read the map.";

fn open(cx: &mut TestAppContext) -> (Entity<OpenNotes>, Entity<EditorView>) {
    cx.update(|cx| {
        cx.set_global(crate::store::Store::default());
        crate::theme::refresh(cx);
        toast::init(cx);
        cx.set_global(Saves(NoteStore::in_memory().unwrap()));
    });
    opened("One.md", cx)
}

fn opened(name: &str, cx: &mut TestAppContext) -> (Entity<OpenNotes>, Entity<EditorView>) {
    let editor = cx.new(|cx| EditorView::new(editor_core::parse(name, TEXT), None, cx));
    let notes = cx.new(|cx| OpenNotes::new(name.into(), editor.clone(), cx));
    (notes, editor)
}

fn fix() -> Remark {
    Remark::Fix(MechanicalFix {
        original: "Their was".into(),
        replacement: "There was".into(),
        kind: FixKind::Spelling,
        reason: "Homophone.".into(),
    })
}

fn note(anchor: &str) -> Remark {
    Remark::Note(MarginNote {
        anchor: anchor.into(),
        kind: NoteKind::Question,
        body: "Whose map?".into(),
        why: None,
    })
}

fn add(notes: &mut OpenNotes, remark: Remark, cx: &mut Context<OpenNotes>) -> Added {
    let from = notes.editor.read(cx).passage_start(9_000);
    notes.add(remark, 7, from, cx)
}

#[gpui::test]
fn accepting_skipping_and_finishing_clears_the_notes(cx: &mut TestAppContext) {
    let (notes, editor) = open(cx);
    notes.update(cx, |notes, cx| {
        assert_eq!(add(notes, note("read the map"), cx), Added::New);
        assert_eq!(add(notes, note("read the map"), cx), Added::Known);
        assert_eq!(add(notes, fix(), cx), Added::New);
        assert_eq!(add(notes, fix(), cx), Added::New);
        assert_eq!(add(notes, fix(), cx), Added::Known);
        assert_eq!(add(notes, note("words not there"), cx), Added::Dropped);
        assert_eq!(notes.shown_ids(cx), [2, 3, 1], "in the order of the page");

        notes.step(true, cx);
        notes.accept(2, cx);
        assert_eq!(notes.current, Some(3));
        notes.close(3, cx);
        assert_eq!(notes.current, Some(1));
        notes.close(1, cx);
        assert!(notes.current.is_none() && notes.shown(cx).is_empty());
        assert_eq!(add(notes, fix(), cx), Added::Dropped, "skipped before");
    });
    editor.read_with(cx, |editor, _| {
        let text = editor.plain_text();
        assert!(text.starts_with("There was a map. Their was a bell."));
    });
}

#[gpui::test]
fn accepting_all_takes_only_the_fixes_of_that_reading(cx: &mut TestAppContext) {
    let (notes, editor) = open(cx);
    notes.update(cx, |notes, cx| {
        add(notes, fix(), cx);
        add(notes, note("read the map"), cx);
        add(notes, fix(), cx);
        notes.accept_all(&[8], cx);
        assert_eq!(notes.shown(cx).len(), 3);
        notes.accept_all(&[7], cx);
        assert_eq!(notes.shown_ids(cx), [2]);
    });
    editor.read_with(cx, |editor, _| {
        assert!(!editor.plain_text().contains("Their"));
    });
}

#[gpui::test]
fn open_notes_are_there_again_next_time(cx: &mut TestAppContext) {
    let (notes, _editor) = open(cx);
    notes.update(cx, |notes, cx| {
        add(notes, note("Nobody read"), cx);
        add(notes, fix(), cx);
        notes.close(2, cx);
    });
    cx.update(|cx| renamed("One.md", "Two.md", false, cx));
    let (again, _editor) = opened("Two.md", cx);
    again.read_with(cx, |notes, cx| {
        assert_eq!(notes.shown(cx).len(), 1);
        assert_eq!(notes.notes[0].words(), "Nobody read");
        assert_eq!(notes.notes[0].reading, 7);
        assert_eq!(notes.skipped.len(), 1);
    });
}

#[gpui::test]
fn a_note_whose_words_are_gone_waits_for_them(cx: &mut TestAppContext) {
    let (notes, _editor) = open(cx);
    notes.update(cx, |notes, cx| {
        add(notes, note("Nobody read"), cx);
    });
    let changed =
        cx.new(|cx| EditorView::new(editor_core::parse("One.md", "Another page."), None, cx));
    let without = cx.new(|cx| OpenNotes::new("One.md".into(), changed, cx));
    without.update(cx, |notes, cx| {
        assert!(notes.shown(cx).is_empty());
        notes.save(cx);
    });
    let (again, _editor) = opened("One.md", cx);
    again.read_with(cx, |notes, cx| {
        assert_eq!(notes.shown(cx).len(), 1);
        assert_eq!(notes.shown(cx)[0].words(), "Nobody read");
    });
}

#[gpui::test]
fn what_was_on_purpose_is_told_while_its_words_are_there(cx: &mut TestAppContext) {
    let (notes, _editor) = open(cx);
    let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let hears = heard.clone();
    cx.update(|cx| {
        cx.subscribe(&notes, move |_, event: &Settling, _| {
            hears.borrow_mut().push(match event {
                Settling::Settled(settled) => (settled[0].how, true),
                Settling::Reopened(settled) => (settled.how, false),
            });
        })
        .detach();
    });
    let mut was_open = None;
    notes.update(cx, |notes, cx| {
        add(notes, note("read the map"), cx);
        add(notes, fix(), cx);
        let was = notes.saved(cx).open.remove(0);
        notes.leave_on_purpose(1, cx);
        notes.close(2, cx);
        was_open = Some(was);
        assert_eq!(notes.meant(cx), ["on “read the map”: Whose map?"]);
    });
    let (again, _editor) = opened("One.md", cx);
    again.read_with(cx, |notes, cx| assert_eq!(notes.meant(cx).len(), 1));
    let changed =
        cx.new(|cx| EditorView::new(editor_core::parse("One.md", "Another page."), None, cx));
    let without = cx.new(|cx| OpenNotes::new("One.md".into(), changed, cx));
    without.read_with(cx, |notes, cx| assert!(notes.meant(cx).is_empty()));
    notes.update(cx, |notes, cx| {
        let settled = Settled {
            reading: 7,
            words: "read the map".into(),
            body: "Whose map?".into(),
            how: How::OnPurpose,
        };
        let was = was_open.unwrap();
        notes.reopen(was.clone(), &settled, cx);
        assert!(notes.meant(cx).is_empty());
        assert_eq!(notes.shown(cx).len(), 1, "it is open again");
        notes.reopen(was, &settled, cx);
        assert_eq!(notes.shown(cx).len(), 1, "only once");
    });
    let heard = heard.borrow();
    let purpose = How::OnPurpose;
    assert_eq!(
        *heard,
        [(purpose, true), (How::Skipped, true), (purpose, false)]
    );
}

#[gpui::test]
fn undoing_on_purpose_puts_the_note_back_where_it_was(cx: &mut TestAppContext) {
    let (notes, editor) = open(cx);
    let later = editor.read_with(cx, |editor, _| Position::new(editor.paragraphs()[1], 0));
    notes.update(cx, |notes, cx| {
        notes.add(note("map"), 7, later, cx);
        let place = notes.editor.read(cx).mark_place(1);
        let put_back = notes.saved(cx).open.remove(0);
        notes.leave_on_purpose(1, cx);
        let settled = Settled {
            reading: 7,
            words: "map".into(),
            body: "Whose map?".into(),
            how: How::OnPurpose,
        };
        notes.reopen(put_back, &settled, cx);
        let id = notes.shown(cx)[0].id;
        assert_eq!(notes.editor.read(cx).mark_place(id), place);
    });
}
