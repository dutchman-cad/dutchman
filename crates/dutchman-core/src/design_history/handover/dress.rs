//! Drafts, walls about a profile, and fillets with a changing radius.
//!
//! A wall and a changing radius extend steps that a reader already knows. A field added to
//! `extrude`, `revolve`, or `fillet` would be ignored by a reader written for the plain step, and
//! it would build the wrong shape. So each has a kind of its own (`thin_extrude`, `thin_revolve`,
//! `variable_fillet`), which such a reader takes as `unread`.

use std::borrow::Cow;

use serde_json::{json, Value};

use super::super::json::{kind, payload, rows, text};
use super::super::{ops, parameters, sketch::Sketches};
use super::geometry::{self, field3, number, P3};
use super::{picks, steps, Source};

/// The most stations a changing radius is read from.
const STATIONS: usize = 256;

/// Whether the design makes this step as a wall about its profile.
pub(super) fn is_thin(raw: &Value) -> bool {
    payload(raw)
        .pointer("/output/body/kind")
        .and_then(Value::as_str)
        == Some("thin")
}

/// An extrusion of a wall about its profile.
pub(super) fn thin_extrude(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    walled(
        source,
        "thin_extrude",
        steps::extrude(source, id, row, raw)?,
        raw,
    )
}

/// A revolve of a wall about its profile. The projection refuses it, so it is projected here.
pub(super) fn thin_revolve(source: &Source<'_>, id: &str, raw: &Value) -> Result<Value, String> {
    // What refuses the row for a reason other than its wall refuses it here as well.
    let feature = source.plan.features.get(id).ok_or("it is not stated")?;
    super::super::suppressed(feature)?;
    if let Some(reason) = source
        .plan
        .order
        .refusals
        .get(id)
        .cloned()
        .or_else(|| super::super::unsupported_envelope(feature))
    {
        return Err(reason);
    }
    let (normalized, _) = ops::without_no_effect_options(raw);
    let sketches = Sketches::new(source.design);
    let binder = parameters::Binder::new(source.design);
    let (row, _) = ops::thin_revolve(payload(&normalized), id, source.plan, &sketches, &binder)?;
    walled(
        source,
        "thin_revolve",
        steps::revolve(source, id, payload(&row), raw)?,
        raw,
    )
}

/// `step`, the plain extrusion or revolve, as a step of the given kind with its wall.
fn walled(source: &Source<'_>, name: &str, mut step: Value, raw: &Value) -> Result<Value, String> {
    let body = payload(raw)
        .pointer("/output/body")
        .ok_or("its wall is not stated")?;
    let curves = step
        .pointer("/profile/curves")
        .and_then(Value::as_array)
        .map(Vec::len);
    let wall = wall(source, body, curves)?;
    let fields = step.as_object_mut().ok_or("its step is not readable")?;
    fields.insert("kind".into(), json!(name));
    fields.insert("wall".into(), wall);
    Ok(step)
}

