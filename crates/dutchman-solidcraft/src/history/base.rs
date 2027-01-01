//! Base features and stored geometry: bodies a timeline holds without the steps that made
//! them (modeled directly, or imported), as SolidCraft Import features at their place in the
//! timeline, so the features after them keep their history.
//!
//! When the source keeps a base feature's own body (a history body, which cadmpeg gives when a
//! later feature changes it), that body is imported and the later features rebuild on it. The
//! same goes for a body in the nearest state stored before a step that may change it.
//! Otherwise the bodies are the design's as it ends, so a base body a later feature changes is
//! imported changed already. A later join, cut or intersection re-applies to it without changing
//! the shape: those features are kept but marked as re-applied, not rebuilt, and the base feature as
//! holding the final body. Any other later change (a move, a blend, a deleted face) would apply
//! twice, so such a base feature is refused, naming the feature that changes its body.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::topology::ShellMember;
use serde_json::{json, Value};

use dutchman_core::design_history::states::SettledBody;
use dutchman_core::{LinkedBody, LinkedCopy, Model, Report, Severity};

use super::{describe, name, Context, History, Linked};
use crate::container::Container;
use crate::step;

/// A body only a stored state of the source's history holds.
type StoredBody = dutchman_core::design_history::states::StateBody;

/// Stored solids have no construction recipe to lose.
pub(crate) const STORED_SOLID: &str =
    "This part holds an imported solid; there is no feature history to bring over";

/// Where a mapped base feature keeps the source bodies it imports, until they are restated.
const BODIES: &str = "_bodies";
/// Where it keeps their STEP text, until the text is stored in the container.
const STEP: &str = "_step";

/// Whether a base feature's operation `definition` resolves to no bodies at all: the source
/// proves it holds none, so it builds nothing.
pub(super) fn holds_none(definition: &Value) -> bool {
    let bodies = definition.get("bodies").unwrap_or(&Value::Null);
    bodies.get("kind").and_then(Value::as_str) == Some("resolved")
        && bodies
            .pointer("/value/bodies")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
}

/// For stored geometry none of whose bodies has a face: the identities a later step would use
/// it by. There is no solid or surface in it for SolidCraft to import. `None` as well when a
/// body is a subdivision cage or a mesh, or when the document does not state all of it: those
/// have a shape, so their step still stops the history.
pub(super) fn unheld(feature: &Value, ctx: &Context) -> Option<BTreeSet<String>> {
    if super::operation_kind(feature) != Some("stored_geometry")
        || feature
            .pointer("/source_properties/design_reference")
            .is_some()
    {
        return None;
    }
    let bodies: BTreeSet<&str> = feature
        .get("outputs")
        .and_then(Value::as_array)?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    if bodies.is_empty() {
        return None;
    }
    let geometry = &ctx.source?.ir.geometry;
    // A body that is not in the final geometry may have faces in an earlier state.
    let known: HashSet<&str> = geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .collect();
    if !bodies.iter().all(|body| known.contains(body)) {
        return None;
    }
    let owned: Vec<_> = geometry
        .regions
        .iter()
        .filter(|region| bodies.contains(region.body.as_str()))
        .collect();
    let regions: HashSet<&str> = owned.iter().map(|region| region.id.as_str()).collect();
    let shells: Vec<_> = geometry
        .shells
        .iter()
        .filter(|shell| regions.contains(shell.region.as_str()))
        .collect();
    // Faces the source has and the document does not state are no proof of an empty body.
    if geometry
        .bodies
        .iter()
        .any(|body| bodies.contains(body.id.as_str()) && body.unstated.is_some())
        || owned.iter().any(|region| region.unstated.is_some())
        || shells.iter().any(|shell| shell.unstated.is_some())
    {
        return None;
    }
    // A subdivision cage and a mesh are shapes without a face.
    let caged = shells.iter().any(|shell| {
        shell
            .members
            .iter()
            .any(|member| matches!(member, ShellMember::Subd { .. }))
    });
    let meshed = ctx.source?.ir.model.tessellations.iter().any(
        |mesh| matches!(&mesh.of, Meshed::Body { body, .. } if bodies.contains(body.as_str())),
    );
    if caged || meshed {
        return None;
    }
    let owners: HashSet<&str> = shells.iter().map(|shell| shell.id.as_str()).collect();
    if geometry
        .faces
        .iter()
        .any(|face| owners.contains(face.shell.as_str()))
    {
        return None;
    }
    let mut ids: BTreeSet<String> = bodies.iter().map(|id| (*id).to_owned()).collect();
    ids.extend(feature.get("id").and_then(Value::as_str).map(str::to_owned));
    for shell in shells {
        if let Ok(members) = serde_json::to_value(&shell.members) {
            identities(&members, &mut ids);
        }
    }
    Some(ids)
}

/// The strings in `value` that are record identities.
fn identities(value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::String(id) if id.contains('#') => {
            out.insert(id.clone());
        }
        Value::Array(values) => values.iter().for_each(|value| identities(value, out)),
        Value::Object(fields) => fields.values().for_each(|value| identities(value, out)),
        _ => {}
    }
}

/// Whether `value` names one of the identities `ids` anywhere in it.
pub(super) fn names_any<T>(value: &Value, ids: &BTreeMap<String, T>) -> Option<String> {
    match value {
        Value::String(id) => ids.contains_key(id).then(|| id.clone()),
        Value::Array(values) => values.iter().find_map(|value| names_any(value, ids)),
        Value::Object(fields) => fields.values().find_map(|value| names_any(value, ids)),
        _ => None,
    }
}

/// Maps a base feature whose operation is `definition`. `None` when earlier steps already made
/// every body it lists.
pub(super) fn map_step(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
    report: &mut Report,
) -> Result<Option<Value>, String> {
    let Some(ids) = resolved(definition) else {
        return map_unresolved(feature, definition, ctx).map(Some);
    };
    let mut own = Vec::new();
    for id in &ids {
        let Some(name) = made_earlier(feature, id, ctx) else {
            own.push(*id);
            continue;
        };
        let step = feature.get("id").and_then(Value::as_str);
        if !step
            .zip(ctx.states())
            .is_some_and(|(step, states)| states.unchanged_by(step, id))
        {
            return Err(format!(
                "an earlier step already made its body \"{name}\", and no stored state shows that \
                 this base feature leaves it as it was; importing it again would double it, which \
                 is not supported yet"
            ));
        }
    }
    let left = ids.len().saturating_sub(own.len());
    let mapped = if own.is_empty() && left > 0 {
        None
    } else {
        Some(map_bodies(feature, &own, ids.len() == 1, ctx)?)
    };
    if left > 0 {
        report.push(
            Severity::Info,
            describe(feature),
            format!(
                "{left} of the {} bodies it lists came from earlier steps and stay as they are, so \
                 they were not imported again",
                ids.len()
            ),
        );
    }
    Ok(mapped)
}

/// The bodies a base feature lists, when the selection is resolved.
fn resolved(definition: &Value) -> Option<Vec<&str>> {
    let bodies = definition.get("bodies")?;
    (bodies.get("kind").and_then(Value::as_str) == Some("resolved")).then(|| {
        bodies
            .pointer("/value/bodies")
            .and_then(Value::as_array)
            .map(|ids| ids.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default()
    })
}

/// Maps a base feature whose bodies the final model does not keep.
fn map_unresolved(feature: &Value, definition: &Value, ctx: &mut Context) -> Result<Value, String> {
    // A body stored only earlier in the timeline has no body in the final model for the
    // selection to resolve to; the source still keeps it as this feature's history body.
    if let Some(nest) = produced(feature, ctx) {
        return import_produced(feature, &nest, ctx);
    }
    if let Some(copy) = linked(feature, ctx) {
        return copy.and_then(|(id, body)| import_linked(feature, id, body, ctx));
    }
    let found = definition.pointer("/bodies/kind").and_then(Value::as_str);
    Err(super::unsupported_selection("body", found))
}

/// Maps the bodies `ids` a base feature made, each on its own evidence: one that a usable state
/// shows as from that state, and any other as the design ends with it, when no later step changes
/// it in a way that would apply twice. `alone` when the feature lists one body only.
fn map_bodies(
    feature: &Value,
    ids: &[&str],
    alone: bool,
    ctx: &mut Context,
) -> Result<Value, String> {
    let mut stated = Vec::new();
    let mut ending = Vec::new();
    let mut nests = Vec::new();
    // The states around the feature, or its own result, are not given up for the final shape.
    let mut proven = false;
    for (id, found) in ids.iter().zip(stored_bodies(feature, ids, alone, ctx)) {
        match found {
            Stored::Proven(nest) => {
                proven = true;
                stated.push(*id);
                nests.push(nest);
            }
            Stored::Settled(nest) => {
                stated.push(*id);
                nests.push(nest);
            }
            Stored::Missing | Stored::Conflicting => ending.push(*id),
        }
    }
    if nests.is_empty() {
        return place(feature, ids, ctx);
    }
    let later = later_changes(feature, &ending, ctx);
    if let Some(twice) = later.iter().find(|row| !reapplies_to(row, ctx)) {
        return Err(only_as_the_design_ends(twice));
    }
    // Such a step would rebuild one body and find its result in the other.
    if let Some(both) = later.iter().find(|row| changes(row, feature, &stated, ctx)) {
        return Err(format!(
            "the later feature \"{}\" changes several of its bodies, and only some of them are \
             stored as they were before it; that is not supported yet",
            name(both).unwrap_or("?")
        ));
    }
    let before = BeforeImport::of(ctx);
    let imported = match (nests.as_slice(), stated.as_slice()) {
        ([nest], [body]) => import_history_body(feature, body, nest, !proven, ctx),
        _ => import_history_bodies(feature, &nests, ctx),
    };
    let imported = match imported {
        Err(why) if !proven => return place_instead(feature, ids, &why, ctx),
        imported => imported?,
    };
    if ending.is_empty() {
        return Ok(imported);
    }
    // Two Imports: later steps rebuild on the bodies of the first and leave those of the second.
    let mut rest = match place(feature, &ending, ctx) {
        Ok(rest) => rest,
        Err(why) => {
            before.put_back(ctx);
            return Err(why);
        }
    };
    if let Some(fields) = rest.as_object_mut() {
        let title = name(feature).unwrap_or("Base Feature");
        fields.insert("name".to_owned(), json!(format!("{title} (other bodies)")));
    }
    ctx.extra.push(imported);
    Ok(rest)
}

/// What the history knew of its bodies before an Import. A feature that is refused after one of
/// its Imports leaves none of them behind.
struct BeforeImport {
    named: usize,
    aliases: std::collections::BTreeSet<String>,
    regions: std::collections::BTreeMap<String, String>,
    imported: std::collections::BTreeMap<String, std::rc::Rc<cadmpeg_ir::document::Topology>>,
    builds: bool,
}

impl BeforeImport {
    fn of(ctx: &Context) -> Self {
        Self {
            named: ctx.named_bodies.len(),
            aliases: ctx.body_aliases.clone(),
            regions: ctx.imported_regions.clone(),
            imported: ctx.imported.clone(),
            builds: ctx.builds,
        }
    }

    fn put_back(self, ctx: &mut Context) {
        ctx.named_bodies.truncate(self.named);
        ctx.body_aliases = self.aliases;
        ctx.imported_regions = self.regions;
        ctx.imported = self.imported;
        ctx.builds = self.builds;
    }
}

/// Maps a base feature as [`map_step`] does, taking every body it lists for its own.
#[cfg(test)]
fn map(feature: &Value, definition: &Value, ctx: &mut Context) -> Result<Value, String> {
    match resolved(definition) {
        Some(ids) => map_bodies(feature, &ids, ids.len() == 1, ctx),
        None => map_unresolved(feature, definition, ctx),
    }
}

/// The name of the body `id` when a step before the base feature `feature` made it.
fn made_earlier(feature: &Value, id: &str, ctx: &Context) -> Option<String> {
    if let Some(earlier) = earlier_holder(feature, id, ctx) {
        let known = ctx.named_bodies.iter().find(|(known, _)| known == id);
        return Some(known.map_or_else(
            || name(earlier).unwrap_or("?").to_owned(),
            |(_, name)| name.clone(),
        ));
    }
    // Where the source puts a body in states from before it was made, an earlier step can list
    // it as its result by mistake.
    let early = feature
        .get("id")
        .and_then(Value::as_str)
        .zip(ctx.states())
        .is_some_and(|(step, states)| states.may_hold_early(step, id));
    if early || ctx.removed_bodies.contains(id) {
        return None;
    }
    let (_, name) = ctx.named_bodies.iter().find(|(known, _)| known == id)?;
    Some(name.clone())
}

/// The active base feature before `feature` that lists the body `id` too.
fn earlier_holder<'a>(feature: &Value, id: &str, ctx: &Context<'a>) -> Option<&'a Value> {
    let at = feature.get("ordinal").and_then(Value::as_u64)?;
    ctx.arena("features").iter().find(|row| {
        super::operation_kind(row) == Some("base_feature")
            && row.get("suppressed").and_then(Value::as_bool) != Some(true)
            && row
                .get("ordinal")
                .and_then(Value::as_u64)
                .is_some_and(|other| other < at)
            && resolved(super::operation(row)).is_some_and(|held| held.contains(&id))
    })
}

/// [`place`], after the state a later step's input or the base feature's end stores could not
/// be imported because of `why`.
fn place_instead(
    feature: &Value,
    ids: &[&str],
    why: &str,
    ctx: &mut Context,
) -> Result<Value, String> {
    // The step that moved their faces would move those of the final bodies again.
    if any_stood_elsewhere(feature, ids, ctx) {
        return Err(moved_since(why));
    }
    place(feature, ids, ctx)
        .map_err(|reason| format!("{reason}; the state stored nearest to it cannot be used: {why}"))
}

/// The refusal of bodies whose faces a later step moved, when the state from before it is of no
/// use because of `why`.
fn moved_since(why: &str) -> String {
    format!(
        "a later step moved faces of its bodies, and the state stored before that step cannot \
         be used: {why}"
    )
}

/// The loss code of a paste whose copies are inserted as the source stores them.
pub(super) const PASTE_STORED: &str = "history/pasted-body-stored";

/// What the report says of a paste that holds its copies as the source stores them, and why.
pub(super) fn unsourced_note(why: &str) -> String {
    format!("its pasted bodies are inserted as the file stores them, not as a copy of their source body, so they do not follow changes to it: {why}")
}

