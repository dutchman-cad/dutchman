//! Identity-based scope selection. A flattened timeline is not an ownership claim.
use super::LIMIT;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct Scope<'a> {
    pub row: &'a Value,
    pub members: Vec<String>,
    pub ordered: bool,
}

struct Candidate<'a> {
    row: &'a Value,
    members: Vec<String>,
    matches: usize,
    readable: bool,
    ordered: bool,
    part: bool,
    owned: bool,
    explicit: bool,
    containers: BTreeSet<String>,
}

fn rows<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn walk(
    id: &str,
    containers: &BTreeMap<&str, &Value>,
    seen: &mut BTreeSet<String>,
    depth: usize,
    work: &mut usize,
    ordered: &mut bool,
) -> Result<Vec<String>, String> {
    *work = work
        .checked_sub(1)
        .ok_or("scope timeline lookup exceeds the work limit")?;
    if depth > 32 || !seen.insert(id.to_owned()) {
        return Err("scope timeline is cyclic or repeated".into());
    }
    let row = containers
        .get(id)
        .ok_or("scope timeline container is missing")?;
    match row.get("kind").and_then(Value::as_str) {
        Some("ordered") => {}
        Some("unordered") => *ordered = false,
        _ => return Err("scope timeline order is not supported yet".into()),
    }
    let members = row
        .pointer("/value/members")
        .and_then(Value::as_array)
        .ok_or("scope timeline members are missing")?;
    if members.len() > LIMIT {
        return Err("scope timeline exceeds the member limit".into());
    }
    let mut output = Vec::new();
    for member in members {
        *work = work
            .checked_sub(1)
            .ok_or("scope timeline lookup exceeds the work limit")?;
        let id = member
            .get("value")
            .and_then(Value::as_str)
            .ok_or("scope timeline member identity is missing")?;
        match member.get("kind").and_then(Value::as_str) {
            Some("feature") => output.push(id.to_owned()),
            Some("container") => {
                output.extend(walk(id, containers, seen, depth + 1, work, ordered)?)
            }
            _ => return Err("scope timeline member is not supported yet".into()),
        }
        if output.len() > LIMIT {
            return Err("scope timeline exceeds the member limit".into());
        }
    }
    Ok(output)
}

fn references(feature: &Value) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut pending = vec![(feature, 0)];
    let mut work = 100_000usize;
    while let Some((value, depth)) = pending.pop() {
        if depth > 32 || work == 0 {
            break;
        }
        work -= 1;
        if let Some(fields) = value.as_object() {
            for (key, child) in fields {
                if matches!(key.as_str(), "sketch" | "body" | "bodies" | "outputs") {
                    if let Some(id) = child.as_str() {
                        found.insert(id.to_owned());
                    }
                    for id in child
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                    {
                        found.insert(id.to_owned());
                    }
                }
                if matches!(
                    value.get("kind").and_then(Value::as_str),
                    Some("sketch" | "body")
                ) && key == "value"
                {
                    if let Some(id) = child.as_str() {
                        found.insert(id.to_owned());
                    }
                }
                if pending.len() < LIMIT {
                    pending.push((child, depth + 1));
                }
            }
        } else if let Some(children) = value.as_array() {
            for child in children.iter().take(LIMIT.saturating_sub(pending.len())) {
                pending.push((child, depth + 1));
            }
        }
    }
    found
}

