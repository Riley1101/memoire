//! A screenplay: Fountain on disk, script elements in the editor, and the
//! Return and element keys a screenwriter expects.

use editor_core::{
    markdown, BlockKind, Editor, EditorCommand, Position, ScriptElement, SelectionRange,
};

const FILE: &str = "\
---
format: screenplay
---

INT. MAP ROOM - DAY

Ada leans over the chart.

ADA
(quietly)
It's moved.
";

fn screenplay(body: &str) -> Editor {
    Editor::new(markdown::parse(
        "s.md",
        &format!("---\nformat: screenplay\n---\n\n{body}"),
    ))
}

fn elements(editor: &Editor) -> Vec<(ScriptElement, String)> {
    editor
        .document()
        .blocks()
        .iter()
        .map(|b| match &b.kind {
            BlockKind::Script { element, content } => (*element, content.plain_text()),
            other => panic!("not a script block: {other:?}"),
        })
        .collect()
}

fn caret_at_end(editor: &mut Editor, index: usize) {
    let block = &editor.document().blocks()[index];
    let at = Position::new(block.id, block.content().unwrap().len());
    editor
        .apply(EditorCommand::SetSelection(SelectionRange::collapsed(at)))
        .unwrap();
}

fn typed(editor: &mut Editor, text: &str) {
    editor.apply(EditorCommand::insert_text(text)).unwrap();
}

#[test]
fn a_screenplay_file_round_trips_byte_for_byte() {
    let document = markdown::parse("s.md", FILE);
    assert!(editor_core::fountain::is_screenplay(&document));
    assert_eq!(markdown::to_markdown(&document), FILE);
}

#[test]
fn a_writing_without_the_format_stays_markdown() {
    let document = markdown::parse("a.md", "INT. MAP ROOM - DAY\n\nADA\nHello.\n");
    assert!(document
        .blocks()
        .iter()
        .all(|b| matches!(b.kind, BlockKind::Paragraph { .. })));
}

#[test]
fn return_after_a_name_starts_the_speech() {
    let mut editor = screenplay("Ada leans over the chart.\n");
    caret_at_end(&mut editor, 0);
    editor.apply(EditorCommand::SplitBlock).unwrap();
    editor
        .apply(EditorCommand::SetScriptElement(ScriptElement::Character))
        .unwrap();
    typed(&mut editor, "ada");
    editor.apply(EditorCommand::SplitBlock).unwrap();
    typed(&mut editor, "It's moved.");
    editor.apply(EditorCommand::SplitBlock).unwrap();

    assert_eq!(
        elements(&editor),
        vec![
            (ScriptElement::Action, "Ada leans over the chart.".into()),
            (ScriptElement::Character, "ADA".into()),
            (ScriptElement::Dialogue, "It's moved.".into()),
            (ScriptElement::Action, String::new()),
        ]
    );
}

#[test]
fn typed_lines_become_the_elements_they_read_as() {
    let mut editor = screenplay("");
    typed(&mut editor, "int. map room - day");
    editor.apply(EditorCommand::SplitBlock).unwrap();
    typed(&mut editor, "She waits.");
    editor.apply(EditorCommand::SplitBlock).unwrap();
    typed(&mut editor, "ADA");
    editor.apply(EditorCommand::SplitBlock).unwrap();
    typed(&mut editor, "Well?");

    assert_eq!(
        elements(&editor),
        vec![
            (ScriptElement::SceneHeading, "INT. MAP ROOM - DAY".into()),
            (ScriptElement::Action, "She waits.".into()),
            (ScriptElement::Character, "ADA".into()),
            (ScriptElement::Dialogue, "Well?".into()),
        ]
    );
}

#[test]
fn names_and_headings_are_typed_in_capitals() {
    let mut editor = screenplay("");
    editor
        .apply(EditorCommand::SetScriptElement(ScriptElement::Character))
        .unwrap();
    typed(&mut editor, "tomas");
    assert_eq!(
        elements(&editor)[0],
        (ScriptElement::Character, "TOMAS".into())
    );
}

#[test]
fn return_on_an_empty_element_makes_it_action() {
    let mut editor = screenplay("ADA\nHello.\n");
    caret_at_end(&mut editor, 1);
    editor.apply(EditorCommand::SplitBlock).unwrap();
    editor
        .apply(EditorCommand::SetScriptElement(ScriptElement::Character))
        .unwrap();
    editor.apply(EditorCommand::SplitBlock).unwrap();
    assert_eq!(elements(&editor)[2], (ScriptElement::Action, String::new()));
    assert_eq!(elements(&editor).len(), 3);
}

#[test]
fn a_parenthetical_brings_its_brackets() {
    let mut editor = screenplay("ADA\nHello.\n");
    caret_at_end(&mut editor, 1);
    editor.apply(EditorCommand::SplitBlock).unwrap();
    editor
        .apply(EditorCommand::SetScriptElement(
            ScriptElement::Parenthetical,
        ))
        .unwrap();
    typed(&mut editor, "beat");
    assert_eq!(
        elements(&editor)[2],
        (ScriptElement::Parenthetical, "(beat)".into())
    );

    // And takes them away again.
    editor
        .apply(EditorCommand::SetScriptElement(ScriptElement::Dialogue))
        .unwrap();
    assert_eq!(
        elements(&editor)[2],
        (ScriptElement::Dialogue, "beat".into())
    );
}

