//! The part of a curve that shows through a clip's window.

use std::f64::consts::TAU;

use dutchman_core::drawing::{Frame, MAX_DEPTH};
use dutchman_core::Error;

use crate::entities::Entity;

/// How far past a window's edge, in millimeters, a point still counts as inside.
const EDGE: f64 = 1e-9;
/// Two parameters of an arc closer than this, in radians, are one.
const SAME_ANGLE: f64 = 1e-12;

/// A clip's window: a rectangle around the origin of its frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Window {
    frame: Frame,
    /// Half the width and height.
    half: [f64; 2],
}

/// The windows of a page, each with the one it lies in.
#[derive(Default)]
pub(crate) struct Windows(Vec<Nested>);

struct Nested {
    window: Window,
    outer: Option<usize>,
    depth: usize,
}

impl Windows {
    /// Adds a window and returns its number.
    pub(crate) fn add(&mut self, window: Window, outer: Option<usize>) -> Result<usize, Error> {
        let depth = outer
            .and_then(|index| self.0.get(index))
            .map_or(1, |outer| outer.depth + 1);
        if depth > MAX_DEPTH {
            return Err(Error::Encode(format!(
                "clips lie more than {MAX_DEPTH} deep in each other; take some of them apart in FreeCAD"
            )));
        }
        self.0.push(Nested {
            window,
            outer,
            depth,
        });
        Ok(self.0.len() - 1)
    }

    /// The window with this number and those around it, from the inside out.
    fn around(&self, index: Option<usize>) -> impl Iterator<Item = &Window> {
        let first = index.and_then(|index| self.0.get(index));
        std::iter::successors(first, move |nested| self.0.get(nested.outer?))
            .map(|nested| &nested.window)
    }

    /// Whether a point shows through the window with this number and those around it.
    pub(crate) fn hold(&self, index: Option<usize>, at: [f64; 2]) -> bool {
        self.around(index).all(|window| window.holds(at))
    }

    /// What shows of an entity through the window with this number and those around it, and
    /// whether it crosses an edge at which it cannot be cut.
    pub(crate) fn cut(&self, index: Option<usize>, entity: Entity) -> (Vec<Entity>, bool) {
        let mut shown = vec![entity];
        let mut uncut = false;
        for window in self.around(index) {
            let mut pieces = Vec::new();
            for entity in shown {
                match window.cut(entity) {
                    Cut::Pieces(cut) => pieces.extend(cut),
                    Cut::Uncut(entity) => {
                        uncut = true;
                        pieces.push(entity);
                    }
                }
            }
            shown = pieces;
        }
        (shown, uncut)
    }
}

/// What a window leaves of one entity.
enum Cut {
    Pieces(Vec<Entity>),
    /// The entity crosses an edge, and is left whole.
    Uncut(Entity),
}

impl Window {
    pub(crate) fn new(frame: Frame, [width, height]: [f64; 2]) -> Self {
        Self {
            frame,
            half: [width / 2.0, height / 2.0],
        }
    }

    /// A direction of the sheet, in the window's frame.
    fn turned(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        let (sin, cos) = self.frame.angle.sin_cos();
        [x * cos + y * sin, y * cos - x * sin]
    }

    /// A point of the sheet, in the window's frame.
    fn local(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        let [ox, oy] = self.frame.origin;
        self.turned([x - ox, y - oy])
    }

    fn holds_local(&self, [x, y]: [f64; 2]) -> bool {
        let [width, height] = self.half;
        x.abs() <= width + EDGE && y.abs() <= height + EDGE
    }

    fn holds(&self, at: [f64; 2]) -> bool {
        self.holds_local(self.local(at))
    }

