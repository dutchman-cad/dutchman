//! Whether a stored body whose kind the source does not state is one closed solid.
//!
//! Onshape's body states list faces, loops and edges, and no body kind: cadmpeg gives such a
//! body as `general`, in one region and one shell. Written like that it would open as a surface.
//! Faces that share every edge in opposite directions, in one piece, enclose a solid.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::topology::{BodyKind, EdgeCarrier, Sense};

/// Marks the body `body` of `records` as a solid when its kind is not stated and its faces
/// prove it. A body with a stated kind is left as it is. `Err` says what is incomplete.
pub fn prove(records: &mut Topology, body: &str) -> Result<(), String> {
    let Some(at) = records
        .bodies
        .iter()
        .position(|row| row.id.as_str() == body)
    else {
        return Err("the stored state does not hold it".to_owned());
    };
    if records
        .bodies
        .get(at)
        .is_none_or(|row| row.kind != BodyKind::General)
    {
        return Ok(());
    }
    let shell = closed_shell(records, body)?;
    if let Some(row) = records.bodies.get_mut(at) {
        row.kind = BodyKind::Solid;
    }
    // Every edge of its faces is accounted for, so no face of the shell is missing.
    for row in &mut records.shells {
        if row.id.as_str() == shell {
            row.unstated = None;
        }
    }
    Ok(())
}

fn count(number: usize, one: &str, several: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { several })
}

/// The id of the one shell of `body`, when its faces close.
fn closed_shell(records: &Topology, body: &str) -> Result<String, String> {
    let regions: BTreeSet<&str> = records
        .regions
        .iter()
        .filter(|region| region.body.as_str() == body && region.unstated.is_none())
        .map(|region| region.id.as_str())
        .collect();
    let shells: Vec<_> = records
        .shells
        .iter()
        .filter(|shell| regions.contains(shell.region.as_str()))
        .collect();
    let shell = match shells.as_slice() {
        [shell] => *shell,
        [] => return Err("no faces are stored for it".to_owned()),
        _ => return Err("it is stored in several shells".to_owned()),
    };
    if !shell.members.is_empty() {
        return Err("loose edges or points are stored with its faces".to_owned());
    }
    let faces: BTreeMap<&str, usize> = records
        .faces
        .iter()
        .filter(|face| face.shell == shell.id)
        .enumerate()
        .map(|(at, face)| (face.id.as_str(), at))
        .collect();
    if faces.is_empty() {
        return Err("no faces are stored for it".to_owned());
    }
    let own: Vec<_> = records
        .faces
        .iter()
        .filter(|face| faces.contains_key(face.id.as_str()))
        .collect();
    let partial = own.iter().filter(|face| face.loops.is_partial()).count();
    if partial > 0 {
        return Err(format!(
            "the boundaries of {} are not stored whole",
            count(partial, "face", "faces")
        ));
    }
    let surfaces: BTreeSet<&str> = records
        .surfaces
        .iter()
        .filter(|surface| {
            !matches!(
                surface.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
            )
        })
        .map(|surface| surface.id.as_str())
        .collect();
    let unread = own
        .iter()
        .filter(|face| !surfaces.contains(face.surface.as_str()))
        .count();
    if unread > 0 {
        return Err(format!(
            "the surfaces of {} could not be read",
            count(unread, "face", "faces")
        ));
    }
    // Each edge's uses: the face, and whether the face runs along the edge.
    let loops: BTreeMap<&str, usize> = records
        .loops
        .iter()
        .filter_map(|row| Some((row.id.as_str(), *faces.get(row.face.as_str())?)))
        .collect();
    let mut uses: BTreeMap<&str, Vec<(usize, bool)>> = BTreeMap::new();
    for coedge in &records.coedges {
        if let Some(face) = loops.get(coedge.owner_loop.as_str()) {
            uses.entry(coedge.edge.as_str())
                .or_default()
                .push((*face, coedge.sense == Sense::Forward));
        }
    }
    let curves: BTreeSet<&str> = records
        .curves
        .iter()
        .filter(|curve| {
            !matches!(
                curve.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
            )
        })
        .map(|curve| curve.id.as_str())
        .collect();
    let read: BTreeSet<&str> = records
        .edges
        .iter()
        .filter(|edge| match &edge.carrier {
            EdgeCarrier::Curve(curve) | EdgeCarrier::Bounded(curve, _) => {
                curves.contains(curve.as_str())
            }
            EdgeCarrier::Free | EdgeCarrier::Endpoints(_) => false,
        })
        .map(|edge| edge.id.as_str())
        .collect();
    let unread = uses.keys().filter(|edge| !read.contains(*edge)).count();
    if unread > 0 {
        return Err(format!(
            "the curves of {} could not be read",
            count(unread, "edge", "edges")
        ));
    }
    let mut pieces = Pieces::new(faces.len());
    let mut open = 0_usize;
    for sides in uses.values() {
        match sides.as_slice() {
            [(first, along), (second, against)] if along != against => pieces.join(*first, *second),
            _ => open = open.saturating_add(1),
        }
    }
    if open > 0 {
        return Err(format!(
            "its faces do not close: {} not shared by two faces that run opposite ways",
            count(open, "edge is", "edges are")
        ));
    }
    if pieces.number > 1 {
        return Err(format!(
            "its faces form {} separate closed shells, and the file does not say which are hollows",
            pieces.number
        ));
    }
    Ok(shell.id.as_str().to_owned())
}

