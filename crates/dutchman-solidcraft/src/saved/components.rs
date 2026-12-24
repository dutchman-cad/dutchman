//! Where the components of a design stand, and what one component's history cannot hold.
//!
//! SolidCraft keeps a component's features in the component's own coordinates, and places the
//! component by its occurrences. A matrix is saved as its columns, so the translation is the
//! last one. The rules here follow its `component_transform` and `body_frame_in` (MIT OR
//! Apache-2.0); no code is taken from them.

use std::collections::{HashMap, HashSet};

use dutchman_core::placement::{compose, Placement3x4, IDENTITY};
use serde_json::Value;

use super::{list, sketches_of, text, SavedPlacement};

/// The most placements one component may have.
const MAX_PLACEMENTS: usize = 1000;
/// How deep components may sit in each other.
const MAX_DEPTH: usize = 32;
/// The keys under which a feature names the bodies it acts on or reads.
const BODY_KEYS: [&str; 6] = [
    "body",
    "bodies",
    "target",
    "targets",
    "tools",
    "participants",
];

const TOO_MANY: &str = "components placed more than 1000 times are not supported yet";
const CYCLE: &str = "the components of this design contain each other";
const NOT_RIGID: &str = "a component placed with a scale or a mirror is not supported yet";
const NO_BODY: &str = "a plane picked on a component's origin is not supported yet";

pub(super) fn component_of(row: &Value) -> u64 {
    row.get("component").and_then(Value::as_u64).unwrap_or(0)
}

/// Whether a step only places components: what it does is in their occurrences.
pub(super) fn places_components(row: &Value) -> bool {
    match text(row, "type") {
        Some("capture_position") => true,
        Some("pattern" | "mirror") => {
            !list(row, "components").is_empty()
                && list(row, "features").is_empty()
                && list(row, "bodies").is_empty()
        }
        _ => false,
    }
}

struct Occurrence<'a> {
    id: u64,
    component: u64,
    parent: u64,
    name: &'a str,
    /// `None` when the placement is not a rigid move.
    transform: Option<Placement3x4>,
}

pub(super) fn placement(value: &Value) -> Option<Placement3x4> {
    let mut out = IDENTITY;
    for (i, row) in out.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().enumerate() {
            *cell = value.get(j)?.get(i)?.as_f64()?;
        }
    }
    rigid(&out).then_some(out)
}

fn dot(a: &[f64; 4], b: &[f64; 4]) -> f64 {
    a.iter().zip(b).take(3).map(|(a, b)| a * b).sum()
}

/// A rotation and a translation: no scale, shear, or mirror.
fn rigid(m: &Placement3x4) -> bool {
    let [x, y, z] = m;
    let unit = [
        (x, x, 1.0),
        (y, y, 1.0),
        (z, z, 1.0),
        (x, y, 0.0),
        (x, z, 0.0),
        (y, z, 0.0),
    ]
    .iter()
    .all(|(a, b, want)| (dot(a, b) - want).abs() < 1e-6);
    let [a, b, c, _] = *x;
    let [d, e, f, _] = *y;
    let [g, h, i, _] = *z;
    let determinant = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    unit && determinant > 0.0
}

/// Whether two placements are the same.
pub(super) fn same(a: &Placement3x4, b: &Placement3x4) -> bool {
    a.iter()
        .flatten()
        .zip(b.iter().flatten())
        .all(|(a, b)| (a - b).abs() < 1e-7)
}

/// A component, and each place it stands: the component holding it and its placement there.
pub(super) type Link = (u64, Vec<(u64, Placement3x4)>);

pub(super) struct Components<'a> {
    parent_of: HashMap<u64, u64>,
    occurrences: Vec<Occurrence<'a>>,
    /// Occurrences made by a component pattern that is suppressed or rolled back.
    hidden: HashSet<u64>,
}

