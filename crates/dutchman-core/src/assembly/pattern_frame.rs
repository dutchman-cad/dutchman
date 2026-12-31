//! Where a circular pattern turns, in the coordinates of the body it changed.
//!
//! A timeline can hold a pattern without saying which component owns it, as it can the step the
//! pattern repeats. The stored state after the pattern holds the body with every copy. Where each
//! face the repeated step made lies on the body again at every angle about the stated axis, the
//! axis is in the body's coordinates. Nothing else about the pattern is taken as evidence.

use std::collections::BTreeMap;

use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::document::{Design, Topology};
use serde_json::Value;

use super::primitive_frame::{cross, dot, field, length, minus, parallel, unit, Vector, NEAR};
use super::profile_frame::{faces, moved, turned, Evidence, Face};
use crate::placement::Placement3x4;

/// The most copies a pattern can have to be placed by them.
const MAX_COPIES: usize = 1_000;

/// A circular pattern of whole steps, and the faces its body had right after it.
pub(super) struct Turned {
    seeds: Vec<String>,
    origin: Vector,
    axis: Vector,
    /// How far each copy is turned from the first one, which stands where it was made.
    angles: Vec<f64>,
    faces: Vec<Face>,
}

impl Turned {
    /// What `feature`, a circular pattern, and `body`, as `records` hold it right after the step,
    /// say of where it turns. `None` for another step, and where its axis comes from something
    /// else in the design, a copy differs from the seed or is left out, or the design doesn't state
    /// how many there are and how far apart.
    pub fn of(feature: &Feature, design: &Design, body: &str, records: &Topology) -> Option<Self> {
        let definition = serde_json::to_value(&feature.definition).ok()?;
        let row = definition.get("operation")?;
        if kind(row) != Some("pattern") {
            return None;
        }
        let operation = row.get("value")?;
        let skipped = operation.get("instances");
        if !skipped.is_none_or(|row| kind(row) == Some("implicit") && blank(row.get("value"))) {
            return None;
        }
        let picks = operation
            .get("seeds")
            .filter(|row| kind(row) == Some("features"))?;
        let picks = picks
            .pointer("/features/picks")
            .filter(|row| kind(row) == Some("named"))?;
        let mut seeds = Vec::new();
        for pick in picks.get("value")?.as_array()? {
            let target = pick
                .get("target")
                .filter(|row| kind(row) == Some("feature_result"))?;
            seeds.push(target.get("value")?.as_str()?.to_owned());
        }
        let layout = operation
            .get("layout")
            .filter(|row| kind(row) == Some("circular"))?;
        let layout = layout.get("value")?;
        let follows = layout
            .get("orientation")
            .is_none_or(|row| kind(row) == Some("follow"));
        let axis = layout.get("axis")?;
        let own = ["inputs", "after", "resolved_in"]
            .iter()
            .all(|key| blank(axis.get(*key)));
        if seeds.is_empty() || !follows || !own || !blank(layout.get("radial")) {
            return None;
        }
        let resolved = axis.get("resolved")?;
        Some(Self {
            seeds,
            origin: field(resolved, "origin")?,
            axis: unit(field(resolved, "direction")?)?,
            angles: angles(layout.get("angular")?, design)?,
            faces: faces(body, records)?,
        })
    }

