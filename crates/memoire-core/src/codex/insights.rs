//! What the codex might be missing, read off the writing: names used often
//! that no entry has, near misses of an entry's name (likely typos), and who
//! drops out of the story or goes missing for a stretch.
//!
//! All of it is a guess, offered to the writer to keep or ignore; nothing
//! here changes a file.

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use super::{split_front_matter, Entity, EntityKind, MatchMode, Matcher};

/// Capitalised for reasons other than being a name: they don't start one.
const NOT_NAMES: &[&str] = &[
    "A",
    "About",
    "After",
    "Again",
    "All",
    "Also",
    "An",
    "And",
    "Any",
    "As",
    "At",
    "Be",
    "Because",
    "Before",
    "But",
    "By",
    "Can",
    "Could",
    "Did",
    "Do",
    "Don't",
    "Each",
    "Even",
    "Every",
    "For",
    "From",
    "Had",
    "Has",
    "Have",
    "He",
    "Her",
    "Here",
    "Hers",
    "Him",
    "His",
    "How",
    "I",
    "I'd",
    "I'll",
    "I'm",
    "I've",
    "If",
    "In",
    "Into",
    "Is",
    "It",
    "It's",
    "Its",
    "Just",
    "Let",
    "Like",
    "Maybe",
    "Me",
    "Mine",
    "My",
    "No",
    "Nor",
    "Not",
    "Now",
    "Of",
    "Oh",
    "On",
    "Once",
    "One",
    "Only",
    "Or",
    "Our",
    "Perhaps",
    "Please",
    "She",
    "So",
    "Some",
    "Still",
    "Such",
    "That",
    "The",
    "Their",
    "Them",
    "Then",
    "There",
    "These",
    "They",
    "This",
    "Those",
    "Though",
    "Through",
    "To",
    "Too",
    "Under",
    "Until",
    "Up",
    "Us",
    "Very",
    "Was",
    "We",
    "Well",
    "Were",
    "What",
    "When",
    "Where",
    "Which",
    "While",
    "Who",
    "Whom",
    "Why",
    "Will",
    "With",
    "Without",
    "Would",
    "Yes",
    "Yet",
    "You",
    "Your",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
    "God",
    "Chapter",
    "Part",
    "Mr",
    "Mrs",
    "Ms",
    "Dr",
    "Sir",
];

fn is_not_name(word: &str) -> bool {
    let word = word.replace('’', "'");
    NOT_NAMES.contains(&word.as_str())
}

fn ends_sentence(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | '…' | ':' | ';' | '\n')
}

fn opens_quote(c: char) -> bool {
    matches!(c, '"' | '“' | '‘' | '(' | '[' | '—' | '–')
}

/// A word in a paragraph: its byte range, and whether a sentence (or a
/// quotation) starts with it.
struct Word<'a> {
    text: &'a str,
    start: usize,
    end: usize,
    starts_sentence: bool,
    /// Only one space separates it from the word before.
    joined: bool,
}

/// The words of `paragraph`: letters, with apostrophes and hyphens inside
/// them, a trailing possessive dropped.
fn words(paragraph: &str) -> Vec<Word<'_>> {
    let mut out = Vec::new();
    let mut starts_sentence = true;
    let mut gap = String::new();
    let mut chars = paragraph.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if !c.is_alphabetic() {
            if ends_sentence(c) {
                starts_sentence = true;
            } else if opens_quote(c) {
                // A quotation starts its own sentence, capitalised.
                starts_sentence = true;
            }
            gap.push(c);
            continue;
        }
        let start = i;
        let mut end = i + c.len_utf8();
        while let Some(&(j, d)) = chars.peek() {
            let inner = matches!(d, '\'' | '’' | '-')
                && paragraph[j + d.len_utf8()..]
                    .chars()
                    .next()
                    .is_some_and(char::is_alphabetic);
            if d.is_alphabetic() || inner {
                end = j + d.len_utf8();
                chars.next();
            } else {
                break;
            }
        }
        let mut text = &paragraph[start..end];
        for possessive in ["'s", "’s"] {
            if let Some(stem) = text.strip_suffix(possessive) {
                text = stem;
            }
        }
        out.push(Word {
            text,
            start,
            end: start + text.len(),
            starts_sentence,
            joined: gap == " ",
        });
        starts_sentence = false;
        gap.clear();
    }
    out
}

