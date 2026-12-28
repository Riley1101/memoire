//! The history panel: every saved version of the open
//! writing, newest first, on a git-style graph. Clicking one goes back to it. Autosaves
//! from before they shared a version are folded into the last of their sitting.

use gpui::{
    Bounds, Context, EventEmitter, Hsla, InteractiveElement, IntoElement, ParentElement,
    PathBuilder, Pixels, Render, SharedString, StatefulInteractiveElement, Styled, Window, canvas,
    div, fill, point, prelude::*, px, size, uniform_list,
};
use memoire_core::undotree::{HistorySummary, NodeSummary};
use std::rc::Rc;

use crate::theme;
use crate::ui::Chrome;

const ROW_HEIGHT: f32 = 44.;
const LANE_WIDTH: f32 = 14.;
const DOT_RADIUS: f32 = 4.;
const DOT_OFFSET: f32 = 9.;

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: usize,
    pub lane: usize,
    pub parent_lane: Option<usize>,
    pub branch_start: bool,
    pub has_incoming: bool,
    pub root: bool,
    pub current: bool,
    pub preview: String,
    pub created_at: Option<i64>,
    pub passthrough: Vec<usize>,
}

fn unfolded(history: &HistorySummary) -> Vec<NodeSummary> {
    let nodes = &history.nodes;
    let mut shown = nodes.clone();
    for (id, node) in nodes.iter().enumerate() {
        let mut parent = node.parent;
        while let Some(p) = parent.filter(|p| nodes[p.0].folded) {
            parent = nodes[p.0].parent;
        }
        shown[id].parent = parent;
        for child in &mut shown[id].children {
            while nodes[child.0].folded {
                *child = nodes[child.0].children[0];
            }
        }
    }
    shown
}

pub fn layout(history: &HistorySummary) -> (Vec<Row>, usize) {
    let nodes = &unfolded(history);
    let Some(root) = nodes.iter().position(|n| n.parent.is_none()) else {
        return (Vec::new(), 0);
    };
    let mut lane_of: Vec<Option<usize>> = vec![None; nodes.len()];
    let mut next_lane = 1;
    let mut stack = vec![(root, Some(0))];
    while let Some((id, lane)) = stack.pop() {
        let lane = lane.unwrap_or_else(|| {
            next_lane += 1;
            next_lane - 1
        });
        lane_of[id] = Some(lane);
        let kids = &nodes[id].children;
        for kid in kids.iter().skip(1).rev() {
            stack.push((kid.0, None));
        }
        if let Some(first) = kids.first() {
            stack.push((first.0, Some(lane)));
        }
    }
    let lanes = next_lane;
    let mut range: Vec<Option<(usize, usize)>> = vec![None; lanes];
    for (id, lane) in lane_of.iter().enumerate() {
        if let Some(lane) = lane {
            let r = range[*lane].get_or_insert((id, id));
            r.0 = r.0.min(id);
            r.1 = r.1.max(id);
        }
    }
    for lane in 1..lanes {
        let Some((start, _)) = range[lane] else {
            continue;
        };
        let parent_lane = nodes[start].parent.and_then(|p| lane_of[p.0]);
        if let Some(Some((_, end))) = parent_lane.map(|l| &mut range[l]) {
            *end = (*end).max(start - 1);
        }
    }
    let current = history.current.map(|c| c.0);
    let rows = (0..nodes.len())
        .rev()
        .filter_map(|id| {
            let lane = lane_of[id]?;
            let (min, max) = range[lane]?;
            let parent = nodes[id].parent.map(|p| p.0);
            let parent_lane = parent.and_then(|p| lane_of[p]);
            Some(Row {
                id,
                lane,
                parent_lane,
                branch_start: parent.is_some() && id == min && parent_lane != Some(lane),
                has_incoming: id != max,
                root: parent.is_none(),
                current: Some(id) == current,
                preview: nodes[id].preview.clone(),
                created_at: nodes[id].created_at,
                passthrough: (0..lanes)
                    .filter(|&l| l != lane)
                    .filter(|&l| range[l].is_some_and(|(a, b)| a <= id && id <= b))
                    .collect(),
            })
        })
        .collect();
    (rows, lanes)
}

fn stamp(ms: Option<i64>) -> Option<String> {
    use chrono::{Local, TimeZone};
    let at = Local.timestamp_millis_opt(ms?).single()?;
    Some(if at.date_naive() == Local::now().date_naive() {
        at.format("%I:%M %p").to_string()
    } else {
        at.format("%b %-d").to_string()
    })
}

pub enum HistoryEvent {
    Goto(usize),
}

