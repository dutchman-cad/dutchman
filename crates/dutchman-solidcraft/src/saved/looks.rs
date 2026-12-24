//! How a saved design looks and what it is made of: body names, colors, face colors, opacity,
//! visibility, and materials.
//!
//! The rules follow SolidCraft's appearance, material, and visibility records (MIT OR
//! Apache-2.0); no code is taken from them. A face shows its own color, else its body's, else its
//! component's, else its material's. A look that cannot be read is left out, never refused.

use std::collections::{BTreeMap, HashMap, HashSet};

use dutchman_core::placement::Placement3x4;
use serde_json::Value;

use super::{component_of, list, text, SavedPlacement};

/// The most body names and face colors read from one design.
const MAX_ENTRIES: usize = 100_000;
/// How far a body's material is followed back through the bodies it was copied from.
const MAX_LINEAGE: usize = 64;

/// SolidCraft's built-in materials: name, density in g/cm³, and look (sRGB and opacity).
const MATERIALS: &[(&str, f64, [u8; 3], f64)] = &[
    ("Steel", 7.85, [158, 164, 172], 1.0),
    ("Stainless Steel", 8.0, [186, 191, 198], 1.0),
    ("Aluminum", 2.70, [204, 208, 214], 1.0),
    ("Brass", 8.50, [208, 172, 88], 1.0),
    ("Copper", 8.96, [204, 122, 80], 1.0),
    ("Titanium", 4.43, [150, 148, 158], 1.0),
    ("Cast Iron", 7.20, [104, 104, 110], 1.0),
    ("ABS Plastic", 1.06, [222, 222, 216], 1.0),
    ("PLA", 1.24, [110, 160, 222], 1.0),
    ("Nylon", 1.14, [236, 230, 214], 1.0),
    ("Polycarbonate", 1.20, [196, 216, 232], 1.0),
    ("Oak", 0.75, [190, 146, 92], 1.0),
    ("Glass", 2.50, [170, 208, 218], 0.25),
];

/// A color and how opaque it is (1 is solid).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SavedPaint {
    pub color: [u8; 3],
    pub opacity: f64,
}

/// A face with a color of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedFaceLook {
    /// SolidCraft's name for the face.
    pub name: Option<String>,
    /// Points on the face, in millimeters.
    pub points: Vec<[f64; 3]>,
    pub paint: SavedPaint,
}

/// The material a body is made of.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedMaterial {
    pub name: String,
    pub density_g_cm3: f64,
}

/// One body as SolidCraft shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedBody {
    pub name: String,
    pub component: u64,
    /// The body's color; `None` keeps the reader's own default.
    pub color: Option<[u8; 3]>,
    pub opacity: f64,
    pub faces: Vec<SavedFaceLook>,
    pub material: Option<SavedMaterial>,
    pub hidden: bool,
    /// Volume in mm³ and center of mass, when SolidCraft measured the body.
    pub measure: Option<(f64, [f64; 3])>,
}

/// The looks of a design's bodies, and what is hidden or faded in its view.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavedLooks {
    /// Every body a feature names, in the order of the features.
    pub bodies: Vec<SavedBody>,
    /// What was read but cannot be carried.
    pub notes: Vec<String>,
    hidden_bodies: HashSet<String>,
    hidden_occurrences: Vec<Vec<u64>>,
    hidden_folders: HashSet<String>,
    body_percent: BTreeMap<String, f64>,
    placement_percent: Vec<(Vec<u64>, f64)>,
}

/// The bodies of one component in one of the places it stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlacedLooks {
    /// The whole placement is hidden.
    pub hidden: bool,
    pub bodies: Vec<SavedBody>,
}

fn number(value: &Value) -> Option<f64> {
    value.as_f64().filter(|number| number.is_finite())
}

fn point(value: &Value) -> Option<[f64; 3]> {
    match value.as_array()?.as_slice() {
        [x, y, z] => Some([number(x)?, number(y)?, number(z)?]),
        _ => None,
    }
}

