//! The steps as features, sketches, and dimensions of the design layer.

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{GenerationRole, NameEntry, NameKind, TopoName};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use super::steps::{Curve, Flat, Plan, Region, Step};
use super::Steps;

/// The rows of each arena.
#[derive(Default)]
struct Rows {
    features: Vec<Value>,
    sketches: Vec<Value>,
    entities: Vec<Value>,
    constraints: Vec<Value>,
    parameters: Vec<Value>,
}

/// Adds the steps of each definition, given by its number, with a plan for each of its bodies, and
/// returns their features. At most one body of a definition may have several steps. What the design
/// holds already stays. The model is as it was when this fails.
///
/// The ids are `skp:design:…`, and those of drawn lines and stored bodies are `skp:model:…`, so no
/// two are equal.
pub(super) fn write(
    ir: &mut CadIr,
    definitions: &[ProductDefinition],
    parts: &[(usize, Vec<Plan>)],
) -> Result<Steps, String> {
    let mut rows = Rows::default();
    let mut names = ir.design.names.entries().clone();
    let mut steps = Steps::new();
    for (number, plans) in parts {
        let definition = definitions.get(*number).ok_or("a part is missing")?;
        if definition.bodies.len() != plans.len() {
            return Err("a body of a part is missing".to_owned());
        }
        if !super::can_join(plans) {
            return Err("more than one body of a part has steps to join".to_owned());
        }
        let mut part = Part::new(*number, definition.id.as_str());
        let mut bodies: Vec<_> = plans.iter().zip(&definition.bodies).enumerate().collect();
        // The body with steps to join comes first, before there is another they could join.
        bodies.sort_by_key(|(_, (plan, _))| plan.steps.len() < 2);
        for (body, (plan, stored)) in bodies {
            let first = part.body(body, plan, &mut rows);
            // The stored body is the one the first step makes and the others add to.
            names.insert(
                EntityRef::Body(stored.clone()),
                NameEntry {
                    name: Some(TopoName::Generated {
                        kind: NameKind::Body,
                        feature: feature_id(first)?,
                        role: Some(GenerationRole::Body),
                        generator: None,
                        index: None,
                    }),
                    native: None,
                },
            );
        }
        let members = part.members.into_iter().map(feature_id);
        steps.insert(*number, members.collect::<Result<_, _>>()?);
    }
    // All are read before any is kept, so that a failure leaves nothing behind.
    let mut features = typed(rows.features)?;
    let mut sketches = typed(rows.sketches)?;
    let mut entities = typed(rows.entities)?;
    let mut constraints = typed(rows.constraints)?;
    let mut parameters = typed(rows.parameters)?;
    let design = &mut ir.design;
    design.features.append(&mut features);
    design.sketches.append(&mut sketches);
    design.sketch_entities.append(&mut entities);
    design.sketch_constraints.append(&mut constraints);
    design.parameters.append(&mut parameters);
    design.names = names.into();
    Ok(steps)
}

fn feature_id(id: String) -> Result<FeatureId, String> {
    serde_json::from_value(Value::String(id)).map_err(|error| error.to_string())
}

fn typed<T: serde::de::DeserializeOwned>(rows: Vec<Value>) -> Result<Vec<T>, String> {
    serde_json::from_value(Value::Array(rows)).map_err(|error| error.to_string())
}

/// The history of one definition.
struct Part<'a> {
    number: usize,
    definition: &'a str,
    /// The features of its steps, in order.
    members: Vec<String>,
    circles: usize,
}

