//! The library sidebar (`binder-sidebar.svelte`): home and search, the shared
//! codex, the binders with their writing counts, then the trash and settings.
//! Docked as a well beside the paper from 1024px wide.

use gpui::{
    AnyElement, AppContext, Div, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    Rgba, SharedString, StatefulInteractiveElement, Styled, div, px,
};
use std::collections::BTreeMap;
use std::path::Path;

use crate::icons::{IconName, icon};
use crate::store::Store;
use crate::theme::{self, Colors, Theme};
use crate::ui::{Chrome, Tooltip};

/// The binders (top-level folders) and how many writings each holds,
/// anywhere inside it, as `fileManager` counts them.
#[derive(Default)]
pub struct Library {
    pub binders: Vec<(String, usize)>,
    pub total: usize,
}

impl Library {
    pub fn load(content_dir: Option<&Path>) -> Self {
        let Some(dir) = content_dir else {
            return Self::default();
        };
        let files = memoire_core::fs::get_recent(dir).unwrap_or_default();
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for file in &files {
            if let Some(folder) = &file.folder {
                *counts.entry(folder.clone()).or_default() += 1;
            }
        }
        let binders = memoire_core::fs::list_binders(dir)
            .unwrap_or_default()
            .into_iter()
            .map(|name| {
                let count = counts.get(&name).copied().unwrap_or(0);
                (name, count)
            })
            .collect();
        Self {
            binders,
            total: files.len(),
        }
    }
}

/// A binder's colour: the writer's pick (`binderColours`), or one hashed
/// from the name so it stays put between launches (`AppState.binderColour`).
fn binder_colour(name: &str, store: &Store, c: &Colors) -> Rgba {
    const PALETTE: [&str; 6] = ["teal", "primary", "info", "success", "warning", "accent"];
    let chosen = store
        .get("binderColours")
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
        .and_then(|map| map.get(name)?.as_str().map(str::to_string));
    let colour = chosen.unwrap_or_else(|| {
        // JavaScript's charCodeAt counts UTF-16 units.
        let hash = name
            .encode_utf16()
            .fold(0u32, |h, unit| h.wrapping_mul(31).wrapping_add(unit as u32));
        PALETTE[hash as usize % PALETTE.len()].to_string()
    });
    match colour.as_str() {
        "teal" => c.binder_teal,
        "info" => c.binder_slate,
        "success" => c.binder_sage,
        "warning" => c.binder_ochre,
        "accent" => c.binder_plum,
        _ => c.binder_clay,
    }
}

/// `.sb-head`: a section's small label.
fn head(theme: &Theme, label: &'static str) -> Div {
    let c = theme.colors();
    let l = theme.layout();
    div()
        .flex()
        .items_center()
        .pt(px(l.section_pad_top))
        .px(px(l.row_pad_x))
        .pb(px(6.))
        .text_size(px(12.))
        .line_height(px(16.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c.muted_foreground)
        .child(label)
}

/// `.sb-row`: one line of the panel, with its icon or swatch in front.
fn row(
    theme: &Theme,
    id: impl Into<SharedString>,
    lead: AnyElement,
    label: String,
) -> gpui::Stateful<Div> {
    let c = theme.colors();
    let l = theme.layout();
    let fill = c.fill;
    div()
        .id(gpui::ElementId::Name(id.into()))
        .flex()
        .items_center()
        .gap(px(l.row_gap))
        .w_full()
        .h(px(l.row_height))
        .px(px(l.row_pad_x))
        .rounded(px(7.))
        .text_color(c.foreground)
        .hover(move |s| s.bg(fill))
        .child(lead)
        .child(div().flex_1().min_w_0().truncate().child(label))
}

fn row_icon(theme: &Theme, name: IconName) -> AnyElement {
    icon(name, 16., 1.7)
        .flex_none()
        .text_color(theme.colors().primary)
        .into_any_element()
}

/// `.binder-dot`.
fn swatch(color: impl Into<Hsla>) -> AnyElement {
    div()
        .size(px(10.))
        .rounded(px(3.))
        .flex_none()
        .bg(color.into())
        .into_any_element()
}

pub fn sidebar(library: &Library, theme: &Theme, store: &Store, shortcut: String) -> Div {
    let c = theme.colors();
    let l = theme.layout();
    let fill = c.fill;
    let foreground = c.foreground;

    // Home beside search: the way back to every writing next to the way to
    // find one. `.field` wells, the home one square.
    let field = |id: &'static str| {
        div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(l.control_gap))
            .h(px(l.field_height))
            .rounded(px(l.radius_field))
            .bg(c.fill)
            .shadow(vec![gpui::BoxShadow {
                color: c.well_shade.into(),
                offset: gpui::point(px(0.), px(1.)),
                blur_radius: px(2.),
                spread_radius: px(0.),
                inset: true,
            }])
            .text_color(c.muted_foreground)
            .hover(move |s| s.text_color(foreground))
    };
    let home_tip: SharedString = format!("All writings · {}", library.total).into();
    let top = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(
            field("home")
                .w(px(l.field_height))
                .flex_none()
                .justify_center()
                .tooltip(move |_, cx| cx.new(|_| Tooltip(home_tip.clone())).into())
                .child(icon(IconName::House, 16., 1.7).text_color(c.muted_foreground)),
        )
        .child(
            field("search")
                .flex_1()
                .min_w_0()
                .px(px(l.row_pad_x))
                .child(
                    icon(IconName::Search, 14., 1.8)
                        .flex_none()
                        .text_color(c.muted_foreground),
                )
                .child(div().flex_1().truncate().child("Search"))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(c.muted_foreground)
                        .child(shortcut),
                ),
        );

    let mut nav = div()
        .flex()
        .flex_col()
        .pb(px(12.))
        .child(head(theme, "Library"))
        .child(row(
            theme,
            "codex",
            row_icon(theme, IconName::BookUser),
            "Shared codex".into(),
        ))
        .child(
            head(theme, "Binders").child(
                div()
                    .id("new-binder")
                    .ml_auto()
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .text_color(c.muted_foreground)
                    .hover(move |s| s.bg(fill).text_color(foreground))
                    .child(icon(IconName::Plus, 14., 1.8)),
            ),
        );
    for (name, count) in &library.binders {
        nav = nav.child(
            row(
                theme,
                format!("binder:{name}"),
                swatch(binder_colour(name, store, c)),
                name.clone(),
            )
            .child(
                div()
                    .ml_auto()
                    .text_size(px(12.))
                    .text_color(c.muted_foreground)
                    .child(count.to_string()),
            ),
        );
    }

    let bottom = div()
        .flex()
        .flex_col()
        .gap(px(1.))
        .pt(px(8.))
        .flex_none()
        .child(row(
            theme,
            "trash",
            row_icon(theme, IconName::Trash2),
            "Recently deleted".into(),
        ))
        .child(row(
            theme,
            "settings",
            row_icon(theme, IconName::Settings),
            "Settings".into(),
        ));

    div()
        .well(theme)
        .flex()
        .flex_col()
        .w(px(264.))
        .flex_none()
        .h_full()
        .p(px(12.))
        .rounded(px(l.radius_group))
        .font_family(theme::system_ui())
        .text_size(px(13.))
        .line_height(px(13. * 1.4))
        .child(top)
        .child(
            div()
                .id("library-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(nav),
        )
        .child(bottom)
}
