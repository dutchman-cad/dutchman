//! The reference body of a SolidWorks Smart Feature. A part with a Smart Feature also stores the
//! body that stands for the component the feature belongs to, in a section of its own. The part
//! opened alone keeps it. An assembly places the part without it, as SolidWorks does.
//!
//! A Tab and Slot feature also keeps its tools, the solids it joins and cuts, in a section of its
//! own. Its result is in the part's bodies already, so the tools are never bodies of the part.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use cadmpeg_ir::annotations::{AnnotationTarget, Annotations};
use cadmpeg_ir::CadIr;

use crate::report::MissingGeometry;
use crate::{Model, Report, Severity};

/// What a section of a part file holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Section {
    /// The part's own bodies: the modeled ones in `Contents/Config-0-Partition`, or in
    /// `Config-0-Body` where a file has no partition, and the imported ones in
    /// `Config-0-FeatureBodies/LocalBodies`.
    Own,
    /// What a Smart Feature refers to, as in `SmartComp/SC_LIB_FEAT_0`.
    Reference,
    /// The tools of Tab and Slot features, in `Contents/Config-0-TabAndSlotBodies`.
    Tools,
    /// Anything else. Its name does not prove that its bodies are the part's.
    Other,
}

impl Section {
    fn named(name: &str) -> Self {
        let name = name.replace('\\', "/").to_ascii_lowercase();
        let name = name.trim_start_matches('/');
        if name.starts_with("smartcomp/") {
            return Self::Reference;
        }
        let name = name.strip_prefix("contents/").unwrap_or(name);
        let Some(numbered) = name.strip_prefix("config-") else {
            return Self::Other;
        };
        let rest = numbered.trim_start_matches(|digit: char| digit.is_ascii_digit());
        if rest.len() == numbered.len() {
            return Self::Other;
        }
        match rest {
            "-partition" | "-body" | "-featurebodies/localbodies" => Self::Own,
            "-tabandslotbodies" => Self::Tools,
            _ => Self::Other,
        }
    }
}

/// The kinds of section that each body comes from. A body of another configuration is stated
/// under that configuration's state, so one body can have several.
type Sections<'a> = BTreeMap<&'a str, BTreeSet<Section>>;

/// The sections of the records of which `wanted` holds.
fn sections<'a>(annotations: &'a Annotations, wanted: impl Fn(&str) -> bool) -> Sections<'a> {
    let mut found = Sections::new();
    for (key, at) in &annotations.provenance {
        let id = match key.target() {
            AnnotationTarget::Entity(id) => id,
            AnnotationTarget::Delta { record, .. } => record,
        };
        if wanted(id) {
            found
                .entry(id)
                .or_default()
                .insert(Section::named(at.stream()));
        }
    }
    found
}

fn sections_of<'a>(ir: &CadIr, annotations: &'a Annotations) -> Sections<'a> {
    let bodies: BTreeSet<&str> = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .collect();
    sections(annotations, |id| bodies.contains(id))
}

/// The bodies of `ir` that come from sections of the one kind `from`.
fn bodies_from(ir: &CadIr, sections: &Sections<'_>, from: Section) -> BTreeSet<String> {
    ir.geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .filter(|id| {
            sections
                .get(id)
                .is_some_and(|found| found.iter().all(|section| *section == from))
        })
        .map(str::to_owned)
        .collect()
}

/// Takes the tools of Tab and Slot features out of `ir`, a part. When the part has no other body,
/// they stay.
pub(crate) fn leave_out_tools(ir: &mut CadIr, annotations: &Annotations, report: &mut Report) {
    let tools = bodies_from(ir, &sections_of(ir, annotations), Section::Tools);
    if tools.is_empty() {
        return;
    }
    let count = match tools.len() {
        1 => "1 tool body".to_owned(),
        n => format!("{n} tool bodies"),
    };
    if tools.len() == ir.geometry.bodies.len() {
        report.push(
            Severity::Degraded,
            "bodies",
            format!("{count} of Tab and Slot features stand in for the part, because no body of the part itself was read"),
        );
        return;
    }
    match crate::hidden::leave_out(ir, &tools) {
        Ok(()) => report.push(
            Severity::Info,
            "bodies",
            format!("{count} that Tab and Slot features used up were not converted"),
        ),
        Err(why) => report.push(
            Severity::Degraded,
            "bodies",
            format!("{count} that Tab and Slot features used up were converted too, as {why}"),
        ),
    }
}

