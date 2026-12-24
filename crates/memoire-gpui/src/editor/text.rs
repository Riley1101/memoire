//! What one block looks like as text, and the conversions between the three
//! ways of counting into it.
//!
//! The engine counts `char`s, GPUI's text layout counts UTF-8 bytes, and the
//! platform input method counts UTF-16 units. Every conversion goes through
//! the block's display string, which has exactly one `char` per engine offset
//! (atoms are one character, as in `InlineContent::offset_text`), plus the
//! input method's uncommitted text when a composition is in progress.

use editor_core::{Block, BlockKind, Inline, MarkSet};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// Text the input method is still composing. It lives in the view only: the
/// engine sees the result once it is committed, so a composition never leaves
/// half-typed syllables in the document or its history.
#[derive(Clone, Debug, Default)]
pub struct Composition {
    pub text: String,
    /// Where the input method's own caret sits inside `text`, in chars.
    pub selected: Option<Range<usize>>,
}

/// What a run of a block's text is, for the view to style.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Span {
    pub marks: MarkSet,
    pub link: bool,
    /// The input method's uncommitted text.
    pub composing: bool,
}

/// Text drawn around a block's own, as CSS draws `::before`, `::after` and
/// `text-indent`: shown, never in the document, and the caret can't enter it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Decoration {
    pub before: &'static str,
    pub after: &'static str,
}

/// One block's text as drawn.
pub struct BlockDisplay {
    pub text: String,
    /// Byte ranges into `text`, covering all of it in order.
    pub spans: Vec<(Range<usize>, Span)>,
    /// Where a composition sits, in chars of `text`: it starts at the engine
    /// offset it was typed at, and engine offsets after it shift by its length.
    pub composition: Option<Range<usize>>,
    /// Chars of decoration before the block's own text.
    before: usize,
    /// The block's own length, in engine offsets.
    len: usize,
}

impl BlockDisplay {
    /// The block's text with `composition` spliced in at engine offset `at`,
    /// inside `decoration`. `None` for a block that holds no text.
    pub fn of(
        block: &Block,
        composition: Option<(usize, &Composition)>,
        decoration: Decoration,
    ) -> Option<Self> {
        let pieces = pieces(block, true)?;
        let mut display = BlockDisplay {
            text: String::new(),
            spans: Vec::new(),
            composition: None,
            before: decoration.before.chars().count(),
            len: 0,
        };
        display.push(decoration.before, Span::default());
        let mut splice = composition;
        for (text, span) in pieces {
            let len = text.chars().count();
            match splice {
                Some((at, comp)) if at <= display.len + len => {
                    let (before, after) = text.split_at(char_to_byte(&text, at - display.len));
                    display.push(before, span);
                    display.push_composition(comp);
                    display.push(after, span);
                    splice = None;
                }
                _ => display.push(&text, span),
            }
            display.len += len;
        }
        if let Some((_, comp)) = splice {
            display.push_composition(comp);
        }
        display.push(decoration.after, Span::default());
        Some(display)
    }

    fn push(&mut self, text: &str, span: Span) {
        if text.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(text);
        match self.spans.last_mut() {
            Some((range, last)) if *last == span => range.end = self.text.len(),
            _ => self.spans.push((start..self.text.len(), span)),
        }
    }

    fn push_composition(&mut self, comp: &Composition) {
        let start = self.text.chars().count();
        self.push(
            &comp.text,
            Span {
                composing: true,
                ..Span::default()
            },
        );
        self.composition = Some(start..start + comp.text.chars().count());
    }

    /// Display chars for an engine offset.
    pub fn display_offset(&self, engine: usize) -> usize {
        let display = self.before + engine.min(self.len);
        match &self.composition {
            Some(comp) if display > comp.start => display + comp.len(),
            _ => display,
        }
    }

    /// The engine offset for display chars; inside a composition, its start;
    /// in the decoration, the nearest end of the block's own text.
    pub fn engine_offset(&self, display: usize) -> usize {
        let display = match &self.composition {
            Some(comp) if display >= comp.end => display - comp.len(),
            Some(comp) if display > comp.start => comp.start,
            _ => display,
        };
        display.saturating_sub(self.before).min(self.len)
    }
}

/// A text block's text as the engine counts it: one char per offset.
pub fn engine_text(block: &Block) -> Option<String> {
    Some(
        pieces(block, false)?
            .into_iter()
            .map(|(text, _)| text)
            .collect(),
    )
}