    /// Whether every face the repeated steps made, placed as `placed` says, lies on the body
    /// again at each angle about the axis moved by `by`. Two of them that aren't parallel, both along
    /// the axis or slanted to it, leave the axis no other place.
    pub fn fits(
        &self,
        by: &Placement3x4,
        evidence: &BTreeMap<String, Evidence>,
        placed: &BTreeMap<&str, Placement3x4>,
    ) -> bool {
        let origin = moved(self.origin, by);
        let Some(axis) = unit(turned(self.axis, by)) else {
            return false;
        };
        self.seeds.iter().all(|seed| {
            let Some((evidence, at)) = evidence.get(seed).zip(placed.get(seed.as_str())) else {
                return false;
            };
            let made = evidence.made(at, &self.faces);
            // What of each plane's normal is square to the axis: moving the axis that way moves
            // the turned plane.
            let across: Vec<Vector> = made
                .iter()
                .filter_map(|face| match face {
                    Face::Plane { normal, .. } => {
                        let along = dot(*normal, axis);
                        let across = minus(*normal, axis.map(|part| part * along));
                        (length(across) > NEAR).then(|| unit(across)).flatten()
                    }
                    Face::Cylinder { .. } => None,
                })
                .collect();
            across
                .iter()
                .any(|a| across.iter().any(|b| !parallel(*a, *b)))
                && self.angles.iter().all(|angle| {
                    let turn = |v: Vector| about(axis, *angle, v);
                    made.iter().all(|face| self.holds(face, origin, &turn))
                })
        })
    }

    /// Whether the body has `face` again where `turn` takes it about `origin`.
    fn holds(&self, face: &Face, origin: Vector, turn: &dyn Fn(Vector) -> Vector) -> bool {
        let place = |point: Vector| plus(origin, turn(minus(point, origin)));
        match *face {
            Face::Plane { origin: at, normal } => {
                let (at, normal) = (place(at), turn(normal));
                self.faces.iter().any(|held| {
                    matches!(held, Face::Plane { origin, normal: up }
                        if parallel(*up, normal)
                            && dot(*up, normal) > 0.0
                            && dot(minus(at, *origin), *up).abs() <= NEAR)
                })
            }
            Face::Cylinder {
                origin: at,
                axis,
                radius,
            } => {
                let (at, axis) = (place(at), turn(axis));
                self.faces.iter().any(|held| {
                    matches!(held, Face::Cylinder { origin, axis: up, radius: size }
                        if parallel(*up, axis)
                            && (radius - size).abs() <= NEAR
                            && length(cross(minus(at, *origin), *up)) <= NEAR)
                })
            }
        }
    }
}

fn kind(row: &Value) -> Option<&str> {
    row.get("kind").and_then(Value::as_str)
}

/// Whether `value` states nothing.
fn blank(value: Option<&Value>) -> bool {
    value.is_none_or(|value| match value {
        Value::Null => true,
        Value::Array(rows) => rows.is_empty(),
        Value::Object(rows) => rows.is_empty(),
        _ => false,
    })
}

fn plus(a: Vector, b: Vector) -> Vector {
    minus(a, b.map(|part| -part))
}

/// `v` turned by `angle` about the unit vector `axis`.
fn about(axis: Vector, angle: f64, v: Vector) -> Vector {
    let (sin, cos) = angle.sin_cos();
    let along = dot(axis, v) * (1.0 - cos);
    let side = cross(axis, v).map(|part| part * sin);
    plus(
        plus(v.map(|part| part * cos), side),
        axis.map(|part| part * along),
    )
}

/// How far each copy after the first is turned from it.
fn angles(run: &Value, design: &Design) -> Option<Vec<f64>> {
    let one = run
        .get("sides")
        .is_none_or(|sides| kind(sides) == Some("one"));
    if !one || !blank(run.get("increments")) || !blank(run.get("seed")) {
        return None;
    }
    let spacing = run.get("spacing")?;
    let body = spacing.get("value")?;
    let count = amount(body.get("count")?, design)?;
    let whole = count.round();
    if (count - whole).abs() > 1e-9 || !(2.0..=MAX_COPIES as f64).contains(&whole) {
        return None;
    }
    let step = match kind(spacing)? {
        "pitch" => amount(body.get("pitch")?, design)?,
        "span" => {
            let span = amount(body.get("span")?, design)?;
            // A whole turn has no last copy on the first one.
            let turn = (span.abs() - std::f64::consts::TAU).abs() <= 1e-9;
            span / if turn { whole } else { whole - 1.0 }
        }
        _ => return None,
    };
    let copies = (1..MAX_COPIES).map(|at| at as f64);
    let angles: Vec<f64> = copies
        .take_while(|at| *at < whole)
        .map(|at| at * step)
        .collect();
    angles
        .iter()
        .all(|angle| angle.is_finite())
        .then_some(angles)
}

