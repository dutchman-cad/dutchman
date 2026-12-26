//! Keep placement-specific joints independent before sharing component layouts.
use super::*;

pub(super) fn layouts<'a>(
    document: &'a Value,
    joints: &[Value],
) -> Result<BTreeMap<&'a str, Vec<Joint>>, String> {
    if joints.is_empty() {
        return Ok(BTreeMap::new());
    }
    let rows: Vec<_> = listed(document.pointer("/model/occurrences"))
        .iter()
        .collect();
    let containers: BTreeSet<_> = rows
        .iter()
        .filter_map(|row| row.pointer("/parent/occurrence").and_then(Value::as_str))
        .collect();
    let mut definitions = BTreeSet::new();
    let repeated = rows.iter().any(|row| {
        row.get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| containers.contains(id))
            && row
                .pointer("/prototype/definition")
                .and_then(Value::as_str)
                .is_some_and(|definition| !definitions.insert(definition))
    });
    if !repeated {
        return Ok(BTreeMap::new());
    }
    let positions = world_placements(&rows)?
        .into_iter()
        .map(|(id, world)| (id.to_owned(), world))
        .collect();
    // No layout is shared in this geometry-free tree. Its joint frames have already
    // been normalized by the same code that will write the final assembly.
    let skeleton = position_skeleton::Skeleton::with_joints(document, &positions, joints)?;
    let holders: BTreeMap<_, _> = skeleton
        .paths
        .iter()
        .map(|(id, located)| (located.own.as_slice(), *id))
        .collect();
    let mut out: BTreeMap<&str, Vec<Joint>> = BTreeMap::new();
    for mut joint in skeleton.assembly.joints {
        let depth = joint
            .a
            .iter()
            .zip(&joint.b)
            .take_while(|(a, b)| a == b)
            .count();
        let Some(holder) = joint.a.get(..depth).and_then(|path| holders.get(path)) else {
            // A joint whose common container is the design itself shares no layout.
            continue;
        };
        joint.a = joint.a.into_iter().skip(depth).collect();
        joint.b = joint.b.into_iter().skip(depth).collect();
        out.entry(*holder).or_default().push(joint);
    }
    for settings in out.values_mut() {
        settings.sort_by(|a, b| (&a.a, &a.b).cmp(&(&b.a, &b.b)));
    }
    // Some readers state a component's internal joint only once. Preserve that
    // sharing only if every stated copy of this stored layout agrees. With two
    // different values, a placement without a value keeps a layout of its own.
    let mut children: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
    for row in &rows {
        if let Some(parent) = row.pointer("/parent/occurrence").and_then(Value::as_str) {
            children.entry(parent).or_default().push(row);
        }
    }
    let mut stored = Layouts::default();
    for row in &rows {
        stored.classify(row, &children, &ExternalParts::new(), 0);
    }
    let mut agreed: BTreeMap<usize, Option<Vec<Joint>>> = BTreeMap::new();
    for (id, settings) in &out {
        if let Some(layout) = stored.of.get(id) {
            let entry = agreed
                .entry(*layout)
                .or_insert_with(|| Some(settings.clone()));
            if entry.as_ref().is_some_and(|other| !same(other, settings)) {
                *entry = None;
            }
        }
    }
    for (id, layout) in stored.of {
        if let Some(Some(settings)) = agreed.get(&layout) {
            out.entry(id).or_insert_with(|| settings.clone());
        }
    }
    Ok(out)
}

pub(super) fn same(a: &[Joint], b: &[Joint]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            let frame = |a: &Placement3x4, b: &Placement3x4| {
                a.iter()
                    .flatten()
                    .zip(b.iter().flatten())
                    .all(|(a, b)| (a - b).abs() <= LAYOUT_TOLERANCE)
            };
            a.a == b.a
                && a.b == b.b
                && a.suppressed == b.suppressed
                && a.flip == b.flip
                && a.motion == b.motion
                && a.as_built_group == b.as_built_group
                && frame(&a.frame_a, &b.frame_a)
                && frame(&a.frame_b, &b.frame_b)
        })
}

/// Select a unique physical placement, counting native aliases only once.
pub(super) fn unique<'a>(
    candidates: impl Iterator<Item = (&'a str, &'a Located)>,
) -> Result<Option<&'a str>, String> {
    let mut found: Option<(&str, &Located)> = None;
    for (id, located) in candidates {
        match found {
            Some((_, other)) if other.own != located.own => {
                return Err("its component path matches several placements; the file does not say which placement this joint holds".into());
            }
            None => found = Some((id, located)),
            _ => (),
        }
    }
    Ok(found.map(|(id, _)| id))
}

pub(super) fn matches(id: &str, key: &str) -> bool {
    products::Uses::of(key).include(id)
        || (!key.contains('#') && id.rsplit(['#', ':']).next() == Some(key))
}

/// Match the complete external path before deciding whether an insertion is unique.
/// A later step can distinguish otherwise identical enclosing component keys.
pub(super) fn external_path<'a>(
    operand: &Value,
    paths: &'a BTreeMap<&str, Located>,
    inserted: &BTreeMap<&str, &str>,
) -> Result<&'a str, String> {
    let keys = listed(operand.get("subelements"));
    if keys.is_empty() {
        return Err("its component path names no placement inside an inserted design".into());
    }
    if keys.len() > MAX_DEPTH || keys.iter().any(|key| key.as_str().is_none()) {
        return Err("its component path cannot be read completely".into());
    }
    let mut at: BTreeMap<&[usize], Vec<&str>> = BTreeMap::new();
    for (id, located) in paths {
        at.entry(&located.own).or_default().push(id);
    }
    let candidates = paths.iter().filter(|(id, located)| {
        if !inserted.contains_key(**id) {
            return false;
        }
        let mut depth = located.own.len();
        for (index, key) in keys.iter().rev().filter_map(Value::as_str).enumerate() {
            if index == 0 {
                if !matches(id, key) {
                    return false;
                }
                continue;
            }
            let found = (1..depth).rev().find(|length| {
                located
                    .own
                    .get(..*length)
                    .and_then(|path| at.get(path))
                    .is_some_and(|ids| ids.iter().any(|id| matches(id, key)))
            });
            let Some(parent) = found else {
                return false;
            };
            depth = parent;
        }
        true
    });
    unique(candidates.map(|(id, located)| (*id, located)))?.ok_or_else(|| {
        "its component path matches no placed component inside an inserted design".into()
    })
}