/// What spellcheck passes over in a text block, as char ranges: code,
/// links, and the whole of a code block.
pub fn unchecked(block: &Block) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut at = 0;
    for (text, span) in pieces(block, false).unwrap_or_default() {
        let len = text.chars().count();
        // Names, scene headings and transitions are capitals and proper
        // nouns, not words a dictionary knows.
        if span.link
            || span.marks.contains(MarkSet::CODE)
            || matches!(block.kind, BlockKind::CodeBlock { .. })
            || block
                .kind
                .script_element()
                .is_some_and(editor_core::ScriptElement::is_upper)
        {
            out.push(at..at + len);
        }
        at += len;
    }
    out
}

/// A block's runs. Atoms are one char each, so offsets line up with the
/// engine: U+FFFC in the engine's text, and drawn, an image as a picture
/// glyph (an image amid text can't be drawn in GPUI's shaped text).
fn pieces(block: &Block, drawn: bool) -> Option<Vec<(String, Span)>> {
    let mut pieces = Vec::new();
    match &block.kind {
        BlockKind::Paragraph { content }
        | BlockKind::Heading { content, .. }
        | BlockKind::Script { content, .. } => {
            for piece in content.pieces() {
                pieces.push(match piece {
                    Inline::Text { text, marks, link } => (
                        text.clone(),
                        Span {
                            marks: *marks,
                            link: link.is_some(),
                            composing: false,
                        },
                    ),
                    Inline::HardBreak => ("\n".into(), Span::default()),
                    Inline::Image(_) if drawn => ("\u{1F5BC}".into(), Span::default()),
                    Inline::Image(_) | Inline::Html(_) => ("\u{FFFC}".into(), Span::default()),
                });
            }
        }
        BlockKind::CodeBlock { code, .. } => pieces.push((code.clone(), Span::default())),
        _ => return None,
    }
    Some(pieces)
}

/// Byte index of a char offset; past the end clamps to the end.
pub fn char_to_byte(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map_or(text.len(), |(byte, _)| byte)
}

/// Char offset of a byte index, rounding down to a char boundary.
pub fn byte_to_char(text: &str, byte: usize) -> usize {
    text.char_indices().take_while(|(b, _)| *b < byte).count()
}

pub fn char_to_utf16(text: &str, chars: usize) -> usize {
    text.chars().take(chars).map(char::len_utf16).sum()
}

/// Char offset of a UTF-16 index; inside a surrogate pair rounds down.
pub fn utf16_to_char(text: &str, utf16: usize) -> usize {
    let mut units = 0;
    for (index, ch) in text.chars().enumerate() {
        units += ch.len_utf16();
        if units > utf16 {
            return index;
        }
    }
    text.chars().count()
}

/// The grapheme boundary before `chars`, so an accent or an emoji with a
/// modifier moves and deletes as the one character a writer sees.
pub fn previous_grapheme(text: &str, chars: usize) -> usize {
    let byte = char_to_byte(text, chars);
    text[..byte]
        .grapheme_indices(true)
        .next_back()
        .map_or(0, |(b, _)| byte_to_char(text, b))
}

pub fn next_grapheme(text: &str, chars: usize) -> usize {
    let byte = char_to_byte(text, chars);
    text[byte..]
        .graphemes(true)
        .next()
        .map_or(chars, |g| chars + g.chars().count())
}

/// The start of the word at or before `chars`, skipping whitespace first.
pub fn previous_word(text: &str, chars: usize) -> usize {
    let byte = char_to_byte(text, chars);
    text[..byte]
        .split_word_bound_indices()
        .rev()
        .find(|(_, word)| !word.trim().is_empty())
        .map_or(0, |(b, _)| byte_to_char(text, b))
}

/// The end of the word at or after `chars`, skipping whitespace first.
pub fn next_word(text: &str, chars: usize) -> usize {
    let byte = char_to_byte(text, chars);
    text[byte..]
        .split_word_bound_indices()
        .find(|(_, word)| !word.trim().is_empty())
        .map_or(text.chars().count(), |(b, word)| {
            byte_to_char(text, byte + b + word.len())
        })
}

/// Words as `countWords` counts them (`Intl.Segmenter`'s word-like segments).
pub fn word_count(text: &str) -> usize {
    text.unicode_words().count()
}

/// Words in a writing's Markdown, as near as the editor's count comes
/// without parsing it: pictures and where links go aren't prose.
pub fn markdown_word_count(markdown: &str) -> usize {
    static IMAGE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"!\[[^\]]*\]\([^)]*\)").unwrap());
    static TARGET: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"\]\([^)]*\)").unwrap());
    let text = IMAGE.replace_all(markdown, "");
    word_count(&TARGET.replace_all(&text, "]"))
}

