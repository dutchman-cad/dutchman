//! Saved steps that work on whole bodies: combine, mirror, move, split by a plane, and remove.
//! A history with one of them is written as named bodies, so that a later step finds each body
//! by the name SolidCraft gives it.

use std::collections::HashMap;

use serde_json::{json, Value};

use crate::saved::{only, Frame, NEUTRAL};

/// Whether `kind` is one of the steps on whole bodies.
pub(crate) fn is_step(kind: &str) -> bool {
    matches!(kind, "combine" | "mirror" | "move" | "split" | "remove")
}

fn kind_of(row: &Value) -> &str {
    row.get("type").and_then(Value::as_str).unwrap_or("unknown")
}

/// Whether the history of `row` has to be written as named bodies.
pub(crate) fn needs_bodies(row: &Value) -> bool {
    is_step(kind_of(row)) || row.get("only_bodies").is_some()
}

/// The rows with the bodies a feature is limited to marked for the macro. The limit stays
/// under its own name on every other kind of step, which refuses it.
pub(crate) fn scoped(mut rows: Vec<Value>) -> Vec<Value> {
    for row in &mut rows {
        let feature = matches!(
            kind_of(row),
            "box"
                | "cylinder"
                | "extrude"
                | "revolve"
                | "loft"
                | "sweep"
                | "hole"
                | "sphere"
                | "torus"
                | "cone"
                | "wedge"
                | "pipe"
                | "rib"
        );
        let named = row
            .get("participants")
            .and_then(Value::as_array)
            .is_some_and(|names| !names.is_empty() && names.iter().all(|name| name != "*"));
        // An extrude or pipe names the bodies it works on as targets.
        let targets = matches!(kind_of(row), "extrude" | "pipe")
            && row
                .get("targets")
                .and_then(Value::as_array)
                .is_some_and(|names| !names.is_empty());
        if targets && !named {
            if let Some(fields) = row.as_object_mut() {
                if let Some(names) = fields.remove("targets") {
                    fields.insert("only_bodies".to_owned(), names);
                }
            }
            continue;
        }
        if !(feature && named) {
            continue;
        }
        if let Some(fields) = row.as_object_mut() {
            if let Some(names) = fields.remove("participants") {
                fields.insert("only_bodies".to_owned(), names);
            }
        }
    }
    rows
}

/// A step that a mirror may repeat.
struct Seed {
    name: String,
    kind: String,
    operation: Option<String>,
}

/// Checks every step on whole bodies among the prepared rows, and puts each in the terms the
/// macro reads: planes as frames, and mirrored features by name.
pub(crate) fn prepare(rows: &mut [Value]) -> Result<(), String> {
    let text = |row: &Value, key: &str| row.get(key).and_then(Value::as_str).map(str::to_owned);
    let seeds: HashMap<u64, Seed> = rows
        .iter()
        .filter(|row| kind_of(row) != "sketch")
        .filter_map(|row| {
            let seed = Seed {
                name: text(row, "name")?,
                kind: kind_of(row).to_owned(),
                operation: text(row, "operation"),
            };
            Some((row.get("id")?.as_u64()?, seed))
        })
        .collect();
    for row in rows.iter_mut().filter(|row| is_step(kind_of(row))) {
        let name = text(row, "name").unwrap_or_else(|| "feature".to_owned());
        check(row, &seeds).map_err(|why| format!("feature {name:?}: {why}"))?;
    }
    Ok(())
}

/// The names in the list `key` of `row`, each once.
fn names<'a>(row: &'a Value, key: &str) -> Result<Vec<&'a str>, String> {
    let Some(list) = row.get(key).and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut found = Vec::new();
    for name in list {
        let name = name
            .as_str()
            .ok_or_else(|| format!("its {key} list is not a list of names"))?;
        if found.contains(&name) {
            return Err(format!(
                "a body named twice in its {key} list is not supported yet"
            ));
        }
        found.push(name);
    }
    Ok(found)
}