/// The thickness of a wall, where it lies, and how it ends. `curves` is how many curves its
/// profile has when the profile is a list of single curves.
fn wall(source: &Source<'_>, body: &Value, curves: Option<usize>) -> Result<Value, String> {
    if body.get("start").is_some_and(ops::stated) {
        return Err(
            "its wall is thicker on one side of its start than on the other, which \
            dutchman.history/1 has no description for yet"
                .to_owned(),
        );
    }
    let mm = |size: Option<&Value>| source.stated(size, "mm");
    let thickness = body
        .get("thickness")
        .ok_or("its wall thickness is not stated")?;
    let value = payload(thickness);
    let thickness = match kind(thickness) {
        Some("one_side") => {
            let side = match value.get("side").and_then(kind) {
                Some(side @ ("inside" | "outside")) => side,
                // Left and right need a direction to walk along, which one curve has.
                Some(side @ ("left" | "right")) if curves == Some(1) => side,
                Some("left" | "right") => {
                    return Err(
                        "its wall lies to the left or right of a profile that is not one curve, \
                        which dutchman.history/1 has no description for yet"
                            .to_owned(),
                    )
                }
                _ => return Err("which side of its profile the wall lies on is not stated".into()),
            };
            let mut one = json!({"kind": "one_side", "side": side,
                "thickness": mm(value.get("value"))?});
            // The design says left and right as seen against the sketch's normal, and not which
            // way along the profile to walk.
            if let (true, Some(fields)) = (matches!(side, "left" | "right"), one.as_object_mut()) {
                fields.insert("walk".into(), json!("not_stated"));
            }
            one
        }
        Some("symmetric") => json!({"kind": "both_sides", "total": mm(Some(value))?}),
        Some("offsets") => json!({"kind": "two_sides",
            "outside": mm(value.get("outside"))?, "inside": mm(value.get("inside"))?}),
        _ => return Err("its wall thickness is stated in a form that is not known".to_owned()),
    };
    let ends = match body.get("ends").filter(|ends| !ends.is_null()) {
        None => Value::Null,
        Some(ends) => match kind(ends) {
            Some("capped") => json!({"kind": "capped", "thickness": mm(ends.get("value"))?}),
            Some("merged") => json!({"kind": "merged"}),
            _ => return Err("how its wall ends is stated in a form that is not known".to_owned()),
        },
    };
    let corners = match body.get("corner_round").filter(|round| !round.is_null()) {
        None => Value::Null,
        Some(round) => match kind(round) {
            Some("sharp") => json!({"kind": "sharp"}),
            Some("round") => json!({"kind": "round", "radius": mm(round.get("value"))?}),
            _ => return Err("its wall corners are stated in a form that is not known".to_owned()),
        },
    };
    Ok(json!({"thickness": thickness, "ends": ends, "corners": corners}))
}

/// A draft: faces tilted about a neutral plane. `row` is the projected draft.
pub(super) fn draft(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    let angle = number(row, "angle").ok_or("its draft angle is not a number")?;
    let flipped = row
        .get("outward")
        .and_then(Value::as_bool)
        .ok_or("which way it is drafted is not stated")?;
    let faces = row
        .get("faces")
        .ok_or("the faces it drafts are not stated")?;
    let plane = row
        .pointer("/anchor/plane")
        .ok_or("its neutral plane is not stated")?;
    let neutral = picks::of_row(source, id, plane, "face");
    let [face] = neutral.as_slice() else {
        return Err("its neutral plane is not one face".to_owned());
    };
    let normal = face
        .pointer("/face/surface")
        .filter(|surface| text(surface, "kind") == Some("plane"))
        .and_then(|surface| field3(surface, "normal"))
        .ok_or("the plane of its neutral face is not stored")?;
    // The row's flag is the pull running against the face's outward normal, with the sign of the
    // angle folded in.
    let against = flipped != (angle < 0.0);
    let pull: P3 = if against {
        geometry::along([0.0; 3], normal, -1.0)
    } else {
        normal
    };
    let stated = payload(raw).pointer("/sets/0/angle/value");
    Ok(json!({"kind": "draft",
        "faces": picks::of_row(source, id, faces, "face"),
        "neutral": {"kind": "plane", "faces": neutral},
        "pull": pull,
        "angle": source.dimension(angle, "rad", stated)}))
}

/// A radius that changes along the edges of one set of a fillet. `edges` is the set's own edge
/// selection.
pub(super) fn variable_radius(
    source: &Source<'_>,
    id: &str,
    edges: Option<&Value>,
    size: &Value,
) -> Result<Value, String> {
    let stations = payload(size);
    let listed: Vec<&Value> = rows(stations, "points").collect();
    if listed.is_empty() || listed.len() > STATIONS {
        return Err("its radius stations are missing or exceed the limit".to_owned());
    }
    let stations_out = listed
        .into_iter()
        .map(|point| station(source, id, point))
        .collect::<Result<Vec<_>, _>>()?;
    let between = match stations.get("law").filter(|law| !law.is_null()) {
        None => "not_stated",
        Some(law) => match kind(law) {
            Some("linear") => "linear",
            Some("smooth") => "smooth",
            _ => return Err("how its radius changes between stations is not known".to_owned()),
        },
    };
    let (chain, spreads) = edges.map_or((Vec::new(), false), |edges| {
        picks::blend_edges(source, id, edges)
    });
    if spreads {
        return Err(
            "the edges its radius runs along are not all listed, so its chain has no known \
            start or order"
                .to_owned(),
        );
    }
    let start = match stations.get("chain_start").filter(|start| !start.is_null()) {
        Some(start) => chain_start(source, id, edges, start)?,
        None => {
            // The design starts at the first edge's start vertex in the edge's own direction. An
            // edge that runs against its curve starts at the other end here, so say the vertex.
            let first = chain.first().zip(edges).and_then(|(first, edges)| {
                let ends = stored_ends(source, id, edges, first)?;
                ends.against
                    .then_some(json!({"kind": "vertex", "at": ends.start}))
            });
            first.unwrap_or_else(|| json!({"kind": "first_edge_start"}))
        }
    };
    Ok(
        json!({"kind": "variable", "stations": stations_out, "between": between,
        "start": start}),
    )
}

