//! Couplings, such as gears and screws, as SolidCraft motion links.
use dutchman_core::{Assembly, Report, Severity};
use serde_json::{json, Value};

/// The motion links between the written joints. `ids` gives the id each of the assembly's
/// joints is written with; a link to one that is not written is left out with the reason.
pub(super) fn links(assembly: &Assembly, ids: &[Option<u64>], report: &mut Report) -> Vec<Value> {
    let (links, notes) = dutchman_core::motion_links(assembly);
    for note in notes {
        report.push(Severity::Dropped, "joints", note);
    }
    let mut out = Vec::new();
    for link in links {
        let id = |(joint, _): (usize, usize)| ids.get(joint).copied().flatten();
        let (Some(driver), Some(follower)) = (id(link.driver), id(link.follower)) else {
            let label = assembly.joints.get(link.coupling).map_or_else(
                || "a coupling".to_owned(),
                |joint| joint.note_label(link.coupling),
            );
            report.push(
                Severity::Dropped,
                "joints",
                format!("{label}: its motion link is left out, as a joint it links was left out"),
            );
            continue;
        };
        out.push(json!({
            "a": driver,
            "b": follower,
            "ia": link.driver.1,
            "ib": link.follower.1,
            "ratio": link.ratio,
            "offset": link.offset,
        }));
    }
    if !out.is_empty() {
        report.push(
            Severity::Info,
            "joints",
            format!(
                "{} written as {}, so the parts still move together",
                counted(out.len(), "coupling", "couplings"),
                if out.len() == 1 {
                    "a motion link"
                } else {
                    "motion links"
                }
            ),
        );
    }
    out
}

fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use dutchman_core::{placement::IDENTITY, Coupling, Joint, Motion, Placement};

    #[test]
    fn a_link_to_a_joint_that_is_not_written_names_the_coupling() {
        // Hinges at x = 0 and 30 on one part, and gears between the two parts on them.
        let joint = |a: usize, b: usize, ax: f64, bx: f64, motion: Motion| {
            let (mut frame_a, mut frame_b) = (IDENTITY, IDENTITY);
            (frame_a[0][3], frame_b[0][3]) = (ax, bx);
            Joint {
                conflicting: false,
                as_built_group: false,
                a: vec![a],
                b: vec![b],
                frame_a,
                frame_b,
                suppressed: false,
                flip: true,
                label: matches!(motion, Motion::Coupled(_))
                    .then(|| "joint \"Gear pair\"".to_owned()),
                motion,
            }
        };
        let hinge = Motion::Revolute {
            angle: 0.0,
            limits: None,
        };
        let gears = Motion::Coupled(Coupling::Gears {
            radii: [10.0, 20.0],
        });
        let assembly = Assembly {
            own_part: None,
            parts: Vec::new(),
            definitions: Vec::new(),
            identities: Vec::new(),
            placements: (0..3)
                .map(|part| Placement {
                    unproven: false,
                    hidden: false,
                    name: None,
                    part,
                    transform: IDENTITY,
                })
                .collect(),
            joints: vec![
                joint(0, 1, 0.0, 0.0, hinge.clone()),
                joint(0, 2, 30.0, 30.0, hinge),
                joint(1, 2, 0.0, 30.0, gears),
            ],
            left_out: Vec::new(),
            held: Vec::new(),
            joint_notes: Vec::new(),
            stored_placements: Vec::new(),
        };
        let mut report = Report::default();
        assert!(links(&assembly, &[Some(1), None, None], &mut report).is_empty());
        let said: Vec<&str> = report
            .losses()
            .iter()
            .map(|loss| loss.detail.as_str())
            .collect();
        assert_eq!(
            said,
            ["joint \"Gear pair\": its motion link is left out, as a joint it links was left out"]
        );
    }
}