/// Faces joined by the edges they share.
struct Pieces {
    of: Vec<usize>,
    number: usize,
}

impl Pieces {
    fn new(faces: usize) -> Self {
        Self {
            of: (0..faces).collect(),
            number: faces,
        }
    }

    fn root(&mut self, mut at: usize) -> usize {
        while let Some(&up) = self.of.get(at) {
            if up == at {
                break;
            }
            // Halve the path, so long chains of faces stay quick.
            let above = self.of.get(up).copied().unwrap_or(up);
            if let Some(slot) = self.of.get_mut(at) {
                *slot = above;
            }
            at = above;
        }
        at
    }

    fn join(&mut self, first: usize, second: usize) {
        let (first, second) = (self.root(first), self.root(second));
        if first == second {
            return;
        }
        if let Some(slot) = self.of.get_mut(first) {
            *slot = second;
            self.number = self.number.saturating_sub(1);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use serde_json::{json, Value};

    const BODY: &str = "synthetic:cube:body#0";

    /// The unit cube as a source that states no body kind stores it, after `edit`.
    fn stored(edit: impl FnOnce(&mut Value)) -> Topology {
        let cube = cadmpeg_ir::examples::unit_cube().unwrap();
        let mut wire = serde_json::to_value(&cube.geometry).unwrap();
        wire["bodies"][0]["kind"] = json!("general");
        wire["shells"][0]["unstated"] = json!("members");
        edit(&mut wire);
        serde_json::from_value(wire).unwrap()
    }

    #[test]
    fn faces_that_share_every_edge_make_a_solid() {
        let mut records = stored(|_| {});
        prove(&mut records, BODY).unwrap();
        assert_eq!(records.bodies[0].kind, BodyKind::Solid);
        assert!(records.shells[0].unstated.is_none());
    }

    #[test]
    fn a_stated_kind_is_kept() {
        let mut records = stored(|wire| wire["bodies"][0]["kind"] = json!("sheet"));
        prove(&mut records, BODY).unwrap();
        assert_eq!(records.bodies[0].kind, BodyKind::Sheet);
    }

    #[test]
    fn an_incomplete_body_is_refused_with_what_is_missing() {
        // A cube without one face leaves that face's four edges with one neighbour.
        let open = stored(|wire| {
            let face = wire["faces"].as_array_mut().unwrap().remove(0);
            let gone: Vec<Value> = wire["loops"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|row| row["face"] == face["id"])
                .map(|row| row["id"].clone())
                .collect();
            for (arena, key) in [("loops", "id"), ("coedges", "owner_loop")] {
                wire[arena]
                    .as_array_mut()
                    .unwrap()
                    .retain(|row| !gone.contains(&row[key]));
            }
        });
        let partial = stored(|wire| {
            wire["faces"][0]["loops"] = json!({"kind": "partial_unspecified", "loops": []});
        });
        let unread = stored(|wire| {
            wire["surfaces"][0]["geometry"] =
                json!({"kind": "solved", "value": {"kind": "unknown"}});
        });
        for (mut records, said) in [
            (open, "4 edges are not shared"),
            (partial, "the boundaries of 1 face are not stored whole"),
            (unread, "the surfaces of 1 face could not be read"),
        ] {
            let why = prove(&mut records, BODY).unwrap_err();
            assert!(why.contains(said), "{why}");
            assert_eq!(records.bodies[0].kind, BodyKind::General);
        }
    }

    #[test]
    fn two_closed_shells_are_not_taken_for_one_solid() {
        let mut wire = serde_json::to_value(stored(|_| {})).unwrap();
        let second: Value = serde_json::from_str(
            &wire
                .to_string()
                .replace("synthetic:cube:", "synthetic:other:"),
        )
        .unwrap();
        for (arena, rows) in second.as_object().unwrap() {
            if matches!(arena.as_str(), "bodies" | "regions" | "shells") {
                continue;
            }
            for row in rows.as_array().unwrap() {
                let mut row = row.clone();
                if arena == "faces" {
                    row["shell"] = wire["shells"][0]["id"].clone();
                }
                wire[arena].as_array_mut().unwrap().push(row);
            }
        }
        let mut records: Topology = serde_json::from_value(wire).unwrap();
        let why = prove(&mut records, BODY).unwrap_err();
        assert!(why.contains("2 separate closed shells"), "{why}");
    }
}