/// The ends of a stored edge as the file's edge states them, and whether this edge, which runs from
/// its curve's `from` to its `to`, runs against them.
struct StoredEnds {
    /// The start vertex of the stored edge.
    start: P3,
    against: bool,
}

/// The stored shape before step `id` that `selection` reads.
fn input_state<'a>(source: &Source<'a>, id: &str, selection: &Value) -> Option<Cow<'a, Value>> {
    let at = selection.get("at");
    let pinned = at.and_then(|at| at.get("kind")).and_then(Value::as_str) == Some("pinned");
    let mut states = source.plan.input_topologies.iter().filter(|state| {
        text(state, "input_of") == Some(id)
            && if pinned {
                state.get("selection_at") == at
            } else {
                state.get("selection_at").is_none()
            }
    });
    let state = states.next().filter(|_| states.next().is_none())?;
    // Large lists are stored apart, shared between steps.
    Some(source.plan.whole(state))
}

/// What the stored edge behind `edge`, a pick of `selection`, says about its direction.
fn stored_ends(
    source: &Source<'_>,
    id: &str,
    selection: &Value,
    edge: &Value,
) -> Option<StoredEnds> {
    if text(edge, "known") != Some("stored") {
        return None;
    }
    let state = input_state(source, id, selection)?;
    let edge_id = text(edge, "id")?;
    let sample =
        rows(&state, "edge_geometry").find(|sample| text(sample, "edge") == Some(edge_id))?;
    // The file's start and end are the positions of the edge's start and end vertices.
    let (start, end) = (field3(sample, "start")?, field3(sample, "end")?);
    let shown = field3(edge.get("edge")?, "start")?;
    let apart = |a: P3, b: P3| {
        let between = geometry::along(a, b, -1.0);
        geometry::dot(between, between)
    };
    Some(StoredEnds {
        start,
        against: apart(shown, end) < apart(shown, start),
    })
}

/// One station: where it lies and the radius there.
fn station(source: &Source<'_>, id: &str, point: &Value) -> Result<Value, String> {
    let at = point.get("at").ok_or("a radius station has no position")?;
    if kind(at) != Some("parameter") {
        return Err(
            "a radius station at a constructed point has no description in dutchman.history/1 yet"
                .to_owned(),
        );
    }
    let at = payload(at);
    let fraction = fraction(source, at.get("fraction"))?;
    let along = at.get("along").ok_or("a radius station has no position")?;
    let place = match kind(along) {
        Some("chain") => json!({"along": "chain", "fraction": fraction}),
        Some("edge") => {
            // The selection is the `along` value itself: the edge's own fields sit beside `kind`.
            let (edges, _) = picks::blend_edges(source, id, along);
            let [edge] = edges.as_slice() else {
                return Err("a radius station is not on exactly one edge".to_owned());
            };
            // The design counts from the stored edge's start. The edge is handed over from its
            // curve's `from`, which is the stored edge's end when that runs against its curve.
            let against = stored_ends(source, id, along, edge).is_some_and(|ends| ends.against);
            let fraction = if against { 1.0 - fraction } else { fraction };
            json!({"along": "edge", "edge": edge, "fraction": fraction})
        }
        _ => return Err("where a radius station lies is not known".to_owned()),
    };
    Ok(json!({"at": place, "radius": source.stated(point.get("value"), "mm")?}))
}

