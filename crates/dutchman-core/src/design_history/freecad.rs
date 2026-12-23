//! FreeCAD PartDesign steps, restated in the forms the operation readers already take.
//!
//! cadmpeg states a PartDesign step in the shared design layer, with FreeCAD's own meaning where
//! the two differ: a face picked by its place in the step's input, a draft that pulls along the
//! neutral face's stored surface, a groove through everything, and a Boolean with another Body.
//! Each is restated here before the shared readers see it, and only for features whose id says
//! they come from a FreeCAD document, so no other format changes.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::native::{NativeNamespace, NativeRecord};
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use super::json::{at_input, kind, literal, payload, rows, state_input_after, text, vector, xyz};
use super::parameters::Binder;
use super::sketch::Sketches;
use super::{ops, Plan};

type Projection = Result<(Value, Vec<String>), String>;

/// How the ids cadmpeg gives a FreeCAD document's rows begin.
const PREFIX: &str = "fcstd:";

/// The limit at the farthest face a step meets. Private to this reader and `extent`.
pub(super) const LAST: &str = "fcstd:last";

/// How close to 1 the length of a moved plane's normal must stay.
const RIGID: f64 = 1e-9;

/// How close (as a cosine) two directions must be to be the same.
const PARALLEL: f64 = 1e-12;

/// The least cosine between a slanted pad's direction and its sketch's normal.
const LEAST_COSINE: f64 = 1e-6;

/// Most picks and faces one step is read with.
const MOST: usize = 10_000;

const MANY_USES: &str = "a Boolean with a Body that is not used by this one step alone, or that \
    is rolled back, is not supported yet";

const SLICED_BOOLEAN: &str =
    "a Boolean with another Body in a part of an assembly is not supported yet";

fn is_freecad(id: &str) -> bool {
    id.starts_with(PREFIX)
}

fn operation_of(feature: &Value) -> &Value {
    feature
        .pointer("/definition/operation")
        .unwrap_or(&Value::Null)
}

/// What only the FreeCAD document's own records state.
#[derive(Debug, Default)]
pub(super) struct Records {
    /// `Offset` and `Offset2` of each object whose properties are kept. The reader states
    /// neither for an end at the first face, the last face, or a shape.
    offsets: BTreeMap<String, [f64; 2]>,
    /// The objects in a Body whose geometry the read left out.
    left_out: BTreeSet<String>,
    /// The design is one part cut from an assembly, which keeps no record of which Bodies
    /// the read left out.
    sliced: bool,
}

/// Reads [`Records`]; `bodies` says whether a Boolean takes another Body, which is when one
/// left out matters.
pub(super) fn records(ir: &CadIr, design: &Value, bodies: bool) -> Records {
    let mut records = Records {
        sliced: ir.native.namespace("fcstd").is_none(),
        ..Records::default()
    };
    let Some(native) = super::slice_native::records(ir) else {
        return records;
    };
    let word = |value: Option<Value>| value.and_then(|value| value.as_str().map(str::to_owned));
    for property in arena(native, "properties") {
        let side = match word(property.field("name")).as_deref() {
            Some("Offset") => Some(0),
            Some("Offset2") => Some(1),
            // Every pad and pocket has one, so its object's properties are here.
            Some("Type") => None,
            _ => continue,
        };
        let Some(owner) = word(property.field("owner")) else {
            continue;
        };
        let ends = records.offsets.entry(owner).or_insert([0.0; 2]);
        let values = property.field("values").unwrap_or(Value::Null);
        let stored = values
            .as_array()
            .and_then(|values| {
                values
                    .iter()
                    .find(|value| text(value, "tag") == Some("Float"))
            })
            .and_then(|value| value.pointer("/attributes/value"))
            .and_then(Value::as_str)
            .and_then(|value| value.parse::<f64>().ok())
            .unwrap_or(f64::NAN);
        match (side, ends) {
            (Some(0), [first, _]) => *first = stored,
            (Some(1), [_, second]) => *second = stored,
            _ => {}
        }
    }
    if bodies && !records.sliced {
        records.left_out = in_left_out_bodies(ir, design, native);
    }
    records
}

fn arena<'a>(native: &'a NativeNamespace, name: &str) -> &'a [NativeRecord] {
    native.arenas().get(name).map_or(&[][..], Vec::as_slice)
}

/// The objects listed by each object whose current bodies the model no longer holds: a hidden
/// Body whose geometry the read left out. A read that includes hidden bodies leaves none out.
fn in_left_out_bodies(ir: &CadIr, design: &Value, native: &NativeNamespace) -> BTreeSet<String> {
    let held: BTreeSet<&str> = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .collect();
    let gone: BTreeSet<&str> = rows(design, "scopes")
        .flat_map(|scope| rows(scope, "current"))
        .filter(|state| {
            let mut made = rows(state, "bodies").filter_map(Value::as_str).peekable();
            made.peek().is_some() && made.all(|body| !held.contains(body))
        })
        .filter_map(|state| text(state, "native_ref"))
        .collect();
    let mut inside = BTreeSet::new();
    for property in arena(native, "properties") {
        let field = |name: &str| property.field(name).unwrap_or(Value::Null);
        let owner = field("owner");
        if field("name").as_str() != Some("Group")
            || !owner.as_str().is_some_and(|owner| gone.contains(owner))
        {
            continue;
        }
        if let Some(links) = field("links").as_array() {
            inside.extend(
                links
                    .iter()
                    .filter_map(|link| text(link, "object"))
                    .map(str::to_owned),
            );
        }
    }
    inside
}

