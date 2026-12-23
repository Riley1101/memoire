//! Spellcheck. The Svelte app has the webview's; here a Hunspell dictionary
//! read by `spellbook`: the system's for the writer's language when it has
//! one, else the bundled en_US (SCOWL, see `assets/dictionaries`). Words the
//! writer adds live in the `writing` preferences as `personalDictionary`.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

use gpui::{App, BorrowAppContext, Global};
use spellbook::Dictionary;
use unicode_segmentation::UnicodeSegmentation;

use crate::store::Store;

const BUNDLED_AFF: &str = include_str!("../assets/dictionaries/en_US.aff");
const BUNDLED_DIC: &str = include_str!("../assets/dictionaries/en_US.dic");

/// How many corrections the menu offers.
const SUGGESTIONS: usize = 5;

pub struct Spell {
    /// None until it has loaded, off the main thread, or if none would.
    dictionary: Option<Arc<Dictionary>>,
    /// The bundled English one: it can't judge words in another script.
    latin_only: bool,
    personal: Arc<HashSet<String>>,
    /// Bumped when what counts as misspelled changes, so cached checks go.
    version: u64,
}

impl Global for Spell {}

/// Starts loading the dictionary; until it's ready nothing is underlined.
pub fn init(cx: &mut App) {
    let personal = personal_words(cx.global::<Store>());
    cx.set_global(Spell {
        dictionary: None,
        latin_only: true,
        personal: Arc::new(personal),
        version: 0,
    });
    cx.spawn(async move |cx| {
        let loaded = cx.background_executor().spawn(async { load() }).await;
        cx.update(|cx| {
            cx.update_global::<Spell, _>(|spell, _| {
                if let Some((dictionary, latin_only)) = loaded {
                    spell.dictionary = Some(Arc::new(dictionary));
                    spell.latin_only = latin_only;
                    spell.version += 1;
                }
            });
            cx.refresh_windows();
        })
    })
    .detach();
}

/// The checker for this frame, when spellcheck is on and ready.
pub fn checker(cx: &App) -> Option<Checker> {
    if !cx.try_global::<Store>()?.writing_flag("spellcheck", true) {
        return None;
    }
    let spell = cx.try_global::<Spell>()?;
    Some(Checker {
        dictionary: spell.dictionary.clone()?,
        latin_only: spell.latin_only,
        personal: spell.personal.clone(),
        version: spell.version,
    })
}

/// Learns `word`: never underlined again, here or in any writing.
pub fn add_word(word: &str, cx: &mut App) {
    let word = normalise(word);
    cx.update_global::<Spell, _>(|spell, _| {
        let mut personal = (*spell.personal).clone();
        personal.insert(word.clone());
        spell.personal = Arc::new(personal);
        spell.version += 1;
    });
    let mut words: Vec<String> = cx.global::<Spell>().personal.iter().cloned().collect();
    words.sort();
    cx.update_global::<Store, _>(|store, _| {
        store.set_in("writing", "personalDictionary", words.into())
    });
    cx.refresh_windows();
}

fn personal_words(store: &Store) -> HashSet<String> {
    store
        .object("writing")
        .get("personalDictionary")
        .and_then(serde_json::Value::as_array)
        .map(|words| {
            words
                .iter()
                .filter_map(|w| w.as_str().map(normalise))
                .collect()
        })
        .unwrap_or_default()
}

/// The system's dictionary for the writer's language, else the bundled
/// English one; and whether it's that one.
fn load() -> Option<(Dictionary, bool)> {
    if let Some(found) = system_dictionary() {
        return Some((found, false));
    }
    match Dictionary::new(BUNDLED_AFF, BUNDLED_DIC) {
        Ok(dictionary) => Some((dictionary, true)),
        Err(error) => {
            eprintln!("memoire-gpui: can't read the spelling dictionary: {error}");
            None
        }
    }
}