/// A first capital and some lower case: "Brennan", not "I" or "OK".
fn is_capitalised(word: &str) -> bool {
    let mut chars = word.chars();
    chars.next().is_some_and(char::is_uppercase) && chars.any(char::is_lowercase)
}

/// The paragraphs of a writing's body worth reading for names: headings
/// capitalise every word, so they're left out.
fn paragraphs(content: &str) -> impl Iterator<Item = &str> {
    let (_, body) = split_front_matter(content);
    body.split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty() && !p.starts_with('#'))
}

/// A name the writing uses that no entry has.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NameCandidate {
    pub name: String,
    /// How often it's used, in all.
    pub count: usize,
    /// In how many writings.
    pub writings: usize,
    /// What it most likely names, read off the words around it: "in
    /// Varrow" is a place, "Brennan said" a person. A character when
    /// nothing says otherwise.
    pub kind: EntityKind,
}

/// Before a name, a place: "in Varrow", "across the Reach". "At", "to" and
/// "from" are left out, as people are looked at, talked to and heard from.
const PLACE_BEFORE: &[&str] = &[
    "in", "into", "inside", "outside", "near", "across", "through", "toward", "towards", "beyond",
    "within", "reached", "visited",
];

/// After a name, a person: "Brennan said".
const PERSON_AFTER: &[&str] = &[
    "said",
    "says",
    "asked",
    "asks",
    "replied",
    "answered",
    "whispered",
    "shouted",
    "murmured",
    "smiled",
    "grinned",
    "laughed",
    "nodded",
    "shrugged",
    "sighed",
    "frowned",
    "looked",
    "turned",
    "thought",
    "knew",
    "felt",
    "wanted",
    "himself",
    "herself",
    "themself",
];

/// Starting a name, a person: "Captain Dace", "Lady Vell".
const TITLES: &[&str] = &[
    "mr",
    "mrs",
    "ms",
    "miss",
    "dr",
    "doctor",
    "lady",
    "lord",
    "sir",
    "dame",
    "captain",
    "commander",
    "general",
    "king",
    "queen",
    "prince",
    "princess",
    "father",
    "mother",
    "brother",
    "sister",
    "aunt",
    "uncle",
    "master",
    "mistress",
];

/// Ending a name, a place: "Varrow Bay", "the Salt Road".
const PLACE_NOUNS: &[&str] = &[
    "city",
    "town",
    "village",
    "river",
    "sea",
    "lake",
    "mountain",
    "mountains",
    "forest",
    "wood",
    "woods",
    "street",
    "road",
    "lane",
    "castle",
    "keep",
    "tower",
    "hall",
    "bay",
    "island",
    "isle",
    "valley",
    "hills",
    "bridge",
    "gate",
    "harbour",
    "harbor",
    "port",
    "kingdom",
    "empire",
    "marsh",
    "coast",
    "falls",
    "pass",
    "square",
    "market",
    "temple",
    "abbey",
    "inn",
    "tavern",
];

/// Ending a name, a group: "the Tide Guild".
const GROUP_NOUNS: &[&str] = &[
    "guild",
    "order",
    "council",
    "clan",
    "company",
    "brotherhood",
    "sisterhood",
    "church",
    "army",
    "legion",
    "court",
    "society",
    "league",
    "circle",
    "house",
    "watch",
    "guard",
    "crew",
    "band",
    "syndicate",
    "cult",
    "faith",
];

fn one_of(word: &str, list: &[&str]) -> bool {
    list.contains(&word.to_lowercase().as_str())
}

