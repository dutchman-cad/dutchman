//! Bodies of a SolidWorks part that belong to configurations it was not saved in.
//!
//! cadmpeg gives such a body to its configuration where it can tell which one that is. Where it
//! can't, the body stays beside the part's own ones, and a loss says so. The part would then show
//! the shapes of several configurations at once.
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::BodyKind;

use crate::report::MissingGeometry;
use crate::{Report, Severity};

/// cadmpeg's codes for bodies outside the saved configuration, after the format's name.
const OUTSIDE: [&str; 2] = [
    "design.configuration-body-unplaced",
    "design.configuration-state-unplaced",
];

/// cadmpeg's codes for a part whose saved configuration it could not tell.
const SAVED_UNKNOWN: [&str; 2] = [
    "design.configuration-active-unread",
    "config.active-identity-unresolved",
];

/// Hides the bodies of the part `name` that belong to other configurations than the saved one.
/// They are named as unknown and stay shown when the saved configuration is not known, or when no
/// other body would be left to see.
pub(crate) fn hide(ir: &mut CadIr, losses: &[LossNote], name: &str, report: &mut Report) {
    let said = |codes: &[&str]| {
        losses
            .iter()
            .any(|note| codes.contains(&note.code.local_code()))
    };
    if !said(&OUTSIDE) {
        return;
    }
    let scopes = &ir.design.scopes;
    let bodies = &mut ir.geometry.bodies;
    let (mut others, own): (Vec<_>, Vec<_>) = bodies
        .iter_mut()
        .filter(|body| body.kind != BodyKind::Wire)
        .partition(|body| {
            scopes
                .iter()
                .any(|scope| scope.unproduced.contains(&body.id))
        });
    if others.is_empty() {
        return;
    }
    if said(&SAVED_UNKNOWN) || own.iter().all(|body| body.visible == Some(false)) {
        report.record_missing_geometry(MissingGeometry {
            name: name.to_owned(),
            own_bodies_unknown: true,
            ..MissingGeometry::default()
        });
        return;
    }
    for body in &mut others {
        body.visible = Some(false);
    }
    let said = match others.len() {
        1 => "1 body belongs to another configuration of this part and is hidden".to_owned(),
        n => format!("{n} bodies belong to other configurations of this part and are hidden"),
    };
    report.push(Severity::Info, "bodies", said);
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::hidden::tests::two_cubes;
    use cadmpeg_ir::report::loss::{LossTaxonomy, NamespacedLossKind};
    use serde_json::json;

    fn note(code: &str) -> LossNote {
        LossNote::new(
            NamespacedLossKind::new_owned(
                "sldprt".to_owned(),
                code.to_owned(),
                LossTaxonomy::ParametricRecordOmitted,
            )
            .unwrap(),
            "bodies outside the current state".to_owned(),
        )
    }

    /// Two cubes whose last `outside` are not the saved configuration's, after [`hide`]: which of
    /// them are hidden, and what the report says.
    fn after(outside: usize, codes: &[&str]) -> ([bool; 2], Report) {
        let mut wire = crate::ir_wire::to_value(&two_cubes(None).ir).unwrap();
        let bodies = wire["geometry"]["bodies"].as_array().unwrap();
        let ids: Vec<_> = bodies.iter().map(|body| body["id"].clone()).collect();
        wire["design"]["scopes"] = json!([{
            "definition": wire["model"]["product_definitions"][0]["id"], "roots": [],
            "active_arrangements": [], "occurrences": {}, "current": [],
            "unproduced": ids[2 - outside..]}]);
        let mut ir = crate::ir_wire::from_str(&wire.to_string()).unwrap();
        let losses: Vec<_> = codes.iter().map(|code| note(code)).collect();
        let mut report = Report::default();
        hide(&mut ir, &losses, "Bracket", &mut report);
        let hidden = [0, 1].map(|at| ir.geometry.bodies[at].visible == Some(false));
        (hidden, report)
    }

    #[test]
    fn a_body_of_another_configuration_is_hidden_and_named() {
        for code in OUTSIDE {
            let (hidden, report) = after(1, &[code]);
            assert_eq!(hidden, [false, true], "{code}");
            assert_eq!(report.incomplete_message(), None);
            let said: Vec<_> = report.losses().iter().map(|loss| &loss.detail).collect();
            assert_eq!(
                said,
                ["1 body belongs to another configuration of this part and is hidden"]
            );
        }
    }

    #[test]
    fn a_part_that_does_not_say_which_bodies_are_its_own_is_incomplete() {
        // The saved configuration is unknown, or every body belongs to another one.
        for (outside, codes) in [
            (1, &[OUTSIDE[0], SAVED_UNKNOWN[0]][..]),
            (1, &[OUTSIDE[0], SAVED_UNKNOWN[1]][..]),
            (2, &OUTSIDE[..1]),
        ] {
            let (hidden, report) = after(outside, codes);
            assert_eq!(hidden, [false, false], "{codes:?}");
            let said = report.incomplete_message().unwrap();
            assert!(said.contains("which of its bodies belong to"), "{said}");
        }
    }

    #[test]
    fn bodies_that_no_loss_names_stay_as_they_are() {
        for (outside, codes) in [(1, &[][..]), (0, &OUTSIDE[..])] {
            let (hidden, report) = after(outside, codes);
            assert_eq!(hidden, [false, false]);
            assert_eq!(report.incomplete_message(), None);
            assert!(report.losses().is_empty());
        }
    }
}
