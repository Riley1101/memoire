//! The Svelte app's chrome classes (`app.css`), one helper each and with the
//! same values, so screens are assembled from the same parts: the `.well` a
//! side panel sits in, the `.lifted` paper, `.tb-btn`s.

pub mod field;
pub mod text_layout;

use gpui::{
    AnyElement, App, AppContext, BoxShadow, ClickEvent, Div, ElementId, Hsla, InteractiveElement,
    IntoElement, ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, black,
    div, point, px,
};

use crate::icons::{IconName, icon};
use crate::theme::{self, Appearance, RADIUS_XL, Theme};

/// `color-mix(in oklch, <color> N%, transparent)`: the colour at N% alpha.
pub fn mix(color: Hsla, percent: f32) -> Hsla {
    color.opacity(percent / 100.)
}

pub fn shadow(
    x: f32,
    y: f32,
    blur: f32,
    spread: f32,
    color: impl Into<Hsla>,
    inset: bool,
) -> BoxShadow {
    BoxShadow {
        color: color.into(),
        offset: point(px(x), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset,
    }
}

pub trait Chrome: Styled + Sized {
    /// `.well`: the sunken tray side panels sit in.
    fn well(self, theme: &Theme) -> Self {
        let c = theme.colors();
        self.bg(c.well).shadow(vec![
            shadow(0., 2., 3., 0., c.well_shade, true),
            shadow(0., 0., 0., 1., c.well_rim, true),
            shadow(0., 1., 0., 0., c.well_lip, false),
        ])
    }

    /// `.lifted`: the paper, raised off the desk.
    fn lifted(self, theme: &Theme) -> Self {
        let c = theme.colors();
        self.bg(c.page).shadow(vec![
            shadow(0., 1., 2., 0., mix(black(), 10.), false),
            shadow(0., 1., 0., 0., c.well_lip, true),
        ])
    }

    /// `.glass`: liquid glass. What's behind shows through, blurred and
    /// made more colourful, under a thin tint that's lighter at the top, with
    /// a bright rim and a soft shadow. Where the renderer can't blur yet
    /// ([`BACKDROP_BLUR`]) the tint is solid, or the words behind would show
    /// through.
    fn glass(self, theme: &Theme) -> Self {
        let c = theme.colors();
        let base: Hsla = c.glass_solid.into();
        let white = gpui::white();
        let lit = |l: f32, a: f32| Hsla {
            l: (base.l + l).clamp(0., 1.),
            a,
            ..base
        };
        let (top, bottom, rim, highlight, glow, mut shadows) = match theme.appearance {
            Appearance::Light => (
                white.opacity(0.62),
                lit(0., 0.5),
                white.opacity(0.7),
                white.opacity(0.9),
                white.opacity(0.3),
                vec![
                    shadow(0., 1., 2., 0., mix(black(), 6.), false),
                    shadow(0., 24., 50., -18., mix(black(), 22.), false),
                ],
            ),
            Appearance::Dark => (
                lit(0.06, 0.42),
                lit(-0.03, 0.52),
                white.opacity(0.16),
                white.opacity(0.34),
                white.opacity(0.05),
                vec![shadow(0., 24., 60., -16., mix(black(), 60.), false)],
            ),
        };
        // The light catching the top edge, and a faint glow inside.
        shadows.push(shadow(0., 1., 0., 0., highlight, true));
        shadows.push(shadow(0., 0., 24., 0., glow, true));
        let styled = self.border_1().border_color(rim).shadow(shadows);
        if BACKDROP_BLUR {
            styled.backdrop_blur(px(22.), 1.9).bg(gpui::linear_gradient(
                180.,
                gpui::linear_color_stop(top, 0.),
                gpui::linear_color_stop(bottom, 1.),
            ))
        } else {
            styled.bg(c.glass_solid)
        }
    }

    /// `.raised`: a control standing up off its panel (`--riser`).
    fn raised(self, theme: &Theme) -> Self {
        let c = theme.colors();
        self.bg(c.riser).shadow(vec![
            shadow(0., 1., 2., 0., mix(black(), 12.), false),
            shadow(0., 1., 0., 0., c.well_lip, true),
        ])
    }

    /// The search field's well: the fill, pressed in by a soft inner shade.
    /// Fields sit in it, and a button sinks into it when pressed or on.
    fn sunken(self, theme: &Theme) -> Self {
        let c = theme.colors();
        self.bg(c.fill)
            .shadow(vec![shadow(0., 1., 2., 0., c.well_shade, true)])
    }

    /// `.meta`: small muted UI text, figures aligned.
    fn meta(self, theme: &Theme) -> Self {
        self.font_family(theme::system_ui())
            .text_size(px(12.))
            .text_color(theme.colors().muted_foreground)
    }
}

impl<E: Styled> Chrome for E {}

/// Whether the renderer blurs what's behind glass (the wgpu renderer, on
/// Linux and FreeBSD; Metal and Direct3D don't yet, see vendor/README.md).
pub const BACKDROP_BLUR: bool = cfg!(any(target_os = "linux", target_os = "freebsd"));

/// A button's surface: raised off its panel at rest, a shade lighter under
/// the pointer, and sunk into the search field's well while pressed, or for
/// good when `on`.
fn pressable(button: gpui::Stateful<Div>, on: bool, theme: &Theme) -> gpui::Stateful<Div> {
    let c = theme.colors();
    let (fill, well_shade) = (c.fill, c.well_shade);
    let sunk = move |s: gpui::StyleRefinement| {
        s.bg(fill)
            .shadow(vec![shadow(0., 1., 2., 0., well_shade, true)])
    };
    if on {
        return button.sunken(theme);
    }
    let lit = Hsla::from(c.riser).blend(mix(c.foreground.into(), 4.));
    button.raised(theme).hover(move |s| s.bg(lit)).active(sunk)
}

/// [`pressable`] for a bar floating over the page: flat at rest, so a row
/// of them doesn't crowd it, raised under the pointer, sunk while pressed or
/// when `on`.
pub fn quiet(button: gpui::Stateful<Div>, on: bool, theme: &Theme) -> gpui::Stateful<Div> {
    let c = theme.colors();
    let (fill, well_shade, riser, lip) = (c.fill, c.well_shade, c.riser, c.well_lip);
    if on {
        return button.sunken(theme);
    }
    button
        .hover(move |s| {
            s.bg(riser).shadow(vec![
                shadow(0., 1., 2., 0., mix(black(), 12.), false),
                shadow(0., 1., 0., 0., lip, true),
            ])
        })
        .active(move |s| {
            s.bg(fill)
                .shadow(vec![shadow(0., 1., 2., 0., well_shade, true)])
        })
}

/// A rounded chip: a name, a status, a filter. Raised, and sunk when `on`.
/// 24px tall; the caller adds its text and colours.
pub fn chip(id: impl Into<ElementId>, on: bool, theme: &Theme) -> gpui::Stateful<Div> {
    let b = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .h(px(24.))
        .px(px(10.))
        .rounded_full()
        .text_size(px(12.))
        .cursor_pointer();
    pressable(b, on, theme)
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// What a toolbar button shows.
enum Glyph {
    Icon(IconName),
    /// A few characters in the mono face: the find bar's "Aa", ".*".
    Text(SharedString),
}

/// `.tb-btn` holding a 16px icon at the toolbar's 1.7 stroke. An element
/// itself, or `.render(theme)` where a theme is already at hand.
#[derive(gpui::IntoElement)]
pub struct ToolbarButton {
    id: ElementId,
    glyph: Glyph,
    tip: SharedString,
    pressed: bool,
    accent: bool,
    small: bool,
    quiet: bool,
    enabled: bool,
    on_click: Option<ClickHandler>,
}

pub fn tb_btn(
    id: impl Into<ElementId>,
    icon: IconName,
    tip: impl Into<SharedString>,
) -> ToolbarButton {
    ToolbarButton {
        id: id.into(),
        glyph: Glyph::Icon(icon),
        tip: tip.into(),
        pressed: false,
        accent: false,
        small: false,
        quiet: false,
        enabled: true,
        on_click: None,
    }
}

/// A [`tb_btn`] showing a few characters instead of an icon.
pub fn tb_text(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    tip: impl Into<SharedString>,
) -> ToolbarButton {
    ToolbarButton {
        glyph: Glyph::Text(text.into()),
        ..tb_btn(id, IconName::X, tip)
    }
}

impl ToolbarButton {
    /// 24px square, 14px icon: for a bar of small controls, like find's.
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    /// Flat until the pointer is on it: for a bar floating over the page.
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }

    /// Dimmed, and deaf to the pointer, when there's nothing to do.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn pressed(mut self, pressed: bool) -> Self {
        self.pressed = pressed;
        self
    }

    /// The icon in the accent: the screen's main thing to do.
    pub fn accent(mut self, accent: bool) -> Self {
        self.accent = accent;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }

    pub fn render(self, theme: &Theme) -> AnyElement {
        let c = theme.colors();
        let l = theme.layout();
        let tip = self.tip.clone();
        let color = if self.accent { c.primary } else { c.foreground };
        // As tall and as round as the search field, so the two line up.
        let (size, radius, glyph) = if self.small {
            (24., 6., 14.)
        } else {
            (l.field_height, l.radius_field, 16.)
        };
        let content = match self.glyph {
            Glyph::Icon(name) => icon(name, glyph, if self.small { 1.6 } else { 1.7 })
                .text_color(color)
                .into_any_element(),
            Glyph::Text(text) => div()
                .font_family(theme::MONO)
                .text_size(px(12.))
                .text_color(color)
                .child(text)
                .into_any_element(),
        };
        let button = div()
            .id(self.id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(size))
            .rounded(px(radius))
            .child(content)
            .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into());
        if !self.enabled {
            let button = if self.pressed {
                button.sunken(theme)
            } else if self.quiet {
                button
            } else {
                button.raised(theme)
            };
            return button.opacity(0.4).into_any_element();
        }
        let button = button.cursor_pointer();
        let mut button = if self.quiet {
            quiet(button, self.pressed, theme)
        } else {
            pressable(button, self.pressed, theme)
        };
        if let Some(on_click) = self.on_click {
            button = button.on_click(on_click);
        }
        button.into_any_element()
    }
}