/// The kind the words around one use of a name point to, if any: `run` is
/// the name's words, `before` the word just ahead of it (past an article),
/// `after` the word just after, each only if a single space away.
fn kind_cue(
    paragraph: &str,
    run: &[Word],
    before: Option<&Word>,
    after: Option<&Word>,
) -> Option<EntityKind> {
    let (first, last) = (run.first()?, run.last()?);
    if one_of(last.text, GROUP_NOUNS) && run.len() > 1 {
        return Some(EntityKind::Faction);
    }
    if one_of(last.text, PLACE_NOUNS) && run.len() > 1 {
        return Some(EntityKind::Location);
    }
    if one_of(first.text, TITLES) && run.len() > 1 {
        return Some(EntityKind::Character);
    }
    if after.is_some_and(|w| one_of(w.text, PERSON_AFTER)) {
        return Some(EntityKind::Character);
    }
    // "in Brennan's hand" is about Brennan, not a place.
    let possessive = ["'s", "’s"]
        .iter()
        .any(|s| paragraph[last.end..].starts_with(s));
    if !possessive && before.is_some_and(|w| one_of(w.text, PLACE_BEFORE)) {
        return Some(EntityKind::Location);
    }
    None
}

/// The kind most uses point to; a character when none do.
fn likeliest(votes: &[usize; 4]) -> EntityKind {
    const KINDS: [EntityKind; 4] = [
        EntityKind::Character,
        EntityKind::Location,
        EntityKind::Faction,
        EntityKind::Item,
    ];
    let mut best = 0;
    for k in 1..KINDS.len() {
        if votes[k] > votes[best] {
            best = k;
        }
    }
    KINDS[best]
}

fn vote_slot(kind: EntityKind) -> usize {
    match kind {
        EntityKind::Character => 0,
        EntityKind::Location => 1,
        EntityKind::Faction => 2,
        EntityKind::Item => 3,
    }
}