    fn cut(&self, entity: Entity) -> Cut {
        let pieces: Vec<Entity> = match entity {
            Entity::Line { start, end } => self
                .span(start, end)
                .map(|range| {
                    let [start, end] = range.map(|t| between(start, end, t));
                    Entity::Line { start, end }
                })
                .into_iter()
                .collect(),
            Entity::Polyline { points, closed } => self.polyline(points, closed),
            Entity::Circle { center, radius } => {
                let ranges = self.arcs(center, [radius, 0.0], [0.0, radius], [0.0, TAU]);
                if matches!(ranges.as_slice(), [range] if *range == [0.0, TAU]) {
                    vec![Entity::Circle { center, radius }]
                } else {
                    arcs_of_circle(center, radius, ranges)
                }
            }
            Entity::Arc {
                center,
                radius,
                start_degrees,
                end_degrees,
            } => {
                let start = start_degrees.to_radians();
                let sweep = (end_degrees - start_degrees).rem_euclid(360.0).to_radians();
                let end = start + if sweep > 0.0 { sweep } else { TAU };
                let ranges = self.arcs(center, [radius, 0.0], [0.0, radius], [start, end]);
                if matches!(ranges.as_slice(), [range] if *range == [start, end]) {
                    vec![Entity::Arc {
                        center,
                        radius,
                        start_degrees,
                        end_degrees,
                    }]
                } else {
                    arcs_of_circle(center, radius, ranges)
                }
            }
            Entity::Ellipse {
                center,
                major,
                ratio,
                range,
            } => {
                let [x, y] = major;
                self.arcs(center, major, [-y * ratio, x * ratio], range)
                    .into_iter()
                    .map(|range| Entity::Ellipse {
                        center,
                        major,
                        ratio,
                        range,
                    })
                    .collect()
            }
            Entity::Spline {
                degree,
                knots,
                control_points,
                weights,
            } => {
                // The curve lies within the outline of its control points.
                let points: Vec<_> = control_points.iter().map(|at| self.local(*at)).collect();
                let [width, height] = self.half;
                let inside = points.iter().all(|at| self.holds_local(*at));
                let outside = points.iter().all(|[x, _]| *x > width)
                    || points.iter().all(|[x, _]| *x < -width)
                    || points.iter().all(|[_, y]| *y > height)
                    || points.iter().all(|[_, y]| *y < -height);
                if outside {
                    return Cut::Pieces(Vec::new());
                }
                let spline = Entity::Spline {
                    degree,
                    knots,
                    control_points,
                    weights,
                };
                if !inside {
                    return Cut::Uncut(spline);
                }
                vec![spline]
            }
            other => vec![other],
        };
        Cut::Pieces(pieces)
    }

    /// The part of a line inside the window, as shares of its length.
    fn span(&self, start: [f64; 2], end: [f64; 2]) -> Option<[f64; 2]> {
        let (first, last) = (self.local(start), self.local(end));
        let (mut from, mut to) = (0.0_f64, 1.0_f64);
        for ((a, b), half) in first.into_iter().zip(last).zip(self.half) {
            let step = b - a;
            if step.abs() <= EDGE {
                if a.abs() > half + EDGE {
                    return None;
                }
                continue;
            }
            let (one, other) = ((-half - a) / step, (half - a) / step);
            from = from.max(one.min(other));
            to = to.min(one.max(other));
        }
        let [x, y] = [end[0] - start[0], end[1] - start[1]];
        ((to - from) * x.hypot(y) > EDGE).then_some([from, to])
    }

    fn polyline(&self, points: Vec<[f64; 2]>, closed: bool) -> Vec<Entity> {
        if points.iter().all(|at| self.holds(*at)) {
            return vec![Entity::Polyline { points, closed }];
        }
        let mut runs: Vec<Vec<[f64; 2]>> = Vec::new();
        // Whether the last run reaches the end of the segment before.
        let mut open = false;
        let ends = points
            .iter()
            .skip(1)
            .chain(points.first().filter(|_| closed));
        for (start, end) in points.iter().zip(ends) {
            let Some([from, to]) = self.span(*start, *end) else {
                open = false;
                continue;
            };
            let last = between(*start, *end, to);
            match runs.last_mut().filter(|_| open && from == 0.0) {
                Some(run) => run.push(last),
                None => runs.push(vec![between(*start, *end, from), last]),
            }
            open = to == 1.0;
        }
        // A closed one that starts inside the window goes on over its first point.
        let over = closed
            && open
            && runs.len() > 1
            && runs.first().and_then(|run| run.first()) == points.first();
        if over {
            let first = runs.remove(0);
            if let Some(last) = runs.last_mut() {
                last.extend(first.into_iter().skip(1));
            }
        }
        runs.into_iter()
            .map(|points| Entity::Polyline {
                points,
                closed: false,
            })
            .collect()
    }

