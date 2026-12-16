//! The Svelte app's chrome classes (`app.css`), one helper each and with the
//! same values, so screens are assembled from the same parts: the `.well` a
//! side panel sits in, the `.lifted` paper, `.glass` capsules of `.tb-btn`s.

pub mod field;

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

    /// `.glass` (without the backdrop blur GPUI can't draw on an element).
    fn glass(self, theme: &Theme) -> Self {
        let c = theme.colors();
        let rim = shadow(0., 1., 0., 0., c.glass_rim, true);
        let shadows = match theme.appearance {
            Appearance::Light => vec![
                rim,
                shadow(0., 1., 2., 0., mix(black(), 6.), false),
                shadow(0., 8., 24., -10., mix(black(), 22.), false),
            ],
            Appearance::Dark => vec![rim, shadow(0., 10., 30., -8., mix(black(), 55.), false)],
        };
        self.bg(c.glass)
            .border_1()
            .border_color(c.hair)
            .shadow(shadows)
    }

    /// `.raised`: a control standing up off its panel (`--riser`).
    fn raised(self, theme: &Theme) -> Self {
        let c = theme.colors();
        self.bg(c.riser).shadow(vec![
            shadow(0., 1., 2., 0., mix(black(), 12.), false),
            shadow(0., 1., 0., 0., c.well_lip, true),
        ])
    }

    /// `.meta`: small muted UI text, figures aligned.
    fn meta(self, theme: &Theme) -> Self {
        self.font_family(theme::system_ui())
            .text_size(px(12.))
            .text_color(theme.colors().muted_foreground)
    }
}

impl<E: Styled> Chrome for E {}

/// `.capsule.glass`: a pill of toolbar buttons. Only the rim shadow, as
/// `.capsule.glass` overrides `.glass`'s drop shadow.
pub fn capsule(theme: &Theme) -> Div {
    let c = theme.colors();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(3.))
        .p(px(3.))
        .rounded_full()
        .bg(c.glass)
        .border_1()
        .border_color(c.hair)
        .shadow(vec![shadow(0., 1., 0., 0., c.glass_rim, true)])
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// `.tb-btn` holding a 16px icon at the toolbar's 1.7 stroke.
pub struct ToolbarButton {
    id: ElementId,
    icon: IconName,
    tip: SharedString,
    pressed: bool,
    disabled: bool,
    on_click: Option<ClickHandler>,
}

pub fn tb_btn(
    id: impl Into<ElementId>,
    icon: IconName,
    tip: impl Into<SharedString>,
) -> ToolbarButton {
    ToolbarButton {
        id: id.into(),
        icon,
        tip: tip.into(),
        pressed: false,
        disabled: false,
        on_click: None,
    }
}

impl ToolbarButton {
    pub fn pressed(mut self, pressed: bool) -> Self {
        self.pressed = pressed;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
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
        let mut button = div()
            .id(self.id)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(l.control_gap))
            .h(px(l.control_height))
            .min_w(px(l.control_height))
            .px(px(l.control_pad_x))
            .rounded_full()
            .text_color(c.foreground)
            .child(icon(self.icon, 16., 1.7).text_color(c.foreground))
            .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into());
        if self.pressed {
            // The on segment of a capsule: a raised paper chip.
            button =
                button
                    .bg(c.paper)
                    .shadow(vec![shadow(0., 1., 2., 0., mix(black(), 9.), false)]);
        }
        if self.disabled {
            button = button.opacity(0.4);
        } else {
            let fill = c.fill;
            button = button.hover(move |s| s.bg(fill));
            if let Some(on_click) = self.on_click {
                button = button.on_click(on_click);
            }
        }
        button.into_any_element()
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
