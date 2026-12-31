//! A component's own joint, or an inserted design's, is stated once, with the ids of the
//! occurrences in one placement of that component or design. A row that states its `owner` is
//! written here in every placement of it, each with the occurrences of that placement. A row
//! without one is too, unless every placement of the component that holds its parts is written as
//! the same component.
use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::{as_built, compose, facing, inverse, products, Joint, Located, Placement3x4, IDENTITY};

const MAX_ROWS: usize = 100_000;
/// On a row of a definition placed more than once: the occurrence that holds the parts of the
/// placement it is written in, and of the first placement.
const HOLDER: &str = "copy_holder";
const FIRST: &str = "first_copy_holder";
const NOT_CERTAIN: &str = "a copy of its component doesn't hold exactly one of each part it \
    joins, so it is left out there; add the joint in SolidCraft after converting";
const NOT_HELD_HERE: &str = "the file states this joint once, and the stored parts of a copy \
    don't hold it, so it is left out there; add the joint in SolidCraft after converting";
const STATED_VALUE: &str = "its parts aren't stored where it holds them; the file states it once \
    for several copies, so it is written at the stated value, which may be another copy's, and the \
    parts will move to it";
const TOO_MANY: &str = "too many copies of joints to write them all";

/// Writes each row that states its `owner` in every placement of that definition.
pub(super) fn per_placement(document: &mut Value) {
    let tree = Tree::of(document);
    let Some(rows) = document
        .pointer_mut("/model/assembly_joints")
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    let mut out = Vec::with_capacity(rows.len());
    for mut row in std::mem::take(rows) {
        match tree.unstated_owner(&row) {
            Unstated::None => {}
            Unstated::Owner(owner) => {
                if let Some(fields) = row.as_object_mut() {
                    fields.insert("owner".to_owned(), json!(owner));
                }
            }
            Unstated::NotSaid => {
                out.push(left_out(&row, super::NOT_SAID));
                continue;
            }
        }
        let placements = row
            .get("operands")
            .and(row.get("owner"))
            .and_then(Value::as_str)
            .and_then(|owner| tree.placements.get(owner));
        let Some(placements) = placements else {
            out.push(row);
            continue;
        };
        let first = placements.first().and_then(|id| tree.holder(id));
        let several = placements.len() > 1;
        for (number, placement) in placements.iter().enumerate() {
            let mark = |row: &mut Value| {
                if let Some(fields) = row.as_object_mut().filter(|_| several) {
                    fields.insert(HOLDER.to_owned(), json!(tree.holder(placement)));
                    fields.insert(FIRST.to_owned(), json!(first));
                }
            };
            let full = number > 0 && out.len() >= MAX_ROWS;
            let mut copy = if full {
                left_out(&row, TOO_MANY)
            } else {
                match tree.rebased(&row, placement) {
                    Some(copy) => copy,
                    // The first placement is the one the row already names, unless a part is
                    // missing there: its id then belongs to the next copy that holds it.
                    None if number == 0 && (!several || tree.names_only(&row, placement)) => {
                        row.clone()
                    }
                    None => left_out(&row, NOT_CERTAIN),
                }
            };
            mark(&mut copy);
            out.push(copy);
            if full {
                break;
            }
        }
    }
    *rows = out;
}

fn left_out(row: &Value, reason: &str) -> Value {
    json!({"id": row.get("id"), "name": row.get("name"),
        "suppressed": row.get("suppressed"), "frame_projection_error": reason})
}

/// The component and source joint that `row` is one copy of, where the component is placed more
/// than once.
pub(super) fn copy_source(row: &Value) -> Option<(String, String)> {
    row.get(HOLDER)?;
    let text = |key| row.get(key).and_then(Value::as_str).map(str::to_owned);
    Some((text("owner")?, text("id")?))
}

/// Keeps what says which copy `row` is on the row `left` that leaves it out.
pub(super) fn keep_marks(row: &Value, left: &mut Value) {
    if let Some(fields) = left.as_object_mut() {
        for mark in [HOLDER, FIRST] {
            if let Some(value) = row.get(mark) {
                fields.insert(mark.to_owned(), value.clone());
            }
        }
    }
}

