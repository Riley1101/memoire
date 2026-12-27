//! Where the notes go: whether the margin has room for cards, how far the
//! page has to move over for them, and how cards share the margin's height.

use crate::theme::PageWidth;

pub const CARD: f32 = 264.;
pub const EDGE: f32 = 44.;
const CLEAR: f32 = 24.;
const GAP: f32 = 12.;
const LEAST_TEXT: f32 = 420.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Cards { gutter: f32, left: f32 },
    Dots,
}

pub fn place(pane: f32, width: PageWidth, padding: f32) -> Place {
    let need = CARD + EDGE + CLEAR;
    let mut gutter = 0.;
    while gutter <= need {
        let room = pane - gutter;
        let page = width.fit(room);
        let text = page - 2. * padding;
        let right = f32::midpoint(room, page) - padding;
        if text < LEAST_TEXT {
            return Place::Dots;
        }
        if pane - right >= need {
            return Place::Cards {
                gutter,
                left: right + CLEAR,
            };
        }
        gutter += 4.;
    }
    Place::Dots
}

pub fn stack(wanted: &[(f32, f32)], lit: Option<usize>) -> Vec<f32> {
    let mut tops: Vec<f32> = wanted.iter().map(|(top, _)| *top).collect();
    let pinned = lit.unwrap_or(0).min(tops.len().saturating_sub(1));
    for i in pinned + 1..tops.len() {
        tops[i] = tops[i].max(tops[i - 1] + wanted[i - 1].1 + GAP);
    }
    for i in (0..pinned).rev() {
        tops[i] = tops[i].min(tops[i + 1] - wanted[i].1 - GAP);
    }
    tops
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_page_moves_over_and_a_narrow_one_gets_dots() {
        let Place::Cards { gutter, left } = place(1180., PageWidth::Default, 63.) else {
            panic!("no room at 1180");
        };
        assert!(gutter > 0. && left + CARD + EDGE <= 1180.);
        assert_eq!(place(760., PageWidth::Default, 63.), Place::Dots);
        assert_eq!(place(0., PageWidth::Default, 63.), Place::Dots);
        assert!(matches!(
            place(2400., PageWidth::Narrow, 63.),
            Place::Cards { gutter: 0., .. }
        ));
    }

    #[test]
    fn cards_never_overlap_and_the_lit_one_stays_level() {
        let wanted = [(100., 80.), (110., 80.), (120., 80.), (500., 80.)];
        assert_eq!(stack(&wanted, None), [100., 192., 284., 500.]);
        assert_eq!(stack(&wanted, Some(2)), [-64., 28., 120., 500.]);
        assert!(stack(&[], Some(0)).is_empty());
        assert_eq!(stack(&[(10., 80.)], Some(4)), [10.]);
    }
}
