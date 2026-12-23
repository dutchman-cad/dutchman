//! The joints of FreeCAD's own Assembly workbench, as the rows the assembly mapper reads.
//!
//! cadmpeg states each joint as a design feature: two connectors, each in the coordinates of
//! the part it is on and with its offset applied, and what the joint holds between them. The
//! joints of an assembly are a set, solved together, so they need no place in the design's
//! order. Every row is `as_placed`: FreeCAD stores the solved position of each part, and the
//! joint is written there.
use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::{field, left_out, list, slot, text, IDENTITY, MAX_PATH, MAX_ROWS};

/// Whether a document's joints are read here: it is a FreeCAD document that states some, or
/// grounds a part.
pub(crate) fn reads(document: &Value) -> bool {
    document.pointer("/native/fcstd").is_some()
        && (joints(document).next().is_some() || grounded(document).next().is_some())
}

/// The occurrences the design states as grounded.
fn grounded(document: &Value) -> impl Iterator<Item = &String> {
    rows(document, "/design/scopes")
        .iter()
        .filter_map(|scope| scope.get("occurrences").and_then(Value::as_object))
        .flatten()
        .filter(|(_, state)| state.get("grounded").and_then(Value::as_bool) == Some(true))
        .map(|(id, _)| id)
}

fn joints(document: &Value) -> impl Iterator<Item = &Value> {
    rows(document, "/design/features").iter().filter(|feature| {
        feature
            .pointer("/definition/operation/kind")
            .and_then(Value::as_str)
            == Some("joint")
    })
}

fn rows<'a>(document: &'a Value, pointer: &str) -> &'a [Value] {
    document
        .pointer(pointer)
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
}

/// The `value` of each object's property `name`, stated as a `tag` element.
fn object_property<'a>(
    properties: &'a [Value],
    name: &str,
    tag: &str,
) -> BTreeMap<&'a str, &'a Value> {
    properties
        .iter()
        .filter(|property| property.get("name").and_then(Value::as_str) == Some(name))
        .filter_map(|property| {
            let value = property
                .get("values")?
                .as_array()?
                .iter()
                .find(|value| value.get("tag").and_then(Value::as_str) == Some(tag))?
                .pointer("/attributes/value")?;
            Some((property.get("owner")?.as_str()?, value))
        })
        .collect()
}

/// The `Label` each object stores.
pub(crate) fn object_labels(properties: &[Value]) -> BTreeMap<&str, &Value> {
    object_property(properties, "Label", "String")
}

/// The occurrences a joint's path leads through to the part it moves: the design's own assembly,
/// and a flexible sub-assembly (an assembly link that is not rigid), whose parts each move.
fn passed_through(document: &Value) -> BTreeSet<&str> {
    let flexible = object_property(rows(document, "/native/fcstd/properties"), "Rigid", "Bool");
    let kinds: BTreeMap<&str, &str> = rows(document, "/native/fcstd/objects")
        .iter()
        .filter_map(|object| {
            Some((
                object.get("id")?.as_str()?,
                object.get("type_name")?.as_str()?,
            ))
        })
        .collect();
    let top: BTreeSet<&str> = rows(document, "/model/product_definitions")
        .iter()
        .filter(|definition| {
            definition.pointer("/storage/kind").and_then(Value::as_str) == Some("file")
                && definition.pointer("/storage/source").is_none()
        })
        .flat_map(|definition| rows(definition, "/occurrences"))
        .filter_map(Value::as_str)
        .collect();
    rows(document, "/model/occurrences")
        .iter()
        .filter_map(|row| {
            let id = row.get("id")?.as_str()?;
            let object = row.get("native_ref")?.as_str()?;
            let passed = match *kinds.get(object)? {
                "Assembly::AssemblyObject" => top.contains(id),
                "Assembly::AssemblyLink" => {
                    flexible.get(object).and_then(|rigid| rigid.as_str()) == Some("false")
                }
                _ => false,
            };
            passed.then_some(id)
        })
        .collect()
}

