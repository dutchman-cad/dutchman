//! A rigid motion of a whole body: a turn about an axis, then a translation.
//!
//! Steps that move or copy bodies state one, and stored states show one between a body before
//! such a step and after it. A motion never scales, shears or mirrors.

use super::body::{fixed_motion, same_placement, turned, Placement, Turn};

/// How far (mm) apart the points a motion is read from have to be. Closer points say too
/// little about a turn.
const APART: f64 = 1e-3;

/// A rigid motion, as the three rows that take a point to its new place.
#[derive(Clone, Debug, PartialEq)]
pub struct Motion {
    rows: Placement,
}

impl Motion {
    /// The motion that leaves everything where it is.
    pub fn none() -> Self {
        Self {
            rows: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ],
        }
    }

    /// The turn about an axis through the world origin, when there is one, and then
    /// `translation`. `None` when the numbers are no finite motion.
    pub fn new(turn: Option<([f64; 3], f64)>, translation: [f64; 3]) -> Option<Self> {
        let (axis, angle) = turn.unwrap_or(([0.0, 0.0, 1.0], 0.0));
        let rows = turned([0.0; 3], axis, angle, translation)?;
        rows.iter()
            .flatten()
            .all(|entry| entry.is_finite())
            .then_some(Self { rows })
    }

    /// The motion `rows` state; why they are none, else.
    pub fn from_rows(rows: [[f64; 4]; 3]) -> Result<Self, String> {
        if rows.iter().flatten().any(|entry| !entry.is_finite()) {
            return Err("its body transform exceeds finite coordinates".into());
        }
        fixed_motion(&rows).map(|_| Self { rows })
    }

    /// The motion that takes the first point of each pair to the second, when it takes every
    /// one of them there to within `tolerance`. `None` as well when the points lie on one line,
    /// about which a turn would not show.
    pub fn between(pairs: &[([f64; 3], [f64; 3])], tolerance: f64) -> Option<Self> {
        let (first, moved_first) = *pairs.first()?;
        // The rounding of a plain translation must not become a turn.
        let translation = Self::new(None, minus(moved_first, first))?;
        let fits = |motion: &Self| {
            pairs
                .iter()
                .all(|(from, to)| length(minus(motion.point(*from), *to)) <= tolerance)
        };
        let farthest = |off: &dyn Fn([f64; 3]) -> f64| {
            pairs
                .iter()
                .map(|(from, to)| (off(*from), *from, *to))
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .filter(|(off, _, _)| *off >= APART)
                .map(|(_, from, to)| (from, to))
        };
        let (second, moved_second) = farthest(&|at| length(minus(at, first)))?;
        let along = unit(minus(second, first))?;
        let (third, moved_third) = farthest(&|at| length(cross(along, minus(at, first))))?;
        if fits(&translation) {
            return Some(translation);
        }
        let from = frame(first, second, third)?;
        let to = frame(moved_first, moved_second, moved_third)?;
        // The turn takes each axis of the first frame to the same axis of the second.
        let mut rows = [[0.0; 4]; 3];
        for (axis, moved) in from.iter().zip(&to) {
            for (row, m) in rows.iter_mut().zip(moved) {
                for (entry, a) in row.iter_mut().zip(axis) {
                    *entry += m * a;
                }
            }
        }
        let turned = Self { rows }.point(first);
        for ((row, to), from) in rows.iter_mut().zip(moved_first).zip(turned) {
            let [_, _, _, offset] = row;
            *offset = to - from;
        }
        Self::from_rows(rows).ok().filter(fits)
    }

    /// The rows that take a point to its new place: the turn, then the translation.
    pub fn rows(&self) -> [[f64; 4]; 3] {
        self.rows
    }

    /// The translation after the turn.
    pub fn translation(&self) -> [f64; 3] {
        self.rows.map(|[_, _, _, offset]| offset)
    }

    /// The axis, through the world origin, and the angle (rad) of the turn; `None` for a plain
    /// translation.
    pub fn turn(&self) -> Result<Option<([f64; 3], f64)>, String> {
        fixed_motion(&self.rows).map(|(_, turn): (_, Option<Turn>)| turn)
    }

    /// Where the motion takes the point `at`.
    pub fn point(&self, at: [f64; 3]) -> [f64; 3] {
        let [x, y, z] = at;
        self.rows
            .map(|[a, b, c, offset]| a * x + b * y + c * z + offset)
    }

    /// How the motion turns the direction `along`.
    pub fn direction(&self, along: [f64; 3]) -> [f64; 3] {
        let [x, y, z] = along;
        self.rows.map(|[a, b, c, _]| a * x + b * y + c * z)
    }

    /// This motion and then `next`.
    pub fn then(&self, next: &Self) -> Self {
        Self {
            rows: next.placing(self.rows),
        }
    }

    /// The placement `rows` followed by this motion. The placement need not be rigid.
    pub fn placing(&self, rows: [[f64; 4]; 3]) -> [[f64; 4]; 3] {
        let [first, second, third] = rows;
        self.rows.map(|[a, b, c, offset]| {
            let mut out = [0.0; 4];
            for (((out, x), y), z) in out.iter_mut().zip(first).zip(second).zip(third) {
                *out = a * x + b * y + c * z;
            }
            let [x, y, z, moved] = out;
            [x, y, z, moved + offset]
        })
    }

    /// The motion that takes everything back.
    pub fn undone(&self) -> Self {
        let [[a, b, c, x], [d, e, f, y], [g, h, i, z]] = self.rows;
        let back = |[p, q, r]: [f64; 3]| [p, q, r, -(p * x + q * y + r * z)];
        Self {
            rows: [back([a, d, g]), back([b, e, h]), back([c, f, i])],
        }
    }

    /// Whether both put a body in the same place.
    pub fn same(&self, other: &Self) -> bool {
        same_placement(&self.rows, &other.rows)
    }
}

