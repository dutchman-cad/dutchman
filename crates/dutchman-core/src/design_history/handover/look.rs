//! How the final bodies look and what they are made of: color, material, and visibility.
//!
//! The colors come from the same records the SolidCraft writer reads, by the same rule: a stated
//! appearance wins over the color stored with the body or face, and faces that all have one color
//! give it to a body without an appearance of its own.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::physics::PhysicsTarget;
use cadmpeg_ir::topology::{Color, Face, Sense};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use serde_json::{json, Map, Value};

use super::super::json::text;
use super::{geometry, picks};
use crate::input_edges::{sample_in, Records};
use crate::{AppearanceLoss, Report, Severity};

/// The most edges sampled to find points on faces with a color of their own.
const MAX_EDGES: usize = 2_000;

/// Kilograms per cubic millimeter to grams per cubic centimeter.
const GRAMS_PER_CM3: f64 = 1e6;

/// Red, green, blue, and opacity.
type Rgba = [f64; 4];

fn rgba(color: Color) -> Rgba {
    [color.r(), color.g(), color.b(), color.a()]
}

fn color_row([r, g, b, opacity]: Rgba) -> Value {
    json!({"rgb": [r, g, b], "opacity": opacity})
}

/// Adds `color`, `face_colors`, `material`, and `visible` to the rows of `bodies`, and reports
/// what is stated and can't be tied to a body or a face.
pub(super) fn add(ir: &CadIr, bodies: &mut Value, report: &mut Report) {
    let colors = Colors::new(ir, report);
    let shape = Shape::new(ir);
    let (materials, untied) = tied_materials(ir);
    for reason in untied {
        report.push(Severity::Degraded, "material", reason);
    }
    let mut used = BTreeSet::new();
    let mut sampled = 0;
    for row in bodies.as_array_mut().into_iter().flatten() {
        let Some(body) = text(row, "id").and_then(|id| {
            ir.geometry
                .bodies
                .iter()
                .find(|body| body.id.as_str() == id)
        }) else {
            continue;
        };
        let Some(fields) = row.as_object_mut() else {
            continue;
        };
        let id = body.id.as_str();
        if let Some(visible) = body.visible {
            fields.insert("visible".into(), json!(visible));
        }
        if let Some(material) = materials.get(id) {
            fields.insert("material".into(), material.clone());
        }
        let mut own = colors.of(id, body.color, &mut used, report);
        let faces = shape.faces.get(id).map_or(&[][..], Vec::as_slice);
        let painted: Vec<(&Face, Option<Rgba>)> = faces
            .iter()
            .map(|face| {
                let color = colors.of(face.id.as_str(), face.color, &mut used, report);
                (*face, color)
            })
            .collect();
        if !colors.bound.contains_key(id) {
            let first = painted.first().and_then(|(_, color)| *color);
            if first.is_some() && painted.iter().all(|(_, color)| *color == first) {
                own = first;
            }
        }
        if let Some(color) = own {
            fields.insert("color".into(), color_row(color));
        }
        let mut rows = Vec::new();
        let mut unnamed = 0_usize;
        for (face, color) in painted {
            let Some(color) = color.filter(|color| Some(*color) != own) else {
                continue;
            };
            match shape.face(face, id, body.transform, &mut sampled) {
                Some(face) => rows.push(json!({"face": face, "color": color_row(color)})),
                None => unnamed += 1,
            }
        }
        if !rows.is_empty() {
            fields.insert("face_colors".into(), json!(rows));
        }
        if unnamed > 0 {
            report.push_appearance(
                AppearanceLoss::FacePickMissed,
                format!(
                    "left out the own color of {unnamed} face(s) of body {id}: we can't tell which part of the final shape has it"
                ),
            );
        }
    }
    for asset in &ir.model.appearances {
        if used.contains(asset.id.as_str())
            && !(asset.textures.is_empty() && asset.properties.is_empty())
        {
            report.push_appearance(
                AppearanceLoss::Other,
                format!(
                    "the appearance {} also states textures or surface properties; only its color and opacity are handed over",
                    asset.name.as_deref().unwrap_or(asset.id.as_str())
                ),
            );
        }
    }
}