#[test]
fn saving_writes_fountain() {
    let mut editor = screenplay("");
    typed(&mut editor, "EXT. BEACH - DAWN");
    editor.apply(EditorCommand::SplitBlock).unwrap();
    typed(&mut editor, "Gulls.");
    editor.apply(EditorCommand::SplitBlock).unwrap();
    typed(&mut editor, "ADA");
    editor.apply(EditorCommand::SplitBlock).unwrap();
    typed(&mut editor, "Eleven.");

    assert_eq!(
        markdown::to_markdown(editor.document()),
        "---\nformat: screenplay\n---\n\nEXT. BEACH - DAWN\n\nGulls.\n\nADA\nEleven.\n"
    );
}

#[test]
fn pasting_fountain_into_a_screenplay_keeps_its_elements() {
    let mut editor = screenplay("");
    editor
        .apply(EditorCommand::InsertMarkdown(
            "INT. HALL - NIGHT\n\nTOMAS\nWho's there?".into(),
        ))
        .unwrap();
    assert_eq!(
        elements(&editor),
        vec![
            (ScriptElement::SceneHeading, "INT. HALL - NIGHT".into()),
            (ScriptElement::Character, "TOMAS".into()),
            (ScriptElement::Dialogue, "Who's there?".into()),
        ]
    );
}

#[test]
fn copying_elements_gives_fountain() {
    let mut editor = screenplay("ADA\nHello.\n\nShe goes.\n");
    let blocks = editor.document().blocks().to_vec();
    editor
        .apply(EditorCommand::SetSelection(SelectionRange::new(
            Position::new(blocks[0].id, 0),
            Position::new(blocks[2].id, 9),
        )))
        .unwrap();
    assert_eq!(
        editor.copy().unwrap().to_markdown(),
        "ADA\nHello.\n\nShe goes."
    );
}

#[test]
fn a_new_screenplay_opens() {
    let text = "---\nformat: screenplay\n---\n\nFADE IN:\n\n.\n";
    let document = markdown::parse("s.md", text);
    let editor = Editor::new(document);
    assert_eq!(
        elements(&editor),
        vec![
            (ScriptElement::Action, "FADE IN:".into()),
            (ScriptElement::SceneHeading, String::new()),
        ]
    );
    assert_eq!(markdown::to_markdown(editor.document()), text);
    editor_core::fountain::page_estimate(editor.document().blocks());
}

#[test]
fn return_inside_a_parenthetical_starts_the_speech() {
    let mut editor = screenplay("TOMAS\nWell.\n");
    caret_at_end(&mut editor, 1);
    editor.apply(EditorCommand::SplitBlock).unwrap();
    editor
        .apply(EditorCommand::SetScriptElement(
            ScriptElement::Parenthetical,
        ))
        .unwrap();
    // The caret sits between the brackets.
    typed(&mut editor, "dry");
    editor.apply(EditorCommand::SplitBlock).unwrap();
    typed(&mut editor, "Chart's a promise.");
    assert_eq!(
        elements(&editor)[2..],
        [
            (ScriptElement::Parenthetical, "(dry)".into()),
            (ScriptElement::Dialogue, "Chart's a promise.".into()),
        ]
    );
}

#[test]
fn pasting_emphasis_into_action_keeps_fountain_stars() {
    let mut editor = screenplay("");
    typed(&mut editor, "She waits.");
    editor
        .apply(EditorCommand::InsertMarkdown(
            " Then *out* she goes.".into(),
        ))
        .unwrap();
    assert_eq!(
        markdown::to_markdown(editor.document()),
        "---\nformat: screenplay\n---\n\nShe waits. Then *out* she goes.\n"
    );
}

#[test]
fn a_typed_fountain_mark_forces_the_element_on_return() {
    let mut editor = screenplay("");
    typed(&mut editor, "> smash cut to:");
    editor.apply(EditorCommand::SplitBlock).unwrap();
    typed(&mut editor, "@McKenna");
    editor.apply(EditorCommand::SplitBlock).unwrap();
    typed(&mut editor, "Hold still.");
    assert_eq!(
        elements(&editor),
        vec![
            (ScriptElement::Transition, "SMASH CUT TO:".into()),
            (ScriptElement::Character, "MCKENNA".into()),
            (ScriptElement::Dialogue, "Hold still.".into()),
        ]
    );
}

#[test]
fn an_untouched_writing_can_change_format_and_back() {
    use editor_core::fountain::{choose_format, is_untouched};
    let parse = |text: &str| markdown::parse("s.md", text);

    assert!(is_untouched(&parse("")));
    let script = choose_format("", true);
    assert_eq!(script, "---\nformat: screenplay\n---\n\nFADE IN:\n\n.\n");
    assert!(is_untouched(&parse(&script)));
    assert_eq!(choose_format(&script, false), "");

    // Other front matter stays through both.
    let kept = choose_format("---\nstatus: draft\n---\n\n", true);
    assert!(kept.starts_with("---\nformat: screenplay\nstatus: draft\n---"));
    assert_eq!(choose_format(&kept, false), "---\nstatus: draft\n---\n\n");

    // Anything written settles it.
    assert!(!is_untouched(&parse("Hello\n")));
    assert!(!is_untouched(&parse("# \n")));
    assert!(!is_untouched(&parse(&script.replace(".\n", "INT. HALL\n"))));
}