impl gpui::RenderOnce for ToolbarButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = theme::theme(cx);
        ToolbarButton::render(self, &theme)
    }
}

/// shadcn's `Tooltip.Content`, as the app styles it.
pub struct Tooltip(pub SharedString);

impl gpui::Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let theme = crate::theme::theme(cx);
        let c = theme.colors();
        // inline-flex rounded-xl px-3 py-1.5 text-xs shadow-lg bg-foreground text-background
        div()
            .font_family(theme::system_ui())
            .text_size(px(12.))
            .line_height(px(12. * 1.4))
            .px(px(12.))
            .py(px(6.))
            .rounded(px(RADIUS_XL))
            .shadow(vec![
                shadow(0., 1., 2., 0., mix(black(), 7.), false),
                shadow(0., 4., 6., -1., mix(black(), 7.), false),
            ])
            .bg(c.foreground)
            .text_color(c.background)
            .child(self.0.clone())
    }
}

/// `.group-head`: the small label over an inset group.
pub fn group_head(theme: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .pt(px(theme.layout().section_pad_top))
        .pb(px(8.))
        .px(px(12.))
        .font_family(theme::system_ui())
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme.colors().muted_foreground)
        .child(text.into())
}

/// `.inset-group`: rows on a card, a hairline between each.
pub fn inset_group(theme: &Theme, rows: impl IntoIterator<Item = AnyElement>) -> Div {
    let c = theme.colors();
    let mut group = div()
        .flex()
        .flex_col()
        .bg(c.card)
        .rounded(px(theme.layout().radius_group))
        // A border, not a ring shadow outside the box: a scrolling column
        // the group touches would clip a ring at its edges.
        .border_1()
        .border_color(c.hair)
        .overflow_hidden();
    for (i, row) in rows.into_iter().enumerate() {
        if i > 0 {
            group = group.child(div().h(px(1.)).bg(c.hair));
        }
        group = group.child(row);
    }
    group
}