fn check(row: &mut Value, seeds: &HashMap<u64, Seed>) -> Result<(), String> {
    let kind = kind_of(row).to_owned();
    let keys: &[&str] = match kind.as_str() {
        "combine" => &["target", "tools", "operation", "keep_tools", "offset"],
        "mirror" => &["features", "plane", "bodies", "combine"],
        "move" => &[
            "bodies",
            "translate",
            "rotate_axis",
            "origin",
            "angle",
            "copy",
            "copy_frames",
        ],
        "split" => &["body", "plane", "keep_name_at"],
        _ => &["bodies"],
    };
    only(row, keys, NEUTRAL)?;
    match kind.as_str() {
        "combine" => {
            let target = row
                .get("target")
                .and_then(Value::as_str)
                .ok_or("it has no target")?;
            let tools = names(row, "tools")?;
            if tools.is_empty() {
                return Err("it has no tool bodies".to_owned());
            }
            if tools.contains(&target) {
                return Err("a body cannot be combined with itself".to_owned());
            }
            let grown = row.get("offset").is_some_and(|offset| !offset.is_null());
            if grown && row.get("operation").and_then(Value::as_str) != Some("cut") {
                return Err("a clearance on anything but a cut is not supported yet".to_owned());
            }
            match row.get("operation").and_then(Value::as_str) {
                Some("join" | "new_body" | "cut") | None => {}
                Some("intersect") if tools.len() == 1 => {}
                Some("intersect") => {
                    return Err("intersecting with several tools is not supported yet".to_owned());
                }
                Some(_) => return Err("this operation is not supported yet".to_owned()),
            }
        }
        "mirror" => {
            let bodies = !names(row, "bodies")?.is_empty();
            frame(row)?;
            let features = row
                .get_mut("features")
                .and_then(Value::as_array_mut)
                .filter(|features| !features.is_empty());
            match features {
                Some(_) if bodies => {
                    return Err("mirroring features and bodies at once is not supported yet".into())
                }
                Some(features) => {
                    for feature in features {
                        let seed = feature
                            .as_u64()
                            .and_then(|id| seeds.get(&id))
                            .ok_or("it repeats a feature that was left out")?;
                        repeatable(seed)?;
                        *feature = Value::from(seed.name.as_str());
                    }
                }
                None if bodies => {}
                None => return Err("it has nothing to mirror".to_owned()),
            }
        }
        "move" => {
            if names(row, "bodies")?.is_empty() {
                return Err("moving anything but bodies by name is not supported yet".to_owned());
            }
            if row
                .get("translate")
                .and_then(Value::as_array)
                .is_none_or(|by| by.len() != 3)
            {
                return Err("it has no distance".to_owned());
            }
            // A copy of a body that is not placed elsewhere is taken as it is.
            let placed = row
                .get("copy_frames")
                .and_then(Value::as_array)
                .is_some_and(|frames| frames.iter().any(|frame| !identity(frame)));
            if placed {
                return Err("copies between placed components are not supported yet".to_owned());
            }
        }
        "split" => {
            if row.get("body").and_then(Value::as_str).is_none() {
                return Err("it has no body".to_owned());
            }
            frame(row)?;
        }
        _ => {
            if names(row, "bodies")?.is_empty() {
                return Err("removing anything but bodies by name is not supported yet".to_owned());
            }
        }
    }
    Ok(())
}

/// Whether a PartDesign mirror can repeat `seed` as SolidCraft does.
fn repeatable(seed: &Seed) -> Result<(), String> {
    match seed.kind.as_str() {
        "hole" => Ok(()),
        "extrude" | "revolve" | "loft" | "sweep" | "sphere" | "torus" => {
            match seed.operation.as_deref() {
                Some("join" | "cut") => Ok(()),
                _ => Err("mirroring a feature that makes a body is not supported yet".to_owned()),
            }
        }
        "saved_fillet" | "saved_chamfer" => {
            Err("mirroring a fillet or chamfer step is not supported yet".to_owned())
        }
        other => Err(format!("mirroring a {other} step is not supported yet")),
    }
}

/// Writes the plane of `row` as a frame.
fn frame(row: &mut Value) -> Result<(), String> {
    let plane = row.get_mut("plane").ok_or("it has no plane")?;
    let frame = Frame::of(plane)
        .map_err(|_| "planes of this kind are not supported yet for this step".to_owned())?;
    *plane = json!({"type": "custom", "plane":
        {"origin": frame.origin, "x_dir": frame.x, "y_dir": frame.y}});
    Ok(())
}

