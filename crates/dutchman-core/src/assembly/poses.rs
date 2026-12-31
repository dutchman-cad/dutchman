//! Select Fusion's decoded displayed and current poses before layouts and joints are built.
//! Native records retain both poses; no source bytes are interpreted here.

use super::*;
use cadmpeg_ir::design::feature::FeatureOperation;

fn stored_frame_fallback(id: &str) -> bool {
    // Every further copy of what holds the occurrence has an id made up from its own.
    let id = products::source_occurrence_id(id);
    id.starts_with("f3d:") && id.ends_with("/stored-frame-occurrence")
}

/// The count that starts a reader finding, and the links to the design it is about: the
/// findings of a linked design start with `xref <label>: `, once for each link. A label can
/// hold any text, so the count is looked for from the end.
fn design_count(detail: &str) -> Option<(&str, u64)> {
    let count = |text: &str| text.split_whitespace().next()?.parse::<u64>().ok();
    if !detail.starts_with("xref ") {
        return Some(("", count(detail)?));
    }
    detail
        .rmatch_indices(": ")
        .find_map(|(at, mark)| Some((detail.get(..at)?, count(detail.get(at + mark.len()..)?)?)))
}

/// A flattened design has no occurrence tree on which to record placement proof.
/// The reader's aggregate findings overlap (an unread envelope can also have an
/// unresolved path), so retain the largest count rather than adding them together.
/// Each linked design has findings of its own, so those counts are added.
pub(crate) fn flattened_completeness(model: &Model, report: &Report) -> Option<Completeness> {
    let mut unread: BTreeMap<&str, u64> = BTreeMap::new();
    for (design, count) in report
        .losses()
        .iter()
        .filter(|loss| {
            matches!(
                loss.code.as_deref(),
                Some(
                    "f3d/assembly.local-occurrence-path-pose-unresolved"
                        | "f3d/assembly.local-occurrence-envelope-native"
                        | "f3d/assembly.local-component-path-native"
                        | "f3d/assembly.stored-frame-occurrence"
                )
            )
        })
        .filter_map(|loss| design_count(&loss.detail))
    {
        let largest = unread.entry(design).or_default();
        *largest = count.max(*largest);
    }
    let unread = unread
        .into_values()
        .fold(0u64, u64::saturating_add)
        .min(MAX_PLACEMENTS as u64);
    let fallback = model
        .ir
        .model
        .occurrences
        .iter()
        .filter(|row| stored_frame_fallback(row.id.as_str()))
        .count() as u64;
    let count = unread.max(fallback);
    // The parts of an insertion the reader omits aren't in the stored geometry either.
    let mut omitted: BTreeMap<String, u64> = BTreeMap::new();
    for (_, subject) in omitted_parts(report) {
        let times = omitted.entry(omitted_reason(&subject)).or_default();
        *times = times.saturating_add(1);
    }
    let mut left_out: Vec<LeftOutGroup> = omitted
        .into_iter()
        .map(|(reason, count)| LeftOutGroup {
            file: None,
            part_without_file: None,
            reason,
            stage: Stage::Map,
            count,
        })
        .collect();
    left_out.sort_by_key(|group| std::cmp::Reverse(group.count));
    if count == 0 && left_out.is_empty() {
        return None;
    }
    Some(Completeness {
        // Geometry remains in its stored frame. A successful replay of that same
        // flattened source cannot prove any of these occurrence positions.
        unplaced: (count > 0)
            .then(|| {
                (
                    "Local components with unreadable positions".to_owned(),
                    count,
                )
            })
            .into_iter()
            .collect(),
        left_out,
        ..Completeness::default()
    })
}

/// Archive composition resolves the link to a member definition and carries its pose
/// on the occurrence. The original xref record need not repeat that placement.
fn resolved_archive_placement(row: &Value) -> bool {
    scope(row) == Some("local")
        && row
            .pointer("/prototype/definition")
            .and_then(Value::as_str)
            .is_some_and(|id| {
                products::is_member_identity(id)
                    || id.starts_with("f3d:xref:product-definition#")
                    || id.starts_with("f3d:archive:product-definition#")
                    || serde_json::from_str::<Value>(id).ok().is_some_and(|key| {
                        key.get(0).and_then(Value::as_str).is_some_and(|id| {
                            products::is_member_identity(id)
                                || id.starts_with("f3d:xref:product-definition#")
                        })
                    })
            })
        && transform(row)
            .ok()
            .is_some_and(|pose| crate::placement::rigid(&pose).is_ok())
}

/// Retain occurrence-level proof independently of the transform used by the writer.
/// These are decoded native records and decode losses, never source bytes.
pub(super) fn unproven(document: &Value, settled: &Settled, report: &Report) -> BTreeSet<String> {
    let references: BTreeMap<&str, &Value> = document
        .pointer("/native/f3d/xref_references")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| Some((r.get("id")?.as_str()?, r)))
        .collect();
    let failed_paths: BTreeSet<&str> = report
        .losses()
        .iter()
        .filter_map(|loss| match loss.code.as_deref()? {
            "f3d/xref.placement-undecoded" => loss
                .detail
                .split_once("external occurrence ")?
                .1
                .split_once(" has typed placement carrier")
                .map(|(path, _)| path),
            "f3d/xref.placement-identity-assumed" => loss
                .detail
                .split_once(": member ")?
                .1
                .split_once(" occurrence placement did not decode")
                .map(|(path, _)| path),
            _ => None,
        })
        .collect();
    // A record that names a local component can state a later position than its placement.
    // When the reader can't decode that record, nothing tells which of the two holds.
    let unread_places: BTreeSet<&str> = document
        .pointer("/native/f3d/design_component_occurrences")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|record| {
            record
                .get("unread_pose_records")
                .and_then(Value::as_array)
                .is_some_and(|records| !records.is_empty())
        })
        .filter_map(|record| record.get("id")?.as_str())
        .collect();
    document
        .pointer("/model/occurrences")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let id = row.get("id")?.as_str()?;
            // The reader mints this occurrence when a body-owning local definition
            // has no decoded occurrence. Its neutral identity is a fallback, unlike
            // an admitted local carrier whose identity flag is a decoded placement.
            if stored_frame_fallback(id) {
                return Some(id.to_owned());
            }
            let native = row.get("native_ref")?.as_str()?;
            // The saved scene shows where the part sits, whatever the unread record states.
            let displayed = settled.held.contains(id) && !settled.pinned.contains(id);
            if unread_places.contains(native) && !displayed {
                return Some(id.to_owned());
            }
            let reference = references.get(native)?;
            let missing = current_pose(reference).is_none()
                && ["transform", "placement_source"]
                    .iter()
                    .all(|key| reference.get(*key).is_none_or(Value::is_null));
            let failed = reference
                .get("relative_path")
                .and_then(Value::as_str)
                .is_some_and(|path| failed_paths.contains(path));
            if (missing && !resolved_archive_placement(row)) || failed {
                row.get("id").and_then(Value::as_str).map(str::to_owned)
            } else {
                None
            }
        })
        .collect()
}

/// The later pose a Fusion record states for its occurrence. cadmpeg keeps a pose whose
/// component path a later move left without an instance, marks it `superseded` and places
/// the occurrence without it, so it says nothing about where the part sits now.
pub(super) fn current_pose(record: &Value) -> Option<&Value> {
    record.get("current_pose").filter(|pose| {
        !pose.is_null() && pose.get("superseded").and_then(Value::as_bool) != Some(true)
    })
}

/// Whether the design that inserts this occurrence's design moved it after `pose` was stated.
///
/// The reader starts from the occurrence's own current pose. Then it applies the poses that the
/// inserting design states for parts inside the insertion (`contained_poses`). Such a pose names
/// the record of the part it moves and the owners of the insertion, innermost first; it takes
/// everything below that part along. So a placement that differs from the occurrence's own pose
/// is the inserting design's word only where such a pose names the occurrence or one of its
/// holders inside the insertion. Designs further out move the insertion as a whole.
fn moved_from_outside(
    id: &str,
    member: Option<&str>,
    pose: &Placement3x4,
    by_id: &BTreeMap<&str, &Value>,
    records: &BTreeMap<&str, &Value>,
) -> Result<bool, String> {
    let native = |row: &Value| records.get(row.get("native_ref")?.as_str()?).copied();
    let up = |row: &Value| {
        let holder = row.pointer("/parent/occurrence")?.as_str()?;
        by_id.get(holder).copied()
    };
    let Some(insertion) = member.and_then(|member| by_id.get(member)).copied() else {
        return Ok(false);
    };
    let mut within = IDENTITY;
    let mut inside = BTreeSet::<u64>::new();
    let mut at = by_id.get(id).copied();
    for _ in 0..MAX_DEPTH {
        let Some(row) = at.filter(|row| row.get("id") != insertion.get("id")) else {
            break;
        };
        within = compose(&transform(row)?, &within);
        // A design inserted in here keeps its number with its placement.
        inside.extend(native(row).and_then(|record| {
            record
                .get("record_index")
                .or_else(|| record.pointer("/placement_source/carrier_record_index"))?
                .as_u64()
        }));
        at = up(row);
    }
    let mut owners = Vec::<u64>::new();
    let mut at = up(insertion);
    while let Some((row, index)) = at.filter(|_| owners.len() < MAX_DEPTH).and_then(|row| {
        // The inserting design ends at the next insertion, whose record has no such index.
        Some((row, native(row)?.get("record_index")?.as_u64()?))
    }) {
        owners.push(index);
        at = up(row);
    }
    let named = native(insertion)
        .and_then(|reference| reference.get("contained_poses")?.as_array())
        .into_iter()
        .flatten()
        .any(|stated| {
            let path = stated
                .get("owner_record_indices")
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice);
            stated
                .get("contained_record_index")
                .and_then(Value::as_u64)
                .is_some_and(|record| inside.contains(&record))
                && path.len() <= owners.len()
                && path
                    .iter()
                    .zip(&owners)
                    .all(|(named, own)| named.as_u64() == Some(*own))
        });
    Ok(named && !close(&within, pose))
}

/// Whether the design that inserts this occurrence's design placed it, after `pose` was stated,
/// by the poses it states for the parts inside.
///
/// The insertion's own record can be older than those poses. The reader then moves the insertion
/// until its parts stand where they are stated, so a part that does stand there confirms the
/// place of the insertion, and `pose` would take the part away from it.
fn stands_by_its_parts(
    id: &str,
    member: Option<&str>,
    pose: &Placement3x4,
    by_id: &BTreeMap<&str, &Value>,
    records: &BTreeMap<&str, &Value>,
    children: &BTreeMap<&str, Vec<&str>>,
) -> Result<bool, String> {
    let native = |id: &str| {
        let row = by_id.get(id)?;
        records.get(row.get("native_ref")?.as_str()?).copied()
    };
    let up = |id: &str| by_id.get(id)?.pointer("/parent/occurrence")?.as_str();
    let place = |id: &str| by_id.get(id).map_or(Ok(IDENTITY), |row| transform(row));
    let Some(stated) = native(id)
        .and_then(|reference| reference.get("contained_poses")?.as_array())
        .filter(|stated| !stated.is_empty())
    else {
        return Ok(false);
    };
    let mut within = place(id)?;
    let mut owners = Vec::<Option<u64>>::new();
    let mut at = up(id);
    while let Some(holder) = at.filter(|at| Some(*at) != member && owners.len() < MAX_DEPTH) {
        within = compose(&place(holder)?, &within);
        owners.push(native(holder).and_then(|record| record.get("record_index")?.as_u64()));
        at = up(holder);
    }
    if close(&within, pose) {
        return Ok(false);
    }
    // Record numbers belong to one design: they reach down to the next insertions.
    let mut parts = BTreeMap::<u64, Vec<Placement3x4>>::new();
    let mut open = vec![(id, within, 0)];
    while let Some((holder, world, depth)) = open.pop() {
        for part in children.get(holder).into_iter().flatten().copied() {
            let world = compose(&world, &place(part)?);
            let record = native(part);
            let local = record.and_then(|record| record.get("record_index")?.as_u64());
            let inserted = record.and_then(|record| {
                record
                    .pointer("/placement_source/carrier_record_index")?
                    .as_u64()
            });
            if let Some(number) = local.or(inserted) {
                parts.entry(number).or_default().push(world);
            }
            if local.is_some() && depth < MAX_DEPTH {
                open.push((part, world, depth + 1));
            }
        }
    }
    Ok(stated.iter().any(|stated| {
        let named = stated
            .get("owner_record_indices")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        named.len() == owners.len()
            && named
                .iter()
                .zip(&owners)
                .all(|(named, own)| own.is_some() && named.as_u64() == *own)
            && stated
                .get("contained_record_index")
                .and_then(Value::as_u64)
                .and_then(|record| parts.get(&record))
                .is_some_and(|found| match found.as_slice() {
                    [part] => native_transform(stated.get("transform"))
                        .is_ok_and(|stated| same_place(part, &stated)),
                    _ => false,
                })
    }))
}

/// The occurrences whose place [`select`] settled.
#[derive(Debug, Default)]
pub(super) struct Settled {
    /// Those at a displayed pose, and the pinned ones.
    pub(super) held: BTreeSet<String>,
    /// Holders whose displayed parts contradict each other: they stay where they were first
    /// placed, so their place is no better known than any other.
    pub(super) pinned: BTreeSet<String>,
}