/// The Bodies whose results a Boolean step takes as its tools.
fn tool_bodies(operation: &Value) -> Vec<&str> {
    if kind(operation) != Some("combine") {
        return Vec::new();
    }
    operation
        .pointer("/value/tools/picks/value")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|pick| pick.get("target"))
        .filter(|target| kind(target) == Some("container_result"))
        .filter_map(|target| payload(target).as_str())
        .collect()
}

/// The feature ids a container lists itself.
fn feature_members(container: &Value) -> impl Iterator<Item = &str> {
    rows(payload(container), "members")
        .filter(|member| kind(member) == Some("feature"))
        .filter_map(|member| payload(member).as_str())
}

/// A design in which each Body that one Boolean step uses runs just before that step, and the
/// Body every feature belongs to, with the Bodies that were moved. `None` when none was.
///
/// FreeCAD lists the Bodies side by side, and the Boolean names the other Body's result. A Body
/// that is used once and complete has only one place in the order: before its use.
pub(super) fn nest_used_bodies(
    design: &Value,
) -> Option<(Value, BTreeMap<String, String>, BTreeSet<String>)> {
    let mut uses: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for feature in rows(design, "features") {
        let Some(id) = text(feature, "id").filter(|id| is_freecad(id)) else {
            continue;
        };
        if feature.get("suppressed").and_then(literal) == Some(&Value::Bool(true)) {
            continue;
        }
        for tool in tool_bodies(operation_of(feature)) {
            uses.entry(tool).or_default().push(id);
        }
    }
    if uses.is_empty() {
        return None;
    }
    let containers: BTreeMap<&str, &Value> = rows(design, "containers")
        .filter_map(|container| Some((text(payload(container), "id")?, container)))
        .collect();
    let whole_body = |id: &str| {
        containers.get(id).is_some_and(|container| {
            let value = payload(container);
            kind(container) == Some("ordered")
                && text(value, "kind") == Some("body")
                && value.pointer("/rollback/kind").and_then(Value::as_str) == Some("end")
        })
    };
    let home = |feature: &str| {
        containers
            .iter()
            .find(|(_, container)| feature_members(container).any(|id| id == feature))
            .map(|(id, _)| *id)
    };
    let is_root = |id: &str| {
        rows(design, "scopes")
            .flat_map(|scope| rows(scope, "roots"))
            .any(|root| root.as_str() == Some(id))
    };
    // (the Body used, the Body using it, the Boolean)
    let mut moves: Vec<(String, String, String)> = Vec::new();
    for (&tool, users) in &uses {
        let [user] = users.as_slice() else {
            continue;
        };
        let Some(consumer) = home(user) else {
            continue;
        };
        if tool != consumer && whole_body(tool) && whole_body(consumer) && is_root(tool) {
            moves.push((tool.to_owned(), consumer.to_owned(), (*user).to_owned()));
        }
    }
    // Two Bodies that use each other have no order; leave the design as it is stated.
    let next = |id: &str| {
        moves
            .iter()
            .find(|(tool, _, _)| tool == id)
            .map(|(_, consumer, _)| consumer.as_str())
    };
    for (tool, _, _) in &moves {
        let mut at = tool.as_str();
        for _ in 0..=moves.len() {
            match next(at) {
                Some(consumer) if consumer == tool => return None,
                Some(consumer) => at = consumer,
                None => break,
            }
        }
    }
    if moves.is_empty() {
        return None;
    }
    // Once a second Body stays beside the result, a step of any Body could reach it.
    let bodies: BTreeMap<String, String> = containers
        .iter()
        .filter(|(_, container)| {
            kind(container) == Some("ordered") && text(payload(container), "kind") == Some("body")
        })
        .flat_map(|(&body, &container)| {
            feature_members(container).map(move |feature| (feature.to_owned(), body.to_owned()))
        })
        .collect();
    // The whole order now belongs to the Body left at the root, and so does the component.
    let component = |body: &str| {
        let mut at = body;
        while let Some(consumer) = next(at) {
            at = consumer;
        }
        let first = containers
            .get(at)
            .and_then(|container| feature_members(container).next())?;
        rows(design, "features")
            .find(|feature| text(feature, "id") == Some(first))?
            .get("component")
            .cloned()
    };
    let components: BTreeMap<&str, Option<Value>> = moves
        .iter()
        .map(|(tool, _, _)| (tool.as_str(), component(tool.as_str())))
        .collect();
    let mut nested = design.clone();
    for scope in nested
        .get_mut("scopes")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if let Some(roots) = scope.get_mut("roots").and_then(Value::as_array_mut) {
            roots.retain(|root| {
                !moves
                    .iter()
                    .any(|(tool, _, _)| root.as_str() == Some(tool.as_str()))
            });
        }
    }
    for container in nested
        .get_mut("containers")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        let Some(members) = container
            .pointer_mut("/value/members")
            .and_then(Value::as_array_mut)
        else {
            continue;
        };
        for (tool, _, user) in &moves {
            let at = members.iter().position(|member| {
                kind(member) == Some("feature") && payload(member).as_str() == Some(user.as_str())
            });
            if let Some(at) = at {
                members.insert(at, json!({"kind": "container", "value": tool}));
            }
        }
    }
    for feature in nested
        .get_mut("features")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        let component = text(feature, "id")
            .and_then(|id| bodies.get(id))
            .and_then(|body| components.get(body.as_str()))
            .cloned()
            .flatten();
        if let (Some(component), Some(fields)) = (component, feature.as_object_mut()) {
            fields.insert("component".to_owned(), component);
        }
    }
    let moved = moves.iter().map(|(tool, _, _)| tool.clone()).collect();
    Some((nested, bodies, moved))
}

