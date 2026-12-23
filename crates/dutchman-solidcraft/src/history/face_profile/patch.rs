//! The part of a cylinder between two circular rims and two straight sides, or all the way
//! round, as the end of an extrude.

use super::*;

/// How near (radians) the turn of a patch is to a whole one that counts as whole.
const WHOLE: f64 = 1e-9;

/// The part of a cylinder that a face covers.
#[derive(Clone, Debug)]
pub(in crate::history) struct Patch {
    /// The face in the source.
    pub(in crate::history) face: String,
    pub(in crate::history) origin: V3,
    pub(in crate::history) axis: V3,
    pub(in crate::history) radius: f64,
    /// The heights of the rims along the axis, from the origin.
    pub(in crate::history) low: f64,
    pub(in crate::history) high: f64,
    /// The direction from the axis to where the face starts.
    pub(in crate::history) from: V3,
    /// How far the face runs from there, counter-clockwise about the axis.
    pub(in crate::history) turn: f64,
}

impl Patch {
    /// The patch a `to_round_face` end states.
    pub(in crate::history) fn read(termination: &Value) -> Option<Self> {
        let surface = termination.get("surface")?;
        let patch = termination.get("patch")?;
        if surface.get("kind")?.as_str()? != "cylinder" {
            return None;
        }
        let axis = unit(v3(surface.get("axis"))?)?;
        let from = v3(patch.get("from"))?;
        let out = Self {
            face: termination.get("face")?.as_str()?.to_owned(),
            origin: v3(surface.get("origin"))?,
            axis,
            radius: number(surface.get("radius"))?,
            low: number(patch.get("low"))?,
            high: number(patch.get("high"))?,
            from: unit(sub(from, scale(axis, dot(from, axis))))?,
            turn: number(patch.get("turn"))?,
        };
        (out.radius > NEAR
            && out.high - out.low > NEAR
            && out.turn > 0.0
            && out.turn <= TAU + WHOLE)
            .then_some(out)
    }

    /// The patch of the one face a historical selection names, where the input state of `feature`
    /// holds its whole boundary. `None` for a face that is not a part of a cylinder like that,
    /// and for one that goes all the way round.
    pub(in crate::history) fn part(feature: &Value, value: &Value, ctx: &Context) -> Option<Self> {
        let faces = boundaries(feature, value, ctx).ok()?;
        let [face] = faces.as_slice() else {
            return None;
        };
        let cylinder = cylinder_carrier(face, false).ok()?;
        let mut arcs = face.edges.iter().filter_map(|edge| {
            let Edge::Arc {
                start,
                end,
                center,
                axis,
                ..
            } = edge
            else {
                return None;
            };
            let turn = edge_sweep(edge);
            let along = (dot(*axis, cylinder.axis) > 0.0) == (turn > 0.0);
            let first = if along { start } else { end };
            Some((unit(sub(*first, *center))?, turn.abs()))
        });
        let ((from, turn), (other, same)) = (arcs.next()?, arcs.next()?);
        if face.edges.len() != 4
            || arcs.next().is_some()
            || norm(sub(from, other)) > ANGLE
            || (turn - same).abs() > ANGLE
        {
            return None;
        }
        Some(Self {
            face: face.source_id.clone()?,
            origin: cylinder.origin,
            axis: cylinder.axis,
            radius: cylinder.radius,
            low: cylinder.low,
            high: cylinder.high,
            from,
            turn,
        })
    }

    pub(in crate::history) fn whole(&self) -> bool {
        self.turn >= TAU - WHOLE
    }

    /// The direction from the axis, `turn` radians on from where the face starts.
    fn radial(&self, turn: f64) -> V3 {
        add(
            scale(self.from, turn.cos()),
            scale(cross(self.axis, self.from), turn.sin()),
        )
    }

    /// The point of the cylinder at that turn and at `height`.
    pub(in crate::history) fn at(&self, turn: f64, height: f64) -> V3 {
        add(
            add(self.origin, scale(self.axis, height)),
            scale(self.radial(turn), self.radius),
        )
    }

    /// The face's whole boundary, to find it on the replayed input.
    fn boundary(&self) -> Boundary {
        let mut edges = Vec::new();
        for height in [self.low, self.high] {
            let center = add(self.origin, scale(self.axis, height));
            let (start, mid) = (self.at(0.0, height), self.at(self.turn / 2.0, height));
            edges.push(if self.whole() {
                Edge::Circle {
                    start,
                    mid,
                    center,
                    radius: self.radius,
                    axis: self.axis,
                }
            } else {
                Edge::Arc {
                    start,
                    mid,
                    end: self.at(self.turn, height),
                    center,
                    radius: self.radius,
                    axis: self.axis,
                }
            });
        }
        if !self.whole() {
            for turn in [0.0, self.turn] {
                edges.push(Edge::Line {
                    start: self.at(turn, self.low),
                    end: self.at(turn, self.high),
                });
            }
        }
        Boundary {
            source_id: Some(self.face.clone()),
            edges,
            area: self.turn * self.radius * (self.high - self.low),
        }
    }

    /// The proof that the replayed input holds this face, and only one like it. To Object picks
    /// `point` on it.
    pub(in crate::history) fn proof(&self, point: V3) -> Proof {
        cylinder_terminal(point, vec![self.boundary()])
    }
}

#[cfg(test)]
mod tests;
