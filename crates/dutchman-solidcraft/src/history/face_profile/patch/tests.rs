#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;

fn half() -> Patch {
    Patch {
        face: "wall".to_owned(),
        origin: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        radius: 9.0,
        low: 0.0,
        high: 26.0,
        from: [1.0, 0.0, 0.0],
        turn: TAU / 2.0,
    }
}

/// The wall of a rebuilt half disc on the side of `y`, and the edges around it.
fn rebuilt(y: f64) -> Replay {
    let edge = |start: V3, mid: V3, end: V3, length: f64| ReplayedEdge {
        start,
        end,
        mid,
        length,
        name: "wall|other".to_owned(),
        index: None,
        circle: None,
    };
    let arc = |z: f64| edge([9.0, 0.0, z], [0.0, 9.0 * y, z], [-9.0, 0.0, z], TAU * 4.5);
    let side = |x: f64| edge([x, 0.0, 0.0], [x, 0.0, 13.0], [x, 0.0, 26.0], 26.0);
    let wall = ReplayedFace {
        name: "wall".to_owned(),
        area: TAU * 4.5 * 26.0,
        normal: None,
        cylinder: Some(crate::verify::ReplayedCylinder {
            origin: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            radius: 9.0,
        }),
        point: [0.0, 9.0 * y, 13.0],
    };
    Replay {
        bodies: vec![(
            "Body".to_owned(),
            vec![arc(0.0), arc(26.0), side(9.0), side(-9.0)],
        )],
        faces: vec![vec![wall]],
    }
}

#[test]
fn a_part_of_a_cylinder_is_found_by_its_whole_boundary() {
    let proof = half().proof([0.0, 9.0, 13.0]);
    assert!(prove(&proof, &rebuilt(1.0)).is_ok());
    // The other half has the same corners, area and cylinder.
    assert!(prove(&proof, &rebuilt(-1.0)).is_err());
    let mut open = rebuilt(1.0);
    open.bodies[0].1.pop();
    assert!(prove(&proof, &open).is_err());
}

#[test]
fn a_boundary_with_known_arcs_gives_the_same_part() {
    let rows: Vec<Value> = half()
        .boundary()
        .edges
        .iter()
        .enumerate()
        .map(|(n, edge)| {
            let (start, end) = edge.ends();
            let (mid, along) = match edge {
                Edge::Arc { mid, .. } => (*mid, [1.0, 0.0, 0.0]),
                _ => (scale(add(start, end), 0.5), [0.0, 0.0, 1.0]),
            };
            let at = |p: V3| json!({"x": p[0], "y": p[1], "z": p[2]});
            json!({"edge": format!("e{n}"), "faces": ["wall"], "start": at(start),
                "end": at(end), "interior": at(mid), "tangent": at(along)})
        })
        .collect();
    let model = json!({"feature_input_topologies": [{"id": "state", "input_of": "extrude",
        "faces": ["wall"], "edge_geometry": rows}]});
    let ctx = Context::testing(&model);
    let value = json!({"state": "state", "faces": ["wall"]});
    let part = Patch::part(&json!({"id": "extrude"}), &value, &ctx).unwrap();
    assert!(norm(sub(part.at(part.turn / 2.0, part.low), [0.0, 9.0, 0.0])) < 1e-6);
    assert!((part.turn - TAU / 2.0).abs() < 1e-6 && !part.whole());
}