fn paint(look: &Value) -> Option<SavedPaint> {
    let channel = |value: &Value| value.as_u64().and_then(|n| u8::try_from(n).ok());
    let color = match look.get("color")?.as_array()?.as_slice() {
        [r, g, b] => [channel(r)?, channel(g)?, channel(b)?],
        _ => return None,
    };
    let opacity = match look.get("opacity") {
        Some(opacity) => number(opacity)?.clamp(0.0, 1.0),
        None => 1.0,
    };
    Some(SavedPaint { color, opacity })
}

/// Each body name a feature gives, with its component and the feature that last gave it.
fn named_bodies(document: &Value) -> Vec<(&str, u64, &Value)> {
    let marker = document
        .get("marker")
        .and_then(Value::as_u64)
        .map_or(usize::MAX, |m| usize::try_from(m).unwrap_or(usize::MAX));
    let mut found: Vec<(&str, u64, &Value)> = Vec::new();
    let mut at: HashMap<&str, usize> = HashMap::new();
    for row in list(document, "features").iter().take(marker) {
        if row.get("suppressed").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let names = list(row, "body_names")
            .iter()
            .chain(list(row, "kept_names"))
            .filter_map(Value::as_str)
            .filter(|name| !name.is_empty());
        for name in names {
            let entry = (name, component_of(row), row);
            match at.get(name).copied() {
                Some(index) => {
                    if let Some(known) = found.get_mut(index) {
                        *known = entry;
                    }
                }
                None if found.len() < MAX_ENTRIES => {
                    at.insert(name, found.len());
                    found.push(entry);
                }
                None => {}
            }
        }
    }
    found
}

/// The material assigned to `body`, or the one every body it was copied from has.
fn assigned<'a>(
    document: &'a Value,
    creators: &HashMap<&'a str, &'a Value>,
    body: &str,
    depth: usize,
    budget: &mut usize,
) -> Option<&'a str> {
    if let Some(name) = document
        .get("materials")
        .and_then(|materials| materials.get(body))
        .and_then(Value::as_str)
    {
        return Some(name);
    }
    if depth >= MAX_LINEAGE || *budget == 0 {
        return None;
    }
    *budget -= 1;
    let row: &'a Value = creators.get(body).copied()?;
    let copies = match text(row, "type") {
        Some("mirror" | "pattern") => true,
        Some("move") => row.get("copy").and_then(Value::as_bool) == Some(true),
        _ => false,
    };
    if !copies {
        return None;
    }
    let mut same: Option<&str> = None;
    for seed in list(row, "bodies").iter().filter_map(Value::as_str) {
        if seed == body {
            return None;
        }
        let found = assigned(document, creators, seed, depth + 1, budget)?;
        if same.is_some_and(|same| !same.eq_ignore_ascii_case(found)) {
            return None;
        }
        same = Some(found);
    }
    same
}

/// A material by name, with its density and the look it gives a body.
fn material(document: &Value, name: &str) -> Option<(SavedMaterial, Option<SavedPaint>)> {
    let name = name.trim();
    if let Some((name, density, color, opacity)) = MATERIALS
        .iter()
        .find(|(known, ..)| known.eq_ignore_ascii_case(name))
    {
        let material = SavedMaterial {
            name: (*name).to_owned(),
            density_g_cm3: *density,
        };
        let look = SavedPaint {
            color: *color,
            opacity: *opacity,
        };
        return Some((material, Some(look)));
    }
    let own = list(document, "user_materials")
        .iter()
        .find(|own| text(own, "name").is_some_and(|known| known.eq_ignore_ascii_case(name)))?;
    let material = SavedMaterial {
        name: text(own, "name")?.to_owned(),
        density_g_cm3: own
            .get("density")
            .and_then(number)
            .filter(|density| *density > 0.0 && *density <= 1000.0)?,
    };
    Some((material, own.get("appearance").and_then(paint)))
}