/// Restates what only the features' stored input states can settle: which face a limit or a
/// draft picks, and which way a draft pulls. A step left unsettled is refused with its reason.
pub(super) fn settle(plan: &mut Plan, records: &Records) {
    plan.left_out = plan
        .features
        .iter()
        .filter(|(_, feature)| {
            text(feature, "native_ref").is_some_and(|object| records.left_out.contains(object))
        })
        .map(|(id, _)| id.clone())
        .collect();
    for state in &mut plan.input_topologies {
        if text(state, "input_of").is_some_and(is_freecad) {
            place_planes(state);
        }
    }
    let mut settled = Vec::new();
    for (id, feature) in plan.features.iter().filter(|(id, _)| is_freecad(id)) {
        let operation = operation_of(feature);
        let restated = match kind(operation) {
            Some("extrude") => limits(operation, id, plan, records),
            Some("revolve") => Ok(full_turn(operation)),
            Some("draft") => draft(operation, id, plan),
            // Without that record a Boolean could keep a tool Body that the file consumes.
            Some("combine") if records.sliced && !tool_bodies(operation).is_empty() => {
                Err(SLICED_BOOLEAN.to_owned())
            }
            _ => continue,
        };
        settled.push((id.clone(), restated));
    }
    for (id, restated) in settled {
        match restated {
            Ok(None) => {}
            Ok(Some(operation)) => {
                if let Some(stated) = plan
                    .features
                    .get_mut(&id)
                    .and_then(|feature| feature.pointer_mut("/definition/operation"))
                {
                    *stated = operation;
                }
            }
            Err(reason) => {
                plan.order.refusals.entry(id).or_insert(reason);
            }
        }
    }
}

/// The row of a step the shared readers have no form for, or `None` when they read it.
pub(super) fn project(
    operation: &Value,
    feature: &str,
    plan: &Plan,
    sketches: &Sketches<'_>,
    binder: &Binder<'_>,
) -> Option<Projection> {
    if !is_freecad(feature) {
        return None;
    }
    match kind(operation) {
        Some("combine") => {
            let tools = tool_bodies(operation);
            (!tools.is_empty()).then(|| combine(payload(operation), &tools, feature, plan))
        }
        Some("extrude") => slanted(operation, feature, plan, sketches, binder).transpose(),
        Some("primitive") => primitive(operation, feature, plan, sketches, binder).transpose(),
        _ => None,
    }
}

/// A Boolean of the Body it is in with other Bodies.
///
/// A used Body whose geometry the model holds is part of the final design, so the tools stay. A
/// hidden one that the read left out is not: the Boolean consumes it.
fn combine(value: &Value, tools: &[&str], feature: &str, plan: &Plan) -> Projection {
    ops::refuse_stated(
        value,
        &[
            "target",
            "tools",
            "op",
            "tools_after",
            "native_options",
            "source_settings",
        ],
        &[],
    )?;
    let picks = value
        .pointer("/tools/picks/value")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    if picks != tools.len() {
        return Err("a Boolean with tools that are not all Bodies is not supported yet".to_owned());
    }
    let own = plan.bodies.get(feature).ok_or(MANY_USES)?;
    let earlier = |body: &str| {
        let position = plan.positions.get(feature);
        let mut last: Option<&usize> = None;
        for (id, _) in plan.bodies.iter().filter(|(_, held)| *held == body) {
            last = last.max(plan.positions.get(id));
        }
        last.is_some() && last < position
    };
    if !tools
        .iter()
        .all(|&tool| tool != own.as_str() && plan.moved.contains(tool) && earlier(tool))
    {
        return Err(MANY_USES.to_owned());
    }
    let target = value
        .pointer("/target/picks/value")
        .and_then(Value::as_array)
        .map(Vec::as_slice);
    let target = match target {
        Some([pick]) => pick.get("target").unwrap_or(&Value::Null),
        _ => return Err("its Boolean target is not one step's result".to_owned()),
    };
    let base = payload(target)
        .as_str()
        .filter(|_| kind(target) == Some("feature_result"))
        .ok_or("its Boolean target is not one step's result")?;
    if plan.bodies.get(base) != Some(own) {
        return Err("a Boolean on another Body's result is not supported yet".to_owned());
    }
    let op = match value.get("op").and_then(kind) {
        Some(op @ ("join" | "cut" | "intersect")) => op,
        _ => return Err("its boolean operation is not supported yet".to_owned()),
    };
    if op == "intersect" && tools.len() > 1 {
        return Err(
            "a Boolean that keeps what several Bodies have in common is not supported yet"
                .to_owned(),
        );
    }
    let left_out = |body: &str| {
        plan.bodies
            .iter()
            .any(|(id, held)| held == body && plan.left_out.contains(id))
    };
    let consumed = tools.iter().filter(|&&tool| left_out(tool)).count();
    if consumed > 0 && consumed != tools.len() {
        return Err("a Boolean with both hidden and shown Bodies is not supported yet".to_owned());
    }
    Ok((
        json!({"kind": "combine", "value": {
            "operands": {
                "target": {"kind": "containers", "value": [own]},
                "tools": {"kind": "containers", "value": tools},
            },
            "op": op,
            "keep_tools": consumed == 0,
        }}),
        vec![base.to_owned()],
    ))
}

