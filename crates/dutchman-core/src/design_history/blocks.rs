//! Placed sketch blocks, rewritten as the ordinary sketch entities they draw.
//!
//! This runs before anything else reads the design, so profiles, picks, and constraints see
//! only ordinary entities. A block whose placement or definition is incomplete stays as it
//! is, with the reason beside it, and the sketch that uses it is refused with that reason.
use super::json::{kind, payload, rows, text};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const MAX_DEPTH: usize = 32;
const MAX_RECORDS: usize = 100_000;
/// How far two statements of one position or number may differ, relative to their size.
const SAME: f64 = 1e-6;
/// Where an unexpanded block instance keeps the reason for its refusal.
pub(super) const REFUSAL: &str = "block_refusal";
/// The report code of a sketch whose blocks were expanded.
pub(super) const CODE_EXPANDED: &str = "design-history/sketch-block-expanded";

/// A design without its placed blocks, and the names of the sketches that held them.
pub(super) struct Expanded {
    pub(super) design: Value,
    pub(super) sketches: Vec<String>,
}

/// Rewrites every placed block of a design. `None` for a design that places none.
pub(super) fn expand(design: &Value) -> Option<Expanded> {
    if !rows(design, "sketch_entities").any(is_instance) {
        return None;
    }
    let source = Source::new(design);
    let mut budget = MAX_RECORDS;
    let mut placed: BTreeMap<&str, Result<Vec<Value>, String>> = BTreeMap::new();
    let mut relations = Vec::new();
    let mut hosts = BTreeSet::new();
    for instance in rows(design, "sketch_entities").filter(|entity| is_instance(entity)) {
        let (Some(id), Some(host)) = (text(instance, "id"), text(instance, "sketch")) else {
            continue;
        };
        // An instance inside a definition is placed with each placement of that definition.
        if source.is_block(host) {
            continue;
        }
        let drawn = source
            .place(instance, 0, &mut budget)
            .map(|(entities, constraints)| {
                relations.extend(constraints);
                hosts.insert(host);
                entities
            });
        placed.insert(id, drawn);
    }
    let written: BTreeSet<String> = placed
        .values()
        .flatten()
        .flatten()
        .filter_map(|entity| text(entity, "id").map(str::to_owned))
        .collect();
    let replaced: BTreeSet<&str> = placed
        .iter()
        .filter(|(_, drawn)| drawn.is_ok())
        .map(|(id, _)| *id)
        .collect();
    let mut constraints: Vec<Value> = rows(design, "sketch_constraints").cloned().collect();
    for constraint in &mut constraints {
        // A constraint on the instance itself has no entity left to hold.
        if constraint
            .get("relation")
            .is_some_and(|relation| names_any(relation, &replaced))
        {
            set(
                constraint,
                "relation",
                left_out("relation to a placed sketch block"),
            );
        }
    }
    constraints.extend(relations);
    let mut entities = Vec::new();
    for entity in rows(design, "sketch_entities") {
        let id = text(entity, "id").unwrap_or_default();
        if is_instance(entity) {
            match placed.remove(id) {
                Some(Ok(drawn)) => entities.extend(drawn),
                Some(Err(reason)) => {
                    let mut refused = entity.clone();
                    set(&mut refused, REFUSAL, json!(reason));
                    entities.push(refused);
                }
                None => entities.push(entity.clone()),
            }
        } else if !written.contains(id) {
            entities.push(entity.clone());
        }
    }
    let sketches = hosts.iter().map(|host| source.name(design, host)).collect();
    let mut design = design.clone();
    set(&mut design, "sketch_entities", Value::Array(entities));
    set(&mut design, "sketch_constraints", Value::Array(constraints));
    Some(Expanded { design, sketches })
}

/// The payload of an entity's defining form, when it is the named form.
fn form<'a>(entity: &'a Value, name: &str) -> Option<&'a Value> {
    let definition = entity.get("definition")?;
    if kind(definition) != Some("defined") {
        return None;
    }
    let form = payload(definition).get("form")?;
    (kind(form) == Some(name)).then(|| payload(form))
}

fn is_instance(entity: &Value) -> bool {
    form(entity, "block_instance").is_some()
}

