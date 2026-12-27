//! Hit-testing and caret placement on wrapped text laid out by GPUI
//! (`StyledText`'s `TextLayout`), for the editor and the multi-line field.
//! GPUI puts a byte that starts a soft-wrapped row at the end of the row
//! above; these keep a caret, a click and a selection on the row the text
//! is actually drawn on. GPUI also measures every row from the left edge, even
//! when it paints them centred: [`Placed`] knows which, and answers in the
//! places the text is painted.

use std::ops::Range;

use gpui::{Bounds, Pixels, Point, TextLayout, WrapBoundary, WrappedLineLayout, point, px};

#[derive(Clone)]
pub struct Placed {
    layout: TextLayout,
    centred: bool,
}

impl From<TextLayout> for Placed {
    fn from(layout: TextLayout) -> Self {
        Self::new(layout, false)
    }
}

impl Placed {
    pub fn new(layout: TextLayout, centred: bool) -> Self {
        Self { layout, centred }
    }

    pub fn bounds(&self) -> Bounds<Pixels> {
        self.layout.bounds()
    }

    pub fn line_height(&self) -> Pixels {
        self.layout.line_height()
    }

    pub fn position_for_index(&self, index: usize) -> Option<Point<Pixels>> {
        let at = self.layout.position_for_index(index)?;
        Some(point(at.x + self.shift_at(at.y), at.y))
    }

    fn index_for_position(&self, at: Point<Pixels>) -> Result<usize, usize> {
        self.layout
            .index_for_position(point(at.x - self.shift_at(at.y), at.y))
    }

    fn shift_at(&self, y: Pixels) -> Pixels {
        if !self.centred {
            return px(0.);
        }
        let line_height = self.line_height();
        let mut top = self.bounds().top();
        for line in self.layout.line_layouts() {
            let height = line.size(line_height).height;
            if y < top + height - px(0.5) {
                let row = ((y - top) / line_height + 0.01).max(0.) as usize;
                return self.shift(&line, row);
            }
            top += height;
        }
        px(0.)
    }

    fn shift(&self, line: &WrappedLineLayout, row: usize) -> Pixels {
        if !self.centred {
            return px(0.);
        }
        let wraps = line.wrap_boundaries();
        let x = |wrap: &WrapBoundary| line.runs()[wrap.run_ix].glyphs[wrap.glyph_ix].position.x;
        let start = row
            .checked_sub(1)
            .and_then(|above| wraps.get(above))
            .map_or(px(0.), x);
        let end = wraps.get(row).map_or(line.unwrapped_layout.width, x);
        (self.bounds().size.width - (end - start)) / 2.
    }
}

pub fn closest_index(layout: &Placed, at: Point<Pixels>) -> usize {
    let bounds = layout.bounds();
    let line_height = layout.line_height();
    let lines = layout.layout.line_layouts();
    let mut origin = bounds.origin;
    let mut start = 0;
    for (i, line) in lines.iter().enumerate() {
        let height = line.size(line_height).height;
        if at.y < origin.y + height || i + 1 == lines.len() {
            let y = (at.y - origin.y).clamp(px(0.), height - px(1.));
            let row = (y / line_height) as usize;
            let local = point(at.x - origin.x - layout.shift(line, row), y);
            let (Ok(index) | Err(index)) = line.closest_index_for_position(local, line_height);
            let index = match line.wrap_boundaries().get(row) {
                Some(wrap) if index == wrap_index(line, wrap) => {
                    glyph_before(line, wrap).unwrap_or(index)
                }
                _ => index,
            };
            return start + index;
        }
        origin.y += height;
        start += line.len() + 1;
    }
    0
}

fn wrap_index(line: &WrappedLineLayout, wrap: &WrapBoundary) -> usize {
    line.runs()[wrap.run_ix].glyphs[wrap.glyph_ix].index
}

fn glyph_before(line: &WrappedLineLayout, wrap: &WrapBoundary) -> Option<usize> {
    let runs = line.runs();
    if wrap.glyph_ix > 0 {
        return Some(runs[wrap.run_ix].glyphs[wrap.glyph_ix - 1].index);
    }
    runs[..wrap.run_ix]
        .iter()
        .rev()
        .find_map(|run| run.glyphs.last().map(|glyph| glyph.index))
}

pub fn caret_origin(layout: &Placed, byte: usize) -> Option<Point<Pixels>> {
    let bounds = layout.bounds();
    let line_height = layout.line_height();
    let mut y = bounds.top();
    let mut start = 0;
    for line in layout.layout.line_layouts() {
        let end = start + line.len();
        if byte <= end {
            let row = line
                .wrap_boundaries()
                .iter()
                .position(|wrap| wrap_index(&line, wrap) == byte - start);
            return match row {
                Some(row) => Some(point(
                    bounds.left() + layout.shift(&line, row + 1),
                    y + line_height * (row + 1) as f32,
                )),
                None => layout.position_for_index(byte),
            };
        }
        y += line.size(line_height).height;
        start = end + 1;
    }
    layout.position_for_index(byte)
}

