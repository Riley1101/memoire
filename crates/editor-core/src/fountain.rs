//! Fountain in, Fountain out: the plain-text screenplay format.
//!
//! A screenplay is a writing like any other, a Markdown file with front
//! matter, whose front matter says `format: screenplay`. Its body is written
//! in [Fountain](https://fountain.io), the plain-text format Highland, Slugline
//! and Final Draft's importer all read, so the file stays readable on its own
//! and can leave Memoire without an export.
//!
//! ```text
//! INT. MAP ROOM - DAY          scene heading
//!
//! Ada leans over the chart.    action
//!
//! ADA                          character
//! (quietly)                    parenthetical
//! It's moved.                  dialogue
//!
//! > CUT TO:                    transition
//! ```
//!
//! Each element is a [`BlockKind::Script`] block. A speech's lines are one
//! block each, printed without blank lines between them, the way Fountain
//! groups a cue with its speech. Anything Fountain has that the model hasn't
//! (sections, synopses, notes, the boneyard) is kept as the text it is, so it
//! survives a round-trip.
//!
//! What is printed is read back the same: an element whose text wouldn't be
//! recognised as what it is gets Fountain's forcing mark (`!` action, `@`
//! character, `.` scene heading, `>` transition).

use crate::document::Document;
use crate::ids::IdGenerator;
use crate::inline::{Inline, InlineContent, MarkSet};
use crate::node::{Block, BlockKind, ScriptElement};

/// The front matter value that makes a writing a screenplay.
pub const FORMAT: &str = "screenplay";

/// Whether a document is a screenplay, by its front matter.
pub fn is_screenplay(document: &Document) -> bool {
    document
        .metadata
        .frontmatter
        .as_ref()
        .and_then(|f| f.fields.get("format"))
        .is_some_and(|format| is_screenplay_format(format))
}

/// Whether a front matter `format` value names a screenplay.
/// The body a new screenplay starts with: `FADE IN:` and an empty scene
/// heading.
pub const STARTER: &str = "FADE IN:\n\n.\n";

/// Whether nothing has been written yet, so the writer may still choose what
/// it is: one empty paragraph with no `format` of its own, or a screenplay
/// exactly as it starts.
pub fn is_untouched(document: &Document) -> bool {
    let blocks = document.blocks();
    if is_screenplay(document) {
        let start = parse_blocks(STARTER, &mut IdGenerator::default());
        return blocks.len() == start.len()
            && blocks.iter().zip(&start).all(|(a, b)| {
                a.kind.script_element() == b.kind.script_element() && a.own_text() == b.own_text()
            });
    }
    let formatted = document
        .metadata
        .frontmatter
        .as_ref()
        .is_some_and(|front| front.fields.contains_key("format"));
    !formatted
        && matches!(blocks, [block] if matches!(&block.kind,
            BlockKind::Paragraph { content } if content.is_empty()))
}

