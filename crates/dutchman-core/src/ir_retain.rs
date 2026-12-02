//! Rows of a decoded document picked by identity, without writing the document out as JSON and
//! reading it back. The JSON round trip pulled every `Deserialize` implementation of the
//! reader into the SolidCraft plugin; selecting typed rows needs none of them.

use cadmpeg_ir::document::{Design, Model, Topology};
use cadmpeg_ir::schema::ArenaRecord;

fn pick<T: ArenaRecord + Clone>(rows: &[T], keep: &dyn Fn(&str) -> bool) -> Vec<T> {
    rows.iter()
        .filter(|row| keep(row.record_identity()))
        .cloned()
        .collect()
}

macro_rules! topology_arenas {
    ($($field:ident),* $(,)?) => {
        /// The rows of `source` whose identity `keep` accepts, arena by arena and in order.
        /// Naming every arena here is checked: a new arena in the reader stops this compiling.
        pub(crate) fn geometry(source: &Topology, keep: &dyn Fn(&str) -> bool) -> Topology {
            let Topology { $($field),* } = source;
            Topology { $($field: pick($field, keep)),* }
        }

        /// `topology` without the rows whose identity `keep` refuses.
        pub(crate) fn retain_geometry(topology: &mut Topology, keep: &dyn Fn(&str) -> bool) {
            $(topology.$field.retain(|row| keep(row.record_identity()));)*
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

/// Keep the design-only records a selected feature or evaluation needs. Current
/// states name only geometry in this fragment; stored deltas retain their own
/// complete records and their base chain.
fn design_dependencies(
    source: &Design,
    keep: &dyn Fn(&str) -> bool,
) -> std::collections::BTreeSet<String> {
    use cadmpeg_ir::design::container::Container;
    use cadmpeg_ir::design::evaluation::StateBase;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
    let mut required = std::collections::BTreeSet::new();
    for feature in &source.features {
        if !keep(feature.id.as_str()) {
            continue;
        }
        if let FeatureOperation::Spreadsheet(sheet) = &feature.definition.operation {
            required.insert(sheet.as_str().to_owned());
            if let Some(sheet) = source.spreadsheets.iter().find(|row| row.id == *sheet) {
                required.extend(
                    sheet
                        .cells()
                        .iter()
                        .map(|cell| cell.parameter.as_str().to_owned()),
                );
            }
        }
    }
    let by_id: std::collections::BTreeMap<_, _> = source
        .evaluations
        .iter()
        .map(|row| (row.id.as_str(), row))
        .collect();
    let mut pending: Vec<_> = source
        .evaluations
        .iter()
        .filter(|row| {
            keep(row.id.as_str())
                || match &row.of {
                    Evaluated::State(Position::After(Member::Feature(id)))
                    | Evaluated::Tool(id) => keep(id.as_str()),
                    _ => false,
                }
        })
        .map(|row| row.id.as_str())
        .collect();
    while let Some(id) = pending.pop() {
        if !required.insert(id.to_owned()) {
            continue;
        }
        let Some(row) = by_id.get(id) else { continue };
        required.insert(row.scope.as_str().to_owned());
        if let Some(configuration) = &row.configuration {
            required.insert(configuration.as_str().to_owned());
        }
        if let Some(content) = &row.content {
            if let StateBase::Evaluation(base) = &content.base {
                pending.push(base.as_str());
            }
        }
    }
    // Containers carry their original order. Other members can remain outside a
    // component fragment, just as its original document root can.
    for _ in 0..64 {
        let before = required.len();
        for container in &source.containers {
            let selected = match container {
                Container::Ordered { members, .. } => members.iter().any(|member| match member {
                    Member::Feature(id) => keep(id.as_str()),
                    Member::Container(id) => required.contains(id.as_str()),
                }),
                Container::Unordered { members, .. } | Container::Unstated { members, .. } => {
                    members.iter().any(|member| match member {
                        Member::Feature(id) => keep(id.as_str()),
                        Member::Container(id) => required.contains(id.as_str()),
                    })
                }
            };
            if selected {
                required.insert(container.id().as_str().to_owned());
            }
        }
        if before == required.len() {
            break;
        }
    }
    for scope in &source.scopes {
        if scope.roots.iter().any(|id| required.contains(id.as_str())) {
            required.insert(scope.definition.as_str().to_owned());
        }
    }
    required
}

macro_rules! design_arenas {
    ($($field:ident),* $(,)?) => {
        #[cfg(test)]
        pub(crate) const DESIGN_ARENAS: &[&str] = &[$(concat!("design.", stringify!($field))),*];
        /// The design records of `source` whose identity `keep` accepts, and the names of the
        /// entities `keep` accepts. A design record shares the identity of the `model` record it
        /// restates, so a slice that keeps a model row keeps its design record. Naming every
        /// arena here keeps the selection explicit.
        pub(crate) fn design(source: &Design, keep: &dyn Fn(&str) -> bool) -> Design {
            let required = design_dependencies(source, keep);
            let keep_design = |id: &str| keep(id) || required.contains(id);
            let mut selected = Design::default();
            $(selected.$field = pick(&source.$field, &keep_design);)*
            for scope in &mut selected.scopes {
                for current in &mut scope.current { current.bodies.retain(|body| keep(body.as_str())); }
            }
            selected.names = source.names
                    .entries()
                    .iter()
                    .filter(|(entity, _)| keep(entity.id()))
                    .map(|(entity, entry)| (entity.clone(), entry.clone()))
                    .collect::<std::collections::BTreeMap<_, _>>()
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

macro_rules! model_arenas {
    ($($field:ident),* $(,)?) => {
        /// The `model` home arenas [`model`] selects from, by name.
        #[cfg(test)]
        pub(crate) const MODEL_ARENAS: &[&str] = &[$(stringify!($field)),*];

        /// The rows of `source` whose identity `keep` accepts, arena by arena and in order,
        /// with the regeneration predecessor of each kept feature whose predecessor is kept.
        pub(crate) fn model(source: &Model, keep: &dyn Fn(&str) -> bool) -> Result<Model, String> {
            let mut selected = Model::default();
            $(selected.$field = pick(&source.$field, keep);)*
            let edges: Vec<_> = selected
                .features
                .iter()
                .filter_map(|feature| {
                    let parent = source.feature_regeneration_parent(&feature.id)?;
                    keep(parent.as_str()).then(|| (feature.id.clone(), parent.clone()))
                })
                .collect();
            for (child, parent) in edges {
                selected
                    .set_feature_regeneration_parent(&child, &parent)
                    .map_err(|err| err.to_string())?;
            }
            Ok(selected)
        }
    };
}

model_arenas!(
    assets,
    features,
    feature_input_topologies,
    feature_result_topologies,
    configurations,
    parameters,
    sketches,
    sketch_entities,
    sketch_constraints,
    spatial_sketches,
    spatial_sketch_entities,
    spatial_sketch_constraints,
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
    use cadmpeg_ir::document::{ArenaHome, ArenaName};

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
