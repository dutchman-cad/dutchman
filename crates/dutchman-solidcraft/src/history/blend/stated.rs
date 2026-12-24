//! What the source states about an input edge besides its curve: the body it belongs to and the
//! two faces it joins. Both come from the blend's own input topology and are used only to tell
//! rebuilt edges at one place apart ([`super::locate`]).

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::{distance, dot, number, parallel, scale, sub, unit, v3, ANGLE, PLANE, V3};
use crate::history::{modify, Context};
use crate::verify::ReplayedFace;

/// Most rows of an input topology's face lists read here.
const ROWS: usize = 10_000;

/// The surface of one of an input edge's two faces.
#[derive(Clone, Copy, Debug)]
pub(super) enum Side {
    /// A plane, by the unit normal pointing out of its body. The edge lies on it, so its
    /// position adds nothing.
    Plane { outward: V3 },
    Cylinder {
        origin: V3,
        axis: V3,
        radius: f64,
    },
}

impl Side {
    fn read(row: &Value) -> Option<Self> {
        let surface = row.get("surface")?;
        match surface.get("kind")?.as_str()? {
            "plane" => {
                let normal = unit(v3(surface.get("normal"))?)?;
                let sign = if row.get("reversed")?.as_bool()? {
                    -1.0
                } else {
                    1.0
                };
                Some(Self::Plane {
                    outward: scale(normal, sign),
                })
            }
            "cylinder" => Some(Self::Cylinder {
                origin: v3(surface.get("origin"))?,
                axis: unit(v3(surface.get("axis"))?)?,
                radius: number(surface.get("radius")).filter(|r| r.is_finite() && *r > 0.0)?,
            }),
            _ => None,
        }
    }

    /// Whether the rebuilt `face` lies on this surface, facing the same way where it is a plane.
    pub(super) fn fits(&self, face: &ReplayedFace) -> bool {
        match *self {
            Self::Plane { outward } => face
                .normal
                .and_then(unit)
                .is_some_and(|normal| dot(normal, outward) >= 1.0 - ANGLE),
            Self::Cylinder {
                origin,
                axis,
                radius,
            } => face.cylinder.is_some_and(|found| {
                let off = sub(found.origin, origin);
                parallel(found.axis, axis)
                    && (found.radius - radius).abs() <= PLANE
                    && distance(off, scale(axis, dot(off, axis))) <= PLANE
            }),
        }
    }
}

/// Reads bodies and faces of the edges in one input topology `state` of `feature`.
pub(super) struct Stated<'a> {
    feature: &'a Value,
    state: &'a Value,
    /// The written name of each body looked up so far.
    names: BTreeMap<String, Option<String>>,
}

impl<'a> Stated<'a> {
    pub(super) fn new(feature: &'a Value, state: &'a Value) -> Self {
        Self {
            feature,
            state,
            names: BTreeMap::new(),
        }
    }

    fn rows(&self, key: &str) -> Option<&'a [Value]> {
        self.state
            .get(key)?
            .as_array()
            .map(Vec::as_slice)
            .filter(|rows| rows.len() <= ROWS)
    }

    /// The one row of `key` for `face`.
    fn row(&self, key: &str, face: &Value) -> Option<&'a Value> {
        let mut found = self
            .rows(key)?
            .iter()
            .filter(|row| row.get("face") == Some(face));
        let row = found.next()?;
        found.next().is_none().then_some(row)
    }

    /// The surfaces of the two faces the edge `sample` joins. `None` unless both are read.
    pub(super) fn sides(&self, sample: &Value) -> Option<[Side; 2]> {
        let [a, b] = faces(sample)?;
        Some([
            Side::read(self.row("face_geometry", a)?)?,
            Side::read(self.row("face_geometry", b)?)?,
        ])
    }

    /// The written name of the body the edge `sample` belongs to: the body that owns both its
    /// faces, or the only body the state holds.
    pub(super) fn owner(&mut self, sample: &Value, ctx: &Context) -> Option<String> {
        let held = self.rows("bodies")?;
        let of = |face: &Value| self.row("face_owners", face)?.get("body");
        let owned = faces(sample).and_then(|[a, b]| {
            let body = of(a)?;
            (of(b) == Some(body)).then_some(body)
        });
        let body = match (owned, held) {
            (Some(body), _) => body,
            (None, [only]) => only,
            _ => return None,
        };
        if !held.contains(body) {
            return None;
        }
        let id = body.as_str()?;
        if let Some(known) = self.names.get(id) {
            return known.clone();
        }
        let selection = json!({"kind": "historical",
            "value": {"state": self.state.get("id"), "bodies": [body]}});
        let name = modify::input_state_body(self.feature, &selection, ctx)
            .ok()
            .and_then(|named| match named.as_slice() {
                [(_, name)] => Some(name.clone()),
                _ => None,
            });
        self.names.insert(id.to_owned(), name.clone());
        name
    }
}