/// The solved curve of an entity: its free curve, or the solved value of its form.
fn curve_of(entity: &Value) -> Option<&Value> {
    let definition = entity.get("definition")?;
    match kind(definition)? {
        "free" => definition.get("value"),
        "defined" => payload(definition).get("solved"),
        _ => None,
    }
    .filter(|curve| !curve.is_null())
}

fn set(value: &mut Value, key: &str, field: Value) {
    if let Some(fields) = value.as_object_mut() {
        fields.insert(key.to_owned(), field);
    }
}

fn remove(value: &mut Value, key: &str) {
    if let Some(fields) = value.as_object_mut() {
        fields.remove(key);
    }
}

fn set_curve(entity: &mut Value, curve: Value) {
    let Some(definition) = entity.get_mut("definition") else {
        return;
    };
    if kind(definition) == Some("free") {
        set(definition, "value", curve);
    } else if let Some(body) = definition.get_mut("value") {
        set(body, "solved", curve);
    }
}

/// The part of an id that names the record in its arena.
fn key(id: &str) -> &str {
    id.split_once('#').map_or(id, |(_, key)| key)
}

/// Renames the entities a value refers to.
fn rebind(value: &mut Value, names: &BTreeMap<String, String>) {
    match value {
        Value::String(id) => {
            if let Some(name) = names.get(id) {
                id.clone_from(name);
            }
        }
        Value::Array(values) => values.iter_mut().for_each(|value| rebind(value, names)),
        Value::Object(fields) => fields.values_mut().for_each(|value| rebind(value, names)),
        _ => {}
    }
}

fn grouped<'a>(design: &'a Value, arena: &str, field: &str) -> BTreeMap<&'a str, Vec<&'a Value>> {
    let mut groups: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
    for row in rows(design, arena) {
        if let Some(group) = text(row, field) {
            groups.entry(group).or_default().push(row);
        }
    }
    groups
}

/// The records of a design that a placement reads.
struct Source<'a> {
    sketches: BTreeMap<&'a str, Vec<&'a Value>>,
    entities: BTreeMap<&'a str, Vec<&'a Value>>,
    constraints: BTreeMap<&'a str, Vec<&'a Value>>,
    parameters: BTreeMap<&'a str, Vec<&'a Value>>,
    ids: BTreeSet<&'a str>,
}

impl<'a> Source<'a> {
    fn new(design: &'a Value) -> Self {
        Self {
            sketches: grouped(design, "sketches", "id"),
            entities: grouped(design, "sketch_entities", "sketch"),
            constraints: grouped(design, "sketch_constraints", "sketch"),
            parameters: grouped(design, "parameters", "id"),
            ids: rows(design, "sketch_entities")
                .filter_map(|entity| text(entity, "id"))
                .collect(),
        }
    }

    fn entities(&self, sketch: &str) -> &[&'a Value] {
        self.entities.get(sketch).map_or(&[][..], Vec::as_slice)
    }

    /// Whether the id names exactly one sketch and that sketch is a block definition.
    fn is_block(&self, sketch: &str) -> bool {
        matches!(self.sketches.get(sketch).map(Vec::as_slice),
            Some([record]) if record.get("plane").and_then(kind) == Some("block"))
    }

    /// The name of a sketch for the report: its own, its feature's, or its id.
    fn name(&self, design: &Value, sketch: &str) -> String {
        let record = self
            .sketches
            .get(sketch)
            .and_then(|records| records.first());
        record
            .and_then(|record| text(record, "name"))
            .or_else(|| {
                let owner = text(record?, "owner")?;
                rows(design, "features")
                    .find(|feature| text(feature, "id") == Some(owner))
                    .and_then(|feature| text(feature, "name"))
            })
            .unwrap_or(sketch)
            .to_owned()
    }

