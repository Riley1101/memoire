//! What the companion should know about a whole book: its genre, how it's told,
//! what is done on purpose and the facts every reader needs. The writer fills
//! it in, helped by guesses counted from the chapters here or drafted by AI,
//! and nothing is written down until they keep it.
//!
//! It is `Novel/Codex/About this book.md`, so it moves and syncs with the
//! binder:
//!
//! ```text
//! ---
//! type: book
//! genre: Literary mystery
//! tense: Past
//! ---
//!
//! ## On purpose
//!
//! No quotation marks for the dead
//!
//! ## Facts
//!
//! Norway, 1921
//! ```
//!
//! A binder can also hold pieces that have nothing to do with each other, so
//! each one (a writing or a folder right inside the binder) may have a page of
//! its own, `Novel/Codex/About/Piece.md`. The companion then reads that instead
//! of the binder's; see [`BookScope::for_writing`]. The page goes along when its
//! piece is renamed, moved, deleted or put back, unless a folder and a writing
//! share the name and one of them stays.
//!
//! When the chapters stop agreeing with what's written on the page, a guess can
//! say so ([`BookGuess::contradicts`]), but only about the words it knows:
//! "Third, close on her" is no match for "First person", "It varies" is let be.
//!
//! The keys have no spaces, as front matter with spaces in its keys isn't read
//! as front matter. What it doesn't know there is kept, and any other text in the file counts
//! as part of the section above it, or as facts when there is none.
//!
//! The guesses count common English words and quotation marks, so a book in
//! another language only gets the ones its punctuation gives. How it's told is
//! read from the narration alone, with speech left out, and only guessed when
//! two in three chapters agree. Genre can't be counted and is never guessed.
//!
//! The companion reads [`READ_LIMIT`] bytes of the style (the short fields and
//! what's on purpose) and as much of the facts; [`Book::stops_at`] says where
//! it stopped.

use super::*;
use serde::Deserializer;

pub const BOOK_FILE: &str = "About this book.md";
const PIECES_DIR: &str = "About";
const STASHED: &str = "about.md";
pub const READ_LIMIT: usize = 1_200;

const TYPE_KEY: &str = "type";
const MIN_PRONOUNS: usize = 8;
const MIN_VERBS: usize = 6;
const MIN_SPELLINGS: usize = 3;
const MIN_SPEECH: usize = 4;
const SHORTEST_OPENING: usize = 1_500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BookField {
    Genre,
    PointOfView,
    Tense,
    Spelling,
    Dialogue,
    OnPurpose,
    Facts,
}

