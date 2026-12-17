//! The two pictures home and a binder are made of: an open folder with pages
//! tucked in, in a binder's colour, and a sheet of paper with its top corner
//! folded down, showing the opening of a writing.

use gpui::{
    AnyElement, Bounds, FontWeight, Hsla, IntoElement, ParentElement, PathBuilder, Pixels, Point,
    Styled, Window, black, canvas, div, linear_color_stop, linear_gradient, point, px, white,
};

use crate::theme::{self, Theme};

/// The folder's drawing box, in the units its shape is written in.
const FOLDER_W: f32 = 220.;
const FOLDER_H: f32 = 140.;

/// How big a folder draws.
pub const FOLDER_SIZE: (f32, f32) = (176., 112.);
/// How big a page draws.
pub const PAGE_SIZE: (f32, f32) = (104., 134.);

/// What a page is drawn on: the card in light, a sheet a step above the
/// panel in dark.
fn paper(theme: &Theme) -> Hsla {
    let c = theme.colors();
    match theme.appearance {
        theme::Appearance::Light => c.card.into(),
        theme::Appearance::Dark => Hsla::from(c.secondary).blend(white().opacity(0.07)),
    }
}

/// A polygon with each corner rounded by its radius.
fn rounded(
    points: &[(f32, f32)],
    radii: &[f32],
    at: impl Fn(f32, f32) -> Point<Pixels>,
) -> PathBuilder {
    let mut path = PathBuilder::fill();
    let n = points.len();
    for i in 0..n {
        let (px_, py_) = points[i];
        let (ax, ay) = points[(i + n - 1) % n];
        let (bx, by) = points[(i + 1) % n];
        let r = radii[i];
        let towards = |(x, y): (f32, f32), d: f32| {
            let (dx, dy) = (x - px_, y - py_);
            let len = (dx * dx + dy * dy).sqrt().max(0.001);
            let d = d.min(len / 2.);
            (px_ + dx / len * d, py_ + dy / len * d)
        };
        let (sx, sy) = towards((ax, ay), r);
        let (ex, ey) = towards((bx, by), r);
        if i == 0 {
            path.move_to(at(sx, sy));
        } else {
            path.line_to(at(sx, sy));
        }
        if r > 0. {
            path.curve_to(at(ex, ey), at(px_, py_));
        }
    }
    path.close();
    path
}

/// A rectangle turned by `degrees` about its top-left corner, as SVG's
/// `translate(x y) rotate(r)` turns it.
fn turned(x: f32, y: f32, w: f32, h: f32, degrees: f32) -> impl Fn(f32, f32) -> (f32, f32) {
    let (sin, cos) = degrees.to_radians().sin_cos();
    move |u, v| {
        let (u, v) = (u.min(w), v.min(h));
        (x + u * cos - v * sin, y + u * sin + v * cos)
    }
}