impl<'a> Part<'a> {
    fn new(number: usize, definition: &'a str) -> Part<'a> {
        Part {
            number,
            definition,
            members: Vec::new(),
            circles: 0,
        }
    }

    fn id(&self, kind: &str, key: &str) -> String {
        format!("skp:design:{kind}#{}:{key}", self.number)
    }

    /// Adds the steps of body number `body`, and returns the id of the first.
    fn body(&mut self, body: usize, plan: &Plan, rows: &mut Rows) -> String {
        let first = self.id("feature", &format!("{body}:0"));
        for (number, step) in plan.steps.iter().enumerate() {
            let key = format!("{body}:{number}");
            let feature = self.id("feature", &key);
            let count = self.members.len() + 1;
            let boolean = if number == 0 {
                json!({"kind": "new_body"})
            } else {
                // To every body there is, which is this one alone, as it comes first. The writers
                // read a named target only from a stored state before the step, and there is none.
                json!({"kind": "apply", "op": {"kind": "join"}, "targets": {"kind": "all"}})
            };
            let profile = self.sketch(&key, &feature, count, (plan, step), rows);
            rows.features.push(json!({
                "id": feature,
                "name": format!("Extrusion {count}"),
                "component": self.definition,
                "definition": {"operation": {"kind": "extrude", "value": {
                    "profile": profile,
                    "direction": {"kind": "profile_normal"},
                    "origin": {"kind": "profile_plane"},
                    "span": {"kind": "between", "start": {"kind": "at_origin"},
                        "end": {"kind": "amount",
                            "value": {"kind": "literal", "value": step.depth}}},
                    "output": {"body": {"kind": "solid"}, "boolean": boolean},
                    "native_options": {}, "source_settings": {},
                }}},
            }));
            self.members.push(feature);
        }
        first
    }

    /// Adds the sketch of a step, and returns what the step takes of it: each outline with its
    /// holes, by the curves around it, so that nothing is left to be told from the drawing.
    fn sketch(
        &mut self,
        key: &str,
        feature: &str,
        count: usize,
        (plan, step): (&Plan, &Step),
        rows: &mut Rows,
    ) -> Value {
        let sketch = self.id("sketch", key);
        let frame = plan.frame;
        rows.sketches.push(json!({
            "id": sketch,
            "owner": feature,
            "name": format!("Sketch {count}"),
            "plane": {"kind": "placed", "inputs": [], "after": [], "resolved_in": {}, "resolved": {
                "origin": xyz(frame.normal.scale(step.from)),
                "x_axis": xyz(frame.x),
                "y_axis": xyz(frame.y),
                "z_axis": xyz(frame.normal),
            }},
            "solve": {"status": "current"},
            "loops": [],
            "native_options": {},
            "source_settings": {},
        }));
        let mut drawn = 0;
        let mut picks = Vec::with_capacity(step.regions.len());
        for Region { rings } in &step.regions {
            let mut edges = Vec::with_capacity(rings.len());
            for ring in rings {
                let mut around = Vec::with_capacity(ring.len());
                for curve in ring {
                    let key = format!("{key}:{drawn}");
                    drawn += 1;
                    let id = self.id("sketch-entity", &key);
                    let (geometry, reversed) = geometry(curve);
                    rows.entities.push(json!({
                        "id": id,
                        "sketch": sketch,
                        "definition": {"kind": "free", "value": geometry},
                        "construction": false,
                        "roles": [],
                        "native_options": {},
                        "source_settings": {},
                    }));
                    if let Curve::Circle { radius, .. } = curve {
                        self.radius(&key, feature, (&sketch, &id), *radius, rows);
                    }
                    around.push(json!({"entity": id, "reversed": reversed}));
                }
                edges.push(Value::Array(around));
            }
            let mut edges = edges.into_iter();
            let outer = edges.next();
            let holes: Vec<Value> = edges.collect();
            picks.push(json!({"target": {"kind": "sketch_region", "value": {
                "sketch": sketch, "region": {"outer": outer, "holes": holes}}}}));
        }
        json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": picks}})
    }

    /// Adds the dimension of a circle: a parameter with its radius, which the circle follows.
    fn radius(
        &mut self,
        key: &str,
        feature: &str,
        (sketch, circle): (&str, &str),
        radius: f64,
        rows: &mut Rows,
    ) {
        let position = self.circles;
        self.circles += 1;
        let parameter = self.id("parameter", key);
        rows.parameters.push(json!({
            "id": parameter,
            "scope": self.definition,
            "owner": {"kind": "feature", "value": feature},
            "position": position,
            "name": format!("radius_{}", self.circles),
            "kind": {"kind": "quantity", "value": {"length": 1, "mass": 0, "angle": 0, "time": 0}},
            "unit": [{"symbol": "mm", "power": 1}],
            "definition": {"kind": "expression", "value": {"kind": "neutral", "value": {
                "text": format!("{radius}[mm]"), "refs": [], "measures": []}}},
            "value": {"kind": "number", "value": radius},
            "native_options": {},
            "source_settings": {},
        }));
        rows.constraints.push(json!({
            "id": self.id("sketch-constraint", key),
            "sketch": sketch,
            "relation": {"kind": "radial", "value": {"measure": "radius", "of": circle,
                "value": {"kind": "parameter", "value": parameter}}},
            "native_options": {},
            "source_settings": {},
        }));
    }
}

/// A curve as the design states it, and whether its ring runs along it backward.
fn geometry(curve: &Curve) -> (Value, bool) {
    match *curve {
        Curve::Line { start, end } => (
            json!({"kind": "line", "value": {"start": uv(start), "end": uv(end)}}),
            false,
        ),
        Curve::Arc {
            center,
            radius,
            from,
            to,
            reversed,
        } => (
            json!({"kind": "arc", "value": {
                "center": uv(center), "radius": radius, "start": from, "end": to}}),
            reversed,
        ),
        Curve::Circle { center, radius } => (
            json!({"kind": "circle", "value": {"center": uv(center), "radius": radius}}),
            false,
        ),
    }
}

fn uv([u, v]: Flat) -> Value {
    json!({"u": u, "v": v})
}

fn xyz(at: Vector3) -> Value {
    // Adding zero drops the sign of a negative zero.
    json!({"x": at.x + 0.0, "y": at.y + 0.0, "z": at.z + 0.0})
}
