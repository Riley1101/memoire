//! The two pictures home and a binder are made of: an open folder with pages
//! tucked in, in a binder's colour, and a sheet of paper with its top corner
//! folded down, showing the opening of a writing.

use gpui::{
    AnyElement, Bounds, FontWeight, Hsla, IntoElement, ParentElement, PathBuilder, Pixels, Point,
    Styled, Window, black, canvas, div, linear_color_stop, linear_gradient, point, px, white,
};

use crate::theme::{self, Theme};

const FOLDER_W: f32 = 220.;
const FOLDER_H: f32 = 140.;

pub const FOLDER_SIZE: (f32, f32) = (176., 112.);
pub const PAGE_SIZE: (f32, f32) = (104., 134.);
pub const SCENE_SIZE: (f32, f32) = (164., 212.);

fn paper(theme: &Theme) -> Hsla {
    let c = theme.colors();
    match theme.appearance {
        theme::Appearance::Light => c.card.into(),
        theme::Appearance::Dark => Hsla::from(c.secondary).blend(white().opacity(0.07)),
    }
}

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

fn turned(x: f32, y: f32, w: f32, h: f32, degrees: f32) -> impl Fn(f32, f32) -> (f32, f32) {
    let (sin, cos) = degrees.to_radians().sin_cos();
    move |u, v| {
        let (u, v) = (u.min(w), v.min(h));
        (x + u * cos - v * sin, y + u * sin + v * cos)
    }
}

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

fn sheet(size: (f32, f32), ear: f32, text: gpui::Div, fade: f32, theme: &Theme) -> AnyElement {
    let c = theme.colors();
    let paper = paper(theme);
    let fold = paper.blend(Hsla::from(c.foreground).opacity(0.14));
    let (w, h) = size;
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
            for (dy, alpha) in [(3., 0.05), (1., 0.10)] {
                let shade = move |x: f32, y: f32| at(x, y + dy);
                paint(
                    rounded(&sheet, &radii, shade),
                    black().opacity(alpha),
                    window,
                );
            }
            paint(rounded(&sheet, &radii, at), paper, window);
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
    let fade = div()
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(px(fade))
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
        .child(
            text.absolute()
                .inset_0()
                .overflow_hidden()
                .font_family(theme::SERIF),
        )
        .child(fade)
        .into_any_element()
}

pub fn page(title: &str, opening: &str, theme: &Theme) -> AnyElement {
    let c = theme.colors();
    let ear = 22.;
    let text = div()
        .pt(px(12.))
        .pl(px(11.))
        .pr(px(10.))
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
    sheet(PAGE_SIZE, ear, text, 40., theme)
}

pub fn scene(synopsis: &str, opening: &str, theme: &Theme) -> AnyElement {
    let c = theme.colors();
    let text = div().pt(px(34.)).px(px(15.));
    let text = if synopsis.is_empty() {
        text.text_size(px(10.))
            .line_height(px(15.))
            .text_color(c.muted_foreground)
            .child(opening.to_string())
    } else {
        text.text_size(px(13.5))
            .line_height(px(19.))
            .text_color(c.reading_foreground)
            .child(synopsis.to_string())
    };
    sheet(SCENE_SIZE, 30., text, 32., theme)
}