impl<'a> Components<'a> {
    pub(super) fn of(document: &'a Value, hidden: HashSet<u64>) -> Components<'a> {
        let number = |value: &Value, key: &str| value.get(key).and_then(Value::as_u64);
        Components {
            parent_of: list(document, "components")
                .iter()
                .filter_map(|c| Some((number(c, "id")?, number(c, "parent").unwrap_or(0))))
                .collect(),
            occurrences: list(document, "occurrences")
                .iter()
                .filter_map(|o| {
                    Some(Occurrence {
                        id: number(o, "id").unwrap_or(0),
                        component: number(o, "component")?,
                        parent: number(o, "parent").unwrap_or(0),
                        name: text(o, "name").unwrap_or("Component"),
                        transform: o.get("transform").map_or(Some(IDENTITY), placement),
                    })
                })
                .collect(),
            hidden,
        }
    }

    /// The occurrences that put `parts` in the design, and the components on the way, each
    /// parent before what it holds. The same rules as [`Components::placements`].
    pub(super) fn links(&self, parts: &[u64]) -> Result<Vec<Link>, &'static str> {
        // Designs saved before occurrences have each component where its features put it.
        if self.occurrences.is_empty() {
            return Ok(parts
                .iter()
                .filter(|part| **part != 0)
                .map(|part| (*part, vec![(0, IDENTITY)]))
                .collect());
        }
        let mut needed: HashSet<u64> = HashSet::new();
        for part in parts {
            // Refuses a cycle, a scale or a mirror, and too many places.
            if !self.placements(*part)?.is_empty() {
                needed.insert(*part);
            }
        }
        let shown: Vec<&Occurrence<'a>> = self
            .occurrences
            .iter()
            .filter(|o| o.component != 0 && !self.hidden.contains(&o.id))
            .collect();
        // What holds a needed component is needed too.
        for _ in 0..=MAX_DEPTH {
            let parents: Vec<u64> = shown
                .iter()
                .filter(|o| needed.contains(&o.component))
                .map(|o| o.parent)
                .collect();
            needed.extend(parents);
        }
        needed.remove(&0);
        let mut reached: HashSet<u64> = HashSet::from([0]);
        for _ in 0..=MAX_DEPTH {
            let next: Vec<u64> = shown
                .iter()
                .filter(|o| reached.contains(&o.parent))
                .map(|o| o.component)
                .collect();
            reached.extend(next);
        }
        let mut waiting: Vec<u64> = Vec::new();
        for o in shown.iter() {
            if needed.contains(&o.component)
                && reached.contains(&o.component)
                && !waiting.contains(&o.component)
            {
                waiting.push(o.component);
            }
        }
        let mut done: HashSet<u64> = HashSet::from([0]);
        let mut links = Vec::new();
        while !waiting.is_empty() {
            let ready = waiting
                .iter()
                .position(|component| {
                    shown
                        .iter()
                        .filter(|o| o.component == *component && reached.contains(&o.parent))
                        .all(|o| done.contains(&o.parent))
                })
                .ok_or(CYCLE)?;
            let component = waiting.remove(ready);
            let places = shown
                .iter()
                .filter(|o| o.component == component && reached.contains(&o.parent))
                .map(|o| o.transform.map(|t| (o.parent, t)).ok_or(NOT_RIGID))
                .collect::<Result<Vec<_>, &'static str>>()?;
            done.insert(component);
            links.push((component, places));
        }
        Ok(links)
    }

