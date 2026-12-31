//! Face omissions stated by the STEP writer, before merging can explain a shortage.

use super::*;
use cadmpeg_ir::ids::FaceId;

pub(super) const CODES: [&str; 6] = [
    "step/topology.shell-omitted-outer-face",
    "step/topology.shell-omitted-unclassified-face",
    "step/topology.face-omitted-outer-loop",
    "step/topology.face-omitted-unclassified-loop",
    "step/topology.face-no-writable-bounds",
    SURFACE_NOT_WRITTEN,
];

pub(crate) fn omits_face(code: &str) -> bool {
    CODES.contains(&code)
}

#[derive(Default)]
pub(super) struct LeftOut {
    /// Named faces, including ones also named by another loss.
    pub faces: HashSet<FaceId>,
    /// The number definitely left out, including aggregate unknown-surface losses.
    pub count: u64,
    /// Omissions of read surfaces, disjoint from the faces `Source::into_written` counts.
    pub read: u64,
}

pub(super) fn left_out(model: &Model, report: &Report) -> LeftOut {
    let geometry = &model.ir.geometry;
    let shells = sheet_shells(geometry, &specks(geometry));
    if shells.is_empty() {
        return LeftOut::default();
    }
    let faces: HashMap<_, _> = geometry
        .faces
        .iter()
        .map(|face| (face.id.as_str(), face))
        .collect();
    let mut named = HashSet::new();
    let mut unknown = 0u64;
    let mut aggregates = HashSet::new();
    let mut take = |code: &str, detail: &str, subjects: Vec<String>| {
        if !omits_face(code) {
            return;
        }
        // Older writers state identities in the message rather than a typed subject. Match
        // complete tokens against this part's face table, never substrings or ordinal numbers.
        let words = detail.split_whitespace().map(|word| {
            word.trim_matches(|c: char| {
                matches!(
                    c,
                    '\'' | '"' | '`' | '(' | ')' | '[' | ']' | ',' | ';' | '.' | ':'
                )
            })
        });
        let mut attributed = false;
        for id in subjects.iter().map(String::as_str).chain(words) {
            if let Some(face) = faces.get(id) {
                attributed = true;
                if shells.contains(&face.shell) {
                    named.insert(face.id.clone());
                }
            }
        }
        if code == SURFACE_NOT_WRITTEN && !attributed && aggregates.insert(detail.to_owned()) {
            unknown = unknown.saturating_add(leading_count(detail).unwrap_or(0));
        }
    };
    if let Some(losses) = report.step_face_losses(&Source::of(model).record()) {
        for loss in losses {
            take(
                &loss.code.to_string(),
                &loss.message,
                crate::step::typed_loss_subject(loss),
            );
        }
    } else {
        for loss in report
            .losses()
            .iter()
            .filter(|loss| loss.stage == Stage::Write)
        {
            // The older unscoped report can only settle the existing aggregate unknown-
            // surface check. Face ids can repeat in different assembly parts.
            if loss.code.as_deref() == Some(SURFACE_NOT_WRITTEN) {
                take(SURFACE_NOT_WRITTEN, &loss.detail, Vec::new());
            }
        }
    }
    // Unknown-surface losses may give only an aggregate. Every unread surface is a candidate,
    // including a procedural surface whose construction the writer could not state. In mixed
    // parts only the count beyond the non-sheet candidates is certainly a sheet omission.
    let unknown_surfaces: HashSet<_> = geometry
        .surfaces
        .iter()
        .filter(|surface| {
            matches!(
                surface.geometry.solved(),
                None | Some(SolvedSurfaceGeometry::Unknown { .. })
            )
        })
        .map(|surface| &surface.id)
        .collect();
    let mut sheet_unknown = 0u64;
    let mut other_unknown = 0u64;
    let mut named_unknown = 0u64;
    for face in &geometry.faces {
        if !unknown_surfaces.contains(&face.surface) {
            continue;
        }
        if shells.contains(&face.shell) {
            sheet_unknown = sheet_unknown.saturating_add(1);
            named_unknown = named_unknown.saturating_add(u64::from(named.contains(&face.id)));
        } else {
            other_unknown = other_unknown.saturating_add(1);
        }
    }
    let unknown = unknown.saturating_sub(other_unknown).min(sheet_unknown);
    let read = named
        .iter()
        .filter(|id| {
            faces
                .get(id.as_str())
                .is_some_and(|face| !unknown_surfaces.contains(&face.surface))
        })
        .count() as u64;
    LeftOut {
        count: (named.len() as u64).saturating_add(unknown.saturating_sub(named_unknown)),
        faces: named,
        read,
    }
}