/// The colors the design states, by what they are stated for.
struct Colors<'a> {
    /// The appearances bound to each body or face.
    bound: BTreeMap<&'a str, BTreeSet<&'a str>>,
    /// The color of each appearance, when it has one.
    assets: BTreeMap<&'a str, Option<Rgba>>,
}

impl<'a> Colors<'a> {
    fn new(ir: &'a CadIr, report: &mut Report) -> Self {
        let ids: BTreeSet<&str> = ir
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.as_str())
            .chain(ir.geometry.faces.iter().map(|face| face.id.as_str()))
            .collect();
        let mut bound: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for binding in &ir.model.appearance_bindings {
            let target = match &binding.target.entity {
                AppearanceTarget::Body(id) => Some(id.as_str()),
                AppearanceTarget::Face(id) => Some(id.as_str()),
                _ => None,
            };
            let (cause, why) = if binding.target.state.is_some() {
                (AppearanceLoss::Other, "it is stated for an earlier shape")
            } else if binding.target.path.is_some() {
                (
                    AppearanceLoss::Other,
                    "it is stated for one placed instance only",
                )
            } else {
                match target {
                    None => (
                        AppearanceLoss::Other,
                        "it is stated for something other than a body or a face",
                    ),
                    Some(id) if !ids.contains(id) => (
                        AppearanceLoss::TargetAbsent,
                        "what it is stated for is not in the final shape",
                    ),
                    Some(id) => {
                        bound
                            .entry(id)
                            .or_default()
                            .insert(binding.appearance.as_str());
                        continue;
                    }
                }
            };
            report.push_appearance(
                cause,
                format!("the color {} is left out: {why}", binding.id),
            );
        }
        Self {
            bound,
            assets: ir
                .model
                .appearances
                .iter()
                .map(|asset| (asset.id.as_str(), asset.base_color.map(rgba)))
                .collect(),
        }
    }

    /// The color of a body or face. `stored` is the one kept with it, which an appearance hides.
    fn of(
        &self,
        id: &str,
        stored: Option<Color>,
        used: &mut BTreeSet<&'a str>,
        report: &mut Report,
    ) -> Option<Rgba> {
        let Some(bound) = self.bound.get(id) else {
            return stored.map(rgba);
        };
        let mut names = bound.iter().copied();
        let (Some(asset), None) = (names.next(), names.next()) else {
            report.push_appearance(
                AppearanceLoss::Other,
                format!("the file states several colors for {id}, so none is handed over"),
            );
            return None;
        };
        let color = self.assets.get(asset).copied().flatten();
        if color.is_none() {
            report.push_appearance(
                AppearanceLoss::Other,
                format!("the appearance of {id} states no color we can read"),
            );
        } else {
            used.insert(asset);
        }
        color
    }
}

/// The final shape, indexed the way faces are looked up here.
struct Shape<'a> {
    /// The faces of each body.
    faces: BTreeMap<&'a str, Vec<&'a Face>>,
    face_ids: BTreeMap<&'a str, &'a Face>,
    surfaces: BTreeMap<&'a str, &'a Surface>,
    face_edges: BTreeMap<&'a str, BTreeSet<&'a str>>,
    edge_faces: BTreeMap<&'a str, BTreeSet<&'a str>>,
    records: Records<'a>,
}