    /// Every place `component` stands in the design.
    pub(super) fn placements(&self, component: u64) -> Result<Vec<SavedPlacement>, &'static str> {
        let mut current = component;
        // A chain longer than the list is a cycle.
        for step in 0..=self.parent_of.len() {
            if current == 0 {
                break;
            }
            if step == self.parent_of.len() {
                return Err(CYCLE);
            }
            current = self.parent_of.get(&current).copied().unwrap_or(0);
        }
        // Designs saved before occurrences have each component where its features put it.
        if component == 0 || self.occurrences.is_empty() {
            return Ok(vec![SavedPlacement {
                name: String::new(),
                path: Vec::new(),
                transform: IDENTITY,
            }]);
        }
        self.walk(component, &mut Vec::new(), &mut HashMap::new())
    }

    fn walk(
        &self,
        component: u64,
        inside: &mut Vec<u64>,
        known: &mut HashMap<u64, Vec<SavedPlacement>>,
    ) -> Result<Vec<SavedPlacement>, &'static str> {
        if component == 0 {
            return Ok(vec![SavedPlacement {
                name: String::new(),
                path: Vec::new(),
                transform: IDENTITY,
            }]);
        }
        if let Some(found) = known.get(&component) {
            return Ok(found.clone());
        }
        if inside.contains(&component) || inside.len() >= MAX_DEPTH {
            return Err(CYCLE);
        }
        inside.push(component);
        let mut all = Vec::new();
        for occurrence in &self.occurrences {
            if occurrence.component != component || self.hidden.contains(&occurrence.id) {
                continue;
            }
            let own = occurrence.transform.ok_or(NOT_RIGID)?;
            for above in self.walk(occurrence.parent, inside, known)? {
                if all.len() >= MAX_PLACEMENTS {
                    return Err(TOO_MANY);
                }
                all.push(SavedPlacement {
                    name: if above.name.is_empty() {
                        occurrence.name.to_owned()
                    } else {
                        format!("{}/{}", above.name, occurrence.name)
                    },
                    path: above.path.iter().copied().chain([occurrence.id]).collect(),
                    transform: compose(&above.transform, &own),
                });
            }
        }
        inside.pop();
        known.insert(component, all.clone());
        Ok(all)
    }

    /// The path of occurrence ids from the design down to `occurrence`, each component above
    /// it by its first placement, then through `inside`. Empty for the design itself (0).
    pub(super) fn occurrence_path(&self, occurrence: u64, inside: &[u64]) -> Option<Vec<u64>> {
        if occurrence == 0 {
            return Some(inside.to_vec());
        }
        let found = self.occurrences.iter().find(|o| o.id == occurrence)?;
        let mut path = vec![found.id];
        for component in self.ancestors(found.parent) {
            if component == 0 {
                break;
            }
            path.push(self.first(component)?.id);
        }
        path.reverse();
        path.extend_from_slice(inside);
        Some(path)
    }

    /// The component that `occurrence` places.
    pub(super) fn component_placed(&self, occurrence: u64) -> Option<u64> {
        self.occurrences
            .iter()
            .find(|o| o.id == occurrence)
            .map(|o| o.component)
    }

    fn first(&self, component: u64) -> Option<&Occurrence<'a>> {
        self.occurrences.iter().find(|o| o.component == component)
    }

    /// `component` and what it sits in, up to the design itself (0).
    fn ancestors(&self, mut component: u64) -> Vec<u64> {
        let mut chain = vec![component];
        for _ in 0..MAX_DEPTH {
            let Some(occurrence) = self.first(component) else {
                break;
            };
            if chain.contains(&occurrence.parent) {
                break;
            }
            component = occurrence.parent;
            chain.push(component);
        }
        if component != 0 {
            chain.push(0);
        }
        chain
    }

    /// Where `component` stands in `above`, by each first placement on the way.
    fn relative(&self, component: u64, above: u64) -> Option<Placement3x4> {
        let mut at = IDENTITY;
        for current in self.ancestors(component) {
            if current == above || current == 0 {
                break;
            }
            let Some(occurrence) = self.first(current) else {
                break;
            };
            at = compose(&occurrence.transform?, &at);
        }
        Some(at)
    }

    /// Whether the sketch `owner` holds is, for a feature of `user`, where its own coordinates
    /// say. A feature that saved where its component stood when it was made (`profile_frame`)
    /// carries the shape along with the component since; without it, both have to stand alike.
    fn sketch_stands(&self, row: &Value, user: u64, owner: u64) -> bool {
        let theirs = self.ancestors(user);
        let above = self
            .ancestors(owner)
            .into_iter()
            .find(|c| theirs.contains(c))
            .unwrap_or(0);
        let frame = match row.get("profile_frame").filter(|f| !f.is_null()) {
            Some(saved) => placement(saved),
            None => self.relative(user, above),
        };
        match (self.relative(owner, above), frame) {
            (Some(sketch), Some(frame)) => same(&sketch, &frame),
            _ => false,
        }
    }
}

/// What each component holds, for telling a step that reaches into another one.
pub(super) struct Ownership<'a> {
    bodies: HashMap<u64, HashSet<&'a str>>,
    features: HashMap<u64, HashSet<u64>>,
    sketches: HashMap<u64, u64>,
}