/// Whether a saved placement moves nothing.
pub(crate) fn identity(frame: &Value) -> bool {
    (0..4).all(|i| {
        (0..4).all(|j| {
            let want = if i == j { 1.0 } else { 0.0 };
            frame
                .get(i)
                .and_then(|row| row.get(j))
                .and_then(Value::as_f64)
                .is_some_and(|value| (value - want).abs() <= 1e-9)
        })
    })
}

/// Goes after the multi-body functions. Each body keeps the name SolidCraft gives it. A copy of
/// a body is a new Body on a binder of the feature the source ended with, so that it follows an
/// edit of the source but not the steps made on the source afterwards.
pub(crate) const PRELUDE: &str = r#"
place_feature = rebuild_bodies

def named_body(states, name, row):
    for state in states:
        if state.get('name') == name:
            return state
    raise RuntimeError('No body is called %s: %s' % (name, row['name']))

def free_name(states, base):
    taken = set(state.get('name') for state in states)
    name, number = base, 2
    while name in taken:
        name, number = '%s (%d)' % (base, number), number + 1
    return name

def checked(obj, row):
    doc.recompute()
    if not obj.isValid() or obj.Shape.isNull() or not obj.Shape.isValid() or not obj.Shape.Solids:
        raise RuntimeError('Feature failed: ' + row['name'])

def snapshot(state, row):
    obj = doc.addObject('PartDesign::SubShapeBinder', 'Snapshot')
    obj.Label = row['name'] + ' source'
    attach(obj)
    obj.Support = [(state['tip'], [''])]
    checked(obj, row)
    visible(obj, False)
    return obj

def body_on(label, source, name, row):
    body = doc.addObject('PartDesign::Body', 'Body')
    body.Label = label
    attach(body)
    body.BaseFeature = source
    doc.recompute()
    if body.Tip is None:
        raise RuntimeError('Feature failed: ' + row['name'])
    checked(body.Tip, row)
    return {'body': body, 'objects': {}, 'names': {}, 'tip': body.Tip, 'name': name}

def add_tip(state, obj, row):
    obj.Label = row['name']
    checked(obj, row)
    visible(state['tip'], False)
    visible(obj, True)
    state['body'].Tip = obj
    state['tip'] = obj

def step_body(state, kind, label):
    state['body'].Tip = state['tip']
    return state['body'].newObject(kind, label)

def mirror_datum(body, placement):
    datum = body.newObject('PartDesign::Plane', 'MirrorPlane')
    datum.MapMode = 'Deactivated'
    datum.Placement = placement
    visible(datum, False)
    return datum

def step_combine(row, states):
    target = named_body(states, row['target'], row)
    tools = [named_body(states, name, row) for name in row['tools']]
    bodies = []
    for tool in tools:
        if row.get('keep_tools'):
            label = tool['body'].Label + ' (tool)'
            bodies.append(body_on(label, snapshot(tool, row), None, row)['body'])
        else:
            states.remove(tool)
            bodies.append(tool['body'])
    obj = step_body(target, 'PartDesign::Boolean', 'Boolean')
    obj.setObjects(bodies)
    obj.Type = {'cut': 'Cut', 'intersect': 'Common'}.get(row.get('operation'), 'Fuse')
    add_tip(target, obj, row)
    for body in bodies:
        visible(body, False)