/// The file of an untouched writing turned into a screenplay or back into
/// prose. Whatever else its front matter says is kept.
pub fn choose_format(text: &str, screenplay: bool) -> String {
    let (front, _) = crate::markdown::split_frontmatter(text);
    let mut fields: Vec<String> = front
        .map(|front| {
            front
                .raw
                .lines()
                .filter(|line| {
                    let line = line.trim_end();
                    !line.is_empty() && line != "---" && !line.starts_with("format:")
                })
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    if screenplay {
        fields.insert(0, format!("format: {FORMAT}"));
    }
    let body = if screenplay { STARTER } else { "" };
    if fields.is_empty() {
        body.to_owned()
    } else {
        format!("---\n{}\n---\n\n{body}", fields.join("\n"))
    }
}

pub fn is_screenplay_format(format: &str) -> bool {
    let format = format.trim();
    format.eq_ignore_ascii_case(FORMAT) || format.eq_ignore_ascii_case("fountain")
}

// --- parsing ----------------------------------------------------------------

/// Parses a Fountain body (no front matter) into script blocks. An empty
/// body is one empty line of action, somewhere for the caret to go.
pub fn parse_blocks(body: &str, ids: &mut IdGenerator) -> Vec<Block> {
    let body = body.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = body.split('\n').collect();
    let mut blocks = Vec::new();
    let mut push = |element: ScriptElement, content: InlineContent| {
        blocks.push(Block::new(
            ids.next_id(),
            BlockKind::Script { element, content },
        ));
    };

    let blank = |at: usize| lines.get(at).is_none_or(|line| line.trim().is_empty());
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at];
        if line.trim().is_empty() {
            at += 1;
            continue;
        }
        let before_blank = at == 0 || blank(at - 1);
        let after_blank = blank(at + 1);
        let trimmed = line.trim();

        // A character cue: a name in capitals, its speech on the next line.
        if before_blank && !after_blank {
            if let Some(name) = character_cue(trimmed) {
                push(ScriptElement::Character, parse_inline(name));
                at += 1;
                let mut speech: Vec<&str> = Vec::new();
                let flush =
                    |speech: &mut Vec<&str>, push: &mut dyn FnMut(ScriptElement, InlineContent)| {
                        if !speech.is_empty() {
                            push(ScriptElement::Dialogue, lines_to_inline(speech));
                            speech.clear();
                        }
                    };
                while at < lines.len() && !lines[at].trim().is_empty() {
                    let text = lines[at].trim();
                    if text.starts_with('(') && text.ends_with(')') {
                        flush(&mut speech, &mut push);
                        push(ScriptElement::Parenthetical, parse_inline(text));
                    } else {
                        speech.push(text);
                    }
                    at += 1;
                }
                flush(&mut speech, &mut push);
                continue;
            }
        }

        // One line that is a heading, a transition or centred text.
        if before_blank {
            if let Some((element, text)) = single_line(trimmed, after_blank) {
                push(element, parse_inline(text));
                at += 1;
                continue;
            }
        }

        // Action: the lines up to the next blank one, breaks kept.
        let mut paragraph = Vec::new();
        while at < lines.len() && !lines[at].trim().is_empty() {
            paragraph.push(lines[at]);
            at += 1;
        }
        if let Some(first) = paragraph.first_mut() {
            if let Some(rest) = first.strip_prefix('!') {
                *first = rest;
            }
        }
        push(ScriptElement::Action, lines_to_inline(&paragraph));
    }

    if blocks.is_empty() {
        blocks.push(Block::new(
            ids.next_id(),
            BlockKind::Script {
                element: ScriptElement::Action,
                content: InlineContent::empty(),
            },
        ));
    }
    blocks
}

/// A line read as a character cue, without its forcing `@`.
fn character_cue(line: &str) -> Option<&str> {
    if let Some(name) = line.strip_prefix('@') {
        return Some(name);
    }
    looks_like_character(line).then_some(line)
}

/// Capitals, at least one letter, nothing lowercase outside an extension
/// like `(cont'd)`, and not a transition.
fn looks_like_character(line: &str) -> bool {
    let name = line.trim_end_matches('^').trim();
    let outside: String = {
        let mut depth = 0usize;
        name.chars()
            .filter(|c| match c {
                '(' => {
                    depth += 1;
                    false
                }
                ')' => {
                    depth = depth.saturating_sub(1);
                    false
                }
                _ => depth == 0,
            })
            .collect()
    };
    outside.chars().any(char::is_alphabetic)
        && !outside.chars().any(char::is_lowercase)
        && !line.starts_with(['!', '.', '>', '#', '=', '~', '['])
        && !looks_like_transition(line)
        && scene_heading(line).is_none()
}

/// A scene heading, without its forcing `.`.
fn scene_heading(line: &str) -> Option<&str> {
    if let Some(rest) = line.strip_prefix('.') {
        // `...` is an ellipsis opening a line of action. A `.` on its own is
        // a heading not yet written.
        return (!rest.starts_with('.')).then_some(rest);
    }
    let upper = line.to_uppercase();
    const STARTS: [&str; 6] = ["INT", "EXT", "EST", "INT./EXT", "INT/EXT", "I/E"];
    STARTS
        .iter()
        .any(|start| {
            upper
                .strip_prefix(start)
                .is_some_and(|rest| rest.starts_with(['.', ' ']))
        })
        .then_some(line)
}