/// A pad or pocket along a direction of its own that is not square to its sketch, as its
/// ordinary row with the whole travel beside it. `None` for every other direction.
fn slanted(
    operation: &Value,
    feature: &str,
    plan: &Plan,
    sketches: &Sketches<'_>,
    binder: &Binder<'_>,
) -> Result<Option<(Value, Vec<String>)>, String> {
    let value = payload(operation);
    let Some(direction) = value
        .get("direction")
        .filter(|direction| kind(direction) == Some("along"))
    else {
        return Ok(None);
    };
    // What is unresolved here is refused by the shared reader, with its own reason.
    let Some(way) = direction
        .pointer("/direction/resolved")
        .and_then(vector)
        .and_then(unit)
    else {
        return Ok(None);
    };
    let Some(normal) = ops::profile(value.get("profile"), feature, plan, sketches)
        .ok()
        .and_then(|(sketch, _)| sketches.normal(sketch))
        .and_then(unit)
    else {
        return Ok(None);
    };
    let cosine = dot(way, normal);
    if cosine.abs() >= 1.0 - PARALLEL {
        return Ok(None);
    }
    if cosine.abs() < LEAST_COSINE {
        return Err("a pad or pocket along its own sketch plane is not supported yet".to_owned());
    }
    let along_normal = match direction.get("lengths_along_normal").and_then(literal) {
        Some(Value::Bool(state)) => *state,
        _ => {
            return Err(
                "its length is not stated as along its direction or square to its sketch"
                    .to_owned(),
            )
        }
    };
    let mut square = operation.clone();
    if let Some(fields) = square.get_mut("value").and_then(Value::as_object_mut) {
        fields.insert(
            "direction".to_owned(),
            json!({"kind": "profile_normal", "reversed": {"kind": "literal", "value": false}}),
        );
    }
    let (mut row, dependencies) = ops::project(&square, feature, plan, sketches, binder)?;
    let length = row
        .pointer("/value/extent/side/termination")
        .filter(|termination| kind(termination) == Some("blind"))
        .and_then(|termination| termination.get("length"))
        .and_then(Value::as_f64)
        .filter(|_| {
            row.pointer("/value/extent/kind").and_then(Value::as_str) == Some("one_sided")
                && row.pointer("/value/extent/side/draft").is_none()
                && row.pointer("/value/start/kind").and_then(Value::as_str) == Some("profile_plane")
                && row.pointer("/value/solid").and_then(Value::as_bool) != Some(false)
        })
        .ok_or(
            "a slanted pad or pocket is supported only from its sketch, with one length and no taper",
        )?;
    let against = row.pointer("/value/direction/kind").and_then(Value::as_str)
        == Some("reversed_profile_normal");
    let scale = length / if along_normal { cosine.abs() } else { 1.0 };
    let scale = if against { -scale } else { scale };
    let travel = way.map(|part| part * scale);
    if let Some(fields) = row.get_mut("value").and_then(Value::as_object_mut) {
        fields.insert("travel".to_owned(), xyz(travel));
    }
    Ok(Some((row, dependencies)))
}