/// Reads the looks of `document`.
pub(super) fn read(document: &Value) -> SavedLooks {
    let named = named_bodies(document);
    let creators: HashMap<&str, &Value> =
        named.iter().map(|(name, _, row)| (*name, *row)).collect();
    let appearances = document.get("appearances");
    let section = |key: &str| appearances.and_then(|all| all.get(key));
    let mut unread = 0_usize;
    let mut faces: HashMap<&str, Vec<SavedFaceLook>> = HashMap::new();
    let painted = section("faces")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    for face in painted.iter().take(MAX_ENTRIES) {
        let (Some(body), Some(at), Some(shade)) = (
            text(face, "body"),
            face.get("point").and_then(point),
            face.get("look").and_then(paint),
        ) else {
            unread += 1;
            continue;
        };
        faces.entry(body).or_default().push(SavedFaceLook {
            name: text(face, "name").map(str::to_owned),
            points: vec![at],
            paint: shade,
        });
    }
    let mut look_of = |section_name: &str, key: &str| {
        let look = section(section_name).and_then(|looks| looks.get(key))?;
        let read = paint(look);
        unread += usize::from(read.is_none());
        read
    };
    let mut budget = MAX_ENTRIES;
    let mut bodies = Vec::new();
    for (name, component, _) in named {
        let made_of = assigned(document, &creators, name, 0, &mut budget)
            .and_then(|assigned| material(document, assigned));
        let own = look_of("bodies", name).or_else(|| {
            (component != 0)
                .then(|| look_of("components", &component.to_string()))
                .flatten()
        });
        let look = own.or_else(|| made_of.as_ref().and_then(|(_, look)| *look));
        bodies.push(SavedBody {
            name: name.to_owned(),
            component,
            color: look.map(|look| look.color),
            opacity: look.map_or(1.0, |look| look.opacity),
            faces: faces.remove(name).unwrap_or_default(),
            material: made_of.map(|(material, _)| material),
            hidden: false,
            measure: None,
        });
    }

    let visibility = document.get("visibility");
    let shown = |key: &str| {
        visibility
            .and_then(|all| all.get(key))
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
    };
    let path = |value: &Value| -> Option<Vec<u64>> {
        value.as_array()?.iter().map(Value::as_u64).collect()
    };
    let strings = |key: &str| -> HashSet<String> {
        shown(key)
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    };
    let hidden_folders = strings("hidden_folders");
    let opacity = visibility.and_then(|all| all.get("opacity"));
    let percent = |value: &Value| number(value).map(|percent| percent.clamp(0.0, 100.0));
    let body_percent = opacity
        .and_then(|all| all.get("bodies"))
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(name, value)| Some((name.clone(), percent(value)?)))
        .collect();
    let placement_percent = opacity
        .and_then(|all| all.get("placements"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            Some((
                entry.get("path").and_then(path)?,
                entry.get("percent").and_then(percent)?,
            ))
        })
        .collect();

    let mut notes = Vec::new();
    if unread > 0 {
        notes.push(format!(
            "{unread} colors could not be read and are left out"
        ));
    }
    if hidden_folders
        .iter()
        .any(|key| key.ends_with("/components") || key.contains("/g"))
    {
        notes.push("what a hidden browser folder or group hides is shown".to_owned());
    }
    SavedLooks {
        bodies,
        notes,
        hidden_bodies: strings("hidden_bodies"),
        hidden_occurrences: shown("hidden_occurrences")
            .iter()
            .filter_map(path)
            .collect(),
        hidden_folders,
        body_percent,
        placement_percent,
    }
}

fn moved(at: &Placement3x4, point: [f64; 3]) -> [f64; 3] {
    let [x, y, z] = point;
    at.map(|[a, b, c, d]| a * x + b * y + c * z + d)
}

impl SavedLooks {
    /// The bodies of `component` as they show at `placement`, the `index`th of its places.
    /// With `in_design`, points are moved from the component's coordinates to the design's.
    pub fn placed(
        &self,
        component: u64,
        index: usize,
        placement: &SavedPlacement,
        in_design: bool,
    ) -> PlacedLooks {
        let hidden = self
            .hidden_occurrences
            .iter()
            .any(|hidden| !hidden.is_empty() && placement.path.starts_with(hidden));
        let above: f64 = self
            .placement_percent
            .iter()
            .filter(|(path, _)| placement.path.starts_with(path))
            .map(|(_, percent)| percent / 100.0)
            .product();
        let ids: Vec<String> = placement.path.iter().map(u64::to_string).collect();
        let folder = if ids.is_empty() {
            "c0/bodies".to_owned()
        } else {
            format!("o:{}/bodies", ids.join("/"))
        };
        let folder_hidden = self.hidden_folders.contains(&folder);
        let bodies = self
            .bodies
            .iter()
            .filter(|body| body.component == component)
            .map(|body| {
                let mut body = body.clone();
                // SolidCraft names a body in a further place after that place.
                let shown_as = if index == 0 || placement.name.is_empty() {
                    body.name.clone()
                } else {
                    format!("{} ({})", body.name, placement.name)
                };
                let faded = above * self.body_percent.get(&shown_as).map_or(1.0, |p| p / 100.0);
                body.hidden = folder_hidden || self.hidden_bodies.contains(&shown_as);
                body.opacity *= faded;
                for face in &mut body.faces {
                    face.paint.opacity *= faded;
                }
                if in_design {
                    for face in &mut body.faces {
                        for point in &mut face.points {
                            *point = moved(&placement.transform, *point);
                        }
                    }
                    if let Some((_, center)) = &mut body.measure {
                        *center = moved(&placement.transform, *center);
                    }
                    body.name = shown_as;
                }
                body
            })
            .collect();
        PlacedLooks { hidden, bodies }
    }

