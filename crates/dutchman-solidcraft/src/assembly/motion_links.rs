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
