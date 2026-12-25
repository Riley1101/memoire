//! Find and replace in the open writing: the matches, and the edits that
//! replace them. The search pattern comes from `memoire_core::search`, so
//! whole word, case and regular expressions mean what they mean in the
//! project-wide search.

use editor_core::{BlockId, Direction, EditorCommand, Position, SelectionRange};
use regex::Regex;

use super::*;

pub const MAX_MATCHES: usize = 5000;

const ATOM: char = '\u{FFFC}';

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    pub block: BlockId,
    pub start: usize,
    pub end: usize,
}

pub fn find_all<'a>(
    blocks: impl IntoIterator<Item = (BlockId, &'a str)>,
    regex: &Regex,
) -> Vec<Match> {
    let mut matches = Vec::new();
    for (block, text) in blocks {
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
    if let Some(captures) = regex.captures_at(text, start) {
        captures.expand(replacement, &mut out);
    }
    out
}

pub fn replace_commands(replacements: &[(Match, String)]) -> Vec<EditorCommand> {
    let mut commands = Vec::with_capacity(replacements.len() * 2);
    for (found, text) in replacements.iter().rev() {
        commands.push(EditorCommand::SetSelection(SelectionRange::new(
            Position::new(found.block, found.start),
            Position::new(found.block, found.end),
        )));
        commands.push(if text.is_empty() {
            EditorCommand::Delete(Direction::Forward)
        } else {
            EditorCommand::InsertText(text.clone())
        });
    }
    commands
}

impl EditorView {
    pub fn search(&mut self, regex: Option<Regex>, expand: bool, cx: &mut Context<Self>) {
        let Some(regex) = regex else {
            self.find = None;
            return cx.notify();
        };
        self.find = Some(Find {
            regex,
            expand,
            matches: Vec::new(),
            current: None,
            revision: None,
        });
        self.refresh_find();
        self.go_to_match(cx);
    }

    pub fn find_count(&self) -> Option<FindCount> {
        self.find.as_ref().map(|find| FindCount {
            total: find.matches.len(),
            current: find.current,
            capped: find.matches.len() >= MAX_MATCHES,
        })
    }

    pub fn find_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.refresh_find();
        let on_match = self.on_current_match();
        let (from, _) = self.editor.selection().ordered(self.editor.document());
        let rank = self.block_rank();
        let Some(find) = &mut self.find else { return };
        let total = find.matches.len();
        if total == 0 {
            return;
        }
        find.current = Some(match (on_match, find.current) {
            (true, Some(at)) if forward => (at + 1) % total,
            (true, Some(at)) => (at + total - 1) % total,
            _ => {
                let next = first_from(&find.matches, rank, from).unwrap_or(0);
                if forward {
                    next
                } else {
                    (next + total - 1) % total
                }
            }
        });
        self.go_to_match(cx);
    }

    pub fn replace_current(&mut self, replacement: &str, cx: &mut Context<Self>) {
        self.refresh_find();
        if !self.on_current_match() {
            return self.find_step(true, cx);
        }
        let Some(find) = &self.find else { return };
        let Some(found) = find.current.map(|at| find.matches[at]) else {
            return;
        };
        let text = self.engine_text(found.block);
        let with = replacement_for(&find.regex, &text, &found, replacement, find.expand);
        self.apply_all(replace_commands(&[(found, with)]), cx);
        self.refresh_find();
        self.go_to_match(cx);
    }

    pub fn replace_all(&mut self, replacement: &str, cx: &mut Context<Self>) -> usize {
        self.refresh_find();
        let Some(find) = &self.find else { return 0 };
        let replacements: Vec<_> = find
            .matches
            .iter()
            .map(|found| {
                let text = self.engine_text(found.block);
                let with = replacement_for(&find.regex, &text, found, replacement, find.expand);
                (*found, with)
            })
            .collect();
        if replacements.is_empty() {
            return 0;
        }
        self.apply_all(replace_commands(&replacements), cx);
        self.refresh_find();
        replacements.len()
    }

    pub fn selected_query(&self) -> Option<String> {
        let selection = self.editor.selection();
        let (start, end) = selection.ordered(self.editor.document());
        if start.block != end.block || start == end {
            return None;
        }
        let text: String = self
            .engine_text(start.block)
            .chars()
            .skip(start.offset)
            .take(end.offset - start.offset)
            .filter(|c| *c != '\u{FFFC}')
            .collect();
        (!text.trim().is_empty()).then_some(text)
    }

    pub(super) fn refresh_find(&mut self) {
        let revision = self.editor.revision();
        let Some(find) = &self.find else { return };
        if find.revision == Some(revision) {
            return;
        }
        let texts: Vec<_> = text_block_refs(self.editor.document())
            .into_iter()
            .map(|block| (block.id, text::engine_text(block).unwrap_or_default()))
            .collect();
        let matches = find_all(
            texts.iter().map(|(id, text)| (*id, text.as_str())),
            &find.regex,
        );
        let (from, _) = self.editor.selection().ordered(self.editor.document());
        let current = first_from(&matches, self.block_rank(), from);
        if let Some(find) = &mut self.find {
            find.matches = matches;
            find.current = current;
            find.revision = Some(revision);
        }
    }

    pub(super) fn on_current_match(&self) -> bool {
        let Some(find) = &self.find else { return false };
        let Some(found) = find.current.map(|at| find.matches[at]) else {
            return false;
        };
        let (start, end) = self.editor.selection().ordered(self.editor.document());
        start == Position::new(found.block, found.start)
            && end == Position::new(found.block, found.end)
    }

    pub(super) fn go_to_match(&mut self, cx: &mut Context<Self>) {
        let found = self
            .find
            .as_ref()
            .and_then(|find| Some(find.matches[find.current?]));
        match found {
            Some(found) => self.select(
                Position::new(found.block, found.start),
                Position::new(found.block, found.end),
                cx,
            ),
            None => cx.notify(),
        }
    }

    pub(super) fn block_rank(&self) -> impl Fn(BlockId) -> usize + use<> {
        let order: HashMap<BlockId, usize> = text_blocks(self.editor.document())
            .into_iter()
            .enumerate()
            .map(|(i, id)| (id, i))
            .collect();
        move |block| order.get(&block).copied().unwrap_or(usize::MAX)
    }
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
