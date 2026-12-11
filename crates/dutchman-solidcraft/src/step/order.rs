//! Conservative ordering of decoded coedge uses before STEP planning.
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// What [`repair`] did to the loops of one model.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Repair {
    /// Loops whose coedge order or senses were changed to run vertex to vertex.
    pub(super) reordered: usize,
    /// Loops of two or more coedges with an edge that states no end vertices. Their
    /// endpoints would come from evaluating the edge's curve over the coedge's parameter
    /// range, which is not done here, so their order is left as decoded.
    pub(super) endpoints_unstated: usize,
}

/// Repair only uniquely connected closed rings; leave ambiguous junctions untouched.
pub(super) fn repair(wire: &mut Value) -> Option<Repair> {
    let geometry = wire.get_mut("geometry")?;
    let rows = |key: &str| -> Option<BTreeMap<String, Value>> {
        Some(
            geometry
                .get(key)?
                .as_array()?
                .iter()
                .filter_map(|row| Some((row.get("id")?.as_str()?.to_owned(), row.clone())))
                .collect(),
        )
    };
    let vertices = rows("vertices").unwrap_or_default();
    let points = rows("points").unwrap_or_default();
    // Exact coincident positions also join independently stated vertices. Never
    // snap nearby points: that could close an intentional gap.
    let mut positions = BTreeMap::new();
    let mut canonical = BTreeMap::new();
    for (id, vertex) in &vertices {
        if let Some(position) = vertex
            .get("point")
            .and_then(Value::as_str)
            .and_then(|id| points.get(id))
            .and_then(|point| point.get("position"))
        {
            let representative = positions.entry(position.to_string()).or_insert(id.clone());
            canonical.insert(id.clone(), representative.clone());
        }
    }
    let edges = rows("edges")?;
    let coedges = rows("coedges")?;
    let mut changes = BTreeMap::new();
    let mut count = 0;
    let mut endpoints_unstated = 0;
    for lp in geometry.get_mut("loops")?.as_array_mut()? {
        let Some(ids) = lp
            .pointer_mut("/boundary/coedges")
            .and_then(Value::as_array_mut)
        else {
            continue;
        };
        if ids.len() < 2 || ids.len() > 4096 {
            continue;
        }
        let uses: Option<Vec<_>> = ids
            .iter()
            .map(|id| {
                let id = id.as_str()?;
                let coedge = coedges.get(id)?;
                let edge = edges.get(coedge.get("edge")?.as_str()?)?;
                let a = edge.pointer("/ends/start")?.as_str()?;
                let b = edge.pointer("/ends/end")?.as_str()?;
                let a = canonical.get(a).map_or(a, String::as_str);
                let b = canonical.get(b).map_or(b, String::as_str);
                let reversed = coedge.get("sense")?.as_str()? == "reversed";
                Some((
                    id.to_owned(),
                    if reversed { b } else { a },
                    if reversed { a } else { b },
                    reversed,
                ))
            })
            .collect();
        let Some(uses) = uses else {
            let lacks_ends = |id: &Value| {
                id.as_str()
                    .and_then(|id| coedges.get(id))
                    .and_then(|coedge| edges.get(coedge.get("edge")?.as_str()?))
                    .is_some_and(|edge| edge.pointer("/ends/start").is_none())
            };
            if ids.iter().any(lacks_ends) {
                endpoints_unstated += 1;
            }
            continue;
        };
        let Some(first) = uses.first() else { continue };
        let mut used = BTreeSet::from([first.0.clone()]);
        let mut ordered = vec![Value::String(first.0.clone())];
        let mut flips = Vec::new();
        let mut end = first.2;
        while ordered.len() < uses.len() {
            let mut candidates = uses
                .iter()
                .filter(|u| !used.contains(&u.0) && (u.1 == end || u.2 == end));
            let Some(next) = candidates.next() else { break };
            if candidates.next().is_some() || next.1 == next.2 {
                break;
            }
            let flip = next.1 != end;
            end = if flip { next.1 } else { next.2 };
            used.insert(next.0.clone());
            ordered.push(Value::String(next.0.clone()));
            if flip {
                flips.push((next.0.clone(), !next.3));
            }
        }
        if ordered.len() != ids.len() || end != first.1 {
            continue;
        }
        if ordered != *ids || !flips.is_empty() {
            *ids = ordered;
            changes.extend(flips);
            count += 1;
        }
    }
    for row in geometry.get_mut("coedges")?.as_array_mut()? {
        if let Some(reversed) = row
            .get("id")
            .and_then(Value::as_str)
            .and_then(|id| changes.get(id))
        {
            if let Some(sense) = row.get_mut("sense") {
                *sense = Value::String(if *reversed { "reversed" } else { "forward" }.into());
            }
        }
    }
    Some(Repair {
        reordered: count,
        endpoints_unstated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn disconnected_ring_is_unchanged() {
        let mut wire = json!({"geometry": {
            "edges": [
                {"id":"a","ends":{"start":"0","end":"1"}},
                {"id":"b","ends":{"start":"2","end":"3"}}],
            "coedges": [
                {"id":"a","edge":"a","sense":"forward"},
                {"id":"b","edge":"b","sense":"forward"}],
            "loops":[{"boundary":{"coedges":["a","b"]}}]}});
        let before = wire.clone();
        assert_eq!(repair(&mut wire).map(|r| r.reordered), Some(0));
        assert_eq!(wire, before);
    }

    #[test]
    fn shuffled_and_reversed_ring_is_closed_without_dropping_uses() {
        let mut wire = json!({"geometry": {
            "edges": [
                {"id":"a","ends":{"start":"0","end":"1"}},
                {"id":"b","ends":{"start":"2","end":"1"}},
                {"id":"c","ends":{"start":"2","end":"0"}}],
            "coedges": [
                {"id":"a","edge":"a","sense":"forward"},
                {"id":"b","edge":"b","sense":"forward"},
                {"id":"c","edge":"c","sense":"forward"}],
            "loops":[{"boundary":{"coedges":["a","c","b"]}}]}});
        assert_eq!(repair(&mut wire).map(|r| r.reordered), Some(1));
        assert_eq!(
            wire.pointer("/geometry/loops/0/boundary/coedges"),
            Some(&json!(["a", "b", "c"]))
        );
        assert_eq!(
            wire.pointer("/geometry/coedges/1/sense"),
            Some(&json!("reversed"))
        );
        assert_eq!(repair(&mut wire).map(|r| r.reordered), Some(0));
    }

    #[test]
    fn a_loop_with_an_edge_that_states_no_vertices_is_counted_and_left_alone() {
        let mut wire = json!({"geometry": {
            "edges": [
                {"id":"a","ends":{"start":"0","end":"1"}},
                {"id":"b"},
                {"id":"c","ends":{"start":"2","end":"0"}}],
            "coedges": [
                {"id":"a","edge":"a","sense":"forward"},
                {"id":"b","edge":"b","sense":"forward"},
                {"id":"c","edge":"c","sense":"forward"}],
            "loops":[{"boundary":{"coedges":["a","c","b"]}},
                     {"boundary":{"coedges":["b"]}}]}});
        let before = wire.clone();
        let done = repair(&mut wire).unwrap();
        assert_eq!(
            done,
            Repair {
                reordered: 0,
                endpoints_unstated: 1
            }
        );
        assert_eq!(wire, before);
    }
}