    /// The entities and constraints one instance draws, in the coordinates of its own sketch.
    fn place(
        &self,
        instance: &Value,
        depth: usize,
        budget: &mut usize,
    ) -> Result<(Vec<Value>, Vec<Value>), String> {
        if depth >= MAX_DEPTH {
            return Err(format!(
                "its blocks are nested more than {MAX_DEPTH} levels deep"
            ));
        }
        spend(budget, 1)?;
        let id = text(instance, "id").ok_or("the block instance has no id")?;
        let host = text(instance, "sketch").ok_or("the block instance has no sketch")?;
        let body = form(instance, "block_instance").ok_or("it is no block instance")?;
        let block = text(body, "block")
            .filter(|block| self.is_block(block))
            .ok_or("its block definition was not found")?;
        let at = self.placement(id, host, body)?;
        let definition = self.entities(block);
        let nested: BTreeSet<&str> = definition
            .iter()
            .filter(|entity| is_instance(entity))
            .filter_map(|entity| text(entity, "id"))
            .collect();
        let mut members = Vec::new();
        let mut relations: Vec<Value> = Vec::new();
        if let Some(own) = self.constraints.get(block) {
            spend(budget, own.len())?;
            relations.extend(own.iter().copied().cloned());
        }
        let mut inner = Vec::new();
        for member in definition {
            if is_instance(member) {
                inner.push(*member);
            } else if form(member, "instanced")
                .and_then(|form| text(form, "instance"))
                .is_some_and(|instance| nested.contains(instance))
            {
                // The nested placement below writes this entity under the same id.
            } else {
                spend(budget, 1)?;
                members.push((*member).clone());
            }
        }
        for member in inner {
            let (entities, constraints) = self.place(member, depth + 1, budget)?;
            members.extend(entities);
            relations.extend(constraints);
        }
        if members.is_empty() {
            return Err("its block definition has no entities".into());
        }

        // The sketch may show entities of the definition itself, already placed.
        let mut shown: BTreeMap<&str, &Value> = BTreeMap::new();
        for entity in self.entities(host) {
            let Some(form) = form(entity, "instanced") else {
                continue;
            };
            if text(form, "instance") != Some(id) {
                continue;
            }
            let of = text(form, "of").ok_or("a placed entity names no entity of the block")?;
            if shown.insert(of, entity).is_some() {
                return Err("the sketch shows one entity of the block twice".into());
            }
        }
        let mut names = BTreeMap::new();
        let mut taken = BTreeSet::new();
        for member in &members {
            let old = text(member, "id").ok_or("a block entity has no id")?;
            let new = match shown.get(old) {
                Some(entity) => text(entity, "id")
                    .ok_or("a placed entity has no id")?
                    .to_owned(),
                None => {
                    let new = format!("{id}/{}", key(old));
                    if self.ids.contains(new.as_str()) {
                        return Err("its entities have no distinct ids".into());
                    }
                    new
                }
            };
            if !taken.insert(new.clone()) || names.insert(old.to_owned(), new).is_some() {
                return Err("its entities have no distinct ids".into());
            }
        }
        if shown.keys().any(|of| !names.contains_key(*of)) {
            return Err(
                "the sketch shows an entity that its block definition does not have".into(),
            );
        }

        let construction = instance.get("construction").and_then(Value::as_bool) == Some(true);
        let mut entities = Vec::with_capacity(members.len());
        for member in members {
            let old = text(&member, "id").unwrap_or_default();
            let drawn = curve_of(&member).map(|curve| at.curve(curve)).transpose()?;
            let mut entity = match shown.get(old) {
                Some(stated) => {
                    let same = match (curve_of(stated), &drawn) {
                        (Some(stated), Some(drawn)) => same_curve(stated, drawn),
                        _ => false,
                    };
                    if !same {
                        return Err(
                            "a curve the sketch shows is not where the block's placement puts it"
                                .into(),
                        );
                    }
                    let mut entity = (*stated).clone();
                    if rows(&entity, "roles").next().is_none() {
                        let mut roles = member.get("roles").cloned().unwrap_or(json!([]));
                        rebind(&mut roles, &names);
                        set(&mut entity, "roles", roles);
                    }
                    if entity.get("construction").is_none_or(Value::is_null) {
                        if let Some(flag) = member.get("construction") {
                            set(&mut entity, "construction", flag.clone());
                        }
                    }
                    entity
                }
                None => {
                    let mut entity = member.clone();
                    for field in ["definition", "roles"] {
                        if let Some(value) = entity.get_mut(field) {
                            rebind(value, &names);
                        }
                    }
                    if let Some(curve) = drawn {
                        set_curve(&mut entity, curve);
                    }
                    set(&mut entity, "id", json!(names.get(old)));
                    set(&mut entity, "sketch", json!(host));
                    remove(&mut entity, "native");
                    remove(&mut entity, "native_ref");
                    entity
                }
            };
            if construction {
                set(&mut entity, "construction", json!(true));
            }
            entities.push(entity);
        }

        for relation in &mut relations {
            let old = text(relation, "id").ok_or("a block constraint has no id")?;
            let new = format!("{id}/{}", key(old));
            let mut placed = at.relation(relation.get("relation").unwrap_or(&Value::Null));
            rebind(&mut placed, &names);
            set(relation, "id", json!(new));
            set(relation, "sketch", json!(host));
            set(relation, "relation", placed);
            remove(relation, "native_ref");
        }
        Ok((entities, relations))
    }