/// `.inset-row`: a label on the left, its control on the right.
pub fn inset_row(theme: &Theme) -> Div {
    let l = theme.layout();
    div()
        .flex()
        .items_center()
        .gap(px(l.chrome_gap))
        .min_h(px(l.inset_row_min_height))
        .py(px(l.inset_row_pad_y))
        .px(px(l.inset_row_pad_x))
        .font_family(theme::system_ui())
        .text_size(px(13.))
        .text_color(theme.colors().foreground)
}

/// A setting's name, with a muted line explaining it when there is one.
pub fn row_label(theme: &Theme, title: impl Into<SharedString>, hint: Option<&str>) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(div().child(title.into()))
        .children(hint.map(|hint| {
            div()
                .mt(px(2.))
                .meta(theme)
                .line_height(px(12. * 1.375))
                .child(hint.to_string())
        }))
}

/// The settings' toggle switch (`role="switch"`): the caller adds the click.
pub fn switch(id: impl Into<ElementId>, on: bool, theme: &Theme) -> gpui::Stateful<Div> {
    let c = theme.colors();
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .w(px(36.))
        .h(px(22.))
        .rounded_full()
        .cursor_pointer()
        .bg(if on {
            Hsla::from(c.primary)
        } else {
            mix(c.foreground.into(), 15.)
        })
        .child(
            div()
                .size(px(18.))
                .ml(px(if on { 16. } else { 2. }))
                .rounded_full()
                .bg(gpui::white())
                .shadow(vec![shadow(0., 1., 2., 0., mix(black(), 25.), false)]),
        )
}

/// `.seg`: a capsule of choices, the chosen one a raised chip.
pub fn segmented(theme: &Theme) -> Div {
    div()
        .flex()
        .flex_none()
        .gap(px(2.))
        .p(px(2.))
        .rounded(px(10.))
        .sunken(theme)
}

