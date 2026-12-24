//! Marks beside the curves of a view: detail circles, leaders, and balloons.

use crate::dimensions::{along, arrow, arrow_size, direction, sub, GAP};
use crate::entities::{Align, Entity};
use crate::text::room;

/// The circle around the part of a view that a detail view shows larger, with the detail's mark
/// at its upper right.
pub(crate) fn detail(
    center: [f64; 2],
    radius: f64,
    mark: Option<&str>,
    height: f64,
) -> Vec<Entity> {
    let mut drawing = vec![Entity::Circle { center, radius }];
    if let Some(mark) = mark {
        let share = std::f64::consts::FRAC_1_SQRT_2;
        drawing.push(Entity::Text {
            position: along(center, [share, share], radius + GAP),
            height,
            rotation: 0.0,
            align: Align::Left,
            text: mark.replace(['\n', '\r'], " "),
        });
    }
    drawing
}

/// A leader along `path`, with an arrow at its first point. `None` for a path of no length.
pub(crate) fn leader(path: Vec<[f64; 2]>) -> Option<Vec<Entity>> {
    let tip = *path.first()?;
    let (toward, length) = path.iter().find_map(|at| direction(sub(*at, tip)))?;
    let head = arrow(tip, toward, arrow_size(length));
    let line = match path.as_slice() {
        [start, end] => Entity::Line {
            start: *start,
            end: *end,
        },
        _ => Entity::Polyline {
            points: path,
            closed: false,
        },
    };
    Some(vec![line, head])
}

/// A balloon around a text centered at `at`, with a line from it to its tip. The text itself is
/// not among what is returned.
pub(crate) fn balloon(text: &str, at: [f64; 2], height: f64, tip: Option<[f64; 2]>) -> Vec<Entity> {
    let [width, tall] = room(text, height);
    let radius = (width / 2.0).hypot(tall / 2.0) + GAP;
    let mut drawing = vec![Entity::Circle { center: at, radius }];
    let line = tip.and_then(|tip| Some((tip, direction(sub(at, tip))?)));
    if let Some((tip, (toward, length))) = line.filter(|(_, (_, length))| *length > radius) {
        let reach = length - radius;
        drawing.push(Entity::Line {
            start: tip,
            end: along(tip, toward, reach),
        });
        drawing.push(arrow(tip, toward, arrow_size(reach)));
    }
    drawing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_detail_circle_has_its_mark_outside() {
        let drawing = detail([65.0, 180.0], 10.0, Some("B"), 2.5);
        let [Entity::Circle { center, radius }, Entity::Text { position, text, .. }] =
            drawing.as_slice()
        else {
            panic!("a circle and a text were expected: {drawing:?}")
        };
        assert_eq!(
            (*center, *radius, text.as_str()),
            ([65.0, 180.0], 10.0, "B")
        );
        let [x, y] = sub(*position, *center);
        assert!(x > 0.0 && y > 0.0 && (x.hypot(y) - 10.625).abs() < 1e-9);
        assert_eq!(detail([0.0, 0.0], 1.0, None, 2.5).len(), 1);
    }

    #[test]
    fn a_leader_has_its_arrow_at_the_first_point() {
        let two = leader(vec![[0.0, 0.0], [20.0, 0.0]]).unwrap();
        let [Entity::Line { start, .. }, Entity::Solid { corners }] = two.as_slice() else {
            panic!("a line and an arrow were expected: {two:?}")
        };
        assert_eq!((*start, corners[0]), ([0.0, 0.0], [0.0, 0.0]));
        assert!(corners[1][0] > 0.0 && corners[2][0] > 0.0);
        let bent = leader(vec![[0.0, 0.0], [20.0, 0.0], [30.0, 5.0]]).unwrap();
        assert!(matches!(
            bent.first(),
            Some(Entity::Polyline { points, closed: false }) if points.len() == 3
        ));
        assert!(leader(vec![[1.0, 1.0], [1.0, 1.0]]).is_none());
        assert!(leader(vec![[1.0, 1.0]]).is_none());
        assert!(leader(Vec::new()).is_none());
    }

    #[test]
    fn a_balloon_line_runs_from_the_tip_to_the_circle() {
        let height = 4.0;
        let [width, _] = room("1", height);
        let radius = (width / 2.0).hypot(height / 2.0) + GAP;
        let drawing = balloon("1", [50.0, 20.0], height, Some([20.0, 20.0]));
        let [Entity::Circle { radius: drawn, .. }, Entity::Line { start, end }, Entity::Solid { corners }] =
            drawing.as_slice()
        else {
            panic!("a circle, a line, and an arrow were expected: {drawing:?}")
        };
        assert_eq!(
            (*drawn, *start, corners[0]),
            (radius, [20.0, 20.0], [20.0, 20.0])
        );
        assert!((end[0] - (50.0 - radius)).abs() < 1e-9 && end[1] == 20.0);
        // A tip inside the circle, or none, has no line.
        assert_eq!(
            balloon("1", [50.0, 20.0], height, Some([50.5, 20.0])).len(),
            1
        );
        assert_eq!(balloon("1", [50.0, 20.0], height, None).len(), 1);
    }
}