pub struct HistoryPanel {
    title: String,
    rows: Rc<Vec<Row>>,
    lanes: usize,
}

impl EventEmitter<HistoryEvent> for HistoryPanel {}

impl HistoryPanel {
    pub fn new(title: String, history: Option<HistorySummary>) -> Self {
        let mut panel = Self {
            title,
            rows: Rc::default(),
            lanes: 0,
        };
        panel.set_history(history);
        panel
    }

    pub fn set_history(&mut self, history: Option<HistorySummary>) {
        let (rows, lanes) = history.as_ref().map(layout).unwrap_or_default();
        self.rows = Rc::new(rows);
        self.lanes = lanes;
    }
}

impl Render for HistoryPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let c = theme.colors();
        let lanes_width = self.lanes.max(1) as f32 * LANE_WIDTH + 6.;
        let colors: [Hsla; 2] = [c.primary.into(), c.teal.into()];
        let rows = self.rows.clone();
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .px(px(20.))
            .pt(px(16.))
            .pb(px(12.))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(c.muted_foreground)
                    .child("History"),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .meta(&theme)
                    .child(self.title.clone()),
            );
        let body = if rows.is_empty() {
            div()
                .p(px(16.))
                .text_size(px(14.))
                .text_color(c.muted_foreground)
                .child("No history yet.")
                .into_any_element()
        } else {
            let background: Hsla = c.background.into();
            uniform_list(
                "versions",
                rows.len(),
                cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                    let theme = theme::theme(cx);
                    let c = theme.colors();
                    range
                        .map(|ix| {
                            let row = rows[ix].clone();
                            let graph = row.clone();
                            let stamp = stamp(row.created_at);
                            let mut label = format!("v{}", row.id);
                            if let Some(stamp) = &stamp {
                                label.push_str(&format!(" · {stamp}"));
                            }
                            if row.current {
                                label.push_str(" · current");
                            }
                            let id = row.id;
                            div()
                                .id(ix)
                                .relative()
                                .h(px(ROW_HEIGHT))
                                .pl(px(lanes_width + 4.))
                                .pr(px(8.))
                                .rounded(px(theme.layout().radius_field))
                                .when(!row.current, |r| {
                                    r.cursor_pointer().hover(|r| r.bg(c.fill)).on_click(
                                        cx.listener(move |_, _, _, cx| {
                                            cx.emit(HistoryEvent::Goto(id));
                                        }),
                                    )
                                })
                                .child(
                                    canvas(
                                        |_, _, _| {},
                                        move |bounds, _, window, _| {
                                            paint_rail(&graph, bounds, colors, background, window);
                                        },
                                    )
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .w(px(lanes_width))
                                    .h(px(ROW_HEIGHT)),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .text_size(px(12.))
                                        .line_height(px(18.))
                                        .text_color(if row.current {
                                            c.primary
                                        } else {
                                            c.muted_foreground
                                        })
                                        .child(SharedString::from(label))
                                        .when(row.branch_start && !row.current, |r| {
                                            r.child(
                                                div()
                                                    .rounded_full()
                                                    .bg(c.fill)
                                                    .px(px(6.))
                                                    .text_size(px(11.))
                                                    .line_height(px(14.))
                                                    .child("branch"),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(12.))
                                        .line_height(px(16.))
                                        .text_color(if row.current {
                                            c.foreground
                                        } else {
                                            c.muted_foreground
                                        })
                                        .child(if row.preview.is_empty() {
                                            "Empty".to_string()
                                        } else {
                                            row.preview
                                        }),
                                )
                                .into_any_element()
                        })
                        .collect()
                }),
            )
            .flex_1()
            .px(px(12.))
            .into_any_element()
        };
        div()
            .well(&theme)
            .flex()
            .flex_col()
            .flex_none()
            .w(px(crate::library::SIDE_PANEL_WIDTH))
            .h_full()
            .rounded(px(12.))
            .overflow_hidden()
            .font_family(theme::system_ui())
            .child(header)
            .child(body)
    }
}

