//! The writing's typography: `.markdown` in app.css, which is Tailwind's
//! typography plugin (`prose prose-stone`) with the app's overrides and each
//! style flavour's. The numbers are the cascade's computed values, read in a
//! browser from the built CSS, as ems of the writing's text size.

use gpui::{FontWeight, Hsla, Rgba, rgb};

use crate::theme::{self, Appearance, Flavour, Theme};
use crate::ui::mix;

/// Stone, the typography plugin's grey (`prose-stone`), for the colours the
/// app leaves to it.
fn stone(light: u32, dark: u32, appearance: Appearance) -> Hsla {
    rgb(match appearance {
        Appearance::Light => light,
        Appearance::Dark => dark,
    })
    .into()
}

fn hsla(color: Rgba) -> Hsla {
    color.into()
}

/// One heading level's metrics.
pub struct Heading {
    /// Size, in ems of the text around it.
    pub scale: f32,
    /// Line height, in ems of the heading's own size.
    pub line_height: f32,
    /// Margins, in ems of the heading's own size.
    pub top: f32,
    pub bottom: f32,
    pub weight: FontWeight,
    pub family: &'static str,
    pub color: Hsla,
}

/// How a blockquote is set.
pub struct Quote {
    /// Size, in ems of the text around it.
    pub scale: f32,
    pub color: Hsla,
    pub italic: bool,
    /// The rule down its left side: width and colour.
    pub rule: Option<(f32, Hsla)>,
    pub background: Option<Hsla>,
    /// Padding: above and below, and on the left, in ems of its size.
    pub pad_y: f32,
    pub pad_left: f32,
}

pub struct Prose {
    pub size: f32,
    pub leading: f32,
    pub flavour: Flavour,
    pub indented: bool,
    pub body: Hsla,
    /// Bold text and inline code (`--tw-prose-bold`, `--tw-prose-code`).
    pub strong: Hsla,
    pub link: Hsla,
    pub link_line: Hsla,
    pub code_bg: Hsla,
    /// Inline code's size, in ems of the text around it.
    pub code_scale: f32,
    pub pre_text: Hsla,
    pub pre_bg: Hsla,
    pub pre_border: Hsla,
    pub bullet: Hsla,
    pub counter: Hsla,
    pub rule: Hsla,
    pub selection: Hsla,
    /// Find's matches, and the one being looked at.
    pub found: Hsla,
    pub found_current: Hsla,
    /// Spellcheck's squiggle.
    pub misspelled: Hsla,
    pub selection_text: Hsla,
    pub ornament: Hsla,
    pub checkbox: Hsla,
    pub checked: Hsla,
    pub checkmark: Hsla,
    pub quote: Quote,
    headings: [Heading; 6],
}

