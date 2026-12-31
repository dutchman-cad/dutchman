//! The faces of other components that an extrude of a part sweeps.
//!
//! The part doesn't hold the body such a face is on, so its own states don't show the face. The
//! state of the whole design right before the step does. The outline of the face goes from there
//! into the part, moved the way the source states that the two components lay at the pick. Which
//! side of the face is outside comes with it, because the part has no body to find that on.
//!
//! Without a stated place the step keeps its refusal: where the components are now says nothing
//! about the pick, and the outline would be drawn there without a doubt being shown.

use std::collections::BTreeSet;

use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::document::Topology;
use serde_json::Value;

use super::picked_place;
use crate::design_history::states::StateIndex;
use crate::placement::Placement3x4;

/// The most faces one profile has here.
const FACES: usize = 16;

/// The profile faces of a step, as the whole design holds them right before it.
#[derive(Debug)]
pub(super) struct Profile {
    /// The faces, what bounds them, and nothing else.
    held: Topology,
    /// How the component of the faces lay in that of the step at the pick.
    by: Placement3x4,
}

impl Profile {
    /// The profile of `feature`, when it is faces of another component whose place at the pick is
    /// stated, and `stored` holds every one of them.
    pub(super) fn of(feature: &Feature, stored: &StateIndex<'_>) -> Option<Self> {
        let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
            return None;
        };
        let by = picked_place::read(extrude.native_options.get(picked_place::OPTION)?).ok()?;
        let profile = serde_json::to_value(&extrude.profile).ok()?;
        let faces = foreign_faces(&profile)?;
        let held = stored.faces_held_before(feature.id.as_str(), &faces)?;
        Some(Self { held, by })
    }

    /// The faces as an input of `feature`, in the coordinates of its component.
    pub(super) fn row(&self, feature: &str) -> Option<Value> {
        crate::design_history::foreign_profiles::row(&self.held, &self.by, feature)
    }
}

/// The faces that `profile` picks, when all of them are in one other component than the step.
fn foreign_faces(profile: &Value) -> Option<BTreeSet<&str>> {
    if profile.pointer("/at/kind")?.as_str()? != "input"
        || profile.pointer("/picks/kind")?.as_str()? != "named"
    {
        return None;
    }
    let picks = profile.pointer("/picks/value")?.as_array()?;
    let context = picks.first()?.get("context")?;
    if picks.len() > FACES || !elsewhere(context) {
        return None;
    }
    let mut faces = BTreeSet::new();
    for pick in picks {
        let [face] = pick.get("resolved")?.as_array()?.as_slice() else {
            return None;
        };
        if face.get("kind")?.as_str()? != "face" || pick.get("context") != Some(context) {
            return None;
        }
        faces.insert(face.get("value")?.as_str()?);
    }
    (faces.len() == picks.len()).then_some(faces)
}

/// Whether a pick's `context` states another occurrence than the step's own.
fn elsewhere(context: &Value) -> bool {
    let value = context.get("value").unwrap_or(&Value::Null);
    let path = |key: &str| value.get(key).filter(|path| !path.is_null());
    match context.get("kind").and_then(Value::as_str) {
        Some("occurrence") => value.as_array().is_some_and(|path| !path.is_empty()),
        Some("in_context") => path("own").is_some() && path("own") != path("target"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pick(own: &str, target: &str, face: &str) -> Value {
        let path = |id: &str| json!([{"occurrence": {"kind": "occurrence", "value": id}}]);
        json!({
            "target": {"kind": "native", "value": {}},
            "resolved": [{"kind": "face", "value": face}],
            "context": {"kind": "in_context", "value": {
                "assembly": {"definition": "root"}, "own": path(own), "target": path(target)}},
        })
    }

    fn profile(picks: Vec<Value>) -> Value {
        json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": picks}})
    }

    #[test]
    fn only_faces_of_one_other_component_are_taken() {
        let taken = profile(vec![pick("a", "b", "one"), pick("a", "b", "two")]);
        assert_eq!(foreign_faces(&taken), Some(BTreeSet::from(["one", "two"])));
        for refused in [
            // The step's own component.
            profile(vec![pick("a", "a", "one")]),
            // Two components, which one stated place can't put into the part.
            profile(vec![pick("a", "b", "one"), pick("a", "c", "two")]),
            // The same face twice.
            profile(vec![pick("a", "b", "one"), pick("a", "b", "one")]),
            profile(Vec::new()),
        ] {
            assert_eq!(foreign_faces(&refused), None, "{refused}");
        }
        let mut edge = pick("a", "b", "one");
        edge["resolved"][0]["kind"] = json!("edge");
        assert_eq!(foreign_faces(&profile(vec![edge])), None);
        let mut unresolved = pick("a", "b", "one");
        unresolved["resolved"] = json!([]);
        assert_eq!(foreign_faces(&profile(vec![unresolved])), None);
        let mut pinned = taken;
        pinned["at"]["kind"] = json!("pinned");
        assert_eq!(foreign_faces(&pinned), None);
    }
}
