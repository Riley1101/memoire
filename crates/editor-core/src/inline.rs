//! Inline content: the text inside a paragraph, heading, table cell or list
//! paragraph.
//!
//! Markdown nests inline markup (`**bold _and italic_**`), but nesting is a
//! spelling of the source, not a property of the text: what the writer sees is
//! a run of characters carrying a set of marks. Inline content here is
//! therefore a **flat list of runs**, not a tree.
//!
//! That choice is what makes editing cheap and correct:
//!
//! * inserting or deleting at an offset touches at most two runs;
//! * toggling bold over a selection is a mark-set change on the runs it
//!   covers, with no tree to rebuild;
//! * "is the selection bold?" is a scan, not a walk up ancestors;
//! * two spellings of the same text (`**a**b**c**` and `**a**` + `b` +
//!   `**c**`) normalise to the same content, so round-tripping is stable.
//!
//! The Markdown serializer (Phase 3) rebuilds nesting on the way out.
//!
//! # Offsets
//!
//! Offsets count **Unicode scalar values** (Rust `char`s), not bytes and not
//! UTF-16 code units. Atoms — an inline image, a hard break — count as one.
//! Bytes would put positions inside multi-byte characters; UTF-16 would bake
//! one platform's text encoding into the engine. A UI converts at the
//! boundary, where its own units are known.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MarkSet(pub u8);

impl MarkSet {
    pub const NONE: MarkSet = MarkSet(0);
    pub const BOLD: MarkSet = MarkSet(1 << 0);
    pub const ITALIC: MarkSet = MarkSet(1 << 1);
    pub const CODE: MarkSet = MarkSet(1 << 2);
    pub const STRIKE: MarkSet = MarkSet(1 << 3);

    pub fn contains(self, other: MarkSet) -> bool {
        other.0 != 0 && self.0 & other.0 == other.0
    }

    pub fn with(self, other: MarkSet) -> MarkSet {
        MarkSet(self.0 | other.0)
    }