/// The `Label` of the object that grounds the occurrence `id`.
fn grounding_label<'a>(document: &'a Value, id: &str) -> Option<&'a Value> {
    let part = rows(document, "/model/occurrences")
        .iter()
        .find(|row| row.get("id").and_then(Value::as_str) == Some(id))?
        .get("native_ref")?
        .as_str()?;
    let joint = rows(document, "/native/fcstd/joints")
        .iter()
        .find(|joint| {
            joint.get("kind").and_then(Value::as_str) == Some("grounded")
                && joint
                    .pointer("/references/0/object")
                    .and_then(Value::as_str)
                    == Some(part)
        })?;
    object_labels(rows(document, "/native/fcstd/properties"))
        .get(joint.get("object")?.as_str()?)
        .copied()
}

/// A row for each part a FreeCAD document grounds and for each joint it states. A joint that
/// can't be written has a row that says why.
pub(crate) fn read(document: &Value) -> Vec<Value> {
    let design = Design {
        parameters: rows(document, "/design/parameters")
            .iter()
            .filter_map(|row| {
                Some((
                    row.get("id")?.as_str()?,
                    row.pointer("/value/value")?.as_f64()?,
                ))
            })
            .collect(),
        occurrences: rows(document, "/model/occurrences"),
        passed_through: passed_through(document),
    };
    let mut out: Vec<Value> = grounded(document)
        .take(MAX_ROWS)
        .map(|id| {
            json!({"id":format!("{id}:ground"),"suppressed":false,
                "name":grounding_label(document, id),
                "operands":{"kind":"grounded","value":{
                    "connector":{"frame":IDENTITY,"operand":{"container":{
                        "kind":"occurrence","occurrence":id},"subelements":[]}},
                    "offset_frame":IDENTITY}}})
        })
        .collect();
    let left = MAX_ROWS.saturating_sub(out.len());
    out.extend(joints(document).take(left).map(|feature| {
        let id = feature.get("id").and_then(Value::as_str).unwrap_or("joint");
        design.joint(id, feature).unwrap_or_else(|reason| {
            let mut row = left_out(id, feature.get("name"), &reason);
            if let Ok(marked) = slot(&mut row, "as_placed") {
                *marked = json!(true);
            }
            row
        })
    }));
    out
}

struct Design<'a> {
    /// The value of each parameter that has one.
    parameters: BTreeMap<&'a str, f64>,
    occurrences: &'a [Value],
    passed_through: BTreeSet<&'a str>,
}

/// A connector: its frame in the part it is on, and the row that names the part.
struct Connector {
    family: String,
    operand: Value,
    frame: [[f64; 4]; 3],
    /// How many steps of its path lead to the part the joint moves.
    moves: usize,
}

