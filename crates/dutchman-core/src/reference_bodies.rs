//! The reference body of a SolidWorks Smart Feature. A part with a Smart Feature also stores the
//! body that stands for the component the feature belongs to, in a section of its own. The part
//! opened alone keeps it. An assembly places the part without it, as SolidWorks does.
//!
//! A Tab and Slot feature also keeps its tools, the solids it joins and cuts, in a section of its
//! own. Its result is in the part's bodies already, so the tools are never bodies of the part.
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::annotations::{AnnotationTarget, Annotations};
use cadmpeg_ir::CadIr;

use crate::report::MissingGeometry;
use crate::{Model, Report, Severity};

/// The folder of a part file that holds what its Smart Features refer to.
const SMART_FEATURES: &str = "smartcomp/";
/// Where a part file holds the part's own bodies: the modeled ones in `Contents/Config-0-Partition`,
/// and the imported ones in `Config-0-FeatureBodies/LocalBodies`.
const OWN: [&str; 2] = ["contents/", "config-"];

/// The end of the name of the section that holds the tools of Tab and Slot features.
const TAB_AND_SLOT: &str = "-tabandslotbodies";

/// The file sections that each body comes from. A body of another configuration is stated under
/// that configuration's state, so one body can have several.
type Sections<'a> = BTreeMap<&'a str, BTreeSet<String>>;

fn sections(annotations: &Annotations) -> Sections<'_> {
    let mut found = Sections::new();
    for (key, at) in &annotations.provenance {
        let id = match key.target() {
            AnnotationTarget::Entity(id) => id,
            AnnotationTarget::Delta { record, .. } => record,
        };
        found
            .entry(id)
            .or_default()
            .insert(at.stream().trim_start_matches('/').to_ascii_lowercase());
    }
    found
}

/// What the file says about the bodies of one configuration.
#[derive(Debug, PartialEq, Eq)]
enum Bodies {
    /// Every body is the part's own.
    Own,
    /// These are reference bodies, and at least one other body is the part's own.
    Reference(BTreeSet<String>),
    /// The file does not say of each body which it is.
    Unknown,
}

fn sort(ir: &CadIr, sections: &Sections<'_>) -> Bodies {
    // One body needs no telling apart.
    if ir.geometry.bodies.len() < 2 {
        return Bodies::Own;
    }
    let mut reference = BTreeSet::new();
    for body in &ir.geometry.bodies {
        let Some(from) = sections.get(body.id.as_str()) else {
            return Bodies::Unknown;
        };
        if from
            .iter()
            .all(|section| section.starts_with(SMART_FEATURES))
        {
            reference.insert(body.id.as_str().to_owned());
        } else if !from
            .iter()
            .all(|section| OWN.iter().any(|own| section.starts_with(own)))
        {
            return Bodies::Unknown;
        }
    }
    if reference.is_empty() {
        Bodies::Own
    } else if reference.len() == ir.geometry.bodies.len() {
        Bodies::Unknown
    } else {
        Bodies::Reference(reference)
    }
}

/// Takes the tools of Tab and Slot features out of `ir`, a part. When the part has no other body,
/// they stay.
pub(crate) fn leave_out_tools(ir: &mut CadIr, annotations: &Annotations, report: &mut Report) {
    let sections = sections(annotations);
    let tools: BTreeSet<String> = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .filter(|id| {
            sections
                .get(id)
                .is_some_and(|from| from.iter().all(|section| section.ends_with(TAB_AND_SLOT)))
        })
        .map(str::to_owned)
        .collect();
    if tools.is_empty() || tools.len() == ir.geometry.bodies.len() {
        return;
    }
    let count = match tools.len() {
        1 => "1 tool body".to_owned(),
        n => format!("{n} tool bodies"),
    };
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

/// Takes the reference bodies out of `model`, a part that an assembly places. When the file does
/// not say which bodies are the part's own, all of them stay and the part counts as incomplete.
pub(crate) fn leave_out(model: &mut Model, report: &mut Report) {
    let Some(fidelity) = &model.fidelity else {
        if model.ir.geometry.bodies.len() > 1 {
            unknown(model, report);
        }
        return;
    };
    let sections = sections(&fidelity.annotations);
    let here = sort(&model.ir, &sections);
    let stored: Vec<(String, Bodies)> = model
        .configuration_geometry
        .iter()
        .map(|(name, ir)| (name.clone(), sort(ir, &sections)))
        .collect();
    let mut unsure = here == Bodies::Unknown;
    if let Bodies::Reference(bodies) = &here {
        match crate::hidden::leave_out(&mut model.ir, bodies) {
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
            Err(why) => {
                report.push(
                    Severity::Degraded,
                    "bodies",
                    format!("the reference body of a Smart Feature stays, as {why}"),
                );
                unsure = true;
            }
        }
    }
    for (name, bodies) in stored {
        match bodies {
            Bodies::Own => {}
            Bodies::Unknown => unsure = true,
            Bodies::Reference(bodies) => {
                if let Some(ir) = model.configuration_geometry.get_mut(&name) {
                    unsure |=
                        crate::hidden::leave_out(std::sync::Arc::make_mut(ir), &bodies).is_err();
                }
            }
        }
    }
    if unsure {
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
            let annotations = model.fidelity.take().unwrap().annotations;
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
            assert_eq!(report.losses().len(), 2 - left);
        }
    }

    #[test]
    fn a_part_whose_file_does_not_say_which_body_is_its_own_is_named() {
        for from in [
            [Some(PARTITION), None],
            [Some(PARTITION), Some("Other/Bodies")],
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
