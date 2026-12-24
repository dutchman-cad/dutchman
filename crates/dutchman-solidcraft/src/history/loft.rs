//! Lofts, as SolidCraft loft features.
//!
//! A loft through sketch profiles maps when SolidCraft builds the same shape from it: open,
//! with no degree limit, through two to fifty sections (several may be profiles of one
//! sketch), guided by at most two rails of sketch curves or one-curve whole sketches (not by
//! a centerline). A ruled loft maps without rails: through two sections SolidCraft's loft is
//! ruled too, and a solid one through more becomes one two-section loft per pair of
//! neighboring sections, each combined with the last. A surface loft becomes a SolidCraft
//! surface loft (walls only, a new surface body). A first or last section of a solid loft that
//! is a point (a position or a vertex) becomes a sketch holding that point, written just
//! before the loft, since SolidCraft takes a loft's point end as a sketch point. A loft of a
//! thin wall takes two closed section sketches written just before it (`thin_loft`). Edge and
//! face simplification after the loft changes no shape and is left to SolidCraft.

use serde_json::{json, Value};

use super::extrude::{body_names, first_body, operation};
use super::profile::{profile, profile_count};
use super::sketch::v3;
use super::sketch::{Mapped, Shape};
use super::sweep::curves;
use super::{name, Context};

/// Why a loft through an open section is refused: SolidCraft lofts closed profiles only.
const OPEN_SECTION: &str =
    "its loft section is an open curve chain; lofts through open curves are not \
    supported yet";

/// Why a loft over a spline written as exact pieces is refused: a loft runs its surface
/// through each section's edges, so more edges would make another surface (and can stall
/// SolidCraft), even though each piece is exact.
const SPLIT: &str = "lofts through a spline written as exact pieces are not mapped yet: the \
pieces would change the lofted surface";

/// Why a loft section that takes several of a sketch's loops is refused: the source's loft can
/// fill the outer loop where the loops read as a ring, so neither reading is proven.
const SEVERAL_LOOPS: &str = "a loft section that takes several loops of its sketch is not mapped \
yet: whether the inner loops are holes in the lofted shape is not known";

/// How many of its sketch's loops a section selects, when it selects whole loops by kind
/// (the whole sketch, or a list of its profiles). Other selections name their regions.
fn loops_selected(section: &Value, ctx: &Context) -> usize {
    let section = super::profile::planar(section);
    let value = section.get("value");
    match section.get("kind").and_then(Value::as_str) {
        Some("sketch") => value.and_then(Value::as_str).map_or(0, |sketch| {
            // Other consumers' region picks need not list every whole-sketch
            // loop. Complete line rings can add a refusal, not a new selection.
            let entities = super::profile::sketch_entities(ctx, sketch);
            let recovered = super::infer::line_rings::recover(&entities)
                .and_then(|row| row.get("profiles").and_then(Value::as_array).map(Vec::len))
                .unwrap_or(0);
            profile_count(ctx, sketch).max(recovered)
        }),
        Some("sketch_profiles") => value
            .and_then(|value| value.get("profiles"))
            .and_then(Value::as_array)
            .map_or(0, Vec::len),
        _ => 0,
    }
}

/// Whether the curves of a section's sketch show holes that its `profiles` leave out. Curves that
/// can hold one without showing where mark the loft, which then needs the source's bodies as
/// proof.
fn profile_shows_holes(
    reference: &Value,
    sketch: &str,
    profiles: &mut Value,
    ctx: &mut Context,
) -> bool {
    let stated = profiles.clone();
    super::profile::keep_holes(Some(reference), sketch, profiles, ctx);
    *profiles != stated
}

/// Whether `sketch` carries a spline split into exact pieces, among the curves `ids` when given.
fn split_spline(sketch: &Mapped, ids: Option<&[&str]>) -> bool {
    sketch.shapes.values().any(|shape| match shape {
        Shape::Curve(curve) if !curve.pieces.is_empty() => ids.is_none_or(|ids| {
            curve
                .pieces
                .iter()
                .any(|piece| ids.contains(&piece.id.as_str()))
        }),
        _ => false,
    })
}