/// The path that what the occurrence `holder` holds is written through, and how deep the holder
/// itself is. Copies that hold the same are written through the first one built.
fn content<'p>(
    holder: Option<&Value>,
    paths: &'p BTreeMap<&str, Located>,
    places: &BTreeMap<&[usize], &str>,
) -> Option<(&'p Located, Vec<usize>)> {
    let holder = paths.get(holder?.as_str()?)?;
    let mut child = holder.own.clone();
    child.push(0);
    let through = places
        .get(child.as_slice())
        .and_then(|id| paths.get(*id))
        .and_then(|child| child.path.split_last())
        .map_or_else(|| holder.path.clone(), |(_, above)| above.to_vec());
    Some((holder, through))
}

/// Writes both sides of a component's own joint through one copy of it. A side that is the
/// copy itself would otherwise stay there while the other went to the copy that was built first.
pub(super) fn into_one_copy(
    row: &Value,
    a: &mut Located,
    b: &mut Located,
    paths: &BTreeMap<&str, Located>,
    places: &BTreeMap<&[usize], &str>,
) {
    let Some((holder, through)) = content(row.get(HOLDER), paths, places) else {
        return;
    };
    let depth = holder.own.len();
    if !(a.own.starts_with(&holder.own) && b.own.starts_with(&holder.own)) {
        return;
    }
    // Both inside one of several copies further down are already written through its first.
    let further = |side: &Located| {
        side.shared.is_some_and(|shared| shared > depth) && side.path.starts_with(&through)
    };
    if further(a) && further(b) {
        return;
    }
    for side in [a, b] {
        let mut path = through.clone();
        path.extend(side.own.iter().skip(depth));
        side.path = path;
    }
}

/// Where a definition is placed more than once, each placement's stored parts count: a joint
/// they hold takes the angle or distance measured there, not another placement's. One they don't
/// hold stays as stated in the first placement, and the report says so. In another one it is left
/// out, as the source states no value for it, except in a rigid group, which holds its members as
/// each placement stores them.
pub(super) fn proven(
    row: &Value,
    result: Result<(Joint, Option<String>, bool), String>,
    paths: &BTreeMap<&str, Located>,
    places: &BTreeMap<&[usize], &str>,
    worlds: &BTreeMap<&str, Placement3x4>,
) -> Result<(Joint, Option<String>, bool), String> {
    let (mut joint, mut changed, copy) = result?;
    if row.get(FIRST).is_none() || joint.suppressed {
        return Ok((joint, changed, copy));
    }
    let world = |path: &[usize]| {
        if path.is_empty() {
            return Some(IDENTITY);
        }
        places.get(path).and_then(|id| worlds.get(*id).copied())
    };
    let (a, b) = world(&joint.a)
        .zip(world(&joint.b))
        .ok_or_else(|| NOT_HELD_HERE.to_owned())?;
    // Placements that hold the same are one copy to the report and to the solver.
    let through = |mark: &str| content(row.get(mark), paths, places).map(|(_, through)| through);
    let first = through(HOLDER) == through(FIRST);
    let rigid_group = row
        .get("id")
        .and_then(Value::as_str)
        .is_some_and(|id| id.contains(":member:"));
    let mut add = |note: String| {
        changed = Some(match changed.take() {
            Some(changed) => format!("{changed}; {note}"),
            None => note,
        });
    };
    match as_built(&a, &b, &joint) {
        Some((motion, frame_b, note)) => {
            joint.motion = motion;
            joint.frame_b = frame_b;
            if let Some(note) = note {
                add(note);
            }
        }
        None if first => {
            if !joint.as_built_group {
                add(STATED_VALUE.to_owned());
            }
        }
        None if rigid_group => {
            let meeting = compose(&compose(&a, &joint.frame_a), &facing(joint.flip));
            joint.frame_b = compose(&inverse(&b), &meeting);
        }
        None => return Err(NOT_HELD_HERE.to_owned()),
    }
    Ok((joint, changed, copy))
}

