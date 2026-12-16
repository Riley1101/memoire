//! Return in a list: a new item, and on an empty item, out of the list.

use editor_core::{markdown, Editor, EditorCommand, Position, SelectionRange};

fn open(source: &str) -> Editor {
    Editor::new(markdown::parse("test.md", source))
}

/// The caret in the nth text block, `offset` chars in.
fn caret_at(editor: &mut Editor, nth: usize, offset: usize) {
    let id = editor.document().text_block_ids()[nth];
    editor
        .apply(EditorCommand::SetSelection(SelectionRange::collapsed(
            Position::new(id, offset),
        )))
        .unwrap();
}

fn enter(editor: &mut Editor) {
    editor.apply(EditorCommand::SplitBlock).unwrap();
}

fn text(editor: &Editor) -> String {
    markdown::to_markdown(editor.document())
}

#[test]
fn return_at_the_end_of_an_item_starts_the_next_one() {
    let mut editor = open("- one\n- two");
    caret_at(&mut editor, 0, 3);
    enter(&mut editor);
    editor
        .apply(EditorCommand::InsertText("new".into()))
        .unwrap();

    assert_eq!(text(&editor), "- one\n- new\n- two\n");
}

#[test]
fn return_in_the_middle_of_an_item_splits_it_in_two_items() {
    let mut editor = open("1. hello world");
    caret_at(&mut editor, 0, 5);
    enter(&mut editor);

    assert_eq!(text(&editor), "1. hello\n2.  world\n");
}

#[test]
fn what_is_nested_under_the_item_moves_to_the_new_one() {
    let mut editor = open("- one\n  - child\n- two");
    caret_at(&mut editor, 0, 3);
    enter(&mut editor);

    assert_eq!(text(&editor), "- one\n- \n  - child\n- two\n");
}

#[test]
fn a_new_task_starts_unticked() {
    let mut editor = open("- [x] done");
    caret_at(&mut editor, 0, 4);
    enter(&mut editor);

    assert_eq!(text(&editor), "- [x] done\n- [ ] \n");
}

#[test]
fn return_on_an_empty_item_leaves_the_list() {
    let mut editor = open("- one\n- two");
    caret_at(&mut editor, 1, 3);
    enter(&mut editor);
    enter(&mut editor);
    editor
        .apply(EditorCommand::InsertText("after".into()))
        .unwrap();

    assert_eq!(text(&editor), "- one\n- two\n\nafter\n");
}

#[test]
fn one_undo_takes_back_a_new_item() {
    let mut editor = open("- one");
    caret_at(&mut editor, 0, 3);
    enter(&mut editor);
    editor.apply(EditorCommand::Undo).unwrap();

    assert_eq!(text(&editor), "- one\n");
}