/// The two different faces the edge `sample` states.
fn faces(sample: &Value) -> Option<[&Value; 2]> {
    match sample.get("faces")?.as_array()?.as_slice() {
        [a, b] if a != b => Some([a, b]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::{Side, Stated};
    use crate::history::Context;
    use crate::verify::{ReplayedCylinder, ReplayedFace};

    fn plane(face: &str, normal: [f64; 3], reversed: bool) -> Value {
        let [x, y, z] = normal;
        json!({"face": face, "reversed": reversed, "surface": {"kind": "plane",
            "origin": {"x": 0.0, "y": 0.0, "z": 0.0}, "normal": {"x": x, "y": y, "z": z}}})
    }

    fn state() -> Value {
        json!({"id": "state", "input_of": "blend", "bodies": ["one", "two"],
            "face_owners": [{"face": "top", "body": "one"}, {"face": "side", "body": "one"},
                {"face": "far", "body": "two"}],
            "face_geometry": [plane("top", [0.0, 0.0, 1.0], false),
                plane("side", [1.0, 0.0, 0.0], true),
                {"face": "bore", "surface": {"kind": "torus"}}]})
    }

    fn face(normal: Option<[f64; 3]>, cylinder: Option<ReplayedCylinder>) -> ReplayedFace {
        ReplayedFace {
            name: "face".to_owned(),
            area: 1.0,
            normal,
            cylinder,
            point: [0.0; 3],
        }
    }

    #[test]
    fn an_edge_belongs_to_the_body_that_owns_both_its_faces() {
        let model = json!({"feature_input_topologies": [state()]});
        let mut ctx = Context::testing(&model);
        ctx.named_bodies = vec![
            ("one".to_owned(), "Block".to_owned()),
            ("two".to_owned(), "Lid".to_owned()),
        ];
        let (feature, state) = (json!({"id": "blend"}), state());
        let mut stated = Stated::new(&feature, &state);
        let mut owner = |faces: Value| stated.owner(&json!({"faces": faces}), &ctx);
        assert_eq!(owner(json!(["top", "side"])).as_deref(), Some("Block"));
        // Faces of two bodies, an unowned face, and no faces in a state of two bodies.
        assert_eq!(owner(json!(["top", "far"])), None);
        assert_eq!(owner(json!(["top", "bore"])), None);
        assert_eq!(owner(json!([])), None);
    }

    #[test]
    fn a_plane_side_faces_out_of_its_body_and_an_unread_surface_gives_no_sides() {
        let (feature, state) = (json!({"id": "blend"}), state());
        let stated = Stated::new(&feature, &state);
        let [top, side] = stated.sides(&json!({"faces": ["top", "side"]})).unwrap();
        assert!(top.fits(&face(Some([0.0, 0.0, 1.0]), None)));
        assert!(!top.fits(&face(Some([0.0, 0.0, -1.0]), None)));
        assert!(!top.fits(&face(None, None)));
        // The side's stored normal points into the body.
        assert!(side.fits(&face(Some([-1.0, 0.0, 0.0]), None)));
        assert!(!side.fits(&face(Some([1.0, 0.0, 0.0]), None)));
        assert!(stated.sides(&json!({"faces": ["top", "bore"]})).is_none());
        assert!(stated.sides(&json!({"faces": ["top", "top"]})).is_none());
    }

    #[test]
    fn a_cylinder_side_needs_its_axis_and_radius() {
        let side = Side::Cylinder {
            origin: [1.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            radius: 2.0,
        };
        let on = |origin, axis, radius| {
            side.fits(&face(
                None,
                Some(ReplayedCylinder {
                    origin,
                    axis,
                    radius,
                }),
            ))
        };
        assert!(on([1.0, 0.0, 7.0], [0.0, 0.0, -1.0], 2.0));
        assert!(!on([2.0, 0.0, 7.0], [0.0, 0.0, 1.0], 2.0));
        assert!(!on([1.0, 0.0, 7.0], [0.0, 1.0, 0.0], 2.0));
        assert!(!on([1.0, 0.0, 7.0], [0.0, 0.0, 1.0], 2.5));
        assert!(!side.fits(&face(Some([0.0, 0.0, 1.0]), None)));
    }
}
