//! Works out what was written from where the glyphs sit on the page.
//!
//! Glyphs on one baseline make a line. Lines that repeat at the edge of the
//! pages (running heads, page numbers) and a printed table of contents are
//! dropped. A line starts a new paragraph when it is indented, set apart, or
//! when the line above stopped while the next word would still have fitted.
//! Headings come from the PDF's bookmarks when they match its text, and
//! otherwise from size, weight and wording ("Chapter 2", "Epilogue").
//! Footnotes wait until the paragraph running over the page has ended.

use crate::import::{DocBlock, merge_runs, render_run};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

const SCENE_BREAK: &str = "***";

type Run = (String, bool, bool);

#[derive(Clone, Debug)]
pub(super) struct PlacedGlyph {
    pub text: String,
    pub x: f64,
    pub end: f64,
    pub y: f64,
    pub size: f64,
    pub bold: bool,
    pub italic: bool,
}

pub(super) struct Bookmark {
    pub level: u8,
    pub title: String,
}

pub(super) struct Layout {
    pub blocks: Vec<DocBlock>,
    pub columns: bool,
}

#[derive(Clone, Debug)]
struct Line {
    page: usize,
    y: f64,
    left: f64,
    right: f64,
    size: f64,
    first_word: f64,
    widest_gap: f64,
    runs: Vec<Run>,
    indent: f64,
    gap: f64,
    room: f64,
    note: bool,
}

impl Line {
    fn text(&self) -> String {
        self.runs.iter().map(|run| run.0.as_str()).collect()
    }

    fn reach(&self) -> f64 {
        self.indent + self.right - self.left
    }

    fn chars(&self) -> usize {
        self.runs.iter().map(|run| run.0.chars().count()).sum()
    }
}

struct Measures {
    body: f64,
    pitch: f64,
    indents: bool,
}

#[derive(Debug)]
struct Paragraph {
    runs: Vec<Run>,
    first: Line,
    last: Line,
    lines: usize,
    merged: bool,
}

impl Paragraph {
    fn new(line: Line) -> Self {
        Self {
            runs: line.runs.clone(),
            first: line.clone(),
            last: line,
            lines: 1,
            merged: false,
        }
    }

    fn text(&self) -> String {
        let text: String = self.runs.iter().map(|run| run.0.as_str()).collect();
        text.trim().to_owned()
    }
}

fn pattern(source: &str) -> Regex {
    Regex::new(source).expect("a valid pattern")
}

const NUMBERED: &str = r"(?i)^(?:chapter|part|book|act|kapitel|teil|chapitre|partie|cap[ií]tulo|parte|capitolo|hoofdstuk|deel)\s+(?:\d+|[ivxlc]+|(?:twenty|thirty|forty|fifty)(?:[- ]\w+)?|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|thirteen|fourteen|fifteen|sixteen|seventeen|eighteen|nineteen)";

