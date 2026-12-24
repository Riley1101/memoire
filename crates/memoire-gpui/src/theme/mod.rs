//! The Svelte app's design tokens, for drawing the same UI. `tokens.rs` is
//! generated from `src/app.css` by `scripts/gpui-tokens`, so the two can't
//! drift apart while both apps exist.

mod tokens;

use gpui::{App, Global, Rgba, WindowAppearance};

use crate::store::Store;

pub use tokens::{Colors, Layout};

/// The CSS's `--font-serif` and `--font-sans` families, as bundled.
pub const SERIF: &str = "Source Serif 4";
pub const SANS: &str = "Public Sans";
/// `--font-writer-heading` in Paper.
pub const DISPLAY: &str = "Playfair Display";
/// The interface face, `--font-ui` (`-apple-system, BlinkMacSystemFont,
/// 'Public Sans', …`) as the webview resolves it: the system UI font on macOS;
/// on Linux WebKitGTK asks fontconfig, which always answers, so Public Sans is
/// never reached there either. GPUI's own generic sans differs, so ask too.
pub fn system_ui() -> &'static str {
    static FAMILY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    FAMILY.get_or_init(|| {
        if cfg!(target_os = "macos") {
            return ".SystemUIFont".into();
        }
        // A page has only the faces it was given.
        if cfg!(target_family = "wasm") {
            return SANS.into();
        }
        std::process::Command::new("fc-match")
            .args(["-f", "%{family[0]}", "system-ui"])
            .output()
            .ok()
            .and_then(|out| String::from_utf8(out.stdout).ok())
            .filter(|family| !family.is_empty())
            .unwrap_or_else(|| "sans-serif".into())
    })
}

/// `--font-mono`: code.
pub const MONO: &str = "JetBrains Mono";

/// A screenplay's face: Courier, the way every script is set.
pub const COURIER: &str = "Courier Prime";

/// Tailwind's `rounded-xl`, a fixed step in app.css.
pub const RADIUS_XL: f32 = 12.;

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

impl Density {
    /// The writing's text size a density brings, as `setDensity` sets it.
    pub fn font_size(self) -> f32 {
        match self {
            Density::Default => 20.,
            Density::Compact => 16.,
        }
    }
}

/// One layer of a CSS `box-shadow`. Only the rim's colour is drawn so far.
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
    /// Paragraphs set as a printed page: first-line indent, no gap between
    /// them (`writing.paragraphStyle` "indented"; "spaced" otherwise).
    pub indented: bool,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            appearance: Appearance::default(),
            palette: Palette::default(),
            flavour: Flavour::default(),
            density: Density::default(),
            font_size: 20.,
            indented: false,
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
            .unwrap_or(density.font_size());
        // The writing preferences are one JSON object (writing.svelte.js).
        let indented = store.object("writing").get("paragraphStyle")
            == Some(&serde_json::Value::from("indented"));
        Self {
            appearance,
            palette,
            flavour,
            density,
            font_size,
            indented,
        }
    }

    /// The theme with words like `dark classic zinc compact` applied, for
    /// comparing screens with the Tauri app (`MEMOIRE_THEME`; never saved).
    pub fn with_overrides(mut self, spec: &str) -> Self {
        for word in spec.split([' ', ',', '/']).filter(|w| !w.is_empty()) {
            match word {
                "light" => self.appearance = Appearance::Light,
                "dark" => self.appearance = Appearance::Dark,
                "zinc" => self.palette = Palette::Zinc,
                "slate" => self.palette = Palette::Slate,
                "rose" => self.palette = Palette::Rose,
                "blue" => self.palette = Palette::Blue,
                "green" => self.palette = Palette::Green,
                "violet" => self.palette = Palette::Violet,
                "paper" => self.flavour = Flavour::Paper,
                "classic" => self.flavour = Flavour::Classic,
                "minimal" => self.flavour = Flavour::Minimal,
                "technical" => self.flavour = Flavour::Technical,
                "compact" => self.density = Density::Compact,
                "spacious" => self.density = Density::Default,
                "indented" => self.indented = true,
                "spaced" => self.indented = false,
                other => eprintln!("MEMOIRE_THEME: ignoring {other:?}"),
            }
        }
        self
    }

    /// The face titles are set in: Paper's display face, else the writing's.
    pub fn title_family(&self) -> &'static str {
        let layout = self.layout();
        if layout.writer_heading_display {
            DISPLAY
        } else if layout.writer_serif {
            SERIF
        } else {
            SANS
        }
    }

    pub fn colors(&self) -> &'static Colors {
        tokens::colors(self.appearance, self.palette, self.flavour)
    }

    pub fn layout(&self) -> &'static Layout {
        tokens::layout(self.flavour, self.density)
    }

    /// The root font size rem is relative to (the layout sets 18px or 15px).
    pub fn rem(&self) -> f32 {
        match self.density {
            Density::Default => 18.,
            Density::Compact => 15.,
        }
    }
}

/// Reads the theme again from the store, after Settings changed it or the
/// system went light or dark, and redraws every window with it.
/// `MEMOIRE_THEME` still wins, as at launch.
pub fn refresh(cx: &mut App) {
    let mut theme = Theme::from_store(cx.global::<Store>(), cx.window_appearance());
    if let Ok(spec) = std::env::var("MEMOIRE_THEME") {
        theme = theme.with_overrides(&spec);
    }
    cx.set_global(theme);
    cx.refresh_windows();
}

/// The writing's text size, as small and as large as ⌘− and ⌘+ take it.
const FONT_SIZES: (f32, f32) = (12., 40.);

/// Makes the writing's text `delta` px larger (or smaller), within
/// [`FONT_SIZES`], and keeps it, as `increaseFontSize` does.
pub fn step_font_size(delta: f32, cx: &mut App) {
    let size = (theme(cx).font_size + delta).clamp(FONT_SIZES.0, FONT_SIZES.1);
    cx.global_mut::<Store>().set("fontSize", size.to_string());
    refresh(cx);
}

/// ⌘0: the writing's text back to the size its density brings.
pub fn reset_font_size(cx: &mut App) {
    let size = theme(cx).density.font_size();
    cx.global_mut::<Store>().set("fontSize", size.to_string());
    refresh(cx);
}

/// The theme in effect.
pub fn theme(cx: &App) -> Theme {
    cx.try_global::<Theme>().copied().unwrap_or_default()
}