    /// The parts inside the window of the arc `center + u cos t + v sin t`, as ranges of `t`.
    fn arcs(
        &self,
        center: [f64; 2],
        u: [f64; 2],
        v: [f64; 2],
        [start, end]: [f64; 2],
    ) -> Vec<[f64; 2]> {
        let (center, u, v) = (self.local(center), self.turned(u), self.turned(v));
        let mut cuts = vec![start, end];
        for (((c, u), v), half) in center.into_iter().zip(u).zip(v).zip(self.half) {
            // Along this axis the arc is at c + reach * cos(t - middle).
            let (reach, middle) = (u.hypot(v), v.atan2(u));
            for edge in [-half, half] {
                let share = (edge - c) / reach;
                if share.abs() < 1.0 {
                    let spread = share.acos();
                    cuts.extend(
                        [middle - spread, middle + spread]
                            .map(|t| start + (t - start).rem_euclid(TAU))
                            .into_iter()
                            .filter(|t| *t < end),
                    );
                }
            }
        }
        cuts.sort_by(f64::total_cmp);
        let mut ranges: Vec<[f64; 2]> = Vec::new();
        for pair in cuts.windows(2) {
            let [from, to] = *pair else { continue };
            if to - from <= SAME_ANGLE {
                continue;
            }
            let (sin, cos) = ((from + to) / 2.0).sin_cos();
            let [[cx, cy], [ux, uy], [vx, vy]] = [center, u, v];
            if !self.holds_local([cx + ux * cos + vx * sin, cy + uy * cos + vy * sin]) {
                continue;
            }
            match ranges.last_mut() {
                Some([_, last]) if from - *last <= SAME_ANGLE => *last = to,
                _ => ranges.push([from, to]),
            }
        }
        // A complete turn goes on over its first point.
        if end - start >= TAU - SAME_ANGLE && ranges.len() > 1 {
            let over = ranges.first().is_some_and(|[from, _]| *from == start)
                && ranges.last().is_some_and(|[_, to]| *to == end);
            if over {
                let [_, to] = ranges.remove(0);
                if let Some([_, last]) = ranges.last_mut() {
                    *last = to + TAU;
                }
            }
        }
        ranges
    }
}

fn arcs_of_circle(center: [f64; 2], radius: f64, ranges: Vec<[f64; 2]>) -> Vec<Entity> {
    ranges
        .into_iter()
        .map(|[start, end]| Entity::Arc {
            center,
            radius,
            start_degrees: start.to_degrees(),
            end_degrees: end.to_degrees(),
        })
        .collect()
}

