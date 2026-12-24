//! One shared row index for component extraction. The index borrows every row: geometry from
//! the document's JSON view, history from the projection kept with the model.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use serde_json::{Map, Value};

use crate::design_history::ScopeHistory;
use crate::placement::Placement3x4;
use crate::{History, ModelIr};

/// The arena of history bodies: bodies only an earlier history state holds.
const HISTORY_BODIES: &str = "history_bodies";

/// The rows component slices are taken from: the document's own, and the history rows projected
/// from it, which stay shared with the model.
pub(super) struct Source {
    geometry: Map<String, Value>,
    model: Map<String, Value>,
    history: Arc<History>,
}

impl Source {
    /// The rows of `ir`, and the document the assembly algorithms inspect and edit: the arenas
    /// they read and the native placement records. Extracted parts retain every header field
    /// and omit native records.
    pub fn of(ir: &ModelIr) -> Result<(Self, Value), String> {
        let history = ir.keep_history();
        // The history rows stay out of the view, so that they are not copied into it.
        let view = crate::ir_wire::with_rows(ir, None).map_err(|err| err.to_string())?;
        let Value::Object(mut fields) = view else {
            return Err("the document is malformed".to_owned());
        };
        let mut home = |name: &str| match fields.remove(name) {
            Some(Value::Object(rows)) => Ok(rows),
            _ => Err(format!("the {name} is malformed")),
        };
        let source = Self {
            geometry: home("geometry")?,
            model: home("model")?,
            history,
        };
        let native = fields.remove("native");
        let mut model = Map::new();
        for name in [
            "product_definitions",
            "occurrences",
            "assembly_joints",
            "features",
            "parameters",
            "appearance_bindings",
        ] {
            if let Some(rows) = source.model_arena(name) {
                model.insert(name.to_owned(), Value::Array(rows.to_vec()));
            }
        }
        let bodies = source
            .geometry
            .get("bodies")
            .cloned()
            .unwrap_or_else(|| Value::Array(Vec::new()));
        fields.insert(
            "geometry".to_owned(),
            serde_json::json!({ "bodies": bodies }),
        );
        fields.insert("model".to_owned(), Value::Object(model));
        if let Some(Value::Object(mut native)) = native {
            if let Some(Value::Object(mut arenas)) = native.remove("f3d") {
                let selected: Map<String, Value> = [
                    "xref_designs",
                    "xref_references",
                    "design_component_occurrences",
                    "display_poses",
                ]
                .into_iter()
                .filter_map(|name| Some((name.to_owned(), arenas.remove(name)?)))
                .collect();
                fields.insert("native".to_owned(), serde_json::json!({ "f3d": selected }));
            }
        }
        Ok((source, Value::Object(fields)))
    }

    /// The rows of one arena of the model's view. The document's own stand before projected
    /// ones, as in `ir_wire::to_value`.
    fn model_arena(&self, name: &str) -> Option<&[Value]> {
        self.model
            .get(name)
            .or_else(|| self.history.rows()?.get(name))
            .and_then(Value::as_array)
            .map(Vec::as_slice)
    }

    /// Every arena of the geometry, then every arena of the model's view, by name.
    fn arenas(&self) -> impl Iterator<Item = (&str, &[Value])> {
        let model: BTreeSet<&str> = self
            .model
            .keys()
            .chain(
                self.history
                    .rows()
                    .and_then(Value::as_object)
                    .into_iter()
                    .flat_map(Map::keys),
            )
            .map(String::as_str)
            .collect();
        let geometry: BTreeMap<&str, &Value> = self
            .geometry
            .iter()
            .map(|(name, rows)| (name.as_str(), rows))
            .collect();
        geometry
            .into_iter()
            .filter_map(|(name, rows)| Some((name, rows.as_array()?.as_slice())))
            .chain(
                model
                    .into_iter()
                    .filter_map(move |name| Some((name, self.model_arena(name)?))),
            )
    }

    pub fn sketch_profile_counts(&self) -> Result<BTreeMap<String, usize>, String> {
        self.model_arena("sketches")
            .into_iter()
            .flatten()
            .map(|row| {
                let id = row
                    .get("id")
                    .and_then(Value::as_str)
                    .ok_or("a sketch has no id")?;
                let profiles = match row.get("profiles") {
                    None => 0,
                    Some(profiles) => profiles
                        .as_array()
                        .ok_or("a sketch's profiles are not a list")?
                        .len(),
                };
                Ok((id.to_owned(), profiles))
            })
            .collect()
    }
}

