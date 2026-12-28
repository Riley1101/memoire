//! The appearance pane: light or dark, the palette, the reading style,
//! density and page width.

use super::*;
use crate::store::key;
use crate::theme::PageWidth;

impl SettingsScreen {
    pub(super) fn appearance_pane(
        theme: &Theme,
        store: &Store,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let c = theme.colors();
        let choose = |key: &'static str, value: &'static str, _: &mut Context<Self>| {
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                cx.update_global::<Store, _>(|store, _| {
                    store.set(key, value);
                    if key == "density" {
                        let density = if value == "compact" {
                            theme::Density::Compact
                        } else {
                            theme::Density::Default
                        };
                        store.set(key::FONT_SIZE, density.font_size().to_string());
                    }
                });
                theme::refresh(cx);
            }
        };

        let current_theme = store.get(key::THEME).unwrap_or("system");
        let mut themes = segmented(theme);
        for (id, name, glyph) in [
            ("system", "System", IconName::Monitor),
            ("light", "Light", IconName::Sun),
            ("dark", "Dark", IconName::Moon),
        ] {
            let on = current_theme == id
                || (id == "system" && !matches!(current_theme, "light" | "dark"));
            let tint = if on { c.foreground } else { c.muted_foreground };
            themes = themes.child(
                seg_button(format!("theme-{id}"), on, theme)
                    .px(px(10.))
                    .child(icon(glyph, 14., 1.75).text_color(tint))
                    .child(name)
                    .on_click(choose("theme", id, cx)),
            );
        }

        let compact = store.get(key::DENSITY) == Some("compact");
        let mut density = segmented(theme);
        for (id, name, on) in [
            ("default", "Default", !compact),
            ("compact", "Compact", compact),
        ] {
            density = density.child(
                seg_button(format!("density-{id}"), on, theme)
                    .child(name)
                    .on_click(choose("density", id, cx)),
            );
        }

        let mut page_width = segmented(theme);
        for width in PageWidth::ALL {
            page_width = page_width.child(
                seg_button(
                    format!("page-width-{}", width.id()),
                    theme.page_width == width,
                    theme,
                )
                .child(width.name())
                .on_click(choose(key::PAGE_WIDTH, width.id(), cx)),
            );
        }

        let current_palette = store.get(key::THEME_PALETTE).unwrap_or("default");
        let mut dots = div().flex().flex_wrap().gap(px(14.)).px(px(4.));
        for (id, colour) in PALETTES {
            let on = current_palette == id
                || (id == "default" && !PALETTES.iter().any(|(p, _)| *p == current_palette));
            let ring: Hsla = if on {
                crate::ui::mix(c.foreground.into(), 60.)
            } else {
                gpui::transparent_black()
            };
            let hair = c.hair;
            let dot = div()
                .id(format!("palette-{id}"))
                .size(px(30.))
                .m(px(-4.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_2()
                .border_color(ring)
                .cursor_pointer()
                .when(!on, |d| d.hover(move |s| s.border_color(hair)))
                .tooltip(move |_, cx| cx.new(|_| crate::ui::Tooltip(id.into())).into())
                .on_click(choose("themePalette", id, cx))
                .child(div().size(px(22.)).rounded_full().bg(rgb(colour)));
            dots = dots.child(dot);
        }

        let current_flavour = store.get(key::STYLE_FLAVOUR).unwrap_or("paper");
        let radius = px(theme.layout().radius_group);
        let flavours = FLAVOURS
            .iter()
            .enumerate()
            .map(|(i, &(id, name, description))| {
                let on = current_flavour == id
                    || (id == "paper" && !FLAVOURS.iter().any(|(f, ..)| *f == current_flavour));
                let fill = c.fill;
                let mut row = inset_row(theme)
                    .id(format!("flavour-{id}"))
                    .cursor_pointer()
                    .child(row_label(theme, name, Some(description)))
                    .children(on.then(|| {
                        icon(IconName::Check, 16., 2.)
                            .flex_none()
                            .text_color(c.primary)
                    }))
                    .on_click(choose("styleFlavour", id, cx))
                    .when(i == 0, |r| r.rounded_t(radius))
                    .when(i == FLAVOURS.len() - 1, |r| r.rounded_b(radius));
                row = if on {
                    row.bg(c.selection)
                } else {
                    row.hover(move |s| s.bg(fill))
                };
                row.into_any_element()
            });

        vec![
            group_head(theme, "Look").into_any_element(),
            inset_group(
                theme,
                [
                    inset_row(theme)
                        .child(row_label(
                            theme,
                            "Theme",
                            Some("Light, dark, or follow your system setting."),
                        ))
                        .child(themes)
                        .into_any_element(),
                    inset_row(theme)
                        .child(row_label(
                            theme,
                            "Density",
                            Some("Text size and spacing of the writing."),
                        ))
                        .child(density)
                        .into_any_element(),
                    inset_row(theme)
                        .child(row_label(
                            theme,
                            "Page width",
                            Some("How much of the window the page fills."),
                        ))
                        .child(page_width)
                        .into_any_element(),
                    inset_row(theme)
                        .flex_wrap()
                        .child(row_label(theme, "Accent colour", None))
                        .child(dots)
                        .into_any_element(),
                ],
            )
            .into_any_element(),
            group_head(theme, "Style").into_any_element(),
            div()
                .mx(px(12.))
                .mb(px(8.))
                .mt(px(-4.))
                .meta(theme)
                .child("How the page itself looks: typeface, spacing and the paper effect.")
                .into_any_element(),
            inset_group(theme, flavours).into_any_element(),
        ]
    }
}

pub(super) const PALETTES: [(&str, u32); 7] = [
    ("default", 0x7d5129),
    ("zinc", 0x71717a),
    ("slate", 0x64748b),
    ("rose", 0xf43f5e),
    ("blue", 0x3b82f6),
    ("green", 0x22c55e),
    ("violet", 0x8b5cf6),
];

pub(super) const FLAVOURS: [(&str, &str, &str); 4] = [
    (
        "paper",
        "Paper",
        "A warm page with a title page, centred headings and ornamental quotes. Reads like a printed book.",
    ),
    (
        "default",
        "Classic",
        "Italic titles and headings on a plain background. Book-like without the page effect.",
    ),
    (
        "minimal",
        "Minimal",
        "One quiet serif, with small titles and headings. The writing comes first.",
    ),
    (
        "technical",
        "Technical",
        "Bold sans-serif headings and code-friendly quotes. Built for notes and docs, not prose.",
    ),
];