impl BookField {
    pub const ALL: [Self; 7] = [
        Self::Genre,
        Self::PointOfView,
        Self::Tense,
        Self::Spelling,
        Self::Dialogue,
        Self::OnPurpose,
        Self::Facts,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Genre => "Genre",
            Self::PointOfView => "Point of view",
            Self::Tense => "Tense",
            Self::Spelling => "Spelling",
            Self::Dialogue => "Dialogue",
            Self::OnPurpose => "On purpose",
            Self::Facts => "Facts",
        }
    }

    pub fn is_section(self) -> bool {
        matches!(self, Self::OnPurpose | Self::Facts)
    }

    fn key(self) -> String {
        self.label().to_lowercase().replace(' ', "_")
    }

    fn of_heading(line: &str) -> Option<Self> {
        let title = line.strip_prefix("## ")?.trim();
        [Self::OnPurpose, Self::Facts]
            .into_iter()
            .find(|field| title.eq_ignore_ascii_case(field.label()))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Book {
    values: [String; BookField::ALL.len()],
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BookScope {
    pub binder: String,
    pub piece: Option<String>,
}

impl BookScope {
    pub fn whole(binder: &str) -> Self {
        Self {
            binder: binder.to_string(),
            piece: None,
        }
    }

    pub fn piece_of(writing: &str) -> Option<Self> {
        let (binder, rest) = writing.split_once('/')?;
        if is_codex_name(writing) {
            return None;
        }
        let piece = match rest.split_once('/') {
            Some((folder, _)) => folder,
            None => crate::name::title(rest),
        };
        Some(Self {
            binder: binder.to_string(),
            piece: Some(piece.to_string()),
        })
    }

    pub fn of_page(page: &str) -> Option<Self> {
        let parts: Vec<&str> = page.split('/').collect();
        match parts[..] {
            [binder, CODEX_DIR, file] if file.eq_ignore_ascii_case(BOOK_FILE) => {
                Some(Self::whole(binder))
            }
            [binder, CODEX_DIR, PIECES_DIR, file] => Some(Self {
                binder: binder.to_string(),
                piece: Some(file.strip_suffix(".md")?.to_string()),
            }),
            _ => None,
        }
    }

    pub fn for_writing(content_dir: &Path, writing: &str) -> Option<Self> {
        let piece = Self::piece_of(writing)?;
        Some(if piece.is_written(content_dir) {
            piece
        } else {
            Self::whole(&piece.binder)
        })
    }

    pub fn written(content_dir: &Path, binder: &str) -> Vec<Self> {
        let dir = content_dir.join(format!("{binder}/{CODEX_DIR}/{PIECES_DIR}"));
        let mut pieces: Vec<Self> = crate::disk::read_dir(dir)
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                let file = entry.ok()?.file_name().to_string_lossy().into_owned();
                Self::of_page(&format!("{binder}/{CODEX_DIR}/{PIECES_DIR}/{file}"))
            })
            .collect();
        pieces.sort_by(|a, b| a.piece.cmp(&b.piece));
        pieces
    }

    pub fn page(&self) -> String {
        let binder = &self.binder;
        match &self.piece {
            Some(piece) => format!("{binder}/{CODEX_DIR}/{PIECES_DIR}/{piece}.md"),
            None => format!("{binder}/{CODEX_DIR}/{BOOK_FILE}"),
        }
    }

    pub fn label(&self) -> &str {
        self.piece.as_deref().unwrap_or(&self.binder)
    }

    pub fn covers(&self, writing: &str) -> bool {
        Self::piece_of(writing).is_some_and(|of| {
            of.binder == self.binder && (self.piece.is_none() || of.piece == self.piece)
        })
    }

    fn is_there(&self, content_dir: &Path) -> bool {
        self.piece.as_ref().is_some_and(|piece| {
            let path = content_dir.join(&self.binder);
            crate::disk::exists(path.join(piece))
                || crate::disk::exists(path.join(format!("{piece}.md")))
        })
    }

    fn is_written(&self, content_dir: &Path) -> bool {
        crate::disk::exists(content_dir.join(self.page()))
    }

    fn check(&self) -> Result<(), CodexError> {
        ensure_binder(&self.binder)?;
        ensure_relative(&self.page())
    }
}

fn whole_piece(name: &str) -> Option<BookScope> {
    (name.matches('/').count() == 1)
        .then(|| BookScope::piece_of(name))
        .flatten()
}

pub(crate) fn stash_book(content_dir: &Path, name: &str, entry_dir: &Path) -> std::io::Result<()> {
    let Some(scope) = whole_piece(name) else {
        return Ok(());
    };
    if scope.is_there(content_dir) || !scope.is_written(content_dir) {
        return Ok(());
    }
    crate::disk::rename(content_dir.join(scope.page()), entry_dir.join(STASHED))?;
    prune_empty_dirs(content_dir, &scope.page());
    Ok(())
}

pub(crate) fn unstash_book(
    content_dir: &Path,
    name: &str,
    entry_dir: &Path,
) -> std::io::Result<()> {
    let stashed = entry_dir.join(STASHED);
    let Some(scope) = whole_piece(name).filter(|_| crate::disk::exists(&stashed)) else {
        return Ok(());
    };
    if scope.is_written(content_dir) {
        return Ok(());
    }
    let page = content_dir.join(scope.page());
    if let Some(parent) = page.parent() {
        crate::disk::create_dir_all(parent)?;
    }
    crate::disk::rename(stashed, page)
}

