//! The round section a sweep states by its diameter alone, as a helper sketch.
//!
//! The source draws no profile: its section is a circle centered on the path and square to
//! it. SolidCraft's sweep takes a sketch profile, so one circle of the stated diameter is
//! drawn on the plane through a free end of the path. An open path has two free ends; a round
//! section swept from either fills the same tube, so the choice between them states nothing
//! the source leaves open. A closed path has no such end, but the same holds for every point of
//! it: the circle is drawn at the middle of a line of the path, clear of its corners, where the
//! line states which way is square. A closed path without a line is refused.

use serde_json::{json, Value};

use super::sketch::{cross, dot, number, synthesized, unit, V3};
use super::{name, Context};

/// How far apart (mm) the ends of two path curves may be and still meet, as SolidCraft joins
/// the curves of a path.
const MEET: f64 = 1e-3;

/// How far from parallel to its chord a line's direction may be.
const STRAIGHT: f64 = 1e-9;

/// The most curves one path is searched for its free ends.
const MAX_CURVES: usize = 2048;

/// One end of a path curve: where it is, and the direction the curve runs there (of either
/// sense), when the curve states it exactly.
#[derive(Clone, Copy, Debug)]
pub(super) struct End {
    pub(super) at: V3,
    pub(super) along: Option<V3>,
}

/// A circular section placed on its path, ready to draw.
#[derive(Debug)]
pub(super) struct Section {
    diameter: f64,
    /// The written parameter the source binds the diameter to.
    parameter: Option<String>,
    center: V3,
    normal: V3,
}

/// Places the circular section `section` states at a free end of `path`.
pub(super) fn place(section: &Value, path: &Value, ctx: &Context) -> Result<Section, String> {
    let diameter = number(section.pointer("/value/diameter"))
        .filter(|diameter| diameter.is_finite() && *diameter > 0.0)
        .ok_or("the diameter of its circular section is not stated")?;
    let parameter = section
        .pointer("/value/diameter_parameter")
        .and_then(Value::as_str)
        .and_then(|id| ctx.params.get(id))
        .cloned();
    let curves = ends(path, ctx)?;
    let start = if is_ring(&curves) {
        if !crate::VersionGate::ClosedPathSection.supported(ctx.target_version) {
            return Err("a circular section along a closed path needs SolidCraft 0.69 or newer; choose a newer target to keep this feature editable".to_owned());
        }
        middle_of_a_line(&curves).ok_or_else(closed)?
    } else {
        free_end(&curves)?
    };
    let normal = start
        .along
        .and_then(unit)
        .ok_or("its path has no line or arc at either end to square its circular section to")?;
    Ok(Section {
        diameter,
        parameter,
        center: start.at,
        normal,
    })
}

impl Section {
    /// Draws the section in a sketch of its own before `feature`, and returns the sketch's
    /// feature id with the profile it holds.
    pub(super) fn draw(self, feature: &Value, ctx: &mut Context) -> Result<(u64, Value), String> {
        let helper = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
            .into_iter()
            .min_by(|a, b| {
                dot(*a, self.normal)
                    .abs()
                    .total_cmp(&dot(*b, self.normal).abs())
            })
            .ok_or("its path has no direction where it starts")?;
        let x =
            unit(cross(helper, self.normal)).ok_or("its path has no direction where it starts")?;
        let y = unit(cross(self.normal, x)).ok_or("its path has no direction where it starts")?;
        let entity = json!({"id": "section", "construction": false, "geometry": {
            "kind": "circle", "center": {"u": 0.0, "v": 0.0}, "radius": self.diameter / 2.0}});
        let id = ctx.id();
        let title = format!("{} section", name(feature).unwrap_or("Sweep"));
        let (mut sketch, mapped) = synthesized(id, &title, (self.center, x, y), &[entity])?;
        let circle = mapped
            .curve("section")
            .ok_or("its circular section could not be drawn")?;
        // The one size the source states stays a dimension to edit, driven by its parameter.
        let mut dimension =
            json!({"id": "k1", "type": "diameter", "c": circle.index, "value": self.diameter});
        if let (Some(parameter), Some(fields)) = (self.parameter, dimension.as_object_mut()) {
            fields.insert("param".to_owned(), json!(parameter));
        }
        if let Some(fields) = sketch.get_mut("sketch").and_then(Value::as_object_mut) {
            fields.insert("constraints".to_owned(), json!([dimension]));
        }
        let profiles = json!({"type": "curves", "loops": [circle.ids()]});
        ctx.extra.push(sketch);
        Ok((id, profiles))
    }
}

