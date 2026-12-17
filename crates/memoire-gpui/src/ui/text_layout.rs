//! Hit-testing and caret placement on wrapped text laid out by GPUI
//! (`StyledText`'s `TextLayout`), for the editor and the multi-line field.
//! GPUI puts a byte that starts a soft-wrapped row at the end of the row
//! above; these keep a caret, a click and a selection on the row the text
//! is actually drawn on.

use std::ops::Range;

use gpui::{Bounds, Pixels, Point, TextLayout, WrapBoundary, WrappedLineLayout, point, px};

/// The byte index nearest a window point, rounding to the closer side of a
/// character the way a click should. `TextLayout::index_for_position` answers
/// "which glyph is this", which puts a click on a glyph's right half before it.
pub fn closest_index(layout: &TextLayout, at: Point<Pixels>) -> usize {
    let bounds = layout.bounds();
    let line_height = layout.line_height();
    let lines = layout.line_layouts();
    let mut origin = bounds.origin;
    let mut start = 0;
    for (i, line) in lines.iter().enumerate() {
        let height = line.size(line_height).height;
        if at.y < origin.y + height || i + 1 == lines.len() {
            let local = point(
                at.x - origin.x,
                (at.y - origin.y).clamp(px(0.), height - px(1.)),
            );
            let (Ok(index) | Err(index)) = line.closest_index_for_position(local, line_height);
            // The right edge of a wrapped row gives the index the next row
            // starts at, which is drawn down there: keep to this row.
            let row = (local.y / line_height) as usize;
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

/// The byte a soft wrap's lower row starts at.
fn wrap_index(line: &WrappedLineLayout, wrap: &WrapBoundary) -> usize {
    line.runs()[wrap.run_ix].glyphs[wrap.glyph_ix].index
}

/// The byte of the last glyph on the row a soft wrap ends.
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

/// Where the caret before `byte` is drawn. GPUI places a byte that starts a
/// soft-wrapped row at the end of the row above; typing there lands on the
/// lower row, so the caret goes at its start.
pub fn caret_origin(layout: &TextLayout, byte: usize) -> Option<Point<Pixels>> {
    let bounds = layout.bounds();
    let line_height = layout.line_height();
    let mut y = bounds.top();
    let mut start = 0;
    for line in layout.line_layouts() {
        let end = start + line.len();
        if byte <= end {
            let row = line
                .wrap_boundaries()
                .iter()
                .position(|wrap| wrap_index(&line, wrap) == byte - start);
            return match row {
                Some(row) => Some(point(bounds.left(), y + line_height * (row + 1) as f32)),
                None => layout.position_for_index(byte),
            };
        }
        y += line.size(line_height).height;
        start = end + 1;
    }
    layout.position_for_index(byte)
}

/// Rectangles covering a byte range, one per visual line it touches.
pub fn range_rects(
    layout: &TextLayout,
    range: Range<usize>,
    bounds: Bounds<Pixels>,
    line_height: Pixels,
) -> Vec<Bounds<Pixels>> {
    let start = caret_origin(layout, range.start).unwrap_or(bounds.origin);
    let end = layout
        .position_for_index(range.end)
        .unwrap_or(point(bounds.right(), bounds.bottom() - line_height));
    // A selection running past this block's end shows a sliver for the break.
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