pub fn move_book(content_dir: &Path, from: &str, to: &str) -> Result<(), CodexError> {
    let (Some(old), Some(new)) = (whole_piece(from), whole_piece(to)) else {
        return Ok(());
    };
    let taken = BookScope::written(content_dir, &new.binder).contains(&new);
    if old == new || taken || !old.is_written(content_dir) {
        return Ok(());
    }
    let recased = old.page().to_lowercase() == new.page().to_lowercase();
    if old.is_there(content_dir) && !recased {
        return Ok(());
    }
    new.check()?;
    let target = content_dir.join(new.page());
    if let Some(parent) = target.parent() {
        crate::disk::create_dir_all(parent)?;
    }
    crate::disk::rename(content_dir.join(old.page()), target)?;
    prune_empty_dirs(content_dir, &old.page());
    Ok(())
}

pub fn is_book_name(name: &str) -> bool {
    BookScope::of_page(name).is_some()
}

impl Book {
    pub fn get(&self, field: BookField) -> &str {
        &self.values[field as usize]
    }

    pub fn set(&mut self, field: BookField, value: &str) {
        self.values[field as usize] = value.trim().to_string();
    }

    pub fn is_blank(&self) -> bool {
        self.values.iter().all(String::is_empty)
    }

    pub fn parse(content: &str) -> Self {
        let (map, body) = front_matter_map(content);
        let mut book = Self::default();
        for field in BookField::ALL.into_iter().filter(|f| !f.is_section()) {
            if let Some(value) = get(&map, &field.key()).and_then(scalar_string) {
                book.set(field, &value);
            }
        }
        let (mut purpose, mut facts) = (String::new(), String::new());
        let mut into = &mut facts;
        for line in body.lines() {
            match BookField::of_heading(line) {
                Some(BookField::OnPurpose) => into = &mut purpose,
                Some(_) => into = &mut facts,
                None => {
                    into.push_str(line);
                    into.push('\n');
                }
            }
        }
        book.set(BookField::OnPurpose, &purpose);
        book.set(BookField::Facts, &facts);
        book
    }

    pub fn render(&self, existing: Option<&str>) -> String {
        let text = |value: &str| Value::String(value.to_string());
        let mut map = Mapping::new();
        map.insert(text(TYPE_KEY), text("book"));
        let mut body = String::new();
        for field in BookField::ALL {
            let value = self.get(field);
            if value.is_empty() {
                continue;
            }
            if field.is_section() {
                body.push_str(&format!("\n## {}\n\n{value}\n", field.label()));
            } else {
                map.insert(text(&field.key()), text(value));
            }
        }
        for (key, value) in existing.map(unknown_keys).unwrap_or_default() {
            map.insert(key, value);
        }
        let yaml = serde_yaml::to_string(&Value::Mapping(map)).unwrap_or_default();
        format!("---\n{yaml}---\n{body}")
    }

    pub fn load(content_dir: &Path, scope: &BookScope) -> Result<Self, CodexError> {
        scope.check()?;
        match crate::disk::read_to_string(content_dir.join(scope.page())) {
            Ok(content) => Ok(Self::parse(&content)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.into()),
        }
    }

    pub fn save(&self, content_dir: &Path, scope: &BookScope) -> Result<(), CodexError> {
        scope.check()?;
        let name = scope.page();
        let path = content_dir.join(&name);
        let existing = crate::disk::read_to_string(&path).ok();
        let kept = existing.as_deref().map(unknown_keys).unwrap_or_default();
        if self.is_blank() && kept.is_empty() {
            if existing.is_some() {
                crate::disk::remove_file(&path)?;
                prune_empty_dirs(content_dir, &name);
            }
            return Ok(());
        }
        if let Some(parent) = path.parent() {
            crate::disk::create_dir_all(parent)?;
        }
        crate::disk::write_atomic(&path, self.render(existing.as_deref()).as_bytes())?;
        Ok(())
    }

