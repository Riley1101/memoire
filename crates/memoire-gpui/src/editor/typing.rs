//! What a keystroke means beyond "insert this character":
//! Markdown shortcuts, smart punctuation and bracket pairing. Pure functions
//! from what's around the caret to engine commands; the editor runs what they
//! return as one edit, so one undo takes the rule back with the keystroke.

use editor_core::{BlockId, Direction, EditorCommand, Position, SelectionRange};

const PAIRS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];

pub struct Context<'a> {
    pub block: BlockId,
    pub start: usize,
    pub end: usize,
    pub text: &'a str,
    pub smart_punctuation: bool,
    pub auto_pair: bool,
    pub screenplay: bool,
    pub plain_item: bool,
}

impl Context<'_> {
    fn before(&self) -> String {
        self.text.chars().take(self.start).collect()
    }
    fn after(&self) -> String {
        self.text.chars().skip(self.start).collect()
    }
}

fn select(block: BlockId, start: usize, end: usize) -> EditorCommand {
    EditorCommand::SetSelection(SelectionRange::new(
        Position::new(block, start),
        Position::new(block, end),
    ))
}

pub fn for_character(character: char, cx: &Context) -> Option<Vec<EditorCommand>> {
    markdown_shortcut(character, cx)
        .or_else(|| smart_punctuation(character, cx))
        .or_else(|| bracket_pair(character, cx))
}

fn markdown_shortcut(character: char, cx: &Context) -> Option<Vec<EditorCommand>> {
    if cx.start != cx.end || cx.screenplay {
        return None;
    }
    let before = cx.before();
    let strip = |n: usize, change: EditorCommand| {
        Some(vec![
            select(cx.block, 0, n),
            EditorCommand::Delete(Direction::Forward),
            change,
        ])
    };
    if character == '`' && before == "``" {
        return strip(2, EditorCommand::SetCodeBlock { language: None });
    }
    if character != ' ' {
        return None;
    }
    if cx.plain_item && matches!(before.as_str(), "[]" | "[ ]" | "[x]" | "[X]") {
        let mut commands = strip(before.chars().count(), EditorCommand::ToggleTask)?;
        if before.eq_ignore_ascii_case("[x]") {
            commands.push(EditorCommand::ToggleTask);
        }
        return Some(commands);
    }
    let n = before.chars().count();
    let change = if (1..=6).contains(&n) && before.chars().all(|c| c == '#') {
        EditorCommand::SetHeadingLevel(n as u8)
    } else if matches!(before.as_str(), "-" | "*" | "+") {
        EditorCommand::ToggleList { ordered: false }
    } else if is_list_number(&before) {
        EditorCommand::ToggleList { ordered: true }
    } else if before == ">" {
        EditorCommand::WrapInQuote
    } else {
        return None;
    };
    strip(n, change)
}

fn is_list_number(text: &str) -> bool {
    let Some(digits) = text.strip_suffix(['.', ')']) else {
        return false;
    };
    (1..=9).contains(&digits.len()) && digits.chars().all(|c| c.is_ascii_digit())
}

fn smart_punctuation(character: char, cx: &Context) -> Option<Vec<EditorCommand>> {
    if !cx.smart_punctuation || cx.start != cx.end {
        return None;
    }
    let before = cx.before();
    let replace = |from: usize, text: &str| {
        Some(vec![
            select(cx.block, from, cx.start),
            EditorCommand::InsertText(text.into()),
        ])
    };
    let mut tail = before.chars().rev();
    let (last, second) = (tail.next(), tail.next());
    if character == '-'
        && !cx.screenplay
        && last == Some('-')
        && second.is_some_and(|c| !c.is_whitespace() && c != '-')
    {
        return replace(cx.start - 1, "—");
    }
    if character == '.' && !cx.screenplay && before.ends_with("..") && !before.ends_with("...") {
        return replace(cx.start - 2, "…");
    }
    if character == '"' || character == '\'' {
        let opening = last.is_none_or(|c| c.is_whitespace() || "([{‘“".contains(c));
        let quote = match (character, opening) {
            ('"', true) => "“",
            ('"', false) => "”",
            (_, true) => "‘",
            (_, false) => "’",
        };
        return replace(cx.start, quote);
    }
    None
}