/// Maps a paste that inserts copies of bodies (`definition` is its operation): its outputs,
/// the copies, are stored bodies like a base feature's.
pub(super) fn insert(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
) -> Result<Value, String> {
    let found = definition.pointer("/bodies/kind").and_then(Value::as_str);
    if found != Some("resolved") {
        return Err(super::unsupported_selection("body", found));
    }
    let ids: Vec<&str> = feature
        .get("outputs")
        .and_then(Value::as_array)
        .map(|ids| ids.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if any_stood_elsewhere(feature, &ids, ctx) {
        if let Some(mapped) = import_stated(feature, &ids, ctx) {
            return mapped;
        }
    }
    place(feature, &ids, ctx)
}

/// Imports the bodies `ids` as the stored states show that `feature` left them. `None` when they
/// don't show it for every one.
fn import_stated(
    feature: &Value,
    ids: &[&str],
    ctx: &mut Context,
) -> Option<Result<Value, String>> {
    let mut proven = false;
    let nests = stored_bodies(feature, ids, ids.len() == 1, ctx)
        .into_iter()
        .map(|body| match body {
            Stored::Proven(nest) => {
                proven = true;
                Some(nest)
            }
            Stored::Settled(nest) => Some(nest),
            Stored::Missing | Stored::Conflicting => None,
        })
        .collect::<Option<Vec<_>>>()?;
    match (nests.as_slice(), ids) {
        ([], _) => None,
        ([nest], [body]) => Some(import_history_body(feature, body, nest, !proven, ctx)),
        _ => Some(import_history_bodies(feature, &nests, ctx)),
    }
}

/// Imports the stored bodies `ids` at `feature`'s place in the timeline, unless a later
/// feature changes them in a way that would apply twice.
fn place(feature: &Value, ids: &[&str], ctx: &mut Context) -> Result<Value, String> {
    let mut later = later_changes(feature, ids, ctx);
    // A step can list a body it left as it was, such as a split of another body. The stored
    // states can show that: then the final bodies are the ones this feature made.
    if !later.is_empty() && stands_as_final(feature, ids, ctx) {
        later.clear();
    }
    if let Some(twice) = later.iter().find(|row| !reapplies_to(row, ctx)) {
        return Err(only_as_the_design_ends(twice));
    }
    let mapped = import(feature, ids, ctx)?;
    if !later.is_empty() {
        ctx.final_body = true;
        ctx.reapplied.extend(
            later
                .iter()
                .filter_map(|row| row.get("id").and_then(Value::as_str))
                .map(str::to_owned),
        );
    }
    Ok(mapped)
}

/// The refusal of a body that the later feature `twice` would change a second time.
fn only_as_the_design_ends(twice: &Value) -> String {
    format!(
        "its body is stored only as the design ends, and the later feature \"{}\" \
         changes it; we need a unique stored body from the end of this base feature \
         to replay it, which is not supported yet for this file",
        name(twice).unwrap_or("?")
    )
}

/// Whether the stored states show the bodies `ids` right after `feature` as the design ends.
fn stands_as_final(feature: &Value, ids: &[&str], ctx: &Context) -> bool {
    feature
        .get("id")
        .and_then(Value::as_str)
        .zip(ctx.states())
        .is_some_and(|(id, states)| states.stands_as_final(id, ids))
}

/// The reason an extrude cannot be written when the source keeps its wall thickness outside
/// CADIR: the decoder's loss names this exact feature. Written as a solid it would fill the wall.
pub(super) fn undecoded_wall(feature: &Value, losses: &[dutchman_core::Loss]) -> Option<String> {
    if super::operation_kind(feature) != Some("extrude") {
        return None;
    }
    named_loss(feature, losses, "/feature.extrude-wall-thickness-native").then(|| {
        "its wall thickness is not decoded yet, so this thin extrude is not supported yet"
            .to_owned()
    })
}

/// The reason a fillet cannot be written when the decoder bound one of its edges by ranking
/// several possible edges of the body before it: its loss names this exact feature. The edge it
/// ranked first can be a mirror image of the rounded one, which rounds to the same volume, area
/// and bounds, so the final comparison cannot always tell them apart.
pub(super) fn ambiguous_fillet_edge(
    feature: &Value,
    losses: &[dutchman_core::Loss],
) -> Option<String> {
    if super::operation_kind(feature) != Some("fillet") {
        return None;
    }
    named_loss(feature, losses, "/history.fillet-edge-ambiguous")
        .then(|| FILLET_EDGE_AMBIGUOUS.to_owned())
}

/// The refusal [`ambiguous_fillet_edge`] gives.
pub(super) const FILLET_EDGE_AMBIGUOUS: &str = "its edges include one the decoder picked as the likeliest of several possible edges, so it may not be the rounded one; choosing among them is not supported yet";

/// Losses that say the decoder assumed a face pick. They name an operand, not a feature.
///
/// The decoder's loss names are not public, so no test can compare these lists with them.
/// `history.face-slot-identity-assumed` is left out: it is about extent and start picks,
/// which are matched by their geometry and are not read here.
/// `feature.replace-face-identity-assumed` is about a trailing word, not about which faces.
/// `feature.extrude-target-candidate-assumed` is about the end of an extrude only.
const ASSUMED_FACE_PICKS: [&str; 8] = [
    "/feature.face-recipe-prior-feature-assumed",
    "/feature.face-recipe-design-reference-stale-assumed",
    "/feature.surface-delete-face-first-operand-assumed",
    "/feature.extrude-face-recipe-every-name-assumed",
    "/feature.extrude-profile-face-order-assumed",
    "/feature.face-recipe-feature-side-assumed",
    "/feature.extrude-profile-face-side-assumed",
    OWN_NAME_ASSUMED,
];

/// The decoder took a face because the pick's recipe names it (cadmpeg #4604). The faces of a
/// Delete Face and the limits of an extrude share this code.
pub(super) const OWN_NAME_ASSUMED: &str = "/feature.face-recipe-own-name-assumed";

/// How the text of [`OWN_NAME_ASSUMED`] starts for the end of a one-sided extrude, which is an
/// extent pick. Any other text counts as a face pick.
const EXTRUDE_END: &str = "Extrude termination ";

/// What the text of [`OWN_NAME_ASSUMED`] says of an extrude that ends at a face of another
/// component. That one names its extrude.
pub(super) const EXTENT_SIDE: &str = ": a side of the extent ends at face ";

/// Whether `loss` is about a face that an extrude ends at, which the decoder took by its name.
fn own_name_of_an_end(loss: &dutchman_core::Loss) -> bool {
    loss.code
        .as_deref()
        .is_some_and(|code| code.ends_with(OWN_NAME_ASSUMED))
        && loss.detail.starts_with(EXTRUDE_END)
}

/// Losses that say the decoder took the faces a rule came to from the shape after the step.
const INFERRED_RULE_FACES: [&str; 2] = [
    "/feature.extrude-profile-cap-faces-inferred",
    "/feature.extrude-profile-deleted-faces-inferred",
];

/// Why a step bound by the source's name for a pick is refused when the decoder assumed such a
/// pick. No check is sure to compare the step with the source, so it cannot be kept on trust;
/// only the shapes stored around the step can settle it ([`super::face_profile::settled`]).
pub(super) fn assumed_pick(
    feature: &Value,
    design: &Value,
    losses: &[dutchman_core::Loss],
) -> Option<String> {
    let id = feature.get("id").and_then(Value::as_str)?;
    let operation = design
        .get("features")?
        .as_array()?
        .iter()
        .find(|row| row.get("id").and_then(Value::as_str) == Some(id))?
        .pointer("/definition/operation")?;
    let step = operation.get("kind").and_then(Value::as_str);
    // A body loss names its feature.
    let body = step == Some("pattern")
        && named_operands(operation, "body")
        && [
            "/feature.body-tail-slot-assumed",
            "/feature.body-design-link-assumed",
        ]
        .iter()
        .any(|suffix| named_loss(feature, losses, suffix));
    // A face loss names no feature. One that says which face it is about covers the steps that
    // pick that face, and any other covers the design.
    let elsewhere = picks_of_other_steps(operation, design, losses);
    let lost = |suffix: &str| {
        losses.iter().any(|loss| {
            loss.code
                .as_deref()
                .is_some_and(|code| code.ends_with(suffix))
                && !own_name_of_an_end(loss)
                && !(suffix == OWN_NAME_ASSUMED && loss.detail.contains(EXTENT_SIDE))
                && !assumed_face(loss).is_some_and(|face| elsewhere.contains(face))
        })
    };
    // The replaced and replacement faces can be exchanged. A split's face operand can be
    // framed wrongly; its loss names the source's record of the split, not the feature.
    let face = named_operands(operation, "face")
        && (ASSUMED_FACE_PICKS.iter().any(|suffix| lost(suffix))
            || (step == Some("replace_faces")
                && named_loss(feature, losses, "/feature.replace-face-frame-assumed"))
            || (step == Some("delete_faces")
                && lost("/feature.delete-face-transition-faces-assumed"))
            || (step == Some("move_faces") && lost("/feature.offset-faces-candidates-assumed"))
            || (step == Some("split") && lost("/feature.split-face-indexed-operand-assumed")));
    let ruled = rule_faces(operation)
        && ASSUMED_FACE_PICKS
            .iter()
            .chain(&INFERRED_RULE_FACES)
            .any(|suffix| lost(suffix));
    (body || face || ruled).then(|| {
        "the decoder assumed which face or body it picks, which is not supported yet".to_owned()
    })
}

/// The number of the face that `loss` says the decoder took for one pick, as in
/// `Face operand <id> selects preceding face 12 by ...`.
fn assumed_face(loss: &dutchman_core::Loss) -> Option<&str> {
    let (_, rest) = loss
        .detail
        .strip_prefix("Face operand ")?
        .split_once(" selects preceding face ")?;
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest.get(..end).filter(|number| !number.is_empty())
}

/// The faces of `losses` that only steps other than `operation` pick. A face that no step picks
/// by the source's name is left out: then the loss may be about any of them. So is every face
/// when `operation` has such a pick that leads to nothing, as a loss may be about that one.
fn picks_of_other_steps<'l>(
    operation: &Value,
    design: &Value,
    losses: &'l [dutchman_core::Loss],
) -> BTreeSet<&'l str> {
    let mut faces: BTreeSet<&str> = losses.iter().filter_map(assumed_face).collect();
    if faces.is_empty()
        || !(named_operands(operation, "face") || rule_faces(operation))
        || unread_pick(operation)
    {
        return BTreeSet::new();
    }
    let mut own = BTreeSet::new();
    face_numbers(operation, false, &mut own);
    faces.retain(|face| !own.contains(face));
    if faces.is_empty() {
        return faces;
    }
    let mut named = BTreeSet::new();
    for row in (design.get("features").and_then(Value::as_array))
        .into_iter()
        .flatten()
    {
        if let Some(other) = row.pointer("/definition/operation") {
            face_numbers(other, true, &mut named);
        }
    }
    faces.retain(|face| named.contains(face));
    faces
}

/// Whether `value` holds a pick by the source's own name that says nothing it resolves to.
fn unread_pick(value: &Value) -> bool {
    match value {
        Value::Object(fields) => {
            let named = value.pointer("/target/kind").and_then(Value::as_str) == Some("native")
                && fields.contains_key("native");
            let resolved = fields.get("resolved").and_then(Value::as_array);
            (named && resolved.is_none_or(Vec::is_empty)) || fields.values().any(unread_pick)
        }
        Value::Array(rows) => rows.iter().any(unread_pick),
        _ => false,
    }
}

/// Adds the numbers that end the identities of the faces picked in `value`, or, with `named`,
/// only of those bound beside the source's own name.
fn face_numbers<'v>(value: &'v Value, named: bool, out: &mut BTreeSet<&'v str>) {
    match value {
        Value::Object(fields) => {
            let by_name = value.pointer("/target/kind").and_then(Value::as_str) == Some("native")
                && fields.contains_key("native");
            if by_name || !named {
                let resolved = fields.get("resolved").and_then(Value::as_array);
                out.extend(
                    (resolved.into_iter().flatten())
                        .filter(|entry| entry.get("kind").and_then(Value::as_str) == Some("face"))
                        .filter_map(|entry| entry.get("value")?.as_str()?.rsplit_once('#'))
                        .map(|(_, number)| number),
                );
            }
            for field in fields.values() {
                face_numbers(field, named, out);
            }
        }
        Value::Array(rows) => {
            for row in rows {
                face_numbers(row, named, out);
            }
        }
        _ => {}
    }
}

/// Whether the profile of `operation` is the faces a rule came to, which have no name of their own.
fn rule_faces(operation: &Value) -> bool {
    let picks = operation.pointer("/value/profile/picks");
    picks.and_then(|picks| picks.get("kind")?.as_str()) == Some("rule")
        && picks
            .and_then(|picks| picks.pointer("/value/resolved")?.as_array())
            .into_iter()
            .flatten()
            .any(|pick| pick.pointer("/resolved/0/kind").and_then(Value::as_str) == Some("face"))
}

/// Whether an operand that binds by the source's name holds such a pick of `entity`: a
/// profile, a section, the faces of a face edit, the parts of a split, or pattern seeds.
/// Other operands, such as the targets of a Boolean, were bound by identity before. Extent
/// limits and origins are matched by their geometry.
fn named_operands(operation: &Value, entity: &str) -> bool {
    const OPERANDS: [&str; 6] = [
        "profile",
        "section",
        "sections",
        "faces",
        "replacement",
        "seeds",
    ];
    let split = operation.get("kind").and_then(Value::as_str) == Some("split");
    match operation {
        Value::Object(fields) => fields.iter().any(|(key, field)| {
            if OPERANDS.contains(&key.as_str()) || (split && key == "value") {
                named_picks(field, entity)
            } else {
                !matches!(key.as_str(), "span" | "origin") && named_operands(field, entity)
            }
        }),
        Value::Array(rows) => rows.iter().any(|row| named_operands(row, entity)),
        _ => false,
    }
}

/// Whether `value` holds a pick of `entity` that is bound beside the source's own name for it.
pub(super) fn named_picks(value: &Value, entity: &str) -> bool {
    match value {
        Value::Object(fields) => {
            let named = value.pointer("/target/kind").and_then(Value::as_str) == Some("native")
                && fields.contains_key("native")
                && value.pointer("/resolved/0/kind").and_then(Value::as_str) == Some(entity);
            named || fields.values().any(|field| named_picks(field, entity))
        }
        Value::Array(rows) => rows.iter().any(|row| named_picks(row, entity)),
        _ => false,
    }
}

/// Whether a decoder loss whose code ends with `suffix` names this exact feature, as its
/// subject or as a word of its detail.
fn named_loss(feature: &Value, losses: &[dutchman_core::Loss], suffix: &str) -> bool {
    let Some(id) = feature.get("id").and_then(Value::as_str) else {
        return false;
    };
    losses.iter().any(|loss| {
        loss.code
            .as_deref()
            .is_some_and(|code| code.ends_with(suffix))
            && (loss.subject == id
                || loss
                    .detail
                    .split_whitespace()
                    .any(|word| word.trim_end_matches(|c: char| c.is_ascii_punctuation()) == id))
    })
}

/// Whether CADIR or a loss attributed to this feature proves a required input absent.
/// Native selections and unresolved carriers alone do not prove an external design.
pub(super) fn missing_input(
    feature: &Value,
    ctx: &Context,
    losses: &[dutchman_core::Loss],
) -> bool {
    let definition = super::operation(feature);
    let references: Vec<&Value> = match super::operation_kind(feature) {
        Some("extrude" | "revolve") => definition.get("profile").into_iter().collect(),
        Some("sweep") => [definition.get("profile"), definition.get("path")]
            .into_iter()
            .flatten()
            .collect(),
        Some("loft") => definition
            .get("sections")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|section| section.get("kind").and_then(Value::as_str) == Some("profile"))
            .filter_map(|section| section.get("value"))
            .collect(),
        _ => return false,
    };
    references
        .into_iter()
        .any(|reference| absent_reference(reference, ctx))
        || (super::operation_kind(feature) == Some("extrude")
            && losses.iter().any(|loss| {
                loss.code
                    .as_deref()
                    .is_some_and(|code| code.ends_with("/feature.extrude-profile-sketch-absent"))
                    && (loss.subject == describe(feature)
                        || loss.detail.contains(&format!("{}:", describe(feature)))
                        // Some decode losses identify no feature by name. With only
                        // one extrude in this model there is no other possible owner.
                        // Count suppressed rows too: their losses remain in the report.
                        // cadmpeg names an extrude whose sketch is in another design only
                        // by its scope record; that must resolve to exactly this feature.
                        || scope_record(&loss.detail).is_some_and(|record| {
                            owns_scope_record(feature, record, ctx)
                        })
                        || (!loss.detail.contains("feature \"")
                            && !loss.subject.starts_with("feature \"")
                            && ctx.arena("features").iter().filter(|row| {
                                super::operation_kind(row) == Some("extrude")
                            }).count() == 1))
            }))
}

/// The scope record number an "Extrude scope record N" loss detail names.
fn scope_record(detail: &str) -> Option<u64> {
    let rest = detail.split("Extrude scope record ").nth(1)?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// The Extrude scope record number a feature is built from. cadmpeg ends a feature's id with
/// `:<scope kind><ordinal>:<scope record>`, e.g. `...BulkStream.dat7:Extrude2:950`.
fn feature_scope_record(row: &Value) -> Option<u64> {
    let mut parts = row.get("id")?.as_str()?.rsplit(':');
    let record = parts.next()?.parse().ok()?;
    parts.next()?.starts_with("Extrude").then_some(record)
}

/// Whether `feature` is the one and only feature of the model built from scope record
/// `record`. A record several features share (two designs) belongs to none of them.
fn owns_scope_record(feature: &Value, record: u64, ctx: &Context) -> bool {
    if feature_scope_record(feature) != Some(record) {
        return false;
    }
    ctx.arena("features")
        .iter()
        .filter(|row| feature_scope_record(row) == Some(record))
        .count()
        == 1
}

fn absent_reference(reference: &Value, ctx: &Context) -> bool {
    let reference = super::profile::planar(reference);
    let kind = reference.get("kind").and_then(Value::as_str);
    let value = reference.get("value").unwrap_or(&Value::Null);
    if kind == Some("unresolved") {
        return value.as_str().is_some_and(|value| {
            value
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|word| matches!(word, "absent" | "external"))
        });
    }
    let spatial = kind.is_some_and(|kind| kind.starts_with("spatial_sketch_"));
    let sketch = if kind == Some("sketch") {
        value.as_str()
    } else if kind.is_some_and(|kind| kind.starts_with("sketch_") || spatial) {
        value.get("sketch").and_then(Value::as_str)
    } else {
        None
    };
    if let Some(id) = sketch {
        if ctx
            .row(
                if spatial {
                    "spatial_sketches"
                } else {
                    "sketches"
                },
                id,
            )
            .is_none()
        {
            return true;
        }
        let arena = if spatial {
            "spatial_sketch_entities"
        } else {
            "sketch_entities"
        };
        return ["entities", "curves"].into_iter().any(|field| {
            value
                .get(field)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .any(|id| ctx.row(arena, id).is_none())
        });
    }
    false
}

/// Keeps a failed recipe only when the source supplies its exact result.
/// Never replace a join/cut, or a final body that later active features change.
pub(super) fn fallback(feature: &Value, ctx: &mut Context) -> Result<Value, String> {
    if !matches!(
        super::operation_kind(feature),
        Some("extrude" | "revolve" | "sweep" | "loft")
    ) || super::operation(feature).get("op").and_then(Value::as_str) != Some("new_body")
    {
        return Err("it does not create a new body".to_owned());
    }
    let ids: Vec<&str> = feature
        .get("outputs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let [body] = ids.as_slice() else {
        return Err("its single output body is not resolved".to_owned());
    };
    // Replacing a previously named body would discard the history that made it.
    if ctx.named_bodies.iter().any(|(id, _)| id.as_str() == *body) {
        return Err("its output already has body history".to_owned());
    }
    let later = later_changes(feature, &ids, ctx);
    let later_reason = later.iter().find(|row| !reapplies_to(row, ctx)).or(later.first()).map(|change| {
        format!(
            "the body it makes is changed by the later feature \"{}\", and the source stores that body only as the design ends, so neither a stored result nor a profile read from its faces can be proven",
            name(change).unwrap_or("?")
        )
    });
    if let Some((nest, whole)) = history_body(feature, &ids, ctx) {
        return import_history_body(feature, body, &nest, whole, ctx).map_err(|reason| {
            later_reason
                .as_ref()
                .map_or_else(|| reason.clone(), |later| format!("{reason}; {later}"))
        });
    }
    // Ambiguous history bodies cannot establish which result belongs here.
    if feature.get("id").and_then(Value::as_str).is_some_and(|id| {
        ctx.states()
            .is_some_and(|states| states.omits_bodies(id) || !states.made_by(id).is_empty())
    }) || feature.get("ordinal").and_then(Value::as_u64).is_none()
    {
        return Err("its unchanged result body is not available".to_owned());
    }
    // The source stores the body only as the design ends, so a later feature that changes it
    // leaves no state of its own to import, and no face of it to read a profile from.
    if let Some(reason) = later_reason {
        return Err(reason);
    }
    import(feature, &ids, ctx)
}