/// How many copies of each joint are left out for each reason.
pub(super) type Copies<'a> = BTreeMap<(&'a str, &'a str), usize>;

fn copy_reason<'a, T>(row: &'a Value, result: &'a Result<T, String>) -> Option<(&'a str, &'a str)> {
    row.get(FIRST)?;
    let reason = result.as_ref().err()?;
    Some((row.get("id")?.as_str()?, reason.as_str()))
}

pub(super) fn copies_left_out<'a, T>(
    rows: &[&'a Value],
    resolved: &'a [Result<T, String>],
) -> Copies<'a> {
    let mut copies = Copies::new();
    for (&row, result) in rows.iter().zip(resolved) {
        if let Some(key) = copy_reason(row, result) {
            *copies.entry(key).or_insert(0) += 1;
        }
    }
    copies
}

/// What ends the report line of `row`, or `None` when the line of another copy stands for it.
pub(super) fn line_end<'a, T>(
    row: &'a Value,
    result: &'a Result<T, String>,
    copies: &mut Copies<'a>,
) -> Option<String> {
    let Some(key) = copy_reason(row, result) else {
        return Some(String::new());
    };
    copies.remove(&key).map(|count| {
        if count > 1 {
            format!(" ({count} copies)")
        } else {
            String::new()
        }
    })
}

/// What a row without an `owner` leaves open about the copies its parts are in.
enum Unstated {
    /// Nothing: each part it names is placed once, or every copy is written as one component.
    None,
    /// This component is written more than once, and it holds every part the row names.
    Owner(String),
    /// The parts aren't all in one component, so nothing says which copy is meant.
    NotSaid,
}

struct Node {
    parent: Option<String>,
    definition: Option<String>,
    /// What the row states besides its own id and what holds it.
    state: Value,
    /// The root component placement of a design, which no path names.
    root: bool,
}

/// The placed occurrences of a document.
struct Tree {
    nodes: BTreeMap<String, Node>,
    children: BTreeMap<Option<String>, Vec<String>>,
    /// The occurrences that place each definition, in document order.
    placements: BTreeMap<String, Vec<String>>,
    /// The placed occurrences that are each occurrence of the source.
    uses: BTreeMap<String, Vec<String>>,
}

/// The id the source gives the occurrence `id`, the same in every copy.
fn source(id: &str) -> String {
    products::source_occurrence_id(id).into_owned()
}

impl Tree {
    fn of(document: &Value) -> Self {
        let mut tree = Self {
            nodes: BTreeMap::new(),
            children: BTreeMap::new(),
            placements: BTreeMap::new(),
            uses: BTreeMap::new(),
        };
        let rows = document
            .pointer("/model/occurrences")
            .and_then(Value::as_array);
        for row in rows.into_iter().flatten() {
            let Some(id) = row.get("id").and_then(Value::as_str) else {
                continue;
            };
            let parent = row
                .pointer("/parent/occurrence")
                .and_then(Value::as_str)
                .map(str::to_owned);
            tree.children
                .entry(parent.clone())
                .or_default()
                .push(id.to_owned());
            let definition = row
                .pointer("/prototype/definition")
                .and_then(Value::as_str)
                .map(str::to_owned);
            if let Some(definition) = definition.clone() {
                tree.placements
                    .entry(definition)
                    .or_default()
                    .push(id.to_owned());
            }
            tree.uses.entry(source(id)).or_default().push(id.to_owned());
            let mut state = row.clone();
            if let Some(fields) = state.as_object_mut() {
                fields.retain(|key, _| !matches!(key.as_str(), "id" | "parent" | "ordinal"));
            }
            let root = row.get("file_root_component").and_then(Value::as_bool) == Some(true);
            let node = Node {
                parent,
                definition,
                state,
                root,
            };
            tree.nodes.insert(id.to_owned(), node);
        }
        tree
    }

