//! Keeps fixes mechanical.
//!
//! The companion may correct spelling, grammar, punctuation and citation
//! format, and nothing more: a "fix" that rewrites the sentence is the
//! companion writing for the writer. A fix passes when it changes only a few
//! words, each of them only a little (a misspelling, "is" for "are", an added
//! article), adds no sentence and keeps about the same length. One that leaves
//! every letter in place ("alot", a comma splice, "Mr Smith") passes too, as
//! only the spacing and punctuation move. Anything bigger is turned back, and
//! the agent is told to leave a note instead.
//!
//! "Not" isn't among the small words that may come and go: with it a sentence
//! says the opposite.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotMechanical {
    Empty,
    Unchanged,
    TooManyWords { changed: usize, allowed: usize },
    WordRewritten { from: String, to: String },
    SentencesChanged,
    LengthChanged,
}

impl std::fmt::Display for NotMechanical {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotMechanical::Empty => write!(f, "the original text is empty"),
            NotMechanical::Unchanged => write!(f, "the replacement is the same as the original"),
            NotMechanical::TooManyWords { changed, allowed } => write!(
                f,
                "it changes {changed} words where a mechanical fix changes at most {allowed}"
            ),
            NotMechanical::WordRewritten { from, to } => {
                write!(f, "it replaces \"{from}\" with a different word, \"{to}\"")
            }
            NotMechanical::SentencesChanged => write!(f, "it adds or removes a sentence"),
            NotMechanical::LengthChanged => write!(f, "it changes the passage's length too much"),
        }
    }
}

const FUNCTION_WORDS: &[&str] = &[
    "a", "an", "the", "is", "are", "was", "were", "be", "been", "has", "have", "had", "do", "does",
    "did", "to", "of", "in", "on", "at", "for", "with", "by", "and", "or", "that", "which", "who",
    "whom", "it", "its", "it's", "their", "there", "they're", "than", "then", "your", "you're",
    "whose", "who's",
];

pub fn check_mechanical(original: &str, replacement: &str) -> Result<(), NotMechanical> {
    if original.trim().is_empty() {
        return Err(NotMechanical::Empty);
    }
    if original == replacement {
        return Err(NotMechanical::Unchanged);
    }
    if letters(original).eq(letters(replacement)) {
        return Ok(());
    }
    if sentence_count(original) != sentence_count(replacement) {
        return Err(NotMechanical::SentencesChanged);
    }
    let (a, b) = (original.chars().count(), replacement.chars().count());
    if a.abs_diff(b) > 12.max(a / 5) {
        return Err(NotMechanical::LengthChanged);
    }

    let from = words(original);
    let to = words(replacement);
    let ops = word_diff(&from, &to);
    let allowed = 2.max(from.len() / 8);
    if ops.len() > allowed {
        return Err(NotMechanical::TooManyWords {
            changed: ops.len(),
            allowed,
        });
    }
    for op in ops {
        match op {
            Op::Substitute(x, y) if !small_change(x, y) => {
                return Err(NotMechanical::WordRewritten {
                    from: x.into(),
                    to: y.into(),
                });
            }
            Op::Insert(w) | Op::Delete(w) if !is_function_word(w) => {
                return Err(NotMechanical::TooManyWords {
                    changed: allowed + 1,
                    allowed,
                });
            }
            _ => {}
        }
    }
    Ok(())
}

fn letters(text: &str) -> impl Iterator<Item = char> {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
}

fn is_function_word(word: &str) -> bool {
    FUNCTION_WORDS.contains(&normalise(word).as_str())
}

fn normalise(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'')
        .to_lowercase()
}

fn small_change(x: &str, y: &str) -> bool {
    let (nx, ny) = (normalise(x), normalise(y));
    if nx == ny {
        return true;
    }
    if is_function_word(x) && is_function_word(y) {
        return true;
    }
    let longest = nx.chars().count().max(ny.chars().count());
    let allowed = if longest <= 4 {
        1
    } else if longest <= 8 {
        2
    } else {
        3
    };
    char_distance(&nx, &ny) <= allowed
}