impl Design<'_> {
    fn joint(&self, id: &str, feature: &Value) -> Result<Value, String> {
        let suppressed = match feature.get("suppressed") {
            None => false,
            Some(state) => literal(state)
                .and_then(Value::as_bool)
                .ok_or("whether it is suppressed can't be read yet")?,
        };
        let joint = field(field(field(feature, "definition")?, "operation")?, "value")?;
        let kind = field(joint, "kind")?;
        let value = kind.get("value").unwrap_or(&Value::Null);
        let [a, b] = list(joint, "connectors")? else {
            return Err("it does not have two connectors".to_owned());
        };
        // What cadmpeg can't state in another way it names as FreeCAD does.
        if text(kind, "kind")? == "native" {
            return Err(format!(
                "{} joints are not supported yet",
                value.as_str().unwrap_or("this kind of")
            ));
        }
        let owner = feature.get("component").and_then(Value::as_str);
        let (a, b) = (self.connector(a, owner)?, self.connector(b, owner)?);
        let families = (a.family.as_str(), b.family.as_str());
        let mut swap = false;
        let (legacy, extra) = match text(kind, "kind")? {
            "motion" => self.motion(value)?,
            "parallel" => ("parallel", json!({})),
            "perpendicular" => ("perpendicular", json!({})),
            "angle" => (
                "angle",
                json!({"angle":self.number(value, "angle")?.ok_or("its angle is not stated")?}),
            ),
            "concentric" => ("axis_coincidence", json!({})),
            "coincident" => {
                let offset = self.number(value, "offset")?.unwrap_or(0.0);
                match families {
                    ("point", "point") if offset == 0.0 => ("ball", json!({})),
                    ("plane", "point") => ("point_on_plane", json!({"distance":offset})),
                    ("plane", "axis") => ("line_on_plane", json!({"distance":offset})),
                    _ => return Err(unsupported("between these two shapes")),
                }
            }
            "point_on_axis" => {
                if self.number(value, "distance")?.unwrap_or(0.0) != 0.0 {
                    return Err(unsupported("that hold a point away from an axis"));
                }
                // The axis is the side that holds.
                swap = families == ("point", "axis");
                ("point_on_axis", json!({}))
            }
            "distance" => match (families, self.number(value, "distance")?) {
                (_, None) => {
                    return Err("what its distance is measured between can't be read yet".to_owned())
                }
                (("point", "point"), Some(0.0)) => ("ball", json!({})),
                (("point", "point"), _) => {
                    return Err(unsupported("that hold two points apart"));
                }
                (("axis", "axis"), _) => {
                    return Err(unsupported("that hold two parallel axes apart"));
                }
                _ => return Err(unsupported("between these two shapes")),
            },
            "coupling" => self.coupling(field(value, "coupling")?)?,
            _ => return Err("this kind of joint is not supported yet".to_owned()),
        };
        let mut legacy = json!({ "kind": legacy });
        for (key, value) in extra.as_object().into_iter().flatten() {
            *slot(&mut legacy, key)? = value.clone();
        }
        let pair = if swap { [b, a] } else { [a, b] };
        let connectors =
            pair.map(|side| json!({"frame":side.frame,"operand":side.operand,"moves":side.moves}));
        Ok(
            json!({"id":id,"name":feature.get("name"),"suppressed":suppressed,"as_placed":true,
            "operands":{"kind":"pair","value":{"connectors":connectors,"kind":legacy,
                "frame_sense":"aligned"}}}),
        )
    }

    fn motion(&self, value: &Value) -> Result<(&'static str, Value), String> {
        let motion = field(value, "motion")?;
        let family = match text(motion, "kind")? {
            "rigid" => "fixed",
            "revolute" => "revolute",
            "slider" => "slider",
            "cylindrical" => "cylindrical",
            "ball" => "ball",
            "planar" => "planar",
            _ => return Err("this kind of motion is not supported yet".to_owned()),
        };
        if motion
            .pointer("/value/axis")
            .and_then(Value::as_str)
            .is_some_and(|axis| axis != "z")
            || value.get("axes").is_some()
            || !list(value, "drives")?.is_empty()
        {
            return Err("motion about another axis is not supported yet".to_owned());
        }
        let offset = field(value, "offset")?;
        for key in ["x", "y", "angle"] {
            if self.number(offset, key)?.unwrap_or(0.0) != 0.0 {
                return Err("an offset across its axis is not supported yet".to_owned());
            }
        }
        let distance = self.number(offset, "z")?.unwrap_or(0.0);
        if family != "planar" && distance != 0.0 {
            return Err("an offset along its axis is not supported yet".to_owned());
        }
        let mut extra = json!({ "distance": distance });
        for limit in list(value, "limits")? {
            let key = match text(limit, "kind")? {
                "rotation" => "angular_limits",
                "translation" => "linear_limits",
                _ => return Err("this kind of limit is not supported yet".to_owned()),
            };
            if text(limit, "axis")? != "z" {
                return Err("a limit about another axis is not supported yet".to_owned());
            }
            let Some(range) = limit.get("limits") else {
                continue;
            };
            let mut bounds = json!({});
            for (from, to) in [("min", "minimum"), ("max", "maximum")] {
                if let Some(bound) = self.number(range, from)? {
                    *slot(&mut bounds, to)? = json!(bound);
                }
            }
            *slot(&mut extra, key)? = bounds;
        }
        Ok((family, extra))
    }

    fn coupling(&self, coupling: &Value) -> Result<(&'static str, Value), String> {
        let value = coupling.get("value").unwrap_or(&Value::Null);
        let radii = || -> Result<Value, String> {
            let [a, b] = list(value, "radii")? else {
                return Err("its radii are not stated".to_owned());
            };
            Ok(json!({"radii":[self.value(a)?, self.value(b)?]}))
        };
        let size = |key: &str| {
            self.number(value, key)?
                .ok_or_else(|| "its radius or pitch is not stated".to_owned())
        };
        Ok(match text(coupling, "kind")? {
            "gear" => ("gears", radii()?),
            "belt" => ("belt", radii()?),
            "rack_pinion" => ("rack_pinion", json!({"pitch_radius":size("pitch_radius")?})),
            "screw" => ("screw", json!({"pitch":size("pitch")?})),
            _ => return Err("this kind of coupling is not supported yet".to_owned()),
        })
    }

    /// The number under `key`, when the joint states one.
    fn number(&self, value: &Value, key: &str) -> Result<Option<f64>, String> {
        match value.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(number) => self.value(number).map(Some),
        }
    }

    /// A number the joint states, or that of the parameter it is bound to.
    fn value(&self, number: &Value) -> Result<f64, String> {
        let bound = |sign: f64| {
            number
                .get("value")
                .and_then(Value::as_str)
                .and_then(|id| self.parameters.get(id))
                .map(|value| sign * value)
        };
        match number.get("kind").and_then(Value::as_str) {
            Some("literal") => number.get("value").and_then(Value::as_f64),
            Some("parameter") => bound(1.0),
            Some("negated") => bound(-1.0),
            _ => None,
        }
        .filter(|value| value.is_finite())
        .ok_or_else(|| "one of its values can't be read yet".to_owned())
    }

    /// One connector. Its path starts in `owner`, the sub-assembly that holds the joint, or in
    /// the document.
    fn connector(&self, value: &Value, owner: Option<&str>) -> Result<Connector, String> {
        let family = text(value, "kind")?;
        let resolved = value
            .get("resolved")
            .ok_or("where its connector is can't be read yet")?;
        let origin = if family == "point" {
            vector(resolved)?
        } else {
            vector(field(resolved, "origin")?)?
        };
        let axis = |name: &str| vector(field(resolved, name)?);
        let (x, z) = match family {
            "frame" => (axis("x_axis")?, axis("z_axis")?),
            "plane" => (axis("x_axis")?, axis("normal")?),
            "axis" => {
                let z = axis("direction")?;
                (across(z), z)
            }
            "point" => ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            _ => return Err("this kind of connector is not supported yet".to_owned()),
        };
        let ([x0, x1, x2], [z0, z1, z2], [o0, o1, o2]) = (x, z, origin);
        let y = [z1 * x2 - z2 * x1, z2 * x0 - z0 * x2, z0 * x1 - z1 * x0];
        let [y0, y1, y2] = y;
        let frame = [[x0, y0, z0, o0], [x1, y1, z1, o1], [x2, y2, z2, o2]];
        let container = self.container(value, owner)?;
        let moves = 1 + container
            .get("occurrence")
            .into_iter()
            .chain(
                container
                    .get("occurrence_path")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten(),
            )
            .collect::<Vec<_>>()
            .split_last()
            .map_or(0, |(_, above)| {
                above
                    .iter()
                    .take_while(|step| {
                        step.as_str()
                            .is_some_and(|id| self.passed_through.contains(id))
                    })
                    .count()
            });
        Ok(Connector {
            family: family.to_owned(),
            operand: json!({"container":container,"subelements":[]}),
            frame,
            moves,
        })
    }

    /// The part a connector is on. Each of its picks names one, an element or two of it.
    fn container(&self, value: &Value, owner: Option<&str>) -> Result<Value, String> {
        const UNREAD: &str = "the part it joins can't be read yet";
        let [input] = list(value, "inputs")? else {
            return Err(UNREAD.to_owned());
        };
        let picks = input
            .pointer("/reference/value/picks")
            .filter(|picks| picks.get("kind").and_then(Value::as_str) == Some("named"))
            .and_then(|picks| picks.get("value"))
            .and_then(Value::as_array)
            .ok_or(UNREAD)?;
        let mut part: Option<Vec<&str>> = None;
        for pick in picks.iter().take(MAX_PATH) {
            let path = match pick.get("context") {
                None => {
                    // An element of another document is named after that document.
                    let named = pick.pointer("/native/value/value").and_then(Value::as_str);
                    if named.is_some_and(|name| name.contains('#')) {
                        return Err("it joins a part of another file directly, which is not \
                                    supported yet; place the part in the assembly first"
                            .to_owned());
                    }
                    Vec::new()
                }
                Some(context) => {
                    if text(context, "kind")? != "occurrence" {
                        return Err(UNREAD.to_owned());
                    }
                    let steps = list(context, "value")?;
                    if steps.len() > MAX_PATH {
                        return Err(UNREAD.to_owned());
                    }
                    steps
                        .iter()
                        .map(|step| step.pointer("/occurrence/value").and_then(Value::as_str))
                        .collect::<Option<Vec<_>>>()
                        .ok_or(UNREAD)?
                }
            };
            match &part {
                Some(known) if *known != path => {
                    return Err(
                        "one of its connectors is on two parts, which is not supported yet"
                            .to_owned(),
                    )
                }
                Some(_) => {}
                None => part = Some(path),
            }
        }
        let path = part.ok_or(UNREAD)?;
        if let Some((first, below)) = path.split_first() {
            return Ok(json!({"kind":"occurrence","occurrence":first,"occurrence_path":below}));
        }
        // The assembly itself: where it is placed, or the document.
        let Some(owner) = owner else {
            return Ok(json!({"kind":"root"}));
        };
        let mut placed = self
            .occurrences
            .iter()
            .filter(|row| row.get("prototype").and_then(Value::as_str) == Some(owner))
            .filter_map(|row| row.get("id").and_then(Value::as_str));
        let place = placed.next().ok_or(UNREAD)?;
        Ok(json!({"kind":"occurrence","occurrence":place}))
    }
}