/// One choice in a [`segmented`] capsule: the caller adds the click.
pub fn seg_button(id: impl Into<ElementId>, pressed: bool, theme: &Theme) -> gpui::Stateful<Div> {
    let c = theme.colors();
    let button = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .h(px(24.))
        .px(px(12.))
        .rounded(px(8.))
        .cursor_pointer()
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(c.muted_foreground);
    if pressed {
        // The chosen one stands up out of the well.
        button.raised(theme).text_color(c.foreground)
    } else {
        let foreground = c.foreground;
        button.hover(move |s| s.text_color(foreground))
    }
}

/// A checkbox's box, ticked or not; the row it sits in takes the click.
pub fn checkbox(on: bool, theme: &Theme) -> Div {
    let c = theme.colors();
    let tick = div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(14.))
        .rounded(px(4.));
    if on {
        tick.bg(c.primary)
            .child(icon(IconName::Check, 11., 2.5).text_color(c.primary_foreground))
    } else {
        tick.bg(c.card).shadow(vec![shadow(
            0.,
            0.,
            0.,
            1.,
            mix(c.foreground.into(), 30.),
            true,
        )])
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum ButtonKind {
    /// Filled with the accent: the thing to do here.
    Primary,
    /// Raised off its panel: everything else.
    Secondary,
    /// Text only until hovered, when it rises like the others.
    Ghost,
    /// Filled red: a step that can't be taken back.
    Destructive,
}

/// shadcn's `Button size="sm"`, as the settings use it: an optional icon and
/// a label, on the same surfaces as [`tb_btn`]. A disabled one is dimmed and
/// doesn't answer the pointer; the caller leaves its click off.
pub fn button(
    id: impl Into<ElementId>,
    glyph: Option<IconName>,
    label: impl Into<SharedString>,
    kind: ButtonKind,
    enabled: bool,
    theme: &Theme,
) -> gpui::Stateful<Div> {
    let c = theme.colors();
    let filled: Option<(Hsla, Hsla, Hsla)> = match kind {
        ButtonKind::Primary => Some((
            c.primary.into(),
            c.primary_foreground.into(),
            c.primary_hover.into(),
        )),
        ButtonKind::Destructive => Some((
            c.destructive.into(),
            c.destructive_foreground.into(),
            Hsla::from(c.destructive).blend(mix(black(), 8.)),
        )),
        ButtonKind::Secondary | ButtonKind::Ghost => None,
    };
    let fg: Hsla = filled.map_or(c.foreground.into(), |(_, fg, _)| fg);
    let b = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .h(px(28.))
        .px(px(10.))
        .rounded(px(theme.layout().radius_field))
        .text_color(fg)
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .children(glyph.map(|g| icon(g, 14., 1.75).text_color(fg)))
        .child(label.into());
    if !enabled {
        let b = match filled {
            Some((bg, _, _)) => b.bg(bg),
            None if kind == ButtonKind::Secondary => b.raised(theme),
            None => b,
        };
        return b.opacity(0.5);
    }
    let b = b.cursor_pointer();
    match filled {
        // A coloured key: lit along its top edge, pressed in when held.
        Some((bg, _, hover)) => b
            .bg(bg)
            .shadow(vec![
                shadow(0., 1., 2., 0., mix(black(), 12.), false),
                shadow(0., 1., 0., 0., gpui::white().opacity(0.22), true),
            ])
            .hover(move |s| s.bg(hover))
            .active(|s| s.shadow(vec![shadow(0., 1., 2., 0., mix(black(), 30.), true)])),
        None if kind == ButtonKind::Secondary => pressable(b, false, theme),
        None => quiet(b, false, theme),
    }
}

/// A context menu's panel: the tile menu's and the writing's ⋯ menu. The
/// caller adds the id, the close on a press outside, and its items.
pub fn menu(theme: &Theme) -> Div {
    div()
        .w(px(200.))
        .p(px(4.))
        .rounded(px(12.))
        .glass(theme)
        .font_family(theme::system_ui())
        .text_size(px(13.))
}

/// One item in a [`menu`]: its label and shortcut. The caller adds the click.
pub fn menu_item(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    key: impl Into<SharedString>,
    danger: bool,
    theme: &Theme,
) -> gpui::Stateful<Div> {
    let c = theme.colors();
    let fill = c.fill;
    div()
        .id(id)
        .flex()
        .items_center()
        .h(px(30.))
        .px(px(8.))
        .rounded(px(6.))
        .hover(move |s| s.bg(fill))
        .text_color(if danger { c.destructive } else { c.foreground })
        .child(div().flex_1().child(label.into()))
        .child(
            div()
                .text_size(px(11.5))
                .text_color(c.placeholder)
                .child(key.into()),
        )
}

/// The hairline before a [`menu`]'s destructive item.
pub fn menu_rule(theme: &Theme) -> Div {
    div()
        .h(px(1.))
        .mx(px(4.))
        .my(px(4.))
        .bg(theme.colors().hair)
}