/// The value of a literal or of the parameter a setting names.
fn amount(row: &Value, design: &Design) -> Option<f64> {
    match kind(row)? {
        "literal" => row.get("value")?.as_f64(),
        "parameter" => {
            let id = row.get("value")?.as_str()?;
            let row = design.parameters.iter().find(|row| row.id.as_str() == id)?;
            serde_json::to_value(&row.value)
                .ok()?
                .get("value")?
                .as_f64()
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::placement::IDENTITY;
    use serde_json::json;
    use std::f64::consts::{PI, TAU};

    const AXIS: Vector = [1.0, 0.0, 0.0];

    fn plane(origin: Vector, normal: Vector) -> Face {
        Face::Plane { origin, normal }
    }

    /// The faces of a fin 1 thick, from 1 to 3 along x, that ends 5 from the x axis.
    fn fin() -> Vec<Face> {
        vec![
            plane([2.0, 3.0, 0.5], [0.0, 0.0, 1.0]),
            plane([2.0, 3.0, -0.5], [0.0, 0.0, -1.0]),
            plane([2.0, 5.0, 0.0], [0.0, 1.0, 0.0]),
            plane([3.0, 3.0, 0.0], AXIS),
            plane([1.0, 3.0, 0.0], [-1.0, 0.0, 0.0]),
        ]
    }

    /// `faces` turned by `angle` about the x axis.
    fn turned_by(faces: &[Face], angle: f64) -> Vec<Face> {
        faces
            .iter()
            .map(|face| match *face {
                Face::Plane { origin, normal } => {
                    plane(about(AXIS, angle, origin), about(AXIS, angle, normal))
                }
                other => other,
            })
            .collect()
    }

    /// A hub about the x axis with the fin and its copies at `angles`.
    fn hub(angles: &[f64]) -> Vec<Face> {
        let mut faces = vec![Face::Cylinder {
            origin: [0.0; 3],
            axis: AXIS,
            radius: 2.2,
        }];
        faces.extend(fin());
        for angle in angles {
            faces.extend(turned_by(&fin(), *angle));
        }
        faces
    }

    /// The step that made the first fin: a symmetric extrude of its outline, drawn at z = 0. Its
    /// inner line lies inside the hub and left no face.
    fn seed() -> BTreeMap<String, Evidence> {
        let corners = [
            [1.0, 2.0, 0.0],
            [3.0, 2.0, 0.0],
            [3.0, 5.0, 0.0],
            [1.0, 5.0, 0.0],
        ];
        let step = Evidence::symmetric([0.0, 0.0, 1.0], &corners, 0.5, fin());
        BTreeMap::from([("fin".to_owned(), step)])
    }

    fn pattern(origin: Vector, axis: Vector, faces: Vec<Face>) -> Turned {
        Turned {
            seeds: vec!["fin".to_owned()],
            origin,
            axis,
            angles: vec![TAU / 3.0, 2.0 * TAU / 3.0],
            faces,
        }
    }

    #[test]
    fn a_circular_pattern_turns_where_every_copy_stands() {
        let (seed, placed) = (seed(), BTreeMap::from([("fin", IDENTITY)]));
        let thirds = [TAU / 3.0, 2.0 * TAU / 3.0];
        let fits = |pattern: &Turned, by: &Placement3x4| pattern.fits(by, &seed, &placed);
        let right = pattern([1.75, 0.0, 0.0], AXIS, hub(&thirds));
        assert!(fits(&right, &IDENTITY));
        // The other way round the copies stand at the same places.
        assert!(fits(
            &pattern([0.0; 3], [-1.0, 0.0, 0.0], hub(&thirds)),
            &IDENTITY
        ));
        // Where the component of the pattern stands now, the axis is elsewhere.
        let mut shifted = IDENTITY;
        shifted[1][3] = 40.0;
        assert!(!fits(&right, &shifted));
    }

    #[test]
    fn a_circular_pattern_about_another_axis_is_not_proven() {
        let (seed, placed) = (seed(), BTreeMap::from([("fin", IDENTITY)]));
        let thirds = [TAU / 3.0, 2.0 * TAU / 3.0];
        let fits = |pattern: &Turned| pattern.fits(&IDENTITY, &seed, &placed);
        // Beside the stated axis, slanted to it, and along another one.
        assert!(!fits(&pattern([0.0, 1e-3, 0.0], AXIS, hub(&thirds))));
        assert!(!fits(&pattern([0.0, 0.0, 1e-3], AXIS, hub(&thirds))));
        let slanted = unit([1.0, 1e-3, 0.0]).unwrap();
        assert!(!fits(&pattern([0.0; 3], slanted, hub(&thirds))));
        assert!(!fits(&pattern([0.0; 3], [0.0, 0.0, 1.0], hub(&thirds))));
        // A copy is missing, or stands at another angle.
        assert!(!fits(&pattern([0.0; 3], AXIS, hub(&thirds[..1]))));
        assert!(!fits(&pattern([0.0; 3], AXIS, hub(&[thirds[0], 3.0]))));
        // Only faces square to the axis are left of the fin: they fit any axis along x.
        let ends = |angle: f64| turned_by(&fin()[3..], angle);
        let mut discs = ends(0.0);
        discs.extend(thirds.iter().flat_map(|angle| ends(*angle)));
        assert!(!fits(&pattern([0.0; 3], AXIS, discs)));
        // Nothing says where the repeated step was made.
        let right = pattern([0.0; 3], AXIS, hub(&thirds));
        assert!(!right.fits(&IDENTITY, &seed, &BTreeMap::new()));
        assert!(!right.fits(&IDENTITY, &BTreeMap::new(), &placed));
    }

    #[test]
    fn the_copies_of_a_circular_pattern_stand_at_the_angles_it_states() {
        let design = Design::default();
        let number = |value: f64| json!({"kind": "literal", "value": value});
        let run = |kind: &str, key: &str, count: f64, angle: f64| {
            let mut value = json!({"count": number(count)});
            value[key] = number(angle);
            json!({"spacing": {"kind": kind, "value": value}, "sides": {"kind": "one"},
                "increments": []})
        };
        let near = |found: Option<Vec<f64>>, stated: &[f64]| {
            let found = found.unwrap();
            assert_eq!(found.len(), stated.len());
            assert!(found.iter().zip(stated).all(|(a, b)| (a - b).abs() < 1e-12));
        };
        let whole = run("span", "span", 3.0, TAU);
        near(angles(&whole, &design), &[TAU / 3.0, 2.0 * TAU / 3.0]);
        let half = run("span", "span", 3.0, PI);
        near(angles(&half, &design), &[PI / 2.0, PI]);
        near(
            angles(&run("pitch", "pitch", 3.0, 0.4), &design),
            &[0.4, 0.8],
        );
        for (key, value) in [
            (
                "sides",
                json!({"kind": "symmetric", "value": {"count": "total"}}),
            ),
            ("seed", number(2.0)),
            ("increments", json!([number(1.0)])),
        ] {
            let mut other = whole.clone();
            other[key] = value;
            assert_eq!(angles(&other, &design), None, "{key}");
        }
        assert_eq!(angles(&run("span", "span", 1.0, TAU), &design), None);
        assert_eq!(angles(&run("span", "span", 2.5, TAU), &design), None);
    }
}