fn words(text: &str) -> Vec<&str> {
    text.split_whitespace().collect()
}

fn sentence_count(text: &str) -> usize {
    text.split(['.', '!', '?'])
        .filter(|s| s.chars().any(char::is_alphanumeric))
        .count()
}

#[derive(Debug)]
enum Op<'a> {
    Substitute(&'a str, &'a str),
    Insert(&'a str),
    Delete(&'a str),
}

fn word_diff<'a>(a: &[&'a str], b: &[&'a str]) -> Vec<Op<'a>> {
    let (n, m) = (a.len(), b.len());
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let same = usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + same);
        }
    }
    let mut ops = Vec::new();
    let (mut i, mut j) = (n, m);
    while i > 0 || j > 0 {
        if i > 0 && j > 0 && a[i - 1] == b[j - 1] && d[i][j] == d[i - 1][j - 1] {
            i -= 1;
            j -= 1;
        } else if i > 0 && j > 0 && d[i][j] == d[i - 1][j - 1] + 1 {
            ops.push(Op::Substitute(a[i - 1], b[j - 1]));
            i -= 1;
            j -= 1;
        } else if i > 0 && d[i][j] == d[i - 1][j] + 1 {
            ops.push(Op::Delete(a[i - 1]));
            i -= 1;
        } else {
            ops.push(Op::Insert(b[j - 1]));
            j -= 1;
        }
    }
    ops
}

fn char_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            cur[j + 1] = (prev[j + 1] + 1)
                .min(cur[j] + 1)
                .min(prev[j] + usize::from(ca != *cb));
        }
        prev = cur;
    }
    prev[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spelling_passes() {
        assert!(check_mechanical("She recieved the letter.", "She received the letter.").is_ok());
    }

    #[test]
    fn agreement_passes() {
        assert!(
            check_mechanical("The tide tables is wrong.", "The tide tables are wrong.").is_ok()
        );
    }

    #[test]
    fn homophone_passes() {
        assert!(check_mechanical("Their was a map.", "There was a map.").is_ok());
    }

    #[test]
    fn missing_article_passes() {
        assert!(
            check_mechanical("She walked to lighthouse.", "She walked to the lighthouse.").is_ok()
        );
    }

    #[test]
    fn punctuation_passes() {
        assert!(check_mechanical("However the map moved.", "However, the map moved.").is_ok());
    }

    #[test]
    fn spacing_and_punctuation_alone_pass() {
        for (was, with) in [
            ("It happened alot.", "It happened a lot."),
            ("She was dark haired.", "She was dark-haired."),
            ("Mr Smith left.", "Mr. Smith left."),
            ("It was dark, he ran.", "It was dark. He ran."),
        ] {
            assert_eq!(check_mechanical(was, with), Ok(()), "{was}");
        }
    }

    #[test]
    fn a_fix_cannot_say_the_opposite() {
        assert!(check_mechanical("He was guilty.", "He was not guilty.").is_err());
        assert!(check_mechanical("He was not guilty.", "He was guilty.").is_err());
    }

    #[test]
    fn rewording_is_refused() {
        let err = check_mechanical(
            "The map moved in the night.",
            "The chart shifted overnight.",
        );
        assert!(err.is_err());
    }

    #[test]
    fn synonym_is_refused() {
        assert!(matches!(
            check_mechanical("She was very sad.", "She was devastated."),
            Err(NotMechanical::WordRewritten { .. } | NotMechanical::TooManyWords { .. })
        ));
    }

    #[test]
    fn added_sentence_is_refused() {
        assert_eq!(
            check_mechanical("The map moved.", "The map moved. Nobody saw it."),
            Err(NotMechanical::SentencesChanged)
        );
    }

    #[test]
    fn added_content_word_is_refused() {
        assert!(check_mechanical("The map moved.", "The old map moved.").is_err());
    }

    #[test]
    fn unchanged_is_refused() {
        assert_eq!(
            check_mechanical("Same.", "Same."),
            Err(NotMechanical::Unchanged)
        );
    }
}
