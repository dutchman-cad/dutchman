//! Rows of a decoded document picked by identity, without writing the document out as JSON and
//! reading it back. The JSON round trip pulled every `Deserialize` implementation of the
//! reader into the SolidCraft plugin; selecting typed rows needs none of them.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::document::{Design, Model, Topology};
use cadmpeg_ir::schema::ArenaRecord;

#[cfg(test)]
#[path = "ir_retain/profile_tests.rs"]
mod profile_tests;

fn pick<T: ArenaRecord + Clone>(rows: &[T], keep: &dyn Fn(&str) -> bool) -> Vec<T> {
    rows.iter()
        .filter(|row| keep(row.record_identity()))
        .cloned()
        .collect()
}

/// The identities of the records that name an identity, by the identity they name.
pub(crate) type Namers = BTreeMap<String, BTreeSet<String>>;

fn collect_names(
    row: &serde_json::Value,
    own: &str,
    wanted: &BTreeSet<String>,
    found: &mut Namers,
) {
    let mut pending = vec![row];
    while let Some(value) = pending.pop() {
        match value {
            serde_json::Value::String(text) if text != own && wanted.contains(text) => {
                found
                    .entry(text.clone())
                    .or_default()
                    .insert(own.to_owned());
            }
            serde_json::Value::Array(values) => pending.extend(values),
            serde_json::Value::Object(values) => pending.extend(values.values()),
            _ => {}
        }
    }
}

fn lay<T: ArenaRecord>(under: &mut Vec<T>, over: Vec<T>) {
    if over.is_empty() {
        return;
    }
    let rows: BTreeMap<String, T> = std::mem::take(under)
        .into_iter()
        .chain(over)
        .map(|row| (row.record_identity().to_owned(), row))
        .collect();
    under.extend(rows.into_values());
}

macro_rules! topology_arenas {
    ($($field:ident),* $(,)?) => {
        /// The rows of `source` whose identity `keep` accepts, arena by arena and in order.
        /// Naming every arena here is checked: a new arena in the reader stops this compiling.
        pub(crate) fn geometry(source: &Topology, keep: &dyn Fn(&str) -> bool) -> Topology {
            let Topology { $($field),* } = source;
            Topology { $($field: pick($field, keep)),* }
        }

        /// The rows of `source` dealt out to `count` documents in one pass, arena by arena and
        /// in order: `to` names the documents each identity goes to.
        pub(crate) fn deal(
            source: &Topology,
            count: usize,
            to: &dyn Fn(&str, &mut Vec<usize>),
        ) -> Vec<Topology> {
            let mut dealt: Vec<Topology> = (0..count)
                .map(|_| Topology { $($field: Vec::new()),* })
                .collect();
            let mut places = Vec::new();
            $(for row in &source.$field {
                places.clear();
                to(row.record_identity(), &mut places);
                for place in &places {
                    if let Some(document) = dealt.get_mut(*place) {
                        document.$field.push(row.clone());
                    }
                }
            })*
            dealt
        }

        /// The identity of every row of `topology`, whatever its arena.
        pub(crate) fn identities(topology: &Topology) -> Vec<&str> {
            let mut ids = Vec::new();
            $(ids.extend(topology.$field.iter().map(|row| row.record_identity()));)*
            ids
        }

        /// `topology` without the rows whose identity `keep` refuses.
        pub(crate) fn retain_geometry(topology: &mut Topology, keep: &dyn Fn(&str) -> bool) {
            $(topology.$field.retain(|row| keep(row.record_identity()));)*
        }

        /// The records that name each identity in `wanted`, itself aside, one row at a time.
        pub(crate) fn namers(source: &Topology, wanted: &BTreeSet<String>) -> Option<Namers> {
            let mut found = Namers::new();
            $(for row in &source.$field {
                let value = serde_json::to_value(row).ok()?;
                collect_names(&value, row.record_identity(), wanted, &mut found);
            })*
            Some(found)
        }

        /// Calls `read` with the identity of every record of `topology`.
        pub(crate) fn each_identity(topology: &Topology, read: &mut dyn FnMut(&str)) {
            $(for row in &topology.$field { read(row.record_identity()); })*
        }

        /// Calls `read` with the identity and the JSON form of every record of `topology`.
        pub(crate) fn each_record(
            topology: &Topology,
            read: &mut dyn FnMut(&str, serde_json::Value),
        ) -> Result<(), String> {
            $(for row in &topology.$field {
                let value = serde_json::to_value(row).map_err(|err| err.to_string())?;
                read(row.record_identity(), value);
            })*
            Ok(())
        }

        /// The JSON of `topology`, with the rows of [`CARRIERS`] reduced to what names something.
        /// One row at a time is ever whole.
        pub(crate) fn references(
            topology: &Topology,
        ) -> Result<serde_json::Value, serde_json::Error> {
            let mut arenas = serde_json::to_value(Topology {
                $($field: Vec::new()),*
            })?;
            if let Some(arenas) = arenas.as_object_mut() {
                $(if !topology.$field.is_empty() {
                    let name = stringify!($field);
                    let carrier = CARRIERS.contains(&name);
                    let rows: Result<Vec<_>, serde_json::Error> = topology
                        .$field
                        .iter()
                        .map(|row| {
                            let mut row = serde_json::to_value(row)?;
                            if carrier {
                                keep_names(&mut row);
                            }
                            Ok(row)
                        })
                        .collect();
                    arenas.insert(name.to_owned(), serde_json::Value::Array(rows?));
                })*
            }
            Ok(arenas)
        }

        /// `under` with the records of `over` added, each in place of its own earlier version.
        /// The arenas come out sorted by identity, as a stored state holds them.
        pub(crate) fn overlay(under: &mut Topology, over: Topology) {
            $(lay(&mut under.$field, over.$field);)*
        }
    };
}

