//! How the final bodies look and what they are made of: color, material, and visibility.
//!
//! The colors come from the same records the SolidCraft writer reads, by the same rule: a stated
//! appearance wins over the color stored with the body or face, and faces that all have one color
//! give it to a body without an appearance of its own.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::appearance::{
    Appearance, AppearancePrecedence, AppearanceTarget, TextureAssetId, TextureRef,
};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::design::selection::{OccurrencePath, StepRef};
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::physics::PhysicsTarget;
use cadmpeg_ir::products::RepresentationRef;
use cadmpeg_ir::references::InstanceTarget;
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

/// What is stated for a body of one placed instance, or for a body as it was after a step.
struct Apart {
    body: String,
    /// The field of the body's row it belongs in.
    field: &'static str,
    /// Which instance or which shape, as fields of the entry.
    place: Map<String, Value>,
    /// What is stated for it.
    look: Map<String, Value>,
}

/// The names of the two fields a color or a material can be in.
struct Fields {
    instance: &'static str,
    shape: &'static str,
}

const COLORS: Fields = Fields {
    instance: "instance_colors",
    shape: "earlier_colors",
};
const MATERIALS: Fields = Fields {
    instance: "instance_materials",
    shape: "earlier_materials",
};

/// The field that says by which rule a color of an instance hides the body's own or not.
const RULE: &str = "hides_own_color_rule";
const NEAREST: &str = "nearest";

/// Under the nearest rule, a color of a body doesn't hide the colors of its faces. So it doesn't
/// hide the own color of the bodies in `from_faces`, which all their faces give them.
fn faces_are_nearer(stated: &mut [Apart], from_faces: &BTreeSet<String>) {
    for one in stated {
        if one.look.get(RULE).and_then(Value::as_str) == Some(NEAREST)
            && from_faces.contains(&one.body)
        {
            one.look.insert("hides_own_color".into(), json!(false));
        }
    }
}

/// Which instance or which shape a target is on, with the field for it. `None` for the final
/// shape in every place. `last` is the instance the target itself names.
fn apart<E>(
    target: &InstanceTarget<E>,
    last: Option<&OccurrenceId>,
    fields: &Fields,
) -> Result<Option<(&'static str, Map<String, Value>)>, &'static str> {
    let mut place = Map::new();
    if target.path.is_some() || last.is_some() {
        if target.state.is_some() {
            return Err("it is stated for an earlier shape of one placed instance");
        }
        let mut steps = Vec::new();
        for step in target.path.iter().flat_map(|path| &path.0) {
            if step.configuration.is_some() {
                return Err("it is stated for one placed instance in a named configuration");
            }
            let StepRef::Occurrence(id) = &step.occurrence else {
                return Err("it is stated for a placed instance the file doesn't hold");
            };
            steps.push(id.as_str());
        }
        steps.extend(last.map(|id| id.as_str()));
        if steps.is_empty() {
            return Err("it is stated for a placed instance the file doesn't name");
        }
        place.insert("instance".into(), json!(steps));
        return Ok(Some((fields.instance, place)));
    }
    let Some(state) = &target.state else {
        return Ok(None);
    };
    if state.configuration.is_some() {
        return Err("it is stated for an earlier shape in a named configuration");
    }
    let (key, id) = match &state.of {
        Evaluated::State(Position::After(Member::Feature(id))) => ("after", id.as_str()),
        Evaluated::State(Position::After(Member::Container(id))) => ("after_group", id.as_str()),
        Evaluated::State(Position::Start(id)) => ("before_group", id.as_str()),
        Evaluated::Tool(id) => ("tool_of", id.as_str()),
    };
    place.insert(key.into(), json!(id));
    Ok(Some((fields.shape, place)))
}

/// The bodies one placed instance shows, when they are all its component's own.
fn shown_by<'a>(ir: &'a CadIr, instance: &OccurrenceId) -> Result<Vec<&'a str>, &'static str> {
    let (placed, component) = ir
        .model
        .occurrences
        .iter()
        .find(|row| row.id == *instance)
        .and_then(|row| {
            let component = ir
                .model
                .product_definitions
                .iter()
                .find(|component| component.id == row.prototype)?;
            Some((row, component))
        })
        .ok_or("it is stated for a placed instance the file doesn't hold")?;
    let ends_here = |path: &OccurrencePath| {
        path.0.last().is_some_and(|step| match &step.occurrence {
            StepRef::Occurrence(id) => id == instance,
            StepRef::Native(_) => false,
        })
    };
    // An instance can have bodies of its own in place of the component's.
    if ir
        .model
        .product_definitions
        .iter()
        .flat_map(|owner| &owner.instance_bodies)
        .any(|own| ends_here(&own.occurrence))
    {
        return Err(
            "it is stated for a placed instance that shows other bodies than its component",
        );
    }
    // A named representation can leave bodies out or show another document.
    let shown = placed
        .representation
        .as_ref()
        .or(component.default_representation.as_ref());
    let changed = ir
        .model
        .occurrences
        .iter()
        .flat_map(|row| &row.overrides)
        .any(|change| change.representation.is_some() && ends_here(&change.path));
    if changed || matches!(shown, Some(RepresentationRef::Named(_))) {
        return Err("it is stated for a placed instance that shows a named part of its component");
    }
    if !component.occurrences.is_empty() {
        return Err("it is stated for a placed assembly");
    }
    if component.bodies.is_empty() {
        return Err("it is stated for a placed instance that lists no bodies of its own");
    }
    Ok(component.bodies.iter().map(|body| body.as_str()).collect())
}