/// What the source's stored states say about one body of a base feature.
enum Stored {
    /// The states around the feature, or its own result, show the body it made.
    Proven(StoredBody),
    /// The nearest state stored before any step that may change the body holds it.
    Settled(StoredBody),
    /// No state shows this body as the base feature made it.
    Missing,
    /// Several states could be it.
    Conflicting,
}

/// The body a feature of one body made, as it stood when the feature ended, and whether only a
/// [`Stored::Settled`] state shows it. None for a feature of several bodies, or when the source
/// keeps none or more than one.
fn history_body(feature: &Value, ids: &[&str], ctx: &Context) -> Option<(StoredBody, bool)> {
    if ids.len() != 1 {
        return None;
    }
    match stored_bodies(feature, ids, true, ctx).pop() {
        Some(Stored::Proven(nest)) => Some((nest, false)),
        Some(Stored::Settled(nest)) => Some((nest, true)),
        _ => None,
    }
}

/// Each body of `ids` as it stood when the base feature ended: the stored state after the
/// feature, or the nearest one before a later feature may change the body. `alone` when the
/// feature lists one body only.
fn stored_bodies(feature: &Value, ids: &[&str], alone: bool, ctx: &Context) -> Vec<Stored> {
    let id = feature.get("id").and_then(Value::as_str);
    let Some((id, states)) = id.zip(ctx.states()) else {
        return ids.iter().map(|_| Stored::Missing).collect();
    };
    // Producer evidence, including ambiguity, takes precedence over any other state.
    let mut made = states.made_by(id);
    made.retain(|nest| states.is_evidence(nest));
    // Bodies no state or later step sets apart from the final ones are the final ones.
    if made.is_empty()
        && later_changes(feature, ids, ctx).is_empty()
        && !any_stood_elsewhere(feature, ids, ctx)
    {
        return ids.iter().map(|_| Stored::Missing).collect();
    }
    let mut tool = states.made_by_tool(id);
    tool.retain(|nest| states.is_evidence(nest));
    ids.iter()
        .map(|body| {
            // A state that belongs to another final body is no evidence for this one. Among
            // several bodies, neither is a state of no final body under another id: it could
            // be any of theirs.
            let own = |nests: &[StoredBody]| {
                let mut own = nests.iter().filter(|nest| {
                    if alone {
                        nest.state_of.as_deref().is_none_or(|of| of == *body)
                    } else {
                        nest.id == *body
                    }
                });
                match (own.next(), own.next()) {
                    (Some(nest), None) => Stored::Proven(nest.clone()),
                    (None, _) => Stored::Missing,
                    _ => Stored::Conflicting,
                }
            };
            match own(&tool) {
                Stored::Proven(nest) => return Stored::Proven(nest),
                Stored::Missing | Stored::Conflicting | Stored::Settled(_) => {}
            }
            // The feature's own bodies leave out one whose faces are those of the final body,
            // though a later step may have moved it, so the states are asked for it by its id.
            match own(&made) {
                Stored::Missing => settled(feature, id, body, ctx),
                known => known,
            }
        })
        .collect()
}

/// Whether the state right after `feature` holds one of the bodies `ids` with its final faces, but
/// at another place, or some of them on another surface: a later step moved them, also when none
/// lists the body as its result.
fn any_stood_elsewhere(feature: &Value, ids: &[&str], ctx: &Context) -> bool {
    let step = feature.get("id").and_then(Value::as_str);
    step.zip(ctx.states()).is_some_and(|(step, states)| {
        ids.iter().any(|id| {
            states
                .stood_elsewhere(step, &[*id])
                .is_some_and(|held| held.iter().all(|body| states.is_evidence(body)))
        })
    })
}

/// [`any_stood_elsewhere`] for the body `id`, also when that state is no evidence of its shape.
fn shown_elsewhere(feature: &Value, id: &str, ctx: &Context) -> bool {
    let step = feature.get("id").and_then(Value::as_str);
    step.zip(ctx.states())
        .is_some_and(|(step, states)| states.stood_elsewhere(step, &[id]).is_some())
}

/// `body` in the nearest state stored between the base feature `id` and the first later step
/// that may change that body.
fn settled(feature: &Value, id: &str, body: &str, ctx: &Context) -> Stored {
    let base_at = feature.get("ordinal").and_then(Value::as_u64);
    let Some((base_at, states)) = base_at.zip(ctx.states()) else {
        return Stored::Missing;
    };
    let mut later = Vec::new();
    let mut unplaced = false;
    for row in ctx.arena("features") {
        if row.get("suppressed").and_then(Value::as_bool) == Some(true)
            || row.get("id").and_then(Value::as_str) == Some(id)
        {
            continue;
        }
        match row.get("ordinal").and_then(Value::as_u64) {
            Some(at) if at > base_at => later.push((at, row)),
            Some(_) => {}
            None => unplaced |= !leaves(row, &[body], ctx),
        }
    }
    // A step at an unknown place may stand anywhere, so only the base feature's own end counts.
    if unplaced {
        later.clear();
    }
    later.sort_by_key(|(at, _)| *at);
    let mut leaving = Vec::new();
    let mut changer = None;
    for (_, row) in later {
        let step = row.get("id").and_then(Value::as_str);
        if !leaves(row, &[body], ctx) {
            changer = step;
            break;
        }
        leaving.extend(step);
    }
    match states.settled_body(id, &leaving, changer, body) {
        SettledBody::Held(nest) => Stored::Settled(nest),
        SettledBody::Conflicting => Stored::Conflicting,
        SettledBody::Missing => Stored::Missing,
    }
}

/// Whether what the step `row` is proves that it leaves the bodies `ids` as they are, whatever
/// it lists as its outputs.
fn leaves(row: &Value, ids: &[&str], ctx: &Context) -> bool {
    if reads_only(row, ids) || matches!(ctx.growth_of(row), super::Growth::Inert) {
        return true;
    }
    match super::operation_kind(row) {
        // They place components, and a stored body stands in its component's own space.
        Some("assembly_joint" | "insert_component") => true,
        // Another base feature only adds the bodies it holds.
        Some("base_feature") => {
            let bodies = super::operation(row).get("bodies").unwrap_or(&Value::Null);
            bodies.get("kind").and_then(Value::as_str) == Some("resolved")
                && bodies
                    .pointer("/value/bodies")
                    .and_then(Value::as_array)
                    .is_some_and(|held| {
                        held.iter()
                            .all(|held| held.as_str().is_some_and(|held| !ids.contains(&held)))
                    })
        }
        _ => false,
    }
}

/// The one body of `nests`; none when there are several.
fn unique(nests: impl IntoIterator<Item = StoredBody>) -> Option<StoredBody> {
    let mut nests = nests.into_iter();
    match (nests.next(), nests.next()) {
        (Some(nest), None) => Some(nest),
        _ => None,
    }
}

fn produced(feature: &Value, ctx: &Context) -> Option<StoredBody> {
    let id = feature.get("id").and_then(Value::as_str)?;
    let states = ctx.states()?;
    // A later feature's sampled input can state the body as it stood too. The producer's own
    // captured result is the one complete body the source keeps for it.
    let evidence = |nests: Vec<StoredBody>| unique(nests).filter(|nest| states.is_evidence(nest));
    evidence(states.made_by_tool(id)).or_else(|| evidence(states.made_by(id)))
}

/// The body a part copy starts from in its linked file, by the copy's id, or why it is not
/// used. `None` for a feature that copies no body from another file.
fn linked<'a>(
    feature: &Value,
    ctx: &Context<'a>,
) -> Option<Result<(&'a str, &'a LinkedBody), String>> {
    let (copies, using) = ctx.linked?;
    let (id, copy) = copies.get_key_value(feature.get("id").and_then(Value::as_str)?)?;
    Some(match (copy, using) {
        (LinkedCopy::Unavailable(why), _) => Err(why.clone()),
        (LinkedCopy::Found(body), Linked::Trial) => Ok((id.as_str(), body)),
        (LinkedCopy::Found(_), Linked::Refused(why)) => Err(why.to_owned()),
        (LinkedCopy::Found(_), Linked::Planned) => Err(
            "its body is in a linked file; it is used only once SolidCraft confirms that the rebuilt part matches the stored one"
                .to_owned(),
        ),
    })
}

/// Imports the body of a linked file as the body part copy `id` starts from. A mirrored copy
/// is the imported body, its mirror about the stated plane, and the removal of the first.
fn import_linked(
    feature: &Value,
    id: &str,
    linked: &LinkedBody,
    ctx: &mut Context,
) -> Result<Value, String> {
    require_history_version(ctx)?;
    let number = ctx.id();
    let name = name(feature)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("Part Copy{number}"));
    let unusable = |why: String| format!("the body in its linked file cannot be used: {why}");
    let part = linked.placed(name.clone()).map_err(unusable)?;
    let text =
        step::restate(&part, &mut Report::default()).map_err(|err| unusable(err.to_string()))?;
    if super::faces::shape_count(&text) != 1 {
        return Err(unusable(
            "it does not restate as exactly one solid".to_owned(),
        ));
    }
    let body = unique_name(None, ctx);
    let import = |body: &str| {
        json!({
            "id": number,
            "name": name,
            "type": "import",
            "suppressed": false,
            "file": format!("{name}.step"),
            "step": "",
            STEP: text,
            "body_names": [body],
        })
    };
    let mapped = if let Some(plane) = &linked.mirror {
        let unmirrored = unique_name(Some(&format!("Linked body {number}")), ctx);
        let [mirror, remove] =
            super::modify::replace_with_mirror(&name, ctx, &unmirrored, &body, plane)?;
        ctx.extra.extend([import(&unmirrored), mirror]);
        remove
    } else {
        import(&body)
    };
    // Body ids of two files can be the same, so this one never passes for a body of the part.
    ctx.named_bodies.push((format!("linked-copy:{id}"), body));
    ctx.builds = true;
    Ok(mapped)
}

/// Imports a base feature's own body, `nest`, in place of the design's final body `body`.
/// Later features then rebuild on it as they did in the source, so none is re-applied, and
/// the replay right after it is compared with the bodies the source stores at that point.
/// The body keeps the name later features select it by. With `whole`, a state that would import
/// open, or without some of its faces or lumps, is refused.
fn import_history_body(
    feature: &Value,
    body: &str,
    nest: &StoredBody,
    whole: bool,
    ctx: &mut Context,
) -> Result<Value, String> {
    let id = ctx.id();
    ctx.builds = true;
    let name = name(feature)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("Base Feature{id}"));
    let model = ctx.source.ok_or("its source geometry is not available")?;
    let part = nested_model(model, nest, &name, ctx)?;
    let part = dutchman_core::with_bodies(&part, &[nest.id.as_str()], name.clone())
        .map_err(|why| format!("base feature \"{name}\": its own body {why}"))?;
    let mut losses = Report::default();
    let text = step::restate(&part, &mut losses)
        .map_err(|err| format!("base feature \"{name}\": {err}"))?;
    // STEP writes one shape per lump.
    let lumps = part
        .ir
        .geometry
        .regions
        .iter()
        .filter(|region| region.body.as_str() == nest.id && region.stated_shells().next().is_some())
        .count();
    if whole
        && (step::opened_or_left_out(&text, &losses)
            || lumps == 0
            || super::faces::shape_count(&text) != lumps)
    {
        return Err("its stored body does not write as one whole body".to_owned());
    }
    let mut names = super::faces::import_names(ctx, &[body], Some(&text));
    if names.is_empty() && lumps == 1 && super::faces::shape_count(&text) == 1 {
        names.extend(used_up_name(feature, body, nest, ctx));
    }
    hold(ctx, &names, &part);
    if let [name] = names.as_slice() {
        // The nest's id is a second id for the body `import_names` just named, unless the
        // stored state names the body by the id the final model does.
        if nest.id != body {
            let alias = nest.id.clone();
            ctx.body_aliases.insert(alias.clone());
            ctx.named_bodies.push((alias, name.clone()));
        }
    }
    let mut mapped = json!({
        "id": id,
        "name": name,
        "type": "import",
        "suppressed": false,
        "file": format!("{name}.step"),
        "step": "",
        STEP: text,
    });
    if let (false, Some(fields)) = (names.is_empty(), mapped.as_object_mut()) {
        fields.insert("body_names".to_owned(), json!(names));
    }
    Ok(mapped)
}

/// Names the body `body`, stored as `nest`, which the finished design no longer holds, so that
/// nothing there names it, when a later step can only be written with its name. `None` for any
/// other body, and for one of another program than Fusion: SolidCraft calls it something either way.
fn used_up_name(
    feature: &Value,
    body: &str,
    nest: &StoredBody,
    ctx: &mut Context,
) -> Option<String> {
    let ids = BTreeSet::from([body, nest.id.as_str()]);
    if !super::of_fusion(feature)
        || ctx.row("bodies", body).is_some()
        || !named_later(feature, &ids, ctx)
    {
        return None;
    }
    let mut names = Names::of(ctx);
    let name = loop {
        let name = names.claim(base_name(nest.name.as_deref()));
        if !ctx.body_name_taken(&name) && !super::made_together::source_name(&name, ctx) {
            break name;
        }
    };
    ctx.named_bodies.push((body.to_owned(), name.clone()));
    Some(name)
}

/// Whether a step after `feature` that is not suppressed names one of `ids` as a body it works on
/// or as one of the only bodies its Boolean changes. SolidCraft finds these by their names alone.
fn named_later(feature: &Value, ids: &BTreeSet<&str>, ctx: &Context) -> bool {
    let ordinal = |row: &Value| row.get("ordinal").and_then(Value::as_u64);
    let own = ordinal(feature);
    super::made_together::picked_later(feature, ids, ctx)
        && ctx.arena("features").iter().any(|row| {
            let live = row.get("suppressed").and_then(Value::as_bool) != Some(true);
            let definition = super::operation(row);
            let named = match super::operation_kind(row) {
                Some("combine" | "delete_body" | "move_body" | "split_body") => Some(definition),
                // A Boolean of every body is written without names.
                _ if definition.get("every_input_body").and_then(Value::as_bool) == Some(true) => {
                    None
                }
                _ => definition.get("targets"),
            };
            live && ordinal(row) > own
                && named.is_some_and(|named| super::made_together::mentions(named, ids))
        })
}

/// Keeps the records the bodies `names` are written from, so that a later pick on one of them
/// can be checked against what the design will hold.
fn hold(ctx: &mut Context, names: &[String], part: &Model) {
    let records = std::rc::Rc::new(part.ir.geometry.clone());
    for name in names {
        ctx.imported
            .insert(name.clone(), std::rc::Rc::clone(&records));
    }
}

/// Merge each arena by record identity. Anonymous rows have no identity to share:
/// retain each occurrence rather than treating absent ids as equal.
fn merge_records(
    target: &mut serde_json::Map<String, Value>,
    indexes: &mut HashMap<String, HashMap<String, usize>>,
    records: Value,
) -> Result<(), String> {
    let arenas = records
        .as_object()
        .ok_or("its stored topology is not available")?;
    for (arena, rows) in arenas {
        let rows = rows
            .as_array()
            .ok_or("its stored topology cannot be combined")?;
        let output = target
            .entry(arena.clone())
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or("its stored topology cannot be combined")?;
        let index = indexes.entry(arena.clone()).or_default();
        for row in rows {
            if let Some(id) = row.get("id").and_then(Value::as_str) {
                if let Some(position) = index.get(id) {
                    if output.get(*position) != Some(row) {
                        return Err(format!("its stored bodies have different {arena} rows with one id; combining them is not supported yet"));
                    }
                    continue;
                }
                index.insert(id.to_owned(), output.len());
            }
            output.push(row.clone());
        }
    }
    Ok(())
}