    /// Whether any body or face has a color, or a body is faded.
    pub fn has_colors(&self) -> bool {
        self.bodies
            .iter()
            .any(|body| body.color.is_some() || !body.faces.is_empty())
            || self.body_percent.values().any(|percent| *percent < 100.0)
            || !self.placement_percent.is_empty()
    }

    /// Whether asking SolidCraft about the bodies would help place their looks: a face color,
    /// or several bodies to tell apart.
    pub fn needs_measuring(&self) -> bool {
        let mut components = HashSet::new();
        self.bodies
            .iter()
            .any(|body| !body.faces.is_empty() || !components.insert(body.component))
    }
}

/// Asks the SolidCraft CLI at `cli` which bodies each component ends with, how large each is,
/// and where its colored faces are now. A saved point can be stale after an edit, while the
/// face's name still finds it.
#[cfg(not(target_family = "wasm"))]
pub fn locate_looks(
    cli: &std::path::Path,
    design: &[u8],
    looks: &mut SavedLooks,
    timeout: std::time::Duration,
) -> Result<(), String> {
    use crate::evaluator::{CliEvaluator, SolidCraftEvaluator};
    use serde_json::json;

    let document = super::imports::complete(design).map_err(|err| err.to_string())?;
    let cli = CliEvaluator::new(cli);
    let components: std::collections::BTreeSet<u64> =
        looks.bodies.iter().map(|body| body.component).collect();
    for component in components {
        let alone = serde_json::to_vec(&super::finished::isolated(&document, component)?)
            .map_err(|err| format!("the component could not be staged: {err}"))?;
        let inspect = json!({"command": "document.inspect",
            "params": {"measure": true, "timeline": "summary"}});
        let results = cli.run(&alone, &[inspect], timeout, "looks")?;
        let measured: HashMap<&str, &Value> = results
            .first()
            .map(|result| list(result, "bodies"))
            .unwrap_or_default()
            .iter()
            .filter_map(|body| Some((text(body, "name")?, body)))
            .collect();
        if measured.is_empty() {
            return Err("SolidCraft listed no body".to_owned());
        }
        // A body that a later step used up is gone.
        looks.bodies.retain(|body| {
            body.component != component || measured.contains_key(body.name.as_str())
        });
        let mut painted = Vec::new();
        for body in looks
            .bodies
            .iter_mut()
            .filter(|body| body.component == component)
        {
            body.measure = measured.get(body.name.as_str()).and_then(|found| {
                Some((
                    found.get("volume_mm3").and_then(number)?,
                    found.get("center_of_mass").and_then(point)?,
                ))
            });
            if !body.faces.is_empty() {
                painted.push(body);
            }
        }
        if painted.is_empty() {
            continue;
        }
        let commands: Vec<Value> = painted
            .iter()
            .map(|body| json!({"command": "model.faces", "params": {"body": body.name}}))
            .collect();
        let results = cli.run(&alone, &commands, timeout, "faces")?;
        for (body, result) in painted.into_iter().zip(&results) {
            follow(body, list(result, "faces"));
        }
    }
    Ok(())
}

