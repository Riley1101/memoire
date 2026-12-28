//! What can be told about a book by counting, without sending it anywhere.
//!
//! The guesses count common English words and quotation marks, so a book in
//! another language only gets the ones its punctuation gives. How it's told is
//! read from the narration alone, with speech left out, and only guessed when
//! two in three chapters agree. Genre can't be counted and is never guessed.
//!
//! When the chapters stop agreeing with what's written on the page, a guess can
//! say so ([`BookGuess::contradicts`]), but only about the words it knows:
//! "Third, close on her" is no match for "First person", "It varies" is let be.

use super::*;

const MIN_PRONOUNS: usize = 8;
const MIN_VERBS: usize = 6;
const MIN_SPELLINGS: usize = 3;
const MIN_SPEECH: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookGuess {
    pub field: BookField,
    pub value: String,
    pub reason: String,
}

impl BookGuess {
    pub fn contradicts(&self, written: &str) -> bool {
        let rivals: &[&str] = match self.field {
            BookField::PointOfView => &["first", "second", "third"],
            BookField::Tense => &["past", "present"],
            BookField::Spelling => &["british", "american"],
            BookField::Dialogue => &["double", "single", "dash"],
            _ => &[],
        };
        let (written, value) = (written.to_lowercase(), self.value.to_lowercase());
        let says = |text: &str, rival: &str| {
            words(text).any(|word| word == rival || word.strip_suffix("es") == Some(rival))
        };
        rivals.iter().any(|rival| says(&written, rival))
            && !rivals
                .iter()
                .any(|rival| says(&written, rival) && says(&value, rival))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Mark {
    Double,
    Single,
    Dash,
}

pub fn guess_book<'a>(texts: impl IntoIterator<Item = &'a str>) -> Vec<BookGuess> {
    let mut views = Vec::new();
    let mut tenses = Vec::new();
    let mut marks: HashMap<Mark, usize> = HashMap::new();
    let (mut british, mut american) = (HashMap::new(), HashMap::new());
    for content in texts {
        let (_, body) = split_front_matter(content);
        let mut narration = String::new();
        for paragraph in body.split("\n\n").map(str::trim) {
            if paragraph.is_empty() || paragraph.starts_with('#') {
                continue;
            }
            for mark in narrate(paragraph, &mut narration) {
                *marks.entry(mark).or_default() += 1;
            }
            narration.push('\n');
        }
        views.push(view_of(&narration));
        tenses.push(tense_of(&narration));
        count_spellings(body, &mut british, &mut american);
    }
    [
        agreed(BookField::PointOfView, &views),
        agreed(BookField::Tense, &tenses),
        spelling(&british, &american),
        dialogue(&marks),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn narrate(paragraph: &str, narration: &mut String) -> Vec<Mark> {
    if paragraph.starts_with(['—', '–']) {
        return vec![Mark::Dash];
    }
    let chars: Vec<char> = paragraph.chars().collect();
    let letter = |i: Option<usize>| {
        i.and_then(|i| chars.get(i))
            .is_some_and(|c| c.is_alphanumeric())
    };
    let mut found = Vec::new();
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        let opens = !letter(i.checked_sub(1));
        let end = match c {
            '“' => Some((Mark::Double, close(&chars, i, '”').unwrap_or(chars.len()))),
            '"' if opens => Some((Mark::Double, close(&chars, i, '"').unwrap_or(chars.len()))),
            '‘' | '\'' if opens && letter(Some(i + 1)) => {
                let shut = if c == '‘' { '’' } else { '\'' };
                (i + 1..chars.len())
                    .find(|&at| chars[at] == shut && !letter(Some(at + 1)) && is_end(chars[at - 1]))
                    .map(|at| (Mark::Single, at))
            }
            _ => None,
        };
        if let Some((mark, end)) = end {
            found.push(mark);
            narration.push(' ');
            i = end + 1;
        } else {
            narration.push(c);
            i += 1;
        }
    }
    found
}

fn close(chars: &[char], from: usize, shut: char) -> Option<usize> {
    (from + 1..chars.len()).find(|&at| chars[at] == shut)
}

fn is_end(c: char) -> bool {
    matches!(c, '.' | ',' | '!' | '?' | '…' | '—' | '–' | '-')
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphabetic())
        .filter(|word| !word.is_empty())
}

fn view_of(narration: &str) -> Option<&'static str> {
    let (mut first, mut second, mut third) = (0, 0, 0);
    for word in words(narration) {
        match word.to_lowercase().as_str() {
            "i" | "me" | "my" | "mine" | "myself" | "we" | "us" | "our" => first += 1,
            "you" | "your" | "yourself" => second += 1,
            "he" | "she" | "him" | "her" | "his" | "hers" | "himself" | "herself" | "they"
            | "them" | "their" => third += 1,
            _ => {}
        }
    }
    let all = first + second + third;
    if all < MIN_PRONOUNS {
        None
    } else if second * 2 > all {
        Some("Second person")
    } else if first * 4 >= all {
        Some("First person")
    } else if first * 12 <= all && third * 2 > all {
        Some("Third person")
    } else {
        None
    }
}