/// Import all proven outputs together, naming them in the actual STEP region order. Each
/// nest's id is the id of the body it is a state of.
fn import_history_bodies(
    feature: &Value,
    nests: &[StoredBody],
    ctx: &mut Context,
) -> Result<Value, String> {
    let distinct: HashSet<&str> = nests.iter().map(|nest| nest.id.as_str()).collect();
    if distinct.len() != nests.len() {
        return Err(format!("its {} bodies do not have distinct stored states; a partial import is not supported yet", nests.len()));
    }
    let source = ctx.source.ok_or("its source geometry is not available")?;
    // The bodies of one stored state are cut from it together, so it is read once.
    let mut checkpoints: Vec<Vec<&StoredBody>> = Vec::new();
    let mut checkpoint_of = HashMap::new();
    for nest in nests {
        let at = *checkpoint_of
            .entry(nest.evaluation.as_str())
            .or_insert_with(|| {
                checkpoints.push(Vec::new());
                checkpoints.len() - 1
            });
        if let Some(held) = checkpoints.get_mut(at) {
            held.push(nest);
        }
    }
    let mut records = serde_json::Map::new();
    let mut indexes = HashMap::new();
    for held in &checkpoints {
        let Some(first) = held.first() else {
            continue;
        };
        let part = nested_model(source, first, "Base Feature", ctx)?;
        let held: Vec<&str> = held.iter().map(|nest| nest.id.as_str()).collect();
        let part = dutchman_core::with_bodies(&part, &held, "Base Feature".to_owned())
            .map_err(|why| why.to_string())?;
        merge_records(
            &mut records,
            &mut indexes,
            serde_json::to_value(&part.ir.geometry).map_err(|why| why.to_string())?,
        )
        .map_err(|why| format!("its {} bodies cannot be combined: {why}", nests.len()))?;
    }
    let mut part = source.clone();
    part.ir.geometry =
        serde_json::from_value(Value::Object(records)).map_err(|why| why.to_string())?;
    let ids: Vec<&str> = nests.iter().map(|nest| nest.id.as_str()).collect();
    let (text, order) = whole_shapes(&mut part, &ids)?;
    let mut taken = Names::of(ctx);
    let mut names = Vec::new();
    for position in order {
        let nest = nests
            .get(position)
            .ok_or("its stored body order is unavailable")?;
        let name = taken.claim(base_name(nest.name.as_deref()));
        ctx.named_bodies.push((nest.id.clone(), name.clone()));
        names.push(name);
    }
    hold(ctx, &names, &part);
    let id = ctx.id();
    ctx.builds = true;
    let name = name(feature)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("Base Feature{id}"));
    Ok(
        json!({"id": id, "name": name, "type": "import", "suppressed": false,
        "file": format!("{name}.step"), "step": "", STEP: text, "body_names": names}),
    )
}

/// The STEP text of `part`, which holds the bodies `ids` and no other, and which of them each of
/// its shapes is. Every body must write whole, as one shape.
fn whole_shapes(part: &mut Model, ids: &[&str]) -> Result<(String, Vec<usize>), String> {
    let positions: HashMap<_, _> = ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();
    // The order they are asked for in, whichever state held each.
    part.ir
        .geometry
        .bodies
        .sort_by_key(|body| positions.get(body.id.as_str()).copied());
    part.ir
        .geometry
        .regions
        .sort_by_key(|region| positions.get(region.body.as_str()).copied());
    let mut losses = Report::default();
    let text = step::restate(part, &mut losses).map_err(|why| why.to_string())?;
    if step::opened_or_left_out(&text, &losses) {
        return Err(format!("its {} stored bodies do not all write as STEP whole: a solid would open as a surface or faces would be left out; importing them is not supported yet", ids.len()));
    }
    // STEP emits solid/sheet regions in arena order. Require one emitted region per
    // stored body so names never silently select a fragment or a different output.
    let mut order = Vec::new();
    for region in &part.ir.geometry.regions {
        let row = serde_json::to_value(region).map_err(|why| why.to_string())?;
        if row
            .get("shells")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        {
            continue;
        }
        let body = row
            .get("body")
            .and_then(Value::as_str)
            .ok_or("its stored region has no body identity")?;
        let position = positions
            .get(body)
            .copied()
            .ok_or("its stored region belongs to an unselected body")?;
        order.push(position);
    }
    if order.len() != ids.len()
        || order.iter().copied().collect::<BTreeSet<_>>().len() != ids.len()
        || super::faces::shape_count(&text) != ids.len()
    {
        return Err(format!("its {} stored bodies cannot each be matched to one imported shape; naming them is not supported yet", ids.len()));
    }
    Ok((text, order))
}

/// A model holding only the records of the stored state that holds `nest`, with `model`'s source
/// and tolerances. The state's references resolve among its own records.
fn nested_model(
    model: &Model,
    nest: &StoredBody,
    name: &str,
    ctx: &Context,
) -> Result<Model, String> {
    let records = ctx
        .states()
        .and_then(|states| states.topology(nest))
        .ok_or("its stored state does not resolve")?;
    Ok(shown_records(model, records, name))
}

/// [`records_model`] of an inner step. A reader marks its shape hidden; imported to be built on,
/// it is shown.
fn shown_records(model: &Model, records: cadmpeg_ir::document::Topology, name: &str) -> Model {
    let mut part = records_model(model, records, name);
    for body in &mut part.ir.geometry.bodies {
        body.visible = None;
    }
    part
}

/// A model holding only `records`, with `model`'s source and tolerances.
pub(crate) fn records_model(
    model: &Model,
    records: cadmpeg_ir::document::Topology,
    name: &str,
) -> Model {
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.source.clone_from(&model.ir.source);
    ir.tolerances.clone_from(&model.ir.tolerances);
    ir.geometry = records;
    Model {
        ir: ir.into(),
        fidelity: None,
        name: name.to_owned(),
        source_file: None,
        assembly: None,
        source_step: None,
        configuration_geometry: Default::default(),
        preview: None,
        linked_copies: Default::default(),
        merge_bodies: false,
        openscad: None,
    }
}

/// The body names taken, and the next suffix to try for each name claimed.
#[derive(Default)]
struct Names {
    taken: HashSet<String>,
    next: HashMap<String, usize>,
}

impl Names {
    fn of(ctx: &Context) -> Self {
        Self {
            taken: ctx
                .named_bodies
                .iter()
                .map(|(_, name)| name.clone())
                .collect(),
            next: HashMap::new(),
        }
    }

    /// `base`, or the first free `base (n)`; it is taken from now on.
    fn claim(&mut self, base: &str) -> String {
        let n = self.next.entry(base.to_owned()).or_insert(1);
        loop {
            let name = if *n == 1 {
                base.to_owned()
            } else {
                format!("{base} ({n})")
            };
            *n += 1;
            if self.taken.insert(name.clone()) {
                return name;
            }
        }
    }
}

/// A history body's own name, or `Body`.
fn base_name(own: Option<&str>) -> &str {
    own.filter(|body| !body.trim().is_empty()).unwrap_or("Body")
}

/// The name a history body is imported under, made unique among the bodies already named.
fn unique_name(own: Option<&str>, ctx: &Context) -> String {
    Names::of(ctx).claim(base_name(own))
}

/// [`unique_name`], also apart from the bodies known only by the step that made them.
fn free_name(own: Option<&str>, ctx: &Context) -> String {
    let mut names = Names::of(ctx);
    loop {
        let name = names.claim(base_name(own));
        if !ctx.body_name_taken(&name) {
            return name;
        }
    }
}

fn import_produced(feature: &Value, nest: &StoredBody, ctx: &mut Context) -> Result<Value, String> {
    let id = ctx.id();
    let name = name(feature)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("Base Feature{id}"));
    let text = nest_step("base feature", &name, nest, ctx)?;
    let body = unique_name(nest.name.as_deref(), ctx);
    ctx.named_bodies.push((nest.id.clone(), body.clone()));
    ctx.builds = true;
    Ok(json!({
        "id": id,
        "name": name,
        "type": "import",
        "suppressed": false,
        "file": format!("{name}.step"),
        "step": "",
        STEP: text,
        "body_names": [body],
    }))
}

fn require_history_version(ctx: &Context) -> Result<(), String> {
    if !crate::VersionGate::HistoryBody.supported(ctx.target_version) {
        return Err(format!(
            "history bodies need SolidCraft 0.40 or newer (target {})",
            ctx.target_version.minor()
        ));
    }
    Ok(())
}

/// The STEP text of the body of a history body `nest`, as `label` feature `name` imports it.
fn nest_step(label: &str, name: &str, nest: &StoredBody, ctx: &Context) -> Result<String, String> {
    require_history_version(ctx)?;
    let model = ctx.source.ok_or("its source geometry is not available")?;
    let part = nested_model(model, nest, name, ctx)?;
    let part = dutchman_core::with_bodies(&part, &[nest.id.as_str()], name.to_owned())
        .map_err(|why| format!("{label} \"{name}\": {why}"))?;
    let text = step::restate(&part, &mut Report::default())
        .map_err(|err| format!("{label} \"{name}\": {err}"))?;
    if super::faces::shape_count(&text) != 1 {
        return Err(format!(
            "{label} \"{name}\": its history body does not restate as exactly one solid or sheet"
        ));
    }
    Ok(text)
}

/// The body the source stores right after `feature`, as an Import in the step's own place and
/// under its name, replacing the body the history holds so far. `None` when that state is not
/// the complete and only result of this step, or when the body it replaces is not known to be
/// the only one.
pub(super) fn freeze(feature: &Value, ctx: &mut Context) -> Option<Value> {
    let source = ctx.source?;
    let [held] = source.ir.geometry.bodies.as_slice() else {
        return None;
    };
    let held = held.id.as_str().to_owned();
    let body = ctx.states()?.sole_result(feature.get("id")?.as_str()?)?;
    if ctx.unnamed() || !ctx.generated_bodies.is_empty() {
        return None;
    }
    let names: BTreeSet<&str> = ctx
        .named_bodies
        .iter()
        .map(|(_, name)| name.as_str())
        .collect();
    let replaced = match (ctx.builds, names.len()) {
        (false, 0) => None,
        (true, 1) => names.first().map(|name| (*name).to_owned()),
        _ => return None,
    };
    let title = name(feature).unwrap_or("Frozen shape").to_owned();
    // Also refuses a target without history bodies, which came with body removal.
    let text = nest_step("frozen step", &title, &body, ctx).ok()?;
    let kept = replaced
        .clone()
        .unwrap_or_else(|| unique_name(body.name.as_deref(), ctx));
    if replaced.is_some() {
        let id = ctx.id();
        ctx.extra.push(json!({
            "id": id,
            "name": format!("{title} (replaced body)"),
            "type": "remove",
            "suppressed": false,
            "bodies": [kept],
        }));
    }
    // Later features select the body by the id of the stored state or of the final geometry.
    for id in [body.id, held] {
        if ctx.named_bodies.iter().any(|(known, _)| *known == id) {
            continue;
        }
        if ctx.named_bodies.iter().any(|(_, known)| *known == kept) {
            ctx.body_aliases.insert(id.clone());
        }
        ctx.named_bodies.push((id, kept.clone()));
    }
    ctx.builds = true;
    Some(json!({
        "id": ctx.id(),
        "name": title,
        "type": "import",
        "suppressed": false,
        "file": format!("{title}.step"),
        "step": "",
        STEP: text,
        "body_names": [kept],
    }))
}

/// The result of a custom feature, as the source stores it right after the step.
pub(super) struct CustomResult {
    body: StoredBody,
    text: String,
    /// The step added this body beside the ones before it, which it left alone.
    added: bool,
}

/// The body the source stores right after the custom feature `feature`, as the STEP text of one
/// closed solid. `Err` says why that state can't stand in for the step. The finished part is
/// never used in its place.
pub(super) fn custom_result(feature: &Value, ctx: &Context) -> Result<CustomResult, String> {
    let id = feature
        .get("id")
        .and_then(Value::as_str)
        .ok_or("the step has no identity to look its result up by")?;
    let states = ctx.states().ok_or("its source geometry is not available")?;
    let (body, added) = match states.stored_result(id) {
        Ok(body) => (body, false),
        Err(gap) => (states.sole_addition(id).ok_or_else(|| gap.reason())?, true),
    };
    if !added && (ctx.unnamed() || !ctx.generated_bodies.is_empty()) {
        return Err("a body built before it has no name to replace it by".to_owned());
    }
    require_history_version(ctx)?;
    let model = ctx.source.ok_or("its source geometry is not available")?;
    let incomplete =
        |why: String| format!("the body state stored right after it is incomplete: {why}");
    let title = name(feature).unwrap_or(CUSTOM);
    let part = nested_model(model, &body, title, ctx)?;
    let mut part = dutchman_core::with_bodies(&part, &[body.id.as_str()], title.to_owned())
        .map_err(incomplete)?;
    dutchman_core::design_history::states::solid::prove(&mut part.ir.geometry, &body.id)
        .map_err(incomplete)?;
    let mut losses = Report::default();
    let text = step::restate(&part, &mut losses).map_err(|why| incomplete(why.to_string()))?;
    if step::opened_or_left_out(&text, &losses) || super::faces::shape_count(&text) != 1 {
        return Err(incomplete(
            "it does not write as one whole solid".to_owned(),
        ));
    }
    Ok(CustomResult { body, text, added })
}

/// The name of a custom feature the source leaves unnamed.
const CUSTOM: &str = "Custom feature";

/// [`freeze`] for a custom feature, whose construction the source does not give: the body stored
/// right after it as an Import in its own place. Unlike [`freeze`] it does not need the finished
/// part to be one body, and it takes the place of every body built before it, unless the step
/// left them all alone. The flag says whether it replaced any.
pub(super) fn freeze_custom(feature: &Value, ctx: &mut Context) -> Result<(Value, bool), String> {
    let CustomResult { body, text, added } = custom_result(feature, ctx)?;
    let names: BTreeSet<String> = ctx
        .named_bodies
        .iter()
        .map(|(_, name)| name.clone())
        .collect();
    let replaces = !added && !names.is_empty();
    if !added && ctx.builds && names.is_empty() {
        return Err("a body built before it has no name to replace it by".to_owned());
    }
    let title = name(feature).unwrap_or(CUSTOM).to_owned();
    // The body keeps the name later steps know it by.
    let known = ctx
        .named_bodies
        .iter()
        .find(|(known, _)| *known == body.id)
        .map(|(_, name)| name.clone());
    let kept = if added {
        unique_name(body.name.as_deref(), ctx)
    } else {
        known
            .or_else(|| names.first().cloned())
            .unwrap_or_else(|| unique_name(body.name.as_deref(), ctx))
    };
    if replaces {
        let id = ctx.id();
        ctx.extra.push(json!({
            "id": id,
            "name": format!("{title} (replaced body)"),
            "type": "remove",
            "suppressed": false,
            "bodies": names,
        }));
    }
    let mut ids = vec![body.id.clone()];
    // The finished part's only body is this one, as later steps left it, unless another step
    // makes that body anew.
    if let Some([only]) = ctx
        .source
        .map(|model| model.ir.geometry.bodies.as_slice())
        .filter(|_| !added)
    {
        let only = only.id.as_str();
        let anew = ctx.arena("features").iter().any(|row| {
            super::operation(row).get("op").and_then(Value::as_str) == Some("new_body")
                && row
                    .get("outputs")
                    .and_then(Value::as_array)
                    .is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some(only)))
        });
        if !anew {
            ids.push(only.to_owned());
        }
    }
    for id in ids {
        if ctx.named_bodies.iter().any(|(known, _)| *known == id) {
            continue;
        }
        if ctx.named_bodies.iter().any(|(_, known)| *known == kept) {
            ctx.body_aliases.insert(id.clone());
        }
        ctx.named_bodies.push((id, kept.clone()));
    }
    ctx.builds = true;
    let import = json!({
        "id": ctx.id(),
        "name": title,
        "type": "import",
        "suppressed": false,
        "file": format!("{title}.step"),
        "step": "",
        STEP: text,
        "body_names": [kept],
    });
    Ok((import, replaces))
}

/// Imports the body a split feature works on, when it exists only earlier in the timeline:
/// the body the source's stored state before `feature` holds and the one after it does not, as
/// it stood before the split. The import goes in just before the split, and `target`, the body
/// the split selects, is named by it. None when the source keeps no such body; several are
/// refused.
pub(super) fn import_consumed(
    feature: &Value,
    target: &str,
    ctx: &mut Context,
) -> Result<Option<String>, String> {
    let id = feature.get("id").and_then(Value::as_str);
    let mut nests = id
        .and_then(|id| ctx.states().map(|states| states.consumed_by(id)))
        .unwrap_or_default()
        .into_iter();
    let nest = match (nests.next(), nests.next()) {
        (Some(nest), None) => nest,
        (None, _) => return Ok(None),
        _ => {
            return Err(
                "splitting several consumed history bodies at once is not supported yet".to_owned(),
            )
        }
    };
    require_history_version(ctx)?;
    // A body an earlier feature (a Base Feature) made and this split consumes was imported when
    // that feature mapped: the split works on that body, which is not imported a second time.
    let made = ctx
        .named_bodies
        .iter()
        .find(|(known, _)| *known == nest.id)
        .map(|(_, body)| body.clone());
    if let Some(body) = made {
        if !target.is_empty() {
            ctx.named_bodies.push((target.to_owned(), body.clone()));
        }
        return Ok(Some(body));
    }
    let feature_id = ctx.id();
    let label = format!("{} import", name(feature).unwrap_or("Split"));
    let text = nest_step("split", &label, &nest, ctx)?;
    let body = unique_name(nest.name.as_deref(), ctx);
    ctx.builds = true;
    ctx.extra.push(json!({
        "id": feature_id,
        "name": label,
        "type": "import",
        "suppressed": false,
        "file": format!("{label}.step"),
        "step": "",
        STEP: text,
        "body_names": [body],
    }));
    // An empty `target` is a native selection: nothing later names the body by that id.
    if !target.is_empty() {
        ctx.named_bodies.push((target.to_owned(), body.clone()));
    }
    Ok(Some(body))
}

/// Whether a later feature re-applies to a body that already holds its result without
/// changing it: a join, cut or intersection by an extrude, revolve, sweep, loft or hole.
fn reapplies(row: &Value) -> bool {
    let kind = super::kind(row);
    let op = super::operation(row)
        .get("op")
        .and_then(Value::as_str)
        .unwrap_or("");
    kind == "hole"
        || (matches!(kind.as_str(), "extrude" | "revolve" | "sweep" | "loft")
            && matches!(op, "join" | "cut" | "intersect"))
}