/// Moves each face color to where the face of its name is now. A name SolidCraft's answer does
/// not have keeps the saved point.
#[cfg(not(target_family = "wasm"))]
fn follow(body: &mut SavedBody, faces: &[Value]) {
    for look in &mut body.faces {
        let Some(name) = look.name.as_deref() else {
            continue;
        };
        let points: Vec<[f64; 3]> = faces
            .iter()
            .filter(|face| text(face, "name") == Some(name))
            .filter_map(|face| face.get("point").and_then(point))
            .collect();
        if !points.is_empty() {
            look.points = points;
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use serde_json::json;

    use super::*;

    fn design() -> Value {
        json!({
            "features": [
                {"id": 1, "type": "box", "body_names": ["Base"]},
                {"id": 2, "type": "mirror", "bodies": ["Base"], "body_names": ["Twin"]},
                {"id": 3, "type": "box", "component": 4, "body_names": ["Shaft"]},
                {"id": 5, "type": "box", "suppressed": true, "body_names": ["Off"]}
            ],
            "appearances": {
                "bodies": {"Base": {"color": [1, 2, 3], "opacity": 0.5}},
                "components": {"4": {"color": [4, 5, 6], "opacity": 1.0}},
                "faces": [
                    {"body": "Base", "name": "F1:+z", "point": [0, 0, 10],
                     "look": {"color": [7, 8, 9]}},
                    {"body": "Base", "point": [0], "look": {"color": [7, 8, 9]}}
                ]
            },
            "materials": {"Base": "brass", "Shaft": "Resin"},
            "user_materials": [{"name": "Resin", "density": 1.18}],
            "visibility": {
                "hidden_bodies": ["Twin"],
                "hidden_occurrences": [[9]],
                "opacity": {"bodies": {"Shaft": 50}}
            }
        })
    }

    fn place(path: &[u64], name: &str) -> SavedPlacement {
        SavedPlacement {
            name: name.to_owned(),
            path: path.to_vec(),
            transform: [
                [1.0, 0.0, 0.0, 30.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ],
        }
    }

    #[test]
    fn colors_materials_and_visibility_are_read() {
        let looks = read(&design());
        let names: Vec<&str> = looks.bodies.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["Base", "Twin", "Shaft"]);
        assert_eq!(looks.notes.len(), 1);
        let root = looks.placed(0, 0, &place(&[], ""), false);
        let base = &root.bodies[0];
        assert_eq!((base.color, base.opacity), (Some([1, 2, 3]), 0.5));
        assert_eq!(base.faces.len(), 1);
        assert_eq!(base.material.as_ref().unwrap().name, "Brass");
        // A mirrored body is made of what it mirrors, and shows that material.
        let twin = &root.bodies[1];
        assert_eq!(twin.material.as_ref().unwrap().density_g_cm3, 8.5);
        assert_eq!(twin.color, Some([208, 172, 88]));
        assert!(twin.hidden && !base.hidden);
    }

    #[test]
    fn a_placement_fades_hides_and_moves_its_bodies() {
        let looks = read(&design());
        let placed = looks.placed(4, 0, &place(&[9], "Motor:1"), true);
        assert!(placed.hidden);
        let shaft = &placed.bodies[0];
        assert_eq!((shaft.color, shaft.opacity), (Some([4, 5, 6]), 0.5));
        assert_eq!(shaft.material.as_ref().unwrap().density_g_cm3, 1.18);
        let again = looks.placed(4, 1, &place(&[10], "Motor:2"), true);
        assert!(!again.hidden);
        assert_eq!(again.bodies[0].name, "Shaft (Motor:2)");
        assert_eq!(again.bodies[0].opacity, 1.0);
        assert_eq!(
            moved(&place(&[], "").transform, [1.0, 2.0, 3.0]),
            [31.0, 2.0, 3.0]
        );
    }

    #[test]
    fn a_face_color_follows_its_name() {
        let mut looks = read(&design());
        let base = &mut looks.bodies[0];
        follow(base, &[json!({"name": "F1:+z", "point": [0, 0, 20]})]);
        assert_eq!(base.faces[0].points, vec![[0.0, 0.0, 20.0]]);
        follow(base, &[json!({"name": "F1:-z", "point": [0, 0, 0]})]);
        assert_eq!(base.faces[0].points, vec![[0.0, 0.0, 20.0]]);
    }
}