/// Why a closed path without a line is refused.
fn closed() -> String {
    "a circular section along a closed path without a straight line is not mapped yet: no line \
     states where to draw the section square to the path"
        .to_owned()
}

/// Whether two curve ends meet.
fn meet([a0, a1, a2]: V3, [b0, b1, b2]: V3) -> bool {
    ((a0 - b0).powi(2) + (a1 - b1).powi(2) + (a2 - b2).powi(2)).sqrt() <= MEET
}

/// Whether `curves` form one closed ring, whatever order they are listed in: from the first
/// curve, each end meets one other curve, and the walk passes every curve before it returns.
fn is_ring(curves: &[[End; 2]]) -> bool {
    let Some([start, mut at]) = curves.first().map(|[a, b]| [a.at, b.at]) else {
        return false;
    };
    let mut current = 0usize;
    for passed in 1..=curves.len() {
        let (own, end) = (current, at);
        let mut met = curves
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != own)
            .flat_map(|(index, [a, b])| [(index, a.at, b.at), (index, b.at, a.at)])
            .filter(|(_, near, _)| meet(*near, end));
        let (Some((next, _, far)), None) = (met.next(), met.next()) else {
            return false;
        };
        if next == 0 {
            // Back at the first curve: at the end the walk set out from, with none left over.
            return passed == curves.len() && meet(at, start);
        }
        (current, at) = (next, far);
    }
    false
}

/// The middle of the first of `curves` that is a line, with the direction it runs in.
fn middle_of_a_line(curves: &[[End; 2]]) -> Option<End> {
    curves.iter().find_map(|[a, b]| {
        let ([a0, a1, a2], [b0, b1, b2]) = (a.at, b.at);
        let chord = unit([b0 - a0, b1 - a1, b2 - a2])?;
        // An arc shorter than a full turn leaves neither end along its chord.
        let straight = [a.along, b.along].into_iter().all(|along| {
            along.and_then(unit).is_some_and(|along| {
                let off = cross(along, chord);
                dot(off, off).sqrt() <= STRAIGHT
            })
        });
        straight.then_some(End {
            at: [(a0 + b0) / 2.0, (a1 + b1) / 2.0, (a2 + b2) / 2.0],
            along: Some(chord),
        })
    })
}

/// The two ends of every curve of `path`, in model space.
fn ends(path: &Value, ctx: &Context) -> Result<Vec<[End; 2]>, String> {
    let missing = || "its path uses a curve the sketch does not carry".to_owned();
    let sketch = path
        .pointer("/value/sketch")
        .or_else(|| path.get("value"))
        .and_then(Value::as_str)
        .ok_or("its path sketch is not resolved")?;
    let spatial = path.get("kind").and_then(Value::as_str) == Some("spatial_sketch_curves");
    let curves: Vec<&str> = if path.get("kind").and_then(Value::as_str) == Some("sketch") {
        vec![super::sweep::only_curve(sketch, ctx, "path")?]
    } else {
        path.pointer("/value/curves")
            .and_then(Value::as_array)
            .ok_or("its path is malformed")?
            .iter()
            .map(|curve| {
                curve
                    .as_str()
                    .ok_or_else(|| "its path is malformed".to_owned())
            })
            .collect::<Result<_, _>>()?
    };
    if curves.len() > MAX_CURVES {
        return Err("its path has more curves than are searched for its start".to_owned());
    }
    curves
        .into_iter()
        .map(|curve| {
            if spatial {
                let geometry = ctx
                    .row("spatial_sketch_entities", curve)
                    .and_then(|row| row.get("geometry"))
                    .ok_or_else(missing)?;
                return super::spatial::ends(geometry)?.ok_or_else(closed);
            }
            let mapped = ctx.sketches.get(sketch).ok_or_else(missing)?;
            let drawn = mapped.curve(curve).ok_or_else(missing)?;
            let at = |index: Option<usize>| {
                index
                    .and_then(|index| mapped.points.get(index))
                    .map(|(_, at)| mapped.world(*at))
            };
            let (Some(start), Some(end)) = (at(drawn.start), at(drawn.end)) else {
                return Err(closed());
            };
            let sub = |[a0, a1, a2]: V3, [b0, b1, b2]: V3| [a0 - b0, a1 - b1, a2 - b2];
            let along = |p: V3| match (drawn.kind, drawn.pieces.is_empty()) {
                ("line", true) => Some(sub(end, start)),
                ("arc", true) => {
                    at(drawn.center).map(|center| cross(mapped.normal, sub(p, center)))
                }
                _ => None,
            };
            Ok([start, end].map(|p| End {
                at: p,
                along: along(p),
            }))
        })
        .collect()
}

