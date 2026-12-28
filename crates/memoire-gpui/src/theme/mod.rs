//! The design tokens. Colours and measures are in `tokens.rs`.

mod page_width;
mod tokens;

use gpui::{App, FontWeight, Global, Rgba, WindowAppearance};

use crate::store::{Store, key};

pub use page_width::PageWidth;
pub use tokens::{Colors, Layout};

pub const SERIF: &str = "Source Serif 4";
pub const SANS: &str = "Public Sans";
pub const DISPLAY: &str = "Playfair Display";
pub fn system_ui() -> &'static str {
    static FAMILY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    FAMILY.get_or_init(|| {
        if cfg!(target_os = "macos") {
            return ".SystemUIFont".into();
        }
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

pub const MONO: &str = "JetBrains Mono";

pub const COURIER: &str = "Courier Prime";

pub const RADIUS_XL: f32 = 12.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Appearance {
    #[default]
    Light,
    Dark,
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Flavour {
    #[default]
    Paper,
    Classic,
    Minimal,
    Technical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Density {
    #[default]
    Default,
    Compact,
}

impl Density {
    pub fn font_size(self) -> f32 {
        match self {
            Density::Default => 20.,
            Density::Compact => 16.,
        }
    }
}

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

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub appearance: Appearance,
    pub palette: Palette,
    pub flavour: Flavour,
    pub density: Density,
    pub page_width: PageWidth,
    pub font_size: f32,
    pub companion_size: f32,
    pub indented: bool,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            appearance: Appearance::default(),
            palette: Palette::default(),
            flavour: Flavour::default(),
            density: Density::default(),
            page_width: PageWidth::default(),
            font_size: 20.,
            companion_size: COMPANION_SIZE,
            indented: false,
        }
    }
}

impl Global for Theme {}

pub struct Title {
    pub family: &'static str,
    pub weight: FontWeight,
    pub italic: bool,
    pub leading: f32,
}

impl Theme {
    pub fn from_store(store: &Store, system: WindowAppearance) -> Self {
        let appearance = match store.get(key::THEME) {
            Some("light") => Appearance::Light,
            Some("dark") => Appearance::Dark,
            _ => match system {
                WindowAppearance::Dark | WindowAppearance::VibrantDark => Appearance::Dark,
                WindowAppearance::Light | WindowAppearance::VibrantLight => Appearance::Light,
            },
        };
        let palette = match store.get(key::THEME_PALETTE) {
            Some("zinc") => Palette::Zinc,
            Some("slate") => Palette::Slate,
            Some("rose") => Palette::Rose,
            Some("blue") => Palette::Blue,
            Some("green") => Palette::Green,
            Some("violet") => Palette::Violet,
            _ => Palette::Default,
        };
        let flavour = match store.get(key::STYLE_FLAVOUR) {
            Some("default") => Flavour::Classic,
            Some("minimal") => Flavour::Minimal,
            Some("technical") => Flavour::Technical,
            _ => Flavour::Paper,
        };
        let density = match store.get(key::DENSITY) {
            Some("compact") => Density::Compact,
            _ => Density::Default,
        };
        let font_size = store
            .get(key::FONT_SIZE)
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(density.font_size());
        let companion_size = store
            .get(key::COMPANION_SIZE)
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|size| size.is_finite())
            .map_or(COMPANION_SIZE, |size| {
                size.clamp(COMPANION_SIZES.0, COMPANION_SIZES.1)
            });
        let indented = store.object(key::WRITING).get("paragraphStyle")
            == Some(&serde_json::Value::from("indented"));
        Self {
            appearance,
            palette,
            flavour,
            density,
            page_width: PageWidth::from_store(store),
            font_size,
            companion_size,
            indented,
        }
    }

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

    pub fn title(&self) -> Title {
        let title = |family, weight, italic, leading| Title {
            family,
            weight,
            italic,
            leading,
        };
        match self.flavour {
            Flavour::Paper => title(DISPLAY, FontWeight::NORMAL, false, 1.12),
            Flavour::Classic => title(SERIF, FontWeight::NORMAL, true, 1.12),
            Flavour::Minimal => title(SERIF, FontWeight::MEDIUM, false, 1.2),
            Flavour::Technical => title(SANS, FontWeight::BOLD, false, 1.15),
        }
    }

    pub fn colors(&self) -> &'static Colors {
        tokens::colors(self.appearance, self.palette, self.flavour)
    }

    pub fn layout(&self) -> &'static Layout {
        tokens::layout(self.flavour, self.density)
    }

    pub fn companion_px(&self, at_usual_size: f32) -> gpui::Pixels {
        gpui::px((at_usual_size * self.companion_size / COMPANION_SIZE).round())
    }

    pub fn rem(&self) -> f32 {
        match self.density {
            Density::Default => 18.,
            Density::Compact => 15.,
        }
    }
}

pub fn refresh(cx: &mut App) {
    let mut theme = Theme::from_store(cx.global::<Store>(), cx.window_appearance());
    if let Ok(spec) = std::env::var("MEMOIRE_THEME") {
        theme = theme.with_overrides(&spec);
    }
    cx.set_global(theme);
    cx.refresh_windows();
}

const FONT_SIZES: (f32, f32) = (12., 40.);
const COMPANION_SIZE: f32 = 13.;
pub const COMPANION_SIZES: (f32, f32) = (11., 24.);

pub fn step_font_size(delta: f32, cx: &mut App) {
    let size = (theme(cx).font_size + delta).clamp(FONT_SIZES.0, FONT_SIZES.1);
    cx.global_mut::<Store>()
        .set(key::FONT_SIZE, size.to_string());
    refresh(cx);
}

pub fn reset_font_size(cx: &mut App) {
    let size = theme(cx).density.font_size();
    cx.global_mut::<Store>()
        .set(key::FONT_SIZE, size.to_string());
    refresh(cx);
}

pub fn step_companion_size(delta: f32, cx: &mut App) {
    set_companion_size(theme(cx).companion_size + delta, cx);
}

pub fn reset_companion_size(cx: &mut App) {
    set_companion_size(COMPANION_SIZE, cx);
}

fn set_companion_size(size: f32, cx: &mut App) {
    let size = size.clamp(COMPANION_SIZES.0, COMPANION_SIZES.1);
    cx.global_mut::<Store>()
        .set(key::COMPANION_SIZE, size.to_string());
    refresh(cx);
}

pub fn theme(cx: &App) -> Theme {
    cx.try_global::<Theme>().copied().unwrap_or_default()
}