/// Maps a loft feature whose operation is `definition`, appending any apex sketches
/// to `preceding` only once the complete loft has mapped.
pub(crate) fn map(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
    preceding: &mut Vec<Value>,
) -> Result<Value, String> {
    let guidance = definition.get("guidance").unwrap_or(&Value::Null);
    let guides = match guidance.get("kind").and_then(Value::as_str) {
        None => &[][..],
        Some("guides") => guidance
            .get("value")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice),
        Some("centerline") => return Err("lofts along a centerline are not mapped yet".to_owned()),
        Some(_) => return Err("its guidance is malformed".to_owned()),
    };
    if guides.len() > 2 {
        return Err("lofts along more than two guide rails are not mapped yet".to_owned());
    }
    let rails = guides
        .iter()
        .map(|guide| {
            curves(Some(guide), ctx, "guide rail")
                .map(|(sketch, curves)| json!({"sketch": sketch, "curves": curves}))
        })
        .collect::<Result<Vec<_>, _>>()?;
    for rail in &rails {
        let feature = rail.get("sketch").and_then(Value::as_u64);
        let ids: Vec<&str> = rail
            .get("curves")
            .and_then(Value::as_array)
            .map(|ids| ids.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if ctx
            .sketches
            .values()
            .filter(|mapped| Some(mapped.feature) == feature)
            .any(|mapped| split_spline(mapped, Some(&ids)))
        {
            return Err(SPLIT.to_owned());
        }
    }
    let flag = |key: &str, default: bool| {
        definition
            .get(key)
            .and_then(Value::as_bool)
            .unwrap_or(default)
    };
    if flag("closed", false) {
        return Err("closed lofts are not mapped yet".to_owned());
    }
    let surface = !flag("solid", true);
    let ruled = flag("ruled", false);
    if definition.get("max_degree").is_some_and(|d| !d.is_null()) {
        return Err("lofts with a degree limit are not mapped yet".to_owned());
    }

    let sources = definition
        .get("sections")
        .and_then(Value::as_array)
        .ok_or("its sections are malformed")?;
    if !(2..=50).contains(&sources.len()) {
        return Err("a loft needs between two and fifty sections".to_owned());
    }
    // SolidCraft rules a loft between two sections and runs one smooth surface through
    // three or more, so a longer ruled loft is written as a loft per pair of neighbors.
    let segmented = ruled && sources.len() > 2;
    if segmented && surface {
        return Err(
            "ruled surface lofts through more than two sections are not mapped yet: \
                    the pieces would be separate surface bodies"
                .to_owned(),
        );
    }
    if ruled && !rails.is_empty() {
        return Err("ruled lofts along guide rails are not mapped yet".to_owned());
    }
    let mut sections = Vec::with_capacity(sources.len());
    let mut apex_sketches = Vec::new();
    let wall = definition.get("wall").filter(|wall| !wall.is_null());
    if let Some(wall) = wall {
        if surface || !rails.is_empty() {
            return Err(
                "a thin loft that is a surface or follows guide rails is not supported yet"
                    .to_owned(),
            );
        }
        (apex_sketches, sections) =
            super::thin_loft::sections(feature, sources, wall, ctx, preceding)?;
    }
    // Keep CADIR section order, including when it opposes sketch creation order.
    // Do not sort by sketch id: correspondence along the loft depends on this order.
    let plain = if wall.is_some() {
        &[][..]
    } else {
        sources.as_slice()
    };
    for (index, section) in plain.iter().enumerate() {
        let section = section
            .get("value")
            .ok_or("its loft section has no value")?;
        if matches!(
            section.get("kind").and_then(Value::as_str),
            Some("point" | "native_point" | "vertex")
        ) {
            if surface {
                return Err("surface lofts to a point are not mapped yet".to_owned());
            }
            if index != 0 && index + 1 != sources.len() {
                return Err("lofts with an interior point section are not mapped yet".to_owned());
            }
            let position = match section.get("kind").and_then(Value::as_str) {
                Some("point") => v3(section.get("value")),
                Some("vertex") => section
                    .get("value")
                    .and_then(Value::as_str)
                    .and_then(|id| ctx.row("vertices", id))
                    .and_then(|vertex| vertex.get("point"))
                    .and_then(Value::as_str)
                    .and_then(|id| ctx.row("points", id))
                    .and_then(|point| v3(point.get("position"))),
                _ => {
                    return Err(
                        "lofts that close to an unresolved point are not mapped yet".to_owned()
                    )
                }
            }
            .ok_or("a loft point section has no resolved position")?;
            let id = ctx.id();
            let apex_name = ctx.unique_name(
                &json!({"name": format!("Loft apex {id}")}),
                preceding.iter(),
            );
            apex_sketches.push(json!({
                "id": id,
                "name": apex_name,
                "type": "sketch",
                "suppressed": false,
                "plane": {"type": "custom", "plane": {
                    "origin": position,
                    "x_dir": [1.0, 0.0, 0.0],
                    "y_dir": [0.0, 1.0, 0.0],
                }},
                "sketch": {
                    "points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true}],
                    "curves": [],
                    "constraints": [],
                },
            }));
            sections.push(json!({"sketch": id, "point": "origin", "profiles": {"type": "all"}}));
            continue;
        }
        if loops_selected(section, ctx) > 1 {
            return Err(SEVERAL_LOOPS.to_owned());
        }
        // A section of open curves (a surface loft through arcs, say) is no profile, and
        // SolidCraft's loft takes closed profiles only.
        if super::profile::open_chains(Some(section), ctx)?.is_some() {
            return Err(OPEN_SECTION.to_owned());
        }
        // A face of the model as it was earlier is a section through the sketch of its
        // boundary; the replay proves that face exists, and which side the sketch faces
        // does not change the lofted shape.
        let reference = super::profile::planar(section);
        if reference.get("kind").and_then(Value::as_str) == Some("native") {
            return Err("its loft section is a native profile: cadmpeg has not supplied a resolved boundary or point; this profile is not supported yet".to_owned());
        }
        let (sketch_id, mut profiles) =
            if reference.get("kind").and_then(Value::as_str) == Some("historical_faces") {
                super::face_profile::map(
                    feature,
                    reference.get("value").unwrap_or(&Value::Null),
                    ctx,
                    Some(index),
                )?
            } else {
                let picked = profile(Some(section), ctx)?;
                super::profile::settled(Some(section), &picked.1, ctx)?;
                picked
            };
        // A loop the sketch doesn't state is one of several all the same.
        if !surface && profile_shows_holes(reference, &sketch_id, &mut profiles, ctx) {
            return Err(SEVERAL_LOOPS.to_owned());
        }
        let sketch = ctx
            .sketches
            .get(&sketch_id)
            .ok_or("a section's sketch is not an earlier mapped sketch")?;
        if split_spline(sketch, None) {
            return Err(SPLIT.to_owned());
        }
        if reference.get("kind").and_then(Value::as_str) == Some("sketch_entities")
            && profiles
                .get("loops")
                .and_then(Value::as_array)
                .is_some_and(|loops| loops.len() > 1)
        {
            return Err(SEVERAL_LOOPS.to_owned());
        }
        sections.push(json!({"sketch": sketch.feature, "profiles": profiles}));
    }
    // Explicit boundaries carry holes in deterministic profile order. SolidCraft pairs
    // inner loops by that order; a point end has no holes to pair.
    let hole_counts = sections
        .iter()
        .map(|section| {
            section
                .pointer("/profiles/profiles")
                .and_then(Value::as_array)
                .map(|profiles| {
                    profiles
                        .iter()
                        .map(|profile| {
                            profile
                                .get("holes")
                                .and_then(Value::as_array)
                                .map_or(0, Vec::len)
                        })
                        .sum::<usize>()
                })
                .unwrap_or(0)
        })
        .collect::<Vec<_>>();
    if hole_counts.iter().any(|count| *count > 0) {
        if hole_counts
            .iter()
            .any(|count| Some(count) != hole_counts.first())
        {
            return Err("loft sections with mismatched hole counts are not supported yet".into());
        }
        if sections.iter().any(|section| {
            section
                .pointer("/profiles/profiles")
                .and_then(Value::as_array)
                .is_none_or(|profiles| profiles.len() != 1)
        }) {
            return Err("loft holes across several material regions are not supported yet".into());
        }
        let minimum = crate::SolidCraftVersion::V0_69_0;
        if ctx.target_version < minimum {
            return Err(format!("loft sections with holes need SolidCraft {minimum} or newer (target SolidCraft {})", ctx.target_version));
        }
    }
    // A surface loft is a sheet of its own; SolidCraft makes it a new surface body.
    let operation = if surface {
        "new_body"
    } else {
        first_body(operation(definition.get("op"))?, ctx)
    };
    if segmented {
        match operation {
            "join" | "cut" => {}
            // The later pieces join whatever they touch: only this loft's own body is there.
            "new_body" if !ctx.builds => {}
            "new_body" => {
                return Err(
                    "a ruled loft through more than two sections that starts a new \
                            body beside earlier ones is not mapped yet: its pieces could join \
                            them"
                        .to_owned(),
                )
            }
            _ => {
                return Err(
                    "ruled lofts through more than two sections that intersect are not \
                            mapped yet"
                        .to_owned(),
                )
            }
        }
    }
    let body_names = body_names(feature, ctx, operation);

    let id = ctx.id();
    ctx.builds = true;
    let mut out = json!({
        "id": id,
        "name": name(feature).map(str::to_owned).unwrap_or_else(|| format!("Loft{id}")),
        "type": if surface { "surface_loft" } else { "loft" },
        "suppressed": false,
        "sections": sections,
        "operation": operation,
    });
    if let Some(fields) = out.as_object_mut() {
        if surface {
            fields.remove("operation");
        }
        if !rails.is_empty() {
            fields.insert("rails".to_owned(), json!(rails));
        }
        if let Some(names) = body_names {
            fields.insert("body_names".to_owned(), json!(names));
        }
    }
    // The wall's thickness is laid out in the section planes; the rebuilt body must confirm it.
    ctx.native_loft_replay_required |= wall.is_some()
        || definition.get("native_option_names").is_some()
        || definition.get("unstated_body").is_some();
    preceding.extend(apex_sketches);
    if segmented {
        return Ok(segments(feature, out, ctx, preceding));
    }
    Ok(out)
}