/// The word around `chars`, for a double click.
pub fn word_at(text: &str, chars: usize) -> Range<usize> {
    let byte = char_to_byte(text, chars);
    for (start, word) in text.split_word_bound_indices() {
        if byte < start + word.len() || start + word.len() == text.len() {
            return byte_to_char(text, start)..byte_to_char(text, start + word.len());
        }
    }
    chars..chars
}

#[cfg(test)]
mod markdown_words {
    #[test]
    fn pictures_and_link_targets_are_not_words() {
        let text = "Boats ![The quay](Images/a-1f.png) and [gulls](https://example.org/x).";
        assert_eq!(super::markdown_word_count(text), 3);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use editor_core::{BlockId, InlineContent};

    fn paragraph(pieces: Vec<Inline>) -> Block {
        Block::new(
            BlockId(1),
            BlockKind::Paragraph {
                content: InlineContent::new(pieces),
            },
        )
    }

    #[test]
    fn offsets_convert_through_multibyte_text() {
        let text = "a€😀b";
        assert_eq!(char_to_byte(text, 2), 4);
        assert_eq!(byte_to_char(text, 4), 2);
        assert_eq!(char_to_utf16(text, 3), 4);
        assert_eq!(utf16_to_char(text, 4), 3);
        assert_eq!(char_to_byte(text, 99), text.len());
    }

    #[test]
    fn atoms_are_one_char_and_marks_become_byte_ranges() {
        let block = paragraph(vec![
            Inline::text("é "),
            Inline::marked("bold", MarkSet::BOLD),
            Inline::HardBreak,
            Inline::text("x"),
        ]);
        let display = BlockDisplay::of(&block, None, Decoration::default()).unwrap();
        assert_eq!(display.text, "é bold\nx");
        assert_eq!(display.text.chars().count(), 8);
        assert_eq!(display.spans[1].0, 3..7);
        assert_eq!(display.spans[1].1.marks, MarkSet::BOLD);
    }

    #[test]
    fn a_composition_shifts_later_offsets_only() {
        let block = paragraph(vec![Inline::text("abcd")]);
        let comp = Composition {
            text: "にほ".into(),
            selected: None,
        };
        let display = BlockDisplay::of(&block, Some((2, &comp)), Decoration::default()).unwrap();
        assert_eq!(display.text, "abにほcd");
        assert_eq!(display.composition, Some(2..4));
        assert_eq!(display.display_offset(2), 2);
        assert_eq!(display.display_offset(3), 5);
        assert_eq!(display.engine_offset(5), 3);
        assert_eq!(display.engine_offset(3), 2);
    }

    #[test]
    fn a_composition_at_the_end_or_in_an_empty_block_is_drawn() {
        let comp = Composition {
            text: "가".into(),
            selected: None,
        };
        let empty = paragraph(vec![]);
        assert_eq!(
            BlockDisplay::of(&empty, Some((0, &comp)), Decoration::default())
                .unwrap()
                .text,
            "가"
        );
        let block = paragraph(vec![Inline::text("ab")]);
        assert_eq!(
            BlockDisplay::of(&block, Some((2, &comp)), Decoration::default())
                .unwrap()
                .text,
            "ab가"
        );
    }

    #[test]
    fn decoration_is_drawn_but_never_entered() {
        let block = paragraph(vec![Inline::text("abc")]);
        let quoted = Decoration {
            before: "“",
            after: "”",
        };
        let display = BlockDisplay::of(&block, None, quoted).unwrap();
        assert_eq!(display.text, "“abc”");
        assert_eq!(display.display_offset(0), 1);
        assert_eq!(display.display_offset(3), 4);
        assert_eq!(display.engine_offset(0), 0);
        assert_eq!(display.engine_offset(5), 3);
        let comp = Composition {
            text: "に".into(),
            selected: None,
        };
        let display = BlockDisplay::of(&block, Some((1, &comp)), quoted).unwrap();
        assert_eq!(display.text, "“aにbc”");
        assert_eq!(display.composition, Some(2..3));
        assert_eq!(display.display_offset(2), 4);
        assert_eq!(display.engine_offset(4), 2);
        assert_eq!(display.engine_offset(3), 1);
    }

    #[test]
    fn graphemes_and_words_move_as_a_writer_expects() {
        let text = "e\u{301}x 👍🏽 next word";
        assert_eq!(previous_grapheme(text, 2), 0);
        assert_eq!(next_grapheme(text, 0), 2);
        assert_eq!(next_grapheme(text, 4), 6);
        assert_eq!(next_word("hello world", 5), 11);
        assert_eq!(previous_word("hello world", 6), 0);
        assert_eq!(previous_word("hello world", 11), 6);
        assert_eq!(word_at("hello world", 7), 6..11);
    }
}
