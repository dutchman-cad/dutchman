//! Read-only diagnostics for decoded face bounds; never reorder export topology.
use cadmpeg_ir::document::Topology;
use std::collections::HashMap;

/// Count multi-coedge loops whose edges do not state end vertices.
pub(super) fn endpoints_unstated(shapes: &Topology) -> usize {
    let edges: HashMap<_, _> = shapes
        .edges
        .iter()
        .map(|row| (row.id.as_str(), row))
        .collect();
    let coedges: HashMap<_, _> = shapes
        .coedges
        .iter()
        .map(|row| (row.id.as_str(), row))
        .collect();
    shapes
        .loops
        .iter()
        .filter(|row| {
            let ids = row.coedges();
            (2..=4096).contains(&ids.len())
                && ids.iter().any(|id| {
                    coedges
                        .get(id.as_str())
                        .and_then(|row| edges.get(row.edge.as_str()))
                        .is_some_and(|edge| edge.ends.is_none())
                })
        })
        .count()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    use cadmpeg_ir::ids::{CoedgeId, EdgeId, FaceId, LoopId, VertexId};
    use cadmpeg_ir::topology::{
        Coedge, Edge, EdgeCarrier, EdgeEnds, Loop, LoopBoundary, LoopRing, Sense,
    };

    fn edge(key: &str, ends: Option<[&str; 2]>) -> Edge {
        let vertex = |key: &str| VertexId::mint(format!("test:model:vertex#{key}")).unwrap();
        Edge {
            id: EdgeId::mint(format!("test:model:edge#{key}")).unwrap(),
            carrier: EdgeCarrier::Free,
            ends: ends.map(|[start, end]| EdgeEnds::new(vertex(start), vertex(end))),
            tolerance: None,
        }
    }

    fn coedge_id(key: &str) -> CoedgeId {
        CoedgeId::mint(format!("test:model:coedge#{key}")).unwrap()
    }

    /// The coedge of the edge with the same key.
    fn coedge(key: &str) -> Coedge {
        Coedge {
            id: coedge_id(key),
            owner_loop: LoopId::mint("test:model:loop#0").unwrap(),
            edge: EdgeId::mint(format!("test:model:edge#{key}")).unwrap(),
            radial_next: coedge_id(key),
            sense: Sense::Forward,
            pcurves: Vec::new(),
            use_curve: None,
        }
    }

    fn ring(key: usize, coedges: &[&str]) -> Loop {
        let coedges = coedges.iter().map(|key| coedge_id(key)).collect();
        Loop {
            id: LoopId::mint(format!("test:model:loop#{key}")).unwrap(),
            face: FaceId::mint("test:model:face#0").unwrap(),
            boundary: LoopBoundary::Ring(LoopRing::new(coedges, Vec::new()).unwrap()),
        }
    }
    #[test]
    fn a_loop_with_an_edge_that_states_no_vertices_is_counted() {
        let mut shapes = Topology {
            edges: vec![
                edge("a", Some(["0", "1"])),
                edge("b", None),
                edge("c", Some(["2", "0"])),
            ],
            coedges: ["a", "b", "c"].map(coedge).to_vec(),
            // A closed edge alone is a whole bound, and one that names no known coedge says nothing.
            loops: vec![
                ring(0, &["a", "c", "b"]),
                ring(1, &["b"]),
                ring(2, &["a", "c"]),
                ring(3, &["a", "none"]),
            ],
            ..Topology::default()
        };
        assert_eq!(endpoints_unstated(&shapes), 1);
        shapes.edges.retain(|edge| edge.ends.is_some());
        assert_eq!(endpoints_unstated(&shapes), 0);
    }
}