fn looks_like_transition(line: &str) -> bool {
    line.ends_with("TO:") && !line.chars().any(char::is_lowercase)
}

/// The elements Fountain gives a line of its own.
fn single_line(line: &str, after_blank: bool) -> Option<(ScriptElement, &str)> {
    if let Some(inner) = line.strip_prefix('>') {
        return Some(match inner.strip_suffix('<') {
            Some(centred) => (ScriptElement::Centered, centred.trim()),
            None => (ScriptElement::Transition, inner.trim()),
        });
    }
    if !after_blank {
        return None;
    }
    if let Some(heading) = scene_heading(line) {
        return Some((ScriptElement::SceneHeading, heading));
    }
    if looks_like_transition(line) {
        return Some((ScriptElement::Transition, line));
    }
    None
}

/// Lines of one element as inline content, a hard break between each.
fn lines_to_inline(lines: &[&str]) -> InlineContent {
    let mut pieces = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            pieces.push(Inline::HardBreak);
        }
        pieces.extend(parse_inline(line).pieces().iter().cloned());
    }
    InlineContent::new(pieces)
}

/// Fountain's emphasis: `*italic*`, `**bold**`, `***both***`, `\*` for a
/// star. `_underline_` has no mark to be and stays as written.
pub fn parse_inline(text: &str) -> InlineContent {
    let chars: Vec<char> = text.chars().collect();
    let mut pieces = Vec::new();
    let mut run = String::new();
    let mut marks = MarkSet::NONE;
    let mut at = 0;
    let flush = |run: &mut String, marks: MarkSet, pieces: &mut Vec<Inline>| {
        if !run.is_empty() {
            pieces.push(Inline::marked(std::mem::take(run), marks));
        }
    };
    while at < chars.len() {
        let c = chars[at];
        if c == '\\' && at + 1 < chars.len() {
            run.push(chars[at + 1]);
            at += 2;
            continue;
        }
        // `/*` and `*/` fence the boneyard: stars, not emphasis.
        let fence = |at: usize| (at > 0 && chars[at - 1] == '/') || chars.get(at + 1) == Some(&'/');
        if c == '*' && !fence(at) {
            let stars = chars[at..].iter().take_while(|&&c| c == '*').count().min(3);
            let mark = match stars {
                1 => MarkSet::ITALIC,
                2 => MarkSet::BOLD,
                _ => MarkSet::BOLD.with(MarkSet::ITALIC),
            };
            let opening = !marks.contains(mark);
            // Only a pair counts: an opening star needs a closing one ahead.
            let closes = !opening || {
                let ahead: String = chars[at + stars..].iter().collect();
                ahead.contains(&"*".repeat(stars))
            };
            if closes {
                flush(&mut run, marks, &mut pieces);
                marks = if opening {
                    marks.with(mark)
                } else {
                    marks.without(mark)
                };
                at += stars;
                continue;
            }
        }
        run.push(c);
        at += 1;
    }
    flush(&mut run, marks, &mut pieces);
    InlineContent::new(pieces)
}

// --- printing ---------------------------------------------------------------