/// The one source-precedence seam: displayed, current, then first placement.
/// Smart admits the current branch only after joint, bounds, and instance checks.
pub(super) fn select(
    model: &Model,
    document: &mut Value,
    mode: crate::PartPositions,
    report: &mut Report,
) -> Result<Settled, String> {
    use crate::{PartPositionCounts, PartPositions};
    let references: BTreeMap<&str, &Value> = document
        .pointer("/native/f3d/xref_references")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| Some((r.get("id")?.as_str()?, r)))
        .collect();
    let records: BTreeMap<&str, &Value> = ["design_component_occurrences", "xref_references"]
        .into_iter()
        .flat_map(|name| {
            document
                .pointer(&format!("/native/f3d/{name}"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        })
        .filter_map(|r| Some((r.get("id")?.as_str()?, r)))
        .collect();
    let rows = document
        .pointer("/model/occurrences")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    if rows.len() > MAX_PLACEMENTS {
        return Err(format!("it places over {MAX_PLACEMENTS} components"));
    }
    let by_id: BTreeMap<&str, &Value> = rows
        .iter()
        .filter_map(|r| Some((r.get("id")?.as_str()?, r)))
        .collect();
    // CADIR retains the decoded placements used by the previous default. Native
    // current poses remain an independent source, so first-placed restores that
    // behavior exactly, including existing path and component-operation placement.
    let stored = Selected::new();
    let mut current = Selected::new();
    let mut display = BTreeSet::<String>::new();
    let mut uses = BTreeMap::<(Option<String>, &str), Vec<&str>>::new();
    let mut counts = PartPositionCounts::default();
    let (mut displayed, unsaid) = if mode == PartPositions::FirstPlaced {
        (BTreeMap::new(), Vec::new())
    } else {
        displayed_poses(document)?
    };
    displayed.retain(|id, _| by_id.contains_key(id));
    let mut children = BTreeMap::<&str, Vec<&str>>::new();
    for (id, row) in &by_id {
        if let Some(parent) = row.pointer("/parent/occurrence").and_then(Value::as_str) {
            children.entry(parent).or_default().push(id);
        }
    }
    let pasted = last_pastes(model);
    let mut unsure = Vec::<&str>::new();
    let mut contradicted = Vec::<(&str, Pose)>::new();
    // Occurrences that an outer design moved: their placement is newer than their own pose.
    let mut outer = BTreeSet::<String>::new();
    let mut derived = BTreeSet::<&str>::new();
    // Holders whose displayed children disagree keep their first placement.
    let mut conflicted = BTreeSet::<&str>::new();
    if !displayed.is_empty() {
        let (found, conflicts) = derive_holders(&by_id, &mut displayed)?;
        derived = found;
        counts.holder_conflicts = conflicts.len() as u64;
        counts.derived_holders = derived.len() as u64;
        conflicted = conflicts.clone();
        if !conflicts.is_empty() {
            report.push(Severity::Info, "part positions", format!(
                "{} holders keep their first placement because displayed children do not agree within 0.001 mm and 1e-6 rotation entries",
                conflicts.len()
            ));
        }
    }
    for (id, row) in &by_id {
        // A paste inside an inserted design is one step for every copy of that design.
        let paste = pasted.get(products::source_occurrence_id(id).as_ref());
        let native = row.get("native_ref").and_then(Value::as_str);
        let record = native.and_then(|native| records.get(native)).copied();
        let mut member = None;
        let mut up = row.pointer("/parent/occurrence").and_then(Value::as_str);
        for _ in 0..MAX_DEPTH {
            let Some(outer) = up.and_then(|id| by_id.get(id)) else {
                break;
            };
            if outer
                .get("native_ref")
                .and_then(Value::as_str)
                .is_some_and(|native| references.contains_key(native))
            {
                member = up.map(str::to_owned);
                break;
            }
            up = outer.pointer("/parent/occurrence").and_then(Value::as_str);
        }
        if let Some(native) = native.filter(|_| record.is_some_and(|r| current_pose(r).is_some())) {
            uses.entry((member.clone(), native)).or_default().push(id);
        }
        if mode == PartPositions::FirstPlaced {
            continue;
        }
        if let Some(pose) = displayed.get(id) {
            // Scene rows are already millimeters in the root design's world frame,
            // including bound occurrences inside inserted member documents.
            current.insert(*id, Pose::Document(None, *pose));
            display.insert((*id).to_owned());
            continue;
        }
        let pose = record
            .and_then(current_pose)
            .filter(|pose| match age(pose, native, paste) {
                Age::BeforePaste => false,
                Age::Unstated => {
                    unsure.push(id);
                    true
                }
                Age::Contradicted(last) => {
                    contradicted.push((id, Pose::Document(member.clone(), last)));
                    false
                }
                Age::Current => true,
            });
        let Some(pose) = pose else {
            counts.no_current_pose += 1;
            continue;
        };
        if !pose.is_object() {
            counts.unsupported += 1;
            continue;
        }
        match native_transform(pose.get("transform")) {
            Ok(pose)
                if moved_from_outside(id, member.as_deref(), &pose, &by_id, &records)?
                    || stands_by_its_parts(
                        id,
                        member.as_deref(),
                        &pose,
                        &by_id,
                        &records,
                        &children,
                    )? =>
            {
                outer.insert((*id).to_owned());
            }
            Ok(pose) => {
                current.insert(*id, Pose::Document(member, pose));
            }
            Err(_) => counts.unsupported += 1,
        }
    }
    for ids in uses.values().filter(|ids| ids.len() != 1) {
        for id in ids {
            if !display.contains(*id) {
                current.remove(id);
                counts.ambiguous += 1;
            }
        }
    }
    if mode == PartPositions::FirstPlaced || current.is_empty() {
        counts.first_placed = by_id.len() as u64;
        report.record_part_positions(mode, counts);
        note_assumptions(document, mode, &outer, &BTreeSet::new(), report);
        unsure.clear();
        if !contradicted.is_empty() {
            let mut worlds = BTreeMap::new();
            unsure.extend(unconfirmed(contradicted, &by_id, &stored, &mut worlds)?);
        }
        note_unsure_pastes(document, &by_id, &unsure, report);
        note_unsaid_displays(document, &by_id, &unsaid, &stored, report)?;
        return Ok(Settled::default());
    }
    let mut baseline = BTreeMap::new();
    for id in by_id.keys() {
        let _ = world(id, &by_id, &stored, &mut baseline, 0)?;
    }
    let candidates: BTreeSet<String> = current
        .keys()
        .filter(|id| !display.contains(**id))
        .map(|id| (*id).to_owned())
        .collect();
    // A conflicted holder stays where it was first placed even inside a holder that moves;
    // the subtree it holds then keeps that placement too, except parts with a displayed pose.
    let mut pinned = BTreeSet::<String>::new();
    if !display.is_empty() {
        for holder in &conflicted {
            if !display.contains(*holder) {
                if let Some(world) = baseline.get(*holder) {
                    current.insert(*holder, Pose::Document(None, *world));
                    pinned.insert((*holder).to_owned());
                }
            }
        }
    }
    let accepted = if mode == PartPositions::Smart && !candidates.is_empty() {
        let proposals = current
            .iter()
            .map(|(id, Pose::Document(member, pose))| ((*id).to_owned(), (member.clone(), *pose)))
            .collect();
        super::position_smart::admit(
            model,
            document,
            &baseline,
            &proposals,
            &candidates,
            &display,
            &pinned,
            &references,
            &mut counts,
        )?
    } else {
        candidates
    };
    counts.displayed = display.len() as u64;
    counts.derived_holders = derived.iter().filter(|id| display.contains(**id)).count() as u64;
    counts.current = accepted.len() as u64;
    counts.first_placed = (by_id.len() as u64)
        .saturating_sub(counts.displayed)
        .saturating_sub(counts.current);
    unsure.retain(|id| accepted.contains(*id));
    let mut selected = stored;
    for (id, pose) in current {
        if accepted.contains(id) || display.contains(id) || pinned.contains(id) {
            selected.insert(id, pose);
        }
    }
    let mut worlds = BTreeMap::new();
    for id in by_id.keys() {
        let _ = world(id, &by_id, &selected, &mut worlds, 0)?;
    }
    unsure.extend(unconfirmed(contradicted, &by_id, &selected, &mut worlds)?);
    note_unsure_pastes(document, &by_id, &unsure, report);
    note_unsaid_displays(document, &by_id, &unsaid, &selected, report)?;
    // A local placement that matches the stored one keeps it exactly, so a shared
    // component whose instances keep the same relative placement stays shared.
    let mut settled = BTreeMap::new();
    let mut updates = BTreeMap::new();
    for id in by_id.keys() {
        settle(id, &by_id, &worlds, &mut settled, &mut updates, 0)?;
    }
    if let Some(rows) = document
        .pointer_mut("/model/occurrences")
        .and_then(Value::as_array_mut)
    {
        for row in rows {
            if let Some(position) = row
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| updates.get(id))
            {
                row["transform"] = serde_json::to_value(position).map_err(|e| e.to_string())?;
            }
        }
    }
    report.record_part_positions(mode, counts);
    outer.extend(accepted);
    note_assumptions(document, mode, &outer, &display, report);
    // Pinned holders are placed where they were first placed, so joints check them too.
    display.extend(pinned.iter().cloned());
    Ok(Settled {
        held: display,
        pinned,
    })
}

/// The step that last cut and pasted an occurrence: the archive member it is stored in, and its
/// record index there.
struct Paste {
    member: Option<String>,
    record: u64,
}

/// The archive member an id belongs to: `f3d:<member>@...`; the main design's ids have none.
fn id_member(id: &str) -> Option<&str> {
    let rest = id.strip_prefix("f3d:")?;
    let (file, tail) = rest.split_at(rest.find(['@', ':', '/'])?);
    tail.starts_with('@').then_some(file)
}

/// The last cut and paste of each occurrence. The step states where the part went, and that is
/// the placement stored on the occurrence.
fn last_pastes(model: &Model) -> BTreeMap<String, Paste> {
    let mut pastes = BTreeMap::<String, Paste>::new();
    let inactive = crate::design_history::inactive(&model.ir.design);
    for feature in &model.ir.design.features {
        let FeatureOperation::Place(place) = &feature.definition.operation else {
            continue;
        };
        let off = inactive.contains(feature.id.as_str());
        let Ok(place) = serde_json::to_value(place) else {
            continue;
        };
        let kind = place
            .pointer("/source_settings/f3d:item_kind/value/value")
            .and_then(Value::as_str);
        let id = feature.id.as_str();
        let record = id.rsplit(':').next().and_then(|tail| tail.parse().ok());
        let (false, Some("CutPaste"), Some(occurrence), Some(record)) = (
            off,
            kind,
            place.get("occurrence").and_then(Value::as_str),
            record,
        ) else {
            continue;
        };
        let paste = Paste {
            member: id_member(id).map(str::to_owned),
            record,
        };
        let last = pastes
            .get(occurrence)
            .is_none_or(|known| known.member != paste.member || known.record < paste.record);
        if last {
            pastes.insert(occurrence.to_owned(), paste);
        }
    }
    pastes
}

/// How a decoded current pose stands to the last cut and paste of its occurrence.
#[derive(Debug, PartialEq)]
enum Age {
    /// The part was not cut and pasted after the pose was made, or it was moved again later and
    /// the entry of that move states the same pose.
    Current,
    /// The part was moved again after the paste, and the entry of that move states this other
    /// pose, so the pose is where the paste took the part from.
    Contradicted(Placement3x4),
    /// The paste is the last operation on the part, so the pose is where it was taken from.
    BeforePaste,
    /// The pose was made before the paste, and the file doesn't state the last operation.
    Unstated,
}

/// The record of a pose keeps its index when the pose changes, so an old index alone does not
/// make the pose old: the last operation on the occurrence decides. Record indices grow in the
/// order the records were made.
fn age(pose: &Value, native: Option<&str>, paste: Option<&Paste>) -> Age {
    let (Some(paste), Some(native)) = (paste, native) else {
        return Age::Current;
    };
    let index = |key: &str| pose.get(key).and_then(Value::as_u64);
    if id_member(native) != paste.member.as_deref()
        || index("carrier_record_index").is_none_or(|carrier| carrier > paste.record)
    {
        return Age::Current;
    }
    match index("last_operation_record_index") {
        Some(last) if last > paste.record => {
            let stated = |key: &str| native_transform(pose.get(key));
            let last = pose
                .get("last_operation_transform")
                .map(|_| stated("last_operation_transform"));
            match (last, stated("transform")) {
                (Some(Ok(last)), Ok(pose)) if close(&last, &pose) => Age::Current,
                (Some(Ok(last)), _) => Age::Contradicted(last),
                _ => Age::Unstated,
            }
        }
        Some(_) => Age::BeforePaste,
        None => Age::Unstated,
    }
}

/// The parts whose last move states a pose, in the frame of their document, that is not where
/// `selected` puts them.
fn unconfirmed<'a>(
    contradicted: Vec<(&'a str, Pose)>,
    rows: &BTreeMap<&str, &Value>,
    selected: &Selected<'_>,
    worlds: &mut BTreeMap<String, Placement3x4>,
) -> Result<Vec<&'a str>, String> {
    let mut parts = Vec::new();
    for (id, Pose::Document(member, last)) in contradicted {
        let insertion = match member {
            Some(member) => world(&member, rows, selected, worlds, 0)?,
            None => IDENTITY,
        };
        if !close(
            &compose(&insertion, &last),
            &world(id, rows, selected, worlds, 0)?,
        ) {
            parts.push(id);
        }
    }
    Ok(parts)
}

/// Placements agree when rotation entries are within 1e-6 and origins within 0.001 mm.
pub(super) fn close(a: &Placement3x4, b: &Placement3x4) -> bool {
    let mut origin = 0.0;
    for (x, y) in a.iter().zip(b) {
        for (column, (p, q)) in x.iter().zip(y).enumerate() {
            if column == 3 {
                origin += (p - q).powi(2);
            } else if (p - q).abs() > 1e-6 {
                return false;
            }
        }
    }
    origin.sqrt() <= 1e-3
}

/// The local placement written for `id`, given the already settled world of its parent.
fn settle(
    id: &str,
    rows: &BTreeMap<&str, &Value>,
    placed: &BTreeMap<String, Placement3x4>,
    settled: &mut BTreeMap<String, Placement3x4>,
    updates: &mut BTreeMap<String, Placement3x4>,
    depth: usize,
) -> Result<Placement3x4, String> {
    if depth > MAX_DEPTH {
        return Err("current poses nest too deeply or name a component inside itself".to_owned());
    }
    if let Some(world) = settled.get(id) {
        return Ok(*world);
    }
    let row = rows.get(id).ok_or("a posed component names no parent")?;
    let outer = match row.pointer("/parent/occurrence").and_then(Value::as_str) {
        Some(parent) => settle(parent, rows, placed, settled, updates, depth + 1)?,
        None => IDENTITY,
    };
    let want = placed.get(id).ok_or("a placement is missing")?;
    let stored = transform(row)?;
    let local = compose(&inverse(&outer), want);
    let local = if close(&compose(&outer, &stored), want) {
        stored
    } else {
        local
    };
    let world = compose(&outer, &local);
    updates.insert(id.to_owned(), local);
    settled.insert(id.to_owned(), world);
    Ok(world)
}