fn paint_rail(
    row: &Row,
    bounds: Bounds<Pixels>,
    colors: [Hsla; 2],
    background: Hsla,
    window: &mut Window,
) {
    let x = |lane: usize| bounds.left() + px(lane as f32 * LANE_WIDTH + LANE_WIDTH / 2.);
    let top = bounds.top();
    let dot = top + px(DOT_OFFSET);
    let bottom = top + px(ROW_HEIGHT);
    let color = colors[row.lane % 2];
    let mut line = |from: gpui::Point<Pixels>, to: gpui::Point<Pixels>, color: Hsla| {
        let mut path = PathBuilder::stroke(px(1.5));
        path.move_to(from);
        path.line_to(to);
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    };
    for &lane in &row.passthrough {
        line(
            point(x(lane), top),
            point(x(lane), bottom),
            colors[lane % 2],
        );
    }
    let here = x(row.lane);
    if row.has_incoming {
        line(point(here, top), point(here, dot), color);
    }
    match (row.branch_start, row.parent_lane) {
        (true, Some(parent)) => {
            let there = x(parent);
            let mut path = PathBuilder::stroke(px(1.5));
            path.move_to(point(here, dot));
            path.cubic_bezier_to(
                point(there, bottom),
                point(here, dot + px(ROW_HEIGHT / 2.)),
                point(there, dot + px(ROW_HEIGHT / 3.)),
            );
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        }
        _ if !row.root => line(point(here, dot), point(here, bottom), color),
        _ => {}
    }
    let circle = |r: f32| {
        Bounds::new(
            point(here - px(r), dot - px(r)),
            size(px(2. * r), px(2. * r)),
        )
    };
    if row.current {
        window.paint_quad(
            fill(circle(DOT_RADIUS + 5.), color.opacity(0.25)).corner_radii(px(DOT_RADIUS + 5.)),
        );
    }
    window.paint_quad(
        fill(
            circle(DOT_RADIUS),
            if row.current { color } else { background },
        )
        .corner_radii(px(DOT_RADIUS))
        .border_widths(px(1.5))
        .border_color(color),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use memoire_core::undotree::NodeIndex;

    fn history(parents: &[Option<usize>], current: usize) -> HistorySummary {
        let mut nodes: Vec<NodeSummary> = parents
            .iter()
            .map(|p| NodeSummary {
                parent: p.map(NodeIndex),
                children: Vec::new(),
                created_at: None,
                preview: String::new(),
                folded: false,
            })
            .collect();
        for (id, p) in parents.iter().enumerate() {
            if let Some(p) = p {
                nodes[*p].children.push(NodeIndex(id));
            }
        }
        HistorySummary {
            nodes,
            current: Some(NodeIndex(current)),
        }
    }

    #[test]
    fn a_straight_history_is_one_lane() {
        let (rows, lanes) = layout(&history(&[None, Some(0), Some(1)], 2));
        assert_eq!(lanes, 1);
        assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), [2, 1, 0]);
        assert!(rows[0].current && !rows[0].has_incoming);
        assert!(rows[2].root && rows[2].has_incoming);
    }

    #[test]
    fn folded_versions_leave_no_gap_in_the_line() {
        let mut history = history(&[None, Some(0), Some(1), Some(2), Some(0)], 3);
        history.nodes[1].folded = true;
        history.nodes[2].folded = true;
        let (rows, lanes) = layout(&history);
        assert_eq!(lanes, 2);
        assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), [4, 3, 0]);
        assert!(rows[1].current && rows[1].parent_lane == Some(0));
        assert!(rows[0].branch_start && rows[2].has_incoming);
    }

    #[test]
    fn going_back_and_writing_opens_a_lane() {
        let (rows, lanes) = layout(&history(&[None, Some(0), Some(1), Some(1)], 3));
        assert_eq!(lanes, 2);
        let v3 = &rows[0];
        assert_eq!((v3.id, v3.lane, v3.parent_lane), (3, 1, Some(0)));
        assert!(v3.branch_start && v3.current);
        let v2 = &rows[1];
        assert_eq!((v2.id, v2.lane), (2, 0));
        assert_eq!(v2.passthrough, Vec::<usize>::new());
    }

    #[test]
    fn a_branch_newer_than_its_parent_lane_still_joins_it() {
        let parents = [None, Some(0), Some(1), Some(2), Some(1), Some(4), Some(2)];
        let (rows, _) = layout(&history(&parents, 5));
        let row = |id: usize| rows.iter().find(|r| r.id == id).unwrap();
        assert!(row(6).branch_start && row(6).parent_lane == Some(0));
        assert!(row(5).passthrough.contains(&0));
        assert!(row(4).passthrough.contains(&0));
        assert!(row(3).has_incoming);
        assert!(!row(6).passthrough.contains(&0));
    }

    #[test]
    fn a_long_history_does_not_recurse() {
        let parents: Vec<Option<usize>> = std::iter::once(None)
            .chain((0..100_000).map(Some))
            .collect();
        let (rows, lanes) = layout(&history(&parents, 100_000));
        assert_eq!((rows.len(), lanes), (100_001, 1));
    }
}