    pub fn style(&self) -> Vec<String> {
        BookField::ALL
            .into_iter()
            .filter(|field| *field != BookField::Facts)
            .flat_map(|field| {
                listed(self.get(field)).map(move |line| format!("{}: {line}", field.label()))
            })
            .collect()
    }

    pub fn facts(&self) -> Vec<String> {
        listed(self.get(BookField::Facts))
            .map(str::to_string)
            .collect()
    }

    pub fn stops_at(&self, field: BookField) -> Option<String> {
        let lines = if field == BookField::Facts {
            self.facts()
        } else {
            self.style()
        };
        let read = lines
            .iter()
            .map(|line| format!("- {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        if read.len() <= READ_LIMIT {
            return None;
        }
        let read = &read[..read.floor_char_boundary(READ_LIMIT)];
        let last = read.lines().last().unwrap_or_default();
        let words: Vec<&str> = last.split_whitespace().skip(1).collect();
        Some(words[words.len().saturating_sub(5)..].join(" "))
    }
}

fn listed(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .map(|line| {
            let line = line.trim();
            line.strip_prefix("- ")
                .or_else(|| line.strip_prefix("* "))
                .unwrap_or(line)
                .trim()
        })
        .filter(|line| !line.is_empty())
}

fn unknown_keys(content: &str) -> Mapping {
    let (map, _) = front_matter_map(content);
    map.into_iter()
        .filter(|(key, _)| {
            !key.as_str().is_some_and(|key| {
                key == TYPE_KEY
                    || BookField::ALL
                        .iter()
                        .any(|field| !field.is_section() && field.key() == key)
            })
        })
        .collect()
}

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

pub fn guess_book(texts: &[(String, String)]) -> Vec<BookGuess> {
    let mut views = Vec::new();
    let mut tenses = Vec::new();
    let mut marks: HashMap<Mark, usize> = HashMap::new();
    let (mut british, mut american) = (HashMap::new(), HashMap::new());
    for (_, content) in texts {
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

pub fn chapter_openings(texts: &[(String, String)], budget: usize) -> Vec<Passage> {
    let written: Vec<(&String, &str)> = texts
        .iter()
        .map(|(name, content)| (name, split_front_matter(content).1.trim()))
        .filter(|(_, body)| !body.is_empty())
        .collect();
    let most = (budget / SHORTEST_OPENING).max(1);
    let step = written.len().div_ceil(most).max(1);
    let share = budget / written.len().div_ceil(step).max(1);
    written
        .into_iter()
        .step_by(step)
        .map(|(name, body)| Passage {
            writing: name.clone(),
            text: body[..body.floor_char_boundary(share)].to_string(),
        })
        .collect()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BookDraft {
    #[serde(deserialize_with = "lenient")]
    pub genre: String,
    #[serde(deserialize_with = "lenient")]
    pub point_of_view: String,
    #[serde(deserialize_with = "lenient")]
    pub tense: String,
    #[serde(deserialize_with = "lenient")]
    pub spelling: String,
    #[serde(deserialize_with = "lenient")]
    pub dialogue: String,
    #[serde(deserialize_with = "lenient")]
    pub on_purpose: String,
    #[serde(deserialize_with = "lenient")]
    pub facts: String,
}

fn lenient<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Said {
        Line(String),
        Lines(Vec<String>),
        Other(serde::de::IgnoredAny),
    }
    Ok(match Said::deserialize(deserializer)? {
        Said::Line(line) => line,
        Said::Lines(lines) => lines.join("\n"),
        Said::Other(_) => String::new(),
    })
}

impl BookDraft {
    pub fn answers(self, asked: &[BookField]) -> Vec<(BookField, String)> {
        let values = [
            self.genre,
            self.point_of_view,
            self.tense,
            self.spelling,
            self.dialogue,
            self.on_purpose,
            self.facts,
        ];
        BookField::ALL
            .into_iter()
            .zip(values)
            .map(|(field, value)| (field, value.trim().to_string()))
            .filter(|(field, value)| !value.is_empty() && asked.contains(field))
            .collect()
    }
}

pub fn book_message(book: &Book, asked: &[BookField], passages: &[Passage]) -> String {
    let known: Vec<String> = BookField::ALL
        .into_iter()
        .filter(|field| !book.get(*field).is_empty())
        .map(|field| format!("{}: {}", field.label(), book.get(field)))
        .collect();
    let known = if known.is_empty() {
        "(nothing yet)".to_string()
    } else {
        known.join("\n")
    };
    let asked: Vec<String> = asked
        .iter()
        .map(|field| format!("\"{}\"", field.key()))
        .collect();
    format!(
        "<known>\n{known}\n</known>\n\nFill in: {}\n\n<chapters>\n{}\n</chapters>",
        asked.join(", "),
        render_passages(passages)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chapters(texts: &[&str]) -> Vec<(String, String)> {
        texts
            .iter()
            .enumerate()
            .map(|(i, text)| (format!("Novel/{i}.md"), text.to_string()))
            .collect()
    }

    fn guessed(texts: &[&str]) -> Vec<(BookField, String)> {
        guess_book(&chapters(texts))
            .into_iter()
            .map(|guess| (guess.field, guess.value))
            .collect()
    }

    const PAST: &str = "---\nstatus: draft\n---\n# One\n\nShe was cold and he knew it. She took \
        her coat and went to him, and he looked at her. The harbour was grey.\n\n“I am going, and I \
        have my reasons,” she said. “You know me.”\n\nHe had her letter. She saw his hands. The \
        neighbours were at their doors.\n\n“I see,” he said. “I do.”";

    #[test]
    fn guesses_come_from_the_narration_and_not_the_speech() {
        assert_eq!(
            guessed(&[PAST, PAST]),
            vec![
                (BookField::PointOfView, "Third person".into()),
                (BookField::Tense, "Past".into()),
                (BookField::Spelling, "British".into()),
                (BookField::Dialogue, "Double quotation marks".into()),
            ]
        );
        let reasons = guess_book(&chapters(&[PAST, PAST, "Rain."]));
        assert_eq!(reasons[0].reason, "In 2 of 3 chapters");
        assert_eq!(reasons[2].reason, "You write grey, harbour, neighbours");
    }

    #[test]
    fn first_person_present_and_single_quotes_are_told_apart() {
        let text = "I am late and my coat is wet. I don't mind. He sees me and he knows. It is \
            the dogs' room and I sit.\n\n‘Don’t go,’ he says. ‘It’s late.’\n\n‘I know,’ I say. \
            ‘I know.’\n\nMy hand is cold. The door is open and I am gone. The color is gone, the \
            gray, the harbor.";
        assert_eq!(
            guessed(&[text]),
            vec![
                (BookField::PointOfView, "First person".into()),
                (BookField::Tense, "Present".into()),
                (BookField::Spelling, "American".into()),
                (BookField::Dialogue, "Single quotation marks".into()),
            ]
        );
    }

    #[test]
    fn too_little_or_mixed_writing_gives_no_guess() {
        assert!(guessed(&[]).is_empty());
        assert!(guessed(&["The map moved."]).is_empty());
        assert!(guessed(&["Il pleuvait. Elle avait froid, et il le savait bien."]).is_empty());
        assert!(guessed(&["The colour, the color, the grey, the gray."]).is_empty());
    }

    #[test]
    fn a_book_round_trips_and_keeps_what_it_does_not_know() {
        let mut book = Book::default();
        book.set(BookField::Genre, "Mystery: literary");
        book.set(BookField::PointOfView, "Third person");
        book.set(BookField::OnPurpose, "Fragments\nNo quotation marks");
        book.set(BookField::Facts, "Norway, 1921\n\n### The rope\nHe lies.");
        let text = book.render(Some("---\ntype: book\nseries: 2\ntense: Past\n---\n"));
        assert!(text.contains("series: 2"));
        assert!(!text.contains("tense"));
        assert_eq!(Book::parse(&text), book);
        assert_eq!(
            Book::parse("Loose words").get(BookField::Facts),
            "Loose words"
        );
    }

    #[test]
    fn a_book_is_saved_beside_the_entries_but_is_not_one() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Novel")).unwrap();
        let novel = BookScope::whole("Novel");
        let mut book = Book::load(dir.path(), &novel).unwrap();
        assert!(book.is_blank());
        book.set(BookField::Tense, "Past");
        book.save(dir.path(), &novel).unwrap();
        let path = dir.path().join("Novel/Codex/About this book.md");
        assert!(path.exists());
        assert_eq!(Book::load(dir.path(), &novel).unwrap(), book);
        assert!(list_entities(dir.path(), Some("Novel")).unwrap().is_empty());
        Book::default().save(dir.path(), &novel).unwrap();
        assert!(!dir.path().join("Novel/Codex").exists());
        assert!(
            book.save(dir.path(), &BookScope::whole("../Novel"))
                .is_err()
        );
        assert!(is_book_name("Novel/Codex/About this book.md"));
        assert!(!is_book_name("Novel/Codex/Characters/About this book.md"));
    }

    #[test]
    fn a_piece_reads_its_own_page_when_it_has_one_and_takes_it_along() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let whole = BookScope::whole("Essays");
        let report = BookScope::piece_of("Essays/Report/01 Opening.md").unwrap();
        assert_eq!(report.page(), "Essays/Codex/About/Report.md");
        assert_eq!(BookScope::of_page(&report.page()), Some(report.clone()));
        assert!(is_book_name(&report.page()));
        assert!(report.covers("Essays/Report/02 End.md"));
        assert!(!report.covers("Essays/Other.md"));
        assert!(whole.covers("Essays/Other.md") && !whole.covers("Novel/One.md"));
        assert_eq!(BookScope::piece_of("Loose.md"), None);
        assert_eq!(BookScope::piece_of("Essays/Codex/Items/Pen.md"), None);

        let read = |writing: &str| BookScope::for_writing(root, writing).unwrap();
        assert_eq!(read("Essays/Report/01 Opening.md"), whole);
        let mut book = Book::default();
        book.set(BookField::Genre, "Theatre report");
        book.save(root, &report).unwrap();
        assert_eq!(read("Essays/Report/01 Opening.md"), report);
        assert_eq!(read("Essays/Other.md"), whole);
        assert_eq!(BookScope::written(root, "Essays"), [report]);
        assert!(list_entities(root, Some("Essays")).unwrap().is_empty());

        move_book(root, "Essays/Report", "Stage/Ragtime").unwrap();
        let moved = read("Stage/Ragtime/01 Opening.md");
        assert_eq!(moved.label(), "Ragtime");
        assert_eq!(Book::load(root, &moved).unwrap(), book);
        assert!(!root.join("Essays/Codex").exists());

        move_book(root, "Stage/Ragtime", "Stage/ragtime").unwrap();
        let cased = BookScope::piece_of("Stage/ragtime/01 Opening.md").unwrap();
        assert_eq!(
            BookScope::written(root, "Stage").as_slice(),
            std::slice::from_ref(&cased)
        );
        let other = BookScope::piece_of("Stage/Other.md").unwrap();
        let mut kept = Book::default();
        kept.set(BookField::Genre, "Comedy");
        kept.save(root, &other).unwrap();
        move_book(root, "Stage/ragtime", "Stage/Other.md").unwrap();
        assert_eq!(Book::load(root, &other).unwrap(), kept, "never overwritten");
        assert_eq!(Book::load(root, &cased).unwrap(), book);
    }

    #[test]
    fn a_guess_only_contradicts_what_it_can_read() {
        let guess = |field, value: &str| BookGuess {
            field,
            value: value.into(),
            reason: String::new(),
        };
        let present = guess(BookField::Tense, "Present");
        assert!(present.contradicts("Past, mostly"));
        assert!(!present.contradicts("Past, with the letters in the present"));
        assert!(!present.contradicts("It varies") && !present.contradicts(""));
        let first = guess(BookField::PointOfView, "First person");
        assert!(first.contradicts("Third, close on her"));
        let double = guess(BookField::Dialogue, "Double quotation marks");
        assert!(double.contradicts("Dashes instead of quotation marks"));
        assert!(!guess(BookField::Genre, "Memoir").contradicts("Past"));
    }

    #[test]
    fn a_page_goes_into_the_trash_with_its_piece_and_comes_back() {
        use crate::trash::{TrashKind, purge, restore, send_to_trash};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let scope = BookScope::piece_of("Essays/Report.md").unwrap();
        let mut book = Book::default();
        book.set(BookField::Genre, "Theatre report");
        std::fs::create_dir_all(root.join("Essays")).unwrap();
        std::fs::write(root.join("Essays/Report.md"), "One.").unwrap();
        book.save(root, &scope).unwrap();

        let entry = send_to_trash(root, "Essays/Report.md", TrashKind::File).unwrap();
        assert!(Book::load(root, &scope).unwrap().is_blank());
        std::fs::write(root.join("Essays/Report.md"), "Another.").unwrap();
        let back = restore(root, &entry.id).unwrap();
        assert_eq!(back, "Essays/Report 2.md");
        let second = BookScope::piece_of(&back).unwrap();
        assert_eq!(Book::load(root, &second).unwrap(), book);
        assert!(Book::load(root, &scope).unwrap().is_blank());

        std::fs::create_dir_all(root.join("Essays/Report 2")).unwrap();
        send_to_trash(root, &back, TrashKind::File).unwrap();
        assert_eq!(Book::load(root, &second).unwrap(), book, "still in use");
        let entry = send_to_trash(root, "Essays/Report 2", TrashKind::Folder).unwrap();
        purge(root, &entry.id).unwrap();
        assert!(Book::load(root, &second).unwrap().is_blank());
    }

    #[test]
    fn the_companion_is_told_line_by_line_and_the_page_knows_where_it_stops() {
        let mut book = Book::default();
        book.set(BookField::Tense, "Past");
        book.set(BookField::OnPurpose, "- Fragments\n\n* Dialect");
        assert_eq!(
            book.style(),
            [
                "Tense: Past",
                "On purpose: Fragments",
                "On purpose: Dialect"
            ]
        );
        assert_eq!(book.stops_at(BookField::OnPurpose), None);
        book.set(BookField::Facts, &"é one two three four five ".repeat(80));
        let end = book.stops_at(BookField::Facts).unwrap();
        assert!(end.split(' ').count() <= 5 && !end.is_empty());
    }

    #[test]
    fn a_draft_answers_only_what_was_asked_however_it_is_shaped() {
        let draft: BookDraft = serde_json::from_str(
            r#"{"genre":" Mystery ","tense":"Past","spelling":null,"on_purpose":["Fragments","Dialect"]}"#,
        )
        .unwrap();
        let asked = [BookField::Genre, BookField::Spelling, BookField::OnPurpose];
        assert_eq!(
            draft.answers(&asked),
            vec![
                (BookField::Genre, "Mystery".into()),
                (BookField::OnPurpose, "Fragments\nDialect".into()),
            ]
        );
    }

    #[test]
    fn openings_are_shared_out_over_the_whole_book() {
        let long = "é".repeat(5_000);
        let texts = chapters(&vec![long.as_str(); 40]);
        let openings = chapter_openings(&texts, 20_000);
        assert!(openings.len() > 5);
        assert_eq!(openings[0].writing, "Novel/0.md");
        assert!(openings.iter().map(|p| p.text.len()).sum::<usize>() <= 20_000);
        assert!(chapter_openings(&chapters(&["", " "]), 20_000).is_empty());
        let message = book_message(&Book::default(), &[BookField::PointOfView], &openings);
        assert!(message.contains("Fill in: \"point_of_view\""));
    }
}