/// A copy of an occurrence: its id, and the records that lead to it when all of them are known.
type CopyAt<'a> = (&'a str, Option<Vec<u64>>);

/// The placed rows of each source occurrence that is placed more than once, each with the
/// records its place in the design is made of, outermost first. A design that is inserted twice
/// holds one occurrence for both copies, so only this chain tells them apart. A row with an
/// occurrence around it that has no known record has no chain.
fn copies(document: &Value) -> BTreeMap<String, Vec<CopyAt<'_>>> {
    let arena = |name: &str| {
        document
            .pointer(name)
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice)
    };
    let by_id: BTreeMap<&str, &Value> = arena("/model/occurrences")
        .iter()
        .filter_map(|row| Some((row.get("id")?.as_str()?, row)))
        .collect();
    let mut placed = BTreeMap::<String, Vec<&str>>::new();
    for id in by_id.keys() {
        placed
            .entry(products::source_occurrence_id(id).into_owned())
            .or_default()
            .push(*id);
    }
    placed.retain(|_, ids| ids.len() > 1);
    if placed.is_empty() {
        return BTreeMap::new();
    }
    let mut records = BTreeMap::<&str, u64>::new();
    records.extend(
        arena("/native/f3d/design_component_occurrences")
            .iter()
            .filter_map(|row| Some((row.get("id")?.as_str()?, row.get("record_index")?.as_u64()?))),
    );
    records.extend(
        arena("/native/f3d/xref_references")
            .iter()
            .filter_map(|row| {
                let record = row.pointer("/placement_source/carrier_record_index")?;
                Some((row.get("id")?.as_str()?, record.as_u64()?))
            }),
    );
    let chain = |id: &str| {
        let mut found = Vec::new();
        let mut at = Some(id);
        for _ in 0..=MAX_DEPTH {
            let Some(id) = at else {
                found.reverse();
                return Some(found);
            };
            let row = by_id.get(id)?;
            if let Some(native) = row.get("native_ref").and_then(Value::as_str) {
                found.push(*records.get(native)?);
            }
            at = row.pointer("/parent/occurrence").and_then(Value::as_str);
        }
        None
    };
    placed
        .into_iter()
        .map(|(source, ids)| (source, ids.into_iter().map(|id| (id, chain(id))).collect()))
        .collect()
}

/// The placed row a displayed pose is of. `path` names a component and an occurrence record for
/// each level; the occurrence records are the chain of exactly one copy, or the pose is of none.
fn displayed_copy<'a>(copies: &[CopyAt<'a>], path: Option<&Value>) -> Option<&'a str> {
    let path: Vec<u64> = path?
        .as_array()?
        .iter()
        .map(Value::as_u64)
        .collect::<Option<_>>()?;
    if !path.len().is_multiple_of(2) {
        return None;
    }
    let mut found = copies.iter().filter(|(_, chain)| {
        chain
            .as_ref()
            .is_some_and(|chain| path.iter().skip(1).step_by(2).eq(chain))
    });
    let (id, _) = found.next()?;
    found.next().is_none().then_some(*id)
}

/// A displayed pose whose path names none of the copies it can be of: those copies, and the pose.
type Unsaid<'a> = (Vec<&'a str>, Placement3x4);

/// The displayed pose of each placed row, and those that don't say which copy they are of. Only
/// explicit decoder bindings establish a displayed pose. Older pins omit this arena.
fn displayed_poses(
    document: &Value,
) -> Result<(BTreeMap<&str, Placement3x4>, Vec<Unsaid<'_>>), String> {
    let rows = document
        .pointer("/native/f3d/display_poses")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    if rows.len() > MAX_PLACEMENTS {
        return Err(format!("it has over {MAX_PLACEMENTS} displayed poses"));
    }
    let mut unsaid = Vec::new();
    let copies = if rows.is_empty() {
        BTreeMap::new()
    } else {
        copies(document)
    };
    let mut selected = BTreeMap::<&str, Option<Placement3x4>>::new();
    for row in rows {
        if row.pointer("/binding/state").and_then(Value::as_str) != Some("bound") {
            continue;
        }
        let Some(id) = row.pointer("/binding/occurrence").and_then(Value::as_str) else {
            continue;
        };
        // The binding names the occurrence in the inserted design, which all copies share.
        let several = copies.get(id);
        let id = match several {
            Some(copies) => displayed_copy(copies, row.get("path")),
            None => Some(id),
        };
        let Some(matrix) = row.get("transform") else {
            continue;
        };
        let Ok([a, b, c, last]) = serde_json::from_value::<[[f64; 4]; 4]>(matrix.clone()) else {
            continue;
        };
        let pose = [a, b, c];
        if last != [0.0, 0.0, 0.0, 1.0] {
            continue;
        }
        // Scene matrices originate as float32. Remove admitted axis-length drift
        // before rigid inversion and joint closure checks, retaining the displayed pose.
        let Ok((pose, false)) = crate::placement::rigid(&pose) else {
            continue;
        };
        let Some(id) = id else {
            let copies = several.into_iter().flatten().map(|(id, _)| *id);
            unsaid.push((copies.collect(), pose));
            continue;
        };
        // Conflicting rows must not make record order choose a pose. Identical
        // duplicates still identify one pose; conflicts fall through to current.
        selected
            .entry(id)
            .and_modify(|old| {
                if *old != Some(pose) {
                    *old = None;
                }
            })
            .or_insert(Some(pose));
    }
    let displayed = selected
        .into_iter()
        .filter_map(|(id, pose)| Some((id, pose?)))
        .collect();
    Ok((displayed, unsaid))
}

/// Infer missing parent worlds only from agreeing displayed children, bottom-up.
/// An explicit binding always wins; conflicting children never select a parent.
fn derive_holders<'a>(
    rows: &BTreeMap<&'a str, &'a Value>,
    displayed: &mut BTreeMap<&'a str, Placement3x4>,
) -> Result<(BTreeSet<&'a str>, BTreeSet<&'a str>), String> {
    let mut children = BTreeMap::<&str, Vec<&str>>::new();
    for (id, row) in rows {
        if let Some(parent) = row.pointer("/parent/occurrence").and_then(Value::as_str) {
            children.entry(parent).or_default().push(id);
        }
    }
    let mut derived = BTreeSet::new();
    let mut conflicts = BTreeSet::new();
    let mut visited = BTreeSet::new();
    let mut open = BTreeSet::new();
    #[allow(clippy::too_many_arguments)]
    fn visit<'a>(
        id: &'a str,
        rows: &BTreeMap<&'a str, &'a Value>,
        children: &BTreeMap<&'a str, Vec<&'a str>>,
        displayed: &mut BTreeMap<&'a str, Placement3x4>,
        derived: &mut BTreeSet<&'a str>,
        conflicts: &mut BTreeSet<&'a str>,
        visited: &mut BTreeSet<&'a str>,
        open: &mut BTreeSet<&'a str>,
        depth: usize,
    ) -> Result<(), String> {
        if visited.contains(id) {
            return Ok(());
        }
        if depth > MAX_DEPTH || !open.insert(id) {
            return Err("displayed-pose parents form a cycle or nest too deeply".to_owned());
        }
        let mut first = None;
        let mut shown = Vec::new();
        let mut low = [[f64::INFINITY; 4]; 3];
        let mut high = [[f64::NEG_INFINITY; 4]; 3];
        for child in children.get(id).into_iter().flatten() {
            visit(
                child,
                rows,
                children,
                displayed,
                derived,
                conflicts,
                visited,
                open,
                depth + 1,
            )?;
            if let Some(pose) = displayed.get(child) {
                let local = transform(
                    rows.get(child)
                        .ok_or("a displayed child has no placement")?,
                )?;
                let (local, reflected) = crate::placement::rigid(&local).map_err(str::to_owned)?;
                let local = if reflected {
                    compose(&local, &crate::placement::MIRROR_X)
                } else {
                    local
                };
                let candidate = compose(pose, &inverse(&local));
                shown.push((*pose, local));
                first.get_or_insert(candidate);
                for ((low, high), row) in low.iter_mut().zip(&mut high).zip(candidate) {
                    for ((lo, hi), value) in low.iter_mut().zip(high).zip(row) {
                        *lo = lo.min(value);
                        *hi = hi.max(value);
                    }
                }
            }
        }
        if !displayed.contains_key(id) {
            if let Some(first) = first {
                let mut translation_span = 0.0;
                let mut agrees = true;
                for (low, high) in low.into_iter().zip(high) {
                    for (column, (lo, hi)) in low.into_iter().zip(high).enumerate() {
                        if column == 3 {
                            translation_span += (hi - lo).powi(2);
                        } else {
                            agrees &= hi - lo <= 1e-6;
                        }
                    }
                }
                // The derived world must reproduce every displayed child.
                agrees &= shown
                    .iter()
                    .all(|(pose, local)| close(&compose(&first, local), pose));
                if agrees && translation_span.sqrt() <= 1e-3 {
                    displayed.insert(id, first);
                    derived.insert(id);
                } else {
                    conflicts.insert(id);
                }
            }
        }
        open.remove(id);
        visited.insert(id);
        Ok(())
    }
    for id in rows.keys() {
        visit(
            id,
            rows,
            &children,
            displayed,
            &mut derived,
            &mut conflicts,
            &mut visited,
            &mut open,
            0,
        )?;
    }
    Ok((derived, conflicts))
}

enum Pose {
    Document(Option<String>, Placement3x4),
}

type Selected<'a> = BTreeMap<&'a str, Pose>;

fn world(
    id: &str,
    rows: &BTreeMap<&str, &Value>,
    selected: &Selected<'_>,
    cache: &mut BTreeMap<String, Placement3x4>,
    depth: usize,
) -> Result<Placement3x4, String> {
    if depth > MAX_DEPTH {
        return Err("current poses nest too deeply or name a component inside itself".to_owned());
    }
    if let Some(placement) = cache.get(id) {
        return Ok(*placement);
    }
    let row = rows.get(id).ok_or("a posed component names no parent")?;
    let placement = if let Some(Pose::Document(member, pose)) = selected.get(id) {
        let insertion = match member {
            Some(member) => world(member, rows, selected, cache, depth + 1)?,
            None => IDENTITY,
        };
        compose(&insertion, pose)
    } else {
        let parent = match row.pointer("/parent/occurrence").and_then(Value::as_str) {
            Some(parent) => world(parent, rows, selected, cache, depth + 1)?,
            None => IDENTITY,
        };
        let local = transform(row)?;
        compose(&parent, &local)
    };
    crate::placement::rigid(&placement).map_err(str::to_owned)?;
    cache.insert(id.to_owned(), placement);
    Ok(placement)
}

/// Native pose rows are centimeters; absent transform is the identity form.
fn native_transform(value: Option<&Value>) -> Result<Placement3x4, String> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(IDENTITY);
    };
    let rows = value.as_array().ok_or("current pose has no matrix rows")?;
    if !matches!(rows.len(), 3 | 4) {
        return Err("current pose needs three or four rows".to_owned());
    }
    let mut pose =
        transform(&serde_json::json!({"transform": rows.iter().take(3).collect::<Vec<_>>()}))?;
    if let Some(last) = rows.get(3) {
        if !last.as_array().is_some_and(|values| {
            values.len() == 4
                && values
                    .iter()
                    .zip([0.0, 0.0, 0.0, 1.0])
                    .all(|(value, expected)| value.as_f64() == Some(expected))
        }) {
            return Err("current pose is not affine".to_owned());
        }
    }
    for row in &mut pose {
        row[3] *= 10.0;
    }
    crate::placement::rigid(&pose).map_err(str::to_owned)?;
    Ok(pose)
}

/// The product definitions of `document` by id.
fn definitions(document: &Value) -> BTreeMap<&str, &Value> {
    document
        .pointer("/model/product_definitions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|row| Some((row.get("id")?.as_str()?, row)))
        .collect()
}

fn label<'v>(
    document: &'v Value,
    definitions: &BTreeMap<&str, &'v Value>,
    row: &'v Value,
) -> &'v str {
    row.get("name")
        .and_then(Value::as_str)
        .or_else(|| inserted_design_name(document, row))
        .or_else(|| {
            row.pointer("/prototype/definition")
                .and_then(Value::as_str)
                .and_then(|id| definitions.get(id))
                .and_then(|definition| name_of(definition))
        })
        .or_else(|| {
            row.pointer("/prototype/document/path")
                .and_then(Value::as_str)
                .map(file_name)
        })
        .unwrap_or("unnamed part")
}

/// The name of the part `row` places after the names of what holds it, outermost first, so copies
/// of one part can be told apart.
fn part_path(
    document: &Value,
    definitions: &BTreeMap<&str, &Value>,
    by_id: &BTreeMap<&str, &Value>,
    row: &Value,
    report: &mut Report,
) -> String {
    let mut path = vec![label(document, definitions, row)];
    let mut at = row.pointer("/parent/occurrence").and_then(Value::as_str);
    for _ in 0..MAX_DEPTH {
        let Some(outer) = at.and_then(|id| by_id.get(id)) else {
            break;
        };
        let name = label(document, definitions, outer);
        if name != "unnamed part" {
            path.insert(0, name);
        }
        at = outer.pointer("/parent/occurrence").and_then(Value::as_str);
    }
    for name in &path {
        report.saw(name);
    }
    path.join(" / ")
}

/// Names the parts of `unsure`, whose place after their last cut and paste is not settled: the
/// file does not say whether they were moved again, or it states another place for the last move.
fn note_unsure_pastes(
    document: &Value,
    by_id: &BTreeMap<&str, &Value>,
    unsure: &[&str],
    report: &mut Report,
) {
    if unsure.is_empty() {
        return;
    }
    let definitions = definitions(document);
    let mut parts: Vec<String> = unsure
        .iter()
        .filter_map(|id| by_id.get(id))
        .map(|row| part_path(document, &definitions, by_id, row, report))
        .collect();
    parts.sort_unstable();
    report.push_coded(
        Severity::Degraded,
        "part positions",
        "f3d/pasted-part-position-unsure",
        format!(
            "these parts were cut and pasted, and the file does not settle where they stood \
             after that, so they can stand in the wrong place: {}",
            parts.join(", ")
        ),
    );
}