topology_arenas!(
    bodies,
    regions,
    shells,
    faces,
    loops,
    coedges,
    edges,
    vertices,
    points,
    surfaces,
    curves,
    subds,
    pcurves,
    procedural_surfaces,
    procedural_curves,
);

/// The arenas whose rows are mostly coordinates.
const CARRIERS: [&str; 6] = [
    "surfaces",
    "curves",
    "subds",
    "pcurves",
    "procedural_surfaces",
    "procedural_curves",
];

/// Takes everything out of `value` that holds no text, and says whether anything is left.
pub(crate) fn keep_names(value: &mut serde_json::Value) -> bool {
    match value {
        serde_json::Value::String(_) => true,
        serde_json::Value::Array(values) => {
            values.retain_mut(keep_names);
            values.shrink_to_fit();
            !values.is_empty()
        }
        serde_json::Value::Object(values) => {
            values.retain(|_, value| keep_names(value));
            !values.is_empty()
        }
        _ => false,
    }
}

/// Every text `value` holds.
pub(crate) fn texts(value: serde_json::Value, found: &mut Vec<String>) {
    match value {
        serde_json::Value::String(text) => found.push(text),
        serde_json::Value::Array(values) => {
            for value in values {
                texts(value, found);
            }
        }
        serde_json::Value::Object(values) => {
            for (_, value) in values {
                texts(value, found);
            }
        }
        _ => {}
    }
}

/// Drops the constructions in `drop`, and the curves and surfaces only they were made from: a
/// check refuses a curve or surface that nothing uses. The caller has taken the constructions
/// off the curves and surfaces they made.
pub fn drop_constructions(
    topology: &mut Topology,
    drop: &std::collections::BTreeSet<String>,
) -> Result<(), String> {
    use std::collections::{BTreeMap, BTreeSet};
    if drop.is_empty() {
        return Ok(());
    }
    let carriers: BTreeSet<String> = topology
        .surfaces
        .iter()
        .map(|surface| surface.id.as_str())
        .chain(topology.curves.iter().map(|curve| curve.id.as_str()))
        .map(str::to_owned)
        .collect();
    let mut unused = drop.clone();
    let mut namers: BTreeMap<String, Vec<String>> = BTreeMap::new();
    each_record(topology, &mut |own, row| {
        let mut named = Vec::new();
        texts(row, &mut named);
        for name in named {
            if name == own || !carriers.contains(&name) {
                continue;
            }
            if drop.contains(own) {
                unused.insert(name.clone());
            }
            namers.entry(name).or_default().push(own.to_owned());
        }
    })?;
    // Keep what a kept record names, until nothing changes.
    loop {
        let kept: Vec<String> = unused
            .iter()
            .filter(|id| !drop.contains(*id))
            .filter(|id| {
                namers
                    .get(*id)
                    .is_some_and(|by| by.iter().any(|namer| !unused.contains(namer)))
            })
            .cloned()
            .collect();
        if kept.is_empty() {
            break;
        }
        for id in kept {
            unused.remove(&id);
        }
    }
    retain_geometry(topology, &|id| !unused.contains(id));
    Ok(())
}