static LABEL: LazyLock<Regex> = LazyLock::new(|| pattern(&format!(r"{NUMBERED}[.:]?$")));
static LABELLED: LazyLock<Regex> = LazyLock::new(|| pattern(&format!(r"{NUMBERED}(?:\b.*)$")));
static PART: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)^(?:part|book|act|teil|partie|parte|deel)\s"));
static NAMED: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?i)^(?:prologue|epilogue|foreword|afterword|preface|introduction|interlude|acknowledge?ments|dedication)[.:]?$",
    )
});
static BARE_NUMBER: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(?:\d{1,3}|[IVXLC]{1,7})[.]?$"));
static NUMBER: LazyLock<Regex> = LazyLock::new(|| pattern(r"\d+"));
static LEADER: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?:[.…·_]\s*){3,}(\d+)$"));
static LAST_NUMBER: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s(\d+)$"));
static BULLET: LazyLock<Regex> = LazyLock::new(|| pattern(r"^[•◦▪‣●○■∙·]\s*"));
static LINE_START: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(?:[#>+-]|\d{4,}[.)])"));

pub(super) fn rebuild(pages: Vec<Vec<PlacedGlyph>>, bookmarks: &[Bookmark]) -> Layout {
    let mut pages: Vec<Vec<Line>> = pages
        .into_iter()
        .enumerate()
        .map(|(page, glyphs)| page_lines(page, glyphs))
        .collect();
    let body = body_size(&pages);
    let pitch = line_pitch(&pages, body);
    drop_running_lines(&mut pages, pitch);
    drop_contents(&mut pages);
    let columns = has_columns(&pages);
    let measures = measure(&mut pages, body, pitch);
    let words = vocabulary(&pages);
    let mut paragraphs = paragraphs(pages, &measures, &words);
    merge_labels(&mut paragraphs, &measures);
    Layout {
        blocks: blocks(&paragraphs, &measures, bookmarks),
        columns,
    }
}

fn page_lines(page: usize, mut glyphs: Vec<PlacedGlyph>) -> Vec<Line> {
    glyphs.sort_by(|a, b| b.size.total_cmp(&a.size).then(a.y.total_cmp(&b.y)));
    let mut rows: Vec<(f64, f64, Vec<PlacedGlyph>)> = Vec::new();
    for glyph in glyphs {
        let near = rows
            .iter_mut()
            .filter(|(y, size, _)| (glyph.y - y).abs() < 0.6 * glyph.size.min(*size))
            .min_by(|a, b| (glyph.y - a.0).abs().total_cmp(&(glyph.y - b.0).abs()));
        match near {
            Some(row) => row.2.push(glyph),
            None => rows.push((glyph.y, glyph.size, vec![glyph])),
        }
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut rows: Vec<Vec<PlacedGlyph>> = rows.into_iter().map(|row| row.2).collect();
    for row in &mut rows {
        row.sort_by(|a, b| a.x.total_cmp(&b.x));
    }
    let lefts = raise_drop_caps(&mut rows);
    rows.iter()
        .enumerate()
        .filter_map(|(i, row)| {
            let mut line = build_line(page, row)?;
            if let Some(left) = lefts.get(&i) {
                line.left = *left;
            }
            Some(line)
        })
        .collect()
}

fn common_size(row: &[PlacedGlyph]) -> f64 {
    common(row.iter().map(|g| (g.size, g.text.chars().count()))).unwrap_or(0.)
}

fn common(values: impl Iterator<Item = (f64, usize)>) -> Option<f64> {
    let mut counts: HashMap<i64, usize> = HashMap::new();
    for (value, weight) in values {
        *counts.entry((value * 2.).round() as i64).or_default() += weight;
    }
    counts
        .into_iter()
        .max_by_key(|&(value, weight)| (weight, std::cmp::Reverse(value)))
        .map(|(value, _)| value as f64 / 2.)
}

fn raise_drop_caps(rows: &mut [Vec<PlacedGlyph>]) -> HashMap<usize, f64> {
    let mut lefts = HashMap::new();
    for i in 0..rows.len() {
        if rows[i].len() < 2 {
            continue;
        }
        let size = common_size(&rows[i]);
        let cap = &rows[i][0];
        let letter = cap.text.chars().all(char::is_alphabetic);
        if !letter || cap.size < size * 1.8 {
            continue;
        }
        let (top, left, end) = (cap.y - cap.size, cap.x, cap.x + (cap.end - cap.x) * 0.5);
        let first = (0..i)
            .rev()
            .take_while(|&j| {
                rows[j]
                    .first()
                    .is_some_and(|g| g.y > top && g.x > end && g.size < cap.size / 1.5)
            })
            .last();
        if let Some(first) = first {
            let mut cap = rows[i].remove(0);
            let next = &rows[first][0];
            cap.y = next.y;
            cap.size = next.size;
            cap.end = next.x;
            rows[first].insert(0, cap);
            for j in first..=i {
                lefts.insert(j, left);
            }
        }
    }
    lefts
}

fn build_line(page: usize, row: &[PlacedGlyph]) -> Option<Line> {
    let mut glyphs: Vec<&PlacedGlyph> = Vec::new();
    for glyph in row {
        let doubled = glyphs.iter().rev().take(3).any(|g| {
            g.text == glyph.text
                && (g.x - glyph.x).abs() < 0.12 * glyph.size
                && (g.y - glyph.y).abs() < 0.12 * glyph.size
        });
        if !doubled {
            glyphs.push(glyph);
        }
    }
    let blank = |g: &PlacedGlyph| g.text.trim().is_empty();
    let start = glyphs.iter().position(|g| !blank(g))?;
    let stop = glyphs.iter().rposition(|g| !blank(g))?;
    let glyphs = &glyphs[start..=stop];
    let size = common(
        glyphs
            .iter()
            .map(|g| (g.size, g.text.trim().chars().count())),
    )?;

    let mut between: Vec<f64> = glyphs
        .windows(2)
        .filter(|pair| !blank(pair[0]) && !blank(pair[1]))
        .map(|pair| (pair[1].x - pair[0].end) / size)
        .collect();
    between.sort_by(f64::total_cmp);
    let spacing = if between.len() >= 4 {
        between[between.len() / 2].max(0.)
    } else {
        0.
    };
    let spelled = glyphs.iter().any(|g| blank(g));
    let limit = spacing + if spelled { 0.5 } else { 0.16 };

    let mut runs: Vec<Run> = Vec::new();
    let mut first_word = None;
    let mut widest_gap: f64 = 0.;
    let mut previous: Option<&PlacedGlyph> = None;
    let mut spaced = false;
    for glyph in glyphs {
        if blank(glyph) {
            spaced = true;
            continue;
        }
        if let Some(before) = previous {
            let gap = (glyph.x - before.end) / size;
            widest_gap = widest_gap.max(gap);
            if spaced || gap > limit {
                first_word.get_or_insert(before.end - glyphs[0].x);
                let same = before.bold == glyph.bold && before.italic == glyph.italic;
                runs.push((" ".into(), same && glyph.bold, same && glyph.italic));
            }
        }
        spaced = false;
        runs.push((glyph.text.clone(), glyph.bold, glyph.italic));
        previous = Some(glyph);
    }
    let (left, right) = (glyphs[0].x, glyphs[glyphs.len() - 1].end);
    let baseline = common(glyphs.iter().map(|g| (g.y, 1)))?;
    Some(Line {
        page,
        y: baseline,
        left,
        right,
        size,
        first_word: first_word.unwrap_or(right - left),
        widest_gap,
        runs: merge_runs(runs),
        indent: 0.,
        gap: 0.,
        room: 0.,
        note: false,
    })
}

fn body_size(pages: &[Vec<Line>]) -> f64 {
    common(pages.iter().flatten().map(|l| (l.size, l.chars()))).unwrap_or(12.)
}

fn is_body(line: &Line, body: f64) -> bool {
    (line.size - body).abs() <= body * 0.08
}

fn line_pitch(pages: &[Vec<Line>], body: f64) -> f64 {
    let mut counts: HashMap<i64, usize> = HashMap::new();
    let mut total = 0;
    for pair in pages.iter().flat_map(|page| page.windows(2)) {
        if is_body(&pair[0], body) && is_body(&pair[1], body) {
            *counts
                .entry(((pair[1].y - pair[0].y) * 2.).round() as i64)
                .or_default() += 1;
            total += 1;
        }
    }
    counts
        .into_iter()
        .filter(|&(_, n)| n * 7 >= total)
        .map(|(gap, _)| gap as f64 / 2.)
        .min_by(f64::total_cmp)
        .unwrap_or(body * 1.2)
}

fn is_ornament(text: &str) -> bool {
    !text.chars().any(char::is_alphanumeric)
}

fn page_number(text: &str) -> Option<i64> {
    let bare = text.trim_matches(|c: char| c.is_whitespace() || "-–—[]()|".contains(c));
    if let Ok(number) = bare.parse() {
        return Some(number);
    }
    let value = |c| match c {
        'i' => Some(1),
        'v' => Some(5),
        'x' => Some(10),
        'l' => Some(50),
        _ => None,
    };
    let digits: Vec<i64> = bare.chars().map(value).collect::<Option<_>>()?;
    let total = digits
        .iter()
        .enumerate()
        .map(|(i, &d)| match digits.get(i + 1) {
            Some(&next) if next > d => -d,
            _ => d,
        })
        .sum();
    (!digits.is_empty()).then_some(total)
}

fn drop_running_lines(pages: &mut [Vec<Line>], pitch: f64) {
    let mut numbers: HashMap<(String, i64), HashSet<usize>> = HashMap::new();
    let mut repeats: HashMap<(String, i64, i64), Vec<usize>> = HashMap::new();
    let edges = |len: usize| (0..len).filter(move |&i| i < 2 || i + 2 >= len);
    let number_keys = |page: usize, text: &str| -> Vec<(String, i64)> {
        if let Some(number) = page_number(text) {
            return vec![(String::new(), number - page as i64)];
        }
        if LABELLED.is_match(text) {
            return Vec::new();
        }
        NUMBER
            .find_iter(text)
            .filter_map(|m| {
                let number: i64 = m.as_str().parse().ok()?;
                let around = format!("{}#{}", &text[..m.start()], &text[m.end()..]);
                Some((around, number - page as i64))
            })
            .collect()
    };
    let repeat_key =
        |line: &Line, text: String| (text, line.y.round() as i64, (line.size * 2.).round() as i64);
    for (p, page) in pages.iter().enumerate() {
        for i in edges(page.len()) {
            let text = page[i].text();
            if is_ornament(&text) {
                continue;
            }
            for key in number_keys(p, &text) {
                numbers.entry(key).or_default().insert(p);
            }
            repeats
                .entry(repeat_key(&page[i], text))
                .or_default()
                .push(p);
        }
    }
    for (p, page) in pages.iter_mut().enumerate() {
        let widest = page.iter().map(|l| l.right - l.left).fold(0., f64::max);
        let drop: HashSet<usize> = edges(page.len())
            .filter(|&i| {
                let line = &page[i];
                let text = line.text();
                if is_ornament(&text) {
                    return false;
                }
                let numbered = number_keys(p, &text)
                    .iter()
                    .any(|key| numbers.get(key).is_some_and(|pages| pages.len() >= 2));
                let apart = |j: Option<usize>| {
                    j.and_then(|j| page.get(j))
                        .is_none_or(|other| (other.y - line.y).abs() > pitch * 1.4)
                };
                let set_apart = apart(i.checked_sub(1)) && apart(Some(i + 1));
                let prose = ends_sentence(&text)
                    || text.starts_with(char::is_lowercase)
                    || (page.len() > 2 && line.right - line.left > widest * 0.8);
                let outermost = i == 0 || i + 1 == page.len();
                let on = &repeats[&repeat_key(line, text)];
                let nearby = on.iter().any(|&other| other != p && other.abs_diff(p) <= 2);
                let repeated = on.len() >= 3 || (outermost && nearby);
                numbered || (repeated && set_apart && !prose)
            })
            .collect();
        drop_lines(page, |i| drop.contains(&i));
        if let [.., above, last] = page.as_slice()
            && last.y - above.y > pitch * 1.4
            && page_number(&last.text()).is_some_and(|n| n.abs_diff(p as i64 + 1) <= 2)
        {
            page.pop();
        }
    }
}

fn drop_lines(page: &mut Vec<Line>, dropped: impl Fn(usize) -> bool) {
    let mut i = 0;
    page.retain(|_| {
        i += 1;
        !dropped(i - 1)
    });
}

fn drop_contents(pages: &mut [Vec<Line>]) {
    let last_page = pages.len() as i64 * 2 + 50;
    let entry = |line: &Line| -> Option<i64> {
        let text = line.text();
        let number = LEADER.captures(&text).or_else(|| {
            (line.widest_gap > 2.)
                .then(|| LAST_NUMBER.captures(&text))
                .flatten()
        })?;
        number[1].parse().ok().filter(|&n| n <= last_page)
    };
    let places: Vec<(usize, usize, Option<i64>)> = pages
        .iter()
        .enumerate()
        .flat_map(|(p, page)| {
            page.iter()
                .enumerate()
                .map(move |(i, line)| (p, i, entry(line)))
        })
        .collect();
    let mut drop = HashSet::new();
    let mut at = 0;
    while at < places.len() {
        let mut end = at;
        while places.get(end).is_some_and(|place| {
            place
                .2
                .is_some_and(|n| end == at || places[end - 1].2.is_some_and(|before| before <= n))
        }) {
            end += 1;
        }
        if end - at >= 3 {
            let heading = at.checked_sub(1).map(|i| places[i]).filter(|&(p, i, _)| {
                matches!(
                    pages[p][i].text().trim().to_lowercase().as_str(),
                    "contents" | "table of contents"
                )
            });
            drop.extend(
                places[at..end]
                    .iter()
                    .copied()
                    .chain(heading)
                    .map(|(p, i, _)| (p, i)),
            );
        }
        at = end.max(at + 1);
    }
    for (p, page) in pages.iter_mut().enumerate() {
        drop_lines(page, |i| drop.contains(&(p, i)));
    }
}

fn has_columns(pages: &[Vec<Line>]) -> bool {
    let total = pages.iter().map(Vec::len).sum::<usize>();
    let split = pages
        .iter()
        .flatten()
        .filter(|line| line.widest_gap > 1.8 && line.chars() > 20)
        .count();
    split >= 5 && split * 5 > total
}

fn page_margin(page: &[Line], body: f64) -> Option<f64> {
    let lines: Vec<&Line> = page.iter().filter(|l| is_body(l, body)).collect();
    let mut lefts: Vec<f64> = lines.iter().map(|l| l.left).collect();
    lefts.sort_by(f64::total_cmp);
    let enough = (lines.len() / 7).max(2);
    lefts.iter().copied().find(|&left| {
        lefts
            .iter()
            .filter(|&&other| (other - left).abs() < 2.)
            .count()
            >= enough
    })
}

fn measure(pages: &mut [Vec<Line>], body: f64, pitch: f64) -> Measures {
    let margins: Vec<Option<f64>> = pages.iter().map(|p| page_margin(p, body)).collect();
    let full: Vec<f64> = pages
        .iter()
        .zip(&margins)
        .filter(|(page, _)| page.len() >= 5)
        .filter_map(|(_, margin)| *margin)
        .collect();
    for (page, margin) in pages.iter_mut().zip(margins) {
        let least = page
            .iter()
            .map(|l| l.left)
            .min_by(f64::total_cmp)
            .unwrap_or(0.);
        let margin = if page.len() >= 5 { margin } else { None }.unwrap_or_else(|| {
            full.iter()
                .copied()
                .filter(|&m| m <= least + 2.)
                .min_by(|a, b| (a - least).abs().total_cmp(&(b - least).abs()))
                .unwrap_or(least)
        });
        let mut above: Option<f64> = None;
        for line in page.iter_mut() {
            line.indent = line.left - margin;
            line.gap = above.map_or(0., |y| (line.y - y) / pitch);
            above = Some(line.y);
        }
        let notes = page
            .iter()
            .rev()
            .take_while(|l| l.size < body * 0.92)
            .count();
        if notes < page.len() {
            let from = page.len() - notes;
            for line in &mut page[from..] {
                line.note = true;
            }
        }
    }
    let lines = || pages.iter().flatten().filter(|l| is_body(l, body));
    let mut widths: Vec<f64> = lines().map(Line::reach).collect();
    widths.sort_by(f64::total_cmp);
    let width = widths
        .get((widths.len() * 9 / 10).min(widths.len().saturating_sub(1)))
        .copied()
        .unwrap_or(0.);
    for page in pages.iter_mut() {
        let reaches = || page.iter().filter(|l| is_body(l, body)).map(Line::reach);
        let widest = reaches().fold(0., f64::max);
        let room = if reaches().count() >= 8 {
            width.min(widest)
        } else {
            width
        };
        for line in page {
            line.room = room;
        }
    }
    let lines = || pages.iter().flatten().filter(|l| is_body(l, body));
    let indented = lines()
        .filter(|l| l.indent > body * 0.7 && l.indent < body * 5. && l.gap < 1.25)
        .count();
    Measures {
        body,
        pitch,
        indents: indented * 25 > lines().count(),
    }
}

fn vocabulary(pages: &[Vec<Line>]) -> HashSet<String> {
    pages
        .iter()
        .flatten()
        .flat_map(|line| {
            line.text()
                .split_whitespace()
                .map(bare_word)
                .collect::<Vec<_>>()
        })
        .collect()
}

fn bare_word(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase()
}

fn ends_sentence(text: &str) -> bool {
    text.trim_end_matches(['"', '”', '’', '\'', ')', '»'])
        .ends_with(['.', '!', '?', '…', ':'])
}

fn ends_in_hyphen(text: &str) -> bool {
    let mut chars = text.chars().rev();
    matches!(chars.next(), Some('-' | '\u{2010}' | '\u{AD}'))
        && chars.next().is_some_and(char::is_alphabetic)
}

fn is_display(line: &Line, measures: &Measures) -> bool {
    line.size > measures.body * 1.1
}

fn starts_paragraph(current: &Paragraph, line: &Line, measures: &Measures) -> bool {
    let last = &current.last;
    let em = line.size;
    let (above, text) = (last.text(), line.text());
    let same_page = last.page == line.page;
    if (last.size - line.size).abs() > line.size * 0.08 {
        return true;
    }
    if BULLET.is_match(&text) || is_ornament(&above) || is_ornament(&text) {
        return true;
    }
    if is_display(line, measures) {
        let apart = line.gap * measures.pitch > em * 1.7;
        return !same_page || apart || LABEL.is_match(&above) || BARE_NUMBER.is_match(&above);
    }
    if same_page && line.gap > 1.25 {
        return true;
    }
    if LABEL.is_match(&above) || NAMED.is_match(&above) {
        return true;
    }
    if ends_in_hyphen(&above) && text.starts_with(char::is_lowercase) {
        return false;
    }
    if last.reach() + em * 0.5 + line.first_word < last.room {
        return true;
    }
    let hanging = BULLET.is_match(&current.first.text()) && line.indent > current.first.indent;
    if line.indent > em * 0.7 && !hanging {
        let block = (line.indent - last.indent).abs() < 1.5 && !ends_sentence(&above);
        return !block;
    }
    if last.indent > line.indent + em * 0.7 && current.lines > 1 {
        return true;
    }
    !same_page
        && !measures.indents
        && ends_sentence(&above)
        && !text.starts_with(char::is_lowercase)
}

fn paragraphs(
    pages: Vec<Vec<Line>>,
    measures: &Measures,
    words: &HashSet<String>,
) -> Vec<Paragraph> {
    let mut done: Vec<Paragraph> = Vec::new();
    let mut current: Option<Paragraph> = None;
    let mut notes: Vec<Line> = Vec::new();
    for line in pages.into_iter().flatten() {
        if line.note {
            notes.push(line);
            continue;
        }
        match &mut current {
            Some(paragraph) if !starts_paragraph(paragraph, &line, measures) => {
                join(paragraph, line, words);
            }
            _ => {
                done.extend(current.take());
                done.extend(note_paragraphs(&mut notes, words));
                current = Some(Paragraph::new(line));
            }
        }
    }
    done.extend(current);
    done.extend(note_paragraphs(&mut notes, words));
    done
}

fn note_paragraphs(notes: &mut Vec<Line>, words: &HashSet<String>) -> Vec<Paragraph> {
    let mut out: Vec<Paragraph> = Vec::new();
    for line in notes.drain(..) {
        let numbered = line
            .text()
            .starts_with(|c: char| c.is_ascii_digit() || "*†‡".contains(c));
        match out.last_mut() {
            Some(note) if !numbered && note.last.page == line.page => join(note, line, words),
            _ => out.push(Paragraph::new(line)),
        }
    }
    out
}

fn join(paragraph: &mut Paragraph, line: Line, words: &HashSet<String>) {
    let (above, below) = (paragraph.text(), line.text());
    if ends_in_hyphen(&above) && below.starts_with(char::is_alphabetic) {
        let head = above.split_whitespace().next_back().unwrap_or("");
        let head = head.trim_end_matches(['-', '\u{2010}', '\u{AD}']);
        let tail = below.split_whitespace().next().unwrap_or("");
        let whole = bare_word(&format!("{head}{tail}"));
        let hyphened = bare_word(&format!("{head}-{tail}"));
        let compound = !above.ends_with('\u{AD}')
            && (!below.starts_with(char::is_lowercase)
                || (words.contains(&hyphened) && !words.contains(&whole)));
        if !compound && let Some(last) = paragraph.runs.last_mut() {
            last.0.pop();
        }
    } else {
        let tight = above.ends_with(['—', '-', '\u{2010}'])
            && !above.ends_with(" —")
            && !above.ends_with(" -");
        if !tight {
            let style = |run: Option<&Run>| run.map(|r| (r.1, r.2));
            let same = style(paragraph.runs.last()) == style(line.runs.first());
            let (bold, italic) = style(line.runs.first())
                .filter(|_| same)
                .unwrap_or_default();
            paragraph.runs.push((" ".into(), bold, italic));
        }
    }
    paragraph.runs.extend(line.runs.iter().cloned());
    paragraph.last = line;
    paragraph.lines += 1;
}

fn could_head(paragraph: &Paragraph) -> bool {
    let text = paragraph.text();
    !paragraph.first.note
        && paragraph.lines <= 3
        && text.chars().count() <= 120
        && !is_ornament(&text)
}

fn heading_rank(paragraph: &Paragraph, above: bool, measures: &Measures) -> Option<Rank> {
    if !could_head(paragraph) {
        return None;
    }
    let text = paragraph.text();
    let line = &paragraph.first;
    let size = (line.size * 2.).round() as i64;
    let set_apart = !above || line.gap == 0. || line.gap > 1.4;
    let sentence = text.ends_with(['.', ',', ';', '!', '?', '"', '”', '’']);
    let worded = LABEL.is_match(&text)
        || NAMED.is_match(&text)
        || (LABELLED.is_match(&text) && !sentence && text.chars().count() <= 80);
    if worded {
        let kind = if PART.is_match(&text) { 0 } else { 1 };
        return Some(Rank(kind, -size, 0));
    }
    if line.size >= measures.body * 1.15 {
        return Some(Rank(1, -size, 0));
    }
    if !set_apart || paragraph.lines > 1 || line.size < measures.body * 0.92 {
        return None;
    }
    if BARE_NUMBER.is_match(&text) {
        return Some(Rank(1, -size, 0));
    }
    let bold = paragraph
        .runs
        .iter()
        .all(|run| run.1 || run.0.trim().is_empty());
    (bold && !sentence).then_some(Rank(1, -size, 1))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Rank(u8, i64, u8);

fn merge_labels(paragraphs: &mut Vec<Paragraph>, measures: &Measures) {
    let mut out: Vec<Paragraph> = Vec::new();
    for paragraph in paragraphs.drain(..) {
        let text = paragraph.text();
        if let Some(label) = out.last_mut()
            && !label.merged
            && label.first.page == paragraph.first.page
            && paragraph.first.gap < 5.
            && heading_rank(label, true, measures).is_some()
            && heading_rank(&paragraph, true, measures).is_some()
            && !LABELLED.is_match(&text)
            && !NAMED.is_match(&text)
            && !BARE_NUMBER.is_match(&text)
        {
            let number = label.text();
            let numbered = BARE_NUMBER.is_match(&number);
            if numbered || LABEL.is_match(&number) {
                let mark = if numbered { "." } else { ":" };
                let number = number.trim_end_matches(['.', ':']);
                label.runs = vec![(format!("{number}{mark} {text}"), false, false)];
                label.first.size = label.first.size.max(paragraph.first.size);
                label.last = paragraph.last;
                label.lines = 1;
                label.merged = true;
                continue;
            }
        }
        out.push(paragraph);
    }
    *paragraphs = out;
}

fn bare_title(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn bookmarked(paragraphs: &[Paragraph], bookmarks: &[Bookmark]) -> Option<HashMap<usize, Rank>> {
    let mut wanted: HashMap<String, Vec<u8>> = HashMap::new();
    for bookmark in bookmarks {
        let title = bare_title(&bookmark.title);
        if !title.is_empty() {
            wanted.entry(title).or_default().push(bookmark.level);
        }
    }
    let total: usize = wanted.values().map(Vec::len).sum();
    let titles: Vec<(usize, String)> = paragraphs
        .iter()
        .enumerate()
        .filter(|(_, p)| could_head(p))
        .map(|(i, p)| (i, bare_title(&p.text())))
        .collect();
    let mut ranks = HashMap::new();
    for (title, levels) in wanted {
        let mut matches: Vec<usize> = titles
            .iter()
            .filter(|(i, text)| *text == title || (paragraphs[*i].merged && text.ends_with(&title)))
            .map(|(i, _)| *i)
            .collect();
        matches.sort_by(|&a, &b| {
            let size = |i: usize| paragraphs[i].first.size;
            size(b).total_cmp(&size(a)).then(b.cmp(&a))
        });
        matches.truncate(levels.len());
        matches.sort_unstable();
        for (i, level) in matches.into_iter().zip(levels) {
            ranks.insert(i, Rank(level, 0, 0));
        }
    }
    (ranks.len() >= 2 && ranks.len() * 10 >= total * 6).then_some(ranks)
}

fn guessed(paragraphs: &[Paragraph], measures: &Measures) -> HashMap<usize, Rank> {
    paragraphs
        .iter()
        .enumerate()
        .filter_map(|(i, p)| Some((i, heading_rank(p, i > 0, measures)?)))
        .collect()
}

fn blocks(paragraphs: &[Paragraph], measures: &Measures, bookmarks: &[Bookmark]) -> Vec<DocBlock> {
    let marked = bookmarked(paragraphs, bookmarks);
    let from_bookmarks = marked.is_some();
    let mut ranks = marked.unwrap_or_else(|| guessed(paragraphs, measures));

    let mut titles: HashMap<Rank, HashSet<String>> = HashMap::new();
    for (&i, &rank) in &ranks {
        titles
            .entry(rank)
            .or_default()
            .insert(bare_title(&paragraphs[i].text()));
    }
    let chapters = titles
        .iter()
        .filter(|(_, texts)| texts.len() >= 2)
        .map(|(&rank, _)| rank)
        .min();
    let worded = |i: usize| {
        let text = paragraphs[i].text();
        paragraphs[i].merged || LABELLED.is_match(&text) || NAMED.is_match(&text)
    };
    let opening = match chapters {
        Some(chapters) => ranks
            .iter()
            .filter(|&(_, &rank)| rank == chapters)
            .map(|(&i, _)| i)
            .min(),
        None => (0..paragraphs.len()).find(|&i| ranks.contains_key(&i) && worded(i)),
    };
    let leading = (0..paragraphs.len())
        .take_while(|i| ranks.contains_key(i))
        .count();
    let mut front: Vec<usize> = ranks
        .iter()
        .filter(|&(&i, &rank)| {
            let lone = titles[&rank].len() < 2 && !worded(i);
            lone && i < opening.unwrap_or(leading)
        })
        .map(|(&i, _)| i)
        .collect();
    front.sort_unstable();
    let mut title = front.first().copied();
    if from_bookmarks && title.is_none() {
        title = (0..opening.unwrap_or(0))
            .filter(|&i| could_head(&paragraphs[i]) && is_display(&paragraphs[i].first, measures))
            .max_by(|&a, &b| {
                let size = |i: usize| paragraphs[i].first.size;
                size(a).total_cmp(&size(b)).then(b.cmp(&a))
            });
    }
    for i in front {
        ranks.remove(&i);
    }
    if let Some(chapters) = chapters {
        for (&i, rank) in &mut ranks {
            if *rank < chapters && titles[rank].len() < 2 && !worded(i) {
                *rank = chapters;
            }
        }
    }
    let mut levels: Vec<Rank> = ranks.values().copied().collect();
    levels.sort_unstable();
    levels.dedup();
    let level = |rank: &Rank| (levels.binary_search(rank).unwrap_or(0) + 1).min(6) as u8;

    let mut out: Vec<DocBlock> = Vec::new();
    for (i, paragraph) in paragraphs.iter().enumerate() {
        let text = paragraph.text();
        if title == Some(i) {
            out.push(DocBlock::Title(text));
        } else if let Some(rank) = ranks.get(&i) {
            out.push(DocBlock::Heading(level(rank), text));
        } else if is_ornament(&text) {
            let mark = text.chars().any(|c| "*#•·~⁂❦❧§✦◆♦-–—=_".contains(c));
            if mark && !matches!(out.last(), Some(DocBlock::Body(b)) if b == SCENE_BREAK) {
                out.push(DocBlock::Body(SCENE_BREAK.into()));
            }
        } else {
            let above = i.checked_sub(1).filter(|above| !ranks.contains_key(above));
            if above.is_some_and(|above| skips_a_line(&paragraphs[above], paragraph, measures)) {
                out.push(DocBlock::Body(SCENE_BREAK.into()));
            }
            out.push(DocBlock::Body(render(paragraph)));
        }
    }
    while matches!(out.last(), Some(DocBlock::Body(b)) if b == SCENE_BREAK) {
        out.pop();
    }
    out
}

fn skips_a_line(above: &Paragraph, below: &Paragraph, measures: &Measures) -> bool {
    let prose = |p: &Paragraph| is_body(&p.first, measures.body) && p.lines >= 2;
    measures.indents
        && above.last.page == below.first.page
        && (1.8..4.).contains(&below.first.gap)
        && !is_ornament(&above.text())
        && prose(above)
        && prose(below)
}

fn render(paragraph: &Paragraph) -> String {
    let runs = merge_runs(paragraph.runs.clone());
    let text: String = runs
        .iter()
        .map(|(text, bold, italic)| render_run(text, *bold, *italic))
        .collect();
    let text = text.trim();
    if BULLET.is_match(text) {
        return format!("- {}", BULLET.replace(text, ""));
    }
    match LINE_START.find(text) {
        Some(start) => {
            let at = start.end() - 1;
            format!("{}\\{}", &text[..at], &text[at..])
        }
        None => text.to_owned(),
    }
}