fn candidates<'a>(
    design: &'a Value,
    model: &Value,
    feature: &Value,
) -> Result<Vec<Candidate<'a>>, String> {
    let scopes = rows(design, "scopes");
    if scopes.len() > LIMIT
        || rows(design, "features").len() > LIMIT
        || rows(design, "containers").len() > LIMIT
        || rows(model, "product_definitions").len() > LIMIT
    {
        return Err("scope lookup exceeds the record limit".into());
    }
    let id = feature
        .get("id")
        .and_then(Value::as_str)
        .ok_or("feature identity is missing")?;
    let owner = feature.get("product_definition").and_then(Value::as_str);
    let records: Vec<_> = rows(design, "features")
        .iter()
        .take(LIMIT + 1)
        .filter(|row| row.get("id").and_then(Value::as_str) == Some(id))
        .collect();
    if records
        .iter()
        .any(|row| row.get("definition") != records.first().and_then(|row| row.get("definition")))
    {
        return Err(format!(
            "feature identity has conflicting definitions in {} design records",
            records.len()
        ));
    }
    let refs = references(feature);
    let mut containers = BTreeMap::new();
    for row in rows(design, "containers") {
        let id = row
            .pointer("/value/id")
            .and_then(Value::as_str)
            .ok_or("scope container identity is missing")?;
        if containers.insert(id, row).is_some() {
            return Err("scope container identities are ambiguous".into());
        }
    }
    let mut components = BTreeMap::new();
    let mut ownership_work = 100_000usize;
    for component in rows(model, "product_definitions") {
        let Some(id) = component.get("id").and_then(Value::as_str) else {
            continue;
        };
        let count = rows(component, "sketches")
            .len()
            .checked_add(rows(component, "bodies").len())
            .ok_or("component ownership exceeds the work limit")?;
        ownership_work = ownership_work
            .checked_sub(count)
            .ok_or("component ownership exceeds the work limit")?;
        let owned = ["sketches", "bodies"].into_iter().any(|key| {
            rows(component, key)
                .iter()
                .filter_map(Value::as_str)
                .any(|id| refs.contains(id))
        });
        if components.insert(id, (component, owned)).is_some() {
            return Err("component identities are ambiguous".into());
        }
    }
    let mut output = Vec::new();
    let mut work = 100_000usize;
    for scope in scopes {
        let definition = scope.get("definition").and_then(Value::as_str);
        let component = definition.and_then(|id| components.get(id));
        let part = component
            .is_some_and(|(row, _)| row.get("kind").and_then(Value::as_str) == Some("part"));
        let owned = component.is_some_and(|(_, owned)| *owned);
        let roots = rows(scope, "roots");
        if roots.len() > LIMIT {
            return Err("scope root count exceeds the limit".into());
        }
        let mut members = Vec::new();
        let mut matches = 0usize;
        let mut readable = true;
        let mut container_ids = BTreeSet::new();
        let mut productive = 0usize;
        let mut ordered = true;
        for root in roots {
            if work == 0 {
                return Err("scope timeline lookup exceeds the work limit".into());
            }
            let mut seen = BTreeSet::new();
            let branch = root
                .as_str()
                .ok_or_else(|| "scope root identity is missing".to_owned())
                .and_then(|id| walk(id, &containers, &mut seen, 0, &mut work, &mut ordered));
            container_ids.extend(seen);
            match branch {
                Ok(branch) => {
                    if branch.iter().any(|member| member == id) {
                        matches += 1;
                    }
                    if !branch.is_empty() {
                        productive += 1;
                        members.extend(branch);
                    }
                }
                Err(_) => readable = false,
            }
        }
        let unique: BTreeSet<_> = members.iter().collect();
        if productive > 1 || unique.len() != members.len() {
            readable = false;
        }
        output.push(Candidate {
            row: scope,
            members,
            matches,
            readable,
            ordered,
            part,
            owned,
            explicit: owner.is_some() && owner == definition,
            containers: container_ids,
        });
    }
    Ok(output)
}

fn choose<'i, 'd>(items: &'i [Candidate<'d>]) -> Result<(&'i Candidate<'d>, &'static str), String> {
    let containing: Vec<_> = items.iter().filter(|item| item.matches > 0).collect();
    let pool: Vec<_> = if containing.is_empty() {
        items.iter().collect()
    } else {
        containing
    };
    if pool.is_empty() {
        return Err("feature scope is missing: 0 candidate timelines".into());
    }
    let rank = |item: &Candidate<'_>| match (item.part, item.owned, item.explicit) {
        (true, true, _) => 5,
        (true, _, true) => 4,
        (true, _, _) => 3,
        (_, true, _) => 2,
        (_, _, true) => 1,
        _ => 0,
    };
    let best = pool.iter().map(|item| rank(item)).max().unwrap_or(0);
    let ranked: Vec<_> = pool
        .iter()
        .copied()
        .filter(|item| rank(item) == best)
        .collect();
    // A part's own root can also appear beneath a flattened part scope. Prefer
    // the inner owner only when container identity proves that containment.
    let selected: Vec<_> = ranked
        .iter()
        .copied()
        .filter(|outer| {
            !ranked.iter().any(|inner| {
                let roots = rows(inner.row, "roots");
                outer.part
                    && inner.part
                    && inner.matches > 0
                    && !roots.is_empty()
                    && roots.iter().all(|root| {
                        root.as_str()
                            .is_some_and(|id| outer.containers.contains(id))
                    })
                    && roots
                        .iter()
                        .all(|root| !rows(outer.row, "roots").contains(root))
            })
        })
        .collect();
    let [selected] = selected.as_slice() else {
        return Err(format!(
            "feature scope is ambiguous: {} candidate timelines ({} contain its identity)",
            selected.len(),
            items.iter().map(|item| item.matches).sum::<usize>()
        ));
    };
    if !selected.readable {
        return Err(format!(
            "feature scope timeline is incomplete or ambiguous: {} matching timelines",
            selected.matches
        ));
    }
    let reason = if pool.len() > 1 && selected.part {
        "preferred part-owned scope over flattened timeline"
    } else if selected.matches > 0 {
        "feature identity in scope timeline"
    } else if selected.owned || selected.explicit {
        "scope implied by sketch or body ownership"
    } else if selected.part {
        "single implied part scope"
    } else {
        "single implied scope"
    };
    Ok((selected, reason))
}