/// Names used at least `min_count` times in `writings` that none of
/// `entities` has as a name or alias, most used first. A name is a run of
/// capitalised words seen at least once inside a sentence, so a word that is
/// only capitalised because it starts one ("Tonight, …") isn't taken for one.
pub fn unknown_names(
    entities: &[Entity],
    writings: &[(String, String)],
    min_count: usize,
) -> Vec<NameCandidate> {
    // Every entry counts here, even one never found automatically.
    let probes: Vec<Entity> = entities
        .iter()
        .cloned()
        .map(|mut e| {
            if e.match_mode == MatchMode::Off {
                e.match_mode = MatchMode::CaseSensitive;
            }
            e
        })
        .collect();
    let matcher = Matcher::new(&probes);

    #[derive(Default)]
    struct Seen {
        count: usize,
        inside: bool,
        writings: HashSet<usize>,
        votes: [usize; 4],
    }
    let mut seen: HashMap<String, Seen> = HashMap::new();
    let mut lower: HashMap<String, usize> = HashMap::new();

    for (w, (_, content)) in writings.iter().enumerate() {
        for paragraph in paragraphs(content) {
            let named: Vec<(usize, usize)> = matcher
                .find(paragraph)
                .into_iter()
                .map(|h| (h.start, h.end))
                .collect();
            let known = |start: usize, end: usize| named.iter().any(|&(s, e)| s < end && start < e);
            let words = words(paragraph);
            let mut i = 0;
            while i < words.len() {
                let word = &words[i];
                if !is_capitalised(word.text) {
                    if word.text.chars().next().is_some_and(char::is_lowercase) {
                        *lower.entry(word.text.to_lowercase()).or_default() += 1;
                    }
                    i += 1;
                    continue;
                }
                // A run of capitalised words, one space apart.
                let mut j = i + 1;
                while j < words.len() && words[j].joined && is_capitalised(words[j].text) {
                    j += 1;
                }
                let mut run = &words[i..j];
                let after = words.get(j).filter(|w| w.joined);
                i = j;
                // "Oh Brennan", "The Tide Guild": a leading common word isn't the name.
                while let Some((first, rest)) = run.split_first() {
                    if is_not_name(first.text) {
                        run = rest;
                    } else {
                        break;
                    }
                }
                let (Some(first), Some(last)) = (run.first(), run.last()) else {
                    continue;
                };
                if known(first.start, last.end) {
                    continue;
                }
                let name = &paragraph[first.start..last.end];
                if name.chars().count() < 2 {
                    continue;
                }
                // The word ahead, past "the" or "a": "into the Reach".
                let mut at = j - run.len();
                let mut before = None;
                while at > 0 && words[at].joined {
                    let word = &words[at - 1];
                    if one_of(word.text, &["the", "a", "an"]) {
                        at -= 1;
                        continue;
                    }
                    before = Some(word);
                    break;
                }
                let cue = kind_cue(paragraph, run, before, after);
                let entry = seen.entry(name.to_string()).or_default();
                if let Some(kind) = cue {
                    entry.votes[vote_slot(kind)] += 1;
                }
                entry.count += 1;
                entry.inside |= !first.starts_sentence;
                entry.writings.insert(w);
            }
        }
    }

    let mut found: Vec<NameCandidate> = seen
        .into_iter()
        .filter(|(name, s)| {
            s.inside
                && s.count >= min_count
                // A single word written in lower case as often is a common word.
                && (name.contains(' ')
                    || lower.get(&name.to_lowercase()).copied().unwrap_or(0) * 2 < s.count)
        })
        .map(|(name, s)| NameCandidate {
            name,
            count: s.count,
            writings: s.writings.len(),
            kind: likeliest(&s.votes),
        })
        .collect();
    // A run that only ever appears inside a longer one ("Tide" in "Tide
    // Guild") is the longer name.
    let names: Vec<(String, usize)> = found.iter().map(|c| (c.name.clone(), c.count)).collect();
    found.retain(|c| {
        !names.iter().any(|(other, n)| {
            other != &c.name && *n >= c.count && other.split(' ').any(|part| part == c.name)
        })
    });
    found.sort_by(|a, b| b.count.cmp(&a.count).then(a.name.cmp(&b.name)));
    found
}

/// A word close to one of an entry's names, used rarely: probably a typo.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NearMiss {
    pub word: String,
    /// The entry's name (or alias) word it's close to.
    pub meant: String,
    pub count: usize,
    /// The writings it's in, in the order given.
    pub writings: Vec<String>,
}

/// Edits (insert, delete, change, swap two neighbours) between `a` and `b`.
fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[a.len()][b.len()]
}