/// Writes the ruled loft `whole` as one loft per pair of neighboring sections. The pieces
/// before the last go to `preceding`; the last is returned under the feature's own name.
/// A later pattern or mirror of the source loft repeats every piece.
fn segments(
    feature: &Value,
    mut whole: Value,
    ctx: &mut Context,
    preceding: &mut Vec<Value>,
) -> Value {
    let sections = whole
        .get("sections")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let base = whole
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Loft")
        .to_owned();
    let later = if whole.get("operation").and_then(Value::as_str) == Some("cut") {
        "cut"
    } else {
        "join"
    };
    let pieces = sections.len().saturating_sub(1);
    let mut names = Vec::with_capacity(pieces);
    for (index, pair) in sections
        .windows(2)
        .take(pieces.saturating_sub(1))
        .enumerate()
    {
        let mut piece = whole.clone();
        if let Some(fields) = piece.as_object_mut() {
            fields.insert("id".to_owned(), json!(ctx.id()));
            fields.insert(
                "name".to_owned(),
                json!(format!("{base} segment {}", index + 1)),
            );
            fields.insert("sections".to_owned(), json!(pair));
            if index > 0 {
                fields.insert("operation".to_owned(), json!(later));
                fields.remove("body_names");
            }
        }
        let unique = ctx.unique_name(&piece, preceding.iter());
        if let Some(fields) = piece.as_object_mut() {
            fields.insert("name".to_owned(), json!(unique));
        }
        names.push(unique);
        preceding.push(piece);
    }
    if let Some(fields) = whole.as_object_mut() {
        fields.insert(
            "sections".to_owned(),
            json!(sections.get(pieces.saturating_sub(1)..).unwrap_or_default()),
        );
        fields.insert("operation".to_owned(), json!(later));
        fields.remove("body_names");
    }
    names.push(ctx.unique_name(&whole, preceding.iter()));
    if let Some(id) = feature.get("id").and_then(Value::as_str) {
        ctx.pattern_features.insert(id.to_owned(), names);
    }
    whole
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::super::sketch::{Curve, Mapped, Shape};

    fn curve(id: &str, pieces: Vec<Curve>) -> Curve {
        Curve {
            pieces,
            index: 0,
            id: id.to_owned(),
            kind: "spline",
            start: None,
            end: None,
            center: None,
        }
    }

    fn sketch(shapes: Vec<(&str, Curve)>) -> Mapped {
        Mapped {
            feature: 7,
            normal: [0.0, 0.0, 1.0],
            origin: [0.0; 3],
            x_dir: [1.0, 0.0, 0.0],
            y_dir: [0.0, 1.0, 0.0],
            point_displacement: 0.0,
            points: Vec::new(),
            shapes: shapes
                .into_iter()
                .map(|(id, c)| (id.to_owned(), Shape::Curve(c)))
                .collect::<BTreeMap<_, _>>(),
        }
    }

    #[test]
    fn whole_sections_count_loops_missing_from_the_profile_table() {
        use serde_json::json;
        let mut entities = Vec::new();
        for offset in [0.0, 3.0] {
            let points = [
                [offset, 0.0],
                [offset + 1.0, 0.0],
                [offset + 1.0, 1.0],
                [offset, 1.0],
            ];
            for i in 0..4 {
                let a = points[i];
                let b = points[(i + 1) % 4];
                entities.push(
                    json!({"id":format!("line-{offset}-{i}"),"sketch":"s","geometry":{
                    "kind":"line","start":{"u":a[0],"v":a[1]},"end":{"u":b[0],"v":b[1]}}}),
                );
            }
        }
        let mut model = json!({"sketches":[{"id":"s","profiles":[[]]}],"sketch_entities":entities});
        let whole = json!({"kind":"sketch","value":"s"});
        let single = json!({"kind":"sketch_profiles","value":{"sketch":"s","profiles":[0]}});
        assert_eq!(
            super::loops_selected(&whole, &super::Context::new(&model)),
            2
        );
        assert_eq!(
            super::loops_selected(&single, &super::Context::new(&model)),
            1
        );
        model["sketch_entities"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"open","sketch":"s",
            "geometry":{"kind":"line","start":{"u":10.0,"v":0.0},"end":{"u":11.0,"v":0.0}}}));
        assert_eq!(
            super::loops_selected(&whole, &super::Context::new(&model)),
            1
        );
        model["sketch_entities"][8]["construction"] = json!(true);
        assert_eq!(
            super::loops_selected(&whole, &super::Context::new(&model)),
            2
        );
    }

    #[test]
    fn a_loft_section_or_rail_through_a_split_spline_is_found() {
        let split = curve("s1", vec![curve("s1", vec![]), curve("s2", vec![])]);
        let mapped = sketch(vec![("whole", split), ("line", curve("l1", vec![]))]);
        assert!(super::split_spline(&mapped, None));
        assert!(super::split_spline(&mapped, Some(&["s2"])));
        assert!(!super::split_spline(&mapped, Some(&["l1"])));
        let plain = sketch(vec![("one", curve("s1", vec![]))]);
        assert!(!super::split_spline(&plain, None));
    }
}