#[derive(Clone, Copy)]
pub(super) struct Entry<'a> {
    pub arena: &'a str,
    pub row: &'a Value,
}

/// A component whose history could not be sliced out of the design. Ordered by name for the report.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Refused {
    /// The component's name, as the report shows it; empty until the note names a definition.
    pub name: String,
    /// The definition id; empty for the design's own bodies.
    pub id: String,
    pub why: String,
}

/// What the product definitions of a design say together, read once for all its slices.
pub(super) struct Definitions<'a> {
    /// The definitions that are the design's own document.
    pub roots: BTreeSet<&'a str>,
    /// The definitions without bodies.
    pub bodiless: BTreeSet<&'a str>,
    /// The definitions that list each body.
    pub body_owners: BTreeMap<&'a str, BTreeSet<&'a str>>,
    /// Whether the document's root component is a part of its own ([`Self::folds_root`]) and
    /// holds bodies.
    pub root_has_bodies: bool,
}

impl<'a> Definitions<'a> {
    fn of(document: &'a Value) -> Self {
        let mut found = Self {
            roots: BTreeSet::new(),
            bodiless: BTreeSet::new(),
            body_owners: BTreeMap::new(),
            root_has_bodies: false,
        };
        let rows = document
            .pointer("/model/product_definitions")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        for row in rows {
            let Some(id) = row.get("id").and_then(Value::as_str) else {
                continue;
            };
            if row.pointer("/storage/kind").and_then(Value::as_str) == Some("file")
                && row.pointer("/storage/source").is_none()
            {
                found.roots.insert(id);
            }
            let bodies = row
                .get("bodies")
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice);
            if bodies.is_empty() {
                found.bodiless.insert(id);
            }
            for body in bodies.iter().filter_map(Value::as_str) {
                found.body_owners.entry(body).or_default().insert(id);
            }
        }
        // After every document is known.
        found.root_has_bodies = rows.iter().any(|row| {
            row.get("bodies")
                .and_then(Value::as_array)
                .is_some_and(|bodies| !bodies.is_empty())
                && row
                    .get("id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| found.folds_root(id))
        });
        found
    }

    /// Whether `id` is the root component of a Fusion document, folded into a part, with its
    /// document beside it.
    pub fn folds_root(&self, id: &str) -> bool {
        id.starts_with("f3d:model:component#")
            && self
                .roots
                .contains(serde_json::json!([id, "file"]).to_string().as_str())
    }
}

/// What the histories of a design say of its steps, read once for all its slices.
pub(super) struct Timeline {
    /// The definition whose history holds each step.
    pub scopes: BTreeMap<String, String>,
    /// Where each step stands in the first history that holds it.
    pub ranks: HashMap<String, usize>,
    /// The steps that follow a base feature's body into its component, with that component.
    pub followers: BTreeMap<String, String>,
}

impl Timeline {
    fn read(
        ir: &cadmpeg_ir::CadIr,
        slices: &Index<'_>,
        states: &super::stored_states::Index,
    ) -> Result<Self, String> {
        let histories = slices.histories(ir).unwrap_or_default();
        let mut scopes = BTreeMap::new();
        let mut ranks = HashMap::new();
        for history in histories {
            for (rank, id) in history.members.iter().enumerate() {
                scopes.insert(id.clone(), history.definition.clone());
                ranks.entry(id.clone()).or_insert(rank);
            }
        }
        for sketch in &ir.design.sketches {
            if let Some(scope) = scopes.get(sketch.owner.as_str()).cloned() {
                scopes
                    .entry(crate::design_history::synthetic(
                        sketch.owner.as_str(),
                        sketch.id.as_str(),
                    ))
                    .or_insert(scope);
            }
        }
        let followers = super::base_followers(
            ir,
            slices,
            histories,
            &states.feature_bodies,
            &slices.definitions.body_owners,
            &slices.definitions.roots,
        )?
        .into_iter()
        .map(|(step, component)| (step.to_owned(), component.to_owned()))
        .collect();
        Ok(Self {
            scopes,
            ranks,
            followers,
        })
    }
}