def step_mirror(row, states):
    placement = plane(row['plane'])
    normal = placement.Rotation.multVec(App.Vector(0,0,1))
    if row.get('features'):
        owners = [s for s in states if all(name in s['names'] for name in row['features'])]
        if len(owners) != 1:
            raise RuntimeError('Mirrored features do not belong to one body: ' + row['name'])
        owner = owners[0]
        datum = mirror_datum(owner['body'], placement)
        obj = step_body(owner, 'PartDesign::Mirrored', 'Mirrored')
        obj.Originals = [owner['names'][name] for name in row['features']]
        obj.MirrorPlane = (datum, [''])
        add_tip(owner, obj, row)
        owner['names'][row['name']] = obj
        return
    sources = [named_body(states, name, row) for name in row['bodies']]
    wanted = row.get('body_names') or []
    for index, source in enumerate(sources):
        if row.get('combine'):
            datum = mirror_datum(source['body'], placement)
            before = len(source['tip'].Shape.Solids)
            obj = step_body(source, 'PartDesign::Mirrored', 'Mirrored')
            obj.TransformMode = 'Whole shape'
            obj.MirrorPlane = (datum, [''])
            add_tip(source, obj, row)
            # SolidCraft makes a body of each piece that does not touch.
            if len(obj.Shape.Solids) > before:
                raise RuntimeError('A mirrored copy that does not touch its body is not supported yet: ' + row['name'])
        else:
            mirrored = doc.addObject('Part::Mirroring', 'Mirroring')
            mirrored.Label = row['name']
            attach(mirrored)
            mirrored.Source = snapshot(source, row)
            mirrored.Base = placement.Base
            mirrored.Normal = normal
            checked(mirrored, row)
            visible(mirrored, False)
            base = (wanted[index] if index < len(wanted) else '') or source['name']
            name = free_name(states, base)
            states.append(body_on(name, mirrored, name, row))

def step_move(row, states):
    by = App.Vector(*[quantity(value) for value in row['translate']])
    turn = App.Rotation(vector(row.get('rotate_axis') or [0,0,1]), quantity(row.get('angle') or '0 deg'))
    motion = App.Placement(by, turn, vector(row.get('origin') or [0,0,0]))
    sources = [named_body(states, name, row) for name in row['bodies']]
    wanted = row.get('body_names') or []
    for index, source in enumerate(sources):
        label = source['body'].Label
        if row.get('copy'):
            base = (wanted[index] if index < len(wanted) else '') or source['name']
            label = free_name(states, base)
        state = body_on(label, snapshot(source, row), label if row.get('copy') else source['name'], row)
        # The placement of the body's first feature is the move, and can be edited.
        moved = state['tip']
        moved.Label = row['name']
        moved.Placement = motion.multiply(moved.Placement)
        checked(moved, row)
        if row.get('copy'):
            states.append(state)
        else:
            visible(source['body'], False)
            states[states.index(source)] = state

def step_split(row, states):
    source = named_body(states, row['body'], row)
    placement = plane(row['plane'])
    shape = source['tip'].Shape
    if len(shape.Solids) != 1:
        raise RuntimeError('Splitting a body of several pieces is not supported yet: ' + row['name'])
    box = shape.BoundBox
    # Well past the body on every side, so that it still cuts through after an edit.
    reach = 10 * (box.DiagonalLength + (box.Center - placement.Base).Length) + 100
    pieces = []
    # The side the plane faces comes first, and keeps the body's name.
    for below in (-reach, 0):
        piece = body_on(source['body'].Label, snapshot(source, row), None, row)
        cutter = step_body(piece, 'PartDesign::SubtractiveBox', 'Split')
        cutter.Length, cutter.Width, cutter.Height = 2 * reach, 2 * reach, reach
        corner = placement.multVec(App.Vector(-reach, -reach, below))
        cutter.Placement = App.Placement(corner, placement.Rotation)
        add_tip(piece, cutter, row)
        kept = piece['tip'].Shape
        if len(kept.Solids) != 1 or not 0 < kept.Volume < shape.Volume * (1 - 1e-9):
            raise RuntimeError('The plane does not split the body in two: ' + row['name'])
        pieces.append(piece)
    if row.get('keep_name_at') is not None:
        point = vector(row['keep_name_at'])
        inside = [p['tip'].Shape.Solids[0].isInside(point, 1e-6, True) for p in pieces]
        if inside.count(True) != 1:
            raise RuntimeError('The point that keeps the name is not on one piece: ' + row['name'])
        if inside[1]:
            pieces.reverse()
    visible(source['body'], False)
    first, second = pieces
    first['name'] = source['name']
    states[states.index(source)] = first
    wanted = (row.get('body_names') or [''])[0]
    taken = [state.get('name') for state in states]
    name = wanted if wanted and wanted not in taken else '%s (1)' % source['name']
    while name in taken:
        name += "'"
    second['name'] = name
    second['body'].Label = name
    states.append(second)

def step_remove(row, states):
    for state in [named_body(states, name, row) for name in row['bodies']]:
        states.remove(state)
        visible(state['body'], False)