/// Prints script blocks as a Fountain body. Blocks that aren't script
/// elements (a heading, say) print as the Markdown they are, which Fountain
/// reads as a section or as action.
pub fn blocks_to_fountain(blocks: &[Block]) -> String {
    let mut out = String::new();
    let mut previous: Option<ScriptElement> = None;
    for block in blocks {
        let element = block.kind.script_element();
        // An empty line of action, speech or name has no spelling in
        // Fountain: written out, it would end the speech around it or read
        // back as something else. It's a line not yet written, so it's left
        // out. (An empty heading, transition or parenthetical has a mark of
        // its own and is kept.)
        if let BlockKind::Script {
            element: ScriptElement::Action | ScriptElement::Dialogue | ScriptElement::Character,
            content,
        } = &block.kind
        {
            if content.plain_text().trim().is_empty() {
                continue;
            }
        }
        let in_speech = matches!(
            element,
            Some(ScriptElement::Parenthetical | ScriptElement::Dialogue)
        ) && matches!(
            previous,
            Some(ScriptElement::Character | ScriptElement::Parenthetical | ScriptElement::Dialogue)
        );
        if !out.is_empty() {
            out.push_str(if in_speech { "\n" } else { "\n\n" });
        }
        match &block.kind {
            BlockKind::Script { element, content } => {
                out.push_str(&element_line(*element, content, in_speech));
            }
            _ => out.push_str(
                crate::markdown::blocks_to_markdown(std::slice::from_ref(block), 0).trim_end(),
            ),
        }
        previous = element;
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// One element as Fountain, forced where it wouldn't read back as itself.
fn element_line(element: ScriptElement, content: &InlineContent, in_speech: bool) -> String {
    let text = inline_to_fountain(content);
    let first = text.lines().next().unwrap_or("").trim();
    match element {
        ScriptElement::SceneHeading => {
            if scene_heading(first) == Some(first) && !first.starts_with('.') {
                text
            } else {
                format!(".{text}")
            }
        }
        ScriptElement::Character => {
            if looks_like_character(first) {
                text
            } else {
                format!("@{text}")
            }
        }
        ScriptElement::Transition => {
            if looks_like_transition(first) {
                text
            } else {
                format!("> {text}")
            }
        }
        ScriptElement::Centered => format!("> {text} <"),
        ScriptElement::Parenthetical => {
            let inner = text.trim();
            let inner = inner.strip_prefix('(').unwrap_or(inner);
            let inner = inner.strip_suffix(')').unwrap_or(inner);
            format!("({inner})")
        }
        ScriptElement::Dialogue => {
            // A speech with no cue above it is action as far as Fountain can
            // tell; and an empty line inside a speech would end it.
            if in_speech {
                text.lines()
                    .map(|line| if line.trim().is_empty() { "  " } else { line })
                    .collect::<Vec<_>>()
                    .join("\n")
            } else {
                force_action(text)
            }
        }
        ScriptElement::Action => force_action(text),
    }
}

/// Action, with `!` in front when its first line would read as something
/// else on its own: a heading, a transition, a cue, a forcing mark.
fn force_action(text: String) -> String {
    let first = text.lines().next().unwrap_or("").trim();
    let ambiguous = scene_heading(first).is_some()
        || looks_like_transition(first)
        || first.starts_with(['@', '>', '!'])
        || (looks_like_character(first) && text.lines().count() > 1);
    if ambiguous {
        format!("!{text}")
    } else {
        text
    }
}

/// Inline content as Fountain: stars for emphasis, a newline for a break.
pub fn inline_to_fountain(content: &InlineContent) -> String {
    let mut out = String::new();
    let mut open = MarkSet::NONE;
    let close = |out: &mut String, open: &mut MarkSet, keep: MarkSet| {
        if open.contains(MarkSet::ITALIC) && !keep.contains(MarkSet::ITALIC) {
            out.push('*');
            *open = open.without(MarkSet::ITALIC);
        }
        if open.contains(MarkSet::BOLD) && !keep.contains(MarkSet::BOLD) {
            out.push_str("**");
            *open = open.without(MarkSet::BOLD);
        }
    };
    for piece in content.pieces() {
        match piece {
            Inline::Text { text, marks, .. } => {
                let want = marks.without(MarkSet::CODE).without(MarkSet::STRIKE);
                close(&mut out, &mut open, want);
                if want.contains(MarkSet::BOLD) && !open.contains(MarkSet::BOLD) {
                    out.push_str("**");
                    open = open.with(MarkSet::BOLD);
                }
                if want.contains(MarkSet::ITALIC) && !open.contains(MarkSet::ITALIC) {
                    out.push('*');
                    open = open.with(MarkSet::ITALIC);
                }
                out.push_str(&escape(text));
            }
            Inline::HardBreak => {
                close(&mut out, &mut open, MarkSet::NONE);
                out.push('\n');
            }
            Inline::Image(image) => out.push_str(&image.alt),
            Inline::Html(html) => out.push_str(html),
        }
    }
    close(&mut out, &mut open, MarkSet::NONE);
    out
}

/// Lines on a script page between its margins: 11 inches less two of
/// margin, at six lines to the inch, less the page number's.
pub const LINES_PER_PAGE: usize = 54;

/// How many pages the blocks fill, set as a script page sets them: each
/// element wrapped at its own width (sixty characters for action, thirty-five
/// for a speech), with the blank lines that go between them. An estimate —
/// it doesn't keep a speech from breaking across pages — but the one a
/// screenwriter means by "page count", about a minute of screen time each.
pub fn page_estimate(blocks: &[Block]) -> f32 {
    let mut lines = 0usize;
    let mut previous_bottom = 0usize;
    for (index, block) in blocks.iter().enumerate() {
        let (element, text) = match &block.kind {
            BlockKind::Script { element, content } => (*element, content.plain_text()),
            _ => (ScriptElement::Action, block.own_text()),
        };
        let (width, top, bottom) = match element {
            ScriptElement::SceneHeading => (60, 2, 1),
            ScriptElement::Action | ScriptElement::Transition | ScriptElement::Centered => {
                (60, 1, 1)
            }
            ScriptElement::Character => (38, 1, 0),
            ScriptElement::Parenthetical => (19, 0, 0),
            ScriptElement::Dialogue => (35, 0, 0),
        };
        if index > 0 {
            lines += top.max(previous_bottom);
        }
        previous_bottom = bottom;
        lines += text
            .split('\n')
            .map(|line| wrapped_lines(line, width))
            .sum::<usize>();
    }
    lines as f32 / LINES_PER_PAGE as f32
}

/// Lines `text` takes wrapped at `width` characters, breaking between words.
fn wrapped_lines(text: &str, width: usize) -> usize {
    let mut lines = 1;
    let mut used = 0;
    for word in text.split_whitespace() {
        let length = word.chars().count();
        if used == 0 {
            used = length;
        } else if used + 1 + length <= width {
            used += 1 + length;
        } else {
            lines += 1;
            used = length;
        }
        while used > width {
            lines += 1;
            used -= width;
        }
    }
    lines
}

/// Text with its stars escaped, so they read back as stars, except where
/// they fence the boneyard (`/*`, `*/`), which reads them as stars anyway.
fn escape(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (at, &c) in chars.iter().enumerate() {
        let fence = (at > 0 && chars[at - 1] == '/') || chars.get(at + 1) == Some(&'/');
        match c {
            '\\' => out.push_str("\\\\"),
            '*' if !fence => out.push_str("\\*"),
            _ => out.push(c),
        }
    }
    out
}

/// Guesses the element a line of text is, from the text alone: what Return
/// makes of an action line typed as `INT. KITCHEN - DAY` or `ADA`.
/// A line typed with a Fountain mark that forces its element: the element
/// and the char range of the line without the mark. `None` for a plain line.
pub fn forced(text: &str) -> Option<(ScriptElement, usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let lead = chars.iter().take_while(|c| c.is_whitespace()).count();
    let trail = chars.iter().rev().take_while(|c| c.is_whitespace()).count();
    if lead + trail >= chars.len() {
        return None;
    }
    let (start, end) = (lead, chars.len() - trail);
    let line = &chars[start..end];
    let skip_space = |mut i: usize, stop: usize| {
        while i < stop && chars[i].is_whitespace() {
            i += 1;
        }
        i
    };
    let back_space = |mut i: usize, stop: usize| {
        while i > stop && chars[i - 1].is_whitespace() {
            i -= 1;
        }
        i
    };
    match line[0] {
        '>' if line.len() > 2 && line[line.len() - 1] == '<' => {
            let from = skip_space(start + 1, end - 1);
            let to = back_space(end - 1, from);
            (from < to).then_some((ScriptElement::Centered, from, to))
        }
        '>' if line.len() > 1 => Some((ScriptElement::Transition, skip_space(start + 1, end), end)),
        '.' if line.len() > 1 && line[1] != '.' => {
            Some((ScriptElement::SceneHeading, start + 1, end))
        }
        '@' if line.len() > 1 => Some((ScriptElement::Character, start + 1, end)),
        '!' if line.len() > 1 => Some((ScriptElement::Action, start + 1, end)),
        _ => None,
    }
}

pub fn recognise(text: &str) -> Option<ScriptElement> {
    let line = text.trim();
    if line.is_empty() {
        return None;
    }
    if scene_heading(line).is_some() {
        return Some(ScriptElement::SceneHeading);
    }
    if looks_like_transition(line) {
        return Some(ScriptElement::Transition);
    }
    if line.starts_with('(') && line.ends_with(')') {
        return Some(ScriptElement::Parenthetical);
    }
    // A short line in capitals is a name; a long one is shouted action, and
    // one ending in a colon (`FADE IN:`) or a full stop or bang (`BOOM!`) is
    // direction or a sound, not a name.
    if looks_like_character(line)
        && line.chars().count() <= 38
        && !line.ends_with([':', '.', '!', '?'])
    {
        return Some(ScriptElement::Character);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn elements(body: &str) -> Vec<(ScriptElement, String)> {
        parse_blocks(body, &mut IdGenerator::default())
            .into_iter()
            .map(|b| match b.kind {
                BlockKind::Script { element, content } => (element, content.plain_text()),
                other => panic!("not a script block: {other:?}"),
            })
            .collect()
    }

    const SCENE: &str = "\
FADE IN:

EXT. THE DROWNED MILE - DAWN

Grey water pulls back.
Gulls work the sand.

ADA
Eleven.

TOMAS (O.S.)
(dry)
There were twelve on Tuesday.
And on Monday.

> CUT TO:

> THE END <
";

    #[test]
    fn reads_every_element() {
        use ScriptElement::*;
        let got = elements(SCENE);
        let kinds: Vec<_> = got.iter().map(|(e, _)| *e).collect();
        assert_eq!(
            kinds,
            vec![
                Action,
                SceneHeading,
                Action,
                Character,
                Dialogue,
                Character,
                Parenthetical,
                Dialogue,
                Transition,
                Centered
            ]
        );
        assert_eq!(got[2].1, "Grey water pulls back.\nGulls work the sand.");
        assert_eq!(got[8].1, "CUT TO:");
        assert_eq!(got[9].1, "THE END");
    }

    #[test]
    fn round_trips() {
        let blocks = parse_blocks(SCENE, &mut IdGenerator::default());
        let printed = blocks_to_fountain(&blocks);
        assert_eq!(elements(&printed), elements(SCENE));
    }

    #[test]
    fn forces_what_would_read_as_something_else() {
        let mut ids = IdGenerator::default();
        let mut block = |element, text: &str| {
            Block::new(
                ids.next_id(),
                BlockKind::Script {
                    element,
                    content: InlineContent::from_text(text),
                },
            )
        };
        let blocks = vec![
            block(ScriptElement::SceneHeading, "the map room"),
            block(ScriptElement::Action, "INT. is how it starts"),
            block(ScriptElement::Character, "Ada"),
            block(ScriptElement::Dialogue, "Hello."),
            block(ScriptElement::Transition, "Smash cut"),
        ];
        let printed = blocks_to_fountain(&blocks);
        assert_eq!(
            printed,
            ".the map room\n\n!INT. is how it starts\n\n@Ada\nHello.\n\n> Smash cut\n"
        );
        let back = elements(&printed);
        assert_eq!(
            back[0],
            (ScriptElement::SceneHeading, "the map room".into())
        );
        assert_eq!(
            back[1],
            (ScriptElement::Action, "INT. is how it starts".into())
        );
        assert_eq!(back[2], (ScriptElement::Character, "Ada".into()));
        assert_eq!(back[4], (ScriptElement::Transition, "Smash cut".into()));
    }

    #[test]
    fn empty_lines_are_left_out_rather_than_misread() {
        let mut ids = IdGenerator::default();
        let mut block = |element, text: &str| {
            Block::new(
                ids.next_id(),
                BlockKind::Script {
                    element,
                    content: InlineContent::from_text(text),
                },
            )
        };
        let blocks = vec![
            block(ScriptElement::Character, "ADA"),
            block(ScriptElement::Dialogue, ""),
            block(ScriptElement::Dialogue, "Hello."),
            block(ScriptElement::Character, ""),
            block(ScriptElement::Action, ""),
            block(ScriptElement::SceneHeading, ""),
        ];
        assert_eq!(blocks_to_fountain(&blocks), "ADA\nHello.\n\n.\n");
    }

    #[test]
    fn emphasis() {
        let content = parse_inline("a *soft* and **loud** \\*star\\*");
        assert_eq!(content.plain_text(), "a soft and loud *star*");
        assert_eq!(
            inline_to_fountain(&content),
            "a *soft* and **loud** \\*star\\*"
        );
        // A lone star is just a star.
        assert_eq!(parse_inline("5 * 3").plain_text(), "5 * 3");
    }

    #[test]
    fn keeps_what_it_does_not_model() {
        let body = "# Act One\n\n= Ada finds the bank moved.\n\n[[too neat?]]\n\n/* cut: the *storm* scene */\n";
        let got = elements(body);
        assert!(got.iter().all(|(e, _)| *e == ScriptElement::Action));
        let printed = blocks_to_fountain(&parse_blocks(body, &mut IdGenerator::default()));
        assert_eq!(printed, body);
    }

    #[test]
    fn a_page_is_about_fifty_four_lines() {
        let mut ids = IdGenerator::default();
        let blocks: Vec<Block> = (0..27)
            .map(|_| {
                Block::new(
                    ids.next_id(),
                    BlockKind::Script {
                        element: ScriptElement::Action,
                        content: InlineContent::from_text("She waits."),
                    },
                )
            })
            .collect();
        // 27 lines of action with 26 blank lines between them.
        let pages = page_estimate(&blocks);
        assert!((pages - 53. / 54.).abs() < 1e-4, "{pages}");
        assert_eq!(wrapped_lines(&"word ".repeat(30), 60), 3);
    }

    #[test]
    fn takes_typed_marks_off() {
        assert_eq!(forced("> CUT TO:"), Some((ScriptElement::Transition, 2, 9)));
        assert_eq!(forced(">THE END<"), Some((ScriptElement::Centered, 1, 8)));
        assert_eq!(forced("> THE END <"), Some((ScriptElement::Centered, 2, 9)));
        assert_eq!(
            forced(".FLASHBACK"),
            Some((ScriptElement::SceneHeading, 1, 10))
        );
        assert_eq!(forced("@McKENNA"), Some((ScriptElement::Character, 1, 8)));
        assert_eq!(forced("!BOOM"), Some((ScriptElement::Action, 1, 5)));
        assert_eq!(forced("...and then"), None);
        assert_eq!(forced(">"), None);
        assert_eq!(forced("She waits."), None);
    }

    #[test]
    fn recognises_typed_lines() {
        assert_eq!(
            recognise("int. kitchen - day"),
            Some(ScriptElement::SceneHeading)
        );
        assert_eq!(recognise("ADA (V.O.)"), Some(ScriptElement::Character));
        assert_eq!(recognise("CUT TO:"), Some(ScriptElement::Transition));
        assert_eq!(recognise("(beat)"), Some(ScriptElement::Parenthetical));
        assert_eq!(recognise("She waits."), None);
        assert_eq!(recognise("FADE IN:"), None);
        assert_eq!(recognise("BOOM!"), None);
    }
}
