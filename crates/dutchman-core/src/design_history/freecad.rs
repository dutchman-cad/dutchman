//! FreeCAD PartDesign steps, restated in the forms the operation readers already take.
//!
//! cadmpeg states a PartDesign step in the shared design layer, with FreeCAD's own meaning where
//! the two differ: a face picked by its place in the step's input, a draft that pulls along the
//! neutral face's stored surface, a groove through everything, and a Boolean with another Body.
//! Each is restated here before the shared readers see it, and only for features whose id says
//! they come from a FreeCAD document, so no other format changes.

use std::collections::BTreeMap;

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

/// How far apart (mm) two ends of a path may be and still meet.
const MEET: f64 = 1e-6;

/// How close to 1 the length of a moved plane's normal must stay.
const RIGID: f64 = 1e-9;

/// How close (as a cosine) two directions must be to be the same.
const PARALLEL: f64 = 1e-12;

/// The least cosine between a slanted pad's direction and its sketch's normal.
const LEAST_COSINE: f64 = 1e-6;

/// Most picks, faces, and curves one step is read with.
const MOST: usize = 10_000;

const MANY_USES: &str = "a Boolean with a Body that is not used by this one step alone, or that \
    is rolled back, is not supported yet";

fn is_freecad(id: &str) -> bool {
    id.starts_with(PREFIX)
}