impl Prose {
    pub fn new(theme: &Theme) -> Self {
        let c = theme.colors();
        let a = theme.appearance;
        let paper = theme.flavour == Flavour::Paper;
        let technical = theme.flavour == Flavour::Technical;
        // `--tw-prose-headings` / `-bold` / `-code`: stone-900, white inverted.
        let ink = if paper {
            hsla(c.paper_ink)
        } else {
            stone(0x1c1917, 0xffffff, a)
        };
        let minor = hsla(c.muted_foreground);
        // `prose-headings:font-normal`, h3 and below semibold; Minimal sets
        // every level medium, Technical semibold.
        let weight = |level: usize| match theme.flavour {
            Flavour::Minimal => FontWeight::MEDIUM,
            Flavour::Technical => FontWeight::SEMIBOLD,
            Flavour::Paper | Flavour::Classic if level <= 2 => FontWeight::NORMAL,
            _ => FontWeight::SEMIBOLD,
        };
        // Paper sets h1–h4 in its display face.
        let family = |level: usize| {
            if paper && level <= 4 {
                theme::DISPLAY
            } else {
                theme::SERIF
            }
        };
        let heading = |level: usize, scale, line_height, top, bottom| Heading {
            scale,
            line_height,
            top,
            bottom,
            weight: weight(level),
            family: family(level),
            color: if level <= 4 { ink } else { minor },
        };
        let foreground = hsla(c.foreground);
        let quote = if paper {
            Quote {
                scale: 1.05,
                color: hsla(c.paper_body),
                italic: true,
                rule: None,
                background: None,
                pad_y: 0.25,
                pad_left: 0.,
            }
        } else if technical {
            Quote {
                scale: 1.,
                color: mix(foreground, 80.),
                italic: false,
                rule: Some((3., hsla(c.primary))),
                background: Some(hsla(c.muted)),
                pad_y: 0.5,
                pad_left: 1.5,
            }
        } else {
            Quote {
                scale: 1.,
                color: mix(foreground, 80.),
                italic: true,
                rule: Some((1., mix(foreground, 30.))),
                background: None,
                pad_y: 0.25,
                pad_left: 1.5,
            }
        };
        let (bullet, counter) = if paper {
            (hsla(c.paper_meta), hsla(c.paper_meta))
        } else {
            (stone(0xd6d3d1, 0x57534d, a), stone(0x79716b, 0xa6a09b, a))
        };
        Self {
            size: theme.font_size,
            leading: theme.layout().writer_prose_leading,
            flavour: theme.flavour,
            indented: theme.indented,
            body: hsla(if paper {
                c.paper_body
            } else {
                c.reading_foreground
            }),
            strong: ink,
            link: foreground,
            link_line: hsla(c.border),
            code_bg: if paper {
                mix(c.paper_rule.into(), 45.)
            } else {
                mix(c.muted.into(), 30.)
            },
            code_scale: if technical { 0.875 } else { 0.9 },
            // `--tw-prose-pre-code`, meant for a dark block; the app's
            // `prose-pre:bg-muted/10` lightens the block but not the text.
            pre_text: stone(0xe7e5e4, 0xd6d3d1, a),
            pre_bg: mix(c.muted.into(), 10.),
            pre_border: mix(c.border.into(), 40.),
            bullet,
            counter,
            rule: if paper {
                hsla(c.paper_rule)
            } else {
                mix(c.border.into(), 60.)
            },
            selection: hsla(if paper { c.paper_selection } else { c.primary }),
            found: hsla(c.warning).opacity(0.28),
            found_current: hsla(c.warning).opacity(0.6),
            misspelled: hsla(c.destructive).opacity(0.8),
            selection_text: hsla(if paper {
                c.paper_ink
            } else {
                c.primary_foreground
            }),
            ornament: hsla(c.paper_ornament),
            checkbox: hsla(c.border),
            checked: hsla(c.primary),
            checkmark: hsla(c.primary_foreground),
            quote,
            headings: [
                heading(1, 1.5, 1.1111, 1.25, 0.6),
                heading(2, 1.25, 1.3333, 1., 0.5),
                heading(3, 1., 1.6, 1., 0.5),
                heading(4, 0.9, 1.5, 1., 0.5),
                heading(5, 0.85, 1.75, 1., 0.5),
                heading(6, 0.8, 1.75, 1., 0.5),
            ],
        }
    }

    pub fn heading(&self, level: u8) -> &Heading {
        &self.headings[(level.clamp(1, 6) - 1) as usize]
    }

    pub fn paper(&self) -> bool {
        self.flavour == Flavour::Paper
    }
}

/// Block spacing, in ems of the text around the block.
pub const PARAGRAPH_GAP: f32 = 1.25;
pub const LIST_GAP: f32 = 1.25;
pub const QUOTE_GAP: f32 = 1.25;
pub const ITEM_GAP: f32 = 0.375;
/// A list's indent, and its items' own padding inside that.
pub const LIST_INDENT: f32 = 2.;
pub const ITEM_PAD: f32 = 0.375;
pub const RULE_GAP: f32 = 2.5;
/// Code blocks: size, line height and padding, in ems; corner radius in px.
pub const PRE_SCALE: f32 = 0.875;
pub const PRE_LEADING: f32 = 1.7143;
pub const PRE_PAD: f32 = 1.25;
pub const PRE_GAP: f32 = 1.25;
pub const PRE_RADIUS: f32 = 12.;
/// Manuscript paragraphs' first-line indent, 1.6em, as Source Serif's en
/// and thin spaces (½ + ½ + ½ + ⅛ em): GPUI has no `text-indent`.
pub const INDENT: &str = "\u{2002}\u{2002}\u{2002}\u{2009}";
