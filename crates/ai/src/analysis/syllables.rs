//! Syllable counts per line, for the poetry reader and the meter view. English
//! spelling makes this an estimate (vowel groups with the usual exceptions), so
//! it's shown as a guide and the poem mode tells the model it's approximate.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LineMeter {
    pub line: usize,
    pub syllables: usize,
    pub end_word: Option<String>,
}

pub fn scan_lines(text: &str) -> Vec<LineMeter> {
    text.lines()
        .enumerate()
        .filter(|(_, line)| line.chars().any(char::is_alphabetic))
        .map(|(i, line)| {
            let words: Vec<&str> = line
                .split(|c: char| !c.is_alphabetic() && c != '\'')
                .filter(|w| !w.is_empty())
                .collect();
            LineMeter {
                line: i + 1,
                syllables: words.iter().map(|w| count_syllables(w)).sum(),
                end_word: words.last().map(|w| w.to_lowercase()),
            }
        })
        .collect()
}

pub fn count_syllables(word: &str) -> usize {
    let w: Vec<char> = word
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphabetic())
        .collect();
    if w.is_empty() {
        return 0;
    }
    if w.len() <= 3 {
        return 1;
    }
    let is_vowel = |c: char| matches!(c, 'a' | 'e' | 'i' | 'o' | 'u' | 'y');
    let mut count = 0;
    let mut prev_vowel = false;
    for &c in &w {
        let v = is_vowel(c);
        if v && !prev_vowel {
            count += 1;
        }
        prev_vowel = v;
    }
    let n = w.len();
    if w[n - 1] == 'e' && !(w[n - 2] == 'l' && n > 2 && !is_vowel(w[n - 3])) && count > 1 {
        count -= 1;
    }
    if n > 3 && w[n - 2] == 'e' && w[n - 1] == 'd' && !matches!(w[n - 3], 't' | 'd') && count > 1 {
        count -= 1;
    }
    if n > 3
        && w[n - 2] == 'e'
        && w[n - 1] == 's'
        && !matches!(w[n - 3], 's' | 'z' | 'x' | 'c' | 'g' | 'h')
        && !is_vowel(w[n - 3])
        && count > 1
    {
        count -= 1;
    }
    count.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_common_words() {
        for (word, n) in [
            ("sea", 1),
            ("stone", 1),
            ("table", 2),
            ("walked", 1),
            ("wanted", 2),
            ("lighthouse", 2),
            ("harbour", 2),
            ("beautiful", 3),
            ("roses", 2),
            ("stones", 1),
        ] {
            assert_eq!(count_syllables(word), n, "{word}");
        }
    }

    #[test]
    fn scans_lines_and_end_words() {
        let poem = "The sea is calm tonight,\n\nThe tide is full, the moon lies fair";
        let lines = scan_lines(poem);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].line, 1);
        assert_eq!(lines[0].syllables, 6);
        assert_eq!(lines[0].end_word.as_deref(), Some("tonight"));
        assert_eq!(lines[1].line, 3);
        assert_eq!(lines[1].syllables, 8);
    }
}
