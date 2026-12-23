//! Read-only diagnostics for decoded face bounds; never reorder export topology.
use serde_json::Value;
use std::collections::BTreeMap;

/// The JSON [`endpoints_unstated`] reads: the edges, coedges and loops alone. The surfaces and
/// curves of a large part are most of its JSON, and the STEP plan is held at the same time.
pub(super) fn stated_rows(
    geometry: &cadmpeg_ir::document::Topology,
) -> Result<Value, serde_json::Error> {
    Ok(Value::Object(serde_json::Map::from_iter([
        ("edges".to_owned(), serde_json::to_value(&geometry.edges)?),
        (
            "coedges".to_owned(),
            serde_json::to_value(&geometry.coedges)?,
        ),
        ("loops".to_owned(), serde_json::to_value(&geometry.loops)?),
    ])))
}

/// Count multi-coedge loops whose edges do not state end vertices.
pub(super) fn endpoints_unstated(geometry: &Value) -> Option<usize> {
    let rows = |key: &str| -> Option<BTreeMap<&str, &Value>> {
        Some(
            geometry
                .get(key)?
                .as_array()?
                .iter()
                .filter_map(|row| Some((row.get("id")?.as_str()?, row)))
                .collect(),
        )
    };
    let edges = rows("edges")?;
    let coedges = rows("coedges")?;
    Some(
        geometry
            .get("loops")?
            .as_array()?
            .iter()
            .filter(|lp| {
                let Some(ids) = lp.pointer("/boundary/coedges").and_then(Value::as_array) else {
                    return false;
                };
                (2..=4096).contains(&ids.len())
                    && ids.iter().any(|id| {
                        id.as_str()
                            .and_then(|id| coedges.get(id))
                            .and_then(|coedge| edges.get(coedge.get("edge")?.as_str()?))
                            .is_some_and(|edge| edge.pointer("/ends/start").is_none())
                    })
            })
            .count(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_rows_read_are_those_of_the_whole_geometry() {
        let geometry = &crate::testing::cube().ir.geometry.clone();
        let whole = serde_json::to_value(geometry).unwrap();
        let rows = stated_rows(geometry).unwrap();
        assert_eq!(rows.as_object().unwrap().len(), 3);
        // The whole geometry states its rows in id order.
        let by_id = |rows: &Value| -> BTreeMap<String, Value> {
            let rows = rows.as_array().unwrap().iter();
            rows.map(|row| (row["id"].to_string(), row.clone()))
                .collect()
        };
        for arena in ["edges", "coedges", "loops"] {
            assert_eq!(by_id(&rows[arena]), by_id(&whole[arena]), "{arena}");
        }
        assert_eq!(endpoints_unstated(&rows), endpoints_unstated(&whole));
        assert!(endpoints_unstated(&rows).is_some());
    }

    #[test]
    fn a_loop_with_an_edge_that_states_no_vertices_is_counted_and_left_alone() {
        let geometry = json!({
            "edges": [
                {"id":"a","ends":{"start":"0","end":"1"}},
                {"id":"b"},
                {"id":"c","ends":{"start":"2","end":"0"}}],
            "coedges": [
                {"id":"a","edge":"a","sense":"forward"},
                {"id":"b","edge":"b","sense":"forward"},
                {"id":"c","edge":"c","sense":"forward"}],
            "loops":[{"boundary":{"coedges":["a","c","b"]}},
                     {"boundary":{"coedges":["b"]}}]});
        let before = geometry.clone();
        let done = endpoints_unstated(&geometry).unwrap();
        assert_eq!(done, 1);
        assert_eq!(geometry, before);
    }
}