/// A free end of the one open chain `curves` form, whatever order they are listed in: the
/// first listed that states its direction, or either when none does.
fn free_end(curves: &[[End; 2]]) -> Result<End, String> {
    let chain = || "its path is not one open chain of curves".to_owned();
    // The curves another end of which lies on the end `at` of curve `own`.
    let neighbors = |own: usize, at: V3| -> Vec<usize> {
        curves
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != own)
            .flat_map(|(index, ends)| {
                ends.iter()
                    .filter(|end| meet(end.at, at))
                    .map(move |_| index)
            })
            .collect()
    };
    let mut free: Vec<(usize, End)> = Vec::new();
    let mut next: Vec<Vec<usize>> = Vec::new();
    for (index, ends) in curves.iter().enumerate() {
        let [a, b] = ends;
        if meet(a.at, b.at) {
            return Err(closed());
        }
        let mut touching = Vec::new();
        for end in ends {
            let met = neighbors(index, end.at);
            match met.as_slice() {
                [] => free.push((index, *end)),
                [other] => touching.push(*other),
                _ => return Err(chain()),
            }
        }
        next.push(touching);
    }
    if free.is_empty() && !curves.is_empty() {
        // Not one ring, or the caller would have started on it.
        return Err(chain());
    }
    let [(first, _), _] = free.as_slice() else {
        return Err(chain());
    };
    // Two free ends could still leave a separate ring: the walk from one must pass every curve.
    let (mut previous, mut current, mut passed) = (None, *first, 1usize);
    while let Some(onward) = next.get(current).and_then(|touching| {
        touching
            .iter()
            .copied()
            .find(|other| Some(*other) != previous)
    }) {
        if passed >= curves.len() {
            break;
        }
        previous = Some(current);
        current = onward;
        passed = passed.saturating_add(1);
    }
    if passed != curves.len() {
        return Err(chain());
    }
    free.iter()
        .find(|(_, end)| end.along.is_some())
        .or_else(|| free.first())
        .map(|(_, end)| *end)
        .ok_or_else(chain)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_diameter_bound_to_a_parameter_is_drawn_as_that_parameter() {
        let model = json!({"spatial_sketch_entities": [{"id": "e", "sketch": "s",
            "geometry": {"kind": "line", "start": {"x": 0.0, "y": 0.0, "z": 0.0},
                "end": {"x": 0.0, "y": 0.0, "z": 30.0}}}]});
        let path = json!({"kind": "spatial_sketch_curves",
            "value": {"sketch": "s", "curves": ["e"]}});
        for (parameter, name) in [
            (json!("p"), json!("Bore")),
            (json!("not written"), Value::Null),
            (Value::Null, Value::Null),
        ] {
            let mut ctx = Context::testing(&model);
            ctx.params.insert("p".to_owned(), "Bore".to_owned());
            let section = json!({"kind": "generated", "value": {"kind": "circle",
                "diameter": 4.0, "diameter_parameter": parameter}});
            let placed = place(&section, &path, &ctx).unwrap();
            placed.draw(&json!({"name": "Pipe"}), &mut ctx).unwrap();
            let dimension = &ctx.extra.first().unwrap()["sketch"]["constraints"][0];
            assert_eq!(dimension["value"], 4.0);
            assert_eq!(dimension["param"], name);
        }
    }

    fn line(a: V3, b: V3) -> [End; 2] {
        let along = Some([b[0] - a[0], b[1] - a[1], b[2] - a[2]]);
        [End { at: a, along }, End { at: b, along }]
    }

    fn bare(a: V3, b: V3) -> [End; 2] {
        line(a, b).map(|end| End { along: None, ..end })
    }

    const A: V3 = [0.0, 0.0, 0.0];
    const B: V3 = [10.0, 0.0, 0.0];
    const C: V3 = [10.0, 10.0, 0.0];
    const D: V3 = [10.0, 10.0, 10.0];

    #[test]
    fn a_free_end_is_found_in_any_order_and_sense() {
        for curves in [
            vec![line(A, B), line(B, C), line(C, D)],
            vec![line(C, B), line(D, C), line(A, B)],
        ] {
            let end = free_end(&curves).unwrap();
            assert!(end.at == A || end.at == D, "{end:?}");
        }
        assert_eq!(free_end(&[line(B, A)]).unwrap().at, B);
    }

    #[test]
    fn a_free_end_without_a_direction_yields_to_the_other() {
        let end = free_end(&[bare(A, B), line(B, C)]).unwrap();
        assert_eq!(end.at, C);
        assert!(free_end(&[bare(A, B)]).unwrap().along.is_none());
    }

    #[test]
    fn closed_branched_and_broken_paths_have_no_start() {
        assert!(free_end(&[bare(A, A)]).unwrap_err().contains("closed path"));
        let far = [50.0, 0.0, 0.0];
        for broken in [
            vec![],
            vec![line(A, B), line(C, D)],
            vec![line(A, B), line(B, C), line(B, far)],
            // One open curve beside a separate ring.
            vec![line(A, far), line(B, C), line(C, D), line(D, B)],
        ] {
            assert!(!is_ring(&broken));
            assert!(free_end(&broken).unwrap_err().contains("one open chain"));
        }
    }

    #[test]
    fn a_closed_path_starts_in_the_middle_of_a_line() {
        // Any order and sense; the first curve states no direction.
        let ring = [bare(A, B), line(C, B), line(A, C)];
        assert!(is_ring(&ring));
        let start = middle_of_a_line(&ring).unwrap();
        assert_eq!(start.at, [10.0, 5.0, 0.0]);
        assert_eq!(start.along, Some([0.0, -1.0, 0.0]));
        // Two curves may close a ring, and one without a line has no start.
        let round = [bare(A, B), bare(B, A)];
        assert!(is_ring(&round));
        assert!(middle_of_a_line(&round).is_none());
        // The ends of a half turn state directions square to its chord.
        let half = line(A, B).map(|end| End {
            along: Some([0.0, 1.0, 0.0]),
            ..end
        });
        assert!(middle_of_a_line(&[half, half]).is_none());
        assert_eq!(
            middle_of_a_line(&[half, line(B, A)]).unwrap().at,
            [5.0, 0.0, 0.0]
        );
    }

    #[test]
    fn only_one_whole_ring_is_a_closed_path() {
        let far = |[x, y, z]: V3| [x + 100.0, y, z];
        let ring = |a, b, c| [line(a, b), line(b, c), line(c, a)];
        let one = ring(A, B, C);
        assert!(is_ring(&one));
        // Two rings apart, and a ring with a branch.
        let two = [one, ring(far(A), far(B), far(C))].concat();
        assert!(!is_ring(&two));
        assert!(free_end(&two).unwrap_err().contains("one open chain"));
        assert!(!is_ring(&[one.as_slice(), &[line(C, D)]].concat()));
        assert!(!is_ring(&[line(A, B), line(B, C)]));
        assert!(!is_ring(&[]));
    }
}