/// A primitive SolidCraft has no feature for, stated by its own dimensions so the writer can
/// draw it. `None` when the shared reader and writer take it.
fn primitive(
    operation: &Value,
    feature: &str,
    plan: &Plan,
    sketches: &Sketches<'_>,
    binder: &Binder<'_>,
) -> Result<Option<(Value, Vec<String>)>, String> {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};

    let value = payload(operation);
    let Some(shape) = value.get("shape") else {
        return Ok(None);
    };
    let Some(label) = kind(shape) else {
        return Ok(None);
    };
    let body = payload(shape);
    if matches!(label, "cylinder" | "prism") {
        for option in ["native_options", "source_settings"] {
            for key in ["fcstd:FirstAngle", "fcstd:SecondAngle"] {
                let Some(angle) = value.get(option).and_then(|options| options.get(key)) else {
                    continue;
                };
                if binder.number(payload(angle)) != Ok(0.0) {
                    return Err(format!(
                        "a {label} that leans by its first or second angle is not supported yet"
                    ));
                }
            }
        }
    }
    let number = |key: &str| -> Result<f64, String> {
        binder.number(
            body.get(key)
                .ok_or_else(|| format!("its {key} is not stated"))?,
        )
    };
    let list = |key: &str, length: usize| -> Result<Vec<f64>, String> {
        body.get(key)
            .and_then(Value::as_array)
            .filter(|values| values.len() == length)
            .ok_or_else(|| format!("its {key} are not stated"))?
            .iter()
            .map(|dimension| match kind(dimension) {
                Some("radius") => binder.number(payload(dimension)),
                Some("diameter") => Ok(binder.number(payload(dimension))? / 2.0),
                _ => binder.number(dimension),
            })
            .collect()
    };
    let radius = || -> Result<f64, String> {
        let radius = body.get("radius").ok_or("its radius is not stated")?;
        let amount = binder.number(payload(radius))?;
        match kind(radius) {
            Some("radius") => Ok(amount),
            Some("diameter") => Ok(amount / 2.0),
            _ => Err("its radius is not stated".to_owned()),
        }
    };
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
    // The turn about the axis, and the band of latitudes; a shape that states neither is whole.
    let turn = |key: &str| -> Result<f64, String> {
        match body.get(key) {
            Some(angle) => binder.number(angle),
            None => Ok(TAU),
        }
    };
    let band = |whole: f64| -> Result<(f64, f64), String> {
        if body.get("latitudes").is_none() {
            return Ok((-whole, whole));
        }
        match list("latitudes", 2)?.as_slice() {
            [low, high] => Ok((*low, *high)),
            _ => Err("its latitudes are not stated".to_owned()),
        }
    };
    let project = |shape: Value| {
        let mut placed = operation.clone();
        if let Some(fields) = placed.get_mut("value").and_then(Value::as_object_mut) {
            fields.insert("shape".to_owned(), shape);
        }
        ops::project(&placed, feature, plan, sketches, binder)
    };
    // The envelope (placement, result, options) reads the same for every shape. A cylinder's
    // row is the one that keeps its whole placement.
    let one = json!({"kind": "literal", "value": 1.0});
    let (mut row, dependencies) = project(json!({"kind": "cylinder", "value": {
        "radius": {"kind": "radius", "value": one}, "height": one,
        "angle": {"kind": "literal", "value": TAU},
    }}))?;
    let axis = |index: usize| -> Option<[f64; 3]> {
        let placement = row.pointer("/value/placement")?.as_array()?;
        let mut parts = placement
            .iter()
            .map(|line| line.as_array()?.get(index)?.as_f64());
        Some([parts.next()??, parts.next()??, parts.next()??])
    };
    let on_model_axis =
        |direction: [f64; 3]| direction.iter().any(|part| part.abs() >= 1.0 - RIGID);
    let whole = |keys: &[&str]| {
        let mut shape = shape.clone();
        if let Some(fields) = shape.get_mut("value").and_then(Value::as_object_mut) {
            for key in keys {
                fields.remove(*key);
            }
        }
        project(shape).map(Some)
    };
    let solid = match label {
        "box" => {
            if (0..3).all(|index| axis(index).is_some_and(on_model_axis)) {
                return Ok(None);
            }
            json!({"kind": "box", "size": list("size", 3)?})
        }
        "prism" => {
            json!({"kind": "prism", "sides": number("sides")?,
                "radius": number("circumradius")?, "height": number("height")?})
        }
        "cylinder" | "cone" => {
            let angle = turn("angle")?;
            if near(angle, TAU) {
                return Ok(None);
            }
            if label == "cylinder" {
                json!({"kind": "cylinder", "radius": radius()?, "height": number("height")?,
                    "angle": angle})
            } else {
                json!({"kind": "cone", "radii": list("radii", 2)?, "height": number("height")?,
                    "angle": angle})
            }
        }
        "sphere" => {
            let (low, high) = band(FRAC_PI_2)?;
            let longitude = turn("longitude")?;
            if near(low, -FRAC_PI_2) && near(high, FRAC_PI_2) && near(longitude, TAU) {
                return whole(&["latitudes", "longitude"]);
            }
            json!({"kind": "sphere", "radius": radius()?, "latitudes": [low, high],
                "longitude": longitude})
        }
        "ellipsoid" => {
            let (low, high) = band(FRAC_PI_2)?;
            let radii = list("radii", 3)?;
            let [x, y, z] = radii.as_slice() else {
                return Err("its radii are not stated".to_owned());
            };
            // FreeCAD reads a second equatorial radius of zero as equal to the first.
            if *y != 0.0 && !near(*x, *y) {
                return Err(
                    "an ellipsoid with three different radii is not supported yet".to_owned(),
                );
            }
            json!({"kind": "ellipsoid", "radii": [x, z], "latitudes": [low, high],
                "longitude": turn("longitude")?})
        }
        "torus" => {
            let (low, high) = band(PI)?;
            let longitude = turn("longitude")?;
            let full_tube = near(high - low, TAU);
            if full_tube
                && near(longitude, TAU)
                && axis(2).is_some_and(|z| {
                    let [_, _, up] = z;
                    up.abs() >= 1.0 - RIGID
                })
            {
                return whole(&["latitudes", "longitude"]);
            }
            json!({"kind": "torus", "radii": list("radii", 2)?, "latitudes": [low, high],
                "longitude": longitude})
        }
        "wedge" => {
            json!({"kind": "wedge", "y": list("y", 2)?, "base": list("base", 4)?,
                "top": list("top", 4)?})
        }
        _ => return Ok(None),
    };
    let mut solid = solid;
    if let Some(fields) = solid.as_object_mut() {
        // Tells the writer to draw it, apart from the primitives it writes as such.
        fields.insert("drawn".to_owned(), json!(true));
    }
    if let Some(fields) = row.get_mut("value").and_then(Value::as_object_mut) {
        fields.insert("solid".to_owned(), solid);
    }
    Ok(Some((row, dependencies)))
}