pub(super) struct Index<'a> {
    pub definitions: Definitions<'a>,
    pub document: &'a Value,
    /// A model holding only the entries the topology rows share, for reading a row whole.
    shared: Value,
    pub rows: BTreeMap<String, Entry<'a>>,
    /// Unordered children whose v11 wire stores only the parent pointer.
    pub children: BTreeMap<String, Vec<String>>,
    /// Reverse presentation edges, shared by all component slices. Ids are
    /// complete identities, including instance scope; suffixes are not aliases.
    pub bindings: BTreeMap<&'a str, Vec<&'a Value>>,
    /// History bodies by the feature that produces or consumes them. A slice keeping
    /// either feature carries the complete nested body with it.
    pub nests: BTreeMap<String, Vec<String>>,
    /// The records of the stored history states, read when the first slice with a history asks.
    states: std::sync::OnceLock<Result<super::stored_states::Index, String>>,
    /// What the references of the design's steps are looked up in, read when a slice asks.
    lookup: std::sync::OnceLock<Result<super::foreign::Lookup, String>>,
    /// The design's histories, read when a slice asks.
    histories: std::sync::OnceLock<Option<Vec<ScopeHistory>>>,
    /// What they say of its steps, read when a slice asks.
    timeline: std::sync::OnceLock<Result<Timeline, String>>,
    /// The parameters each evaluation of the design names, read when a slice asks.
    evaluated: std::sync::OnceLock<Result<Vec<Vec<String>>, String>>,
    /// Whether anything places a definition, and where its one instance is, by its id.
    worlds: std::sync::Mutex<HashMap<String, (bool, Option<Placement3x4>)>>,
    /// What the report says of sketches taken over from another component.
    pub notes: std::sync::Mutex<std::collections::BTreeSet<String>>,
    /// The components whose history could not be sliced out and which came across as geometry
    /// alone, each with why. Slicing runs on several threads, so the list is shared.
    pub refused: std::sync::Mutex<Vec<Refused>>,
    /// The steps of other components that change a part's bodies but could not be put into it:
    /// the component, the step, and why.
    pub declined: std::sync::Mutex<BTreeSet<(String, String, &'static str)>>,
}