    /// The component that holds the occurrence `id`.
    fn component_around(&self, id: &str) -> Option<&str> {
        let parent = self.nodes.get(id)?.parent.as_deref()?;
        self.nodes.get(parent)?.definition.as_deref()
    }

    /// Which component `row` belongs to where it names a part by an id that several copies of a
    /// component share, and doesn't state the component.
    fn unstated_owner(&self, row: &Value) -> Unstated {
        if row.get("owner").is_some_and(Value::is_string) {
            return Unstated::None;
        }
        let named: Vec<Option<&Vec<String>>> = ["connector", "connectors/0", "connectors/1"]
            .iter()
            .filter_map(|side| row.pointer(&format!("/operands/value/{side}/operand/container")))
            .map(|container| self.uses.get(container.get("occurrence")?.as_str()?))
            .collect();
        let Some(several) = named.iter().flatten().find(|uses| uses.len() > 1) else {
            return Unstated::None;
        };
        let around = |uses: &Vec<String>| uses.first().and_then(|id| self.component_around(id));
        let Some(owner) = around(several) else {
            return Unstated::NotSaid;
        };
        if !named
            .iter()
            .all(|uses| uses.is_some_and(|uses| around(uses) == Some(owner)))
        {
            return Unstated::NotSaid;
        }
        let mut copies = self.placements.get(owner).into_iter().flatten();
        let first = copies.next();
        if first.is_some_and(|first| copies.all(|copy| self.written_as_one(first, copy))) {
            return Unstated::None;
        }
        Unstated::Owner(owner.to_owned())
    }

    /// Whether two placements of a component are written as one component, with one joint: they
    /// hold the same, side by side. Below different holders each is built again, and so is each
    /// insertion of another design.
    fn written_as_one(&self, a: &str, b: &str) -> bool {
        let (Some(first), Some(second)) = (self.nodes.get(a), self.nodes.get(b)) else {
            return false;
        };
        let local = |node: &Node| super::scope(&node.state) == Some("local");
        first.parent == second.parent && local(first) && local(second) && self.alike(a, b, 0)
    }

    /// Whether two placements of a component hold the same, all the way down.
    fn alike(&self, a: &str, b: &str, depth: usize) -> bool {
        let children = |id: &str| -> Vec<&str> { self.held(Some(id)).collect() };
        let (first, second) = (children(a), children(b));
        depth <= super::MAX_DEPTH
            && first.len() == second.len()
            && first.iter().zip(&second).all(|(a, b)| {
                source(a) == source(b)
                    && self.nodes.get(*a).map(|node| &node.state)
                        == self.nodes.get(*b).map(|node| &node.state)
                    && self.alike(a, b, depth + 1)
            })
    }

    /// The occurrence that holds the design's contents: for a root component, what holds that.
    fn holder(&self, placement: &str) -> Option<&str> {
        let (id, node) = self.nodes.get_key_value(placement)?;
        if node.root {
            node.parent.as_deref()
        } else {
            Some(id)
        }
    }

    fn held(&self, at: Option<&str>) -> impl Iterator<Item = &str> {
        self.children
            .get(&at.map(str::to_owned))
            .into_iter()
            .flatten()
            .map(String::as_str)
    }

    /// The one chain from `at` down to the occurrence with this source id: a child of it, or a
    /// child of the root component of a design placed there.
    fn step(&self, at: Option<&str>, wanted: &str) -> Option<Vec<String>> {
        let mut found = Vec::new();
        for child in self.held(at) {
            if self.nodes.get(child).is_some_and(|node| node.root) {
                found.extend(
                    self.held(Some(child))
                        .filter(|inner| source(inner) == wanted)
                        .map(|inner| vec![child.to_owned(), inner.to_owned()]),
                );
            } else if source(child) == wanted {
                found.push(vec![child.to_owned()]);
            }
        }
        let one = found.pop()?;
        found.is_empty().then_some(one)
    }