/// Names the parts last shown at a place where no copy of them is written, when the file doesn't
/// say which copy stood there.
fn note_unsaid_displays(
    document: &Value,
    by_id: &BTreeMap<&str, &Value>,
    unsaid: &[Unsaid<'_>],
    selected: &Selected<'_>,
    report: &mut Report,
) -> Result<(), String> {
    let mut worlds = BTreeMap::new();
    let mut unsure = BTreeSet::<&str>::new();
    for (copies, shown) in unsaid {
        let mut stands = false;
        for id in copies {
            stands |= same_place(&world(id, by_id, selected, &mut worlds, 0)?, shown);
        }
        if !stands {
            unsure.extend(copies);
        }
    }
    if unsure.is_empty() {
        return Ok(());
    }
    let definitions = definitions(document);
    let mut parts: Vec<String> = unsure
        .iter()
        .filter_map(|id| by_id.get(id))
        .map(|row| part_path(document, &definitions, by_id, row, report))
        .collect();
    parts.sort_unstable();
    report.push_coded(
        Severity::Degraded,
        "part positions",
        "f3d/displayed-position-copy-unsure",
        format!(
            "these parts are in a design that is inserted more than once, and the file does not \
             say which copy it last showed at another place, so one of them can stand in the \
             wrong place: {}",
            parts.join(", ")
        ),
    );
    Ok(())
}

/// Whether two placements are the same for anyone looking at the design: 0.05 mm apart at most,
/// and turned by no more than a part of that size shows.
fn same_place(a: &Placement3x4, b: &Placement3x4) -> bool {
    a.iter().zip(b).all(|(a, b)| {
        a.iter().zip(b).enumerate().all(|(column, (a, b))| {
            let tolerance = if column == 3 { 0.05 } else { 5e-4 };
            (a - b).abs() <= tolerance
        })
    })
}

/// Whether `stated` is the place `target` had before its insertion was moved: the insertion
/// stands at a later place of its own, and the statement is where its first placement would put
/// the part. Such a statement says nothing about where the part sits now.
fn stated_before_a_move(
    target: &str,
    insertion: &str,
    stated: &Placement3x4,
    reference: &Value,
    by_id: &BTreeMap<&str, &Value>,
) -> bool {
    let Some(later) = current_pose(reference) else {
        return false;
    };
    let (Ok(later), Ok(first), Some(Ok(now))) = (
        native_transform(later.get("transform")),
        native_transform(reference.get("transform")),
        by_id.get(insertion).map(|row| transform(row)),
    ) else {
        return false;
    };
    if !same_place(&now, &later) || same_place(&now, &first) {
        return false;
    }
    let mut within = IDENTITY;
    let mut at = target;
    for _ in 0..MAX_DEPTH {
        if at == insertion {
            return same_place(&compose(&first, &within), stated);
        }
        let Some(row) = by_id.get(at) else {
            return false;
        };
        let (Ok(place), Some(holder)) = (
            transform(row),
            row.pointer("/parent/occurrence").and_then(Value::as_str),
        ) else {
            return false;
        };
        within = compose(&place, &within);
        at = holder;
    }
    false
}

/// The parts whose place a design states through several insertions
/// (`nested_contained_poses`), each with whether it is written there. The path of such a
/// statement starts below the insertion that carries it, outermost record first.
///
/// Left out are statements the reader marks as superseded, parts that something cut and pasted
/// holds, parts with statements that differ, and statements from before the insertion moved.
/// The path does not name the components around the insertion, so where there are any, a
/// statement only confirms a place.
fn outer_statements<'a>(
    by_id: &BTreeMap<&'a str, &'a Value>,
    targets: &BTreeMap<(&'a str, u64), Vec<&'a str>>,
    holders: &impl Fn(&str) -> Vec<&'a str>,
    is_inserted: &impl Fn(&str) -> bool,
    reference: impl Fn(&str) -> Option<&'a Value>,
    pasted: impl Fn(&str) -> bool,
    written_at: impl Fn(&str, &str) -> Option<Placement3x4>,
) -> BTreeMap<&'a str, bool> {
    // For each part, how deep the outermost insertion that states its place is, that insertion,
    // and the places.
    let mut stated = BTreeMap::<&str, (usize, &str, Vec<Placement3x4>)>::new();
    for insertion in by_id.keys().copied().filter(|id| is_inserted(id)) {
        let depth = holders(insertion).len();
        for pose in reference(insertion)
            .and_then(|reference| reference.get("nested_contained_poses")?.as_array())
            .into_iter()
            .flatten()
            .filter(|pose| pose.get("superseded").and_then(Value::as_bool) != Some(true))
        {
            let mut design = insertion;
            let target = pose
                .get("path_record_indices")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .try_fold(None, |_, record| {
                    let [found] = targets.get(&(design, record.as_u64()?))?.as_slice() else {
                        return None;
                    };
                    if is_inserted(found) {
                        design = *found;
                    }
                    Some(Some(*found))
                })
                .flatten();
            let (Some(target), Ok(place)) = (target, native_transform(pose.get("transform")))
            else {
                continue;
            };
            let entry = stated
                .entry(target)
                .or_insert_with(|| (depth, insertion, Vec::new()));
            if depth < entry.0 {
                *entry = (depth, insertion, Vec::new());
            }
            if entry.1 == insertion {
                entry.2.push(place);
            }
        }
    }
    let mut found = BTreeMap::new();
    for (target, (_, insertion, places)) in stated {
        let (Some(first), Some(written), Some(reference)) = (
            places.first(),
            written_at(insertion, target),
            reference(insertion),
        ) else {
            continue;
        };
        let owned = holders(insertion)
            .first()
            .is_some_and(|holder| !is_inserted(holder));
        if std::iter::once(target).chain(holders(target)).any(&pasted)
            || !places.iter().all(|place| same_place(place, first))
        {
            continue;
        }
        let stands = same_place(&written, first);
        if stands || !(owned || stated_before_a_move(target, insertion, first, reference, by_id)) {
            found.insert(target, stands);
        }
    }
    found
}

/// Names the parts that do not stand where the file says. `worlds` are the places the parts are
/// written at, so the joints have to be solved before: a joint can move a part to its place or
/// away from it.
///
/// The outermost design that states a part's place has the last word: it was made with the
/// designs inside it.
///
/// A design states the place of parts inside a design it inserts, in its own frame. Such a
/// statement is only taken as the last word when it names every component around the insertion:
/// one that leaves an owner out can be from before that owner moved. When something it goes
/// through was cut and pasted, it also has to be made after the paste. Parts with a displayed
/// pose are left out, and so are those in a holder with one, unless that holder is an insertion
/// that stands at its own current pose.
pub(super) fn note_misplaced(
    model: &Model,
    document: &Value,
    settled: &Settled,
    worlds: &BTreeMap<&str, Placement3x4>,
    report: &mut Report,
) {
    let arena = |name: &str| {
        document
            .pointer(name)
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice)
    };
    let references: BTreeMap<&str, &Value> = arena("/native/f3d/xref_references")
        .iter()
        .filter(|row| {
            ["contained_poses", "nested_contained_poses"]
                .iter()
                .any(|key| {
                    row.get(*key)
                        .and_then(Value::as_array)
                        .is_some_and(|poses| !poses.is_empty())
                })
        })
        .filter_map(|row| Some((row.get("id")?.as_str()?, row)))
        .collect();
    if references.is_empty() {
        return;
    }
    let pastes = last_pastes(model);
    let paste = |id: &str| pastes.get(products::source_occurrence_id(id).as_ref());
    let inserted: BTreeSet<&str> = arena("/native/f3d/xref_references")
        .iter()
        .filter_map(|row| row.get("id")?.as_str())
        .collect();
    let owners: BTreeMap<&str, u64> = arena("/native/f3d/design_component_occurrences")
        .iter()
        .filter_map(|row| Some((row.get("id")?.as_str()?, row.get("record_index")?.as_u64()?)))
        .collect();
    let mut records = owners.clone();
    records.extend(
        arena("/native/f3d/xref_references")
            .iter()
            .filter_map(|row| {
                let record = row.pointer("/placement_source/carrier_record_index")?;
                Some((row.get("id")?.as_str()?, record.as_u64()?))
            }),
    );
    let by_id: BTreeMap<&str, &Value> = arena("/model/occurrences")
        .iter()
        .filter_map(|row| Some((row.get("id")?.as_str()?, row)))
        .collect();
    let native = |id: &str| by_id.get(id)?.get("native_ref")?.as_str();
    let parent = |id: &str| by_id.get(id)?.pointer("/parent/occurrence")?.as_str();
    // What holds an occurrence, innermost first.
    let holders = |id: &str| {
        let mut found = Vec::new();
        let mut at = parent(id);
        while let Some(holder) = at.filter(|_| found.len() < MAX_DEPTH) {
            found.push(holder);
            at = parent(holder);
        }
        found
    };
    let is_inserted = |id: &str| native(id).is_some_and(|native| inserted.contains(native));

    // Record numbers belong to one design, so they name an occurrence only below its nearest
    // insertion, and only when one occurrence there has the number.
    let mut targets = BTreeMap::<(&str, u64), Vec<&str>>::new();
    for id in by_id.keys() {
        let Some(record) = native(id).and_then(|native| records.get(native)) else {
            continue;
        };
        let insertion = holders(id).into_iter().find(|holder| is_inserted(holder));
        if let Some(insertion) = insertion {
            targets.entry((insertion, *record)).or_default().push(*id);
        }
    }
    // Where an occurrence is written, in the frame of the design that holds `insertion`.
    let written_at = |insertion: &str, target: &str| {
        let world = worlds.get(target)?;
        match holders(insertion).into_iter().find(|id| is_inserted(id)) {
            Some(design) => Some(compose(&inverse(worlds.get(design)?), world)),
            None => Some(*world),
        }
    };
    let mut misplaced = BTreeMap::<&str, bool>::new();
    for ((insertion, record), found) in &targets {
        let ([target], Some(reference)) = (
            found.as_slice(),
            native(insertion).and_then(|native| references.get(native)),
        ) else {
            continue;
        };
        let around = holders(insertion);
        let own: Vec<&str> = around
            .iter()
            .copied()
            .take_while(|id| !is_inserted(id) && native(id).is_some())
            .collect();
        let Some(chain) = own
            .iter()
            .map(|id| native(id).and_then(|native| owners.get(native)).copied())
            .collect::<Option<Vec<u64>>>()
        else {
            continue;
        };
        let inside = || {
            std::iter::once(*target)
                .chain(holders(target))
                .take_while(|id| id != insertion)
        };
        // A paste inside the inserted design has its record there, which says nothing about
        // whether it is older than a statement made outside.
        if inside().any(|id| paste(id).is_some()) {
            continue;
        }
        let member = native(insertion).and_then(id_member);
        let moved: Vec<&Paste> = std::iter::once(insertion)
            .chain(&own)
            .filter_map(|id| paste(id))
            .collect();
        let made_after_pastes = |pose: &Value| {
            let made = pose.get("carrier_record_index").and_then(Value::as_u64);
            moved.iter().all(|paste| {
                paste.member.as_deref() == member && made.is_some_and(|made| made > paste.record)
            })
        };
        let stated = reference
            .get("contained_poses")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|pose| {
                let named = pose.get("owner_record_indices").and_then(Value::as_array);
                pose.get("contained_record_index").and_then(Value::as_u64) == Some(*record)
                    && named.map_or(0, Vec::len) == chain.len()
                    && named
                        .into_iter()
                        .flatten()
                        .zip(&chain)
                        .all(|(named, own)| named.as_u64() == Some(*own))
                    && made_after_pastes(pose)
            })
            .map(|pose| native_transform(pose.get("transform")))
            .collect::<Result<Vec<_>, _>>();
        // A pose that is not rigid states no place.
        let Ok(stated) = stated else { continue };
        let Some(first) = stated.first() else {
            continue;
        };
        if !stated.iter().all(|pose| same_place(pose, first)) {
            continue;
        }
        if own.is_empty() && stated_before_a_move(target, insertion, first, reference, &by_id) {
            continue;
        }
        let Some(written) = written_at(insertion, target) else {
            continue;
        };
        misplaced.insert(*target, !same_place(&written, first));
    }
    for (target, stands) in outer_statements(
        &by_id,
        &targets,
        &holders,
        &is_inserted,
        |id| native(id).and_then(|native| references.get(native).copied()),
        |id| paste(id).is_some(),
        written_at,
    ) {
        misplaced.insert(target, !stands);
    }

    let definitions = definitions(document);
    let has_bodies = |row: &Value| {
        row.pointer("/prototype/definition")
            .and_then(Value::as_str)
            .and_then(|id| definitions.get(id))
            .and_then(|definition| definition.get("bodies")?.as_array())
            .is_some_and(|bodies| !bodies.is_empty())
    };
    // An insertion the saved view shows where its own record states it: what the design states
    // of the parts inside goes with that place.
    let stands = |id: &str| {
        let stated = native(id)
            .and_then(|native| current_pose(references.get(native)?))
            .and_then(|pose| native_transform(pose.get("transform")).ok());
        stated
            .zip(written_at(id, id))
            .is_some_and(|(stated, written)| same_place(&stated, &written))
    };
    let mut names = Vec::new();
    for (id, row) in &by_id {
        if !has_bodies(row) {
            continue;
        }
        let around = holders(id);
        let path = || std::iter::once(*id).chain(around.iter().copied());
        // The innermost statement speaks for the part, unless a paste moved it in there.
        let speaks = path().position(|id| misplaced.contains_key(id) || paste(id).is_some());
        let Some((at, true)) = speaks.zip(
            speaks
                .and_then(|at| misplaced.get(path().nth(at)?))
                .copied(),
        ) else {
            continue;
        };
        let displayed = |id: &str| settled.held.contains(id) && !settled.pinned.contains(id);
        if path()
            .enumerate()
            .any(|(depth, id)| displayed(id) && (depth <= at || !stands(id)))
        {
            continue;
        }
        names.push(part_path(document, &definitions, &by_id, row, report));
    }
    names.sort_unstable();
    if !names.is_empty() {
        report.record_misplaced_parts(names);
    }
}