fn literal(value: &Value) -> Option<&Value> {
    (value.get("kind").and_then(Value::as_str) == Some("literal"))
        .then(|| value.get("value"))
        .flatten()
}

/// A Distance joint in a form SolidCraft has no joint for.
fn unsupported(what: &str) -> String {
    format!("Distance joints {what} are not supported yet")
}

fn vector(value: &Value) -> Result<[f64; 3], String> {
    let part = |name: &str| {
        value
            .get(name)
            .and_then(Value::as_f64)
            .filter(|number| number.is_finite())
            .ok_or_else(|| "where its connector is can't be read yet".to_owned())
    };
    Ok([part("x")?, part("y")?, part("z")?])
}

/// A direction at a right angle to a unit direction.
fn across([x, y, z]: [f64; 3]) -> [f64; 3] {
    // The world axis farthest from it, so the result is never short.
    let [a, b, c] = if x.abs() <= y.abs() && x.abs() <= z.abs() {
        [0.0, -z, y]
    } else if y.abs() <= z.abs() {
        [z, 0.0, -x]
    } else {
        [-y, x, 0.0]
    };
    let size = (a * a + b * b + c * c).sqrt();
    if size > 0.0 {
        [a / size, b / size, c / size]
    } else {
        [1.0, 0.0, 0.0]
    }
}

#[cfg(test)]
mod tests;