    /// Whether the occurrence `id` is `placement`, what holds its contents, or inside either.
    fn within(&self, id: &str, placement: &str) -> bool {
        let holder = self.holder(placement);
        let mut at = Some(id);
        for _ in 0..=super::MAX_DEPTH {
            let Some((id, node)) = at.and_then(|id| self.nodes.get_key_value(id)) else {
                return false;
            };
            // The document itself holds everything placed in it.
            if holder.is_none_or(|holder| holder == id) || id == placement {
                return true;
            }
            at = node.parent.as_deref();
        }
        false
    }

    /// Whether every occurrence `row` names, by the ids it states, is in `placement`.
    fn names_only(&self, row: &Value, placement: &str) -> bool {
        ["connector", "connectors/0", "connectors/1"]
            .iter()
            .filter_map(|side| row.pointer(&format!("/operands/value/{side}/operand/container")))
            .all(
                |container| match container.get("kind").and_then(Value::as_str) {
                    // As stated, this is the origin of the document, not of a copy in it.
                    Some("root") => self.holder(placement).is_none(),
                    Some("occurrence") => container
                        .get("occurrence")
                        .into_iter()
                        .chain(super::listed(container.get("occurrence_path")))
                        .all(|id| id.as_str().is_some_and(|id| self.within(id, placement))),
                    _ => true,
                },
            )
    }

    /// `row` with the occurrences of `placement`, or `None` when one of them can't be told.
    fn rebased(&self, row: &Value, placement: &str) -> Option<Value> {
        self.nodes.get(placement)?;
        let holder = self.holder(placement);
        let mut copy = row.clone();
        for side in ["connector", "connectors/0", "connectors/1"] {
            let Some(container) =
                copy.pointer_mut(&format!("/operands/value/{side}/operand/container"))
            else {
                continue;
            };
            match container.get("kind").and_then(Value::as_str) {
                // The component's own origin and geometry, not the design's.
                Some("root") => {
                    if holder.is_some() {
                        *container = json!({"kind": "occurrence", "occurrence": placement,
                            "occurrence_path": []});
                    }
                }
                Some("occurrence") => {
                    let steps: Vec<String> = container
                        .get("occurrence")
                        .into_iter()
                        .chain(
                            container
                                .get("occurrence_path")
                                .and_then(Value::as_array)
                                .into_iter()
                                .flatten(),
                        )
                        .filter_map(Value::as_str)
                        .map(source)
                        .collect();
                    // A rigid group names the occurrence that holds it, for its origin.
                    let itself = match steps.as_slice() {
                        [only] => holder
                            .into_iter()
                            .chain([placement])
                            .find(|id| source(id) == *only),
                        _ => None,
                    };
                    let chain = match itself {
                        Some(id) => vec![id.to_owned()],
                        None => {
                            let mut chain: Vec<String> = Vec::new();
                            for step in &steps {
                                let at = chain.last().map(String::as_str).or(holder);
                                let found = self.step(at, step)?;
                                chain.extend(found);
                            }
                            chain
                        }
                    };
                    let (first, below) = chain.split_first()?;
                    *container = json!({"kind": "occurrence", "occurrence": first,
                        "occurrence_path": below});
                }
                _ => {}
            }
        }
        Some(copy)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    const SECOND_ARM: &str = r#"["arm",2]:two"#;
    const SECOND_PIN: &str = r#"["pin",2]:two"#;

    /// A clamp that holds an arm and a pin, placed twice beside a desk, with `pin` as the height
    /// of the second clamp's pin, and `joint`, which doesn't say what component states it.
    fn clamps(pin: f64, joint: Value) -> Vec<Value> {
        let row = |id: &str, definition: &str, parent: Option<&str>, z: f64| {
            json!({"id": id, "prototype": {"kind": "local", "definition": definition},
                "parent": parent.map_or_else(|| json!({"kind": "root"}),
                    |id| json!({"kind": "occurrence", "occurrence": id})),
                "transform": [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., z]]})
        };
        let mut document = json!({"model": {"occurrences": [
            row("desk", "block", None, 0.0),
            row("one", "clamp", None, 0.0),
            row("arm", "block", Some("one"), 0.0),
            row("pin", "block", Some("one"), 5.0),
            row("two", "clamp", None, 50.0),
            row(SECOND_ARM, "block", Some("two"), 0.0),
            row(SECOND_PIN, "block", Some("two"), pin),
        ], "assembly_joints": [joint]}});
        per_placement(&mut document);
        document["model"]["assembly_joints"]
            .as_array()
            .unwrap()
            .clone()
    }