    /// The number a dimension states, or the value of the one parameter it is bound to.
    fn number(&self, dimension: &Value) -> Option<f64> {
        let bound = || {
            let [parameter] = self
                .parameters
                .get(payload(dimension).as_str()?)?
                .as_slice()
            else {
                return None;
            };
            let value = parameter.get("value")?;
            (kind(value) == Some("number"))
                .then(|| payload(value).as_f64())
                .flatten()
        };
        match kind(dimension)? {
            "literal" => payload(dimension).as_f64(),
            "parameter" => bound(),
            "negated" => bound().map(|value| -value),
            _ => None,
        }
        .filter(|value| value.is_finite())
    }

    /// Where an instance puts its block: a rotation, one scale, and the insertion point, or
    /// the whole placement when the source states it. Statements that disagree are refused.
    fn placement(&self, id: &str, host: &str, body: &Value) -> Result<Placement, String> {
        let mut insertions = self.entities(host).iter().filter(|entity| {
            rows(entity, "roles").any(|role| {
                text(role, "of") == Some(id) && role.get("role").and_then(kind) == Some("insertion")
            })
        });
        let insertion = match insertions.next() {
            None => None,
            Some(point) => Some(
                curve_of(point)
                    .filter(|curve| kind(curve) == Some("point"))
                    .and_then(|curve| uv(payload(curve)))
                    .ok_or("its insertion point has no position")?,
            ),
        };
        if insertions.next().is_some() {
            return Err("it has more than one insertion point".into());
        }
        let stated = |field: &str, label: &str| {
            body.get(field)
                .filter(|value| !value.is_null())
                .map(|value| {
                    self.number(value)
                        .ok_or_else(|| format!("its {label} has no resolved value"))
                })
                .transpose()
        };
        let angle = stated("angle", "rotation")?;
        let scale = stated("scale", "scale")?;

        let Some(whole) = body.get("placement").filter(|value| !value.is_null()) else {
            let angle = angle.ok_or("its rotation is not stated")?;
            let scale = scale.ok_or("its scale is not stated")?;
            let point = insertion.ok_or("its insertion point is not stated")?;
            return Placement::new([scale * angle.cos(), scale * angle.sin()], point);
        };
        let [[xx, xy, u], [yx, yy, v]] = serde_json::from_value::<[[f64; 3]; 2]>(whole.clone())
            .map_err(|_| "its placement is not readable")?;
        let size = xx.hypot(yx);
        if (xx - yy).abs() > SAME * size || (xy + yx).abs() > SAME * size {
            return Err("its placement is mirrored or scales unevenly".into());
        }
        let agrees = angle.zip(scale).is_none_or(|(angle, scale)| {
            (scale * angle.cos() - xx).abs() <= SAME * size
                && (scale * angle.sin() - yx).abs() <= SAME * size
        }) && insertion.is_none_or(|[a, b]| near(a, u) && near(b, v));
        if !agrees {
            return Err(
                "its placement disagrees with its rotation, scale, or insertion point".into(),
            );
        }
        Placement::new([xx, yx], [u, v])
    }
}

fn spend(budget: &mut usize, count: usize) -> Result<(), String> {
    *budget = budget
        .checked_sub(count)
        .ok_or_else(|| format!("the design's blocks draw more than {MAX_RECORDS} entities"))?;
    Ok(())
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= SAME * (1.0 + a.abs().max(b.abs()))
}

fn uv(point: &Value) -> Option<[f64; 2]> {
    Some([point.get("u")?.as_f64()?, point.get("v")?.as_f64()?])
}

/// A rotation and one positive scale, then a move. `x` is where the unit x vector goes.
#[derive(Debug)]
struct Placement {
    x: [f64; 2],
    scale: f64,
    origin: [f64; 2],
}

