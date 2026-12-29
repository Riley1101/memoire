//! Reads the text of a PDF for import. A PDF only says where each glyph
//! goes, so this collects the glyphs of every page with their place, size and
//! style, and `layout` works the paragraphs, headings and scene breaks out of
//! them. Pictures and scanned pages have no text to read: they are counted, so
//! the import can say what was left out.

mod layout;

use crate::error::ImportError;
use crate::import::DocBlock;
use hayro_interpret::font::Glyph;
use hayro_interpret::hayro_cmap::BfString;
use hayro_interpret::hayro_syntax::object::{Dict, Name, String as PdfString};
use hayro_interpret::hayro_syntax::page::Page;
use hayro_interpret::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro_interpret::{
    BlendMode, CacheKey, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache,
    InterpreterSettings, Paint, PathDrawMode, SoftMask, TransformExt, interpret_page,
};
use kurbo::{Affine, BezPath, Point, Rect};
use layout::{Bookmark, PlacedGlyph};
use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};

const MAX_BOOKMARKS: usize = 5000;
const MAX_BOOKMARK_DEPTH: u8 = 6;

pub(crate) struct PdfText {
    pub blocks: Vec<DocBlock>,
    pub warnings: Vec<String>,
}

pub(crate) fn read_pdf(bytes: Vec<u8>, name: &str) -> Result<PdfText, ImportError> {
    catch_unwind(AssertUnwindSafe(|| extract(bytes, name)))
        .unwrap_or_else(|_| Err(ImportError::Pdf(name.to_owned())))
}

fn extract(bytes: Vec<u8>, name: &str) -> Result<PdfText, ImportError> {
    let pdf = Pdf::new(bytes).map_err(|error| match error {
        LoadPdfError::Decryption(DecryptionError::PasswordProtected) => {
            ImportError::PdfLocked(name.to_owned())
        }
        LoadPdfError::Decryption(_) | LoadPdfError::Invalid => ImportError::Pdf(name.to_owned()),
    })?;

    let cache = InterpreterCache::new();
    let settings = InterpreterSettings {
        render_annotations: false,
        ..Default::default()
    };
    let mut styles = HashMap::new();
    let mut pages = Vec::new();
    let mut pictures = 0;
    let mut empty_pages = 0;
    let (mut readable, mut unreadable) = (0, 0);
    for page in pdf.pages().iter() {
        name_fonts(page, &mut styles);
        let (width, height) = page.render_dimensions();
        let (width, height) = (f64::from(width), f64::from(height));
        let mut context = Context::new(
            page.initial_transform(true).to_kurbo(),
            Rect::new(0., 0., width, height),
            &cache,
            pdf.xref(),
            settings.clone(),
        );
        let mut reader = PageReader {
            styles: &mut styles,
            glyphs: Vec::new(),
            unreadable: 0,
            pictures: 0,
            scanned: false,
            area: width * height,
        };
        interpret_page(page, &mut context, &mut reader);
        let has_text = reader.glyphs.iter().any(|g| !g.text.trim().is_empty());
        if !has_text && (reader.scanned || reader.pictures > 0) {
            empty_pages += 1;
        } else {
            pictures += reader.pictures;
        }
        readable += reader.glyphs.len() - reader.unreadable;
        unreadable += reader.unreadable;
        pages.push(reader.glyphs);
    }

    if readable + unreadable == 0 {
        return Err(ImportError::PdfNoText(name.to_owned()));
    }
    if unreadable > readable {
        return Err(ImportError::PdfGarbled(name.to_owned()));
    }

    let layout = layout::rebuild(pages, &bookmarks(&pdf));
    if layout.blocks.is_empty() {
        return Err(ImportError::PdfNoText(name.to_owned()));
    }
    let caveats = Caveats {
        columns: layout.columns,
        unreadable,
        empty_pages,
        pictures,
    };
    Ok(PdfText {
        blocks: layout.blocks,
        warnings: caveats.warnings(name),
    })
}

struct Caveats {
    columns: bool,
    unreadable: usize,
    empty_pages: usize,
    pictures: usize,
}

impl Caveats {
    fn warnings(&self, name: &str) -> Vec<String> {
        let one = |n: usize, one: &'static str, many: &'static str| if n == 1 { one } else { many };
        let mut warnings = vec![format!(
            "{name}: a PDF doesn't say where paragraphs and headings are, so they were worked out from the page. Check them against the original."
        )];
        if self.columns {
            warnings.push(format!(
                "{name}: some pages look like they have columns or tables. Their text may be out of order."
            ));
        }
        match self.unreadable {
            0 => {}
            n => warnings.push(format!(
                "{name}: {n} {} couldn't be read, and {} marked with \u{FFFD}.",
                one(n, "character", "characters"),
                one(n, "is", "are"),
            )),
        }
        match self.empty_pages {
            0 => {}
            n => warnings.push(format!(
                "{name}: {n} {} only a picture, such as a scan, and {} left out.",
                one(n, "page is", "pages are"),
                one(n, "was", "were"),
            )),
        }
        match self.pictures {
            0 => {}
            n => warnings.push(format!(
                "{name}: {n} {} left out.",
                one(n, "picture was", "pictures were"),
            )),
        }
        warnings
    }
}

#[derive(Clone, Copy, Default)]
struct Style {
    bold: bool,
    italic: bool,
}

impl Style {
    fn from_name(name: &str) -> Self {
        let name = name.to_lowercase();
        let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
        Self {
            bold: has(&["bold", "black", "heavy", "cmbx"]),
            italic: has(&["italic", "oblique", "cmti", "slanted"]),
        }
    }
}