    fn pair(first: &str, second: &str) -> Value {
        let side = |id: &str| {
            json!({"operand": {"container": {"kind": "occurrence", "occurrence": id,
                "occurrence_path": []}, "subelements": []}, "frame": IDENTITY})
        };
        json!({"id": "joint", "operands": {"kind": "pair",
            "value": {"kind": {"kind": "fixed"}, "connectors": [side(first), side(second)]}}})
    }

    fn ends(row: &Value) -> [&str; 2] {
        [0, 1].map(|index| {
            row.pointer(&format!(
                "/operands/value/connectors/{index}/operand/container/occurrence"
            ))
            .and_then(Value::as_str)
            .unwrap()
        })
    }

    #[test]
    fn a_joint_inside_a_component_is_written_in_each_copy_that_differs() {
        let rows = clamps(8.0, pair("arm", "pin"));
        assert_eq!(rows.len(), 2);
        assert_eq!(ends(&rows[0]), ["arm", "pin"]);
        assert_eq!(ends(&rows[1]), [SECOND_ARM, SECOND_PIN]);
        // Equal copies are one component with one joint, as it was stated.
        assert_eq!(clamps(5.0, pair("arm", "pin")), [pair("arm", "pin")]);
    }

    #[test]
    fn a_joint_is_written_in_equal_copies_that_are_built_separately() {
        // The clamps hold the same, but one is in the left frame and one in the right frame, or
        // they are insertions of another design. Neither shares its parts with the other.
        let row = |id: &str, kind: &str, definition: &str, parent: Option<&str>| {
            json!({"id": id, "prototype": {"kind": kind, "definition": definition},
                "parent": parent.map_or_else(|| json!({"kind": "root"}),
                    |id| json!({"kind": "occurrence", "occurrence": id})),
                "transform": IDENTITY})
        };
        let clamps = |kind: &str, holders: [Option<&str>; 2]| {
            let mut document = json!({"model": {"occurrences": [
                row("left", "local", "frame", None),
                row("one", kind, "clamp", holders[0]),
                row("arm", "local", "block", Some("one")),
                row("pin", "local", "block", Some("one")),
                row("right", "local", "rack", None),
                row("two", kind, "clamp", holders[1]),
                row(SECOND_ARM, "local", "block", Some("two")),
                row(SECOND_PIN, "local", "block", Some("two")),
            ], "assembly_joints": [pair("arm", "pin")]}});
            per_placement(&mut document);
            document["model"]["assembly_joints"]
                .as_array()
                .unwrap()
                .clone()
        };
        for (kind, holders) in [
            ("local", [Some("left"), Some("right")]),
            ("external", [None, None]),
        ] {
            let rows = clamps(kind, holders);
            assert_eq!(rows.len(), 2, "{kind}");
            assert_eq!(ends(&rows[0]), ["arm", "pin"]);
            assert_eq!(ends(&rows[1]), [SECOND_ARM, SECOND_PIN]);
        }
        // Side by side, they are one component.
        assert_eq!(clamps("local", [None, None]), [pair("arm", "pin")]);
    }

    #[test]
    fn a_joint_that_does_not_say_which_copy_it_joins_is_left_out() {
        for pin in [5.0, 8.0] {
            let rows = clamps(pin, pair("desk", "pin"));
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0]["frame_projection_error"], super::super::NOT_SAID);
        }
        // One that names the copy keeps what it states.
        let joint = pair("desk", SECOND_PIN);
        assert_eq!(clamps(8.0, joint.clone()), [joint]);
    }
}