impl Placement {
    fn new([mut a, mut b]: [f64; 2], origin: [f64; 2]) -> Result<Self, String> {
        let scale = a.hypot(b);
        if !scale.is_finite() || !origin.iter().all(|value| value.is_finite()) {
            return Err("its placement has no finite position".into());
        }
        if scale <= 1e-12 {
            return Err("its scale is zero".into());
        }
        // A quarter turn stated as an angle leaves a rounding remainder on the other axis.
        if a.abs() <= 1e-12 * scale {
            (a, b) = (0.0, scale.copysign(b));
        } else if b.abs() <= 1e-12 * scale {
            (a, b) = (scale.copysign(a), 0.0);
        }
        Ok(Self {
            x: [a, b],
            scale,
            origin,
        })
    }

    fn point(&self, value: &Value) -> Result<Value, String> {
        let [u, v] = uv(value).ok_or("a block curve has a point without a position")?;
        let [a, b] = self.x;
        let placed = [
            a * u - b * v + self.origin[0],
            b * u + a * v + self.origin[1],
        ];
        if !placed.iter().all(|value| value.is_finite()) {
            return Err("its placement has no finite position".into());
        }
        Ok(json!({"u": placed[0], "v": placed[1]}))
    }

    fn direction(&self, value: &Value) -> Result<Value, String> {
        let Some([u, v]) = value.as_array().map(Vec::as_slice) else {
            return Err("a block curve has no readable direction".into());
        };
        let (Some(u), Some(v)) = (u.as_f64(), v.as_f64()) else {
            return Err("a block curve has no readable direction".into());
        };
        let [a, b] = self.x.map(|value| value / self.scale);
        Ok(json!([a * u - b * v, b * u + a * v]))
    }

    fn length(&self, value: &Value) -> Result<Value, String> {
        value
            .as_f64()
            .map(|value| value * self.scale)
            .filter(|value| value.is_finite())
            .map(|value| json!(value))
            .ok_or_else(|| "a block curve has no readable size".to_owned())
    }

    fn lengths(&self, value: &Value) -> Result<Value, String> {
        value
            .as_array()
            .ok_or("a block curve has no readable size")?
            .iter()
            .map(|value| self.length(value))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array)
    }

    /// A planar curve of the design layer, moved with the block.
    fn curve(&self, curve: &Value) -> Result<Value, String> {
        let name = kind(curve).unwrap_or("unreadable");
        let mut body = payload(curve).clone();
        let angle = self.x[1].atan2(self.x[0]);
        type Step<'a> = &'a dyn Fn(&Value) -> Result<Value, String>;
        let point: Step<'_> = &|value| self.point(value);
        let direction: Step<'_> = &|value| self.direction(value);
        let length: Step<'_> = &|value| self.length(value);
        let lengths: Step<'_> = &|value| self.lengths(value);
        let turn: Step<'_> = &|value| {
            let value = value.as_f64().ok_or("a block arc has no readable angle")?;
            Ok(json!(value + angle))
        };
        let steps: Vec<(&str, Step<'_>)> = match name {
            "point" => return Ok(json!({"kind": name, "value": self.point(&body)?})),
            "line" => vec![("start", point), ("end", point)],
            "infinite_line" => vec![("through", point), ("direction", direction)],
            "circle" => vec![("center", point), ("radius", length)],
            "arc" => vec![
                ("center", point),
                ("radius", length),
                ("start", turn),
                ("end", turn),
            ],
            // The ranges of ellipses and hyperbolas are angles about their own axes.
            "ellipse" | "hyperbola" => {
                vec![("center", point), ("major", direction), ("radii", lengths)]
            }
            // A parabola's range is a distance from its axis.
            "parabola" => vec![
                ("vertex", point),
                ("axis", direction),
                ("focal", length),
                ("range", lengths),
            ],
            "nurbs" => {
                let rational = body.pointer("/poles/kind").and_then(Value::as_str);
                let rational = match rational {
                    Some("rational") => true,
                    Some("polynomial") => false,
                    _ => return Err("a block spline has no readable poles".into()),
                };
                let poles = body
                    .pointer_mut("/poles/points")
                    .and_then(Value::as_array_mut)
                    .ok_or("a block spline has no readable poles")?;
                for pole in poles {
                    let position = if rational {
                        pole.get_mut("point")
                            .ok_or("a block spline has a pole without a position")?
                    } else {
                        pole
                    };
                    *position = self.point(position)?;
                }
                return Ok(json!({"kind": name, "value": body}));
            }
            _ => return Err(format!("a {name} curve can't be moved with its block")),
        };
        for (field, step) in steps {
            // Only a range may be left out: then the curve is whole.
            let value = match body.get(field).filter(|value| !value.is_null()) {
                Some(value) => step(value)?,
                None if field == "range" => continue,
                None => return Err(format!("a block {name} has no {field}")),
            };
            set(&mut body, field, value);
        }
        Ok(json!({"kind": name, "value": body}))
    }

    /// A constraint of the block as it holds for the placed entities. One that the placement
    /// changes, or that refers to something outside the block, becomes a relation the
    /// history writer leaves out and reports. The solved geometry doesn't depend on it.
    fn relation(&self, relation: &Value) -> Value {
        let body = payload(relation);
        let [a, b] = self.x;
        let actual_size = (self.scale - 1.0).abs() <= 1e-12;
        let holds = !leaves_block(body)
            && match kind(relation) {
                Some(
                    "coincident" | "concentric" | "collinear" | "parallel" | "perpendicular"
                    | "tangent" | "curvature" | "midpoint" | "symmetric" | "equal"
                    | "equal_distance" | "angle",
                ) => true,
                Some("horizontal") if a == 0.0 => {
                    return json!({"kind": "vertical", "value": body});
                }
                Some("vertical") if a == 0.0 => {
                    return json!({"kind": "horizontal", "value": body});
                }
                Some("horizontal" | "vertical") => b == 0.0,
                Some("radial" | "length") => actual_size,
                Some("distance") => {
                    actual_size
                        && match body.get("along").filter(|along| !along.is_null()).map(kind) {
                            None | Some(Some("aligned")) => true,
                            Some(Some("horizontal" | "vertical")) => b == 0.0 && a > 0.0,
                            _ => false,
                        }
                }
                Some("native") => matches!(
                    text(body, "kind"),
                    Some("disabled" | "polygon" | "equal_distance" | "virtual_space")
                ),
                _ => false,
            };
        if holds {
            relation.clone()
        } else {
            left_out("relation inside a placed sketch block")
        }
    }
}