fn minus(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    let ([ax, ay, az], [bx, by, bz]) = (a, b);
    [ax - bx, ay - by, az - bz]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    let ([ax, ay, az], [bx, by, bz]) = (a, b);
    [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
}

fn length([x, y, z]: [f64; 3]) -> f64 {
    x.hypot(y).hypot(z)
}

fn unit(along: [f64; 3]) -> Option<[f64; 3]> {
    let length = length(along);
    (length.is_finite() && length > 0.0).then(|| along.map(|n| n / length))
}

/// Three axes at right angles: from the first point to the second, across to the side of the
/// third, and square to both.
fn frame(first: [f64; 3], second: [f64; 3], third: [f64; 3]) -> Option<[[f64; 3]; 3]> {
    let along = unit(minus(second, first))?;
    let square = unit(cross(along, minus(third, first)))?;
    Some([along, cross(square, along), square])
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    const CORNERS: [[f64; 3]; 4] = [
        [1.0, 2.0, 3.0],
        [5.0, 2.0, 3.0],
        [1.0, 9.0, 3.0],
        [1.0, 2.0, 4.5],
    ];

    fn pairs(motion: &Motion) -> Vec<([f64; 3], [f64; 3])> {
        CORNERS.iter().map(|at| (*at, motion.point(*at))).collect()
    }

    fn near(a: [f64; 3], b: [f64; 3]) -> bool {
        length(minus(a, b)) < 1e-9
    }

    #[test]
    fn a_motion_is_read_back_from_the_points_it_moved() {
        let half = std::f64::consts::PI;
        for (turn, translation) in [
            (None, [4.0, -5.0, 6.0]),
            (Some(([0.0, 0.0, 1.0], 0.7)), [0.0; 3]),
            (Some(([1.0, 2.0, -2.0], 2.5)), [10.0, 0.0, -3.0]),
            (Some(([0.0, 1.0, 1.0], half)), [1.0, 1.0, 1.0]),
        ] {
            let motion = Motion::new(turn, translation).unwrap();
            let found = Motion::between(&pairs(&motion), 1e-6).unwrap();
            assert!(found.same(&motion), "{found:?} is not {motion:?}");
            assert_eq!(found.turn().unwrap().is_some(), turn.is_some());
        }
    }

    #[test]
    fn points_that_do_not_move_together_state_no_motion() {
        let motion = Motion::new(Some(([0.0, 0.0, 1.0], 0.7)), [1.0, 2.0, 3.0]).unwrap();
        let mut one_off = pairs(&motion);
        one_off[3].1[2] += 0.01;
        assert_eq!(Motion::between(&one_off, 1e-6), None);
        // A mirrored body keeps every distance, but it did not get there by moving.
        let mirrored: Vec<_> = CORNERS
            .iter()
            .map(|at| (*at, [-at[0], at[1], at[2]]))
            .collect();
        assert_eq!(Motion::between(&mirrored, 1e-6), None);
    }

    #[test]
    fn points_on_one_line_do_not_show_a_turn_about_it() {
        let line: Vec<_> = [0.0, 1.0, 5.0]
            .iter()
            .map(|z| ([0.0, 0.0, *z], [3.0, 0.0, *z]))
            .collect();
        assert_eq!(Motion::between(&line, 1e-6), None);
        assert_eq!(Motion::between(&line[..1], 1e-6), None);
        assert_eq!(Motion::between(&[], 1e-6), None);
    }

    #[test]
    fn motions_follow_one_another_and_are_undone() {
        let quarter = std::f64::consts::FRAC_PI_2;
        let turn = Motion::new(Some(([0.0, 0.0, 1.0], quarter)), [0.0; 3]).unwrap();
        let shift = Motion::new(None, [10.0, 0.0, 0.0]).unwrap();
        // First the turn, then the shift, and the other way round.
        let at = [1.0, 0.0, 0.0];
        assert!(near(turn.then(&shift).point(at), [10.0, 1.0, 0.0]));
        assert!(near(shift.then(&turn).point(at), [0.0, 11.0, 0.0]));
        let both = turn.then(&shift);
        assert!(both.then(&both.undone()).same(&Motion::none()));
        assert!(both.undone().then(&both).same(&Motion::none()));
        assert!(near(both.direction([1.0, 0.0, 0.0]), [0.0, 1.0, 0.0]));
    }

    #[test]
    fn a_scale_a_mirror_and_numbers_without_end_are_no_motion() {
        let mut rows = Motion::none().rows();
        rows[0][0] = 2.0;
        assert!(Motion::from_rows(rows).is_err());
        rows[0][0] = -1.0;
        assert!(Motion::from_rows(rows).is_err());
        rows[0][0] = f64::NAN;
        assert!(Motion::from_rows(rows).is_err());
        assert_eq!(Motion::new(Some(([0.0; 3], 1.0)), [0.0; 3]), None);
        assert_eq!(Motion::new(None, [f64::INFINITY, 0.0, 0.0]), None);
    }
}