/// `/usr/share/hunspell/de_DE.dic` and the like, for `LANG=de_DE.UTF-8`.
fn system_dictionary() -> Option<Dictionary> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|var| std::env::var(var).ok().filter(|v| !v.is_empty()))?;
    let locale = locale.split(['.', '@']).next()?;
    if locale == "C" || locale == "POSIX" {
        return None;
    }
    [
        "/usr/share/hunspell",
        "/usr/share/myspell",
        "/usr/share/myspell/dicts",
    ]
    .iter()
    .find_map(|dir| {
        let aff = memoire_core::disk::read_to_string(format!("{dir}/{locale}.aff")).ok()?;
        let dic = memoire_core::disk::read_to_string(format!("{dir}/{locale}.dic")).ok()?;
        Dictionary::new(&aff, &dic).ok()
    })
}

/// A word as the dictionary and the personal list keep it: a typographer's
/// apostrophe is a typewriter one.
fn normalise(word: &str) -> String {
    word.replace('\u{2019}', "'")
}

#[derive(Clone)]
pub struct Checker {
    dictionary: Arc<Dictionary>,
    latin_only: bool,
    personal: Arc<HashSet<String>>,
    pub version: u64,
}

impl Checker {
    /// The misspelled words in `text`, as char ranges, leaving out those
    /// that touch `skip` (code and links).
    pub fn misspelled(&self, text: &str, skip: &[Range<usize>]) -> Vec<Range<usize>> {
        let mut out = Vec::new();
        let mut at = 0;
        for word in text.split_word_bounds() {
            let range = at..at + word.chars().count();
            at = range.end;
            if !self.checkable(word)
                || skip
                    .iter()
                    .any(|s| s.start < range.end && range.start < s.end)
            {
                continue;
            }
            if !self.is_known(word) {
                out.push(range);
            }
        }
        out
    }

    /// Words worth judging: letters only (an apostrophe allowed), more than
    /// one, and in the dictionary's script.
    fn checkable(&self, word: &str) -> bool {
        let mut letters = 0;
        for c in word.chars() {
            if c.is_alphabetic() {
                if self.latin_only && !is_latin(c) {
                    return false;
                }
                letters += 1;
            } else if c != '\'' && c != '\u{2019}' {
                return false;
            }
        }
        letters > 1
    }

    fn is_known(&self, word: &str) -> bool {
        let word = normalise(word);
        self.personal.contains(&word)
            || self.personal.contains(&word.to_lowercase())
            || self.dictionary.check(&word)
    }

    /// What the word might have been meant to be, best first.
    pub fn suggest(&self, word: &str) -> Vec<String> {
        let mut out = Vec::new();
        self.dictionary.suggest(&normalise(word), &mut out);
        out.truncate(SUGGESTIONS);
        out
    }
}

/// Latin letters, accented ones included.
fn is_latin(c: char) -> bool {
    c.is_ascii_alphabetic()
        || matches!(c, '\u{00C0}'..='\u{024F}' | '\u{1E00}'..='\u{1EFF}')
            && c != '\u{00D7}'
            && c != '\u{00F7}'
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checker() -> Checker {
        Checker {
            dictionary: Arc::new(Dictionary::new(BUNDLED_AFF, BUNDLED_DIC).unwrap()),
            latin_only: true,
            personal: Arc::new(HashSet::from(["Telemachus".to_string()])),
            version: 0,
        }
    }

    #[test]
    fn finds_misspelled_words_by_char_offset() {
        let check = checker();
        let text = "Hey helo, the wrold’s end isn’t near.";
        let found: Vec<String> = check
            .misspelled(text, &[])
            .into_iter()
            .map(|r| text.chars().skip(r.start).take(r.len()).collect())
            .collect();
        assert_eq!(found, ["helo", "wrold’s"]);
    }

    #[test]
    fn leaves_out_skipped_ranges_names_it_knows_and_other_scripts() {
        let check = checker();
        assert!(check.misspelled("see helo", &[0..2, 4..8]).is_empty());
        assert!(check.misspelled("Telemachus sailed", &[]).is_empty());
        assert!(check.misspelled("မင်္ဂလာပါ 42 x2 a", &[]).is_empty());
    }

    #[test]
    fn suggests_corrections() {
        assert!(checker().suggest("wrold").contains(&"world".to_string()));
    }
}
