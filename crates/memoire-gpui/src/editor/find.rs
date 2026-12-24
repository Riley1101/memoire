//! Find and replace in the open writing: the matches, and the edits that
//! replace them. The search pattern comes from `memoire_core::search`, so
//! whole word, case and regular expressions mean what they mean in the
//! project-wide search.

use editor_core::{BlockId, Direction, EditorCommand, Position, SelectionRange};
use regex::Regex;

/// Past this many we stop collecting, so a one-letter query in a novel stays
/// responsive.
pub const MAX_MATCHES: usize = 5000;

/// An image or other inline atom in the engine text.
const ATOM: char = '\u{FFFC}';

/// One match, in engine offsets (chars) inside a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    pub block: BlockId,
    pub start: usize,
    pub end: usize,
}

/// Every match in the blocks, in the order given, which is document order.
/// A match that takes in an atom is skipped: replacing it would delete an
/// image, and the writer asked to replace text.
pub fn find_all<'a>(
    blocks: impl IntoIterator<Item = (BlockId, &'a str)>,
    regex: &Regex,
) -> Vec<Match> {
    let mut matches = Vec::new();
    for (block, text) in blocks {
        // Byte offsets to char offsets, walking forward once per block.
        let (mut byte, mut chars) = (0, 0);
        let mut to_chars = |at: usize| {
            chars += text[byte..at].chars().count();
            byte = at;
            chars
        };
        for found in regex.find_iter(text) {
            if found.is_empty() || found.as_str().contains(ATOM) {
                continue;
            }
            let start = to_chars(found.start());
            let end = to_chars(found.end());
            matches.push(Match { block, start, end });
            if matches.len() >= MAX_MATCHES {
                return matches;
            }
        }
    }
    matches
}

/// The first match at or after `from`, wrapping round to the first. `rank`
/// gives a block's place in the document.
pub fn first_from(
    matches: &[Match],
    rank: impl Fn(BlockId) -> usize,
    from: Position,
) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    let target = rank(from.block);
    let found = matches.iter().position(|m| {
        let at = rank(m.block);
        at > target || (at == target && m.start >= from.offset)
    });
    Some(found.unwrap_or(0))
}

/// What replaces `found` in `text`, its block's engine text. With `expand`,
/// `$1`, `${name}` and `$$` refer to the pattern's groups, as in the
/// project-wide replace.
pub fn replacement_for(
    regex: &Regex,
    text: &str,
    found: &Match,
    replacement: &str,
    expand: bool,
) -> String {
    if !expand {
        return replacement.to_string();
    }
    let start = text
        .char_indices()
        .nth(found.start)
        .map_or(text.len(), |(i, _)| i);
    let mut out = String::new();
    // From where the match starts, keeping what is before it as context for
    // look-arounds and `\b`.
    if let Some(captures) = regex.captures_at(text, start) {
        captures.expand(replacement, &mut out);
    }
    out
}

/// The commands that replace each match with its text, back to front so an
/// earlier match's offsets still hold when its turn comes. Run as one edit,
/// they are one undo step.
pub fn replace_commands(replacements: &[(Match, String)]) -> Vec<EditorCommand> {
    let mut commands = Vec::with_capacity(replacements.len() * 2);
    for (found, text) in replacements.iter().rev() {
        commands.push(EditorCommand::SetSelection(SelectionRange::new(
            Position::new(found.block, found.start),
            Position::new(found.block, found.end),
        )));
        // The engine refuses to insert nothing: an empty replacement deletes.
        commands.push(if text.is_empty() {
            EditorCommand::Delete(Direction::Forward)
        } else {
            EditorCommand::InsertText(text.clone())
        });
    }
    commands
}

#[cfg(test)]
mod tests {
    use super::*;
    use memoire_core::search::{SearchOptions, build_regex};

    fn regex(query: &str, whole_word: bool, regex: bool) -> Regex {
        let options = SearchOptions {
            case_sensitive: false,
            whole_word,
            regex,
        };
        build_regex(query, &options).unwrap()
    }

    fn id(n: u64) -> BlockId {
        BlockId(n)
    }

    #[test]
    fn matches_are_in_chars_and_skip_atoms() {
        let blocks = [(id(1), "Café café"), (id(2), "x \u{FFFC}café")];
        let found = find_all(blocks, &regex("café", false, false));
        assert_eq!(
            found,
            vec![
                Match {
                    block: id(1),
                    start: 0,
                    end: 4
                },
                Match {
                    block: id(1),
                    start: 5,
                    end: 9
                },
                Match {
                    block: id(2),
                    start: 3,
                    end: 7
                },
            ]
        );
        // An atom inside the match: not replaceable text.
        assert!(find_all([(id(1), "a\u{FFFC}b")], &regex("a.b", false, true)).is_empty());
    }

    #[test]
    fn whole_word_knows_accented_letters() {
        let found = find_all([(id(1), "cafés café")], &regex("café", true, false));
        assert_eq!(
            found,
            vec![Match {
                block: id(1),
                start: 6,
                end: 10
            }]
        );
    }

    #[test]
    fn first_from_wraps() {
        let found = vec![
            Match {
                block: id(1),
                start: 2,
                end: 3,
            },
            Match {
                block: id(2),
                start: 0,
                end: 1,
            },
        ];
        let rank = |b: BlockId| if b == id(1) { 0 } else { 1 };
        assert_eq!(first_from(&found, rank, Position::new(id(1), 0)), Some(0));
        assert_eq!(first_from(&found, rank, Position::new(id(1), 3)), Some(1));
        assert_eq!(first_from(&found, rank, Position::new(id(2), 1)), Some(0));
        assert_eq!(first_from(&[], rank, Position::new(id(2), 1)), None);
    }

    #[test]
    fn groups_expand_from_the_match_itself() {
        let re = regex(r"(\w+)@(\w+)", false, true);
        let text = "é a@b c@d";
        let found = find_all([(id(1), text)], &re);
        assert_eq!(
            replacement_for(&re, text, &found[1], "$2 at $1", true),
            "d at c"
        );
        assert_eq!(replacement_for(&re, text, &found[1], "$2", false), "$2");
    }

    #[test]
    fn replacing_goes_back_to_front() {
        let a = Match {
            block: id(1),
            start: 0,
            end: 1,
        };
        let b = Match {
            block: id(1),
            start: 4,
            end: 5,
        };
        let commands = replace_commands(&[(a, "x".into()), (b, String::new())]);
        assert_eq!(commands.len(), 4);
        assert!(matches!(&commands[0], EditorCommand::SetSelection(s) if s.anchor.offset == 4));
        assert_eq!(commands[1], EditorCommand::Delete(Direction::Forward));
        assert_eq!(commands[3], EditorCommand::InsertText("x".into()));
    }
}