impl<'a> Shape<'a> {
    fn new(ir: &'a CadIr) -> Self {
        let shape = &ir.geometry;
        let regions: BTreeMap<&str, &str> = shape
            .regions
            .iter()
            .map(|region| (region.id.as_str(), region.body.as_str()))
            .collect();
        let shells: BTreeMap<&str, &str> = shape
            .shells
            .iter()
            .filter_map(|shell| Some((shell.id.as_str(), *regions.get(shell.region.as_str())?)))
            .collect();
        let mut faces: BTreeMap<&str, Vec<&Face>> = BTreeMap::new();
        for face in &shape.faces {
            if let Some(body) = shells.get(face.shell.as_str()) {
                faces.entry(*body).or_default().push(face);
            }
        }
        let loops: BTreeMap<&str, &str> = shape
            .loops
            .iter()
            .map(|ring| (ring.id.as_str(), ring.face.as_str()))
            .collect();
        let mut face_edges: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        let mut edge_faces: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for coedge in &shape.coedges {
            if let Some(face) = loops.get(coedge.owner_loop.as_str()) {
                let edge = coedge.edge.as_str();
                face_edges.entry(*face).or_default().insert(edge);
                edge_faces.entry(edge).or_default().insert(*face);
            }
        }
        Self {
            records: Records::new(shape),
            faces,
            face_ids: shape
                .faces
                .iter()
                .map(|face| (face.id.as_str(), face))
                .collect(),
            surfaces: shape
                .surfaces
                .iter()
                .map(|surface| (surface.id.as_str(), surface))
                .collect(),
            face_edges,
            edge_faces,
        }
    }

    /// A face as picked faces are written: its surface and a point on it, in the model. `None`
    /// when that doesn't tell it from every other face of the body.
    fn face(
        &self,
        face: &Face,
        body: &str,
        moved: Option<Transform>,
        sampled: &mut usize,
    ) -> Option<Value> {
        let id = face.id.as_str();
        // A face with a part of its border missing has no inside we could be sure of.
        face.loops.boundary()?;
        let surface = self.placed_surface(face, moved)?;
        if text(&surface, "kind") == Some("unread") {
            return None;
        }
        let edges = self.face_edges.get(id)?;
        *sampled = sampled.saturating_add(edges.len());
        if *sampled > MAX_EDGES {
            return None;
        }
        let samples: Vec<(&str, Value)> = edges
            .iter()
            .map(|edge| Some((*edge, sample_in(&self.records, edge, body)?)))
            .collect::<Option<_>>()?;
        let inside = (text(&surface, "kind") == Some("plane"))
            .then(|| {
                let samples: Vec<&Value> = samples.iter().map(|(_, sample)| sample).collect();
                picks::inside_flat(&surface, &samples)
            })
            .flatten();
        let (point, place) = match inside {
            Some(point) => (point, "inside"),
            None => {
                // A point on an edge lies on both faces beside it, so their surfaces must differ.
                let (_, sample) = samples.iter().find(|(edge, _)| {
                    self.edge_faces
                        .get(edge)
                        .into_iter()
                        .flatten()
                        .all(|beside| {
                            *beside == id
                                || self
                                    .face_ids
                                    .get(beside)
                                    .and_then(|face| self.placed_surface(face, moved))
                                    .is_some_and(|other| {
                                        ["kind", "radius"]
                                            .iter()
                                            .any(|key| other.get(key) != surface.get(key))
                                    })
                        })
                })?;
                (geometry::field3(sample, "interior")?, "border")
            }
        };
        let mut out = Map::new();
        out.insert("id".into(), json!(id));
        out.insert("body".into(), json!(body));
        out.insert("surface".into(), surface);
        out.insert("point".into(), json!(point));
        out.insert("point_on".into(), json!(place));
        Some(Value::Object(out))
    }

    /// The surface of a face, moved to where its body is.
    fn placed_surface(&self, face: &Face, moved: Option<Transform>) -> Option<Value> {
        let surface = self
            .surfaces
            .get(face.surface.as_str())?
            .geometry
            .solved()?;
        let row = match moved {
            Some(moved) => serde_json::to_value(cadmpeg_ir::geometry::placement::placed_surface(
                moved, surface,
            )?),
            None => serde_json::to_value(surface),
        }
        .ok()?;
        Some(geometry::surface(
            &row,
            matches!(face.sense, Sense::Reversed),
        ))
    }
}

/// The material of each body by the body's id: its `name`, and its `density` in g/cm3.
pub fn materials(ir: &CadIr) -> BTreeMap<String, Value> {
    tied_materials(ir).0
}