whole_steps = {'combine': step_combine, 'mirror': step_mirror, 'move': step_move,
               'split': step_split, 'remove': step_remove}

def rebuild_bodies(row, states, sketch_rows):
    if row['type'] in whole_steps:
        whole_steps[row['type']](row, states)
        return
    operation = row.get('operation', 'join')
    if row['type'] != 'sketch' and row.get('only_bodies') and operation != 'new_body':
        chosen = [named_body(states, name, row) for name in row['only_bodies']]
        if row['type'] == 'hole' or operation == 'cut':
            if not [state for state in chosen if body_try(row, state, sketch_rows)]:
                raise RuntimeError('Feature removes material from no body: ' + row['name'])
        elif len(chosen) == 1:
            body_apply(row, chosen[0], sketch_rows)
        else:
            raise RuntimeError('A join with several chosen bodies is not supported yet: ' + row['name'])
        return
    count = len(states)
    place_feature(row, states, sketch_rows)
    if len(states) > count:
        states[-1]['name'] = (row.get('body_names') or [None])[0]

"#;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn block(id: u64, name: &str, operation: &str) -> Value {
        json!({"id": id, "name": name, "type": "extrude", "operation": operation})
    }

    fn checked(row: Value) -> Result<Value, String> {
        let mut rows = [block(1, "Block", "new_body"), block(2, "Pin", "join"), row];
        prepare(&mut rows)?;
        Ok(rows[2].clone())
    }

    #[test]
    fn a_mirror_takes_its_plane_as_a_frame_and_its_features_by_name() {
        let row = json!({"id": 3, "name": "Twin", "type": "mirror", "combine": true,
            "features": [2], "plane": {"type": "origin", "name": "YZ"}});
        let row = checked(row).unwrap();
        assert_eq!(row["features"], json!(["Pin"]));
        assert_eq!(row["plane"]["plane"]["x_dir"], json!([0.0, 1.0, 0.0]));
        assert!(needs_bodies(&row));
    }

    #[test]
    fn settings_of_whole_body_steps_are_refused_by_name() {
        let why = |row: Value| checked(row).unwrap_err();
        let combine = |extra: &str, value: Value| {
            let mut row = json!({"id": 3, "name": "Merge", "type": "combine", "operation": "cut",
                "target": "Body1", "tools": ["Tool"]});
            row[extra] = value;
            row
        };
        for key in ["offset_faces", "placement", "tool_features"] {
            assert!(why(combine(key, json!(["1"]))).contains(key), "{key}");
        }
        assert!(why(combine("tools", json!(["Body1"]))).contains("itself"));
        let mut grown = combine("offset", json!("1 mm"));
        assert!(checked(grown.clone()).is_ok());
        grown["operation"] = json!("join");
        assert!(why(grown).contains("clearance"));
        let mut both = combine("tools", json!(["A", "B"]));
        both["operation"] = json!("intersect");
        assert!(why(both).contains("several tools"));
        let moved = json!({"id": 3, "name": "Go", "type": "move", "bodies": ["Body1"],
            "translate": ["1 mm", "0 mm", "0 mm"], "rotate_about": {"type": "edge"}});
        assert!(why(moved).contains("rotate_about"));
        let split = json!({"id": 3, "name": "Cut", "type": "split", "body": "Body1",
            "plane": {"type": "origin", "name": "XY"}, "sketch": 1});
        assert!(why(split).contains("sketch"));
        let mirror = json!({"id": 3, "name": "Twin", "type": "mirror", "features": [1],
            "plane": {"type": "origin", "name": "YZ"}});
        assert!(why(mirror).contains("makes a body"));
    }

    #[test]
    fn a_feature_limited_to_named_bodies_says_so() {
        let row = |names: Value| json!({"type": "extrude", "participants": names});
        let rows = scoped(vec![row(json!(["Body1"])), row(json!(["*"]))]);
        assert_eq!(rows[0]["only_bodies"], json!(["Body1"]));
        assert!(rows[1].get("only_bodies").is_none());
        assert!(needs_bodies(&rows[0]) && !needs_bodies(&rows[1]));
        let target = scoped(vec![json!({"type": "extrude", "targets": ["Body1"]})]);
        assert_eq!(target[0]["only_bodies"], json!(["Body1"]));
    }
}