/// Output lists can retain an input body even when the operation only reads it.
/// Only explicit operation semantics establish that it is unchanged; dependencies and
/// face membership alone do not prove that a modifying operation leaves a body intact.
fn reads_only(row: &Value, ids: &[&str]) -> bool {
    let definition = super::operation(row);
    match super::operation_kind(row) {
        Some("extrude" | "revolve" | "sweep" | "loft") => {
            definition.get("op").and_then(Value::as_str) == Some("new_body")
        }
        Some("move_body") => {
            // An id picked from a stored state can be that state's own id for the body, so only
            // its presence among `ids` says anything, never its absence.
            let own_ids =
                definition.pointer("/bodies/kind").and_then(Value::as_str) != Some("historical");
            moved_bodies(definition).is_some_and(|bodies| {
                !bodies.is_empty()
                    && bodies.iter().all(|body| body.as_str().is_some())
                    && (definition.get("copies").and_then(Value::as_u64) == Some(1)
                        || (own_ids
                            && bodies.iter().all(|body| {
                                body.as_str().is_some_and(|body| !ids.contains(&body))
                            })))
            })
        }
        _ => false,
    }
}

/// The body ids a move selects, however the selection states them.
fn moved_bodies(definition: &Value) -> Option<&Vec<Value>> {
    match definition.pointer("/bodies/kind").and_then(Value::as_str)? {
        "resolved" | "historical" => definition.pointer("/bodies/value/bodies"),
        "bodies" => definition.pointer("/bodies/value"),
        _ => None,
    }?
    .as_array()
}

/// Whether a feature states one of the bodies `ids` as its output.
fn outputs_any(row: &Value, ids: &[&str]) -> bool {
    row.get("outputs")
        .and_then(Value::as_array)
        .is_some_and(|outputs| {
            outputs
                .iter()
                .any(|out| out.as_str().is_some_and(|out| ids.contains(&out)))
        })
}

/// [`reapplies`], for a refused feature too when its stated kind alone settles it: a hole does,
/// whichever of its picks was not read. A refused extrude or sweep may make a body of its own.
fn reapplies_to(row: &Value, ctx: &Context) -> bool {
    reapplies(row) || ctx.refused_kind(row) == Some("hole")
}

/// Whether a feature moves faces of one of the bodies `ids`, or the body itself, which on the
/// finished body would apply twice. A source can state no outputs for such a step, so its picks
/// are asked. A pick whose body can't be told counts for every body.
fn displaces(row: &Value, ids: &[&str], ctx: &Context) -> bool {
    // A refused step keeps no picks in its row; its outputs, where it lists any, still count.
    if let Some("transform_bodies" | "move_faces" | "offset" | "draft") = ctx.refused_kind(row) {
        return row
            .get("outputs")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty);
    }
    let definition = super::operation(row);
    let picked: Vec<Option<String>> = match super::operation_kind(row) {
        Some("move_body") => {
            let Some(bodies) = moved_bodies(definition).filter(|bodies| !bodies.is_empty()) else {
                return true;
            };
            bodies
                .iter()
                .map(|body| body.as_str().map(str::to_owned))
                .collect()
        }
        Some("move_face" | "draft") => picked_face_bodies(definition, ctx),
        _ => return false,
    };
    let finals: HashSet<&str> = ctx
        .source
        .iter()
        .flat_map(|model| &model.ir.geometry.bodies)
        .map(|body| body.id.as_str())
        .collect();
    picked.iter().any(|body| match body.as_deref() {
        // An id of a stored state only can be this body under its earlier id.
        Some(body) => {
            ids.contains(&body) || !(finals.contains(body) || ctx.row("bodies", body).is_some())
        }
        None => true,
    })
}

/// The body of each face a step picks, by its input state or else by the finished design.
fn picked_face_bodies(definition: &Value, ctx: &Context) -> Vec<Option<String>> {
    let faces = definition
        .pointer("/faces/value/faces")
        .and_then(Value::as_array)
        .filter(|faces| !faces.is_empty());
    let Some(faces) = faces else {
        return vec![None];
    };
    let state = definition
        .pointer("/faces/value/state")
        .and_then(Value::as_str)
        .and_then(|state| ctx.row("feature_input_topologies", state))
        .map(|state| ctx.whole(state));
    let geometry = ctx.source.map(|model| &model.ir.geometry);
    faces
        .iter()
        .map(|face| {
            let owned = state.as_ref().and_then(|state| {
                if let Some([body]) = state.get("bodies")?.as_array().map(Vec::as_slice) {
                    return body.as_str();
                }
                let mut owners = state
                    .get("face_owners")?
                    .as_array()?
                    .iter()
                    .filter(|row| row.get("face") == Some(face));
                match (owners.next(), owners.next()) {
                    (Some(row), None) => row.get("body")?.as_str(),
                    _ => None,
                }
            });
            if let Some(body) = owned {
                return Some(body.to_owned());
            }
            let geometry = geometry?;
            let face = geometry
                .faces
                .iter()
                .find(|row| Some(row.id.as_str()) == face.as_str())?;
            let shell = geometry.shells.iter().find(|row| row.id == face.shell)?;
            let region = geometry.regions.iter().find(|row| row.id == shell.region)?;
            Some(region.body.as_str().to_owned())
        })
        .collect()
}

/// Whether the selection of the move `row` proves that it works on none of the bodies `ids` of
/// `feature`, though it names its bodies otherwise than the finished design does.
fn spares(row: &Value, feature: &Value, ids: &[&str], ctx: &Context) -> bool {
    if super::operation_kind(row) != Some("move_body") {
        return false;
    }
    let selection = super::operation(row).get("bodies").unwrap_or(&Value::Null);
    let selected = selection
        .pointer("/value/bodies")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    if selected.is_empty() {
        return false;
    }
    match selection.get("kind").and_then(Value::as_str) {
        Some("historical") => {
            let held = selection
                .pointer("/value/state")
                .and_then(Value::as_str)
                .and_then(|state| ctx.row("feature_input_topologies", state))
                .and_then(|state| state.get("bodies"))
                .and_then(Value::as_array);
            // A state that lists a body under its own id has no other id for it.
            held.is_some_and(|held| {
                ids.iter()
                    .all(|id| held.iter().any(|held| held.as_str() == Some(*id)))
            }) && selected
                .iter()
                .all(|body| body.as_str().is_some_and(|body| !ids.contains(&body)))
        }
        // The result of a step that came before, or that leaves these bodies alone.
        Some("generated") => selected.iter().all(|body| {
            let at = |row: &Value| row.get("ordinal").and_then(Value::as_u64);
            body.get("feature")
                .and_then(Value::as_str)
                .filter(|maker| feature.get("id").and_then(Value::as_str) != Some(*maker))
                .and_then(|maker| ctx.row("features", maker))
                .is_some_and(|maker| {
                    at(maker).zip(at(feature)).is_some_and(|(a, b)| a < b)
                        || leaves(maker, ids, ctx)
                })
        }),
        _ => false,
    }
}

/// Whether the step `row` moves one of the bodies `ids` of `feature`, or faces of it, as far as
/// its picks tell.
fn moves(row: &Value, feature: &Value, ids: &[&str], ctx: &Context) -> bool {
    !ids.is_empty()
        && !reads_only(row, ids)
        && displaces(row, ids, ctx)
        && !spares(row, feature, ids, ctx)
}

/// Whether the step `row` changes one of the bodies `ids` of `feature`: it states it as its
/// output, or moves it.
fn changes(row: &Value, feature: &Value, ids: &[&str], ctx: &Context) -> bool {
    (outputs_any(row, ids) && !reads_only(row, ids)) || moves(row, feature, ids, ctx)
}

/// The active features after `feature` on the timeline that change one of its bodies `ids`, in
/// timeline order.
fn later_changes<'a>(feature: &Value, ids: &[&str], ctx: &Context<'a>) -> Vec<&'a Value> {
    later_rows(feature, ctx, |row| changes(row, feature, ids, ctx))
}

/// The active features after `feature` on the timeline of which `touches` holds, in timeline
/// order.
fn later_rows<'a>(
    feature: &Value,
    ctx: &Context<'a>,
    touches: impl Fn(&Value) -> bool,
) -> Vec<&'a Value> {
    let Some(ordinal) = feature.get("ordinal").and_then(Value::as_u64) else {
        return Vec::new();
    };
    let mut rows: Vec<&'a Value> = ctx
        .arena("features")
        .iter()
        .filter(|row| !matches!(ctx.growth_of(row), super::Growth::Inert))
        .filter(|row| row.get("suppressed").and_then(Value::as_bool) != Some(true))
        // An explicitly empty base may share a retained state's body identities,
        // but it cannot change any of those bodies.
        .filter(|row| {
            super::operation_kind(row) != Some("base_feature") || !holds_none(super::operation(row))
        })
        .filter(|row| {
            row.get("ordinal")
                .and_then(Value::as_u64)
                .is_some_and(|at| at > ordinal)
        })
        .filter(|row| touches(row))
        .collect();
    rows.sort_by_key(|row| row.get("ordinal").and_then(Value::as_u64));
    rows
}

/// Stored geometry names its retained bodies in the feature's outputs, not its operation.
pub(super) fn stored(
    feature: &Value,
    ctx: &mut Context,
    report: &mut Report,
) -> Result<Value, String> {
    let ids: Vec<&str> = feature
        .get("outputs")
        .and_then(Value::as_array)
        .map(|ids| ids.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let later = later_rows(feature, ctx, |row| moves(row, feature, &ids, ctx));
    let displaced = later
        .first()
        .filter(|_| !stands_as_final(feature, &ids, ctx));
    let stated = if displaced.is_some() || any_stood_elsewhere(feature, &ids, ctx) {
        import_stated(feature, &ids, ctx)
    } else {
        None
    };
    let mapped = match (stated, displaced) {
        (Some(mapped), _) => mapped?,
        (None, Some(later)) => return Err(only_as_the_design_ends(later)),
        (None, None) => import(feature, &ids, ctx)?,
    };
    report.push(Severity::Info, describe(feature), STORED_SOLID);
    Ok(mapped)
}

/// Why stored geometry none of whose bodies is in the finished design is not imported.
const ONLY_IN_HISTORY: &str = "none of its bodies is a body of the finished design under the same \
    identity, and importing its shape from a state inside the history is not supported yet";

/// Imports the bodies `ids` as the design ends with them. Every path to the finished bodies comes
/// through here.
fn import(feature: &Value, ids: &[&str], ctx: &mut Context) -> Result<Value, String> {
    if ids.is_empty() {
        return Err("it holds no bodies".to_owned());
    }
    // A state that proves no shape still shows that the finished body is another one.
    if ids.iter().any(|id| {
        shown_elsewhere(feature, id, ctx) && later_changes(feature, &[*id], ctx).is_empty()
    }) {
        return Err(moved_since(
            "it may not show them as this feature left them, which is not supported yet",
        ));
    }
    let id = ctx.id();
    ctx.builds = true;
    let name = name(feature)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("Base Feature{id}"));
    // Validate the emitted sequence before committing body names to later selections
    // or colors. A color correspondence gap must not discard usable history.
    let model = ctx.source.ok_or("its source geometry is not available")?;
    let part = dutchman_core::with_bodies(model, ids, name.clone())
        .map_err(|why| format!("base feature \"{name}\": {why}"))?;
    let text = step::restate(&part, &mut Report::default()).map_err(|err| {
        let mut finished = model.ir.geometry.bodies.iter();
        if finished.any(|body| ids.contains(&body.id.as_str())) {
            format!("base feature \"{name}\": {err}")
        } else {
            format!("base feature \"{name}\": {ONLY_IN_HISTORY}")
        }
    })?;
    let names = super::faces::import_names(ctx, ids, Some(&text));
    hold(ctx, &names, &part);
    let mut mapped = json!({
        "id": id,
        "name": name,
        "type": "import",
        "suppressed": false,
        "file": format!("{name}.step"),
        "step": "",
        BODIES: ids,
        STEP: text,
    });
    if let (false, Some(fields)) = (names.is_empty(), mapped.as_object_mut()) {
        fields.insert("body_names".to_owned(), json!(names));
    }
    Ok(mapped)
}

/// Replaces the bodies a pattern changes with its stored result. The bodies it leaves as
/// they are stay the ones the history built.
pub(super) fn adjusted_pattern(feature: &Value, ctx: &mut Context) -> Result<Value, String> {
    if ctx.target_version < crate::SolidCraftVersion::V0_69_0 {
        return Err("pattern result imports need SolidCraft 0.69 or newer; keep the original geometry for this target".into());
    }
    require_history_version(ctx)?;
    let feature_id = feature
        .get("id")
        .and_then(Value::as_str)
        .ok_or("its feature identity is missing")?;
    let states = ctx.states().ok_or("its stored states are missing")?;
    let change = states.rewritten(feature_id)?;
    states.stays_in_component(feature_id, &change)?;
    if change.results.is_empty() {
        return Err("its stored states show no body that it changes or adds".to_owned());
    }
    let names = if change.replaced.is_empty() {
        Vec::new()
    } else {
        super::modify::names_among(feature, &change.held, &change.replaced, ctx)?
    };
    // Restate everything before changing the mapping context.
    let title = name(feature).unwrap_or("Pattern");
    let model = ctx.source.ok_or("its source geometry is not available")?;
    let part = shown_records(model, change.records, title);
    let ids: Vec<&str> = change.results.iter().map(|(id, _)| id.as_str()).collect();
    let refused = |why: String| format!("adjusting pattern \"{title}\": {why}");
    // All of them are cut from the state together, so it is read once.
    let mut part = dutchman_core::with_bodies(&part, &ids, title.to_owned()).map_err(refused)?;
    let (text, order) = whole_shapes(&mut part, &ids).map_err(refused)?;
    if !names.is_empty() {
        let id = ctx.id();
        ctx.extra
            .push(json!({"id": id, "name": format!("{title} input"),
            "type": "remove", "suppressed": false, "bodies": names}));
    }
    ctx.named_bodies.retain(|(_, name)| !names.contains(name));
    ctx.generated_bodies
        .retain(|(_, name)| !names.contains(name));
    let id = ctx.id();
    ctx.stored_patterns.push(super::pattern::StoredPattern {
        import: id,
        replaced: change.replaced.into_iter().zip(names).collect(),
    });
    let mut known = Vec::with_capacity(order.len());
    for position in order {
        let (body, stated) = change
            .results
            .get(position)
            .ok_or("its stored body order is unavailable")?;
        let name = free_name(stated.as_deref(), ctx);
        ctx.named_bodies.push((body.clone(), name.clone()));
        known.push(name);
    }
    ctx.builds = true;
    Ok(
        json!({"id": id, "name": title, "type": "import", "suppressed": false,
        "file": format!("Pattern{id}.step"), "step": "", STEP: text, "body_names": known}),
    )
}