fn bracket_pair(character: char, cx: &Context) -> Option<Vec<EditorCommand>> {
    if !cx.auto_pair {
        return None;
    }
    let closing = PAIRS.iter().find(|(o, _)| *o == character).map(|(_, c)| *c);
    if cx.start != cx.end {
        let closing = closing?;
        let inner: String = cx
            .text
            .chars()
            .skip(cx.start)
            .take(cx.end - cx.start)
            .collect();
        return Some(vec![
            select(cx.block, cx.start, cx.end),
            EditorCommand::InsertText(format!("{character}{inner}{closing}")),
            select(cx.block, cx.start + 1, cx.end + 1),
        ]);
    }
    let after = cx.after();
    let next = after.chars().next();
    if PAIRS.iter().any(|(_, c)| *c == character) && next == Some(character) {
        return Some(vec![select(cx.block, cx.start + 1, cx.start + 1)]);
    }
    let closing = closing?;
    if !next.is_none_or(|c| c.is_whitespace() || ")]}.,;:!?'\"’”".contains(c)) {
        return None;
    }
    Some(vec![
        select(cx.block, cx.start, cx.start),
        EditorCommand::InsertText(format!("{character}{closing}")),
        select(cx.block, cx.start + 1, cx.start + 1),
    ])
}

pub fn backspace_through_pair(cx: &Context) -> Option<Vec<EditorCommand>> {
    if !cx.auto_pair || cx.start != cx.end || cx.start == 0 {
        return None;
    }
    let opener = cx.text.chars().nth(cx.start - 1)?;
    let next = cx.text.chars().nth(cx.start)?;
    PAIRS.contains(&(opener, next)).then(|| {
        vec![
            select(cx.block, cx.start - 1, cx.start + 1),
            EditorCommand::Delete(Direction::Forward),
        ]
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use editor_core::{Editor, markdown};

    fn type_into(start: &str, typed: &str) -> String {
        let mut editor = Editor::new(markdown::parse("t.md", start));
        let block = editor.document().text_block_ids()[0];
        let len = editor
            .document()
            .block(block)
            .and_then(|b| b.content())
            .map_or(0, editor_core::InlineContent::len);
        editor
            .apply(EditorCommand::SetSelection(SelectionRange::collapsed(
                Position::new(block, len),
            )))
            .unwrap();
        for character in typed.chars() {
            let head = editor.selection().head;
            let text = editor
                .document()
                .block(head.block)
                .and_then(|b| b.content())
                .map(editor_core::InlineContent::offset_text)
                .unwrap_or_default();
            let cx = Context {
                block: head.block,
                start: head.offset,
                end: head.offset,
                text: &text,
                smart_punctuation: true,
                auto_pair: true,
                screenplay: editor_core::fountain::is_screenplay(editor.document()),
                plain_item: editor.document().is_plain_item(head.block),
            };
            let commands = for_character(character, &cx)
                .unwrap_or_else(|| vec![EditorCommand::InsertText(character.into())]);
            editor.apply_all(commands, None).unwrap();
        }
        markdown::to_markdown(editor.document())
    }

    #[test]
    fn markdown_shortcuts_change_the_block() {
        assert_eq!(type_into("", "## Title"), "## Title\n");
        assert_eq!(type_into("", "- item"), "- item\n");
        assert_eq!(type_into("", "1. first"), "1. first\n");
        assert_eq!(type_into("", "> said"), "> said\n");
        assert_eq!(type_into("", "```"), "```\n\n```\n");
        assert_eq!(type_into("a", " - b"), "a - b\n");
        assert_eq!(type_into("", "- [ ] call"), "- [ ] call\n");
        assert_eq!(type_into("", "- [] call"), "- [ ] call\n");
        assert_eq!(type_into("", "- [x] called"), "- [x] called\n");
    }

    #[test]
    fn a_screenplay_keeps_what_is_typed() {
        let script = |typed: &str| {
            let out = type_into("---\nformat: screenplay\n---\n\n", typed);
            out.trim_start_matches("---\nformat: screenplay\n---\n\n")
                .to_owned()
        };
        assert_eq!(script("> CUT TO:"), "!> CUT TO:\n");
        assert_eq!(script("- not a list"), "- not a list\n");
        assert_eq!(script("wait--now..."), "wait--now...\n");
    }

    #[test]
    fn punctuation_is_tidied() {
        assert_eq!(type_into("", "\"Hi,\" she said"), "“Hi,” she said\n");
        assert_eq!(type_into("", "it's"), "it’s\n");
        assert_eq!(type_into("", "wait--now"), "wait—now\n");
        assert_eq!(type_into("", "so..."), "so…\n");
    }

    #[test]
    fn brackets_pair_and_step_over() {
        assert_eq!(type_into("", "(a)"), "(a)\n");
        assert_eq!(type_into("", "say (x"), "say (x)\n");
    }

    #[test]
    fn backspace_removes_an_empty_pair() {
        let cx = Context {
            block: BlockId(1),
            start: 1,
            end: 1,
            text: "()",
            smart_punctuation: true,
            auto_pair: true,
            screenplay: false,
            plain_item: false,
        };
        assert!(backspace_through_pair(&cx).is_some());
        let cx = Context { text: "(a", ..cx };
        assert!(backspace_through_pair(&cx).is_none());
    }
}
