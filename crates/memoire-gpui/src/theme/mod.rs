//! The Svelte app's design tokens, for drawing the same UI. `tokens.rs` is
//! generated from `src/app.css` by `scripts/gpui-tokens`, so the two can't
//! drift apart while both apps exist.

mod tokens;

use gpui::{App, BoxShadow, Global, Hsla, Rgba, WindowAppearance, point, px};

use crate::store::Store;

pub use tokens::{Colors, Layout};

/// The CSS's `--font-serif` and `--font-sans` families, as bundled.
pub const SERIF: &str = "Source Serif 4";
pub const SANS: &str = "Public Sans";

/// Light or dark, as the Svelte app's `.dark` class.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Appearance {
    #[default]
    Light,
    Dark,
}

/// The accent palette, as the Svelte app's `.theme-*` classes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Palette {
    #[default]
    Default,
    Zinc,
    Slate,
    Rose,
    Blue,
    Green,
    Violet,
}

/// The reading style, as the Svelte app's `.style-*` classes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Flavour {
    #[default]
    Paper,
    /// "Classic" in Settings; `style-default` in the CSS.
    Classic,
    Minimal,
    Technical,
}

/// Spacing and text size, as the Svelte app's `.density-*` classes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Density {
    #[default]
    Default,
    Compact,
}

/// One layer of a CSS `box-shadow`.
// Read once the writing surface's shadow is drawn.
#[allow(dead_code)]
#[derive(Debug)]
pub struct Shadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Rgba,
    pub inset: bool,
}

/// The tokens in effect, kept as a global so any view can read them.
#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub appearance: Appearance,
    pub palette: Palette,
    pub flavour: Flavour,
    pub density: Density,
    /// The writing's text size in px (`fontSize`; ⌘+ and ⌘− change it).
    pub font_size: f32,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            appearance: Appearance::default(),
            palette: Palette::default(),
            flavour: Flavour::default(),
            density: Density::default(),
            font_size: 20.,
        }
    }
}

impl Global for Theme {}

impl Theme {
    /// The theme the Svelte app's layout would pick from the same storage.
    pub fn from_store(store: &Store, system: WindowAppearance) -> Self {
        let appearance = match store.get("theme") {
            Some("light") => Appearance::Light,
            Some("dark") => Appearance::Dark,
            _ => match system {
                WindowAppearance::Dark | WindowAppearance::VibrantDark => Appearance::Dark,
                WindowAppearance::Light | WindowAppearance::VibrantLight => Appearance::Light,
            },
        };
        let palette = match store.get("themePalette") {
            Some("zinc") => Palette::Zinc,
            Some("slate") => Palette::Slate,
            Some("rose") => Palette::Rose,
            Some("blue") => Palette::Blue,
            Some("green") => Palette::Green,
            Some("violet") => Palette::Violet,
            _ => Palette::Default,
        };
        let flavour = match store.get("styleFlavour") {
            Some("default") => Flavour::Classic,
            Some("minimal") => Flavour::Minimal,
            Some("technical") => Flavour::Technical,
            _ => Flavour::Paper,
        };
        let density = match store.get("density") {
            Some("compact") => Density::Compact,
            _ => Density::Default,
        };
        let font_size = store
            .get("fontSize")
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(match density {
                Density::Default => 20.,
                Density::Compact => 16.,
            });
        Self {
            appearance,
            palette,
            flavour,
            density,
            font_size,
        }
    }

    pub fn colors(&self) -> &'static Colors {
        tokens::colors(self.appearance, self.palette, self.flavour)
    }

    pub fn layout(&self) -> &'static Layout {
        tokens::layout(self.flavour, self.density)
    }
}

/// The theme in effect.
pub fn theme(cx: &App) -> Theme {
    cx.try_global::<Theme>().copied().unwrap_or_default()
}

/// A token's layers as GPUI shadows.
#[allow(dead_code)]
pub fn box_shadows(layers: &[Shadow]) -> Vec<BoxShadow> {
    layers
        .iter()
        .map(|s| BoxShadow {
            color: Hsla::from(s.color),
            offset: point(px(s.x), px(s.y)),
            blur_radius: px(s.blur),
            spread_radius: px(s.spread),
            inset: s.inset,
        })
        .collect()
}