    pub fn without(self, other: MarkSet) -> MarkSet {
        MarkSet(self.0 & !other.0)
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl Link {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            title: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageNode {
    pub source: String,
    #[serde(default)]
    pub alt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u8>,
}

impl ImageNode {
    pub fn new(source: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            alt: String::new(),
            title: None,
            width: None,
        }
    }
}

pub fn split_width(alt: &str) -> (&str, Option<u8>) {
    let width = alt.rsplit_once('|').and_then(|(text, size)| {
        let percent: u8 = size.trim().strip_suffix('%')?.trim_end().parse().ok()?;
        (1..=100)
            .contains(&percent)
            .then_some((text.trim_end(), percent))
    });
    match width {
        Some((text, percent)) => (text, Some(percent)),
        None => (alt, None),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Inline {
    Text {
        text: String,
        #[serde(default)]
        marks: MarkSet,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        link: Option<Link>,
    },
    Image(ImageNode),
    Html(String),
    HardBreak,
}

pub fn is_line_break(html: &str) -> bool {
    let mut tags = html.split_whitespace().collect::<String>();
    tags.make_ascii_lowercase();
    !tags.is_empty() && tags.replace("<br/>", "").replace("<br>", "").is_empty()
}

impl Inline {
    pub fn text(text: impl Into<String>) -> Self {
        Inline::Text {
            text: text.into(),
            marks: MarkSet::NONE,
            link: None,
        }
    }

    pub fn marked(text: impl Into<String>, marks: MarkSet) -> Self {
        Inline::Text {
            text: text.into(),
            marks,
            link: None,
        }
    }

    pub fn link(text: impl Into<String>, url: impl Into<String>) -> Self {
        Inline::Text {
            text: text.into(),
            marks: MarkSet::NONE,
            link: Some(Link::new(url)),
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Inline::Text { text, .. } => text.chars().count(),
            Inline::Image(_) | Inline::Html(_) | Inline::HardBreak => 1,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn marks(&self) -> MarkSet {
        match self {
            Inline::Text { marks, .. } => *marks,
            _ => MarkSet::NONE,
        }
    }

    fn write_plain_text(&self, out: &mut String) {
        match self {
            Inline::Text { text, .. } => out.push_str(text),
            Inline::Image(image) => out.push_str(&image.alt),
            Inline::Html(_) => {}
            Inline::HardBreak => out.push('\n'),
        }
    }

    fn slice(&self, start: usize, end: usize) -> Option<Inline> {
        match self {
            Inline::Text { text, marks, link } => {
                let taken: String = text.chars().skip(start).take(end - start).collect();
                (!taken.is_empty()).then(|| Inline::Text {
                    text: taken,
                    marks: *marks,
                    link: link.clone(),
                })
            }
            atom => (start == 0 && end == 1).then(|| atom.clone()),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct InlineContent(Vec<Inline>);

impl InlineContent {
    pub fn new(pieces: Vec<Inline>) -> Self {
        let mut content = Self(pieces);
        content.normalize();
        content
    }

    pub fn empty() -> Self {
        Self(Vec::new())
    }

    pub fn from_text(text: impl Into<String>) -> Self {
        Self::new(vec![Inline::text(text)])
    }

    pub fn pieces(&self) -> &[Inline] {
        &self.0
    }

    pub fn len(&self) -> usize {
        self.0.iter().map(Inline::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for piece in &self.0 {
            piece.write_plain_text(&mut out);
        }
        out
    }

    pub fn offset_text(&self) -> String {
        let mut out = String::new();
        for piece in &self.0 {
            match piece {
                Inline::Text { text, .. } => out.push_str(text),
                _ => out.push('\u{FFFC}'),
            }
        }
        out
    }

    fn normalize(&mut self) {
        let mut out: Vec<Inline> = Vec::with_capacity(self.0.len());
        for piece in self.0.drain(..) {
            if piece.is_empty() {
                continue;
            }
            match (out.last_mut(), &piece) {
                (
                    Some(Inline::Text {
                        text: prev,
                        marks: pm,
                        link: pl,
                    }),
                    Inline::Text { text, marks, link },
                ) if pm == marks && pl == link => prev.push_str(text),
                _ => out.push(piece),
            }
        }
        self.0 = out;
    }

    pub fn slice(&self, start: usize, end: usize) -> InlineContent {
        let len = self.len();
        let (start, end) = (start.min(len), end.min(len));
        if start >= end {
            return Self::empty();
        }

        let mut out = Vec::new();
        let mut at = 0;
        for piece in &self.0 {
            let piece_len = piece.len();
            let piece_end = at + piece_len;
            if piece_end > start && at < end {
                let from = start.saturating_sub(at);
                let to = (end - at).min(piece_len);
                if let Some(part) = piece.slice(from, to) {
                    out.push(part);
                }
            }
            at = piece_end;
            if at >= end {
                break;
            }
        }
        Self::new(out)
    }

    pub fn replace_range(
        &mut self,
        start: usize,
        end: usize,
        content: InlineContent,
    ) -> InlineContent {
        let len = self.len();
        let (start, end) = (start.min(len), end.min(len));
        let (start, end) = (start.min(end), end.max(start));

        let removed = self.slice(start, end);
        let mut pieces = self.slice(0, start).0;
        pieces.extend(content.0);
        pieces.extend(self.slice(end, len).0);
        *self = Self::new(pieces);
        removed
    }

    pub fn has_mark_throughout(&self, start: usize, end: usize, mark: MarkSet) -> bool {
        let slice = self.slice(start, end);
        let runs: Vec<&Inline> = slice
            .0
            .iter()
            .filter(|p| matches!(p, Inline::Text { .. }))
            .collect();
        !runs.is_empty() && runs.iter().all(|p| p.marks().contains(mark))
    }

    pub fn apply_marks(&mut self, start: usize, end: usize, add: MarkSet, remove: MarkSet) {
        let mut middle = self.slice(start, end);
        for piece in middle.0.iter_mut() {
            if let Inline::Text { marks, .. } = piece {
                *marks = marks.with(add).without(remove);
            }
        }
        self.replace_range(start, end, middle);
    }

    pub fn apply_link(&mut self, start: usize, end: usize, link: Option<Link>) {
        let mut middle = self.slice(start, end);
        for piece in middle.0.iter_mut() {
            if let Inline::Text { link: slot, .. } = piece {
                *slot = link.clone();
            }
        }
        self.replace_range(start, end, middle);
    }

    pub(crate) fn relink(&mut self, follow: &dyn Fn(&str) -> Option<String>) -> bool {
        let mut changed = false;
        for piece in &mut self.0 {
            if let Inline::Text {
                link: Some(link), ..
            } = piece
                && let Some(url) = follow(&link.url)
            {
                link.url = url;
                changed = true;
            }
        }
        if changed {
            self.normalize();
        }
        changed
    }

    pub fn link_at(&self, offset: usize) -> Option<&Link> {
        let mut at = 0;
        for piece in &self.0 {
            let end = at + piece.len();
            if offset < end || (offset == end && offset == self.len()) {
                if let Inline::Text { link, .. } = piece {
                    return link.as_ref();
                }
                return None;
            }
            at = end;
        }
        None
    }

    pub fn link_spanning(&self, offset: usize) -> Option<&Link> {
        if offset == 0 || offset >= self.len() {
            return None;
        }
        let mut at = 0;
        for piece in &self.0 {
            let end = at + piece.len();
            if offset > at && offset < end {
                return match piece {
                    Inline::Text { link, .. } => link.as_ref(),
                    _ => None,
                };
            }
            at = end;
        }
        None
    }

    pub fn marks_at(&self, offset: usize) -> MarkSet {
        if offset == 0 {
            return self.0.first().map(Inline::marks).unwrap_or(MarkSet::NONE);
        }
        let mut at = 0;
        for piece in &self.0 {
            let end = at + piece.len();
            if offset <= end {
                return piece.marks();
            }
            at = end;
        }
        MarkSet::NONE
    }
}

impl From<&str> for InlineContent {
    fn from(text: &str) -> Self {
        Self::from_text(text)
    }
}