/// Adds what is stated for single instances and earlier shapes to the rows of `bodies`. Two
/// different values for one place are left out, and so is a body the final shape doesn't have.
fn add_apart(bodies: &mut Value, stated: Vec<Apart>, report: &mut Report) {
    // By body, field, and place. The place is a map with its keys in order, so its text names it.
    let mut groups: BTreeMap<(String, &'static str, String), Vec<Apart>> = BTreeMap::new();
    for one in stated {
        let place = Value::Object(one.place.clone()).to_string();
        groups
            .entry((one.body.clone(), one.field, place))
            .or_default()
            .push(one);
    }
    let mut say = |field: &str, reason: String| {
        if field == COLORS.instance || field == COLORS.shape {
            report.push_appearance(AppearanceLoss::Other, reason);
        } else {
            report.push(Severity::Degraded, "material", reason);
        }
    };
    for ((body, field, place), group) in groups {
        let Some((first, rest)) = group.split_first() else {
            continue;
        };
        if rest.iter().any(|other| other.look != first.look) {
            say(
                field,
                format!("the file states several values of {field} for body {body} at {place}, so none is handed over"),
            );
            continue;
        }
        let row = bodies
            .as_array_mut()
            .into_iter()
            .flatten()
            .find(|row| text(row, "id") == Some(body.as_str()))
            .and_then(Value::as_object_mut);
        let Some(row) = row else {
            say(
                field,
                format!(
                    "a value of {field} is left out: its body {body} is not in the final shape"
                ),
            );
            continue;
        };
        let mut entry = first.place.clone();
        entry.extend(first.look.clone());
        if let Some(list) = row.entry(field).or_insert_with(|| json!([])).as_array_mut() {
            list.push(Value::Object(entry));
        }
    }
}

/// The name of a file without its folders, which can name the person who drew the part.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// What the source states about a texture: what its image is called, what it changes, and how it lies
/// on the surface. A part that isn't stated is left out, and `null` stands for half of a pair.
fn texture_row(texture: &TextureRef) -> Value {
    let map = &texture.mapping;
    let mut placed = Map::new();
    let mut pair = |name: &str, u: Value, v: Value| {
        if !(u.is_null() && v.is_null()) {
            placed.insert(name.into(), json!([u, v]));
        }
    };
    pair(
        "offset",
        json!(map.u_offset.map(|n| n.get())),
        json!(map.v_offset.map(|n| n.get())),
    );
    pair(
        "scale",
        json!(map.u_scale.map(|n| n.get())),
        json!(map.v_scale.map(|n| n.get())),
    );
    pair("repeat", json!(map.repeat_u), json!(map.repeat_v));
    pair(
        "offset_mm",
        json!(map.real_world_offset_x.map(|n| n.get())),
        json!(map.real_world_offset_y.map(|n| n.get())),
    );
    pair(
        "scale_mm",
        json!(map.real_world_scale_x.map(|n| n.get())),
        json!(map.real_world_scale_y.map(|n| n.get())),
    );
    for (name, value) in [
        ("rotation", json!(map.rotation.map(|n| n.get()))),
        ("channel", json!(map.map_channel)),
        ("source_mode", json!(map.uvw_source)),
        (
            "coordinates",
            json!(map.coordinates.as_ref().map(|name| name.as_str())),
        ),
    ] {
        if !value.is_null() {
            placed.insert(name.into(), value);
        }
    }
    let (named_by, asset) = match &texture.asset_guid {
        TextureAssetId::Guid(guid) => ("guid", guid.as_str()),
        TextureAssetId::Asset(id) => ("asset", id.as_str()),
    };
    let files: Vec<&str> = texture.paths.iter().map(|path| file_name(path)).collect();
    let mut out = json!({"slot": texture.slot, "schema": texture.schema, "files": files,
        "library": texture.urn, "placed": placed});
    if let Some(fields) = out.as_object_mut() {
        fields.insert(named_by.into(), json!(asset));
        if let Some(bump) = &texture.bump {
            let row = json!({"normals": bump.normal_map,
                "depth": bump.depth.map(|n| n.get()),
                "strength": bump.normal_scale.map(|n| n.get())});
            fields.insert("bump".into(), row);
        }
    }
    out
}

/// The surface properties of an appearance, under the source's own names. `None` when it has none.
fn surface_properties(asset: &Appearance) -> Option<Value> {
    if asset.properties.is_empty() && asset.textures.is_empty() {
        return None;
    }
    let values: Map<String, Value> = asset
        .properties
        .iter()
        .map(|(name, value)| (name.as_str().to_owned(), json!(value.get())))
        .collect();
    let mut out = json!({"appearance": asset.name, "schema": asset.schema, "values": values});
    if let (false, Some(fields)) = (asset.textures.is_empty(), out.as_object_mut()) {
        let textures: Vec<Value> = asset.textures.iter().map(texture_row).collect();
        fields.insert("textures".into(), json!(textures));
    }
    Some(out)
}

/// Adds `color`, `face_colors`, `surface_properties`, `material`, and `visible` to the rows of
/// `bodies`, with what is stated for one placed instance or an earlier shape in fields of its
/// own, and reports what is stated and can't be tied to a body or a face.
pub(super) fn add(ir: &CadIr, bodies: &mut Value, report: &mut Report) {
    let mut stated_apart = Vec::new();
    let colors = Colors::new(ir, &mut stated_apart, report);
    let shape = Shape::new(ir);
    let Materials {
        tied: materials,
        apart,
        untied,
    } = tied_materials(ir);
    stated_apart.extend(apart);
    for reason in untied {
        report.push(Severity::Degraded, "material", reason);
    }
    let mut used = BTreeSet::new();
    let mut from_faces = BTreeSet::new();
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
                from_faces.insert(id.to_owned());
            }
        }
        if let Some(color) = own {
            fields.insert("color".into(), color_row(color));
        }
        // Like the color: the body's own, or the one that every face has.
        let finish = if colors.bound.contains_key(id) {
            colors.finish(id)
        } else {
            let mut each = painted
                .iter()
                .map(|(face, _)| colors.finish(face.id.as_str()));
            let first = each.next().flatten();
            first.filter(|_| each.all(|other| other == first))
        };
        if let Some(finish) = finish {
            fields.insert("surface_properties".into(), finish.clone());
        }
        let mut rows = Vec::new();
        let mut unnamed = 0_usize;
        let mut plain = 0_usize;
        for (face, color) in painted {
            let own_finish = colors
                .finish(face.id.as_str())
                .filter(|own| Some(*own) != finish);
            let Some(color) = color.filter(|color| Some(*color) != own) else {
                plain += usize::from(own_finish.is_some());
                continue;
            };
            match shape.face(face, id, body.transform, &mut sampled) {
                Some(face) => {
                    let mut row = json!({"face": face, "color": color_row(color)});
                    if let (Some(finish), Some(fields)) = (own_finish, row.as_object_mut()) {
                        fields.insert("surface_properties".into(), finish.clone());
                    }
                    rows.push(row);
                }
                None => unnamed += 1,
            }
        }
        if plain > 0 {
            report.push_appearance(
                AppearanceLoss::Other,
                format!(
                    "left out the own surface properties of {plain} face(s) of body {id}: they have no color of their own to list them with"
                ),
            );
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
    faces_are_nearer(&mut stated_apart, &from_faces);
    add_apart(bodies, stated_apart, report);
    for asset in &ir.model.appearances {
        let id = asset.id.as_str();
        if (used.contains(id) || colors.apart.contains(id)) && !asset.textures.is_empty() {
            report.push_appearance(
                AppearanceLoss::Other,
                format!(
                    "the images of the textures of the appearance {} are not handed over, only what the file states about them",
                    asset.name.as_deref().unwrap_or(id)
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
    /// The surface properties of each appearance that has some.
    finishes: BTreeMap<&'a str, Value>,
    /// The appearances of single instances and earlier shapes.
    apart: BTreeSet<&'a str>,
}

impl<'a> Colors<'a> {
    fn new(ir: &'a CadIr, stated_apart: &mut Vec<Apart>, report: &mut Report) -> Self {
        let ids: BTreeSet<&str> = ir
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.as_str())
            .chain(ir.geometry.faces.iter().map(|face| face.id.as_str()))
            .collect();
        let mut bound: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        let mut used_apart = BTreeSet::new();
        for binding in &ir.model.appearance_bindings {
            let target = match &binding.target.entity {
                AppearanceTarget::Body(id) => Some(id.as_str()),
                AppearanceTarget::Face(id) => Some(id.as_str()),
                _ => None,
            };
            let one = match &binding.target.entity {
                AppearanceTarget::Occurrence(id) => Some(id),
                _ => None,
            };
            let place = apart(&binding.target, one, &COLORS);
            let (cause, why) = if let Some(place) = place.transpose() {
                let asset = ir
                    .model
                    .appearances
                    .iter()
                    .find(|asset| asset.id == binding.appearance);
                let found = place.and_then(|(field, place)| {
                    let bodies = match (&binding.target.entity, one) {
                        (AppearanceTarget::Body(id), _) => vec![id.as_str()],
                        (_, Some(instance)) => shown_by(ir, instance)?,
                        _ => return Err(
                            "it is stated for a part of an earlier shape or of one placed instance",
                        ),
                    };
                    let color = asset
                        .and_then(|asset| asset.base_color)
                        .ok_or("its appearance states no color we can read")?;
                    let mut look = Map::new();
                    look.insert("color".into(), color_row(rgba(color)));
                    if let Some(finish) = asset.and_then(surface_properties) {
                        look.insert("surface_properties".into(), finish);
                    }
                    if field == COLORS.instance {
                        // The nearer of two statements wins, and a body is nearer than the
                        // instance around it.
                        let hides = binding.precedence.map(|rule| match rule {
                            AppearancePrecedence::Outer => true,
                            AppearancePrecedence::Nearest => one.is_none(),
                        });
                        look.insert("hides_own_color".into(), json!(hides));
                        let rule = binding.precedence.map(|rule| match rule {
                            AppearancePrecedence::Outer => "outer",
                            AppearancePrecedence::Nearest => NEAREST,
                        });
                        look.insert(RULE.into(), json!(rule));
                    }
                    Ok((field, place, bodies, look))
                });
                match found {
                    Ok((field, place, bodies, look)) => {
                        used_apart.insert(binding.appearance.as_str());
                        stated_apart.extend(bodies.into_iter().map(|body| Apart {
                            body: body.to_owned(),
                            field,
                            place: place.clone(),
                            look: look.clone(),
                        }));
                        continue;
                    }
                    Err(why) => (AppearanceLoss::Other, why),
                }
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
            apart: used_apart,
            assets: ir
                .model
                .appearances
                .iter()
                .map(|asset| (asset.id.as_str(), asset.base_color.map(rgba)))
                .collect(),
            finishes: ir
                .model
                .appearances
                .iter()
                .filter_map(|asset| Some((asset.id.as_str(), surface_properties(asset)?)))
                .collect(),
        }
    }

    /// The surface properties of a body or face, from the one appearance stated for it.
    fn finish(&self, id: &str) -> Option<&Value> {
        let mut names = self.bound.get(id)?.iter();
        let (Some(asset), None) = (names.next(), names.next()) else {
            return None;
        };
        self.finishes.get(asset)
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
    /// Each face with an edge that it meets on both sides, such as a seam. It isn't a border.
    seams: BTreeSet<(&'a str, &'a str)>,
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
        let mut seams = BTreeSet::new();
        for coedge in &shape.coedges {
            if let Some(face) = loops.get(coedge.owner_loop.as_str()) {
                let edge = coedge.edge.as_str();
                if !face_edges.entry(*face).or_default().insert(edge) {
                    seams.insert((*face, edge));
                }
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
            seams,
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
        let sampled: Vec<&Value> = samples
            .iter()
            .filter(|(edge, _)| !self.seams.contains(&(id, *edge)))
            .map(|(_, sample)| sample)
            .collect();
        let (point, place) = match picks::inside(&surface, &sampled) {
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
    tied_materials(ir).tied
}

/// What the design states about materials.
struct Materials {
    /// The material of each body by the body's id.
    tied: BTreeMap<String, Value>,
    /// What is stated for one placed instance or an earlier shape.
    apart: Vec<Apart>,
    /// What can't be tied to a body, and why.
    untied: Vec<String>,
}

fn tied_materials(ir: &CadIr) -> Materials {
    let mut untied = Vec::new();
    let mut stated_apart = Vec::new();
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
        let one = match &stated.target.entity {
            PhysicsTarget::Occurrence { occurrence } => Some(occurrence),
            _ => None,
        };
        let place = apart(&stated.target, one, &MATERIALS);
        let why = if let Some(place) = place.transpose() {
            let found = place.and_then(|(field, place)| {
                let bodies = match &stated.target.entity {
                    PhysicsTarget::Body { body } => vec![body.as_str()],
                    PhysicsTarget::Occurrence { occurrence } => shown_by(ir, occurrence)?,
                    PhysicsTarget::Definition { .. } => {
                        return Err(
                            "it is stated for a component as an earlier shape or one placed instance has it",
                        )
                    }
                };
                Ok((field, place, bodies))
            });
            match found {
                Ok((field, place, bodies)) => {
                    let mut look = Map::new();
                    look.insert("material".into(), row);
                    stated_apart.extend(bodies.into_iter().map(|body| Apart {
                        body: body.to_owned(),
                        field,
                        place: place.clone(),
                        look: look.clone(),
                    }));
                    continue;
                }
                Err(why) => why,
            }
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
    Materials {
        tied: out,
        apart: stated_apart,
        untied,
    }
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

    const PART: &str = "synthetic:test:product-definition#part";
    const PLACED: &str = "synthetic:test:occurrence#1";

    /// Places a component with the cube's body once.
    fn place(ir: &mut CadIr) {
        let body = ir.geometry.bodies[0].id.as_str().to_owned();
        ir.model.product_definitions = serde_json::from_value(json!([{"id": PART,
            "bom_properties": {}, "storage": {"kind": "embedded"}, "bodies": [body],
            "occurrences": [], "instance_bodies": []}]))
        .unwrap();
        ir.model.occurrences =
            serde_json::from_value(json!([{"id": PLACED, "prototype": PART, "overrides": []}]))
                .unwrap();
    }

    fn after(step: &str) -> Value {
        json!({"of": {"kind": "state", "value": {"kind": "after",
            "value": {"kind": "feature", "value": step}}}})
    }

    fn body_of(ir: &CadIr) -> Value {
        json!({"kind": "body", "value": ir.geometry.bodies[0].id})
    }

    fn full_red() -> Value {
        json!({"r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0})
    }

    #[test]
    fn a_material_of_one_placed_instance_names_the_instance() {
        let mut ir = cube();
        place(&mut ir);
        weigh(
            &mut ir,
            json!({"kind": "occurrence", "occurrence": PLACED}),
            json!(2e-6),
        );
        let (row, said) = looked(&ir);
        assert!(said.is_empty(), "{said:?}");
        assert!(row.get("material").is_none(), "{row}");
        let stated = row["instance_materials"].as_array().unwrap();
        assert_eq!(stated.len(), 1);
        assert_eq!(stated[0]["instance"], json!([PLACED]));
        assert_eq!(stated[0]["material"]["name"], "Steel");
        assert!((stated[0]["material"]["density"].as_f64().unwrap() - 2.0).abs() < 1e-9);
        // Only what holds in every place counts as the body's own material.
        assert!(materials(&ir).is_empty());
    }

    #[test]
    fn a_material_of_a_placed_assembly_or_an_empty_instance_is_a_note() {
        for (field, value, why) in [
            ("occurrences", json!([PLACED]), "a placed assembly"),
            ("bodies", json!([]), "lists no bodies of its own"),
        ] {
            let mut ir = cube();
            place(&mut ir);
            let mut rows = serde_json::to_value(&ir.model.product_definitions).unwrap();
            rows[0][field] = value;
            ir.model.product_definitions = serde_json::from_value(rows).unwrap();
            weigh(
                &mut ir,
                json!({"kind": "occurrence", "occurrence": PLACED}),
                Value::Null,
            );
            let (row, said) = looked(&ir);
            assert!(row.get("instance_materials").is_none(), "{row}");
            assert!(said[0].contains(why), "{said:?}");
        }
    }

    #[test]
    fn a_color_of_one_placed_instance_says_whether_it_hides_the_bodys_own() {
        for (target, precedence, hides) in [
            ("body", None, Value::Null),
            ("body", Some("nearest"), json!(true)),
            ("occurrence", Some("nearest"), json!(false)),
            ("occurrence", Some("outer"), json!(true)),
        ] {
            let mut ir = cube();
            place(&mut ir);
            ir.geometry.bodies[0].color = blue();
            let target = if target == "body" {
                json!({"entity": body_of(&ir),
                    "path": [{"occurrence": {"kind": "occurrence", "value": PLACED}}]})
            } else {
                json!({"entity": {"kind": "occurrence", "value": PLACED}})
            };
            bind(&mut ir, target, &[("red", full_red())]);
            let mut rows = serde_json::to_value(&ir.model.appearance_bindings).unwrap();
            if let Some(rule) = precedence {
                rows[0]["precedence"] = json!(rule);
            }
            ir.model.appearance_bindings = serde_json::from_value(rows).unwrap();
            let (row, said) = looked(&ir);
            assert!(said.is_empty(), "{said:?}");
            assert_eq!(row["color"]["rgb"], json!([0.0, 0.0, 1.0]));
            assert_eq!(
                row["instance_colors"],
                json!([{"instance": [PLACED], "hides_own_color": hides,
                    "hides_own_color_rule": precedence,
                    "color": {"rgb": [1.0, 0.0, 0.0], "opacity": 1.0}}])
            );
        }
    }

    #[test]
    fn a_color_that_all_faces_give_their_body_is_nearer_than_one_of_the_body() {
        for (rule, hides) in [("nearest", false), ("outer", true)] {
            let mut ir = cube();
            place(&mut ir);
            for face in &mut ir.geometry.faces {
                face.color = blue();
            }
            let target = json!({"entity": body_of(&ir),
                "path": [{"occurrence": {"kind": "occurrence", "value": PLACED}}]});
            bind(&mut ir, target, &[("red", full_red())]);
            let mut rows = serde_json::to_value(&ir.model.appearance_bindings).unwrap();
            rows[0]["precedence"] = json!(rule);
            ir.model.appearance_bindings = serde_json::from_value(rows).unwrap();
            let (row, said) = looked(&ir);
            assert!(said.is_empty(), "{said:?}");
            assert_eq!(row["color"]["rgb"], json!([0.0, 0.0, 1.0]));
            let stated = &row["instance_colors"][0];
            assert_eq!(stated["hides_own_color"], json!(hides), "{rule}");
            assert_eq!(stated["hides_own_color_rule"], json!(rule));
        }
    }

    #[test]
    fn a_look_of_an_instance_that_shows_something_else_is_a_note() {
        let own = json!([{"occurrence": [{"occurrence":
            {"kind": "occurrence", "value": PLACED}}], "bodies": []}]);
        let part = json!({"kind": "named", "value": "Simple"});
        let change = json!([{"path": [{"occurrence": {"kind": "occurrence", "value": PLACED}}],
            "representation": part}]);
        for (component, field, value, why) in [
            (true, "instance_bodies", own, "shows other bodies"),
            (true, "default_representation", part.clone(), "a named part"),
            (false, "representation", part, "a named part"),
            (false, "overrides", change, "a named part"),
        ] {
            let mut ir = cube();
            place(&mut ir);
            if component {
                let mut rows = serde_json::to_value(&ir.model.product_definitions).unwrap();
                rows[0][field] = value;
                ir.model.product_definitions = serde_json::from_value(rows).unwrap();
            } else {
                let mut rows = serde_json::to_value(&ir.model.occurrences).unwrap();
                rows[0][field] = value;
                ir.model.occurrences = serde_json::from_value(rows).unwrap();
            }
            weigh(
                &mut ir,
                json!({"kind": "occurrence", "occurrence": PLACED}),
                Value::Null,
            );
            let target = json!({"entity": {"kind": "occurrence", "value": PLACED}});
            bind(&mut ir, target, &[("red", full_red())]);
            let (row, said) = looked(&ir);
            assert!(row.get("instance_materials").is_none(), "{row}");
            assert!(row.get("instance_colors").is_none(), "{row}");
            assert_eq!(said.len(), 2, "{said:?}");
            assert!(said.iter().all(|said| said.contains(why)), "{said:?}");
        }
    }

    #[test]
    fn an_instance_that_shows_its_full_component_has_its_bodies() {
        let mut ir = cube();
        place(&mut ir);
        let mut rows = serde_json::to_value(&ir.model.product_definitions).unwrap();
        rows[0]["default_representation"] = json!({"kind": "named", "value": "Simple"});
        ir.model.product_definitions = serde_json::from_value(rows).unwrap();
        let mut rows = serde_json::to_value(&ir.model.occurrences).unwrap();
        // What the instance states wins over what its component shows by default.
        rows[0]["representation"] = json!({"kind": "full"});
        ir.model.occurrences = serde_json::from_value(rows).unwrap();
        weigh(
            &mut ir,
            json!({"kind": "occurrence", "occurrence": PLACED}),
            Value::Null,
        );
        let (row, said) = looked(&ir);
        assert!(said.is_empty(), "{said:?}");
        assert_eq!(row["instance_materials"][0]["material"]["name"], "Steel");
    }

    #[test]
    fn a_color_and_a_material_of_an_earlier_shape_name_the_step() {
        let step = "test:design:feature#1";
        let mut ir = cube();
        let target = json!({"entity": body_of(&ir), "state": after(step)});
        bind(&mut ir, target, &[("red", full_red())]);
        let body = ir.geometry.bodies[0].id.as_str().to_owned();
        weigh(&mut ir, json!({"kind": "body", "body": body}), Value::Null);
        let mut rows = serde_json::to_value(&ir.model.mass_properties).unwrap();
        rows[0]["target"]["state"] = after(step);
        ir.model.mass_properties = serde_json::from_value(rows).unwrap();
        let (row, said) = looked(&ir);
        assert!(said.is_empty(), "{said:?}");
        assert!(row.get("color").is_none(), "{row}");
        assert!(row.get("material").is_none(), "{row}");
        assert_eq!(
            row["earlier_colors"],
            json!([{"after": step, "color": {"rgb": [1.0, 0.0, 0.0], "opacity": 1.0}}])
        );
        assert_eq!(row["earlier_materials"][0]["after"], step);
        assert_eq!(row["earlier_materials"][0]["material"]["name"], "Steel");
    }

    #[test]
    fn a_color_of_an_earlier_shape_that_cannot_be_placed_is_a_note() {
        let state = after("test:design:feature#1");
        let ir = cube();
        let face = json!({"kind": "face", "value": ir.geometry.faces[0].id});
        let gone = json!({"kind": "body", "value": "synthetic:test:body#gone"});
        let path = json!([{"occurrence": {"kind": "occurrence", "value": PLACED}}]);
        let foreign = json!([{"occurrence": {"kind": "native", "value": {"codec": "sldprt",
            "value": {"kind": "text", "value": "own key"}}}}]);
        for (target, why) in [
            (
                json!({"entity": face, "state": state}),
                "a part of an earlier shape",
            ),
            (
                json!({"entity": gone, "state": state}),
                "not in the final shape",
            ),
            (
                json!({"entity": body_of(&ir), "state": state, "path": path}),
                "an earlier shape of one placed instance",
            ),
            (
                json!({"entity": body_of(&ir), "path": foreign}),
                "a placed instance the file doesn't hold",
            ),
            (
                json!({"entity": body_of(&ir), "path": []}),
                "a placed instance the file doesn't name",
            ),
        ] {
            let mut ir = cube();
            bind(&mut ir, target, &[("red", full_red())]);
            let (row, said) = looked(&ir);
            assert!(row.get("earlier_colors").is_none(), "{row}");
            assert!(row.get("instance_colors").is_none(), "{row}");
            assert!(said[0].contains(why), "{said:?}");
        }
    }

    #[test]
    fn two_colors_for_one_earlier_shape_are_a_note() {
        let mut ir = cube();
        let target = json!({"entity": body_of(&ir), "state": after("test:design:feature#1")});
        let green = json!({"r": 0.0, "g": 1.0, "b": 0.0, "a": 1.0});
        bind(&mut ir, target, &[("red", full_red()), ("green", green)]);
        let (row, said) = looked(&ir);
        assert!(row.get("earlier_colors").is_none(), "{row}");
        assert!(
            said[0].contains("several values of earlier_colors"),
            "{said:?}"
        );
    }

    /// Gives the one bound appearance a roughness.
    fn roughen(ir: &mut CadIr) {
        let mut rows = serde_json::to_value(&ir.model.appearances).unwrap();
        rows[0]["name"] = json!("Matte");
        rows[0]["schema"] = json!("PrismOpaqueSchema");
        rows[0]["properties"] = json!({"surface_roughness": 0.25});
        ir.model.appearances = serde_json::from_value(rows).unwrap();
    }

    #[test]
    fn surface_properties_keep_the_sources_own_names() {
        let finish = json!({"appearance": "Matte", "schema": "PrismOpaqueSchema",
            "values": {"surface_roughness": 0.25}});
        let mut ir = cube();
        let target = json!({"entity": body_of(&ir)});
        bind(&mut ir, target, &[("red", full_red())]);
        roughen(&mut ir);
        let (row, said) = looked(&ir);
        assert!(said.is_empty(), "{said:?}");
        assert_eq!(row["surface_properties"], finish);
        // On one face, they are with the color of that face.
        let mut ir = cube();
        let target = json!({"entity": {"kind": "face", "value": ir.geometry.faces[0].id}});
        bind(&mut ir, target, &[("red", full_red())]);
        roughen(&mut ir);
        let (row, said) = looked(&ir);
        assert!(said.is_empty(), "{said:?}");
        assert!(row.get("surface_properties").is_none(), "{row}");
        assert_eq!(row["face_colors"][0]["surface_properties"], finish);
        // A face that has the body's color has no entry to put them in.
        ir.geometry.bodies[0].color = red();
        let (row, said) = looked(&ir);
        assert!(row.get("face_colors").is_none(), "{row}");
        assert!(
            said[0].contains("the own surface properties of 1 face"),
            "{said:?}"
        );
    }

    #[test]
    fn a_texture_keeps_what_the_file_states_about_it() {
        let mut ir = cube();
        let target = json!({"entity": body_of(&ir)});
        bind(&mut ir, target, &[("red", full_red())]);
        let mut rows = serde_json::to_value(&ir.model.appearances).unwrap();
        rows[0]["textures"] = json!([
            {"asset_guid": {"kind": "guid", "value": "own-key"}, "slot": "generic_diffuse",
                "schema": "UnifiedBitmapSchema",
                "paths": ["C:\\Users\\someone\\wood.png", "/home/someone/grain.png", "plain.png"],
                "mapping": {"u_offset": 0.5, "rotation": 1.5, "repeat_u": true,
                    "repeat_v": false, "real_world_scale_x": 30.0, "real_world_scale_y": 20.0},
                "bump": {"normal_map": false, "depth": 0.25}},
            {"asset_guid": {"kind": "guid", "value": "other"}, "slot": "generic_bump_map",
                "schema": "UnifiedBitmapSchema", "paths": [], "mapping": {}}]);
        ir.model.appearances = serde_json::from_value(rows).unwrap();
        let (row, said) = looked(&ir);
        assert_eq!(
            row["surface_properties"],
            json!({"appearance": null, "schema": null, "values": {}, "textures": [
                {"guid": "own-key", "slot": "generic_diffuse", "schema": "UnifiedBitmapSchema",
                    "files": ["wood.png", "grain.png", "plain.png"], "library": null,
                    "placed": {"offset": [0.5, null], "rotation": 1.5, "repeat": [true, false],
                        "scale_mm": [30.0, 20.0]},
                    "bump": {"normals": false, "depth": 0.25, "strength": null}},
                {"guid": "other", "slot": "generic_bump_map", "schema": "UnifiedBitmapSchema",
                    "files": [], "library": null, "placed": {}}]})
        );
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains("images of the textures"), "{said:?}");
    }
}