/// The point at the share `t` of a line, with its ends exactly.
fn between(start: [f64; 2], end: [f64; 2], t: f64) -> [f64; 2] {
    if t <= 0.0 {
        start
    } else if t >= 1.0 {
        end
    } else {
        [
            start[0] + (end[0] - start[0]) * t,
            start[1] + (end[1] - start[1]) * t,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window 20 wide and 10 high around (100, 50).
    fn window(angle: f64) -> Windows {
        let mut windows = Windows::default();
        let frame = Frame {
            origin: [100.0, 50.0],
            angle,
        };
        windows.add(Window::new(frame, [20.0, 10.0]), None).unwrap();
        windows
    }

    fn cut(windows: &Windows, entity: Entity) -> Vec<Entity> {
        let (pieces, uncut) = windows.cut(Some(0), entity);
        assert!(!uncut);
        pieces
    }

    fn line(start: [f64; 2], end: [f64; 2]) -> Entity {
        Entity::Line { start, end }
    }

    #[test]
    fn lines_end_at_the_edge_and_those_outside_are_left_out() {
        let windows = window(0.0);
        let pieces = cut(&windows, line([80.0, 50.0], [104.0, 50.0]));
        let [Entity::Line { start, end }] = pieces.as_slice() else {
            panic!("one line was expected: {pieces:?}")
        };
        assert!((start[0] - 90.0).abs() < 1e-9 && start[1] == 50.0);
        assert_eq!(*end, [104.0, 50.0]);
        assert!(cut(&windows, line([80.0, 60.0], [120.0, 60.0])).is_empty());
        // A line along the edge shows.
        assert_eq!(cut(&windows, line([95.0, 55.0], [105.0, 55.0])).len(), 1);
        // Turned a quarter, the window is 10 wide and 20 high.
        let pieces = cut(
            &window(std::f64::consts::FRAC_PI_2),
            line([80.0, 50.0], [120.0, 50.0]),
        );
        let [Entity::Line { start, end }] = pieces.as_slice() else {
            panic!("one line was expected: {pieces:?}")
        };
        assert!((start[0] - 95.0).abs() < 1e-9 && (end[0] - 105.0).abs() < 1e-9);
    }

    #[test]
    fn a_circle_across_an_edge_becomes_the_arc_inside() {
        let windows = window(0.0);
        let circle = |center, radius| Entity::Circle { center, radius };
        assert!(matches!(
            cut(&windows, circle([100.0, 50.0], 4.0)).as_slice(),
            [Entity::Circle { .. }]
        ));
        assert!(cut(&windows, circle([200.0, 50.0], 4.0)).is_empty());
        // Around the corner of the window at (110, 55): a quarter lies inside, from the left
        // point of the circle to the lowest one.
        let pieces = cut(&windows, circle([110.0, 55.0], 2.0));
        let [Entity::Arc {
            start_degrees,
            end_degrees,
            radius,
            ..
        }] = pieces.as_slice()
        else {
            panic!("one arc was expected: {pieces:?}")
        };
        assert_eq!(*radius, 2.0);
        assert!((start_degrees - 180.0).abs() < 1e-6 && (end_degrees - 270.0).abs() < 1e-6);
        // Half a circle over the angle zero is one arc, not two.
        let pieces = cut(&windows, circle([90.0, 50.0], 2.0));
        let [Entity::Arc {
            start_degrees,
            end_degrees,
            ..
        }] = pieces.as_slice()
        else {
            panic!("one arc was expected: {pieces:?}")
        };
        assert!((start_degrees - 270.0).abs() < 1e-6 && (end_degrees - 450.0).abs() < 1e-6);
        // One higher than the window leaves its left and its right part.
        assert_eq!(cut(&windows, circle([100.0, 50.0], 6.0)).len(), 2);
    }

    #[test]
    fn arcs_and_ellipses_keep_their_range_inside() {
        let windows = window(0.0);
        let arc = |start_degrees, end_degrees| Entity::Arc {
            center: [110.0, 50.0],
            radius: 2.0,
            start_degrees,
            end_degrees,
        };
        let pieces = cut(&windows, arc(0.0, 180.0));
        let [Entity::Arc {
            start_degrees,
            end_degrees,
            ..
        }] = pieces.as_slice()
        else {
            panic!("one arc was expected: {pieces:?}")
        };
        assert!((start_degrees - 90.0).abs() < 1e-6 && (end_degrees - 180.0).abs() < 1e-6);
        let pieces = cut(
            &windows,
            Entity::Ellipse {
                center: [100.0, 55.0],
                major: [4.0, 0.0],
                ratio: 0.5,
                range: [0.0, TAU],
            },
        );
        let [Entity::Ellipse { range, .. }] = pieces.as_slice() else {
            panic!("one ellipse arc was expected: {pieces:?}")
        };
        assert!((range[0] - TAU / 2.0).abs() < 1e-6 && (range[1] - TAU).abs() < 1e-6);
    }

    #[test]
    fn a_polyline_is_cut_into_the_runs_inside() {
        let windows = window(0.0);
        let square = |low: f64, high: f64| Entity::Polyline {
            points: vec![[95.0, low], [105.0, low], [105.0, high], [95.0, high]],
            closed: true,
        };
        assert!(matches!(
            cut(&windows, square(46.0, 54.0)).as_slice(),
            [Entity::Polyline { closed: true, .. }]
        ));
        // Its upper side lies outside: what is left is one open run over the first point.
        let pieces = cut(&windows, square(48.0, 60.0));
        let [Entity::Polyline { points, closed }] = pieces.as_slice() else {
            panic!("one run was expected: {pieces:?}")
        };
        assert!(!closed);
        assert_eq!(points.len(), 4);
        assert!((points[0][1] - 55.0).abs() < 1e-9 && (points[3][1] - 55.0).abs() < 1e-9);
        assert_eq!(points[1..3], [[95.0, 48.0], [105.0, 48.0]]);
    }

    #[test]
    fn a_spline_is_kept_dropped_or_named() {
        let windows = window(0.0);
        let spline = |x: f64| Entity::Spline {
            degree: 2,
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            control_points: vec![[x, 50.0], [x + 2.0, 52.0], [x + 4.0, 50.0]],
            weights: Vec::new(),
        };
        let count = |x| {
            let (pieces, uncut) = windows.cut(Some(0), spline(x));
            (pieces.len(), uncut)
        };
        assert_eq!(count(98.0), (1, false));
        assert_eq!(count(130.0), (0, false));
        assert_eq!(count(108.0), (1, true));
    }

    #[test]
    fn a_window_in_a_window_shows_what_both_do() {
        let mut windows = window(0.0);
        let frame = Frame {
            origin: [110.0, 50.0],
            angle: 0.0,
        };
        let inner = windows
            .add(Window::new(frame, [10.0, 10.0]), Some(0))
            .unwrap();
        let (pieces, _) = windows.cut(Some(inner), line([80.0, 50.0], [140.0, 50.0]));
        let [Entity::Line { start, end }] = pieces.as_slice() else {
            panic!("one line was expected: {pieces:?}")
        };
        assert!((start[0] - 105.0).abs() < 1e-9 && (end[0] - 110.0).abs() < 1e-9);
        assert!(windows.hold(Some(inner), [107.0, 50.0]));
        assert!(!windows.hold(Some(inner), [112.0, 50.0]));
        assert!(windows.hold(None, [900.0, 0.0]));
        let mut last = inner;
        let mut refused = false;
        for _ in 0..MAX_DEPTH {
            match windows.add(Window::new(frame, [10.0, 10.0]), Some(last)) {
                Ok(index) => last = index,
                Err(_) => refused = true,
            }
        }
        assert!(refused);
    }
}