fn name_fonts(page: &Page<'_>, styles: &mut HashMap<u128, Style>) {
    let fonts = &page.resources().fonts;
    for key in fonts.keys() {
        if let Some(font) = fonts.get::<Dict<'_>>(&*key)
            && let Some(base) = font.get::<Name<'_>>("BaseFont")
        {
            styles
                .entry(font.cache_key())
                .or_insert_with(|| Style::from_name(&String::from_utf8_lossy(&base)));
        }
    }
}

struct PageReader<'s> {
    styles: &'s mut HashMap<u128, Style>,
    glyphs: Vec<PlacedGlyph>,
    unreadable: usize,
    pictures: usize,
    scanned: bool,
    area: f64,
}

impl PageReader<'_> {
    fn style(&mut self, glyph: &Glyph<'_>) -> Style {
        let Glyph::Outline(glyph) = glyph else {
            return Style::default();
        };
        *self
            .styles
            .entry(glyph.font_cache_key())
            .or_insert_with(|| {
                glyph.font_data().map_or_else(Style::default, |font| {
                    let named = Style::from_name(font.postscript_name.as_deref().unwrap_or(""));
                    Style {
                        bold: named.bold || font.weight.is_some_and(|weight| weight >= 600),
                        italic: named.italic || font.is_italic,
                    }
                })
            })
    }
}

fn plain_text(glyph: &Glyph<'_>) -> Option<String> {
    let text = match glyph.as_unicode() {
        Some(BfString::Char(c)) => c.to_string(),
        Some(BfString::String(s)) => s,
        None => {
            let blank = matches!(glyph, Glyph::Outline(g) if g.outline().elements().is_empty());
            return blank.then(|| " ".to_owned());
        }
    };
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\u{FB00}' => out.push_str("ff"),
            '\u{FB01}' => out.push_str("fi"),
            '\u{FB02}' => out.push_str("fl"),
            '\u{FB03}' => out.push_str("ffi"),
            '\u{FB04}' => out.push_str("ffl"),
            '\u{FB05}' | '\u{FB06}' => out.push_str("st"),
            '\u{F0B7}' => out.push('•'),
            '\u{FFFD}' | '\u{E000}'..='\u{F8FF}' | '\u{F0000}'.. => return None,
            '\u{200B}' | '\u{FEFF}' => {}
            c if c.is_whitespace() => out.push(' '),
            c if c.is_control() => return None,
            c => out.push(c),
        }
    }
    Some(out)
}

impl<'a> Device<'a> for PageReader<'_> {
    fn draw_glyph(
        &mut self,
        glyph: &Glyph<'a>,
        transform: Affine,
        glyph_transform: Affine,
        _: &Paint<'a>,
        _: &GlyphDrawMode,
    ) {
        let place = transform * glyph_transform;
        let origin = place * Point::ZERO;
        let up = place * Point::new(0., 1000.) - origin;
        let along = place * Point::new(1000., 0.) - origin;
        let size = up.hypot();
        let upright = along.x > 0. && along.y.abs() < along.x * 0.05;
        if !upright || !size.is_finite() || size < 1. || !origin.is_finite() {
            return;
        }
        let text = plain_text(glyph);
        self.unreadable += usize::from(text.is_none());
        let text = text.unwrap_or_else(|| "\u{FFFD}".to_owned());
        if text.is_empty() {
            return;
        }
        let advance = match glyph {
            Glyph::Outline(glyph) => glyph.advance_width(),
            Glyph::Type3(_) => None,
        };
        let style = self.style(glyph);
        self.glyphs.push(PlacedGlyph {
            text,
            x: origin.x,
            end: origin.x + along.x * f64::from(advance.unwrap_or(500.)) / 1000.,
            y: origin.y,
            size,
            bold: style.bold,
            italic: style.italic,
        });
    }

    fn draw_image(&mut self, image: Image<'a, '_>, transform: Affine) {
        let (width, height) = (f64::from(image.width()), f64::from(image.height()));
        let area = (transform.determinant() * width * height).abs();
        if area > self.area * 0.6 {
            self.scanned = true;
        } else if area > self.area * 0.005 {
            self.pictures += 1;
        }
    }

    fn set_soft_mask(&mut self, _: Option<SoftMask<'a>>) {}
    fn set_blend_mode(&mut self, _: BlendMode) {}
    fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'a>, _: &PathDrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

fn bookmarks(pdf: &Pdf) -> Vec<Bookmark> {
    let mut found = Vec::new();
    let first = pdf
        .xref()
        .get::<Dict<'_>>(pdf.xref().root_id())
        .and_then(|catalog| catalog.get::<Dict<'_>>("Outlines"))
        .and_then(|outlines| outlines.get::<Dict<'_>>("First"));
    let mut pending: Vec<(Dict<'_>, u8)> = first.map(|item| (item, 1)).into_iter().collect();
    let mut seen = HashSet::new();
    while let Some((item, level)) = pending.pop() {
        if found.len() >= MAX_BOOKMARKS || !seen.insert(item.data().as_ptr()) {
            continue;
        }
        if let Some(title) = item.get::<PdfString<'_>>("Title") {
            found.push(Bookmark {
                level,
                title: decode_text(title.as_bytes()),
            });
        }
        if let Some(next) = item.get::<Dict<'_>>("Next") {
            pending.push((next, level));
        }
        if level < MAX_BOOKMARK_DEPTH
            && let Some(child) = item.get::<Dict<'_>>("First")
        {
            pending.push((child, level + 1));
        }
    }
    found
}

fn decode_text(bytes: &[u8]) -> String {
    let wide = |order: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| order(pair))
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFE, 0xFF, ..] => wide(u16::from_be_bytes),
        [0xFF, 0xFE, ..] => wide(u16::from_le_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => bytes.iter().map(|&b| char::from(b)).collect(),
    }
}

#[cfg(test)]
mod tests;