impl<'a> Ownership<'a> {
    pub(super) fn of(features: &'a [Value]) -> Ownership<'a> {
        let mut owned = Ownership {
            bodies: HashMap::new(),
            features: HashMap::new(),
            sketches: HashMap::new(),
        };
        for row in features {
            let component = component_of(row);
            let names = list(row, "body_names").iter().filter_map(Value::as_str);
            owned.bodies.entry(component).or_default().extend(names);
            if let Some(id) = row.get("id").and_then(Value::as_u64) {
                owned.features.entry(component).or_default().insert(id);
                if text(row, "type") == Some("sketch") {
                    owned.sketches.insert(id, component);
                }
            }
        }
        owned
    }

    /// Whether more than one component holds features, so a step can reach another one's.
    pub(super) fn shared(&self) -> bool {
        self.features.len() > 1
    }

    fn has_body(&self, component: u64, name: &str) -> bool {
        self.bodies
            .get(&component)
            .is_some_and(|bodies| bodies.contains(name))
    }

    fn others_have_bodies(&self, component: u64) -> bool {
        self.bodies
            .iter()
            .any(|(other, bodies)| *other != component && !bodies.is_empty())
    }

    /// Why the history of `component` does not mean the same with this step in it alone.
    pub(super) fn outside(
        &self,
        row: &Value,
        component: u64,
        components: &Components<'_>,
    ) -> Option<String> {
        if text(row, "type") == Some("sketch") {
            return uses_datum(row).then(|| NO_BODY.to_owned());
        }
        for sketch in sketches_of(row) {
            if let Some(owner) = self.sketches.get(&sketch).copied() {
                if owner != component && !components.sketch_stands(row, component, owner) {
                    return Some(
                        "it uses a sketch of a component that stands elsewhere, which is not supported yet"
                            .to_owned(),
                    );
                }
            }
        }
        if uses_datum(row) {
            return Some(NO_BODY.to_owned());
        }
        let mut bodies = Vec::new();
        let mut features = Vec::new();
        named(row, "", &mut bodies, &mut features);
        for name in bodies {
            if name == "*" {
                let new_body = text(row, "operation") == Some("new_body");
                if !new_body && self.others_have_bodies(component) {
                    return Some(
                        "it may change the bodies of other components, which is not supported yet"
                            .to_owned(),
                    );
                }
            } else if !self.has_body(component, name) {
                return Some(format!(
                    "it uses body {name:?}, which is not one of this component's own bodies; this is not supported yet"
                ));
            }
        }
        let own = self.features.get(&component);
        features
            .into_iter()
            .any(|id| !self.sketches.contains_key(&id) && !own.is_some_and(|own| own.contains(&id)))
            .then(|| {
                "it uses a feature of another component, which is not supported yet".to_owned()
            })
    }
}

fn uses_datum(value: &Value) -> bool {
    match value {
        Value::Object(fields) => {
            fields.get("type").and_then(Value::as_str) == Some("datum")
                || fields.values().any(uses_datum)
        }
        Value::Array(items) => items.iter().any(uses_datum),
        _ => false,
    }
}

/// The bodies and features a row names, wherever it holds them.
pub(super) fn named<'a>(
    value: &'a Value,
    key: &str,
    bodies: &mut Vec<&'a str>,
    features: &mut Vec<u64>,
) {
    match value {
        Value::Object(fields) => {
            for (key, value) in fields {
                named(value, key, bodies, features);
            }
        }
        Value::Array(items) => {
            for item in items {
                named(item, key, bodies, features);
            }
        }
        Value::String(name) if BODY_KEYS.contains(&key) => bodies.push(name),
        Value::Number(id) if key == "feature" || key == "features" => features.extend(id.as_u64()),
        _ => {}
    }
}

fn moved(name: &str) -> String {
    format!("body {name:?} was moved between components, which is not supported yet")
}

/// The components whose history a moved body breaks, and why.
pub(super) fn moved_bodies(document: &Value, owned: &Ownership<'_>) -> HashMap<u64, String> {
    let mut broken = HashMap::new();
    let mut every = None;
    for row in list(document, "features") {
        if text(row, "type") != Some("body_transfer")
            || row.get("suppressed").and_then(Value::as_bool) == Some(true)
        {
            continue;
        }
        let name = list(row, "bodies")
            .iter()
            .find_map(Value::as_str)
            .unwrap_or_default();
        for key in ["from", "to"] {
            let component = row.get(key).and_then(Value::as_u64).unwrap_or(0);
            broken.entry(component).or_insert_with(|| moved(name));
        }
    }
    for key in ["body_offsets", "body_components"] {
        let Some(entries) = document.get(key).and_then(Value::as_object) else {
            continue;
        };
        for (name, value) in entries {
            if key == "body_offsets" && placement(value).is_some_and(|m| same(&m, &IDENTITY)) {
                continue;
            }
            let owners: Vec<u64> = owned
                .bodies
                .keys()
                .copied()
                .filter(|component| owned.has_body(*component, name))
                .collect();
            if owners.is_empty() {
                every.get_or_insert_with(|| moved(name));
            }
            for component in owners {
                broken.entry(component).or_insert_with(|| moved(name));
            }
        }
    }
    if let Some(why) = every {
        for component in owned.features.keys() {
            broken.entry(*component).or_insert_with(|| why.clone());
        }
    }
    broken
}
