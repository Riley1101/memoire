//! What one block looks like as text, and the conversions between the three
//! ways of counting into it.
//!
//! The engine counts `char`s, GPUI's text layout counts UTF-8 bytes, and the
//! platform input method counts UTF-16 units. Every conversion goes through
//! the block's display string, which has exactly one `char` per engine offset
//! (atoms are one character, as in `InlineContent::offset_text`), plus the
//! input method's uncommitted text when a composition is in progress.

use editor_core::{Block, BlockKind, Inline, MarkSet};
use gpui::{FontStyle, FontWeight, HighlightStyle, StrikethroughStyle, UnderlineStyle, px, rgb};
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

/// One block's text as drawn.
pub struct BlockDisplay {
    pub text: String,
    /// Byte ranges into `text`.
    pub highlights: Vec<(Range<usize>, HighlightStyle)>,
    /// Where a composition sits, in chars of `text`: it starts at the engine
    /// offset it was typed at, and engine offsets after it shift by its length.
    pub composition: Option<Range<usize>>,
}

impl BlockDisplay {
    /// The block's text with `composition` spliced in at engine offset `at`.
    /// `None` for a block that holds no text.
    pub fn of(block: &Block, composition: Option<(usize, &Composition)>) -> Option<Self> {
        let mut pieces: Vec<(String, HighlightStyle)> = Vec::new();
        match &block.kind {
            BlockKind::Paragraph { content } | BlockKind::Heading { content, .. } => {
                for piece in content.pieces() {
                    pieces.push(match piece {
                        Inline::Text { text, marks, link } => {
                            (text.clone(), highlight_for(*marks, link.is_some()))
                        }
                        // One char per atom, so offsets line up with the engine.
                        Inline::HardBreak => ("\n".into(), HighlightStyle::default()),
                        Inline::Image(_) | Inline::Html(_) => {
                            ("\u{FFFC}".into(), HighlightStyle::default())
                        }
                    });
                }
            }
            BlockKind::CodeBlock { code, .. } => pieces.push((code.clone(), Default::default())),
            _ => return None,
        }

        let mut display = BlockDisplay {
            text: String::new(),
            highlights: Vec::new(),
            composition: None,
        };
        let mut chars = 0;
        let mut splice = composition;
        for (text, style) in pieces {
            let len = text.chars().count();
            match splice {
                Some((at, comp)) if at <= chars + len => {
                    let (before, after) = text.split_at(char_to_byte(&text, at - chars));
                    display.push(before, style);
                    display.push_composition(comp);
                    display.push(after, style);
                    splice = None;
                }
                _ => display.push(&text, style),
            }
            chars += len;
        }
        if let Some((_, comp)) = splice {
            display.push_composition(comp);
        }
        Some(display)
    }

    fn push(&mut self, text: &str, style: HighlightStyle) {
        let start = self.text.len();
        self.text.push_str(text);
        if style != HighlightStyle::default() && !text.is_empty() {
            self.highlights.push((start..self.text.len(), style));
        }
    }

    fn push_composition(&mut self, comp: &Composition) {
        let start = self.text.chars().count();
        self.push(
            &comp.text,
            HighlightStyle {
                underline: Some(UnderlineStyle {
                    thickness: px(1.),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        self.composition = Some(start..start + comp.text.chars().count());
    }

    /// Display chars for an engine offset.
    pub fn display_offset(&self, engine: usize) -> usize {
        match &self.composition {
            Some(comp) if engine > comp.start => engine + comp.len(),
            _ => engine,
        }
    }

    /// The engine offset for display chars; inside a composition, its start.
    pub fn engine_offset(&self, display: usize) -> usize {
        match &self.composition {
            Some(comp) if display >= comp.end => display - comp.len(),
            Some(comp) if display > comp.start => comp.start,
            _ => display,
        }
    }
}

fn highlight_for(marks: MarkSet, is_link: bool) -> HighlightStyle {
    let mut style = HighlightStyle::default();
    if marks.contains(MarkSet::BOLD) {
        style.font_weight = Some(FontWeight::BOLD);
    }
    if marks.contains(MarkSet::ITALIC) {
        style.font_style = Some(FontStyle::Italic);
    }
    if marks.contains(MarkSet::CODE) {
        style.background_color = Some(rgb(0xefe9e1).into());
    }
    if marks.contains(MarkSet::STRIKE) {
        style.strikethrough = Some(StrikethroughStyle {
            thickness: px(1.),
            ..Default::default()
        });
    }
    if is_link {
        style.color = Some(rgb(0x7d5129).into());
    }
    style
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

/// The word around `chars`, for a double click.
/// Words as `countWords` counts them (`Intl.Segmenter`'s word-like segments).
pub fn word_count(text: &str) -> usize {
    text.unicode_words().count()
}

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
        let display = BlockDisplay::of(&block, None).unwrap();
        assert_eq!(display.text, "é bold\nx");
        assert_eq!(display.text.chars().count(), 8);
        assert_eq!(display.highlights[0].0, 3..7);
    }

    #[test]
    fn a_composition_shifts_later_offsets_only() {
        let block = paragraph(vec![Inline::text("abcd")]);
        let comp = Composition {
            text: "にほ".into(),
            selected: None,
        };
        let display = BlockDisplay::of(&block, Some((2, &comp))).unwrap();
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
            BlockDisplay::of(&empty, Some((0, &comp))).unwrap().text,
            "가"
        );
        let block = paragraph(vec![Inline::text("ab")]);
        assert_eq!(
            BlockDisplay::of(&block, Some((2, &comp))).unwrap().text,
            "ab가"
        );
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