/// An open folder in `colour`, with two pages showing over its back. `pages`
/// is how many (an empty folder shows none).
pub fn folder(colour: Hsla, theme: &Theme, pages: usize, badge: Option<String>) -> AnyElement {
    let c = theme.colors();
    let paper = paper(theme);
    let ink = Hsla::from(c.foreground).opacity(0.16);
    let back = colour.blend(black().opacity(0.22));
    let (w, h) = FOLDER_SIZE;
    let drawing = canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, _, window: &mut Window, _| {
            let scale = f32::from(bounds.size.width) / FOLDER_W;
            let origin = bounds.origin;
            let at =
                move |x: f32, y: f32| point(origin.x + px(x * scale), origin.y + px(y * scale));
            let paint = |path: PathBuilder, color: Hsla, window: &mut Window| {
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            };
            // The back, its tab up on the left.
            paint(
                rounded(
                    &[
                        (30., 14.),
                        (78., 14.),
                        (88., 24.),
                        (180., 24.),
                        (180., 122.),
                        (30., 122.),
                    ],
                    &[8., 2., 2., 8., 0., 0.],
                    at,
                ),
                back,
                window,
            );
            // The pages, each a little askew.
            for &(x, y, degrees) in [(58., 12., -8.), (100., 8., 6.)].iter().take(pages) {
                let p = turned(x, y, 78., 96., degrees);
                let corners = [p(0., 0.), p(78., 0.), p(78., 96.), p(0., 96.)];
                paint(rounded(&corners, &[6.; 4], at), paper, window);
                for (left, top, len) in [
                    (12., 18., 44.),
                    (12., 28., 54.),
                    (12., 38., 50.),
                    (12., 48., 36.),
                ] {
                    let mut line = PathBuilder::stroke(px(3. * scale));
                    let (ax, ay) = p(left, top);
                    let (bx, by) = p(left + len, top);
                    line.move_to(at(ax, ay));
                    line.line_to(at(bx, by));
                    paint(line, ink, window);
                }
            }
            // The front, lower on the left than the right.
            let front = [
                (24., 48.),
                (84., 48.),
                (92., 40.),
                (196., 40.),
                (196., 134.),
                (24., 134.),
            ];
            paint(
                rounded(&front, &[8., 2., 2., 8., 8., 8.], at),
                colour,
                window,
            );
            let lip = [
                (24., 48.),
                (84., 48.),
                (92., 40.),
                (196., 40.),
                (196., 50.),
                (24., 58.),
            ];
            paint(
                rounded(&lip, &[8., 2., 2., 8., 0., 0.], at),
                white().opacity(0.14),
                window,
            );
        },
    )
    .size_full();
    div()
        .relative()
        .w(px(w))
        .h(px(h))
        .flex_none()
        .child(drawing)
        .children(badge.map(|text| {
            div()
                .absolute()
                .right(px(24. * w / FOLDER_W))
                .bottom(px(10. * h / FOLDER_H))
                .px(px(8.))
                .h(px(18.))
                .flex()
                .items_center()
                .rounded_full()
                .bg(black().opacity(0.24))
                .text_color(white())
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        }))
        .into_any_element()
}

/// A sheet with its top-right corner folded down, the writing's title and
/// opening words printed small on it.
pub fn page(title: &str, opening: &str, theme: &Theme) -> AnyElement {
    let c = theme.colors();
    let paper = paper(theme);
    let fold = paper.blend(Hsla::from(c.foreground).opacity(0.14));
    let (w, h) = PAGE_SIZE;
    let ear = 22.;
    let drawing = canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, _, window: &mut Window, _| {
            let origin = bounds.origin;
            let at = move |x: f32, y: f32| point(origin.x + px(x), origin.y + px(y));
            let sheet = [(0., 0.), (w - ear, 0.), (w, ear), (w, h), (0., h)];
            let radii = [4., 0., 0., 4., 4.];
            let paint = |path: PathBuilder, color: Hsla, window: &mut Window| {
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            };
            // A soft shadow under it: the sheet, offset, faint.
            for (dy, alpha) in [(3., 0.05), (1., 0.10)] {
                let shade = move |x: f32, y: f32| at(x, y + dy);
                paint(
                    rounded(&sheet, &radii, shade),
                    black().opacity(alpha),
                    window,
                );
            }
            paint(rounded(&sheet, &radii, at), paper, window);
            // The folded-down corner.
            paint(
                rounded(
                    &[(w - ear, 0.), (w - ear, ear), (w, ear)],
                    &[0., 4., 0.],
                    at,
                ),
                fold,
                window,
            );
        },
    )
    .absolute()
    .inset_0();
    let text = div()
        .absolute()
        .inset_0()
        .pt(px(12.))
        .pl(px(11.))
        .pr(px(10.))
        .overflow_hidden()
        .font_family(theme::SERIF)
        .child(
            div()
                .pr(px(ear - 6.))
                .mb(px(4.))
                .text_size(px(9.5))
                .line_height(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.reading_foreground)
                .line_clamp(2)
                .child(title.to_string()),
        )
        .child(
            div()
                .text_size(px(7.5))
                .line_height(px(11.5))
                .text_color(c.muted_foreground)
                .child(opening.to_string()),
        );
    // The words fade out before the foot of the page.
    let fade = div()
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(px(40.))
        .rounded_b(px(4.))
        .bg(linear_gradient(
            180.,
            linear_color_stop(paper.opacity(0.), 0.),
            linear_color_stop(paper, 0.85),
        ));
    div()
        .relative()
        .w(px(w))
        .h(px(h))
        .flex_none()
        .child(drawing)
        .child(text)
        .child(fade)
        .into_any_element()
}