/// Limits as the extrude reader takes them: a picked face by its identity in the step's input,
/// and the farthest face under this reader's own name.
fn limits(
    operation: &Value,
    id: &str,
    plan: &Plan,
    records: &Records,
) -> Result<Option<Value>, String> {
    let mut out = operation.clone();
    let mut changed = false;
    for end in ["start", "end"] {
        let Some(limit) = out.pointer_mut(&format!("/value/span/{end}")) else {
            continue;
        };
        let unstated = match kind(limit) {
            Some("next" | "last") => true,
            Some("to_geometry") => limit.pointer("/value/offset").is_none_or(Value::is_null),
            _ => false,
        };
        if unstated {
            // The second side of two is the span's start, and reads `Offset2`.
            no_offset(id, plan, records, usize::from(end == "start"))?;
        }
        match kind(limit) {
            Some("last") => {
                *limit = json!({"kind": LAST});
                changed = true;
            }
            Some("to_geometry") => {
                let Some(target) = limit
                    .pointer_mut("/value/target")
                    .filter(|target| picks_faces(target))
                else {
                    continue;
                };
                let picks: Vec<Value> = faces(target, id, plan, "the face it ends at")?
                    .into_iter()
                    .map(|face| {
                        json!({"target": {"kind": "native"},
                            "resolved": [{"kind": "face", "value": face}]})
                    })
                    .collect();
                *target = json!({"at": {"kind": "input"},
                    "picks": {"kind": "named", "value": picks}});
                changed = true;
            }
            _ => {}
        }
    }
    Ok(changed.then_some(out))
}

/// Refuses an end the reader states without an offset unless the document says it has none.
/// FreeCAD applies `Offset` to every end at a face or a shape.
fn no_offset(id: &str, plan: &Plan, records: &Records, side: usize) -> Result<(), String> {
    let offset = plan
        .features
        .get(id)
        .and_then(|feature| text(feature, "native_ref"))
        .and_then(|object| records.offsets.get(object))
        .and_then(|ends| ends.get(side).copied());
    match offset {
        Some(offset) if offset == 0.0 => Ok(()),
        Some(offset) if offset.is_finite() => Err(format!(
            "its end is offset by {offset} mm, which the reader does not state; this is not \
             supported yet"
        )),
        _ => Err("whether its end is offset is not stated; this is not supported yet".to_owned()),
    }
}

/// A cut through everything about an axis is a cut all the way round.
fn full_turn(operation: &Value) -> Option<Value> {
    let span = operation.pointer("/value/span")?;
    let ends = [span.get("start")?, span.get("end")?].map(kind);
    let through = matches!(
        ends,
        [Some("at_origin"), Some("through_all")] | [Some("through_all"), Some("at_origin")]
    );
    let cut = operation
        .pointer("/value/output/boolean/op/kind")
        .and_then(Value::as_str)
        == Some("cut");
    if !through || !cut {
        return None;
    }
    let mut out = operation.clone();
    *out.pointer_mut("/value/span")? = json!({"kind": "between", "start": {"kind": "at_origin"},
        "end": {"kind": "amount",
            "value": {"kind": "literal", "value": std::f64::consts::TAU}}});
    Some(out)
}