/// Drops the shells that no kept body owns, with their faces, loops and coedges. A slice follows
/// a reference from a feature into topology (a sketch drawn on a face of another component's
/// body); the body itself is not followed, so the region, shell and faces would stay behind as a
/// shell with no body, and a STEP restatement of the part would count it as one more body.
pub(crate) fn drop_unowned_shells(topology: &mut Topology) {
    let bodies: BTreeSet<String> = topology
        .bodies
        .iter()
        .map(|body| body.id.as_str().to_owned())
        .collect();
    topology
        .regions
        .retain(|region| bodies.contains(region.body.as_str()));
    let regions: BTreeSet<String> = topology
        .regions
        .iter()
        .map(|region| region.id.as_str().to_owned())
        .collect();
    topology
        .shells
        .retain(|shell| regions.contains(shell.region.as_str()));
    let shells: BTreeSet<String> = topology
        .shells
        .iter()
        .map(|shell| shell.id.as_str().to_owned())
        .collect();
    topology
        .faces
        .retain(|face| shells.contains(face.shell.as_str()));
    let faces: BTreeSet<String> = topology
        .faces
        .iter()
        .map(|face| face.id.as_str().to_owned())
        .collect();
    topology
        .loops
        .retain(|boundary| faces.contains(boundary.face.as_str()));
    let loops: BTreeSet<String> = topology
        .loops
        .iter()
        .map(|boundary| boundary.id.as_str().to_owned())
        .collect();
    topology
        .coedges
        .retain(|coedge| loops.contains(coedge.owner_loop.as_str()));
}

macro_rules! design_arenas {
    ($($field:ident),* $(,)?) => {
        #[cfg(test)]
        pub(crate) const DESIGN_ARENAS: &[&str] = &[$(concat!("design.", stringify!($field))),*];
        /// The design records of `source` whose identity `keep` accepts, and the names of the
        /// entities `keep` accepts. A design record shares the identity of the `model` record it
        /// restates, so a slice that keeps a model row keeps its design record. Evaluation
        /// caches instead follow their scope and position references. Naming every arena here
        /// keeps the selection explicit.
        pub(crate) fn design(source: &Design, keep: &dyn Fn(&str) -> bool) -> Design {
            let mut selected = Design::default();
            $(selected.$field = pick(&source.$field, keep);)*
            selected.evaluations = evaluation_scope_closure(source, &selected, keep);
            selected.names = source.names
                    .entries()
                    .iter()
                    .filter(|(entity, _)| keep(entity.id()))
                    .map(|(entity, entry)| (entity.clone(), entry.clone()))
                    .collect::<BTreeMap<_, _>>()
                    .into();
            selected
        }
    };
}

design_arenas!(
    scopes,
    containers,
    features,
    sketches,
    sketch_entities,
    sketch_constraints,
    spatial_sketches,
    spatial_sketch_entities,
    spatial_sketch_constraints,
    parameters,
    spreadsheets,
    sheet_metal_rules,
    programs,
    configurations,
    arrangements,
    publications,
    evaluations,
);