pub fn line_rects(
    layout: &Placed,
    range: Range<usize>,
    bounds: Bounds<Pixels>,
    line_height: Pixels,
) -> Vec<Bounds<Pixels>> {
    let (Some(start), Some(end)) = (
        caret_origin(layout, range.start),
        layout.position_for_index(range.end),
    ) else {
        return Vec::new();
    };
    let text_end = |y: Pixels| {
        let (Ok(at) | Err(at)) =
            layout.index_for_position(point(bounds.right(), y + line_height / 2.));
        (0..=4)
            .filter_map(|back| layout.position_for_index(at.checked_sub(back)?))
            .find(|end| (end.y - y).abs() < px(1.))
            .map_or(bounds.right(), |end| end.x)
    };
    let last = ((end.y - start.y) / line_height).round().max(0.) as usize;
    (0..=last)
        .map(|line| {
            let y = start.y + line_height * line as f32;
            let left = if line == 0 {
                start.x
            } else {
                bounds.left() + layout.shift_at(y)
            };
            let right = if line == last { end.x } else { text_end(y) };
            Bounds::from_corners(point(left, y), point(right.max(left), y + line_height))
        })
        .collect()
}

pub fn range_rects(
    layout: &Placed,
    range: Range<usize>,
    bounds: Bounds<Pixels>,
    line_height: Pixels,
) -> Vec<Bounds<Pixels>> {
    if layout.centred && !range.is_empty() {
        return line_rects(layout, range, bounds, line_height);
    }
    let start = caret_origin(layout, range.start).unwrap_or(bounds.origin);
    let end = layout
        .position_for_index(range.end)
        .unwrap_or(point(bounds.right(), bounds.bottom() - line_height));
    let end_x = |x: Pixels| {
        if x == start.x && range.is_empty() {
            x + px(6.)
        } else {
            x
        }
    };
    if start.y == end.y {
        return vec![Bounds::from_corners(
            start,
            point(end_x(end.x), end.y + line_height),
        )];
    }
    let mut rects = vec![Bounds::from_corners(
        start,
        point(bounds.right(), start.y + line_height),
    )];
    if end.y > start.y + line_height {
        rects.push(Bounds::from_corners(
            point(bounds.left(), start.y + line_height),
            point(bounds.right(), end.y),
        ));
    }
    rects.push(Bounds::from_corners(
        point(bounds.left(), end.y),
        point(end.x, end.y + line_height),
    ));
    rects
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{IntoElement, ParentElement, Styled, StyledText, TestAppContext, div, size};

    const TEXT: &str = "The road across the marsh to the far landing";

    fn drawn(centred: bool, cx: &mut TestAppContext) -> Placed {
        let cx = cx.add_empty_window();
        let styled = StyledText::new(TEXT);
        let placed = Placed::new(styled.layout().clone(), centred);
        cx.draw(
            point(px(30.), px(20.)),
            size(px(200.), px(400.)),
            move |_, _| {
                div()
                    .w(px(200.))
                    .text_size(px(16.))
                    .line_height(px(20.))
                    .text_center()
                    .child(styled)
                    .into_any_element()
            },
        );
        placed
    }

    #[gpui::test]
    fn a_click_on_centred_text_lands_where_the_caret_is_drawn(cx: &mut TestAppContext) {
        let placed = drawn(true, cx);
        assert!(placed.bounds().size.height > px(20.), "the text wraps");
        for index in 0..=TEXT.len() {
            let caret = caret_origin(&placed, index).expect("a caret");
            let at = point(caret.x - px(0.1), caret.y + px(10.));
            assert_eq!(closest_index(&placed, at), index);
        }
    }

    #[gpui::test]
    fn each_row_of_centred_text_has_the_same_room_on_both_sides(cx: &mut TestAppContext) {
        let placed = drawn(true, cx);
        let bounds = placed.bounds();
        let rows = range_rects(&placed, 0..TEXT.len(), bounds, px(20.));
        assert!(rows.len() > 1);
        let last = rows.last().expect("a row");
        for row in &rows {
            assert!(row.left() > bounds.left() && row.right() < bounds.right());
        }
        let (before, after) = (last.left() - bounds.left(), bounds.right() - last.right());
        assert!((before - after).abs() < px(0.5), "{before:?} and {after:?}");
    }

    #[gpui::test]
    fn text_that_is_not_centred_starts_at_the_left(cx: &mut TestAppContext) {
        let placed = drawn(false, cx);
        let caret = caret_origin(&placed, 0).expect("a caret");
        assert_eq!(caret.x, placed.bounds().left());
    }
}