/// Takes the tools of Tab and Slot features out of each configuration that a part stores. Where
/// they stay, [`check`] names the part once an assembly places that configuration.
pub(crate) fn leave_out_stored_tools(
    configurations: &mut BTreeMap<String, Arc<CadIr>>,
    annotations: &Annotations,
) {
    leave_out_stored(configurations, annotations, Section::Tools);
}

fn leave_out_stored(
    configurations: &mut BTreeMap<String, Arc<CadIr>>,
    annotations: &Annotations,
    from: Section,
) {
    for ir in configurations.values_mut() {
        let bodies = bodies_from(ir, &sections_of(ir, annotations), from);
        if bodies.is_empty() || bodies.len() == ir.geometry.bodies.len() {
            continue;
        }
        let mut without = CadIr::clone(ir);
        if crate::hidden::leave_out(&mut without, &bodies).is_ok() {
            *ir = Arc::new(without);
        }
    }
}

/// The ids of what a part file holds for the tools of its Tab and Slot features.
pub(crate) fn tool_ids(annotations: &Annotations) -> BTreeSet<&str> {
    sections(annotations, |_| true)
        .into_iter()
        .filter(|(_, from)| from.iter().all(|section| *section == Section::Tools))
        .map(|(id, _)| id)
        .collect()
}

/// Takes the reference bodies out of `model`, a part that an assembly places, in each of its
/// configurations. [`check`] then names the part if one stays.
pub(crate) fn leave_out(model: &mut Model, report: &mut Report) {
    let Some(fidelity) = &model.fidelity else {
        return;
    };
    let annotations = &fidelity.annotations;
    let bodies = bodies_from(
        &model.ir,
        &sections_of(&model.ir, annotations),
        Section::Reference,
    );
    leave_out_stored(
        &mut model.configuration_geometry,
        annotations,
        Section::Reference,
    );
    if bodies.is_empty() || bodies.len() == model.ir.geometry.bodies.len() {
        return;
    }
    match crate::hidden::leave_out(&mut model.ir, &bodies) {
        Ok(()) => {
            // The bodies that stay are a part of the file's: restate them.
            model.source_step = None;
            let (count, are) = match bodies.len() {
                1 => ("1 reference body".to_owned(), "is"),
                n => (format!("{n} reference bodies"), "are"),
            };
            report.push(
                Severity::Info,
                "bodies",
                format!("{count} of a Smart Feature {are} left out here, because the assembly places only the part's own bodies"),
            );
        }
        Err(why) => report.push(
            Severity::Degraded,
            "bodies",
            format!("the reference body of a Smart Feature stays, as {why}"),
        ),
    }
}

/// Names `model`, a part in the configuration that an assembly places, as incomplete unless the
/// file says that each of its bodies is the part's own.
pub(crate) fn check(model: &Model, report: &mut Report) {
    let bodies = &model.ir.geometry.bodies;
    let own = match &model.fidelity {
        None => bodies.len() < 2,
        Some(fidelity) => {
            let sections = sections_of(&model.ir, &fidelity.annotations);
            bodies
                .iter()
                .all(|body| match sections.get(body.id.as_str()) {
                    Some(from) => from.iter().all(|section| *section == Section::Own),
                    // One body without a stated section needs no telling apart.
                    None => bodies.len() < 2,
                })
        }
    };
    if !own {
        unknown(model, report);
    }
}