/// Names the parts whose placement nothing in the file confirms (#512): a part the decoder put
/// at identity, a part whose later pose, or that of a component around it, was not used, and a
/// part with only its stored pose that no joint holds. Holders are left out: the parts inside
/// them say the same thing by name.
fn note_assumptions(
    document: &Value,
    mode: crate::PartPositions,
    accepted: &BTreeSet<String>,
    display: &BTreeSet<String>,
    report: &mut Report,
) {
    use crate::PlacementAssumption;
    let Some(rows) = document
        .pointer("/model/occurrences")
        .and_then(Value::as_array)
    else {
        return;
    };
    let by_id: BTreeMap<&str, &Value> = rows
        .iter()
        .filter_map(|r| Some((r.get("id")?.as_str()?, r)))
        .collect();
    let mut holders = BTreeSet::<&str>::new();
    for row in rows {
        if let Some(parent) = row.pointer("/parent/occurrence").and_then(Value::as_str) {
            holders.insert(parent);
        }
    }
    let mut records = BTreeMap::<&str, (&Value, bool)>::new();
    for (name, external) in [
        ("design_component_occurrences", false),
        ("xref_references", true),
    ] {
        for row in document
            .pointer(&format!("/native/f3d/{name}"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(id) = row.get("id").and_then(Value::as_str) {
                records.insert(id, (row, external));
            }
        }
    }
    let mut jointed = BTreeSet::<&str>::new();
    for joint in document
        .pointer("/model/assembly_joints")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|joint| joint.get("suppressed").and_then(Value::as_bool) != Some(true))
    {
        for connector in joint
            .pointer("/operands/value/connectors")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(id) = connector
                .pointer("/operand/container/occurrence")
                .and_then(Value::as_str)
            {
                jointed.insert(id);
            }
        }
    }
    let held = |id: &str| {
        let mut at = Some(id);
        for _ in 0..=MAX_DEPTH {
            let Some(id) = at else { break };
            if jointed.contains(id) {
                return true;
            }
            at = by_id
                .get(id)
                .and_then(|row| row.pointer("/parent/occurrence"))
                .and_then(Value::as_str);
        }
        false
    };
    let definitions = definitions(document);
    let present = |row: &Value, key: &str| row.get(key).is_some_and(|value| !value.is_null());
    // Whether a component around this one states a later pose that was not used: everything in it
    // then sits where the component was first placed. A displayed pose settles the place in the
    // whole design, a current pose only the place within the design file that states it.
    let inside_unmoved = |id: &str| {
        let mut within_file = accepted.contains(id);
        let mut at = id;
        for _ in 0..=MAX_DEPTH {
            let Some(parent) = by_id
                .get(at)
                .and_then(|row| row.pointer("/parent/occurrence"))
                .and_then(Value::as_str)
            else {
                return false;
            };
            if display.contains(parent) {
                return false;
            }
            let record = by_id
                .get(parent)
                .and_then(|row| row.get("native_ref"))
                .and_then(Value::as_str)
                .and_then(|native| records.get(native));
            let inserted = record.is_some_and(|(_, external)| *external);
            if accepted.contains(parent) {
                within_file = true;
            } else if (inserted || !within_file)
                && record.is_some_and(|(record, _)| current_pose(record).is_some())
            {
                return true;
            }
            // An inserted design sits in another file, whose own poses settle nothing yet.
            if inserted && !accepted.contains(parent) {
                within_file = false;
            }
            at = parent;
        }
        false
    };
    for (id, row) in &by_id {
        if holders.contains(id) || display.contains(*id) {
            continue;
        }
        let unmoved = mode != crate::PartPositions::FirstPlaced && inside_unmoved(id);
        if accepted.contains(*id) && !unmoved {
            continue;
        }
        let record = row
            .get("native_ref")
            .and_then(Value::as_str)
            .and_then(|native| records.get(native));
        let later = record.is_some_and(|(record, _)| current_pose(record).is_some());
        let assumption = if stored_frame_fallback(id)
            || record.is_some_and(|(record, external)| {
                *external
                    && !resolved_archive_placement(row)
                    && !later
                    && !present(record, "transform")
                    && !present(record, "placement_source")
            }) {
            PlacementAssumption::Identity
        } else if mode == crate::PartPositions::FirstPlaced {
            continue;
        } else if later || unmoved {
            PlacementAssumption::LaterPoseUnused
        } else if held(id) || id.starts_with("skp:") {
            // SketchUp has no joints, and a file states one place for each copy: where it is.
            continue;
        } else {
            PlacementAssumption::OnlyStoredPose
        };
        let part = part_path(document, &definitions, &by_id, row, report);
        report.assume_placement(part, assumption);
    }
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::*;
    use serde_json::json;

    fn empty_model() -> Model {
        Model {
            ir: cadmpeg_ir::CadIr::empty().into(),
            fidelity: None,
            name: String::new(),
            source_file: None,
            assembly: None,
            source_step: None,
            configuration_geometry: Default::default(),
            preview: None,
            linked_copies: Default::default(),
            merge_bodies: false,
            openscad: None,
        }
    }

    fn at(x: f64) -> Placement3x4 {
        let mut pose = IDENTITY;
        pose[0][3] = x;
        pose
    }

    fn assumed(document: &mut Value, mode: crate::PartPositions) -> Vec<(String, &'static str)> {
        let mut report = Report::default();
        select(&empty_model(), document, mode, &mut report).unwrap();
        report.note_part_positions(mode);
        report
            .placement_assumptions()
            .iter()
            .map(|(part, why)| (part.clone(), why.id()))
            .collect()
    }

    #[test]
    fn resolved_member_pose_is_proven_without_a_duplicate_xref_pose() {
        let mut row = occurrence("linked", None, "reference", 42.0);
        row["prototype"] = json!({"kind":"local", "definition":"f3d:member@model:component#part"});
        let document = json!({"model":{"occurrences":[row.clone()]},
            "native":{"f3d":{"xref_references":[{"id":"reference", "relative_path":"Part.f3d"}]}}});
        assert!(unproven(&document, &Settled::default(), &Report::default()).is_empty());
        assert_eq!(transform(&row).unwrap(), at(42.0));
        let mut report = Report::default();
        report.push_coded(
            Severity::Degraded,
            "xref",
            "f3d/xref.placement-undecoded",
            "external occurrence Part.f3d has typed placement carrier 7 for roles []",
        );
        assert!(unproven(&document, &Settled::default(), &report).contains("linked"));
        row["prototype"]["kind"] = json!("external");
        let mut unresolved = document;
        unresolved["model"]["occurrences"][0] = row;
        assert!(unproven(&unresolved, &Settled::default(), &Report::default()).contains("linked"));
    }

    #[test]
    fn a_reference_with_no_placement_is_named_as_identity_in_every_mode() {
        for mode in [
            crate::PartPositions::Smart,
            crate::PartPositions::FirstPlaced,
        ] {
            let mut document = json!({"model":{"occurrences":[
                {"id": "a", "native_ref": "r", "transform": at(0.0), "parent": {"kind":"root"}, "prototype": {"kind":"external","document":{"path":"dir/Pin.f3d"}}, "ordinal": 0, "scale": [1, 1, 1]}
            ]},"native":{"f3d":{"xref_references":[{"id":"r"}]}}});
            assert_eq!(
                assumed(&mut document, mode),
                [("Pin.f3d".to_owned(), "identity")]
            );
        }
    }

    #[test]
    fn a_part_with_only_its_stored_pose_is_named_with_what_holds_it_unless_a_joint_holds_it() {
        let rows = json!([
            {"id": "holder", "native_ref": "h", "transform": at(0.0), "parent": {"kind":"root"}, "prototype": {"definition":"d1"}, "ordinal": 0, "scale": [1, 1, 1]},
            {"id": "loose", "native_ref": "l", "transform": at(5.0), "parent": {"kind":"occurrence","occurrence":"holder"}, "prototype": {"definition":"d2"}, "ordinal": 0, "scale": [1, 1, 1]},
            {"id": "joined", "native_ref": "j", "transform": at(9.0), "parent": {"kind":"root"}, "prototype": {"definition":"d2"}, "ordinal": 0, "scale": [1, 1, 1]}
        ]);
        let mut document = json!({"model":{"occurrences":rows,
            "product_definitions":[{"id":"d1","label":"Motor"},{"id":"d2","label":"Pulley"}],
            "assembly_joints":[{"operands":{"kind":"two","value":{"connectors":[
                {"operand":{"container":{"occurrence":"joined"}}}]}}}]},
            "native":{"f3d":{}}});
        assert_eq!(
            assumed(&mut document, crate::PartPositions::Smart),
            [("Motor / Pulley".to_owned(), "only_stored_pose")]
        );
        assert!(assumed(&mut document, crate::PartPositions::FirstPlaced).is_empty());
    }

    #[test]
    fn a_sketchup_copy_is_where_the_file_puts_it() {
        let mut document = json!({"model":{"occurrences":[
            {"id": "skp:model:occurrence#0", "transform": at(5.0), "parent": {"kind":"root"}, "prototype": {"definition":"d"}, "ordinal": 0, "scale": [1, 1, 1]}
        ],"product_definitions":[{"id":"d","label":"Chair"}]},"native":{}});
        assert!(assumed(&mut document, crate::PartPositions::Smart).is_empty());
        document["model"]["occurrences"][0]["id"] = json!("other:model:occurrence#0");
        assert_eq!(
            assumed(&mut document, crate::PartPositions::Smart),
            [("Chair".to_owned(), "only_stored_pose")]
        );
    }

    #[test]
    fn a_later_pose_that_was_not_used_is_named_and_a_used_one_is_not() {
        let pose = |x: f64| json!({"transform": at(x)});
        let mut document = json!({"model":{"occurrences":[
            occurrence("near", None, "n", 0.0),
            occurrence("far", None, "f", 1.0)
        ]},"native":{"f3d":{"design_component_occurrences":[
            {"id":"n","current_pose":pose(0.5)},
            {"id":"f","current_pose":"not a pose"}
        ]}}});
        let got = assumed(&mut document, crate::PartPositions::LastShown);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].1, "later_pose_unused");
    }

    #[test]
    fn a_later_pose_the_reader_marks_superseded_moves_nothing() {
        let pose = |superseded: bool| json!({"transform": at(5.0), "superseded": superseded});
        let mut document = json!({"model":{"occurrences":[
            occurrence("left", None, "l", 0.0),
            occurrence("right", None, "r", 1.0)
        ]},"native":{"f3d":{"design_component_occurrences":[
            {"id":"l","current_pose":pose(true)},
            {"id":"r","current_pose":pose(false)}
        ]}}});
        let got = assumed(&mut document, crate::PartPositions::LastShown);
        let x = |row: usize| transform(&document["model"]["occurrences"][row]).unwrap()[0][3];
        assert_eq!((x(0), x(1)), (0.0, 50.0));
        // The part is where the file's other poses put it, and no usable later pose was refused.
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].1, "only_stored_pose");
    }

    #[test]
    fn parts_inside_a_component_whose_later_pose_was_not_used_are_named() {
        // The hinge has no later pose of its own, and a joint holds the pin; the door around
        // them does have one, and it can't be used.
        let mut document = json!({"model":{"occurrences":[
            occurrence("door", None, "d", 1.0),
            occurrence("hinge", Some("door"), "h", 2.0),
            occurrence("pin", Some("door"), "p", 3.0),
            occurrence("post", None, "o", 4.0)
        ],"assembly_joints":[{"operands":{"kind":"two","value":{"connectors":[
            {"operand":{"container":{"occurrence":"pin"}}},
            {"operand":{"container":{"occurrence":"post"}}}]}}}]},
            "native":{"f3d":{"design_component_occurrences":[
                {"id":"d","current_pose":"not a pose"}
            ]}}});
        let got = assumed(&mut document, crate::PartPositions::Smart);
        assert_eq!(got.len(), 2, "{got:?}");
        assert!(got.iter().all(|(_, why)| *why == "later_pose_unused"));
        assert!(assumed(&mut document, crate::PartPositions::FirstPlaced).is_empty());

        // Where the door's later pose is used, its parts moved with it.
        document["native"]["f3d"]["design_component_occurrences"][0]["current_pose"] =
            json!({"transform": at(1.5)});
        let got = assumed(&mut document, crate::PartPositions::LastShown);
        assert!(
            got.iter().all(|(_, why)| *why != "later_pose_unused"),
            "{got:?}"
        );
    }

    /// The hinge, 5 mm inside the door, which `holder` holds at 100 mm. The door's design states
    /// `poses` of the hinge, in centimeters.
    fn door(holder: Option<&str>, poses: &Value) -> Value {
        let mut hinge = occurrence("hinge", Some("door"), "h", 5.0);
        hinge["prototype"] = json!({"definition": "part"});
        json!({"model":{"occurrences":[
            occurrence("frame", None, "f", 0.0),
            occurrence("door", holder, "d", 100.0),
            hinge
        ],"product_definitions":[{"id":"part","label":"Hinge","bodies":["b"]}]},
            "native":{"f3d":{
                "design_component_occurrences":[
                    {"id":"f","record_index":7}, {"id":"h","record_index":40}],
                "xref_references":[{"id":"d","transform":at(10.0),"contained_poses":poses}]}}})
    }

    /// The parts named when they are written where their records place them.
    fn misplaced(document: &mut Value, mode: crate::PartPositions) -> Vec<String> {
        misplaced_in(&empty_model(), document, mode)
    }

    fn misplaced_in(
        model: &Model,
        document: &mut Value,
        mode: crate::PartPositions,
    ) -> Vec<String> {
        let mut report = Report::default();
        let settled = select(model, document, mode, &mut report).unwrap();
        let rows: Vec<_> = document["model"]["occurrences"]
            .as_array()
            .unwrap()
            .iter()
            .collect();
        let worlds = world_placements(&rows).unwrap();
        note_misplaced(model, document, &settled, &worlds, &mut report);
        report.misplaced_parts().to_vec()
    }

    #[test]
    fn a_part_written_away_from_its_stated_place_is_named() {
        use crate::PartPositions::Smart;
        let pose = |x: f64| json!({"contained_record_index": 40, "transform": at(x)});
        // Written at 105 mm, stated at 341 mm.
        let wrong = json!([pose(34.1)]);
        let got = misplaced(&mut door(None, &wrong), Smart);
        assert_eq!(got.len(), 1);
        assert!(got[0].ends_with("Hinge"), "{got:?}");
        // At its place, within what a look at the design shows.
        assert!(misplaced(&mut door(None, &json!([pose(10.5)])), Smart).is_empty());
        assert!(misplaced(&mut door(None, &json!([pose(10.504)])), Smart).is_empty());
        // Two statements that differ state no place; a statement of another record neither.
        let both = json!([pose(34.1), pose(20.0)]);
        assert!(misplaced(&mut door(None, &both), Smart).is_empty());
        let other = json!([{"contained_record_index": 41, "transform": at(34.1)}]);
        assert!(misplaced(&mut door(None, &other), Smart).is_empty());
        // Nothing stands in a component without a body.
        let mut empty = door(None, &wrong);
        empty["model"]["product_definitions"][0]["bodies"] = json!([]);
        assert!(misplaced(&mut empty, Smart).is_empty());
    }

    #[test]
    fn a_part_in_a_holder_whose_displayed_parts_disagree_is_still_compared() {
        // The door's two displayed panels put it at different places, so it stays at 100 mm.
        // The hinge has no displayed pose.
        let mut document = door(
            None,
            &json!([{"contained_record_index": 40, "transform": at(34.1)}]),
        );
        let rows = document["model"]["occurrences"].as_array_mut().unwrap();
        rows.push(occurrence("left", Some("door"), "", 10.0));
        rows.push(occurrence("right", Some("door"), "", 20.0));
        document["native"]["f3d"]["display_poses"] =
            json!([displayed("left", 200.0), displayed("right", 400.0)]);
        let got = misplaced(&mut document, crate::PartPositions::LastShown);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].ends_with("Hinge"), "{got:?}");
    }

    #[test]
    fn a_part_in_an_insertion_displayed_at_its_own_pose_is_still_compared() {
        // The saved view shows the door at 100 mm, and the hinge is written at 105 mm.
        let named = |stated: f64, current: Value| {
            let poses = json!([{"contained_record_index": 40, "transform": at(stated)}]);
            let mut document = door(None, &poses);
            document["native"]["f3d"]["display_poses"] = json!([displayed("door", 100.0)]);
            document["native"]["f3d"]["xref_references"][0]["current_pose"] = current;
            misplaced(&mut document, crate::PartPositions::LastShown).len()
        };
        let here = || json!({"transform": at(10.0)});
        assert_eq!(named(10.7, here()), 1);
        assert_eq!(named(10.5, here()), 0);
        // The view shows the door elsewhere, or nothing states where it stands: the statement
        // about the hinge can be from before the door moved.
        assert_eq!(named(10.7, json!({"transform": at(12.0)})), 0);
        assert_eq!(named(10.7, Value::Null), 0);
    }

    #[test]
    fn a_statement_from_before_its_insertion_moved_names_no_part() {
        // The door was first placed at 300 mm and later moved to 100 mm.
        let moved = |x: f64, later: Value| {
            let stated = json!([{"contained_record_index": 40, "transform": at(x)}]);
            let mut document = door(None, &stated);
            let reference = &mut document["native"]["f3d"]["xref_references"][0];
            reference["transform"] = json!(at(30.0));
            reference["current_pose"] = later;
            misplaced(&mut document, crate::PartPositions::Smart).len()
        };
        let later = json!({"transform": at(10.0)});
        assert_eq!(moved(30.5, later.clone()), 0);
        // Neither the place before the move nor the one after it.
        assert_eq!(moved(34.1, later), 1);
        // No later place explains the difference.
        assert_eq!(moved(30.5, Value::Null), 1);
        let superseded = json!({"transform": at(10.0), "superseded": true});
        assert_eq!(moved(30.5, superseded), 1);
    }

    #[test]
    fn a_statement_that_leaves_an_owner_out_proves_no_wrong_place() {
        let pose = |owners: Value| {
            json!([{"contained_record_index": 40, "owner_record_indices": owners,
                "transform": at(34.1)}])
        };
        let mode = crate::PartPositions::Smart;
        let got = misplaced(&mut door(Some("frame"), &pose(json!([7]))), mode);
        assert_eq!(got.len(), 1);
        for owners in [json!([]), json!([8]), json!([7, 9])] {
            let mut document = door(Some("frame"), &pose(owners.clone()));
            assert!(misplaced(&mut document, mode).is_empty(), "{owners}");
        }
    }

    #[test]
    fn a_statement_speaks_for_a_pasted_part_only_when_it_is_newer_than_the_paste() {
        use crate::design_history::tests::design_only;
        let step = "f3d:model:feature#1:Design1/BulkStream.dat:CutPaste1:200";
        let mut model = empty_model();
        model.ir = design_only(vec![place_step(step, "CutPaste", false)], Vec::new(), None).into();
        let pose = |made: Option<u64>, x: f64| {
            let mut pose = json!({"contained_record_index": 40, "transform": at(x)});
            if let Some(made) = made {
                pose["carrier_record_index"] = json!(made);
            }
            pose
        };
        // The parts named when `pasted` was cut and pasted in record 200.
        let named = |pasted: &str, poses: Value| {
            let text = door(None, &poses).to_string();
            let text = text.replace(&format!("\"{pasted}\""), "\"f3d:model:occurrence#moved\"");
            let mut document = serde_json::from_str(&text).unwrap();
            misplaced_in(&model, &mut document, crate::PartPositions::Smart).len()
        };
        // Written at 105 mm; the statement says 341 mm.
        assert_eq!(named("door", json!([pose(Some(300), 34.1)])), 1);
        assert_eq!(named("door", json!([pose(Some(200), 34.1)])), 0);
        assert_eq!(named("door", json!([pose(Some(100), 34.1)])), 0);
        assert_eq!(named("door", json!([pose(None, 34.1)])), 0);
        // The newer of two statements counts.
        let two = |old: f64, new: f64| json!([pose(Some(100), old), pose(Some(300), new)]);
        assert_eq!(named("door", two(34.1, 10.5)), 0);
        assert_eq!(named("door", two(10.5, 34.1)), 1);
        // The paste of a part inside the inserted design is a record of that design.
        assert_eq!(named("hinge", json!([pose(Some(300), 34.1)])), 0);
    }

    #[test]
    fn a_statement_holds_for_what_its_component_carries_and_for_every_place_of_its_design() {
        // The bolt is in the hinge. The door is in a cabinet that stands 1 m away, and the
        // door's statement is in the cabinet's frame.
        let mut document = door(
            Some("cabinet"),
            &json!([{"contained_record_index": 40, "transform": at(10.5)}]),
        );
        let rows = document["model"]["occurrences"].as_array_mut().unwrap();
        rows.push(occurrence("cabinet", None, "c", 1000.0));
        let mut bolt = occurrence("bolt", Some("hinge"), "b", 2.0);
        bolt["prototype"] = json!({"definition": "part"});
        rows.push(bolt);
        document["native"]["f3d"]["xref_references"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": "c", "transform": at(100.0)}));
        let mode = crate::PartPositions::Smart;
        assert!(misplaced(&mut document.clone(), mode).is_empty());
        document["native"]["f3d"]["xref_references"][0]["contained_poses"][0]["transform"] =
            json!(at(34.1));
        assert_eq!(misplaced(&mut document, mode).len(), 2);
    }

    #[test]
    fn the_outermost_design_that_states_a_place_has_the_last_word() {
        // The house holds the door at 1000 mm, so the hinge is written at 1105 mm, and at
        // 105 mm in the house's design. `inner` is what that design states, `outer` what the
        // design around the house states.
        let house_document = |holder: Option<&str>, inner: f64, outer: &[f64]| {
            let inner = json!([{"contained_record_index": 40, "transform": at(inner)}]);
            let mut document = door(Some("house"), &inner);
            let rows = document["model"]["occurrences"].as_array_mut().unwrap();
            rows.push(occurrence("house", holder, "o", 1000.0));
            let native = &mut document["native"]["f3d"]["xref_references"];
            native[0]["placement_source"] = json!({"carrier_record_index": 9});
            let outer: Vec<_> = outer
                .iter()
                .map(|x| json!({"path_record_indices": [9, 40], "transform": at(*x)}))
                .collect();
            native
                .as_array_mut()
                .unwrap()
                .push(json!({"id": "o", "transform": at(100.0), "nested_contained_poses": outer}));
            document
        };
        let house = |holder: Option<&str>, inner: f64, outer: &[f64]| {
            let mut document = house_document(holder, inner, outer);
            misplaced(&mut document, crate::PartPositions::Smart).len()
        };
        // Without a word from outside, the older place in the house's design is compared.
        assert_eq!(house(None, 34.1, &[]), 1);
        assert_eq!(house(None, 34.1, &[110.5, 110.5]), 0);
        assert_eq!(house(None, 10.5, &[]), 0);
        assert_eq!(house(None, 10.5, &[120.0]), 1);
        // Statements that differ say nothing, so the inner one stays.
        assert_eq!(house(None, 34.1, &[110.5, 120.0]), 1);
        assert_eq!(house(None, 10.5, &[110.5, 120.0]), 0);
        // The reader does not use a superseded statement, so it says nothing either.
        let superseded = |inner: f64| {
            let mut document = house_document(None, inner, &[120.0]);
            document["native"]["f3d"]["xref_references"][1]["nested_contained_poses"][0]
                ["superseded"] = json!(true);
            misplaced(&mut document, crate::PartPositions::Smart).len()
        };
        assert_eq!(superseded(10.5), 0);
        assert_eq!(superseded(34.1), 1);
        // The path does not name the frame around the house, so it can only confirm.
        assert_eq!(house(Some("frame"), 34.1, &[110.5]), 0);
        assert_eq!(house(Some("frame"), 10.5, &[120.0]), 0);
    }

    #[test]
    fn identity_parts_warn_by_name_and_stored_poses_stay_a_note() {
        let mut report = Report::default();
        report.assume_placement("Pin".to_owned(), crate::PlacementAssumption::Identity);
        for n in 0..25 {
            report.assume_placement(
                format!("Part {n:02}"),
                crate::PlacementAssumption::OnlyStoredPose,
            );
        }
        report.note_part_positions(crate::PartPositions::Smart);
        let lines: Vec<_> = report
            .losses()
            .iter()
            .filter(|l| l.subject == "part positions")
            .collect();
        let warning = lines
            .iter()
            .find(|l| l.severity == Severity::Degraded)
            .unwrap();
        assert!(warning.detail.contains("Pin"), "{}", warning.detail);
        assert!(warning.detail.contains("issues/512"));
        let note = lines
            .iter()
            .find(|l| l.severity == Severity::Info && l.detail.contains("Part 19"))
            .unwrap();
        assert!(note.detail.contains("and 5 more"), "{}", note.detail);
        assert!(!note.detail.contains("Part 20"));
    }

    fn occurrence(id: &str, parent: Option<&str>, native: &str, x: f64) -> Value {
        json!({"id": id, "native_ref": native, "transform": at(x), "parent": parent.map_or(json!({"kind": "root"}), |id| json!({"kind": "occurrence", "occurrence": id})), "prototype": {"kind": "local"}, "ordinal": 0, "scale": [1, 1, 1]})
    }

    fn displayed(id: &str, x: f64) -> Value {
        json!({"path": [1, 2], "transform": [
            [1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
            "binding": {"state": "bound", "occurrence": id}})
    }

    #[test]
    fn a_displayed_pose_moves_the_copy_its_path_names() {
        // One design inserted twice, 26 mm apart; it was last shown with the second copy at 12.
        let shown_at = |path: Value, x: f64| {
            let mut document = json!({"model": {"occurrences": [
                occurrence("first", None, "x:first", 0.0),
                occurrence("second", None, "x:second", 26.0),
                occurrence("part", Some("first"), "local", 2.0),
                occurrence("[\"part\",3]:part", Some("second"), "local", 2.0)
            ]}, "native": {"f3d": {
                "xref_references": [
                    {"id": "x:first", "placement_source": {"carrier_record_index": 173}},
                    {"id": "x:second", "placement_source": {"carrier_record_index": 288}}],
                "design_component_occurrences": [{"id": "local", "record_index": 40}],
                "display_poses": [displayed("part", 14.0)]
            }}});
            document["native"]["f3d"]["display_poses"][0]["path"] = path;
            document["native"]["f3d"]["display_poses"][0]["transform"][0][3] = json!(x);
            let mut report = Report::default();
            select(
                &empty_model(),
                &mut document,
                crate::PartPositions::LastShown,
                &mut report,
            )
            .unwrap();
            let rows: Vec<_> = document["model"]["occurrences"]
                .as_array()
                .unwrap()
                .iter()
                .collect();
            let worlds = world_placements(&rows).unwrap();
            let unsure = report
                .losses()
                .iter()
                .any(|loss| loss.code.as_deref() == Some("f3d/displayed-position-copy-unsure"));
            (
                [
                    worlds["first"][0][3],
                    worlds["part"][0][3],
                    worlds["second"][0][3],
                    worlds["[\"part\",3]:part"][0][3],
                ],
                unsure,
            )
        };
        let shown = |path: Value| shown_at(path, 14.0);
        assert_eq!(
            shown(json!([3, 288, 3, 40])),
            ([0.0, 2.0, 12.0, 14.0], false)
        );
        assert_eq!(
            shown(json!([3, 173, 3, 40])),
            ([12.0, 14.0, 26.0, 28.0], false)
        );
        // A path that names no copy, or none at all, moves nothing, and that is said.
        for path in [
            json!([3, 5, 3, 40]),
            json!([3, 40]),
            json!([3, 288, 3]),
            json!(null),
        ] {
            assert_eq!(shown(path.clone()), ([0.0, 2.0, 26.0, 28.0], true));
            // Where a copy stands at the shown place, nothing is lost.
            assert_eq!(shown_at(path, 28.0), ([0.0, 2.0, 26.0, 28.0], false));
        }
    }

    #[test]
    fn a_copy_moved_twice_with_a_design_inside_takes_its_last_shown_place() {
        // A design with another design in it is inserted twice, at 0 and 26 mm. The second copy
        // was moved to 12 mm and then to 18 mm, where it was last shown.
        let occurrences = json!([
            occurrence("first", None, "x:first", 0.0),
            occurrence("second", None, "x:second", 26.0),
            occurrence("inner", Some("first"), "x:inner", 5.0),
            occurrence("[\"inner\",3]:inner", Some("second"), "x:inner", 5.0),
            occurrence("part", Some("inner"), "local", 2.0),
            occurrence(
                "[\"part\",5]:part",
                Some("[\"inner\",3]:inner"),
                "local",
                2.0
            )
        ]);
        let shown = |poses: &[(Value, f64)]| {
            let poses: Vec<Value> = poses
                .iter()
                .map(|(path, x)| {
                    let mut pose = displayed("part", *x);
                    pose["path"] = path.clone();
                    pose
                })
                .collect();
            let mut document = json!({"model": {"occurrences": occurrences.clone()},
            "native": {"f3d": {
                "xref_references": [
                    {"id": "x:first", "placement_source": {"carrier_record_index": 173}},
                    {"id": "x:second", "placement_source": {"carrier_record_index": 288},
                        "current_pose": {"carrier_record_index": 300,
                            "transform": at(1.2)}},
                    {"id": "x:inner", "placement_source": {"carrier_record_index": 60}}],
                "design_component_occurrences": [{"id": "local", "record_index": 40}],
                "display_poses": poses
            }}});
            select(
                &empty_model(),
                &mut document,
                crate::PartPositions::LastShown,
                &mut Report::default(),
            )
            .unwrap();
            let rows: Vec<_> = document["model"]["occurrences"]
                .as_array()
                .unwrap()
                .iter()
                .collect();
            let worlds = world_placements(&rows).unwrap();
            ["first", "part", "second", "[\"part\",5]:part"].map(|id| worlds[id][0][3].round())
        };
        let first = json!([3, 173, 3, 60, 3, 40]);
        let second = json!([3, 288, 3, 60, 3, 40]);
        // The last shown place wins over the earlier move.
        assert_eq!(shown(&[(second.clone(), 25.0)]), [0.0, 7.0, 18.0, 25.0]);
        // Without it the earlier move stays, and never reaches the first copy.
        assert_eq!(shown(&[]), [0.0, 7.0, 12.0, 19.0]);
        // Each copy takes its own place, whichever comes first.
        for poses in [
            [(first.clone(), 107.0), (second.clone(), 25.0)],
            [(second.clone(), 25.0), (first.clone(), 107.0)],
        ] {
            assert_eq!(shown(&poses), [100.0, 107.0, 18.0, 25.0]);
        }
    }

    #[test]
    fn missing_holder_worlds_are_derived_bottom_up_independent_of_record_order() {
        let mut rows = vec![
            occurrence("outer", None, "", 10.0),
            occurrence("holder", Some("outer"), "", 5.0),
            occurrence("a", Some("holder"), "", 20.0),
            occurrence("b", Some("holder"), "", 30.0),
        ];
        for _ in 0..2 {
            let mut document = json!({"model":{"occurrences":rows}, "native":{"f3d":{
                "display_poses":[displayed("a",325.0),displayed("b",335.0)]}}});
            let mut report = Report::default();
            let held = select(
                &empty_model(),
                &mut document,
                crate::PartPositions::Smart,
                &mut report,
            )
            .unwrap();
            let selected: Vec<_> = document["model"]["occurrences"]
                .as_array()
                .unwrap()
                .iter()
                .collect();
            let worlds = world_placements(&selected).unwrap();
            assert_eq!(worlds["outer"], at(300.0));
            assert_eq!(worlds["holder"], at(305.0));
            assert_eq!(worlds["a"], at(325.0));
            assert_eq!(held.held.len(), 4);
            assert!(held.pinned.is_empty());
            let counts = report.part_positions().unwrap().1;
            assert_eq!(counts.displayed, 4);
            assert_eq!(counts.derived_holders, 2);
            assert_eq!(counts.total(), 4);
            rows.reverse();
        }
    }

    #[test]
    fn conflicting_displayed_children_leave_the_holder_and_report_the_conflict() {
        let mut document = json!({"model":{"occurrences":[
            occurrence("holder",None,"",40.0),
            occurrence("a",Some("holder"),"",10.0),
            occurrence("b",Some("holder"),"",20.0)
        ]},"native":{"f3d":{"display_poses":[displayed("a",100.0),displayed("b",300.0)]}}});
        let mut report = Report::default();
        let held = select(
            &empty_model(),
            &mut document,
            crate::PartPositions::LastShown,
            &mut report,
        )
        .unwrap();
        let rows: Vec<_> = document["model"]["occurrences"]
            .as_array()
            .unwrap()
            .iter()
            .collect();
        assert_eq!(world_placements(&rows).unwrap()["holder"], at(40.0));
        // The holder is pinned where it was first placed, which joints check but do not solve.
        assert!(held.held.contains("holder"));
        assert!(held.pinned.contains("holder"));
        let counts = report.part_positions().unwrap().1;
        assert_eq!(counts.derived_holders, 0);
        assert_eq!(counts.holder_conflicts, 1);
        assert_eq!(counts.first_placed, 1);
    }

    #[test]
    fn displayed_poses_override_current_and_bounds_in_root_world_mm() {
        let document = json!({"model": {"occurrences": [
            occurrence("insert", None, "xref", 100.0),
            occurrence("child", Some("insert"), "local", 20.0)
        ]}, "native": {"f3d": {
            "xref_references": [{"id": "xref"}],
            "design_component_occurrences": [{"id": "local", "current_pose": {"transform": at(3.0)}}],
            "display_poses": [displayed("insert", 200.0), displayed("child", 6000.0)]
        }}});
        for mode in [crate::PartPositions::Smart, crate::PartPositions::LastShown] {
            let mut selected = document.clone();
            let mut report = Report::default();
            select(&empty_model(), &mut selected, mode, &mut report).unwrap();
            let rows: Vec<_> = selected["model"]["occurrences"]
                .as_array()
                .unwrap()
                .iter()
                .collect();
            let worlds = world_placements(&rows).unwrap();
            assert_eq!(worlds["insert"], at(200.0));
            assert_eq!(worlds["child"], at(6000.0));
            let counts = report.part_positions().unwrap().1;
            assert_eq!(counts.displayed, 2);
            assert_eq!(counts.current, 0);
            assert_eq!(counts.bounds, 0);
        }
        let mut first = document.clone();
        select(
            &empty_model(),
            &mut first,
            crate::PartPositions::FirstPlaced,
            &mut Report::default(),
        )
        .unwrap();
        assert_eq!(first, document);
    }

    #[test]
    fn displayed_poses_require_bound_valid_rows_and_conflicts_are_order_independent() {
        let mut unbound = displayed("unbound", 10.0);
        unbound["binding"]["state"] = json!("unbound");
        let mut ambiguous = displayed("ambiguous", 20.0);
        ambiguous["binding"]["state"] = json!("ambiguous");
        let mut bad_matrix = displayed("bad", 30.0);
        bad_matrix["transform"][3][0] = json!(1.0);
        let mut rows = vec![
            unbound,
            ambiguous,
            bad_matrix,
            displayed("same", 50.0),
            displayed("same", 50.0),
            displayed("conflict", 60.0),
            displayed("conflict", 70.0),
        ];
        for _ in 0..2 {
            let document = json!({"native": {"f3d": {"display_poses": rows}}});
            assert_eq!(
                displayed_poses(&document).unwrap(),
                (BTreeMap::from([("same", at(50.0))]), Vec::new())
            );
            rows.reverse();
        }
        assert!(displayed_poses(&json!({})).unwrap().0.is_empty());
    }

    #[test]
    fn float32_displayed_axes_allow_rigid_inverse_without_moving_the_origin() {
        let c = f64::from(std::f32::consts::FRAC_1_SQRT_2);
        let mut row = displayed("part", 0.0);
        row["transform"] = json!([
            [c, -c, 0.0, 962.1],
            [c, c, 0.0, -104.9],
            [0.0, 0.0, 1.0, -1064.0],
            [0.0, 0.0, 0.0, 1.0]
        ]);
        let document = json!({"native":{"f3d":{"display_poses":[row]}}});
        let (poses, _) = displayed_poses(&document).unwrap();
        let pose = poses["part"];
        assert_eq!(
            [pose[0][3], pose[1][3], pose[2][3]],
            [962.1, -104.9, -1064.0]
        );
        assert!(same(&compose(&inverse(&pose), &pose), &IDENTITY));
    }

    #[test]
    fn first_placed_retains_the_decoder_component_operation_placement() {
        let mut document = json!({"model":{"occurrences":[
            occurrence("placed",None,"record",80.0)
        ]},"native":{"f3d":{"design_component_occurrences":[
            {"id":"record","transform":at(99.0),
             "operation_pose":{"transform":at(8.0)},
             "current_pose":{"transform":at(12.0)}}
        ]}}});
        let original = document.clone();
        let mut report = Report::default();
        select(
            &empty_model(),
            &mut document,
            crate::PartPositions::FirstPlaced,
            &mut report,
        )
        .unwrap();
        assert_eq!(document, original);
        assert_eq!(report.part_positions().unwrap().1.first_placed, 1);
    }

    fn place_step(id: &str, kind: &str, off: bool) -> Value {
        json!({"id": id, "name": kind, "suppressed": {"kind": "literal", "value": off},
            "definition": {"operation": {"kind": "place", "value": {
                "occurrence": "f3d:model:occurrence#moved",
                "placement": {"inputs": [], "after": [{"kind": "fixed", "value": at(30.0)}],
                    "resolved_in": {}},
                "base": "parent", "constraints": [], "native_options": {},
                "source_settings": {"f3d:item_kind":
                    {"kind": "text", "value": {"kind": "literal", "value": kind}}}}}}})
    }

    /// Where a part stands whose pose record has index 100 and whose operation table ends with the
    /// timeline item `last`, with the timeline marker before the first step when `marker` is set,
    /// and the parts the report is unsure of.
    fn pasted_part(
        steps: &[(String, &str, bool)],
        marker: bool,
        last: Option<(u64, f64)>,
    ) -> (f64, usize) {
        use crate::design_history::tests::design_only;
        let mut model = empty_model();
        if !steps.is_empty() {
            let rows = steps
                .iter()
                .map(|(id, kind, off)| place_step(id, kind, *off));
            let mut wire =
                crate::ir_wire::to_value(&design_only(rows.collect(), Vec::new(), None)).unwrap();
            if marker {
                wire["design"]["containers"][0]["value"]["rollback"] = json!({"kind": "before",
                    "value": {"kind": "feature", "value": steps[0].0}});
            }
            model.ir = crate::ir_wire::from_value(wire).unwrap().into();
        }
        let mut pose = json!({"carrier_record_index": 100, "transform": at(4.0)});
        if let Some((item, x)) = last {
            pose["last_operation_record_index"] = json!(item);
            pose["last_operation_transform"] = json!(at(x));
        }
        let mut document = json!({"model": {"occurrences": [
            occurrence("f3d:model:occurrence#moved", None, "f3d:Design1:record#1", 30.0)
        ]}, "native": {"f3d": {"xref_references": [
            {"id": "f3d:Design1:record#1", "current_pose": pose}
        ]}}});
        let mut report = Report::default();
        select(
            &model,
            &mut document,
            crate::PartPositions::LastShown,
            &mut report,
        )
        .unwrap();
        let unsure = report
            .losses()
            .iter()
            .filter(|loss| loss.code.as_deref() == Some("f3d/pasted-part-position-unsure"));
        (
            transform(&document["model"]["occurrences"][0]).unwrap()[0][3],
            unsure.count(),
        )
    }

    #[test]
    fn a_part_whose_last_operation_is_a_cut_and_paste_stands_where_the_paste_put_it() {
        let step = |tail: &str| format!("f3d:model:feature#1:Design1/BulkStream.dat:{tail}");
        let paste = |tail: &str, off: bool| (step(tail), "CutPaste", off);
        let (stored, current) = ((30.0, 0), (40.0, 0));
        // The paste, record 200, is the last entry of the table, or newer than it.
        assert_eq!(
            pasted_part(&[paste("CutPaste1:200", false)], false, Some((200, 3.0))),
            stored
        );
        assert_eq!(
            pasted_part(&[paste("CutPaste1:200", false)], false, Some((150, 3.0))),
            stored
        );
        let twice = [paste("CutPaste1:50", false), paste("CutPaste2:200", false)];
        assert_eq!(pasted_part(&twice, false, Some((200, 3.0))), stored);
        // The part was moved after the paste, and the entry of that move states where it went:
        // to the pose, to the place of the paste, or to neither, which the report tells.
        let moved = |x| pasted_part(&[paste("CutPaste1:200", false)], false, Some((300, x)));
        assert_eq!(moved(4.0), current);
        assert_eq!(moved(3.0), stored);
        assert_eq!(moved(7.0), (30.0, 1));
        // The file does not state the last operation: the pose stays, and the report says so.
        assert_eq!(
            pasted_part(&[paste("CutPaste1:200", false)], false, None),
            (40.0, 1)
        );
        // The timeline marker stands before the paste.
        assert_eq!(
            pasted_part(&[paste("CutPaste1:200", false)], true, Some((200, 3.0))),
            current
        );
        // The pose is newer, the paste is off, or the step is no cut and paste.
        assert_eq!(
            pasted_part(&[paste("CutPaste1:50", false)], false, None),
            current
        );
        assert_eq!(
            pasted_part(&[paste("CutPaste1:200", true)], false, Some((200, 3.0))),
            current
        );
        let insert = [(step("Insert1:200"), "Component Insert", false)];
        assert_eq!(pasted_part(&insert, false, Some((200, 3.0))), current);
        // Records of another archive member have indices of their own.
        let other = "f3d:other.f3d@model:feature#1:CutPaste1:200".to_owned();
        assert_eq!(
            pasted_part(&[(other, "CutPaste", false)], false, Some((200, 3.0))),
            current
        );
        assert_eq!(pasted_part(&[], false, Some((200, 3.0))), current);
    }

    #[test]
    fn a_paste_inside_a_design_inserted_twice_holds_for_both_copies() {
        use crate::design_history::tests::design_only;
        // The part was pasted to 30 mm in the inserted design. Its pose, 40 mm, is where the
        // paste took it from. The design is inserted at 0 and at 100 mm.
        let step = "f3d:model:feature#1:Design1/BulkStream.dat:CutPaste1:200";
        let mut model = empty_model();
        model.ir = design_only(vec![place_step(step, "CutPaste", false)], Vec::new(), None).into();
        let part = "f3d:model:occurrence#moved";
        let again = format!("{}:moved", json!([part, 3]));
        let mut document = json!({"model": {"occurrences": [
            occurrence("first", None, "x:first", 0.0),
            occurrence(part, Some("first"), "f3d:Design1:record#1", 30.0),
            occurrence("second", None, "x:second", 100.0),
            occurrence(&again, Some("second"), "f3d:Design1:record#1", 30.0)
        ]}, "native": {"f3d": {
            "xref_references": [{"id": "x:first"}, {"id": "x:second"}],
            "design_component_occurrences": [{"id": "f3d:Design1:record#1", "current_pose": {
                "carrier_record_index": 100, "transform": at(4.0),
                "last_operation_record_index": 200}}]
        }}});
        select(
            &model,
            &mut document,
            crate::PartPositions::LastShown,
            &mut Report::default(),
        )
        .unwrap();
        for index in [1, 3] {
            let row = &document["model"]["occurrences"][index];
            assert_eq!(transform(row).unwrap(), at(30.0), "{}", row["id"]);
        }
    }

    #[test]
    fn a_part_without_a_read_place_is_named_in_every_copy_of_its_design() {
        let part = "f3d:model:component#part/stored-frame-occurrence";
        let again = format!("{}:part/stored-frame-occurrence", json!([part, 3]));
        let mut document = json!({"model": {"occurrences": [
            occurrence("first", None, "x:first", 0.0),
            occurrence(part, Some("first"), "none", 0.0),
            occurrence("second", None, "x:second", 100.0),
            occurrence(&again, Some("second"), "none", 0.0)
        ]}, "native": {"f3d": {"xref_references": [
            {"id": "x:first", "transform": at(0.0)}, {"id": "x:second", "transform": at(10.0)}
        ]}}});
        let found = unproven(&document, &Settled::default(), &Report::default());
        assert_eq!(found, BTreeSet::from([part.to_owned(), again]));
        let named = assumed(&mut document, crate::PartPositions::Smart);
        let identity = crate::PlacementAssumption::Identity.id();
        assert_eq!(
            named.iter().filter(|(_, why)| *why == identity).count(),
            2,
            "{named:?}"
        );
    }

    #[test]
    fn a_pasted_part_is_compared_in_the_frame_of_the_document() {
        use crate::design_history::tests::design_only;
        // The container is turned a quarter about z and stands at x = 100, so the part, 30 mm
        // along the container's x axis, stands at (100, 30).
        let turned = |x: f64, y: f64| {
            json!([
                [0.0, -1.0, 0.0, x],
                [1.0, 0.0, 0.0, y],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0]
            ])
        };
        let id = "f3d:model:feature#1:Design1/BulkStream.dat:CutPaste1:200";
        for (last, unsure) in [
            (turned(10.0, 3.0), 0),
            (json!(at(3.0)), 1),
            (turned(10.0, 4.0), 1),
        ] {
            let mut model = empty_model();
            model.ir =
                design_only(vec![place_step(id, "CutPaste", false)], Vec::new(), None).into();
            let mut container = occurrence("container", None, "none", 0.0);
            container["transform"] = json!([
                [0.0, -1.0, 0.0, 100.0],
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0]
            ]);
            let part = "f3d:model:occurrence#moved";
            let mut document = json!({"model": {"occurrences": [
                container, occurrence(part, Some("container"), "f3d:Design1:record#1", 30.0)
            ]}, "native": {"f3d": {"xref_references": [
                {"id": "f3d:Design1:record#1", "current_pose": {
                    "carrier_record_index": 100, "transform": at(50.0),
                    "last_operation_record_index": 300, "last_operation_transform": last}}
            ]}}});
            let mut report = Report::default();
            select(
                &model,
                &mut document,
                crate::PartPositions::LastShown,
                &mut report,
            )
            .unwrap();
            assert_eq!(
                transform(&document["model"]["occurrences"][1]).unwrap(),
                at(30.0)
            );
            let told = report
                .losses()
                .iter()
                .filter(|loss| loss.code.as_deref() == Some("f3d/pasted-part-position-unsure"));
            assert_eq!(told.count(), unsure, "{last}");
        }
    }

    #[test]
    fn current_world_pose_is_converted_to_local_mm_and_stored_is_available() {
        let document = json!({"model": {"occurrences": [
            occurrence("owner", None, "owner-record", 100.0),
            occurrence("child", Some("owner"), "child-record", 30.0),
            occurrence("unchanged", Some("child"), "no-pose", 5.0)
        ]}, "native": {"f3d": {"design_component_occurrences": [
            {"id": "owner-record", "transform": at(10.0), "current_pose": {"transform": at(20.0)}},
            {"id": "child-record", "transform": at(3.0), "current_pose": {"transform": at(25.0)}}
        ]}}});
        let mut current = document.clone();
        select(
            &Model {
                ir: cadmpeg_ir::CadIr::empty().into(),
                fidelity: None,
                name: String::new(),
                source_file: None,
                assembly: None,
                source_step: None,
                configuration_geometry: Default::default(),
                preview: None,
                linked_copies: Default::default(),
                merge_bodies: false,
                openscad: None,
            },
            &mut current,
            crate::PartPositions::LastShown,
            &mut Report::default(),
        )
        .unwrap();
        let rows = current["model"]["occurrences"].as_array().unwrap();
        assert_eq!(transform(&rows[0]).unwrap(), at(200.0));
        assert_eq!(transform(&rows[1]).unwrap(), at(50.0));
        assert_eq!(transform(&rows[2]).unwrap(), at(5.0));
        let mut stored = document;
        select(
            &Model {
                ir: cadmpeg_ir::CadIr::empty().into(),
                fidelity: None,
                name: String::new(),
                source_file: None,
                assembly: None,
                source_step: None,
                configuration_geometry: Default::default(),
                preview: None,
                linked_copies: Default::default(),
                merge_bodies: false,
                openscad: None,
            },
            &mut stored,
            crate::PartPositions::FirstPlaced,
            &mut Report::default(),
        )
        .unwrap();
        let rows = stored["model"]["occurrences"].as_array().unwrap();
        assert_eq!(transform(&rows[0]).unwrap(), at(100.0));
        assert_eq!(transform(&rows[1]).unwrap(), at(30.0));
    }

    #[test]
    fn member_pose_composes_with_each_insertion_and_not_its_local_owner() {
        let mut insertion = occurrence("insert", None, "reference", 100.0);
        // cadmpeg resolves an archive insertion to a local prototype.
        assert_eq!(insertion["prototype"]["kind"], "local");
        insertion["transform"] = json!([
            [0.0, -1.0, 0.0, 100.0],
            [1.0, 0.0, 0.0, 20.0],
            [0.0, 0.0, 1.0, 0.0]
        ]);
        let mut document = json!({"model": {"occurrences": [insertion,
            occurrence("owner", Some("insert"), "owner", 300.0),
            occurrence("child", Some("owner"), "record", 50.0)
        ]}, "native": {"f3d": {"xref_references": [{"id": "reference"}],
            "design_component_occurrences": [
            {"id": "record", "current_pose": {"transform": at(4.0)}}
        ]}}});
        select(
            &empty_model(),
            &mut document,
            crate::PartPositions::LastShown,
            &mut Report::default(),
        )
        .unwrap();
        let rows: Vec<_> = document["model"]["occurrences"]
            .as_array()
            .unwrap()
            .iter()
            .collect();
        let worlds = world_placements(&rows).unwrap();
        assert_eq!(
            worlds["child"],
            [
                [0.0, -1.0, 0.0, 100.0],
                [1.0, 0.0, 0.0, 60.0],
                [0.0, 0.0, 1.0, 0.0]
            ]
        );
    }

    #[test]
    fn a_place_an_outer_design_states_is_kept_over_the_parts_own_older_pose() {
        // The part's own design states 40 mm. The reader wrote `placed`, below an owner at 300 mm.
        // `outer` holds `top`, which holds the insertion.
        let place = |further_out: Value, stated: Value, placed: f64, mode: crate::PartPositions| {
            let mut document = json!({"model": {"occurrences": [
                occurrence("outer", None, "outer-reference", 100.0),
                occurrence("top", Some("outer"), "top", 0.0),
                occurrence("insert", Some("top"), "reference", 1000.0),
                occurrence("owner", Some("insert"), "owner", 300.0),
                occurrence("child", Some("owner"), "record", placed)
            ]}, "native": {"f3d": {"xref_references": [
                {"id": "outer-reference", "contained_poses": further_out},
                {"id": "reference", "contained_poses": stated}
            ], "design_component_occurrences": [
                {"id": "top", "record_index": 5},
                {"id": "owner", "record_index": 6},
                {"id": "record", "record_index": 7, "current_pose": {"transform": at(4.0)}}
            ]}}});
            select(&empty_model(), &mut document, mode, &mut Report::default()).unwrap();
            let rows: Vec<_> = document["model"]["occurrences"]
                .as_array()
                .unwrap()
                .iter()
                .collect();
            world_placements(&rows).unwrap()["child"]
        };
        let pose = |record: u64, owners: Value| {
            json!([{"contained_record_index": record, "owner_record_indices": owners,
                "transform": at(35.0)}])
        };
        let (kept, own) = (at(1450.0), at(1140.0));
        for mode in [crate::PartPositions::LastShown, crate::PartPositions::Smart] {
            // The inserting design names the part itself, or what holds it.
            for stated in [pose(7, json!([5])), pose(7, json!([])), pose(6, json!([5]))] {
                assert_eq!(place(json!([]), stated, 50.0, mode), kept, "{mode:?}");
            }
        }
        let last = crate::PartPositions::LastShown;
        for (further_out, stated) in [
            // No design around it states a place.
            (json!([]), json!([])),
            // The pose is for another part, or for the part in another place of the insertion.
            (json!([]), pose(8, json!([5]))),
            (json!([]), pose(7, json!([9]))),
            (json!([]), pose(7, json!([5, 9]))),
            // Record 7 of the design around the inserting one is another part.
            (pose(7, json!([])), json!([])),
        ] {
            let label = format!("{further_out} {stated}");
            assert_eq!(place(further_out, stated, 50.0, last), own, "{label}");
        }
        // The stated pose left this part where its own pose has it.
        assert_eq!(place(json!([]), pose(7, json!([5])), -260.0, last), own);
    }

    #[test]
    fn a_place_an_outer_design_states_for_a_nested_insertion_is_kept() {
        for (stated, x) in [(7, 1450.0), (8, 1140.0)] {
            let mut document = json!({"model": {"occurrences": [
                occurrence("top", None, "top", 100.0),
                occurrence("insert", Some("top"), "reference", 1000.0),
                occurrence("owner", Some("insert"), "owner", 300.0),
                occurrence("nested", Some("owner"), "nested-reference", 50.0)
            ]}, "native": {"f3d": {"xref_references": [
                {"id": "reference", "contained_poses": [{"contained_record_index": stated,
                    "owner_record_indices": [5], "transform": at(35.0)}]},
                {"id": "nested-reference", "placement_source": {"carrier_record_index": 7},
                    "current_pose": {"transform": at(4.0)}}
            ], "design_component_occurrences": [
                {"id": "top", "record_index": 5},
                {"id": "owner", "record_index": 6}
            ]}}});
            let last = crate::PartPositions::LastShown;
            select(&empty_model(), &mut document, last, &mut Report::default()).unwrap();
            let rows: Vec<_> = document["model"]["occurrences"]
                .as_array()
                .unwrap()
                .iter()
                .collect();
            assert_eq!(
                world_placements(&rows).unwrap()["nested"],
                at(x),
                "{stated}"
            );
        }
    }

    #[test]
    fn an_insertion_whose_parts_stand_where_they_are_stated_keeps_its_place() {
        // The stated part stands at 350 mm in the inserting design, or 10 mm beside it.
        for (part, x) in [(50.0, 300.0), (60.0, 40.0)] {
            for (holder, base) in [(None, 0.0), (Some("outer"), 1000.0)] {
                let mut document = json!({"model": {"occurrences": [
                    occurrence("outer", None, "outer-reference", 1000.0),
                    occurrence("insert", holder, "reference", 300.0),
                    occurrence("part", Some("insert"), "part-reference", part)
                ]}, "native": {"f3d": {"xref_references": [
                    {"id": "outer-reference", "placement_source": {"carrier_record_index": 3}},
                    {"id": "reference", "placement_source": {"carrier_record_index": 5},
                        "current_pose": {"transform": at(4.0)},
                        "contained_poses": [
                            {"contained_record_index": 7, "transform": at(35.0)}]},
                    {"id": "part-reference", "placement_source": {"carrier_record_index": 7}}
                ]}}});
                let last = crate::PartPositions::LastShown;
                select(&empty_model(), &mut document, last, &mut Report::default()).unwrap();
                let rows: Vec<_> = document["model"]["occurrences"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .collect();
                assert_eq!(
                    world_placements(&rows).unwrap()["insert"],
                    at(base + x),
                    "part at {part} in {holder:?}"
                );
            }
        }
    }

    #[test]
    fn identity_pose_and_absent_pose_are_distinct_and_operation_pose_is_ignored() {
        let mut document = json!({"model": {"occurrences": [
            occurrence("posed", None, "a", 70.0), occurrence("unposed", None, "b", 80.0)
        ]}, "native": {"f3d": {"xref_references": [
            {"id": "a", "current_pose": {"carrier_record_index": 3}},
            {"id": "b", "operation_pose": {"transform": at(99.0)}}
        ]}}});
        select(
            &empty_model(),
            &mut document,
            crate::PartPositions::LastShown,
            &mut Report::default(),
        )
        .unwrap();
        let rows = document["model"]["occurrences"].as_array().unwrap();
        assert_eq!(transform(&rows[0]).unwrap(), IDENTITY);
        assert_eq!(transform(&rows[1]).unwrap(), at(80.0));
        let four = json!([[1, 0, 0, 2], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]);
        assert_eq!(native_transform(Some(&four)).unwrap(), at(20.0));
    }

    #[test]
    fn shared_world_carrier_keeps_placements_and_reports_count() {
        let mut document = json!({"model": {"occurrences": [
            occurrence("first", None, "record", 10.0), occurrence("second", None, "record", 20.0)
        ]}, "native": {"f3d": {"design_component_occurrences": [
            {"id": "record", "current_pose": {"transform": at(4.0)}}
        ]}}});
        let before = document.clone();
        let mut report = Report::default();
        select(
            &empty_model(),
            &mut document,
            crate::PartPositions::LastShown,
            &mut report,
        )
        .unwrap();
        assert_eq!(document, before);
        assert_eq!(report.part_positions().unwrap().1.ambiguous, 2);
        for bad in [
            json!([]),
            json!([[1, 0, 0, 0]]),
            json!([[2, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0]]),
        ] {
            assert!(native_transform(Some(&bad)).is_err());
        }
    }
}