fn tense_of(narration: &str) -> Option<&'static str> {
    let (mut past, mut present) = (0, 0);
    for word in words(narration) {
        match word.to_lowercase().as_str() {
            "was" | "were" | "had" | "did" | "said" | "went" | "came" | "took" | "saw" | "felt"
            | "knew" | "thought" | "looked" | "turned" | "asked" | "made" | "stood" | "sat"
            | "heard" | "told" | "got" | "gave" | "walked" | "seemed" | "wanted" => past += 1,
            "is" | "are" | "am" | "has" | "does" | "says" | "goes" | "comes" | "takes" | "sees"
            | "feels" | "knows" | "thinks" | "turns" | "asks" | "makes" | "stands" | "sits"
            | "hears" | "tells" | "gets" | "gives" | "walks" | "seems" | "wants" => present += 1,
            _ => {}
        }
    }
    let all = past + present;
    if all < MIN_VERBS {
        None
    } else if past * 4 >= all * 3 {
        Some("Past")
    } else if present * 4 >= all * 3 {
        Some("Present")
    } else {
        None
    }
}

fn agreed(field: BookField, chapters: &[Option<&'static str>]) -> Option<BookGuess> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for value in chapters.iter().flatten() {
        *counts.entry(value).or_default() += 1;
    }
    let (value, n) = counts.into_iter().max_by_key(|(_, n)| *n)?;
    let total = chapters.len();
    (n * 3 >= total * 2).then(|| BookGuess {
        field,
        value: value.to_string(),
        reason: match total {
            1 => "In your one chapter so far".to_string(),
            total if n == total => format!("In all {total} chapters"),
            total => format!("In {n} of {total} chapters"),
        },
    })
}

const SPELLINGS: [(&str, &str); 28] = [
    ("colour", "color"),
    ("favour", "favor"),
    ("favourite", "favorite"),
    ("honour", "honor"),
    ("harbour", "harbor"),
    ("neighbour", "neighbor"),
    ("rumour", "rumor"),
    ("armour", "armor"),
    ("odour", "odor"),
    ("vapour", "vapor"),
    ("parlour", "parlor"),
    ("behaviour", "behavior"),
    ("humour", "humor"),
    ("labour", "labor"),
    ("grey", "gray"),
    ("centre", "center"),
    ("theatre", "theater"),
    ("mould", "mold"),
    ("plough", "plow"),
    ("moustache", "mustache"),
    ("jewellery", "jewelry"),
    ("pyjamas", "pajamas"),
    ("cosy", "cozy"),
    ("travelled", "traveled"),
    ("travelling", "traveling"),
    ("marvellous", "marvelous"),
    ("defence", "defense"),
    ("aeroplane", "airplane"),
];
const BRITISH_ONLY: [&str; 6] = [
    "realise",
    "recognise",
    "apologise",
    "whilst",
    "realising",
    "recognising",
];
const ENDINGS: [&str; 9] = ["", "s", "d", "ed", "ing", "ful", "less", "hood", "able"];

fn count_spellings(
    text: &str,
    british: &mut HashMap<String, usize>,
    american: &mut HashMap<String, usize>,
) {
    static STEMS: std::sync::LazyLock<HashMap<String, bool>> = std::sync::LazyLock::new(|| {
        let pairs = SPELLINGS
            .iter()
            .flat_map(|(uk, us)| [(*uk, true), (*us, false)]);
        pairs
            .chain(BRITISH_ONLY.iter().map(|uk| (*uk, true)))
            .flat_map(|(stem, uk)| ENDINGS.iter().map(move |end| (format!("{stem}{end}"), uk)))
            .collect()
    });
    for word in words(text).filter(|word| word.starts_with(char::is_lowercase)) {
        if let Some(&uk) = STEMS.get(word) {
            let side = if uk { &mut *british } else { &mut *american };
            *side.entry(word.to_string()).or_default() += 1;
        }
    }
}

fn spelling(
    british: &HashMap<String, usize>,
    american: &HashMap<String, usize>,
) -> Option<BookGuess> {
    let (uk, us): (usize, usize) = (british.values().sum(), american.values().sum());
    let (value, found) = if uk > us {
        ("British", british)
    } else {
        ("American", american)
    };
    if uk + us < MIN_SPELLINGS || uk.max(us) * 5 < (uk + us) * 4 {
        return None;
    }
    let mut found: Vec<(&String, &usize)> = found.iter().collect();
    found.sort_by_key(|(word, n)| (std::cmp::Reverse(**n), word.as_str()));
    let examples: Vec<&str> = found
        .iter()
        .take(3)
        .map(|(word, _)| word.as_str())
        .collect();
    Some(BookGuess {
        field: BookField::Spelling,
        value: value.to_string(),
        reason: format!("You write {}", examples.join(", ")),
    })
}

fn dialogue(marks: &HashMap<Mark, usize>) -> Option<BookGuess> {
    let all: usize = marks.values().sum();
    let (mark, n) = marks.iter().max_by_key(|(_, n)| **n)?;
    if all < MIN_SPEECH || n * 5 < all * 4 {
        return None;
    }
    let value = match mark {
        Mark::Double => "Double quotation marks",
        Mark::Single => "Single quotation marks",
        Mark::Dash => "Dashes instead of quotation marks",
    };
    Some(BookGuess {
        field: BookField::Dialogue,
        value: value.to_string(),
        reason: format!("In {n} of {all} lines of speech"),
    })
}
