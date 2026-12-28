//! The writing's typography: sizes, weights, margins and colours for each
//! kind of block, per style flavour. The numbers are those 0.3's stylesheet
//! computed (Tailwind's typography plugin with the app's overrides), kept as
//! ems of the writing's text size so a writing looks as it did. Headings have
//! moved on from 0.3: each flavour ranks them in the manner of its title.

use gpui::{FontWeight, Hsla, Rgba, rgb};

use crate::theme::{self, Appearance, Flavour, Theme};
use crate::ui::mix;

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

pub struct Heading {
    pub scale: f32,
    pub line_height: f32,
    pub top: f32,
    pub bottom: f32,
    pub weight: FontWeight,
    pub family: &'static str,
    pub italic: bool,
    pub centred: bool,
    pub color: Hsla,
}

pub struct Quote {
    pub scale: f32,
    pub color: Hsla,
    pub italic: bool,
    pub rule: Option<(f32, Hsla)>,
    pub background: Option<Hsla>,
    pub pad_y: f32,
    pub pad_left: f32,
}

pub struct Prose {
    pub size: f32,
    pub leading: f32,
    pub flavour: Flavour,
    pub indented: bool,
    pub body: Hsla,
    pub strong: Hsla,
    pub link: Hsla,
    pub link_line: Hsla,
    pub code_bg: Hsla,
    pub code_scale: f32,
    pub pre_text: Hsla,
    pub pre_bg: Hsla,
    pub pre_border: Hsla,
    pub bullet: Hsla,
    pub counter: Hsla,
    pub rule: Hsla,
    pub selection: Hsla,
    pub found: Hsla,
    pub found_current: Hsla,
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
        let ink = if paper {
            hsla(c.paper_ink)
        } else {
            stone(0x1c1917, 0xffffff, a)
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
            headings: headings(theme.flavour, ink, hsla(c.muted_foreground)),
        }
    }

    pub fn heading(&self, level: u8) -> &Heading {
        &self.headings[(level.clamp(1, 6) - 1) as usize]
    }

    pub fn paper(&self) -> bool {
        self.flavour == Flavour::Paper
    }
}

fn headings(flavour: Flavour, ink: Hsla, minor: Hsla) -> [Heading; 6] {
    use FontWeight as W;
    let paper = flavour == Flavour::Paper;
    let heading = |family, weight, scale, line_height, top, bottom| Heading {
        scale,
        line_height,
        top,
        bottom,
        weight,
        family,
        italic: false,
        centred: paper,
        color: ink,
    };
    let italic = |scale, line_height, top, bottom| Heading {
        italic: true,
        ..heading(theme::SERIF, W::NORMAL, scale, line_height, top, bottom)
    };
    let [first, second, third] = match flavour {
        Flavour::Paper => [
            heading(theme::DISPLAY, W::NORMAL, 1.55, 1.25, 1.8, 0.75),
            heading(theme::DISPLAY, W::NORMAL, 1.25, 1.3, 1.6, 0.65),
            italic(1.05, 1.6, 1.5, 0.5),
        ],
        Flavour::Classic => [
            italic(1.65, 1.25, 1.45, 0.4),
            italic(1.35, 1.35, 1.4, 0.4),
            italic(1.15, 1.5, 1.35, 0.3),
        ],
        Flavour::Minimal => [
            heading(theme::SERIF, W::SEMIBOLD, 1.25, 1.35, 1.8, 0.45),
            heading(theme::SERIF, W::SEMIBOLD, 1.05, 1.5, 1.7, 0.4),
            italic(1., 1.6, 1.55, 0.35),
        ],
        Flavour::Technical => [
            heading(theme::SANS, W::BOLD, 1.25, 1.3, 1.9, 0.45),
            heading(theme::SANS, W::BOLD, 1.05, 1.45, 1.8, 0.4),
            heading(theme::SANS, W::SEMIBOLD, 0.9, 1.6, 1.7, 0.35),
        ],
    };
    let family = if flavour == Flavour::Technical {
        theme::SANS
    } else {
        theme::SERIF
    };
    let small = |scale, line_height, color| Heading {
        color,
        ..heading(family, W::SEMIBOLD, scale, line_height, 1.4, 0.5)
    };
    [
        first,
        second,
        third,
        small(0.85, 1.6, ink),
        small(0.8, 1.75, minor),
        small(0.75, 1.75, minor),
    ]
}

pub const PARAGRAPH_GAP: f32 = 1.25;
pub const LIST_GAP: f32 = 1.25;
pub const QUOTE_GAP: f32 = 1.25;
pub const ITEM_GAP: f32 = 0.375;
pub const LIST_INDENT: f32 = 2.;
pub const ITEM_PAD: f32 = 0.375;
pub const RULE_GAP: f32 = 2.5;
pub const PRE_SCALE: f32 = 0.875;
pub const PRE_LEADING: f32 = 1.7143;
pub const PRE_PAD: f32 = 1.25;
pub const PRE_GAP: f32 = 1.25;
pub const PRE_RADIUS: f32 = 12.;
pub const INDENT: &str = "\u{2002}\u{2002}\u{2002}\u{2009}";