/// A draft whose picks are faces of its input and whose pull is a resolved direction.
///
/// FreeCAD pulls along the neutral face's stored surface normal, whichever side of it the
/// material is on, and `Reversed` turns the pull over.
fn draft(operation: &Value, id: &str, plan: &Plan) -> Result<Option<Value>, String> {
    const OWN_PULL: &str = "a draft with a pull direction of its own is not supported yet";
    let value = payload(operation);
    let mut out = operation.clone();
    for set in out
        .pointer_mut("/value/sets")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if let Some(selection) = set.get_mut("faces") {
            let picks: Vec<Value> = faces(selection, id, plan, "a face it drafts")?
                .into_iter()
                .map(|face| json!({"target": {"kind": "face", "value": face}}))
                .collect();
            *selection =
                json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": picks}});
        }
    }
    let neutral = value
        .get("neutral")
        .ok_or("its neutral plane is not given")?;
    let pull = value
        .get("pull")
        .ok_or("its draft direction is not resolved")?;
    let only_input = |construction: &Value| -> Option<Value> {
        match construction.get("inputs")?.as_array()?.as_slice() {
            [input] => Some(input.clone()),
            _ => None,
        }
    };
    let (Some(plane), Some(direction)) = (only_input(neutral), only_input(pull)) else {
        return Err(OWN_PULL.to_owned());
    };
    let perpendicular = direction.pointer("/role/subject").and_then(Value::as_str) == Some("whole")
        && direction
            .pointer("/role/relation/kind")
            .and_then(Value::as_str)
            == Some("perpendicular");
    if !perpendicular || direction.get("reference") != plane.get("reference") {
        return Err(OWN_PULL.to_owned());
    }
    let mut reversed = false;
    for step in rows(pull, "after") {
        match (kind(step), literal(payload(step))) {
            (Some("flip"), Some(Value::Bool(state))) => reversed ^= *state,
            _ => return Err("its draft direction is not resolved".to_owned()),
        }
    }
    let selection = plane
        .pointer("/reference/value")
        .filter(|_| plane.pointer("/reference/kind").and_then(Value::as_str) == Some("picks"))
        .ok_or("only fixed-plane drafts are supported yet")?;
    let fields = out
        .get_mut("value")
        .and_then(Value::as_object_mut)
        .ok_or("its draft is malformed")?;
    if let Some(datum) = picked_datum(selection) {
        if plan.positions.get(datum).is_none_or(|before| {
            plan.positions
                .get(id)
                .is_none_or(|current| before >= current)
        }) {
            return Err("its neutral plane is not an earlier datum plane".to_owned());
        }
        let part = |key: &str| {
            neutral
                .get("resolved")
                .and_then(|frame| frame.get(key))
                .and_then(vector)
                .ok_or("its neutral plane is not resolved")
        };
        let normal = unit(part("normal")?).ok_or("its neutral plane is not resolved")?;
        fields.insert(
            "neutral".to_owned(),
            json!({"datum": {"origin": xyz(part("origin")?), "normal": xyz(normal),
                "reversed": reversed}}),
        );
        fields.remove("pull");
        return Ok(Some(out));
    }
    let neutral = match faces(selection, id, plan, "its neutral face")?.as_slice() {
        [face] => face.clone(),
        _ => {
            return Err(
                "a neutral plane named by more than one face is not supported yet".to_owned(),
            )
        }
    };
    let normal = input_state(id, plan)?
        .get("face_geometry")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|row| text(row, "face") == Some(neutral.as_str()))
        .and_then(|row| row.get("surface"))
        .ok_or("its neutral face's side is not stated by its input topology")?;
    if kind(normal) != Some("plane") {
        return Err("a neutral face that is not planar is not supported yet".to_owned());
    }
    let normal = normal
        .get("normal")
        .and_then(vector)
        .ok_or("its draft direction is not resolved")?;
    let normal = if reversed {
        normal.map(|part| -part)
    } else {
        normal
    };
    let picked = json!({"reference": {"kind": "picks", "value": {"at": {"kind": "input"},
        "picks": {"kind": "named",
            "value": [{"target": {"kind": "face", "value": neutral}}]}}}});
    fields.insert("neutral".to_owned(), json!({"inputs": [picked]}));
    fields.insert(
        "pull".to_owned(),
        json!({"inputs": [picked], "resolved": xyz(normal)}),
    );
    Ok(Some(out))
}

/// The row of a draft from a datum plane, whose faces and angle the draft reader has read.
pub(super) fn datum_draft(operation: &Value, faces: Value, angle: f64) -> Option<Value> {
    let datum = operation.pointer("/neutral/datum")?;
    let reversed = datum.get("reversed")?.as_bool()?;
    Some(
        json!({"faces": faces, "angle": angle, "outward": reversed ^ (angle < 0.0),
            "anchor": {"kind": "neutral_plane", "plane": {"kind": "frame", "value": {
                "origin": datum.get("origin")?, "normal": datum.get("normal")?}}}}),
    )
}

fn picked_datum(selection: &Value) -> Option<&str> {
    match selection.pointer("/picks/value")?.as_array()?.as_slice() {
        [pick] => {
            let target = pick.get("target")?;
            (kind(target) == Some("datum"))
                .then(|| text(payload(target), "feature"))
                .flatten()
        }
        _ => None,
    }
}