/// [`materials`], and what is stated and can't be tied to a body.
fn tied_materials(ir: &CadIr) -> (BTreeMap<String, Value>, Vec<String>) {
    let mut untied = Vec::new();
    // What is stated for a body itself wins over what is stated for its whole component.
    let mut near: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    let mut far: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for stated in &ir.model.mass_properties {
        let material = stated.material.as_ref().and_then(|id| {
            ir.model
                .physical_materials
                .iter()
                .find(|material| material.id == *id)
        });
        let mut row = Map::new();
        if let Some(name) = material
            .and_then(|material| material.name.as_deref())
            .filter(|name| !name.is_empty())
        {
            row.insert("name".into(), json!(name));
        }
        if let Some(density) = stated
            .density
            .or_else(|| material.and_then(|material| material.density))
        {
            row.insert("density".into(), json!(density.get() * GRAMS_PER_CM3));
        }
        if row.is_empty() {
            continue;
        }
        let label = row.get("name").and_then(Value::as_str).map_or_else(
            || "a density".to_owned(),
            |name| format!("the material {name}"),
        );
        let row = Value::Object(row);
        let why = if stated.target.state.is_some() {
            "it is stated for an earlier shape"
        } else if stated.target.path.is_some() {
            "it is stated for one placed instance only"
        } else {
            match &stated.target.entity {
                PhysicsTarget::Body { body } => {
                    near.entry(body.as_str()).or_default().push(row);
                    continue;
                }
                PhysicsTarget::Definition { definition } => {
                    let bodies: Vec<&str> = ir
                        .model
                        .product_definitions
                        .iter()
                        .filter(|component| component.id == *definition)
                        .flat_map(|component| component.bodies.iter().map(|body| body.as_str()))
                        .collect();
                    for body in &bodies {
                        far.entry(*body).or_default().push(row.clone());
                    }
                    if !bodies.is_empty() {
                        continue;
                    }
                    "it is stated for a component that lists no bodies of its own"
                }
                PhysicsTarget::Occurrence { .. } => "it is stated for one placed instance only",
            }
        };
        untied.push(format!("{label} is left out: {why}"));
    }
    let mut out = BTreeMap::new();
    let bodies: BTreeSet<&str> = near.keys().chain(far.keys()).copied().collect();
    for body in bodies {
        let Some((first, rest)) = near
            .get(body)
            .or_else(|| far.get(body))
            .and_then(|rows| rows.split_first())
        else {
            continue;
        };
        if rest.iter().all(|row| row == first) {
            out.insert(body.to_owned(), first.clone());
        } else {
            untied.push(format!(
                "the file states several materials for body {body}, so none is handed over"
            ));
        }
    }
    (out, untied)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::Format;
    use std::path::Path;

    fn cube() -> CadIr {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/synthetic_cube.ipt");
        let model = crate::read(Format::InventorPart, &path, &mut Report::default()).unwrap();
        let mut ir: CadIr = (*model.ir).clone();
        // Only what a test states itself.
        ir.model.appearances.clear();
        ir.model.appearance_bindings.clear();
        ir.model.mass_properties.clear();
        ir.model.physical_materials.clear();
        for face in &mut ir.geometry.faces {
            face.color = None;
        }
        for body in &mut ir.geometry.bodies {
            body.color = None;
            body.visible = None;
        }
        ir
    }

    fn red() -> Option<Color> {
        Color::new(1.0, 0.0, 0.0, 1.0)
    }

    fn blue() -> Option<Color> {
        Color::new(0.0, 0.0, 1.0, 0.5)
    }

    /// The first body's row, and what was reported.
    fn looked(ir: &CadIr) -> (Value, Vec<String>) {
        let mut rows = json!([{"id": ir.geometry.bodies[0].id.as_str()}]);
        let mut report = Report::default();
        add(ir, &mut rows, &mut report);
        let said = report
            .losses()
            .iter()
            .map(|loss| loss.detail.clone())
            .collect();
        (rows[0].clone(), said)
    }

    fn bind(ir: &mut CadIr, target: Value, assets: &[(&str, Value)]) {
        let rows: Vec<Value> = assets
            .iter()
            .map(|(id, color)| {
                let mut row = json!({"id": format!("synthetic:test:appearance#{id}"),
                    "properties": {}, "textures": []});
                if !color.is_null() {
                    row["base_color"] = color.clone();
                }
                row
            })
            .collect();
        ir.model.appearances = serde_json::from_value(json!(rows)).unwrap();
        let rows: Vec<Value> = assets
            .iter()
            .map(|(id, _)| {
                json!({"id": format!("synthetic:test:appearance-binding#{id}"),
                    "target": target, "channels": {},
                    "appearance": format!("synthetic:test:appearance#{id}")})
            })
            .collect();
        ir.model.appearance_bindings = serde_json::from_value(json!(rows)).unwrap();
    }

    fn weigh(ir: &mut CadIr, target: Value, density: Value) {
        ir.model.physical_materials = serde_json::from_value(json!([
            {"id": "synthetic:test:physical-material#steel", "name": "Steel", "density": 7.85e-6}
        ]))
        .unwrap();
        let mut row = json!({"id": "synthetic:test:mass#1", "target": {"entity": target},
            "material": "synthetic:test:physical-material#steel"});
        if !density.is_null() {
            row["density"] = density;
        }
        ir.model.mass_properties = serde_json::from_value(json!([row])).unwrap();
    }

    #[test]
    fn a_body_that_states_nothing_has_no_look() {
        let ir = cube();
        let (row, said) = looked(&ir);
        assert_eq!(row, json!({"id": ir.geometry.bodies[0].id.as_str()}));
        assert!(said.is_empty(), "{said:?}");
    }

    #[test]
    fn an_appearance_wins_over_the_stored_color() {
        let mut ir = cube();
        ir.geometry.bodies[0].color = blue();
        ir.geometry.bodies[0].visible = Some(false);
        let (row, _) = looked(&ir);
        assert_eq!(
            row["color"],
            json!({"rgb": [0.0, 0.0, 1.0], "opacity": 0.5})
        );
        assert_eq!(row["visible"], json!(false));
        let target = json!({"entity": {"kind": "body", "value": ir.geometry.bodies[0].id}});
        let color = json!({"r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0});
        bind(&mut ir, target.clone(), &[("red", color.clone())]);
        let (row, said) = looked(&ir);
        assert_eq!(
            row["color"],
            json!({"rgb": [1.0, 0.0, 0.0], "opacity": 1.0})
        );
        assert!(said.is_empty(), "{said:?}");
        // Two appearances for one body: neither is taken, nor the stored color they hide.
        bind(
            &mut ir,
            target.clone(),
            &[("red", color.clone()), ("other", color)],
        );
        let (row, said) = looked(&ir);
        assert!(row.get("color").is_none(), "{row}");
        assert!(said[0].contains("several colors"), "{said:?}");
        bind(&mut ir, target, &[("plain", Value::Null)]);
        let (row, said) = looked(&ir);
        assert!(row.get("color").is_none(), "{row}");
        assert!(said[0].contains("no color we can read"), "{said:?}");
    }

    #[test]
    fn a_color_without_a_body_is_a_note() {
        let mut ir = cube();
        let color = json!({"r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0});
        let gone = json!({"entity": {"kind": "body", "value": "synthetic:test:body#gone"}});
        bind(&mut ir, gone, &[("red", color)]);
        let (row, said) = looked(&ir);
        assert!(row.get("color").is_none(), "{row}");
        assert!(said[0].contains("not in the final shape"), "{said:?}");
    }

    #[test]
    fn a_face_with_its_own_color_is_named_by_its_plane_and_a_point_inside_it() {
        let mut ir = cube();
        ir.geometry.bodies[0].color = blue();
        ir.geometry.faces[0].color = red();
        // The same color as the body's is no color of its own.
        ir.geometry.faces[1].color = blue();
        let (row, said) = looked(&ir);
        assert!(said.is_empty(), "{said:?}");
        assert_eq!(row["color"]["opacity"], json!(0.5));
        let faces = row["face_colors"].as_array().unwrap();
        assert_eq!(faces.len(), 1);
        assert_eq!(faces[0]["color"]["rgb"], json!([1.0, 0.0, 0.0]));
        let face = &faces[0]["face"];
        assert_eq!(face["id"], json!(ir.geometry.faces[0].id.as_str()));
        assert_eq!(face["surface"]["kind"], "plane");
        assert_eq!(face["point_on"], "inside");
        // The point is on the plane.
        let at = |value: &Value, axis: usize| value[axis].as_f64().unwrap();
        let off: f64 = (0..3)
            .map(|axis| {
                (at(&face["point"], axis) - at(&face["surface"]["origin"], axis))
                    * at(&face["surface"]["normal"], axis)
            })
            .sum();
        assert!(off.abs() < 1e-9, "{face}");
    }

    #[test]
    fn a_moved_body_has_its_faces_where_it_is() {
        let mut ir = cube();
        ir.geometry.faces[0].color = red();
        let (still, _) = looked(&ir);
        ir.geometry.bodies[0].transform = Transform::affine([
            [1.0, 0.0, 0.0, 100.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ]);
        let (moved, _) = looked(&ir);
        let x = |row: &Value| row["face_colors"][0]["face"]["point"][0].as_f64().unwrap();
        assert!((x(&moved) - x(&still) - 100.0).abs() < 1e-9, "{moved}");
        assert_eq!(moved["face_colors"][0]["face"]["surface"]["kind"], "plane");
    }

    #[test]
    fn faces_that_all_have_one_color_give_it_to_the_body() {
        let mut ir = cube();
        ir.geometry.bodies[0].color = blue();
        for face in &mut ir.geometry.faces {
            face.color = red();
        }
        let (row, _) = looked(&ir);
        assert_eq!(row["color"]["rgb"], json!([1.0, 0.0, 0.0]));
        assert!(row.get("face_colors").is_none(), "{row}");
    }

    #[test]
    fn a_face_we_cannot_point_to_leaves_its_color_in_the_notes() {
        let mut ir = cube();
        ir.geometry.faces[0].color = red();
        // Without its edges, nothing says where the face is on its plane.
        ir.geometry.coedges.clear();
        let (row, said) = looked(&ir);
        assert!(row.get("face_colors").is_none(), "{row}");
        assert!(said[0].contains("we can't tell which part"), "{said:?}");
    }

    #[test]
    fn a_material_has_its_name_and_its_density_in_grams_per_cubic_centimeter() {
        let mut ir = cube();
        let body = ir.geometry.bodies[0].id.as_str().to_owned();
        weigh(&mut ir, json!({"kind": "body", "body": body}), Value::Null);
        let (row, said) = looked(&ir);
        assert!(said.is_empty(), "{said:?}");
        assert_eq!(row["material"]["name"], "Steel");
        assert!((row["material"]["density"].as_f64().unwrap() - 7.85).abs() < 1e-9);
        // A density stated for the body wins over its material's.
        weigh(&mut ir, json!({"kind": "body", "body": body}), json!(2e-6));
        let (row, _) = looked(&ir);
        assert!((row["material"]["density"].as_f64().unwrap() - 2.0).abs() < 1e-9);
        assert_eq!(materials(&ir)[&body]["name"], "Steel");
    }

    #[test]
    fn a_material_of_one_placed_instance_is_a_note() {
        let mut ir = cube();
        weigh(
            &mut ir,
            json!({"kind": "occurrence", "occurrence": "synthetic:test:occurrence#1"}),
            Value::Null,
        );
        let (row, said) = looked(&ir);
        assert!(row.get("material").is_none(), "{row}");
        assert!(
            said[0].contains("the material Steel is left out"),
            "{said:?}"
        );
    }
}
