//! Name the bodies that come out open because the reader left out one of their faces.
//!
//! The file does not say whether a body is a solid, so the reader's own note is the only sign:
//! the body closes everywhere but at a face it could not state. A body that is open in the file
//! too has another code, and is no loss.
use std::collections::{BTreeMap, BTreeSet};

use crate::report::MissingGeometry;
use crate::Report;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

/// cadmpeg's code for such a body, after the format's name.
const FACE_LEFT_OUT: &str = "topology.body-face-left-out";

/// The id and the name in the reader's note of a body. The note of a component of an archive
/// starts with the component. `None` for a note that names a stored step and no body: the design
/// holds the finished body, not that state of it.
fn body(message: &str) -> Option<(&str, Option<&str>)> {
    let (head, _) = message.split_once(" is not closed: ")?;
    let at = if head.starts_with("body ") {
        0
    } else {
        head.find(": body ")? + 2
    };
    let named = head.get(at..)?.strip_prefix("body ")?;
    let (id, name) = named.split_once(' ').unwrap_or((named, ""));
    let name = name.strip_prefix('"').and_then(|n| n.strip_suffix('"'));
    Some((id, name.filter(|name| !name.trim().is_empty())))
}

/// The bodies that `losses` call open for a face left out, by id, with the names they have.
pub(crate) fn find(ir: &CadIr, losses: &[LossNote]) -> Vec<(String, String)> {
    losses
        .iter()
        .filter(|note| note.code.local_code() == FACE_LEFT_OUT)
        .filter_map(|note| body(&note.message))
        .map(|(id, name)| {
            let stored = || {
                let body = ir.geometry.bodies.iter().find(|b| b.id.as_str() == id)?;
                body.name.as_ref().map(ToString::to_string)
            };
            let name = name.map(str::to_owned).or_else(stored);
            (id.to_owned(), name.unwrap_or_default())
        })
        .collect()
}

/// Records each body of `found` as a solid that opens as a surface, apart from those that the
/// design dropped since: `before` holds the ids of the bodies it had when they were found.
pub(crate) fn record(
    found: Vec<(String, String)>,
    before: &BTreeSet<String>,
    ir: &CadIr,
    report: &mut Report,
) {
    let mut open = BTreeMap::<String, u64>::new();
    for (id, name) in found {
        let gone = before.contains(&id) && !ir.geometry.bodies.iter().any(|b| b.id.as_str() == id);
        if !gone {
            *open.entry(name).or_default() += 1;
        }
    }
    // Bodies of one name are one record: a later one would replace the earlier.
    for (name, solids) in open {
        report.record_missing_geometry(MissingGeometry {
            name,
            open_solids: solids,
            solids,
            bodies: solids,
            ..MissingGeometry::default()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::report::loss::{LossTaxonomy, NamespacedLossKind};

    fn note(format: &str, code: &str, message: &str) -> LossNote {
        LossNote::new(
            NamespacedLossKind::new_owned(
                format.to_owned(),
                code.to_owned(),
                LossTaxonomy::TopologyNotTransferred,
            )
            .unwrap(),
            message.to_owned(),
        )
    }

    fn said(losses: &[LossNote], before: &[&str]) -> Vec<(String, u64)> {
        let ir = CadIr::empty();
        let mut report = Report::default();
        let before = before.iter().map(|id| (*id).to_owned()).collect();
        record(find(&ir, losses), &before, &ir, &mut report);
        assert_eq!(
            report.incomplete_message().is_some(),
            report.missing_geometry().next().is_some()
        );
        report
            .missing_geometry()
            .map(|part| (part.name.clone(), part.open_solids))
            .collect()
    }

    const GAP: &str = "is not closed: 3 of the 36 edges of its 23 faces are open; the decode \
                       leaves out a face or a side of a face";

    #[test]
    fn a_body_open_for_a_face_left_out_makes_the_result_incomplete() {
        for format in ["f3d", "inventor", "sat"] {
            let named = note(
                format,
                FACE_LEFT_OUT,
                &format!("body {format}:brep:entity#1 \"Lid 2\" {GAP}"),
            );
            assert_eq!(said(&[named], &[]), [("Lid 2".to_owned(), 1)]);
        }
        let member = format!("archive member a/b.f3d: body f3d:brep:entity#1 \"Lid\" {GAP}");
        assert_eq!(
            said(&[note("f3d", FACE_LEFT_OUT, &member)], &[]),
            [("Lid".to_owned(), 1)]
        );
    }

    #[test]
    fn bodies_of_one_name_and_without_a_name_are_all_counted() {
        let notes = [
            note(
                "f3d",
                FACE_LEFT_OUT,
                &format!("body f3d:brep:entity#1 \"Lid\" {GAP}"),
            ),
            note(
                "f3d",
                FACE_LEFT_OUT,
                &format!("body f3d:brep:entity#2 \"Lid\" {GAP}"),
            ),
            note(
                "f3d",
                FACE_LEFT_OUT,
                &format!("body f3d:brep:entity#3 {GAP}"),
            ),
        ];
        assert_eq!(
            said(&notes, &[]),
            [(String::new(), 1), ("Lid".to_owned(), 2)]
        );
    }

    #[test]
    fn a_body_open_in_the_file_a_stored_step_and_a_dropped_body_are_no_loss() {
        let open = note(
            "f3d",
            "topology.body-nearly-closed",
            "body f3d:brep:entity#1 \"Lid\" is not closed: 3 of the 36 edges of its 23 faces are \
             open; the source stores no other use of these edges",
        );
        let step = note(
            "f3d",
            FACE_LEFT_OUT,
            "evaluation 4: 1 double-sided face(s) inside the material of the stored state state \
             one side only; the body is not closed there",
        );
        let dropped = note(
            "f3d",
            FACE_LEFT_OUT,
            &format!("body f3d:brep:entity#7 \"Lid\" {GAP}"),
        );
        assert!(said(&[open, step, dropped], &["f3d:brep:entity#7"]).is_empty());
    }
}