/// Whether a selection names its members only in FreeCAD's words (`Face4` of a step).
fn picks_faces(selection: &Value) -> bool {
    selection
        .pointer("/picks/value")
        .and_then(Value::as_array)
        .is_some_and(|picks| {
            !picks.is_empty()
                && picks
                    .iter()
                    .all(|pick| pick.get("target").and_then(kind) == Some("native"))
        })
}

fn input_state<'a>(id: &str, plan: &'a Plan) -> Result<&'a Value, String> {
    let mut states = plan
        .input_topologies
        .iter()
        .filter(|state| text(state, "input_of") == Some(id));
    let state = states.next().ok_or("the model before it is not stated")?;
    if states.next().is_some() {
        return Err("the model before it is stated more than once".to_owned());
    }
    Ok(state)
}

/// The faces of the step's input that a selection names: by the identity the reader resolved,
/// else by the one input face lying on the surface it saw.
fn faces(selection: &Value, id: &str, plan: &Plan, what: &str) -> Result<Vec<String>, String> {
    ops::refuse_stated(selection, &["at", "picks", "native"], &[])?;
    let state = input_state(id, plan)?;
    if !selection
        .get("at")
        .is_some_and(|at| at_input(at, state_input_after(state)))
    {
        return Err(format!("{what} is not picked on the model just before it"));
    }
    let picks = selection
        .pointer("/picks/value")
        .and_then(Value::as_array)
        .filter(|picks| {
            selection.pointer("/picks/kind").and_then(Value::as_str) == Some("named")
                && !picks.is_empty()
                && picks.len() <= MOST
        })
        .ok_or_else(|| format!("{what} is not stated"))?;
    let held = |face: &str| rows(state, "faces").any(|row| row.as_str() == Some(face));
    let mut out: Vec<String> = Vec::new();
    for pick in picks {
        ops::refuse_stated(pick, &["target", "resolved", "witness", "native"], &[])?;
        let resolved = match pick.get("resolved").and_then(Value::as_array) {
            Some(faces) => match faces.as_slice() {
                [face] if kind(face) == Some("face") => payload(face).as_str(),
                _ => return Err(format!("{what} is not one face of the model before it")),
            },
            None => None,
        };
        let face = match resolved.filter(|face| held(face)) {
            Some(face) => face,
            None => {
                // The source's own name for the face (`Face4`) is no identity in the stored
                // model, so without either of these there is nothing to go by.
                let surface = pick.pointer("/witness/surface").ok_or_else(|| {
                    format!("{what} is named in the file, but not matched to a face of the model before it; this is not supported yet")
                })?;
                let mut matches = rows(state, "face_geometry")
                    .filter(|row| row.get("surface") == Some(surface))
                    .filter_map(|row| text(row, "face"))
                    .filter(|face| held(face));
                let face = matches.next().ok_or_else(|| {
                    format!("{what} does not lie on a face of the model before it")
                })?;
                if matches.next().is_some() {
                    return Err(format!(
                        "{what} could be any of several faces of the model before it; this is not supported yet"
                    ));
                }
                face
            }
        };
        if out.iter().any(|known| known == face) {
            return Err(format!("{what} is picked twice"));
        }
        out.push(face.to_owned());
    }
    Ok(out)
}

/// States every moved plane of a stored state where it is, as an unmoved plane.
fn place_planes(state: &mut Value) {
    for row in state
        .get_mut("face_geometry")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if let Some(surface) = row.get_mut("surface") {
            if let Some(placed) = placed_plane(surface) {
                *surface = placed;
            }
        }
    }
}

fn placed_plane(surface: &Value) -> Option<Value> {
    if kind(surface) != Some("transformed") {
        return None;
    }
    let basis = surface
        .get("basis")
        .filter(|basis| kind(basis) == Some("plane"))?;
    let mut transform = [[0.0f64; 4]; 3];
    let lines = surface
        .get("transform")?
        .as_array()
        .filter(|lines| lines.len() == 3)?;
    for (line, stated) in transform.iter_mut().zip(lines) {
        let stated = stated.as_array().filter(|line| line.len() == 4)?;
        for (cell, stated) in line.iter_mut().zip(stated) {
            *cell = stated.as_f64().filter(|value| value.is_finite())?;
        }
    }
    let turned = |v: [f64; 3]| transform.map(|[a, b, c, _]| dot([a, b, c], v));
    let part = |key: &str| basis.get(key).and_then(vector);
    let [x, y, z] = turned(part("origin")?);
    let [tx, ty, tz] = transform.map(|[_, _, _, t]| t);
    let (normal, u_axis) = (turned(part("normal")?), turned(part("u_axis")?));
    // A scaled plane has no unit axes and is left as it is stated.
    if [normal, u_axis]
        .iter()
        .any(|axis| (dot(*axis, *axis) - 1.0).abs() > RIGID)
    {
        return None;
    }
    Some(
        json!({"kind": "plane", "origin": xyz([x + tx, y + ty, z + tz]),
            "normal": xyz(normal), "u_axis": xyz(u_axis)}),
    )
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    let length = dot(v, v).sqrt();
    (length.is_finite() && length > 0.0).then(|| v.map(|part| part / length))
}

#[cfg(test)]
mod tests;