impl<'a> Index<'a> {
    fn empty(document: &'a Value) -> Self {
        let mut bindings: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
        for binding in document
            .pointer("/model/appearance_bindings")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            // Parts are shared by every placement of their definition. Scoped
            // assignments cannot be copied into that shared definition.
            if ["path", "state"].iter().any(|key| {
                binding
                    .get("target")
                    .and_then(|target| target.get(key))
                    .is_some_and(|value| !value.is_null())
            }) {
                continue;
            }
            if let Some(target) = binding
                .pointer("/target/entity/value")
                .and_then(Value::as_str)
            {
                bindings.entry(target).or_default().push(binding);
            }
        }
        Self {
            definitions: Definitions::of(document),
            document,
            shared: Value::Null,
            rows: BTreeMap::new(),
            children: BTreeMap::new(),
            bindings,
            nests: BTreeMap::new(),
            states: std::sync::OnceLock::new(),
            lookup: std::sync::OnceLock::new(),
            histories: std::sync::OnceLock::new(),
            timeline: std::sync::OnceLock::new(),
            evaluated: std::sync::OnceLock::new(),
            worlds: std::sync::Mutex::default(),
            notes: std::sync::Mutex::new(std::collections::BTreeSet::new()),
            refused: std::sync::Mutex::new(Vec::new()),
            declined: std::sync::Mutex::new(BTreeSet::new()),
        }
    }

    /// The stored history states of `ir`, the document this index was made from.
    pub fn states(&self, ir: &cadmpeg_ir::CadIr) -> Result<&super::stored_states::Index, String> {
        self.states
            .get_or_init(|| super::stored_states::Index::new(ir))
            .as_ref()
            .map_err(Clone::clone)
    }

    /// [`Self::states`], when a slice asked for them.
    pub fn read_states(&self) -> Option<&super::stored_states::Index> {
        self.states.get()?.as_ref().ok()
    }

    /// The references of `ir`, the document this index was made from.
    pub fn lookup(&self, ir: &cadmpeg_ir::CadIr) -> Result<&super::foreign::Lookup, String> {
        self.lookup
            .get_or_init(|| super::foreign::Lookup::new(ir))
            .as_ref()
            .map_err(Clone::clone)
    }

    /// The histories of `ir`, the document this index was made from. `None` when it states none
    /// that can be ordered.
    pub fn histories(&self, ir: &cadmpeg_ir::CadIr) -> Option<&[ScopeHistory]> {
        self.histories
            .get_or_init(|| crate::design_history::histories(&ir.design))
            .as_deref()
    }

    /// What the histories of `ir`, the document this index was made from, say with its `states`.
    pub fn timeline(
        &self,
        ir: &cadmpeg_ir::CadIr,
        states: &super::stored_states::Index,
    ) -> Result<&Timeline, String> {
        self.timeline
            .get_or_init(|| Timeline::read(ir, self, states))
            .as_ref()
            .map_err(Clone::clone)
    }

    /// The parameters each evaluation of `ir`, the document this index was made from, names.
    pub fn evaluated_parameters(
        &self,
        ir: &cadmpeg_ir::CadIr,
    ) -> Result<&[Vec<String>], String> {
        self.evaluated
            .get_or_init(|| {
                let parameters: HashSet<&str> = ir
                    .design
                    .parameters
                    .iter()
                    .map(|parameter| parameter.id.as_str())
                    .collect();
                let rows = ir.design.evaluations.iter();
                rows.map(|evaluation| {
                    let mut named = BTreeSet::new();
                    crate::text_values::each_text(evaluation, &mut |text| {
                        if parameters.contains(text) && !named.contains(text) {
                            named.insert(text.to_owned());
                        }
                    })
                    .map_err(|err| err.to_string())?;
                    Ok::<Vec<String>, String>(named.into_iter().collect())
                })
                .collect()
            })
            .as_deref()
            .map_err(Clone::clone)
    }

    /// Whether an occurrence places the definition `id`, and where it is when it has one place
    /// in the world.
    pub fn world(&self, id: &str) -> (bool, Option<Placement3x4>) {
        if let Ok(known) = self.worlds.lock() {
            if let Some(world) = known.get(id) {
                return *world;
            }
        }
        let occurrences = self
            .document
            .pointer("/model/occurrences")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let placed = occurrences
            .iter()
            .any(|row| super::definition_key(row) == Some(id));
        let world = (placed, super::single_world(occurrences, Some(id)));
        if let Ok(mut known) = self.worlds.lock() {
            known.insert(id.to_owned(), world);
        }
        world
    }

    pub fn decline(&self, definition: &str, step: &str, why: &'static str) {
        if let Ok(mut declined) = self.declined.lock() {
            declined.insert((definition.to_owned(), step.to_owned(), why));
        }
    }

    fn share(&mut self, entries: Vec<Value>) {
        self.shared = Value::Object(serde_json::Map::from_iter([(
            crate::state_parts::ARENA.to_owned(),
            Value::Array(entries),
        )]));
    }

    /// The store of the entries the topology rows share.
    pub fn shared(&self) -> &Value {
        &self.shared
    }

    /// `row` with the lists a topology row shares in place, so a walk sees every id it names.
    pub fn whole<'v>(&self, row: &'v Value) -> Cow<'v, Value> {
        crate::state_parts::whole(&self.shared, row)
    }

    /// Adds every text of `row` to `out`, those of the lists it shares included. The fields of a
    /// feature that only order it are left out.
    pub fn texts<'s>(&'s self, entry: &'s Entry<'a>, out: &mut Vec<&'s str>) {
        let skip: &[&str] = if entry.arena == "features" {
            &["dependencies", "regeneration_parent"]
        } else {
            &[]
        };
        crate::state_parts::texts(&self.shared, entry.row, skip, out);
    }

    /// Every row of `source`, with the features of `document` in the place of its own:
    /// assembly preparation may restore decoded sketch selections before slicing.
    pub fn new(source: &'a Source, document: &'a Value) -> Self {
        let mut index = Self::empty(document);
        if let Some(entries) = source.model_arena(crate::state_parts::ARENA) {
            index.share(entries.to_vec());
        }
        for (arena, rows) in source.arenas().filter(|(arena, _)| *arena != "features") {
            index.arena(arena, rows);
        }
        if let Some(rows) = document
            .pointer("/model/features")
            .and_then(Value::as_array)
        {
            index.arena("features", rows);
        }
        index
    }

    pub fn value(document: &'a Value) -> Result<Self, String> {
        let model = document
            .get("model")
            .and_then(Value::as_object)
            .ok_or("the model is malformed")?;
        let geometry = document
            .get("geometry")
            .and_then(Value::as_object)
            .ok_or("the geometry is malformed")?;
        let mut index = Self::empty(document);
        if let Some(entries) = model
            .get(crate::state_parts::ARENA)
            .and_then(Value::as_array)
        {
            index.share(entries.clone());
        }
        for (arena, values) in geometry.iter().chain(model) {
            if let Some(rows) = values.as_array() {
                index.arena(arena, rows);
            }
        }
        Ok(index)
    }

    fn arena(&mut self, arena: &'a str, rows: &'a [Value]) {
        for row in rows {
            let Some(id) = row.get("id").and_then(Value::as_str) else {
                continue;
            };
            if arena == HISTORY_BODIES {
                for field in ["produced_by", "consumed_by"] {
                    if let Some(feature) = row.get(field).and_then(Value::as_str) {
                        self.nests
                            .entry(feature.to_owned())
                            .or_default()
                            .push(id.to_owned());
                    }
                }
            }
            let parent = match arena {
                "regions" => row.get("body"),
                "shells" => row.get("region"),
                "faces" => row.get("shell"),
                "feature_input_topologies" => row.get("input_of"),
                "feature_result_topologies" => row.get("output_of"),
                _ => None,
            };
            if let Some(parent) = parent.and_then(Value::as_str) {
                self.children
                    .entry(parent.to_owned())
                    .or_default()
                    .push(id.to_owned());
            }
            self.rows.insert(id.to_owned(), Entry { arena, row });
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use serde_json::{json, Value};

    use super::Index;

    fn placed(id: &str, definition: &str, parent: Option<&str>, x: f64) -> Value {
        json!({"id": id, "prototype": {"kind": "local", "definition": definition},
            "parent": parent.map_or_else(
                || json!({"kind": "root"}),
                |parent| json!({"kind": "occurrence", "occurrence": parent}),
            ),
            "transform": [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]})
    }

    #[test]
    fn a_definition_has_the_world_of_its_only_place() {
        let document = json!({"model": {"occurrences": [
            placed("o#1", "outer", None, 5.0),
            placed("o#2", "inner", Some("o#1"), 2.0),
            placed("o#3", "twice", None, 0.0),
            placed("o#4", "twice", None, 1.0),
        ]}, "geometry": {}});
        let index = Index::value(&document).unwrap();
        // The second time from what the first one found.
        for _ in 0..2 {
            let (used, world) = index.world("inner");
            assert!(used);
            assert_eq!(world.unwrap()[0][3], 7.0);
            assert_eq!(index.world("twice"), (true, None));
            assert_eq!(index.world("nowhere"), (false, None));
        }
    }

    #[test]
    fn the_definitions_of_a_design_are_read_together() {
        let root = "f3d:model:component#root";
        let file = json!([root, "file"]).to_string();
        let definitions = |bodies: Value| {
            json!({"model": {"product_definitions": [
                {"id": root, "storage": {"kind": "embedded"}, "bodies": bodies},
                {"id": file, "storage": {"kind": "file"}},
                {"id": "linked", "storage": {"kind": "file", "source": {}}, "bodies": ["b", "c"]},
                {"id": "part", "storage": {"kind": "embedded"}, "bodies": ["c"]},
            ]}, "geometry": {}})
        };
        let document = definitions(json!(["a"]));
        let found = Index::value(&document).unwrap().definitions;
        assert!(found.roots.iter().eq([&file.as_str()]));
        assert!(found.bodiless.iter().eq([&file.as_str()]));
        assert_eq!(found.body_owners["c"].len(), 2);
        assert_eq!(found.body_owners["a"].len(), 1);
        assert!(found.root_has_bodies);
        let empty = definitions(json!([]));
        assert!(
            !Index::value(&empty)
                .unwrap()
                .definitions
                .root_has_bodies
        );
    }
}
