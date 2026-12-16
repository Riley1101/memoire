//! The slash menu's vocabulary: what it offers, how a query picks from it, and
//! the trigger that opens it. `$lib/editor/slash-items.js` in the Svelte app,
//! in the engine's commands; the view draws the list and runs the choice.

use editor_core::{EditorCommand, MarkSet};

pub struct Item {
    pub label: &'static str,
    pub description: &'static str,
    keywords: &'static [&'static str],
    pub command: fn() -> EditorCommand,
}

/// Every item, in the order an empty query shows them. The Svelte list's
/// Link is left out until there is a link editor to ask for the address.
pub const ITEMS: &[Item] = &[
    Item {
        label: "Heading 1",
        description: "Big section heading",
        keywords: &["h1", "heading", "title"],
        command: || EditorCommand::SetHeadingLevel(1),
    },
    Item {
        label: "Heading 2",
        description: "Medium section heading",
        keywords: &["h2", "heading", "subtitle"],
        command: || EditorCommand::SetHeadingLevel(2),
    },
    Item {
        label: "Heading 3",
        description: "Small section heading",
        keywords: &["h3", "heading"],
        command: || EditorCommand::SetHeadingLevel(3),
    },
    Item {
        label: "Bold",
        description: "Toggle bold at cursor",
        keywords: &["bold", "strong"],
        command: || EditorCommand::ToggleMark(MarkSet::BOLD),
    },
    Item {
        label: "Italic",
        description: "Toggle italic at cursor",
        keywords: &["italic", "emphasis", "em"],
        command: || EditorCommand::ToggleMark(MarkSet::ITALIC),
    },
    Item {
        label: "Strikethrough",
        description: "Toggle strikethrough at cursor",
        keywords: &["strikethrough", "strike", "del"],
        command: || EditorCommand::ToggleMark(MarkSet::STRIKE),
    },
    Item {
        label: "Inline Code",
        description: "Toggle inline code at cursor",
        keywords: &["code", "inline"],
        command: || EditorCommand::ToggleMark(MarkSet::CODE),
    },
    Item {
        label: "Bullet List",
        description: "Unordered list",
        keywords: &["bullet", "list", "ul", "unordered"],
        command: || EditorCommand::ToggleList { ordered: false },
    },
    Item {
        label: "Numbered List",
        description: "Ordered list",
        keywords: &["number", "ordered", "list", "ol"],
        command: || EditorCommand::ToggleList { ordered: true },
    },
    Item {
        label: "Quote",
        description: "Blockquote",
        keywords: &["quote", "blockquote", "citation"],
        command: || EditorCommand::WrapInQuote,
    },
    Item {
        label: "Code Block",
        description: "Fenced code block",
        keywords: &["code", "block", "fence", "snippet"],
        command: || EditorCommand::SetCodeBlock { language: None },
    },
    Item {
        label: "Divider",
        description: "Horizontal rule",
        keywords: &["hr", "divider", "rule", "line"],
        command: || EditorCommand::InsertThematicBreak,
    },
];

/// A `/` the caret sits after: the query typed since, and where the `/` is
/// (a char offset), which is where running an item deletes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trigger {
    pub start: usize,
    pub query: String,
}

/// The trigger before char offset `caret` in `text`, if any. The `/` starts
/// the block or follows whitespace, so dates and paths don't open a menu, and
/// a space in the query means the writer is writing prose again.
pub fn trigger(text: &str, caret: usize) -> Option<Trigger> {
    let before: Vec<char> = text.chars().take(caret).collect();
    let slash = before.iter().rposition(|&c| c == '/')?;
    if slash > 0 && !before[slash - 1].is_whitespace() {
        return None;
    }
    let query: String = before[slash + 1..].iter().collect();
    if query.chars().any(char::is_whitespace) {
        return None;
    }
    Some(Trigger {
        start: slash,
        query,
    })
}

/// The items matching `query`, best first; every item for no query.
pub fn filter(query: &str) -> Vec<&'static Item> {
    if query.is_empty() {
        return ITEMS.iter().collect();
    }
    let mut scored: Vec<(u32, usize, &Item)> = ITEMS
        .iter()
        .enumerate()
        .filter_map(|(ix, item)| {
            std::iter::once(item.label)
                .chain(item.keywords.iter().copied())
                .filter_map(|field| fuzzy_score(query, field))
                .max()
                .map(|best| (best, ix, item))
        })
        .collect();
    // Best first; ties keep the list's order.
    scored.sort_by_key(|&(best, ix, _)| (std::cmp::Reverse(best), ix));
    scored.into_iter().map(|(_, _, item)| item).collect()
}

/// `fuzzy.js`: the query's characters in order within the target, scoring a
/// start-of-target hit 3, a run 2 and a scattered hit 1. `None` if they aren't
/// all there.
fn fuzzy_score(query: &str, target: &str) -> Option<u32> {
    let target: Vec<char> = target.to_lowercase().chars().collect();
    let (mut score, mut from, mut run) = (0, 0, 0);
    for c in query.to_lowercase().chars() {
        let at = from + target[from..].iter().position(|&t| t == c)?;
        run = if at == from { run + 1 } else { 0 };
        score += if at == 0 {
            3
        } else if run > 0 {
            2
        } else {
            1
        };
        from = at + 1;
    }
    Some(score)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slash_opens_only_at_a_word_start() {
        assert_eq!(
            trigger("/", 1),
            Some(Trigger {
                start: 0,
                query: "".into()
            })
        );
        assert_eq!(
            trigger("say /quo", 8),
            Some(Trigger {
                start: 4,
                query: "quo".into()
            })
        );
        assert_eq!(trigger("12/05", 5), None);
        assert_eq!(trigger("/quote then", 11), None);
        // Only what is before the caret counts.
        assert_eq!(
            trigger("/hea and more", 4),
            Some(Trigger {
                start: 0,
                query: "hea".into()
            })
        );
        assert_eq!(trigger("no slash", 8), None);
    }

    #[test]
    fn offsets_are_chars_not_bytes() {
        assert_eq!(
            trigger("café /h", 7),
            Some(Trigger {
                start: 5,
                query: "h".into()
            })
        );
    }

    #[test]
    fn queries_rank_like_the_svelte_menu() {
        let labels = |q: &str| filter(q).iter().map(|i| i.label).collect::<Vec<_>>();
        assert_eq!(labels("").len(), ITEMS.len());
        assert_eq!(labels("quo")[0], "Quote");
        assert_eq!(labels("h2")[0], "Heading 2");
        assert_eq!(labels("code")[..2], ["Inline Code", "Code Block"]);
        assert!(labels("zzz").is_empty());
    }
}
