//! The end of an extrusion at a face of another part.
//!
//! A SolidWorks part that is edited in an assembly can end an extrusion at a face of another
//! part. Its reference names nothing in this part, and keeps a copy of the face. The reader
//! states the plane of the copy; for any face of this part it states none.

use serde_json::{json, Value};

use super::{kind, payload, StatedPlane, PINNED_PLANE};
use crate::design_history::ops::refuse_stated;

/// The plane of the one face of another part that `selection` picks for the feature `feature`,
/// or `None` where the selection picks something else.
pub(super) fn plane(selection: &Value, feature: &str) -> Option<Result<Value, String>> {
    let picks = selection.get("picks")?;
    if !feature.starts_with("sldprt:")
        || selection.get("at") != Some(&json!({"kind":"input"}))
        || kind(picks) != Some("named")
    {
        return None;
    }
    let [pick] = payload(picks).as_array()?.as_slice() else {
        return None;
    };
    refuse_stated(pick, &["target", "native", "witness"], &[]).ok()?;
    let witness = pick.get("witness")?;
    refuse_stated(witness, &["surface", "curves"], &[]).ok()?;
    let surface = witness.get("surface").filter(|v| !v.is_null())?;
    let bare = witness.get("curves").is_none_or(|v| v == &json!([]));
    if pick.pointer("/target/kind").and_then(Value::as_str) != Some("native") || !bare {
        return None;
    }
    Some(
        StatedPlane::read(surface).map(|stated| json!({"kind": PINNED_PLANE, "plane": stated.row})),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picked(z: f64) -> Value {
        json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
            "target":{"kind":"native","value":{}},
            "native":{"codec":"sldprt","value":{"kind":"text","value":"synthetic face"}},
            "witness":{"curves":[],"surface":{"kind":"plane","origin":{"x":1.0,"y":2.0,"z":z},
                "normal":{"x":0.0,"y":0.0,"z":-1.0},"u_axis":{"x":1.0,"y":0.0,"z":0.0}}}}]}})
    }

    #[test]
    fn a_face_of_another_part_ends_an_extrusion_at_its_plane() {
        let plane_of = |selection: &Value, feature: &str| plane(selection, feature);
        let found = plane_of(&picked(7.5), "sldprt:model:feature#1")
            .unwrap()
            .unwrap();
        assert_eq!(found["kind"], PINNED_PLANE);
        assert_eq!(found["plane"]["origin"]["z"], 7.5);

        // Only SolidWorks states a surface for nothing but a face of another part.
        assert!(plane_of(&picked(7.5), "f3d:model:feature#1").is_none());
        let changed = |change: &dyn Fn(&mut Value)| {
            let mut selection = picked(7.5);
            change(&mut selection);
            plane_of(&selection, "sldprt:model:feature#1")
        };
        assert!(changed(&|v| v["at"]["kind"] = json!("current")).is_none());
        let first = "/picks/value/0";
        let set = |field: &'static str, value: Value| {
            changed(&move |v: &mut Value| v.pointer_mut(first).unwrap()[field] = value.clone())
        };
        assert!(set("resolved", json!([{"kind":"face","value":"own"}])).is_none());
        assert!(set("target", json!({"kind":"entity","value":{}})).is_none());
        assert!(set("witness", Value::Null).is_none());
        // Two faces have no one end.
        assert!(changed(&|v| {
            let pick = v.pointer(first).unwrap().clone();
            v["picks"]["value"].as_array_mut().unwrap().push(pick);
        })
        .is_none());
    }
}