/// The source bodies an emitted feature imports as the design ends with them.
pub(super) fn finished_bodies(feature: &Value) -> impl Iterator<Item = &str> {
    feature
        .get(BODIES)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

/// Restates the bodies of each base feature in `history` as STEP, from `model`, the design
/// the history was mapped from; why one cannot be, else.
pub(crate) fn restate(history: &mut History, model: &Model) -> Result<(), String> {
    for feature in &mut history.features {
        let Some(fields) = feature.as_object_mut() else {
            continue;
        };
        if fields.get(STEP).and_then(Value::as_str).is_some() {
            continue;
        }
        let Some(bodies) = fields.get(BODIES).cloned() else {
            continue;
        };
        let ids: Vec<&str> = bodies
            .as_array()
            .map(|ids| ids.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let title = fields
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Base Feature")
            .to_owned();
        let part = dutchman_core::with_bodies(model, &ids, title.clone())
            .map_err(|why| format!("base feature \"{title}\": {why}"))?;
        let text = step::restate(&part, &mut Report::default())
            .map_err(|err| format!("base feature \"{title}\": {err}"))?;
        if fields
            .get("body_names")
            .and_then(Value::as_array)
            .is_some_and(|names| names.len() != super::faces::shape_count(&text))
        {
            return Err(format!("base feature \"{title}\": its written shapes cannot be matched to its appearance targets"));
        }
        fields.insert(STEP.to_owned(), Value::String(text));
    }
    Ok(())
}

/// Whether `history` holds nothing but Imports: nothing in it can be edited.
pub(crate) fn only_stored(history: &History) -> bool {
    history
        .features
        .iter()
        .all(|feature| feature.get("type").and_then(Value::as_str) == Some("import"))
}

/// Whether `history` already is `model`'s final geometry: only base features holding every
/// body of the model, and sketches. The original would repeat those Imports.
pub(crate) fn whole(history: &History, model: &Model) -> bool {
    let mut held = BTreeSet::new();
    for feature in &history.features {
        match feature.get("type").and_then(Value::as_str) {
            Some("sketch") => {}
            Some("import") => {
                let Some(bodies) = feature.get(BODIES).and_then(Value::as_array) else {
                    return false;
                };
                held.extend(bodies.iter().filter_map(Value::as_str));
            }
            _ => return false,
        }
    }
    !held.is_empty()
        && model
            .ir
            .geometry
            .bodies
            .iter()
            .all(|body| held.contains(body.id.as_str()))
}

/// Stores the STEP text of each base feature in `features` in `container`, pointing the
/// feature at it.
pub(crate) fn store(
    features: &mut [Value],
    container: &mut Container,
) -> Result<(), dutchman_core::Error> {
    for feature in features {
        let Some(fields) = feature.as_object_mut() else {
            continue;
        };
        fields.remove(BODIES);
        if let Some(Value::String(text)) = fields.remove(STEP) {
            let blob = container.add_step(text.as_bytes())?;
            fields.insert("step_blob".to_owned(), Value::String(blob));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    #[test]
    fn a_step_uses_left_out_geometry_wherever_it_names_it() {
        let ids = BTreeMap::from([("model:body#wire".to_owned(), ())]);
        let user = json!({"definition": {"operation": {"bodies": ["model:body#wire"]}}});
        assert_eq!(names_any(&user, &ids), Some("model:body#wire".to_owned()));
        let other = json!({"definition": {"operation": {"bodies": ["model:body#solid"]}}});
        assert_eq!(names_any(&other, &ids), None);
    }

    #[test]
    fn claimed_names_take_the_first_free_suffix() {
        let mut names = Names::default();
        names.taken.insert("Body (2)".to_owned());
        let claimed: Vec<_> = ["Body", "Body", "Body (3)", "Body", "Lid"]
            .map(|base| names.claim(base))
            .into();
        assert_eq!(
            claimed,
            ["Body", "Body (3)", "Body (3) (2)", "Body (4)", "Lid"]
        );
    }

    #[test]
    fn stored_record_merge_is_indexed_and_keeps_anonymous_rows() {
        let mut records = serde_json::Map::new();
        let mut indexes = HashMap::new();
        let rows: Vec<_> = (0..8000)
            .map(|i| json!({"id": format!("synthetic:point#{i}"), "x": i}))
            .collect();
        let batch = json!({"points": rows});
        let started = dutchman_core::time::Instant::now();
        merge_records(&mut records, &mut indexes, batch.clone()).unwrap();
        merge_records(&mut records, &mut indexes, batch).unwrap();
        assert_eq!(records["points"].as_array().unwrap().len(), 8000);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        merge_records(
            &mut records,
            &mut indexes,
            json!({"points":[{"x":1}, {"x":2}]}),
        )
        .unwrap();
        assert_eq!(records["points"].as_array().unwrap().len(), 8002);
        let error = merge_records(
            &mut records,
            &mut indexes,
            json!({"points":[{"id":"synthetic:point#0", "x":99}]}),
        )
        .unwrap_err();
        assert!(error.contains("different points rows with one id"));
    }

    #[test]
    fn a_later_move_counts_without_outputs_unless_it_picks_another_body() {
        let source = crate::testing::cube();
        let geometry = &source.ir.geometry;
        let body = geometry.bodies[0].id.to_string();
        let face = geometry.faces[0].id.to_string();
        let faces = |faces: Value| json!({"kind": "historical", "value": {"state": "before", "faces": faces}});
        let owners = |body: &str| {
            json!({"id": "before", "bodies": [body, "third"],
                "face_owners": [{"face": "picked", "body": body}]})
        };
        let offset = |faces: Value| {
            json!({"kind": "move_face", "value": {"faces": faces,
                "motion": {"kind": "offset", "distance": 1.0}}})
        };
        let moves = |bodies: Value| {
            json!({"kind": "move_body", "value": {"bodies":
                {"kind": "historical", "value": {"bodies": bodies}}}})
        };
        let whose = |step: Value, state: Value, ids: &[&str]| {
            let model = json!({"features": [
                {"id": "base", "ordinal": 0},
                {"id": "later", "ordinal": 1, "outputs": [],
                    "definition": {"kind": "operation", "value": step}},
            ], "feature_input_topologies": [state]});
            let mut ctx = Context::testing(&model);
            ctx.set_source(&source);
            !later_changes(&model["features"][0], ids, &ctx).is_empty()
        };
        let own = [body.as_str()];
        // The input state says whose face it is, else the finished design does.
        assert!(whose(offset(faces(json!(["picked"]))), owners(&body), &own));
        assert!(whose(offset(faces(json!([face]))), json!({}), &own));
        assert!(!whose(offset(faces(json!([face]))), json!({}), &["other"]));
        // Nothing says whose face or body it is.
        assert!(whose(offset(faces(json!(["picked"]))), json!({}), &own));
        assert!(whose(offset(json!({"kind": "native"})), json!({}), &own));
        assert!(whose(moves(json!(["earlier"])), json!({}), &own));
        assert!(whose(moves(json!([body])), json!({}), &own));
        assert!(!whose(moves(json!([body])), json!({}), &["other"]));
        // A step that doesn't move anything needs to list the body.
        assert!(!whose(
            json!({"kind": "fillet", "value": {}}),
            json!({}),
            &own
        ));
    }

    #[test]
    fn adjust_pattern_without_retained_geometry_does_not_guess_a_result() {
        let model = json!({});
        let mut ctx = Context::testing(&model);
        let result = adjusted_pattern(&json!({"id":"grid","name":"Grid"}), &mut ctx);
        assert!(result.is_err());
        assert!(ctx.extra.is_empty());
        assert!(ctx.named_bodies.is_empty());
        ctx.target_version = "0.68.0".parse().unwrap();
        let older = adjusted_pattern(&json!({"id":"grid","name":"Grid"}), &mut ctx).unwrap_err();
        assert!(older.contains("need SolidCraft 0.69 or newer"), "{older}");
    }

    #[test]
    fn adjust_pattern_import_replaces_only_the_bodies_it_changes() {
        use crate::testing::{prism, renamed, stored_steps, together};
        let square = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let before = prism(&square, 10.0);
        // A second body, which the pattern leaves as it is.
        let other = renamed(&before, "synthetic:other:");
        let mut longer = prism(&square, 30.0);
        longer["bodies"][0]["name"] = json!("Grid body");
        let (before, after) = (together(&before, &other), together(&longer, &other));
        let model = json!({});
        let grid = json!({"id": "f3d:design:feature#2", "name": "Grid"});
        let names = [
            ("synthetic:cube:body#0".to_owned(), "Seed body".to_owned()),
            ("synthetic:other:body#0".to_owned(), "Lid".to_owned()),
        ];

        let same = stored_steps(&before, &before);
        let mut ctx = Context::testing(&model);
        ctx.set_source(&same);
        ctx.named_bodies.extend(names.clone());
        let unchanged = adjusted_pattern(&grid, &mut ctx).unwrap_err();
        assert_eq!(
            unchanged,
            "its stored states show no body that it changes or adds"
        );
        assert_eq!(ctx.named_bodies, names);

        let source = stored_steps(&before, &after);
        for taken in [false, true] {
            let mut ctx = Context::testing(&model);
            ctx.set_source(&source);
            ctx.named_bodies.extend(names.clone());
            if taken {
                // Another step's body already has the name the state gives the result.
                ctx.generated_bodies
                    .push((("post".into(), "local".into()), "Grid body".into()));
            }
            let mapped = adjusted_pattern(&grid, &mut ctx).unwrap();
            let named = if taken { "Grid body (2)" } else { "Grid body" };
            assert_eq!(ctx.extra.len(), 1);
            assert_eq!(ctx.extra[0]["type"], "remove");
            assert_eq!(ctx.extra[0]["bodies"], json!(["Seed body"]));
            assert_eq!(mapped["type"], "import");
            assert_eq!(mapped["body_names"], json!([named]));
            // The shape is the one after the pattern, 30 mm long.
            assert!(mapped["_step"].as_str().unwrap().contains("30."));
            let live: Vec<&str> = ctx.named_bodies.iter().map(|(_, name)| &**name).collect();
            assert_eq!(live, ["Lid", named]);
        }

        // A mirror of a cut on the replaced body is written as its stored result too.
        let mut ctx = Context::testing(&model);
        ctx.set_source(&source);
        ctx.named_bodies.extend(names.clone());
        ctx.stored_patterns
            .push(super::super::pattern::StoredPattern {
                import: 2,
                replaced: vec![("old".into(), "Old".into())],
            });
        ctx.feature_names.insert("cut".into(), "Cut".into());
        let mut written = vec![json!({"id": 1, "name": "Cut", "type": "extrude",
            "operation": "cut", "targets": ["Old"]})];
        let mirror = json!({"id": "f3d:design:feature#2", "name": "Mirror", "definition": {
            "kind": "operation", "value": {"kind": "pattern", "value": {
                "seeds": [{"kind": "feature", "value": "cut"}],
                "pattern": {"kind": "mirror", "plane_origin": {"x": 0.0, "y": 0.0, "z": 0.0},
                    "plane_normal": {"x": 1.0, "y": 0.0, "z": 0.0}}}}}});
        let mut report = Report::default();
        let mapped = super::super::map_feature(&mirror, &mut ctx, &mut report, &mut written);
        let Ok(super::super::Mapped::Feature(mapped)) = mapped else {
            panic!("the mirror is not mapped");
        };
        assert_eq!(mapped["type"], "import");
        assert_eq!(ctx.extra[0]["bodies"], json!(["Seed body"]));
        let last = &ctx.stored_patterns[1];
        assert_eq!(mapped["id"], json!(last.import));
        let seed = "synthetic:cube:body#0".to_owned();
        assert_eq!(last.replaced, [(seed, "Seed body".to_owned())]);
        let code = "history/adjust-pattern-imported";
        assert!(report
            .losses()
            .iter()
            .any(|loss| loss.code.as_deref() == Some(code)));

        // A copy that stays apart comes in with the changed body, as one import of two shapes.
        let mut copy = renamed(&prism(&square, 10.0), "synthetic:copy:");
        copy["bodies"][0]["name"] = json!("Copy");
        let source = stored_steps(&before, &together(&copy, &after));
        let mut ctx = Context::testing(&model);
        ctx.set_source(&source);
        ctx.named_bodies.extend(names);
        let mapped = adjusted_pattern(&grid, &mut ctx).unwrap();
        assert_eq!(ctx.extra.len(), 1);
        let text = mapped["_step"].as_str().unwrap();
        assert_eq!(super::super::faces::shape_count(text), 2);
        let mut two = mapped["body_names"].as_array().unwrap().clone();
        two.sort_by_key(|name| name.as_str().map(str::to_owned));
        assert_eq!(two, [json!("Copy"), json!("Grid body")]);
    }

    #[test]
    fn stored_geometry_that_the_finished_design_does_not_hold_says_so() {
        let source = crate::testing::cube();
        let model = json!({});
        let mut ctx = Context::testing(&model);
        ctx.set_source(&source);
        let why = import(
            &json!({"id":"insert","name":"Insert"}),
            &["test:body#absent"],
            &mut ctx,
        )
        .unwrap_err();
        assert_eq!(why, format!("base feature \"Insert\": {ONLY_IN_HISTORY}"));
        assert!(ctx.named_bodies.is_empty());
    }

    fn base(ordinal: u64) -> Value {
        json!({"id": "b", "name": "Base Feature 1", "ordinal": ordinal, "outputs": ["body#1"]})
    }

    #[test]
    fn a_named_pick_the_decoder_assumed_is_refused() {
        let pick = |entity: &str| {
            json!({"picks": {"kind": "named", "value": [{
                "target": {"kind": "native", "value": {}},
                "native": {"codec": "f3d", "value": {"kind": "integers", "value": [3]}},
                "resolved": [{"kind": entity, "value": "synthetic:entity#1"}]}]}})
        };
        let design = json!({"features": [
            {"id": "synthetic:feature#1", "definition": {"operation": {
                "kind": "pattern", "value": {"seeds": {"kind": "bodies", "bodies": pick("body")}}}}},
            {"id": "synthetic:feature#2", "definition": {"operation": {
                "kind": "delete_faces", "value": {"faces": pick("face")}}}},
            {"id": "synthetic:feature#3", "definition": {"operation": {
                "kind": "extrude", "value": {"span": {"faces": pick("face")}}}}},
            {"id": "synthetic:feature#4", "definition": {"operation": {
                "kind": "extrude", "value": {"output": {"boolean": {
                    "kind": "join", "value": {"targets": pick("face")}}}}}}},
            {"id": "synthetic:feature#5", "definition": {"operation": {
                "kind": "replace_faces", "value": {"replacement": pick("face")}}}},
            {"id": "synthetic:feature#6", "definition": {"operation": {
                "kind": "split", "value": {"mode": {"kind": "by_tools",
                    "value": {"targets": pick("face")}}}}}},
        ]});
        let row = |n: u32| json!({"id": format!("synthetic:feature#{n}")});
        let losses = |code: &str, detail: &str| {
            let mut report = Report::default();
            report.push_coded(Severity::Degraded, "source", code, detail);
            report
        };
        let body = losses(
            "f3d/feature.body-tail-slot-assumed",
            "feature synthetic:feature#1: a body node is assumed to name the body.",
        );
        assert!(assumed_pick(&row(1), &design, body.losses()).is_some());
        assert!(assumed_pick(&row(2), &design, body.losses()).is_none());
        let face = losses(
            "f3d/feature.extrude-face-recipe-every-name-assumed",
            "Face operand synthetic:operand#9 selects preceding face 4.",
        );
        assert!(assumed_pick(&row(2), &design, face.losses()).is_some());
        assert!(assumed_pick(&row(1), &design, face.losses()).is_none());
        assert!(assumed_pick(&row(3), &design, face.losses()).is_none());
        assert!(assumed_pick(&row(2), &design, Report::default().losses()).is_none());
        assert!(assumed_pick(&row(2), &design, face.losses())
            .is_some_and(|reason| reason.contains("assumed which face or body")));
        for code in [
            "f3d/feature.face-recipe-feature-side-assumed",
            "f3d/feature.extrude-profile-face-side-assumed",
            "f3d/feature.face-recipe-own-name-assumed",
        ] {
            let face = losses(code, "Face operand synthetic:operand#9 selects face 4.");
            assert!(assumed_pick(&row(2), &design, face.losses()).is_some());
            assert!(assumed_pick(&row(3), &design, face.losses()).is_none());
        }
        // No step here picks face 4, so the loss above covers them all. A face that one step
        // picks is about that step alone.
        let mut design = design.clone();
        design["features"][4]["definition"]["operation"]["value"]["replacement"]["picks"]
            ["value"][0]["resolved"][0]["value"] = json!("synthetic:entity#14");
        for detail in [
            "Face operand synthetic:operand#9 selects preceding face 14, the one that it names.",
            "Face operand synthetic:operand#9 binds several boundaries and selects preceding \
             face 14, the one whose nodes bind faces.",
        ] {
            let other = losses("f3d/feature.face-recipe-own-name-assumed", detail);
            assert!(assumed_pick(&row(5), &design, other.losses()).is_some());
            assert!(assumed_pick(&row(2), &design, other.losses()).is_none());
            // A second loss that says no face still covers every step.
            let mut both = other.clone();
            both.push_coded(
                Severity::Degraded,
                "source",
                "f3d/feature.extrude-profile-face-order-assumed",
                "Extrude profile group synthetic:group#1 takes the faces in order.",
            );
            assert!(assumed_pick(&row(2), &design, both.losses()).is_some());
        }
        // A second pick of this step that leads to no face may be the assumed one.
        for resolved in [None, Some(json!([]))] {
            let mut design = design.clone();
            let picks = design["features"][1]["definition"]["operation"]["value"]["faces"]["picks"]
                ["value"]
                .as_array_mut()
                .unwrap();
            let mut second = picks[0].clone();
            second.as_object_mut().unwrap().remove("resolved");
            if let Some(resolved) = resolved {
                second["resolved"] = resolved;
            }
            picks.push(second);
            let other = losses(
                "f3d/feature.face-recipe-own-name-assumed",
                "Face operand synthetic:operand#9 selects preceding face 14, the one it names.",
            );
            assert!(assumed_pick(&row(2), &design, other.losses()).is_some());
        }
        // Face 1 is picked by this step and by others, and face 141 by none.
        for (face, covered) in [("1", true), ("141", true), ("14", false)] {
            let own = losses(
                "f3d/feature.face-recipe-prior-feature-assumed",
                &format!("Face operand synthetic:operand#9 selects preceding face {face} by it."),
            );
            let found = assumed_pick(&row(2), &design, own.losses()).is_some();
            assert_eq!(found, covered, "{face}");
        }
        // The other texts of these losses name no single picked face.
        for detail in [
            "Extrude start synthetic:operand#9 selects preceding face 14 by the names.",
            "Face operand synthetic:operand#9 selects 2 preceding face(s) as the tool: 14, 15.",
            "Face operand synthetic:operand#9 selects preceding face  by it.",
        ] {
            let open = losses("f3d/feature.face-recipe-own-name-assumed", detail);
            assert!(
                assumed_pick(&row(2), &design, open.losses()).is_some(),
                "{detail}"
            );
        }
        let end = losses(
            "f3d/feature.face-recipe-own-name-assumed",
            "Extrude termination synthetic:operand#9 selects preceding face 4 by the names.",
        );
        assert!(assumed_pick(&row(2), &design, end.losses()).is_none());
        // The end of an extrude at a face of another component is no pick of these either.
        let side = losses(
            "f3d/feature.face-recipe-own-name-assumed",
            "feature synthetic:feature#3: a side of the extent ends at face 4 of state 2.",
        );
        assert!(assumed_pick(&row(2), &design, side.losses()).is_none());
        // The deleted faces of a Delete Face, and the moved ones of an Offset Faces, concern
        // no other kind of step.
        let deleted = losses(
            "f3d/feature.delete-face-transition-faces-assumed",
            "Delete Face group synthetic:group#7 selects deleted faces.",
        );
        assert!(assumed_pick(&row(2), &design, deleted.losses()).is_some());
        assert!(assumed_pick(&row(5), &design, deleted.losses()).is_none());
        let offset = losses(
            "f3d/feature.offset-faces-candidates-assumed",
            "Face operand synthetic:operand#9 selects faces [4, 5].",
        );
        assert!(assumed_pick(&row(2), &design, offset.losses()).is_none());
        let moved = json!({"features": [{"id": "synthetic:feature#1", "definition": {
            "operation": {"kind": "move_faces", "value": {"faces": pick("face")}}}}]});
        assert!(assumed_pick(&row(1), &moved, offset.losses()).is_some());
        // The targets of a Boolean bound by identity before, so a face loss leaves them.
        assert!(assumed_pick(&row(4), &design, face.losses()).is_none());
        let frame = losses(
            "f3d/feature.replace-face-frame-assumed",
            "feature synthetic:feature#5: the replaced faces are assumed.",
        );
        assert!(assumed_pick(&row(5), &design, frame.losses()).is_some());
        assert!(assumed_pick(&row(2), &design, frame.losses()).is_none());
        let split = losses(
            "f3d/feature.split-face-indexed-operand-assumed",
            "SplitFace scope synthetic:scope#1 assumes a face operand.",
        );
        assert!(assumed_pick(&row(6), &design, split.losses()).is_some());
        assert!(assumed_pick(&row(2), &design, split.losses()).is_none());
    }

    #[test]
    fn the_faces_a_rule_came_to_are_refused_where_the_decoder_inferred_them() {
        let resolved = json!([{"target": {"kind": "native", "value": {}},
            "resolved": [{"kind": "face", "value": "synthetic:entity#1"}]}]);
        let mut named = resolved.clone();
        named[0]["native"] = json!({"codec": "f3d", "value": {"kind": "integers", "value": [3]}});
        let extrude = |id: &str, kind: &str, value: Value| {
            json!({"id": id, "definition": {"operation": {"kind": "extrude", "value": {
                "profile": {"picks": {"kind": kind, "value": value}}}}}})
        };
        let design = json!({"features": [
            extrude("ruled", "rule", json!({"terms": [], "excluded": [], "resolved": resolved})),
            extrude("open", "rule", json!({"terms": [], "excluded": []})),
            extrude("named", "named", named),
        ]});
        let refused = |id: &str, code: &str| {
            let mut report = Report::default();
            report.push_coded(
                Severity::Degraded,
                "source",
                &format!("f3d{code}"),
                "Group 1.",
            );
            assumed_pick(&json!({"id": id}), &design, report.losses()).is_some()
        };
        for code in INFERRED_RULE_FACES {
            assert!(refused("ruled", code), "{code}");
            // A pick with a name of its own is not what these are about.
            assert!(!refused("named", code) && !refused("open", code), "{code}");
        }
        for code in ASSUMED_FACE_PICKS {
            assert!(refused("ruled", code) && refused("named", code), "{code}");
        }
        assert!(!refused("ruled", "/feature.unrelated"));
    }

    #[test]
    fn an_extrude_whose_wall_stays_native_is_refused_only_by_its_own_loss() {
        let extrude = |id: &str| {
            json!({"id": id, "name": "Wall", "definition": {"kind": "operation", "value": {
                "kind": "extrude", "value": {"profile": {"kind": "planar", "value": {
                    "kind": "native", "value": "synthetic:profile#1"}}}}}})
        };
        let mut report = Report::default();
        report.push_coded(
            Severity::Degraded,
            "source",
            "f3d/feature.extrude-wall-thickness-native",
            "Extrude synthetic:feature#5 retains its wall-thickness inputs in the native scope.",
        );
        assert!(
            undecoded_wall(&extrude("synthetic:feature#5"), report.losses())
                .is_some_and(|reason| reason.contains("thin extrude is not supported yet"))
        );
        // Another feature, even one whose id the named one starts with, keeps its mapping.
        assert!(undecoded_wall(&extrude("synthetic:feature#5x"), report.losses()).is_none());
        assert!(undecoded_wall(&extrude("synthetic:feature#6"), report.losses()).is_none());
        // The detail may close the sentence right after the id.
        let mut closed = Report::default();
        closed.push_coded(
            Severity::Degraded,
            "source",
            "f3d/feature.extrude-wall-thickness-native",
            "The wall of Extrude synthetic:feature#7.",
        );
        assert!(undecoded_wall(&extrude("synthetic:feature#7"), closed.losses()).is_some());
        let mut revolve = extrude("synthetic:feature#5");
        revolve["definition"]["value"]["kind"] = json!("revolve");
        assert!(undecoded_wall(&revolve, report.losses()).is_none());
    }

    #[test]
    fn a_fillet_whose_edge_was_ranked_among_several_is_refused_only_by_its_own_loss() {
        let fillet = |id: &str, kind: &str| {
            json!({"id": id, "name": "Fillet 1", "definition": {"kind": "operation",
                "value": {"kind": kind, "value": {}}}})
        };
        let mut report = Report::default();
        report.push_coded(
            Severity::Degraded,
            "source",
            "f3d/history.fillet-edge-ambiguous",
            "Fillet group 0 of feature synthetic:feature#5: the edge at slot 3 of history state 2 is the best-ranked deleted candidate of 2 candidates.",
        );
        let reason =
            ambiguous_fillet_edge(&fillet("synthetic:feature#5", "fillet"), report.losses());
        assert_eq!(reason.as_deref(), Some(FILLET_EDGE_AMBIGUOUS));
        // The refusal carries its own named loss when it stops the history.
        let mut notes = Report::default();
        super::super::refusal::report(
            &fillet("synthetic:feature#5", "fillet"),
            FILLET_EDGE_AMBIGUOUS,
            &mut notes,
        );
        assert_eq!(
            notes.losses().first().and_then(|loss| loss.code.as_deref()),
            Some("history/fillet-edge-ambiguous")
        );
        // Another feature, even one whose id the named one starts with, keeps its mapping.
        assert!(
            ambiguous_fillet_edge(&fillet("synthetic:feature#5x", "fillet"), report.losses())
                .is_none()
        );
        assert!(
            ambiguous_fillet_edge(&fillet("synthetic:feature#6", "fillet"), report.losses())
                .is_none()
        );
        assert!(
            ambiguous_fillet_edge(&fillet("synthetic:feature#5", "chamfer"), report.losses())
                .is_none()
        );
        // An edge inferred from the only candidate, or taken from the shared edges, still maps.
        for code in [
            "f3d/history.fillet-edge-inferred",
            "f3d/history.fillet-edge-covering",
        ] {
            let mut single = Report::default();
            single.push_coded(
                Severity::Degraded,
                "source",
                code,
                "Fillet group 0 of feature synthetic:feature#5: the edge at slot 3 of history state 2 is inferred.",
            );
            assert!(ambiguous_fillet_edge(
                &fillet("synthetic:feature#5", "fillet"),
                single.losses()
            )
            .is_none());
        }
    }

    #[test]
    fn an_unnamed_absence_loss_requires_a_single_possible_feature() {
        let feature = json!({"name": "Block", "definition": {"kind": "operation", "value": {
            "kind": "extrude", "value": {"profile": {"kind": "planar", "value": {
                "kind": "native", "value": "synthetic:profile#1"}}}}}});
        let mut report = Report::default();
        report.push_coded(
            Severity::Degraded,
            "source",
            "f3d/feature.extrude-profile-sketch-absent",
            "Profile sketch absent",
        );
        let model = json!({"features": [feature]});
        assert!(missing_input(
            &feature,
            &Context::testing(&model),
            report.losses()
        ));
        for suppressed in [false, true] {
            let mut other = feature.clone();
            other["name"] = json!("Other");
            other["suppressed"] = json!(suppressed);
            let model = json!({"features": [feature, other]});
            assert!(!missing_input(
                &feature,
                &Context::testing(&model),
                report.losses()
            ));
        }
    }

    #[test]
    fn a_scope_record_loss_belongs_to_the_one_feature_built_from_it() {
        let extrude = |name: &str, record: u32| {
            json!({"name": name, "id": format!("f3d:model:feature#52:f3d%3ADesign/BulkStream.dat7:Extrude2:{record}"),
                "definition": {"kind": "operation", "value": {
                    "kind": "extrude", "value": {"profile": {"kind": "planar", "value": {
                        "kind": "native", "value": "synthetic:profile#1"}}}}}})
        };
        let (first, second) = (extrude("Extrude 1", 900), extrude("Extrude 2", 950));
        let model = json!({"features": [first, second]});
        let ctx = Context::testing(&model);
        let losses = |record: u32| {
            let mut report = Report::default();
            report.push_coded(
                Severity::Degraded,
                "source",
                "f3d/feature.extrude-profile-sketch-absent",
                format!(
                    "xref Panel: 1 Sketch-profile operand of Extrude scope record {record} \
                     name a Sketch that the Design stream does not register; the profile stays native."
                ),
            );
            report
        };
        let named = losses(950);
        assert!(missing_input(&second, &ctx, named.losses()));
        assert!(!missing_input(&first, &ctx, named.losses()));
        let none = losses(7);
        assert!(!missing_input(&first, &ctx, none.losses()));
        assert!(!missing_input(&second, &ctx, none.losses()));
        // A record two features share cannot name one of them.
        let model = json!({"features": [second, extrude("Copy", 950)]});
        let ctx = Context::testing(&model);
        assert!(!missing_input(&second, &ctx, named.losses()));
    }

    #[test]
    fn only_absent_inputs_qualify_for_a_stored_result() {
        let model = json!({"sketches": [{"id": "present"}],
            "sketch_entities": [{"id": "curve", "sketch": "present"}]});
        let ctx = Context::testing(&model);
        let report = Report::default();
        for (reference, absent) in [
            (json!({"kind": "sketch", "value": "missing"}), true),
            (json!({"kind": "sketch", "value": "present"}), false),
            (
                json!({"kind": "unresolved", "value": "synthetic:external:profile#1"}),
                true,
            ),
            (
                json!({"kind": "unresolved", "value": "synthetic:profile#1"}),
                false,
            ),
            (
                json!({"kind": "native", "value": "synthetic:profile#1"}),
                false,
            ),
            (
                json!({"kind": "sketch_selection", "value": {"sketch": "present", "selections": ["opaque"]}}),
                false,
            ),
            (
                json!({"kind": "sketch_curves", "value": {"sketch": "present", "curves": ["curve"]}}),
                false,
            ),
            (
                json!({"kind": "sketch_curves", "value": {"sketch": "present", "curves": ["missing"]}}),
                true,
            ),
        ] {
            for kind in ["extrude", "revolve", "sweep", "loft"] {
                let definition = if kind == "loft" {
                    json!({"sections": [{"kind": "profile", "value": reference}]})
                } else {
                    json!({"profile": reference})
                };
                let feature = json!({"definition": {"kind": "operation", "value": {
                    "kind": kind, "value": definition}}});
                assert_eq!(
                    missing_input(&feature, &ctx, report.losses()),
                    absent,
                    "{feature}"
                );
            }
            let feature = json!({"definition": {"kind": "operation", "value": {
                "kind": "sweep", "value": {"path": reference}}}});
            assert_eq!(
                missing_input(&feature, &ctx, report.losses()),
                absent,
                "{feature}"
            );
        }
    }

    #[test]
    fn a_base_feature_whose_body_a_later_move_changes_is_refused() {
        let definition = json!({"bodies": {"kind": "resolved", "value": {"bodies": ["body#1"]}}});
        let model = json!({"features": [
            base(1),
            {"id": "e", "name": "Extrude 1", "kind": "extrude", "ordinal": 2, "definition": {"kind": "operation", "value": {"kind": "extrude", "value": {"op": "join"}}}, "outputs": ["body#1"], "dependencies": [], "source_properties": {}, "source_content": []},
            {"id": "m", "name": "Move 1", "kind": "move_body", "ordinal": 3, "definition": {"kind": "operation", "value": {"kind": "move_body", "value": {}}}, "outputs": ["body#1"], "dependencies": [], "source_properties": {}, "source_content": []},
        ]});
        let mut ctx = Context::testing(&model);
        let err = map(&base(1), &definition, &mut ctx).unwrap_err();
        assert_eq!(
            err,
            "its body is stored only as the design ends, and the later feature \"Move 1\" changes it; we need a unique stored body from the end of this base feature to replay it, which is not supported yet for this file"
        );
        assert!(ctx.reapplied.is_empty());
    }

    #[test]
    fn a_sketch_retaining_a_body_is_not_a_later_body_change() {
        let model = json!({"features":[base(1), {
            "id":"s", "ordinal":2, "kind":"sketch",
            "definition":{"kind":"operation","value":{"kind":"sketch","value":{}}},
            "outputs":["body#1"]
        }]});
        let ctx = Context::testing(&model);
        assert!(later_changes(&base(1), &["body#1"], &ctx).is_empty());
    }

    #[test]
    fn an_empty_base_does_not_change_bodies_retained_in_its_state() {
        for empty in [true, false] {
            let bodies = if empty { json!([]) } else { json!(["body#1"]) };
            let model = json!({"features":[base(1),{
                "id":"empty","name":"Base Feature 2","ordinal":2,
                "definition":{"kind":"operation","value":{"kind":"base_feature",
                    "value":{"bodies":{"kind":"resolved","value":{"bodies":bodies}}}}},
                "outputs":["body#1"],"dependencies":[],"source_properties":{},"source_content":[]
            }]});
            let ctx = Context::testing(&model);
            assert_eq!(later_changes(&base(1), &["body#1"], &ctx).is_empty(), empty);
        }
    }

    #[test]
    fn readers_do_not_make_an_unchanged_base_look_modified() {
        let reader = |kind: &str, definition: Value| {
            json!({
                "id": "reader", "name": "Consumer", "ordinal": 2,
                "outputs": ["body#1"], "definition": {"kind": "operation",
                    "value": {"kind": kind, "value": definition}}
            })
        };
        for row in [
            reader("extrude", json!({"op": "new_body"})),
            reader("revolve", json!({"op": "new_body"})),
            reader("sweep", json!({"op": "new_body"})),
            reader("loft", json!({"op": "new_body"})),
            reader(
                "move_body",
                json!({"copies": 1, "bodies": {
                "kind": "resolved", "value": {"bodies": ["body#1"]}}}),
            ),
            reader(
                "move_body",
                json!({"bodies": {
                "kind": "resolved", "value": {"bodies": ["body#2"]}}}),
            ),
        ] {
            let model = json!({"features": [base(1), row]});
            let ctx = Context::testing(&model);
            assert!(later_changes(&base(1), &["body#1"], &ctx).is_empty());
        }
        // A read before a real change does not hide that later change.
        let model = json!({"features": [base(1),
            reader("extrude", json!({"op": "new_body"})),
            {"id": "move", "name": "Later move", "ordinal": 3,
                "outputs": ["body#1"], "definition": {"kind": "operation",
                    "value": {"kind": "move_body", "value": {}}}}
        ]});
        let ctx = Context::testing(&model);
        let changes = later_changes(&base(1), &["body#1"], &ctx);
        assert_eq!(changes.len(), 1);
        assert_eq!(name(changes[0]), Some("Later move"));
        for definition in [json!({"op": "join"}), json!({"op": "cut"}), json!({})] {
            assert!(!reads_only(&reader("extrude", definition), &["body#1"]));
        }
        for bodies in [
            json!({"kind": "native"}),
            json!({"kind": "resolved", "value": {"bodies": [null]}}),
            json!({"kind": "resolved", "value": {"bodies": []}}),
        ] {
            assert!(!reads_only(
                &reader("move_body", json!({"bodies": bodies})),
                &["body#1"]
            ));
        }
    }

    #[test]
    fn only_steps_that_cannot_change_a_body_are_passed_over() {
        let row = |kind: &str, value: Value| {
            json!({"id": "x", "name": "Step", "ordinal": 2, "outputs": [],
                "definition": {"kind": "operation", "value": {"kind": kind, "value": value}}})
        };
        let holding =
            |bodies: Value| json!({"bodies": {"kind": "resolved", "value": {"bodies": bodies}}});
        let model = json!({"features": []});
        let ctx = Context::testing(&model);
        for (step, expected) in [
            (row("sketch", json!({})), true),
            (row("datum_plane", json!({})), true),
            (row("assembly_joint", json!({})), true),
            (row("insert_component", json!({})), true),
            (row("base_feature", holding(json!(["body#2"]))), true),
            (row("base_feature", holding(json!(["body#1"]))), false),
            (row("base_feature", holding(json!([null]))), false),
            (
                row("base_feature", json!({"bodies": {"kind": "native"}})),
                false,
            ),
            // A paste may take the body out of its component, and a cut names no body here.
            (row("component_transfer", json!({})), false),
            (row("extrude", json!({"op": "cut"})), false),
            (row("fillet", json!({})), false),
        ] {
            assert_eq!(leaves(&step, &["body#1"], &ctx), expected, "{step}");
        }
    }

    #[test]
    fn a_body_an_earlier_step_named_is_not_imported_again() {
        let model = json!({"features": [
            {"id": "e", "name": "Block", "ordinal": 0, "outputs": ["body#1"],
                "definition": {"kind": "operation", "value": {
                    "kind": "extrude", "value": {"op": "new_body"}}}},
            base(1),
        ]});
        let definition = json!({"bodies": {"kind": "resolved", "value": {"bodies": ["body#1"]}}});
        let mut ctx = Context::testing(&model);
        assert_eq!(made_earlier(&base(1), "body#1", &ctx), None);
        ctx.named_bodies
            .push(("body#1".to_owned(), "Block".to_owned()));
        assert_eq!(
            made_earlier(&base(1), "body#1", &ctx),
            Some("Block".to_owned())
        );
        let why = map_step(&base(1), &definition, &mut ctx, &mut Report::default()).unwrap_err();
        assert!(why.contains("already made its body \"Block\""), "{why}");
        // A step that removed it since makes room for it.
        ctx.removed_bodies.insert("body#1".to_owned());
        assert_eq!(made_earlier(&base(1), "body#1", &ctx), None);
    }

    #[test]
    fn a_move_of_a_body_under_another_id_still_changes_it() {
        let model = |kind: &str, value: Value, held: Value| {
            json!({"features": [base(1), {"id": "m", "name": "Move", "ordinal": 2, "outputs": [],
                "definition": {"kind": "operation", "value": {"kind": "move_body",
                    "value": {"bodies": {"kind": kind, "value": value}}}}},
                {"id": "x", "name": "Block", "ordinal": 1, "outputs": ["body#2"],
                    "definition": {"kind": "operation", "value": {"kind": "extrude",
                        "value": {"op": "new_body"}}}}],
                "bodies": [{"id": "body#1"}, {"id": "body#2"}],
                "feature_input_topologies": [{"id": "s", "input_of": "m", "bodies": held}]})
        };
        let state = |body: &str| json!({"state": "s", "bodies": [body]});
        let own = base(1)["id"].clone();
        for (model, changed) in [
            (model("historical", state("s1"), json!(["s1"])), true),
            // The state lists the body under its own id, so the other one is not it.
            (
                model("historical", state("s1"), json!(["s1", "body#1"])),
                false,
            ),
            (
                model("historical", state("body#2"), json!(["body#2"])),
                false,
            ),
            (
                model("resolved", json!({"bodies": ["body#1"]}), json!([])),
                true,
            ),
            (
                model(
                    "generated",
                    json!({"bodies": [{"feature": own, "local_id": "1"}]}),
                    json!([]),
                ),
                true,
            ),
            (
                model(
                    "generated",
                    json!({"bodies": [{"feature": "x", "local_id": "1"}]}),
                    json!([]),
                ),
                false,
            ),
            // Nothing says what a step that isn't there made.
            (
                model(
                    "generated",
                    json!({"bodies": [{"feature": "gone", "local_id": "1"}]}),
                    json!([]),
                ),
                true,
            ),
        ] {
            let ctx = Context::testing(&model);
            let found = later_changes(&base(1), &["body#1"], &ctx);
            assert_eq!(!found.is_empty(), changed, "{model}");
        }
    }

    /// Moves every point, line and plane under `value` along x.
    fn shift(value: &mut Value, by: f64) {
        match value {
            Value::Object(fields) => {
                for (key, field) in fields {
                    let x = matches!(key.as_str(), "origin" | "position")
                        .then(|| field.get("x").and_then(Value::as_f64))
                        .flatten();
                    match x {
                        Some(x) => field["x"] = json!(x + by),
                        None => shift(field, by),
                    }
                }
            }
            Value::Array(rows) => rows.iter_mut().for_each(|row| shift(row, by)),
            _ => {}
        }
    }

    /// Maps a base feature before a step of `kind` that states no outputs and names no body. The
    /// states show that it moved the faces of the base body when `moved`. The reader only inferred
    /// the state between the two when `inferred`. Whether the Import holds the finished body.
    fn base_before_a_silent(kind: &str, moved: bool, inferred: bool) -> Result<bool, String> {
        let source = base_and_edit(moved, inferred, None);
        let body = source.ir.geometry.bodies[0].id.as_str().to_owned();
        let (model, base) = base_then(kind, &[&body]);
        let definition = super::super::operation(&base).clone();
        let mut ctx = Context::testing(&model);
        ctx.set_source(&source);
        let counted = !later_changes(&base, &[body.as_str()], &ctx).is_empty();
        assert_eq!(counted, kind == "move_body");
        let mapped = map(&base, &definition, &mut ctx)?;
        assert_eq!(mapped["type"], "import");
        // Only an Import of the finished body names it as one.
        let finished: Vec<&str> = finished_bodies(&mapped).collect();
        assert!(finished.is_empty() || finished == [body.as_str()]);
        Ok(!finished.is_empty())
    }

    /// A design whose base feature is followed by a step of `kind` that names no body, and that
    /// base feature, which lists `bodies`.
    fn base_then(kind: &str, bodies: &[&str]) -> (Value, Value) {
        let base = json!({"id": "test:design:feature#1", "name": "Base Feature 1",
                "ordinal": 1, "outputs": bodies,
                "definition": {"kind": "operation", "value": {"kind": "base_feature",
                    "value": {"bodies": {"kind": "resolved", "value": {"bodies": bodies}}}}}});
        let model = json!({"features": [base, {"id": "test:design:feature#2", "name": "Edit",
                "ordinal": 2, "outputs": [], "definition": {"kind": "operation", "value": {
                    "kind": kind, "value": {"bodies": {"kind": "native"}}}}}]});
        (model, base)
    }

    /// The cube with the states after a base feature and after the edit that follows it. The first
    /// holds the cube elsewhere when `moved`, and under the id `stored` if one is given.
    fn base_and_edit(moved: bool, inferred: bool, stored: Option<&str>) -> Model {
        use crate::testing::{cube, design_feature, designed, native_operation};
        let mut source = designed(
            cube(),
            vec![
                design_feature(1, "Base Feature 1", native_operation()),
                design_feature(2, "Edit", native_operation()),
            ],
            vec![],
            vec![],
        );
        let mut wire = dutchman_core::ir_wire::to_value(&source.ir).unwrap();
        let scope = wire["design"]["scopes"][0]["definition"].clone();
        let last = wire["geometry"].clone();
        let mut first = last.clone();
        if moved {
            shift(&mut first, -30.0);
            assert_ne!(first["surfaces"], last["surfaces"]);
        }
        if let Some(stored) = stored {
            let body = last["bodies"][0]["id"].as_str().unwrap();
            let renamed = first
                .to_string()
                .replace(&format!("\"{body}\""), &format!("\"{stored}\""));
            first = serde_json::from_str(&renamed).unwrap();
        }
        wire["design"]["evaluations"] = json!([(1, first), (2, last)].map(|(n, records)| json!({
                "id":format!("test:design:evaluation#{n}"), "scope":scope, "status":"current",
                "of":{"kind":"state","value":{"kind":"after","value":{"kind":"feature","value":format!("test:design:feature#{n}")}}},
                "content":{"base":{"kind":"empty"},"delta":{"records":records,"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]}}
            })));
        *source.ir = dutchman_core::ir_wire::from_str(&wire.to_string()).unwrap();
        if inferred {
            let mut report = Report::default();
            report.push_coded(
                    Severity::Degraded,
                    "history",
                    "f3d/history.state-inferred",
                    format!("scope {}: the states after features test:design:feature#1 are inferred: its stored states do not meet.", scope.as_str().unwrap()),
                );
            source.ir.read_doubts(report.losses());
        }
        source
    }

    /// A second Import that fails takes back all that the first one told the history.
    #[test]
    fn a_base_whose_second_import_fails_leaves_nothing_of_the_first() {
        let known = |ctx: &Context| {
            (
                ctx.named_bodies.clone(),
                ctx.body_aliases.clone(),
                ctx.imported_regions.clone(),
                ctx.imported.keys().cloned().collect::<Vec<_>>(),
                ctx.builds,
            )
        };
        // A body no later step picks gets a name from an Import only where the finished design
        // names it.
        let held = |mut model: Value, body: &str| {
            model["bodies"] = json!([{"id": body, "name": "Cube", "kind": "solid"}]);
            model["regions"] = json!([{"id": "region", "body": body, "shells": ["shell"]}]);
            model
        };
        let source = base_and_edit(true, false, None);
        let body = source.ir.geometry.bodies[0].id.as_str().to_owned();
        // The finished design does not hold the second body.
        let bodies = [body.as_str(), "test:body#absent"];
        let (model, base) = base_then("replace_face", &bodies);
        let model = held(model, &body);
        let mut ctx = Context::testing(&model);
        ctx.set_source(&source);
        ctx.named_bodies
            .push(("earlier".to_owned(), "Block".to_owned()));
        let before = known(&ctx);
        let why = map_bodies(&base, &bodies, false, &mut ctx).unwrap_err();
        assert!(why.contains(ONLY_IN_HISTORY), "{why}");
        assert_eq!(known(&ctx), before);
        assert!(ctx.extra.is_empty());

        // An Import of a body the state holds under an id of its own adds that id as an alias.
        let source = base_and_edit(true, false, Some("test:stored:body#0"));
        let (model, base) = base_then("replace_face", &[&body]);
        let model = held(model, &body);
        let mut ctx = Context::testing(&model);
        ctx.set_source(&source);
        let before = BeforeImport::of(&ctx);
        let nothing = known(&ctx);
        map_bodies(&base, &[&body], true, &mut ctx).unwrap();
        assert!(ctx.body_aliases.contains("test:stored:body#0"));
        assert_eq!(ctx.imported_regions["Cube"], "region");
        assert_eq!(ctx.named_bodies.len(), 2);
        assert!(ctx.imported.contains_key("Cube") && ctx.builds);
        before.put_back(&mut ctx);
        assert_eq!(known(&ctx), nothing);
        // So a body a later step makes under that id is not taken for a second id of another.
        for id in ["test:stored:body#0", "test:other:body#0"] {
            ctx.named_bodies.push((id.to_owned(), "Block".to_owned()));
        }
        assert!(ctx.body_name_shared("test:stored:body#0", "Block"));
    }

    /// A Boolean of every body, or a step on faces and edges, is written without the body's name.
    #[test]
    fn only_a_step_that_names_the_body_needs_its_name() {
        for (kind, field, every, needed) in [
            ("combine", "operands", false, true),
            ("delete_body", "bodies", false, true),
            ("extrude", "targets", false, true),
            ("extrude", "targets", true, false),
            ("fillet", "bodies", false, false),
        ] {
            let mut value = json!({"every_input_body": every});
            value[field] = json!({"kind": "bodies", "value": ["pasted"]});
            let model = json!({"features": [
                {"id": "base", "ordinal": 1, "definition": {"kind": "operation", "value": {
                    "kind": "base_feature", "value": {}}}},
                {"id": "later", "ordinal": 2, "definition": {"kind": "operation", "value": {
                    "kind": kind, "value": value}}}]});
            let ctx = Context::testing(&model);
            let ids = BTreeSet::from(["pasted"]);
            let found = named_later(&model["features"][0], &ids, &ctx);
            assert_eq!(found, needed, "{kind} {field} {every}");
        }
    }

    /// Such as the body a paste makes, which a later Combine uses up.
    #[test]
    fn an_import_names_a_body_the_design_uses_up_when_a_later_step_picks_it() {
        const STORED: &str = "test:stored:body#0";
        let source = base_and_edit(true, false, Some(STORED));
        let fusion = |text: String| text.replace("test:design:feature#", "f3d:design:feature#");
        let mut fusion_source = source.clone();
        let wire = dutchman_core::ir_wire::to_value(&source.ir).unwrap();
        *fusion_source.ir = dutchman_core::ir_wire::from_str(&fusion(wire.to_string())).unwrap();
        // Another program, no pick, and a suppressed step that picks it.
        for (of_fusion, picks, suppressed) in [
            (true, true, false),
            (false, true, false),
            (true, false, false),
            (true, true, true),
        ] {
            let picked = of_fusion && picks && !suppressed;
            let (mut model, mut base) = base_then("move_body", &[STORED]);
            model["features"][1]["suppressed"] = json!(suppressed);
            let source = if of_fusion { &fusion_source } else { &source };
            if of_fusion {
                model = serde_json::from_str(&fusion(model.to_string())).unwrap();
                base = serde_json::from_str(&fusion(base.to_string())).unwrap();
            }
            if picks {
                model["features"][1]["definition"]["value"]["value"]["bodies"] =
                    json!({"kind": "historical", "value": {"state": "s", "bodies": [STORED]}});
            }
            let mut ctx = Context::testing(&model);
            ctx.set_source(source);
            // Another body has the name this one would get.
            ctx.generated_bodies.push((
                ("earlier".to_owned(), "other".to_owned()),
                "Body".to_owned(),
            ));
            let mapped = map_bodies(&base, &[STORED], true, &mut ctx).unwrap();
            assert_eq!(mapped["type"], "import");
            let named: Vec<&str> = ctx
                .named_bodies
                .iter()
                .filter(|(id, _)| id == STORED)
                .map(|(_, name)| name.as_str())
                .collect();
            if picked {
                assert_eq!(named.len(), 1);
                assert_ne!(named, ["Body"]);
                assert_eq!(mapped["body_names"], json!(named));
            } else {
                assert!(named.is_empty() && mapped.get("body_names").is_none());
            }
        }
    }

    #[test]
    fn a_silent_step_between_two_states_keeps_the_base_body_where_it_was() {
        assert_eq!(base_before_a_silent("replace_face", true, false), Ok(false));
        assert_eq!(base_before_a_silent("replace_face", false, false), Ok(true));
    }

    /// The inferred state proves no shape, but the finished body is not the one it shows.
    #[test]
    fn a_base_body_an_inferred_state_shows_elsewhere_is_refused() {
        let why = base_before_a_silent("replace_face", true, true).unwrap_err();
        assert!(why.contains("moved faces of its bodies"), "{why}");
        // Where it shows the body in the same place, nothing speaks against the finished one.
        assert_eq!(base_before_a_silent("replace_face", false, true), Ok(true));
    }

    /// A move whose bodies can't be told may move the finished body again, so only a state that
    /// is evidence gives the body to import.
    #[test]
    fn a_base_body_before_a_move_of_unread_bodies_comes_from_a_state_or_not_at_all() {
        for moved in [true, false] {
            assert_eq!(base_before_a_silent("move_body", moved, false), Ok(false));
            let why = base_before_a_silent("move_body", moved, true).unwrap_err();
            assert!(why.contains("stored only as the design ends"), "{why}");
        }
    }

    #[test]
    fn a_move_is_read_from_its_selection_however_it_is_stated() {
        let row = |bodies: Value, copies: u64| {
            json!({"definition": {"kind": "operation", "value": {"kind": "move_body",
                "value": {"copies": copies, "bodies": bodies}}}, "outputs": []})
        };
        let ids = ["body#1"];
        let model = json!({"bodies": [{"id": "body#1"}, {"id": "body#2"}]});
        let ctx = Context::testing(&model);
        let named = json!({"kind": "bodies", "value": ["body#1"]});
        let other = json!({"kind": "bodies", "value": ["body#2"]});
        let held =
            |id: &str| json!({"kind": "historical", "value": {"state": "s", "bodies": [id]}});
        for (bodies, moves, reads) in [
            (named.clone(), true, false),
            (other, false, true),
            (held("body#1"), true, false),
            // The state may know the body by another id, so this can be it.
            (held("state#1"), true, false),
            (json!({"kind": "native"}), true, false),
        ] {
            let row = row(bodies, 0);
            assert_eq!(displaces(&row, &ids, &ctx), moves, "{row}");
            assert_eq!(reads_only(&row, &ids), reads, "{row}");
        }
        // A copy leaves the body it reads where it is.
        assert!(reads_only(&row(named, 1), &ids));
        assert!(reads_only(&row(held("state#1"), 1), &ids));
    }

    #[test]
    fn later_joins_and_cuts_re_apply_and_others_do_not() {
        let row = |kind: &str, op: &str| json!({"kind": kind, "definition": {"kind":"operation", "value": {"kind": kind, "value": {"op": op}}}});
        assert!(reapplies(&row("extrude", "join")));
        assert!(reapplies(&row("revolve", "cut")));
        assert!(reapplies(&row("loft", "intersect")));
        assert!(reapplies(
            &json!({"kind": "hole", "definition": {"kind":"operation", "value": {"kind": "hole", "value": {}}}})
        ));
        assert!(!reapplies(&row("extrude", "new_body")));
        assert!(!reapplies(&row("fillet", "")));
        assert!(!reapplies(&row("move_body", "")));
        assert!(!reapplies(&row("delete_face", "")));
        // A refused later hole re-applies whichever pick was not read; a refused extrude may
        // make a body of its own, so it stays a change nothing is known about.
        for (kind, again) in [("hole", true), ("extrude", false), ("fillet", false)] {
            let later = json!({"id": "l", "name": "Later", "ordinal": 2, "outputs": ["body#1"],
                "definition": {"kind": "operation", "value": {"kind": "native", "value": {
                    "kind": kind, "parameters": {}, "projection_reason": "a pick is unread"}}}});
            let model = json!({"features": [base(1), later]});
            let mut ctx = Context::testing(&model);
            let changes = later_changes(&base(1), &["body#1"], &ctx);
            assert_eq!(changes.len(), 1);
            assert!(!reapplies_to(changes[0], &ctx));
            ctx.stated.insert(
                "l".to_owned(),
                dutchman_core::design_history::StatedFeature {
                    kind: kind.to_owned(),
                    reason: Some("a pick is unread".to_owned()),
                    ..Default::default()
                },
            );
            assert_eq!(reapplies_to(changes[0], &ctx), again, "{kind}");
        }
        // A suppressed later feature, or one making another body, is not a later change.
        let model = json!({"features": [
            base(1),
            {"id": "s", "name": "Move 2", "ordinal": 3, "outputs": ["body#1"], "suppressed": true},
            {"id": "o", "name": "Extrude 1", "ordinal": 4, "outputs": ["body#2"]},
        ]});
        let ctx = Context::testing(&model);
        assert!(later_changes(&base(1), &["body#1"], &ctx).is_empty());
    }
}
