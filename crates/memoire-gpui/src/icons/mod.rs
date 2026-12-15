//! Lucide icons, drawn like `@lucide/svelte` draws them. Each call site picks
//! a stroke width (1.4 to 2 across the app), which an SVG file can't vary,
//! so the asset source builds the SVG for each `name@width` asked for and
//! GPUI caches what it rasterises.

mod lucide;

use std::borrow::Cow;

use gpui::{AssetSource, SharedString, Styled, Svg, px, svg};

pub use lucide::IconName;

/// Lucide's default size and stroke.
const SIZE: f32 = 24.;

/// An icon `size` px square with Lucide's `strokeWidth`; colour it with
/// `text_color`, as `currentColor` follows the text colour in the web app.
pub fn icon(name: IconName, size: f32, stroke_width: f32) -> Svg {
    svg()
        .path(format!("icons/{}@{stroke_width}.svg", name.name()))
        .size(px(size))
        .flex_none()
}

/// The app's assets: the icons, built on request.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(icon_svg(path).map(|svg| Cow::Owned(svg.into_bytes())))
    }

    fn list(&self, _path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// `icons/<name>@<stroke>.svg` as an SVG document.
fn icon_svg(path: &str) -> Option<String> {
    let (name, stroke) = path
        .strip_prefix("icons/")?
        .strip_suffix(".svg")?
        .split_once('@')?;
    let icon = IconName::from_name(name)?;
    let stroke: f32 = stroke.parse().ok()?;
    Some(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{SIZE}" height="{SIZE}" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="{stroke}" stroke-linecap="round" stroke-linejoin="round">{}</svg>"#,
        icon.body()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_the_svg_for_a_stroke_width() {
        let svg = icon_svg("icons/plus@1.5.svg").unwrap();
        assert!(svg.contains(r#"stroke-width="1.5""#));
        assert!(svg.contains(r#"<path d="M5 12h14"/>"#));
        assert!(icon_svg("icons/no-such-icon@2.svg").is_none());
        assert!(icon_svg("fonts/x.ttf").is_none());
    }
}