/// A relation the history writer leaves out and reports under `name`.
fn left_out(name: &str) -> Value {
    json!({"kind": "native", "value": {"kind": name, "operands": [], "values": []}})
}

/// Whether a value names one of the ids.
fn names_any(value: &Value, ids: &BTreeSet<&str>) -> bool {
    match value {
        Value::String(id) => ids.contains(id.as_str()),
        Value::Array(values) => values.iter().any(|value| names_any(value, ids)),
        Value::Object(fields) => fields.values().any(|value| names_any(value, ids)),
        _ => false,
    }
}

/// Whether a relation has an operand that doesn't move with the block: an axis or the origin
/// of the sketch, or model geometry.
fn leaves_block(value: &Value) -> bool {
    match value {
        Value::Array(values) => values.iter().any(leaves_block),
        Value::Object(fields) => {
            matches!(kind(value), Some("frame" | "model")) || fields.values().any(leaves_block)
        }
        _ => false,
    }
}

/// Whether two statements of a curve agree. Arc angles may differ by whole turns.
fn same_curve(stated: &Value, drawn: &Value) -> bool {
    fn same(name: &str, stated: &Value, drawn: &Value) -> bool {
        match (stated, drawn) {
            (Value::Number(_), Value::Number(_)) => match (stated.as_f64(), drawn.as_f64()) {
                (Some(a), Some(b)) if name == "angle" => {
                    let turn = std::f64::consts::TAU;
                    let off = (a - b).rem_euclid(turn);
                    off.min(turn - off) <= SAME
                }
                (Some(a), Some(b)) => near(a, b),
                _ => false,
            },
            (Value::Array(a), Value::Array(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same("", a, b))
            }
            (Value::Object(a), Value::Object(b)) => {
                a.len() == b.len()
                    && a.iter().all(|(field, a)| {
                        let name = if name == "arc" && matches!(field.as_str(), "start" | "end") {
                            "angle"
                        } else {
                            ""
                        };
                        b.get(field).is_some_and(|b| same(name, a, b))
                    })
            }
            _ => stated == drawn,
        }
    }
    let name = kind(stated).unwrap_or_default();
    kind(drawn) == Some(name) && same(name, payload(stated), payload(drawn))
}

#[cfg(test)]
mod tests;