/// Cache identities differ from the model identities a component slice keeps.
/// Retain complete scope cohorts so evaluation bases and historical body versions survive.
fn evaluation_scope_closure(
    source: &Design,
    selected: &Design,
    keep: &dyn Fn(&str) -> bool,
) -> Vec<cadmpeg_ir::design::evaluation::Evaluation> {
    use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
    let mut scopes: std::collections::BTreeSet<_> = selected
        .scopes
        .iter()
        .map(|scope| scope.definition.as_str())
        .collect();
    for evaluation in &source.evaluations {
        let positioned = match &evaluation.of {
            Evaluated::State(Position::After(Member::Feature(id))) | Evaluated::Tool(id) => {
                keep(id.as_str())
            }
            Evaluated::State(Position::Start(id))
            | Evaluated::State(Position::After(Member::Container(id))) => keep(id.as_str()),
        };
        if positioned || keep(evaluation.id.as_str()) {
            scopes.insert(evaluation.scope.as_str());
        }
    }
    source
        .evaluations
        .iter()
        .filter(|evaluation| scopes.contains(evaluation.scope.as_str()))
        .cloned()
        .collect()
}

macro_rules! model_arenas {
    ($($field:ident),* $(,)?) => {
        /// The `model` home arenas [`model`] selects from, by name.
        #[cfg(test)]
        pub(crate) const MODEL_ARENAS: &[&str] = &[$(stringify!($field)),*];

        /// The rows of `source` whose identity `keep` accepts, arena by arena and in order.
        pub(crate) fn model(source: &Model, keep: &dyn Fn(&str) -> bool) -> Result<Model, String> {
            let mut selected = Model::default();
            $(selected.$field = pick(&source.$field, keep);)*
            Ok(selected)
        }
    };
}

model_arenas!(
    assets,
    product_definitions,
    occurrences,
    drawings,
    tessellations,
    appearances,
    appearance_bindings,
    attributes,
    pmi,
    presentation_layers,
    physical_materials,
    mass_properties,
    rigid_bodies,
    colliders,
    articulations,
    physics_scenes,
    solver_settings,
    declared_measures,
    point_clouds,
);

#[cfg(test)]
mod tests {
    use super::{references, texts, CARRIERS};
    use cadmpeg_ir::document::{ArenaHome, ArenaName};

    #[test]
    fn surfaces_and_curves_keep_only_their_names_and_the_rest_keeps_all() {
        let geometry = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
        let whole = serde_json::to_value(&geometry).unwrap();
        let reduced = references(&geometry).unwrap();
        let (whole, reduced) = (whole.as_object().unwrap(), reduced.as_object().unwrap());
        assert!(!geometry.surfaces.is_empty() && !geometry.curves.is_empty());
        assert!(whole.keys().eq(reduced.keys()));
        for (arena, rows) in whole {
            let left = &reduced[arena];
            if !CARRIERS.contains(&arena.as_str()) {
                assert_eq!(left, rows, "{arena}");
                continue;
            }
            let (mut before, mut after) = (Vec::new(), Vec::new());
            texts(rows.clone(), &mut before);
            texts(left.clone(), &mut after);
            assert_eq!(after, before, "{arena}");
            assert!(!holds_number(left), "{arena}: {left}");
        }
    }

    fn holds_number(value: &serde_json::Value) -> bool {
        match value {
            serde_json::Value::Number(_) => true,
            serde_json::Value::Array(values) => values.iter().any(holds_number),
            serde_json::Value::Object(values) => values.values().any(holds_number),
            _ => false,
        }
    }

    /// Non-exhaustive design records still require selecting every registered arena.
    #[test]
    fn every_design_arena_is_selected() {
        let mut registered: Vec<&str> = ArenaName::ALL
            .iter()
            .filter(|arena| arena.home() == ArenaHome::Design)
            .map(|arena| arena.as_str())
            .collect();
        let mut named = super::DESIGN_ARENAS.to_vec();
        registered.sort_unstable();
        named.sort_unstable();
        assert_eq!(registered, named);
    }

    /// Every arena of the `model` home is named, so none is silently dropped from a slice.
    #[test]
    fn every_model_arena_is_selected() {
        let mut registered: Vec<&str> = ArenaName::ALL
            .iter()
            .filter(|arena| arena.home() == ArenaHome::Model)
            .map(|arena| arena.as_str())
            .collect();
        let mut named: Vec<&str> = super::MODEL_ARENAS.to_vec();
        registered.sort_unstable();
        named.sort_unstable();
        assert_eq!(registered, named);
    }
}