fn operation_of(feature: &Value) -> &Value {
    feature
        .pointer("/definition/operation")
        .unwrap_or(&Value::Null)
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
/// Body every feature belongs to. `None` when no Boolean takes another Body.
///
/// FreeCAD lists the Bodies side by side, and the Boolean names the other Body's result. A Body
/// that is used once and complete has only one place in the order: before its use.
pub(super) fn nest_used_bodies(design: &Value) -> Option<(Value, BTreeMap<String, String>)> {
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
    let mut bodies = BTreeMap::new();
    for (tool, consumer, _) in &moves {
        for body in [tool, consumer] {
            if let Some(container) = containers.get(body.as_str()) {
                for feature in feature_members(container) {
                    bodies.insert(feature.to_owned(), body.clone());
                }
            }
        }
    }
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
    Some((nested, bodies))
}

/// Restates what only the features' stored input states can settle: which face a limit or a
/// draft picks, and which way a draft pulls. A step left unsettled is refused with its reason.
pub(super) fn settle(plan: &mut Plan) {
    for state in &mut plan.input_topologies {
        if text(state, "input_of").is_some_and(is_freecad) {
            place_planes(state);
        }
    }
    let mut settled = Vec::new();
    for (id, feature) in plan.features.iter().filter(|(id, _)| is_freecad(id)) {
        let operation = operation_of(feature);
        let restated = match kind(operation) {
            Some("extrude") => limits(operation, id, plan),
            Some("revolve") => Ok(full_turn(operation)),
            Some("draft") => draft(operation, id, plan),
            Some("sweep") => path(operation, plan),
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
/// FreeCAD hides a used Body but keeps it, so the document's final model still holds it: the
/// tools stay.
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
        .all(|&tool| tool != own.as_str() && earlier(tool))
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
    Ok((
        json!({"kind": "combine", "value": {
            "operands": {
                "target": {"kind": "containers", "value": [own]},
                "tools": {"kind": "containers", "value": tools},
            },
            "op": op,
            "keep_tools": true,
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
fn limits(operation: &Value, id: &str, plan: &Plan) -> Result<Option<Value>, String> {
    let mut out = operation.clone();
    let mut changed = false;
    for end in ["start", "end"] {
        let Some(limit) = out.pointer_mut(&format!("/value/span/{end}")) else {
            continue;
        };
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

/// A path whose curves are named in the order they are travelled. `None` when it already is,
/// or when its curves are not lines and arcs that make one chain.
fn path(operation: &Value, plan: &Plan) -> Result<Option<Value>, String> {
    let mut out = operation.clone();
    let Some(path) = out.pointer_mut("/value/path") else {
        return Ok(None);
    };
    // Which property held the path is provenance; the picks say what it is.
    let named = path
        .as_object_mut()
        .is_some_and(|fields| fields.remove("native").is_some());
    let curves = match path.pointer("/picks/value").and_then(Value::as_array) {
        Some(picks) => match picks.as_slice() {
            [pick] if pick.pointer("/target/kind").and_then(Value::as_str) == Some("sketch") => {
                pick.pointer("/target/value")
                    .and_then(Value::as_str)
                    .and_then(|sketch| chain(sketch, plan))
            }
            picks if picks_faces(path) => Some(
                picks
                    .iter()
                    .map(|pick| sketch_edge(pick, plan))
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            _ => None,
        },
        None => None,
    };
    let Some(curves) = curves else {
        return Ok(named.then_some(out));
    };
    let picks: Vec<Value> = curves
        .into_iter()
        .map(|curve| json!({"target": {"kind": "sketch_entity", "value": curve}}))
        .collect();
    *path = json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": picks}});
    Ok(Some(out))
}

/// The two ends of a line or arc in its sketch's coordinates.
fn ends(entity: &Value) -> Option<[[f64; 2]; 2]> {
    let geometry = entity
        .get("definition")
        .filter(|definition| kind(definition) == Some("free"))
        .map(payload)?;
    let value = payload(geometry);
    let point = |value: &Value| Some([value.get("u")?.as_f64()?, value.get("v")?.as_f64()?]);
    match kind(geometry)? {
        "line" => Some([point(value.get("start")?)?, point(value.get("end")?)?]),
        "arc" => {
            let [u, v] = point(value.get("center")?)?;
            let radius = value.get("radius")?.as_f64()?;
            let at = |key: &str| {
                let angle = value.get(key)?.as_f64()?;
                Some([u + radius * angle.cos(), v + radius * angle.sin()])
            };
            Some([at("start")?, at("end")?])
        }
        _ => None,
    }
}

/// The curves of a sketch that are neither points nor construction lines.
fn drawn<'a>(sketch: &'a str, plan: &'a Plan) -> impl Iterator<Item = &'a Value> {
    rows(&plan.design, "sketch_entities").filter(move |entity| {
        text(entity, "sketch") == Some(sketch)
            && entity.get("construction").and_then(Value::as_bool) != Some(true)
            && entity
                .pointer("/definition/value/kind")
                .and_then(Value::as_str)
                != Some("point")
    })
}

/// The curves of a sketch of several, end to end. `None` when they do not make one open or
/// closed chain of lines and arcs.
fn chain(sketch: &str, plan: &Plan) -> Option<Vec<String>> {
    let curves: Vec<(&str, [[f64; 2]; 2])> = drawn(sketch, plan)
        .map(|entity| Some((text(entity, "id")?, ends(entity)?)))
        .collect::<Option<_>>()?;
    if curves.len() < 2 || curves.len() > 256 {
        return None;
    }
    let meets = |a: [f64; 2], b: [f64; 2]| {
        let ([au, av], [bu, bv]) = (a, b);
        (au - bu).hypot(av - bv) <= MEET
    };
    let touching = |point: [f64; 2]| {
        curves
            .iter()
            .flat_map(|(_, ends)| ends)
            .filter(|end| meets(**end, point))
            .count()
    };
    // One curve ends there: a loose end. Three or more: a fork.
    if curves
        .iter()
        .any(|(_, ends)| ends.iter().any(|end| touching(*end) > 2))
    {
        return None;
    }
    let loose = curves.iter().enumerate().find_map(|(index, (_, [a, b]))| {
        if touching(*a) == 1 {
            Some((index, *b))
        } else if touching(*b) == 1 {
            Some((index, *a))
        } else {
            None
        }
    });
    // A closed path starts with its first curve.
    let (first, mut at) = match loose {
        Some(found) => found,
        None => curves.first().map(|(_, [_, end])| (0, *end))?,
    };
    let mut order = vec![first];
    while order.len() < curves.len() {
        let (index, next) = curves
            .iter()
            .enumerate()
            .filter(|(index, _)| !order.contains(index))
            .find_map(|(index, (_, [a, b]))| {
                if meets(*a, at) {
                    Some((index, *b))
                } else if meets(*b, at) {
                    Some((index, *a))
                } else {
                    None
                }
            })?;
        order.push(index);
        at = next;
    }
    order
        .into_iter()
        .map(|index| curves.get(index).map(|(id, _)| (*id).to_owned()))
        .collect()
}

/// The sketch curve an edge pick names: the one of its sketch that has the edge's two ends.
fn sketch_edge(pick: &Value, plan: &Plan) -> Result<String, String> {
    const UNMATCHED: &str = "its path names an edge that is not matched to one curve of a sketch; this is not supported yet";
    let feature = pick
        .pointer("/target/value/within")
        .filter(|within| kind(within) == Some("feature"))
        .and_then(|within| payload(within).as_str())
        .ok_or(UNMATCHED)?;
    let sketch = plan
        .features
        .get(feature)
        .and_then(super::sketch_of)
        .ok_or("a path along the edges of a body is not supported yet")?;
    let frame = rows(&plan.design, "sketches")
        .find(|row| text(row, "id") == Some(sketch))
        .and_then(|row| row.pointer("/plane/resolved"))
        .ok_or(UNMATCHED)?;
    let part = |key: &str| frame.get(key).and_then(vector).ok_or(UNMATCHED);
    let (origin, x, y) = (part("origin")?, part("x_axis")?, part("y_axis")?);
    let place = |[u, v]: [f64; 2]| {
        let mut point = origin;
        for (cell, (x, y)) in point.iter_mut().zip(x.into_iter().zip(y)) {
            *cell += u * x + v * y;
        }
        point
    };
    let seen: Vec<[f64; 3]> = pick
        .pointer("/witness/endpoints")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(vector)
        .collect();
    let [from, to] = seen.as_slice() else {
        return Err(UNMATCHED.to_owned());
    };
    let meets = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() <= MEET);
    let mut matches = drawn(sketch, plan).filter(|entity| {
        ends(entity).is_some_and(|[a, b]| {
            let (a, b) = (place(a), place(b));
            (meets(a, *from) && meets(b, *to)) || (meets(a, *to) && meets(b, *from))
        })
    });
    let curve = matches
        .next()
        .and_then(|entity| text(entity, "id"))
        .ok_or(UNMATCHED)?;
    if matches.next().is_some() {
        return Err(UNMATCHED.to_owned());
    }
    Ok(curve.to_owned())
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