fn unknown(model: &Model, report: &mut Report) {
    report.record_missing_geometry(MissingGeometry {
        name: model.name.clone(),
        own_bodies_unknown: true,
        ..MissingGeometry::default()
    });
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::hidden::tests::two_cubes;
    use cadmpeg_ir::annotations::AnnotationBuilder;
    use cadmpeg_ir::Exactness;

    const PARTITION: &str = "Contents/Config-0-Partition";
    const IMPORTED: &str = "Config-0-FeatureBodies/LocalBodies";
    const SMART: &str = "SmartComp/SC_LIB_FEAT_0";

    /// Two cubes, each from the file section given, or from none that is stated.
    fn part(from: [Option<&str>; 2]) -> Model {
        let mut model = two_cubes(None);
        let mut annotations = AnnotationBuilder::new();
        for (body, section) in model.ir.geometry.bodies.iter().zip(from) {
            if let Some(section) = section {
                annotations
                    .annotate(&body.id, section, None, "body", Exactness::ByteExact)
                    .unwrap();
            }
        }
        model.fidelity.as_mut().unwrap().annotations = annotations.build();
        model
    }

    fn placed(mut model: Model) -> (Model, Report) {
        let mut report = Report::default();
        leave_out(&mut model, &mut report);
        check(&model, &mut report);
        (model, report)
    }

    #[test]
    fn the_reference_body_of_a_smart_feature_is_not_placed() {
        for order in [[0, 1], [1, 0]] {
            let sections = [Some(PARTITION), Some(SMART)];
            let model = part(order.map(|at| sections[at]));
            let own = model.ir.geometry.bodies[order[0]].id.clone();
            let (model, report) = placed(model);
            let bodies = &model.ir.geometry.bodies;
            assert_eq!(bodies.len(), 1);
            assert_eq!(bodies[0].id, own);
            assert_eq!(model.ir.geometry.faces.len(), 6);
            assert_eq!(model.ir.geometry.edges.len(), 12);
            assert!(report.incomplete_message().is_none());
            assert_eq!(report.losses().len(), 1);
        }
    }

    #[test]
    fn definitions_and_history_positions_drop_the_reference_body_too() {
        let mut model = part([Some(PARTITION), Some(SMART)]);
        let ids: Vec<_> = model
            .ir
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect();
        for definition in &mut model.ir.model.product_definitions {
            definition.bodies = ids.clone();
        }
        let snapshot: CadIr = CadIr::clone(&model.ir);
        model
            .configuration_geometry
            .insert("Default".to_owned(), std::sync::Arc::new(snapshot));
        let (model, _) = placed(model);
        for ir in [&*model.ir, &*model.configuration_geometry["Default"]] {
            assert_eq!(ir.geometry.bodies.len(), 1);
            assert!(!ir.model.product_definitions.is_empty());
            for definition in &ir.model.product_definitions {
                assert_eq!(definition.bodies, ids[..1]);
            }
        }
    }

    #[test]
    fn a_part_keeps_all_its_own_and_imported_bodies() {
        for second in [PARTITION, IMPORTED] {
            let (model, report) = placed(part([Some(PARTITION), Some(second)]));
            assert_eq!(model.ir.geometry.bodies.len(), 2);
            assert!(report.losses().is_empty());
            assert!(report.incomplete_message().is_none());
        }
    }

    #[test]
    fn the_tools_of_a_tab_and_slot_feature_are_not_bodies_of_the_part() {
        const TOOLS: &str = "Contents/Config-0-TabAndSlotBodies";
        for (from, left) in [
            ([PARTITION, TOOLS], 1),
            ([TOOLS, PARTITION], 1),
            ([PARTITION, PARTITION], 2),
            ([TOOLS, TOOLS], 2),
        ] {
            let mut model = part(from.map(Some));
            let own: Vec<_> = model
                .ir
                .geometry
                .bodies
                .iter()
                .zip(from)
                .filter(|(_, section)| left == 2 || *section == PARTITION)
                .map(|(body, _)| body.id.clone())
                .collect();
            let annotations = model.fidelity.clone().unwrap().annotations;
            let mut report = Report::default();
            leave_out_tools(&mut model.ir, &annotations, &mut report);
            let kept: Vec<_> = model
                .ir
                .geometry
                .bodies
                .iter()
                .map(|body| body.id.clone())
                .collect();
            assert_eq!(kept, own);
            assert_eq!(model.ir.geometry.faces.len(), 6 * left);
            // The tools left out, or the tools that are all there is.
            assert_eq!(report.losses().len(), usize::from(from.contains(&TOOLS)));
            let (_, report) = placed(model);
            assert_eq!(
                report.incomplete_message().is_some(),
                from == [TOOLS, TOOLS]
            );
        }
    }

    #[test]
    fn the_tools_of_a_configuration_that_is_not_active_are_left_out_too() {
        let mut model = part([Some(PARTITION), Some("Contents/Config-1-TabAndSlotBodies")]);
        let own = model.ir.geometry.bodies[0].id.clone();
        let tool = model.ir.geometry.bodies[1].id.clone();
        let mut configurations =
            BTreeMap::from([("Tall".to_owned(), Arc::new(CadIr::clone(&model.ir)))]);
        let annotations = model.fidelity.clone().unwrap().annotations;
        assert_eq!(
            tool_ids(&annotations).into_iter().collect::<Vec<_>>(),
            [tool.as_str()]
        );
        leave_out_stored_tools(&mut configurations, &annotations);
        let bodies = &configurations["Tall"].geometry.bodies;
        assert_eq!(bodies.len(), 1);
        assert_eq!(bodies[0].id, own);
        *model.ir = CadIr::clone(&configurations["Tall"]);
        assert!(placed(model).1.incomplete_message().is_none());
    }

    #[test]
    fn a_configuration_that_is_not_placed_does_not_make_the_part_incomplete() {
        let doubtful = part([Some(PARTITION), Some("Contents/Config-1-NewBodies")]);
        let mut model = part([Some(PARTITION), Some(PARTITION)]);
        model
            .configuration_geometry
            .insert("Tall".to_owned(), Arc::new(CadIr::clone(&doubtful.ir)));
        assert!(placed(model).1.incomplete_message().is_none());
        assert!(placed(doubtful).1.incomplete_message().is_some());
    }

    #[test]
    fn a_lone_body_counts_as_the_parts_own_unless_its_section_says_otherwise() {
        for (section, own) in [
            (Some(PARTITION), true),
            (Some("Config-0-Body"), true),
            (Some(IMPORTED), true),
            (None, true),
            (Some(SMART), false),
            (Some("Contents/Config-0-TabAndSlotBodies"), false),
            (Some("Contents/Config-0-NewBodies"), false),
        ] {
            let mut model = part([section, Some(PARTITION)]);
            let second = model.ir.geometry.bodies[1].id.to_string();
            crate::hidden::leave_out(&mut model.ir, &BTreeSet::from([second])).unwrap();
            let (model, report) = placed(model);
            assert_eq!(model.ir.geometry.bodies.len(), 1);
            assert_eq!(report.incomplete_message().is_none(), own, "{section:?}");
        }
    }

    #[test]
    fn a_part_whose_file_does_not_say_which_body_is_its_own_is_named() {
        for from in [
            [Some(PARTITION), None],
            [Some(PARTITION), Some("Other/Bodies")],
            [Some(PARTITION), Some("Contents/Config-0-NewBodies")],
            [Some(PARTITION), Some("Config-Partition")],
            [Some(SMART), Some(SMART)],
        ] {
            let mut model = part(from);
            model.name = "Pin".to_owned();
            let (model, report) = placed(model);
            assert_eq!(model.ir.geometry.bodies.len(), 2);
            let message = report.incomplete_message().unwrap();
            assert!(message.contains("\"Pin\""), "{message}");
        }
    }
}