pub(super) fn select<'a>(
    design: &'a Value,
    model: &Value,
    feature: &Value,
) -> Result<Scope<'a>, String> {
    let items = candidates(design, model, feature)?;
    let (selected, _) = choose(&items)?;
    Ok(Scope {
        row: selected.row,
        members: if selected.matches > 0 {
            selected.members.clone()
        } else {
            Vec::new()
        },
        ordered: selected.ordered,
    })
}

/// Always available even when selection fails. Keys are anonymous array indices.
pub(super) fn diagnostics(design: &Value, model: &Value, feature: &Value) -> Value {
    let scopes = rows(design, "scopes");
    let components = rows(model, "product_definitions");
    let evaluations = rows(design, "evaluations");
    let items = candidates(design, model, feature);
    let (membership, matches, selection, failure, selected_scope) = match &items {
        Ok(items) => {
            let membership: Vec<_> = items.iter().enumerate().map(|(i,item)|json!({"scope":i,
                "part":item.part,"owns_sketch_or_body":item.owned,"explicit_owner":item.explicit,
                "timelines_containing_feature":item.matches,"timeline_readable":item.readable,"timeline_ordered":item.ordered})).collect();
            let chosen = choose(items);
            let index = chosen.as_ref().ok().and_then(|(selected, _)| {
                items.iter().position(|item| std::ptr::eq(item, *selected))
            });
            (
                membership,
                Some(items.iter().map(|item| item.matches).sum::<usize>()),
                chosen.as_ref().ok().map(|(_, reason)| *reason),
                chosen.err(),
                index,
            )
        }
        Err(reason) => (Vec::new(), None, None, Some(reason.clone()), None),
    };
    let positions: BTreeMap<_, _> = rows(model, "features")
        .iter()
        .take(LIMIT)
        .filter_map(|row| Some((row.get("id")?.as_str()?, row.get("ordinal")?.as_u64()?)))
        .collect();
    let current = feature.get("ordinal").and_then(Value::as_u64);
    let mut scope_ids: BTreeMap<&str, usize> = BTreeMap::new();
    for (index, scope) in scopes.iter().take(LIMIT).enumerate() {
        if let Some(id) = scope.get("definition").and_then(Value::as_str) {
            scope_ids.entry(id).or_insert(index);
        }
    }
    let mut next_scope = scopes.len();
    let keys: Vec<_> = evaluations.iter().take(LIMIT).map(|row| {
        let scope = row.get("scope").and_then(Value::as_str).map(|id| *scope_ids.entry(id).or_insert_with(|| {let index=next_scope;next_scope+=1;index}));
        let reference = if row.pointer("/of/kind").and_then(Value::as_str) == Some("tool") {
            row.pointer("/of/value")
        } else { row.pointer("/of/value/value/value") };
        let ordinal = reference.and_then(Value::as_str).and_then(|id|positions.get(id)).copied();
        let relative = ordinal.zip(current).and_then(|(a,b)|i64::try_from(i128::from(a)-i128::from(b)).ok());
        let kind = match row.pointer("/of/kind").and_then(Value::as_str) {
            Some("tool") => "tool", Some("state") => match row.pointer("/of/value/kind").and_then(Value::as_str) {
                Some("before") => "before",Some("after") => "after",Some("start") => "start",_ => "unpositioned state" },
            _ => "unknown",
        };
        json!({"scope":scope,"ordinal":ordinal,"relative_ordinal":relative,"position_kind":kind})
    }).collect();
    json!({"scope_count":scopes.len(),"component_count":components.len(),
        "feature_record_count":rows(design,"features").iter().take(LIMIT).filter(|row|row.get("id")==feature.get("id")).count(),
        "timeline_membership_complete":items.as_ref().ok().map(|items|items.iter().all(|item|item.readable)),
        "part_component_count":components.iter().filter(|row|row.get("kind").and_then(Value::as_str)==Some("part")).count(),
        "timelines_containing_feature":matches,"feature_found_in_timeline":matches.and_then(|count| if count>0 { Some(true) } else if items.as_ref().ok().is_some_and(|items|items.iter().all(|item|item.readable)) { Some(false) } else { None }),
        "scope_membership":membership,"selected_scope":selected_scope,"selection_reason":selection,
        "failure_reason":failure,"evaluations_exist":!evaluations.is_empty(),"evaluation_count":evaluations.len(),
        "evaluation_arena_present":design.get("evaluations").is_some(),
        "evaluation_arena_is_array":design.get("evaluations").is_some_and(Value::is_array),
        "evaluation_keys":keys,"evaluation_keys_truncated":evaluations.len()>LIMIT})
}