/// A fraction of the chain or of one edge, from 0 to 1.
fn fraction(source: &Source<'_>, stated: Option<&Value>) -> Result<f64, String> {
    let stated = stated.ok_or("the position of a radius station is not stated")?;
    let value = match parameters::bound(source.design, stated)? {
        Some(bound) => bound.value,
        None => super::super::json::number(stated)?,
    };
    if (0.0..=1.0).contains(&value) {
        Ok(value)
    } else {
        Err("a radius station lies outside its edge or chain".to_owned())
    }
}

/// The vertex where the radius law starts, and where it is.
fn chain_start(
    source: &Source<'_>,
    id: &str,
    edges: Option<&Value>,
    start: &Value,
) -> Result<Value, String> {
    let vertex = ops::stated_vertex(start, edges)
        .ok_or("the vertex its radius law starts at is not completely known")?;
    let state = edges
        .and_then(|edges| input_state(source, id, edges))
        .ok_or("the file stores no shape from before this step")?;
    // The stored edges are in the model's frame, and each names the vertex at either end.
    let point = rows(&state, "edge_geometry").find_map(|sample| {
        let ends = sample.get("ends_vertices")?;
        let end = if text(ends, "start") == Some(vertex.as_str()) {
            "start"
        } else if text(ends, "end") == Some(vertex.as_str()) {
            "end"
        } else {
            return None;
        };
        field3(sample, end)
    });
    let point =
        point.ok_or("the stored shape does not place the vertex its radius law starts at")?;
    Ok(json!({"kind": "vertex", "at": point}))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use std::collections::BTreeMap;

    use cadmpeg_ir::CadIr;

    use super::super::super::tests::{
        blind, design_only, extrude, feature, feature_id, new_body, revolve, square_sketch,
    };
    use super::super::history;
    use super::*;
    use crate::Report;

    fn point(x: f64, y: f64, z: f64) -> Value {
        json!({"x": x, "y": y, "z": z})
    }

    fn literal(value: f64) -> Value {
        json!({"kind": "literal", "value": value})
    }

    /// A source with nothing but the shapes stored before steps.
    fn with_source<T>(states: Vec<Value>, test: impl FnOnce(&Source<'_>) -> T) -> T {
        let design = json!({});
        let mut plan = super::super::bare_plan();
        plan.input_topologies = states;
        let unmoved = |_: &str, _: &str| true;
        let values = BTreeMap::new();
        let source = Source {
            space: super::super::Space::default(),
            design: &design,
            plan: &plan,
            unmoved: &unmoved,
            sketches: BTreeMap::new(),
            curves: BTreeMap::new(),
            values: &values,
        };
        test(&source)
    }

    // Drafts.

    fn flat(surface: Value) -> Value {
        flat_as(surface, false)
    }

    fn flat_as(surface: Value, reversed: bool) -> Value {
        json!({"id": "f:design-input", "input_of": "f", "faces": ["face"], "bodies": ["body"],
            "edges": [], "edge_geometry": [],
            "face_geometry": [{"face": "face", "surface": surface, "reversed": reversed}],
            "face_owners": [{"face": "face", "body": "body"}]})
    }

    fn top() -> Value {
        json!({"kind": "plane", "origin": point(0.0, 0.0, 0.0), "normal": point(0.0, 0.0, 1.0)})
    }

    fn drafted(angle: f64, outward: bool) -> Value {
        let faces = json!({"kind": "historical", "value": {"state": "f:design-input",
            "faces": ["face"], "native": "design input faces"}});
        json!({"faces": faces, "angle": angle, "outward": outward,
            "anchor": {"kind": "neutral_plane", "plane": faces}})
    }

    fn drafts(states: Vec<Value>, row: &Value) -> Result<Value, String> {
        let raw = json!({"kind": "draft", "value": {"sets": [{"angle":
            {"kind": "one", "value": literal(row["angle"].as_f64().unwrap())}}]}});
        with_source(states, |source| draft(source, "f", row, &raw))
    }

    #[test]
    fn a_draft_says_its_faces_neutral_plane_pull_and_signed_angle() {
        let step = drafts(vec![flat(top())], &drafted(0.1, false)).unwrap();
        assert_eq!(step["kind"], "draft");
        assert_eq!(step["pull"], json!([0.0, 0.0, 1.0]));
        assert_eq!(step["angle"], json!({"value": 0.1, "unit": "rad"}));
        assert_eq!(step["faces"][0]["known"], "stored");
        assert_eq!(step["neutral"]["kind"], "plane");
        assert_eq!(
            step["neutral"]["faces"][0]["face"]["surface"]["kind"],
            "plane"
        );
    }

    #[test]
    fn a_draft_pull_follows_the_flag_and_the_sign_of_the_angle() {
        for (angle, outward, pull) in [
            (0.1, true, [0.0, 0.0, -1.0]),
            (-0.1, false, [0.0, 0.0, -1.0]),
            (-0.1, true, [0.0, 0.0, 1.0]),
        ] {
            let step = drafts(vec![flat(top())], &drafted(angle, outward)).unwrap();
            assert_eq!(step["pull"], json!(pull), "{angle} {outward}");
            assert_eq!(step["angle"]["value"], angle);
        }
    }

    #[test]
    fn a_draft_pull_is_measured_from_the_neutral_face_pointing_out_of_the_body() {
        // The stored plane's own normal points into the body, so the face's outward side is -z.
        for (angle, outward, pull) in [
            (0.1, false, [0.0, 0.0, -1.0]),
            (0.1, true, [0.0, 0.0, 1.0]),
            (-0.1, false, [0.0, 0.0, 1.0]),
        ] {
            let step = drafts(vec![flat_as(top(), true)], &drafted(angle, outward)).unwrap();
            assert_eq!(step["pull"], json!(pull), "{angle} {outward}");
        }
    }

    #[test]
    fn a_draft_without_a_stored_neutral_plane_is_refused() {
        let row = drafted(0.1, false);
        assert!(drafts(Vec::new(), &row).is_err());
        let unknown = flat(json!({"kind": "unknown"}));
        assert!(drafts(vec![unknown], &row)
            .unwrap_err()
            .contains("neutral face"));
    }

    // Fillets with a changing radius.

    fn edge_state() -> Value {
        json!({"id": "input", "input_of": "blend", "edges": ["edge"],
            "edge_geometry": [{"edge": "edge", "start": point(0.0, 0.0, 0.0),
                "end": point(10.0, 0.0, 0.0), "tangent": point(1.0, 0.0, 0.0),
                "interior": point(5.0, 0.0, 0.0), "curve_kind": "line", "faces": [],
                "ends_vertices": {"start": "v0", "end": "v1"}}]})
    }

    fn edges() -> Value {
        json!({"at": {"kind": "input"},
            "picks": {"kind": "named", "value": [{"target": {"kind": "edge", "value": "edge"}}]}})
    }

    fn along_chain(fraction: f64, radius: f64) -> Value {
        json!({"at": {"kind": "parameter", "value": {"along": {"kind": "chain"},
            "fraction": literal(fraction)}}, "value": literal(radius)})
    }

    fn changing(stations: &Value) -> Result<Value, String> {
        let size = json!({"kind": "variable", "value": stations});
        with_source(vec![edge_state()], |source| {
            variable_radius(source, "blend", Some(&edges()), &size)
        })
    }

    #[test]
    fn a_changing_radius_says_each_station_where_it_starts_and_how_it_runs() {
        let stations = json!({"points": [along_chain(0.0, 2.0), along_chain(1.0, 5.0)],
            "law": {"kind": "smooth"}});
        assert_eq!(
            changing(&stations).unwrap(),
            json!({"kind": "variable", "between": "smooth",
                "start": {"kind": "first_edge_start"},
                "stations": [
                    {"at": {"along": "chain", "fraction": 0.0},
                        "radius": {"value": 2.0, "unit": "mm"}},
                    {"at": {"along": "chain", "fraction": 1.0},
                        "radius": {"value": 5.0, "unit": "mm"}}]})
        );
    }

    #[test]
    fn a_changing_radius_names_the_vertex_it_starts_at_and_where_it_is() {
        let mut stations = json!({"points": [along_chain(0.0, 2.0), along_chain(1.0, 5.0)]});
        let vertex = |id: &str| {
            json!({"at": {"kind": "input"}, "picks": {"kind": "named",
                "value": [{"target": {"kind": "vertex", "value": id}}]}})
        };
        stations["chain_start"] = vertex("v1");
        let size = changing(&stations).unwrap();
        assert_eq!(
            size["start"],
            json!({"kind": "vertex", "at": [10.0, 0.0, 0.0]})
        );
        assert_eq!(size["between"], "not_stated");
        stations["chain_start"] = vertex("elsewhere");
        assert!(changing(&stations).is_err());
    }

    #[test]
    fn a_station_on_one_edge_names_the_edge() {
        let mut along = edges();
        along["kind"] = json!("edge");
        let at = json!({"kind": "parameter", "value": {"along": along,
            "fraction": literal(0.5)}});
        let stations = json!({"points": [{"at": at, "value": literal(3.0)}]});
        let size = changing(&stations).unwrap();
        assert_eq!(size["stations"][0]["at"]["along"], "edge");
        assert_eq!(size["stations"][0]["at"]["fraction"], 0.5);
        assert_eq!(size["stations"][0]["at"]["edge"]["known"], "stored");
    }

    /// A half circle whose stored edge runs from its curve's end to its start.
    fn reversed_arc_state() -> Value {
        json!({"id": "input", "input_of": "blend", "edges": ["arc"],
            "edge_geometry": [{"edge": "arc", "start": point(-5.0, 0.0, 0.0),
                "end": point(5.0, 0.0, 0.0), "tangent": point(1.0, 0.0, 0.0),
                "interior": point(0.0, 5.0, 0.0), "curve_kind": "circle", "faces": [],
                "ends_vertices": {"start": "v0", "end": "v1"},
                "carrier": {"curve": {"kind": "circle", "center": point(0.0, 0.0, 0.0),
                    "axis": point(0.0, 0.0, 1.0), "ref_direction": point(1.0, 0.0, 0.0),
                    "radius": 5.0}, "range": [0.0, std::f64::consts::PI]}}]})
    }

    fn arc_edges() -> Value {
        json!({"at": {"kind": "input"},
            "picks": {"kind": "named", "value": [{"target": {"kind": "edge", "value": "arc"}}]}})
    }

    #[test]
    fn an_edge_that_runs_against_its_curve_counts_from_the_stored_edges_start() {
        let mut along = arc_edges();
        along["kind"] = json!("edge");
        let at = json!({"kind": "parameter", "value": {"along": along,
            "fraction": literal(0.25)}});
        let stations = json!({"points": [{"at": at, "value": literal(3.0)}]});
        let size = json!({"kind": "variable", "value": stations});
        let size = with_source(vec![reversed_arc_state()], |source| {
            variable_radius(source, "blend", Some(&arc_edges()), &size)
        })
        .unwrap();
        // The edge is handed over from the curve's start, which is the stored edge's end.
        let edge = &size["stations"][0]["at"]["edge"]["edge"];
        assert_eq!(edge["start"], json!([5.0, 0.0, 0.0]));
        assert_eq!(size["stations"][0]["at"]["fraction"], 0.75);
        // So does the start of the chain: the vertex says which end it is.
        assert_eq!(
            size["start"],
            json!({"kind": "vertex", "at": [-5.0, 0.0, 0.0]})
        );
    }

    #[test]
    fn a_chain_that_spreads_along_tangent_edges_is_refused() {
        let spreading = json!({"at": {"kind": "input"}, "picks": {"kind": "rule", "value": {
            "terms": [{"rule": {"kind": "explicit"}, "propagation": {"kind": "connected"},
                "seeds": [{"target": {"kind": "edge", "value": "edge"}}]}],
            "excluded": []}}});
        let size = json!({"kind": "variable", "value": {"points": [along_chain(0.5, 1.0)]}});
        let refused = with_source(vec![edge_state()], |source| {
            variable_radius(source, "blend", Some(&spreading), &size)
        });
        assert!(refused.unwrap_err().contains("not all listed"));
    }

    #[test]
    fn a_changing_radius_it_cannot_describe_is_refused() {
        let point_station = json!({"at": {"kind": "point", "value": {}}, "value": literal(1.0)});
        let lost = json!({"at": along_chain(0.5, 1.0)["at"]});
        for stations in [
            json!({"points": []}),
            json!({"points": [point_station]}),
            json!({"points": [lost]}),
            json!({"points": [along_chain(1.5, 1.0)]}),
            json!({"points": [along_chain(0.5, 1.0)], "law": {"kind": "native", "value": "x"}}),
        ] {
            assert!(changing(&stations).is_err(), "{stations}");
        }
    }

    // Walls about a profile.

    fn wall_of(body: &Value, curves: Option<usize>) -> Result<Value, String> {
        with_source(Vec::new(), |source| wall(source, body, curves))
    }

    #[test]
    fn a_wall_says_its_thickness_side_ends_and_corners() {
        let one = json!({"kind": "thin", "thickness": {"kind": "one_side",
            "value": {"value": literal(1.5), "side": {"kind": "outside"}}},
            "ends": {"kind": "capped", "value": literal(0.5)},
            "corner_round": {"kind": "round", "value": literal(0.25)}});
        assert_eq!(
            wall_of(&one, None).unwrap(),
            json!({"thickness": {"kind": "one_side", "side": "outside",
                "thickness": {"value": 1.5, "unit": "mm"}},
                "ends": {"kind": "capped", "thickness": {"value": 0.5, "unit": "mm"}},
                "corners": {"kind": "round", "radius": {"value": 0.25, "unit": "mm"}}})
        );
        let both =
            json!({"kind": "thin", "thickness": {"kind": "symmetric", "value": literal(2.0)}});
        let both = wall_of(&both, None).unwrap();
        assert_eq!(
            both["thickness"],
            json!({"kind": "both_sides", "total": {"value": 2.0, "unit": "mm"}})
        );
        assert_eq!(both["ends"], Value::Null);
        assert_eq!(both["corners"], Value::Null);
        let two = json!({"kind": "thin", "thickness": {"kind": "offsets",
            "value": {"outside": literal(1.0), "inside": literal(0.5)}},
            "ends": {"kind": "merged"}, "corner_round": {"kind": "sharp"}});
        let two = wall_of(&two, None).unwrap();
        assert_eq!(two["thickness"]["kind"], "two_sides");
        assert_eq!(two["thickness"]["inside"]["value"], 0.5);
        assert_eq!(two["ends"], json!({"kind": "merged"}));
        assert_eq!(two["corners"], json!({"kind": "sharp"}));
    }

    #[test]
    fn a_wall_it_cannot_describe_is_refused() {
        let side = |side: Value| {
            json!({"kind": "thin", "thickness": {"kind": "one_side",
                "value": {"value": literal(1.0), "side": side}}})
        };
        assert!(wall_of(&side(json!({"kind": "left"})), None).is_err());
        assert!(wall_of(&side(json!({"kind": "left"})), Some(2)).is_err());
        let left = wall_of(&side(json!({"kind": "left"})), Some(1)).unwrap();
        // The design doesn't say which way along the curve left is seen.
        assert_eq!(left["thickness"]["walk"], "not_stated");
        let inside = wall_of(&side(json!({"kind": "inside"})), Some(1)).unwrap();
        assert!(inside["thickness"].get("walk").is_none());
        assert!(wall_of(&side(json!({"kind": "native", "value": "x"})), Some(1)).is_err());
        let mut uneven = side(json!({"kind": "inside"}));
        uneven["start"] = json!({"kind": "symmetric", "value": literal(1.0)});
        assert!(wall_of(&uneven, None).is_err());
        let native = json!({"kind": "thin", "thickness": {"kind": "native", "value": "x"}});
        assert!(wall_of(&native, None).is_err());
        let half = json!({"kind": "thin", "thickness": {"kind": "offsets",
            "value": {"outside": literal(1.0)}}});
        assert!(wall_of(&half, None).is_err());
    }

    // Whole histories.

    fn thin(mut operation: Value, entities: &[u32], side: &str) -> Value {
        let picks: Vec<Value> = entities
            .iter()
            .map(|k| {
                json!({"target": {"kind": "sketch_entity",
                    "value": format!("test:design:sketch-entity#1{k}")}})
            })
            .collect();
        operation["value"]["output"]["body"] = json!({"kind": "thin", "thickness":
            {"kind": "one_side", "value": {"value": literal(1.0), "side": {"kind": side}}}});
        operation["value"]["profile"] =
            json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": picks}});
        operation
    }

    fn step_of(ir: &CadIr) -> Value {
        let document = history(ir, "test", "design", &Report::default());
        document["steps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|step| step["id"] == feature_id(1))
            .unwrap()
            .clone()
    }

    fn one_step(operation: Value) -> Value {
        let ir = design_only(
            vec![feature(1, "Step", operation)],
            vec![square_sketch(1, 1)],
            None,
        );
        step_of(&ir)["operation"].clone()
    }

    #[test]
    fn a_thin_extrusion_is_its_own_kind_with_the_plain_extrusion_inside() {
        // The square's lines close no stated boundary, so a solid extrusion of it stays unread.
        let plain = one_step(extrude(1, Some(blind(5.0)), new_body()));
        assert!(plain.get("wall").is_none());
        let walled = one_step(thin(
            extrude(1, Some(blind(5.0)), new_body()),
            &[0],
            "inside",
        ));
        assert_eq!(walled["kind"], "thin_extrude", "{walled}");
        assert_eq!(walled["wall"]["thickness"]["side"], "inside");
        assert_eq!(walled["profile"]["kind"], "curves");
        assert_eq!(
            walled["first"],
            json!({"kind": "distance", "distance": {"value": 5.0, "unit": "mm"}}),
            "{walled}"
        );
        assert_eq!(walled["effect"]["result"], "new_body", "{walled}");
    }

    #[test]
    fn a_thin_revolve_is_its_own_kind_with_the_plain_revolve_inside() {
        let turn = std::f64::consts::TAU;
        let walled = one_step(thin(revolve(1, blind(turn)), &[0], "outside"));
        assert_eq!(walled["kind"], "thin_revolve", "{walled}");
        assert_eq!(walled["wall"]["thickness"]["side"], "outside");
        assert_eq!(walled["profile"]["kind"], "curves");
        assert!(walled["axis"]["direction"].is_array(), "{walled}");
    }

    #[test]
    fn a_wall_beside_several_curves_says_why_it_is_unread() {
        let step = one_step(thin(
            extrude(1, Some(blind(5.0)), new_body()),
            &[0, 1],
            "left",
        ));
        assert_eq!(step["kind"], "unread");
        assert!(step["reason"].as_str().unwrap().contains("left or right"));
    }

    #[test]
    fn a_stored_shape_with_shared_lists_still_places_the_radius() {
        let mut plan = super::super::bare_plan();
        let mut state = edge_state();
        plan.parts.share(&mut state);
        plan.input_topologies = vec![state];
        let design = json!({});
        let unmoved = |_: &str, _: &str| true;
        let values = BTreeMap::new();
        let source = Source {
            space: super::super::Space::default(),
            design: &design,
            plan: &plan,
            unmoved: &unmoved,
            sketches: BTreeMap::new(),
            curves: BTreeMap::new(),
            values: &values,
        };
        let vertex = json!({"at": {"kind": "input"}, "picks": {"kind": "named",
            "value": [{"target": {"kind": "vertex", "value": "v1"}}]}});
        let size = json!({"kind": "variable", "value": {"chain_start": vertex,
            "points": [along_chain(0.0, 2.0), along_chain(1.0, 5.0)]}});
        let out = variable_radius(&source, "blend", Some(&edges()), &size).unwrap();
        assert_eq!(
            out["start"],
            json!({"kind": "vertex", "at": [10.0, 0.0, 0.0]})
        );
    }
}