/// Capitalised words one edit from a word of the entry at `path`'s name or
/// aliases, used far less than it: "Arya" for "Aria". Words that are another
/// entry's, or that the writing also uses in lower case, are left alone.
pub fn near_misses(
    entities: &[Entity],
    path: &str,
    writings: &[(String, String)],
) -> Vec<NearMiss> {
    let Some(target) = entities.iter().find(|e| e.path == path) else {
        return Vec::new();
    };
    let own: Vec<String> = target
        .terms()
        .iter()
        .flat_map(|t| t.split_whitespace())
        .filter(|w| w.chars().count() >= 4 && is_capitalised(w))
        .map(str::to_string)
        .collect();
    if own.is_empty() {
        return Vec::new();
    }
    let known: HashSet<String> = entities
        .iter()
        .flat_map(|e| {
            e.terms()
                .into_iter()
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .flat_map(|t| t.split_whitespace().map(str::to_string).collect::<Vec<_>>())
        .collect();

    let mut counts: HashMap<String, (usize, Vec<String>)> = HashMap::new();
    let mut lower: HashSet<String> = HashSet::new();
    for (name, content) in writings {
        for paragraph in paragraphs(content) {
            for word in words(paragraph) {
                if is_capitalised(word.text) {
                    let entry = counts.entry(word.text.to_string()).or_default();
                    entry.0 += 1;
                    if entry.1.last() != Some(name) {
                        entry.1.push(name.clone());
                    }
                } else if word.text.chars().next().is_some_and(char::is_lowercase) {
                    lower.insert(word.text.to_lowercase());
                }
            }
        }
    }

    let mut found: Vec<NearMiss> = counts
        .iter()
        .filter(|(word, _)| !known.contains(*word) && !lower.contains(&word.to_lowercase()))
        .filter(|(word, _)| !is_not_name(word))
        .filter_map(|(word, (count, in_writings))| {
            let meant = own.iter().find(|o| {
                distance(word, o) == 1
                    && word.chars().next() == o.chars().next()
                    && counts.get(*o).is_some_and(|(n, _)| *n >= count * 5)
            })?;
            Some(NearMiss {
                word: word.clone(),
                meant: meant.clone(),
                count: *count,
                writings: in_writings.clone(),
            })
        })
        .collect();
    found.sort_by(|a, b| b.count.cmp(&a.count).then(a.word.cmp(&b.word)));
    found
}

/// Something about where an entry appears, chapter by chapter, worth a look.
/// Chapters are indices into the counts given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum PresenceNote {
    /// Last seen in `last`, with a good part of the story still to come.
    Leaves { entry: usize, last: usize },
    /// In every chapter but one.
    OnlyMissing { entry: usize, chapter: usize },
    /// Seen in `from`, then not again until `to`.
    Gap {
        entry: usize,
        from: usize,
        to: usize,
    },
}

/// Notes on `rows` (each entry's mentions per chapter, chapters in story
/// order): who leaves early, who is missing from just one chapter, and who
/// goes unseen for a long stretch. Too few chapters say nothing.
pub fn presence_notes(rows: &[Vec<usize>]) -> Vec<PresenceNote> {
    let mut leaves = Vec::new();
    let mut missing = Vec::new();
    let mut gaps = Vec::new();
    for (entry, row) in rows.iter().enumerate() {
        let n = row.len();
        if n < 4 || row.iter().sum::<usize>() < 3 {
            continue;
        }
        let present: Vec<usize> = (0..n).filter(|&i| row[i] > 0).collect();
        if present.len() < 2 {
            continue;
        }
        let last = *present.last().unwrap_or(&0);
        let long = (n / 3).max(2);
        if n - 1 - last >= long {
            leaves.push(PresenceNote::Leaves { entry, last });
        }
        if present.len() == n - 1 {
            if let Some(chapter) = (0..n).find(|i| row[*i] == 0) {
                missing.push(PresenceNote::OnlyMissing { entry, chapter });
            }
        }
        if let Some((from, to)) = present
            .windows(2)
            .map(|w| (w[0], w[1]))
            .filter(|(a, b)| b - a > (n / 3).max(3))
            .max_by_key(|(a, b)| b - a)
        {
            gaps.push(PresenceNote::Gap { entry, from, to });
        }
    }
    leaves.into_iter().chain(missing).chain(gaps).collect()
}

#[cfg(test)]
mod tests {
    use super::super::{EntityKind, Field};
    use super::*;

    fn entry(name: &str, aliases: &[&str]) -> Entity {
        Entity {
            path: format!("Codex/Characters/{name}.md"),
            scope: None,
            name: name.into(),
            kind: EntityKind::Character,
            aliases: aliases.iter().map(|a| a.to_string()).collect(),
            summary: String::new(),
            fields: Vec::<Field>::new(),
            relationships: Vec::new(),
            match_mode: MatchMode::CaseSensitive,
            pinned: false,
            notes: String::new(),
        }
    }

    fn writing(name: &str, text: &str) -> (String, String) {
        (name.to_string(), text.to_string())
    }

    #[test]
    fn unknown_names_are_capitalised_inside_sentences_and_have_no_entry() {
        let aria = entry("Aria Vell", &["Aria"]);
        let writings = [
            writing(
                "One",
                "# The Lantern Room\n\n“Brennan wants the ledger,” he said. Aria knew Brennan \
                 would wait. Tonight the Tide Guild counts it.",
            ),
            writing(
                "Two",
                "She asked Brennan's man about the Tide Guild. Captain Dace laughed at Brennan.",
            ),
        ];
        let found = unknown_names(&[aria], &writings, 2);
        let names: Vec<&str> = found.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Brennan", "Tide Guild"]);
        assert_eq!(found[0].count, 4);
        assert_eq!(found[0].writings, 2);
        // Once only, and sentence starters, aren't offered.
        assert!(!names.contains(&"Captain Dace") && !names.contains(&"Tonight"));
    }

    #[test]
    fn unknown_names_guess_their_kind_from_the_words_around_them() {
        let writings = [writing(
            "One",
            "She rode into Varrow at dusk. Later Brennan said nothing, and she slept in \
             Varrow again. The Tide Guild met; she joined the Tide Guild. Brennan nodded. \
             They crossed Saltmere Bay at noon and left Saltmere Bay. She put it in Brennan's \
             hand. Next day, Ilse came, and Ilse left.",
        )];
        let found = unknown_names(&[], &writings, 2);
        let kind = |name: &str| found.iter().find(|c| c.name == name).map(|c| c.kind);
        assert_eq!(kind("Varrow"), Some(EntityKind::Location));
        assert_eq!(kind("Brennan"), Some(EntityKind::Character));
        assert_eq!(kind("Tide Guild"), Some(EntityKind::Faction));
        assert_eq!(kind("Saltmere Bay"), Some(EntityKind::Location));
        // Nothing to go on: a character.
        assert_eq!(kind("Ilse"), Some(EntityKind::Character));
    }

    #[test]
    fn a_word_also_written_in_lower_case_is_not_a_name() {
        let writings = [writing(
            "One",
            "Then Lantern light. The lantern was out, the lantern was cold, a lantern. \
             She held the Lantern. He saw Lantern.",
        )];
        assert!(unknown_names(&[], &writings, 2).is_empty());
    }

    #[test]
    fn near_misses_find_a_rare_spelling_of_a_name() {
        let aria = entry("Aria Vell", &["Ari"]);
        let mut text = "Aria went out. ".repeat(6);
        text.push_str("Then Arya came back. The area was quiet. Tomas saw Aria.");
        let found = near_misses(
            std::slice::from_ref(&aria),
            &aria.path,
            &[writing("Nine", &text)],
        );
        assert_eq!(
            found,
            vec![NearMiss {
                word: "Arya".into(),
                meant: "Aria".into(),
                count: 1,
                writings: vec!["Nine".into()],
            }]
        );
        // Another entry's name is never a typo of this one's.
        let arya = entry("Arya", &[]);
        assert!(
            near_misses(&[aria.clone(), arya], &aria.path, &[writing("Nine", &text)]).is_empty()
        );
    }

    #[test]
    fn presence_notes_find_leaving_missing_and_gaps() {
        let rows = vec![
            // In everything but chapter 8 (index 7).
            vec![3, 2, 4, 1, 2, 5, 6, 0, 2, 3, 1, 4],
            // Gone after chapter 4.
            vec![2, 3, 1, 2, 0, 0, 0, 0, 0, 0, 0, 0],
            // Chapter 2, then not until 11.
            vec![0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 2, 1],
            // Too little to say anything.
            vec![1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        ];
        assert_eq!(
            presence_notes(&rows),
            vec![
                PresenceNote::Leaves { entry: 1, last: 3 },
                PresenceNote::OnlyMissing {
                    entry: 0,
                    chapter: 7
                },
                PresenceNote::Gap {
                    entry: 2,
                    from: 1,
                    to: 10
                },
            ]
        );
        assert!(presence_notes(&[vec![1, 2, 3]]).is_empty());
    }
}
