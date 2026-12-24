//! Reads a saved SolidCraft design into the history rows that the rebuild writers use.
//!
//! The rows are the design's own `features`, so a writer sees what SolidCraft saved. Older
//! formats whose rows meant something else are brought up to today's meaning first.

mod components;
mod container;
mod expr;
#[cfg(not(target_family = "wasm"))]
mod finished;
mod imports;
mod inputs;
mod joints;
mod looks;
mod resolved;
mod sheet;
mod tree;
mod upgrade;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use dutchman_core::placement::{Placement3x4, IDENTITY};
use dutchman_core::{Error, FeatureOutcome, FeatureOutput, FeatureStatus};
use serde_json::Value;

pub use resolved::{resolved, Kept, Resolved};

use crate::MappedHistory;
use components::{component_of, places_components, Components, Ownership};
pub use expr::{expression_tokens, unit_size, Spaced, Token};
#[cfg(not(target_family = "wasm"))]
pub use finished::{finished, finished_part};
use inputs::{InputKind, Role};
#[cfg(not(target_family = "wasm"))]
pub use joints::joint_frames;
pub use joints::{SavedAssembly, SavedCopy, SavedFrame, SavedJoint, SavedRigidGroup};
#[cfg(not(target_family = "wasm"))]
pub use looks::locate_looks;
pub use looks::{PlacedLooks, SavedBody, SavedFaceLook, SavedLooks, SavedMaterial, SavedPaint};
#[cfg(not(target_family = "wasm"))]
pub use resolved::resolved_with;
pub use tree::{tree, SavedComponent, SavedOccurrence, SavedTree};

/// The newest design format this reader was written against.
const KNOWN_FORMAT: u32 = 98;
const MAX_FEATURES: usize = 100_000;
const MAX_PARAMETERS: usize = 100_000;
const MAX_COMPONENTS: usize = 1000;
/// The most copies of sketches given to components other than their own.
const MAX_SHARED_SKETCHES: usize = 64;

/// A saved design, as far as the rebuild writers can use it.
#[derive(Clone, Debug)]
pub struct SavedDesign {
    pub name: String,
    pub format: u32,
    /// One per component with features, in the order their first feature appears.
    pub parts: Vec<SavedPart>,
    /// The joints, grounded components, and rigid groups.
    pub assembly: SavedAssembly,
    /// Body names, colors, visibility, and materials.
    pub looks: SavedLooks,
    /// What was read but cannot be carried (joints, appearances, ...).
    pub notes: Vec<String>,
}

/// The history of one component.
#[derive(Clone, Debug)]
pub struct SavedPart {
    pub name: String,
    /// The history, in the component's own coordinates.
    pub mapping: MappedHistory,
    /// Every parameter of the design, shared between its parts.
    pub parameters: Arc<[SavedParameter]>,
    /// The component's id in the design; 0 is the design itself.
    pub component: u64,
    /// Every place the component stands. Empty when it is not placed, or its placements
    /// cannot be read.
    pub placements: Vec<SavedPlacement>,
}

/// One place a component stands.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedPlacement {
    /// The occurrence names from the design down, joined by `/`; empty for the design itself.
    pub name: String,
    /// The occurrence ids from the design down; empty for the design itself.
    pub path: Vec<u64>,
    /// Takes the part's coordinates to the design's: rows of a rotation and a translation
    /// in millimeters.
    pub transform: Placement3x4,
}

impl SavedPart {
    /// Whether the part stands once, where its own coordinates say.
    pub fn stands_in_place(&self) -> bool {
        matches!(self.placements.as_slice(),
            [only] if components::same(&only.transform, &IDENTITY))
    }

    /// Why the rows alone would not land where the finished shape has them.
    fn elsewhere(&self) -> Option<&'static str> {
        if self.stands_in_place() {
            return None;
        }
        Some(match self.placements.len() {
            0 => "components that are not placed are not supported yet",
            1 => "moved components are not supported yet",
            _ => "components placed more than once are not supported yet",
        })
    }
}

/// A user parameter, a sketch dimension, or a named feature input.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedParameter {
    pub name: String,
    pub expression: String,
    pub unit: String,
    /// Millimeters for a length, degrees for an angle, and the plain number otherwise. `None`
    /// when the expression could not be evaluated.
    pub value: Option<f64>,
    /// A dimension or feature input rather than a user parameter.
    pub model: bool,
    /// What the person wrote about it.
    pub comment: String,
}

/// What a field of a feature row holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowValue {
    Length,
    Angle,
    Unitless,
}

/// One field of a feature row that holds an expression.
#[derive(Clone, Debug, PartialEq)]
pub struct RowInput {
    /// A JSON pointer into the row.
    pub pointer: String,
    pub value: RowValue,
    /// The name of the parameter SolidCraft lists for this input.
    pub parameter: Option<String>,
}

/// The fields of `row` that hold expressions, each with the parameter that names it.
pub fn row_inputs(row: &Value) -> Vec<RowInput> {
    let mut names = list(row, "param_names").iter();
    inputs::of(row)
        .into_iter()
        .filter_map(|input| {
            // The names follow the inputs that have one, in order.
            let parameter = match input.role {
                Role::Input => names
                    .next()
                    .and_then(Value::as_str)
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned),
                Role::Placement => None,
            };
            let value = match input.kind {
                InputKind::Length => RowValue::Length,
                InputKind::Angle => RowValue::Angle,
                InputKind::Unitless => RowValue::Unitless,
                InputKind::Other => return None,
            };
            Some(RowInput {
                pointer: input.pointer,
                value,
                parameter,
            })
        })
        .collect()
}

/// The finished shape of a design, as SolidCraft built it.
///
/// Every measure is of its solid bodies; surface bodies are left out. SolidCraft 0.69.1
/// measures them with its modeling kernel: on our test designs, flat and curved volumes were
/// within 1e-15 of the exact values, relative. A version or body that SolidCraft measures from
/// a mesh can be off by about 1% on curved bodies, so compare with a tolerance.
#[derive(Clone, Debug, PartialEq)]
pub struct Finished {
    pub step: String,
    pub volume_mm3: f64,
    pub area_mm2: f64,
    pub bbox_mm: [[f64; 3]; 2],
    /// The center of mass of the solids together, weighted by volume.
    pub center_mm: [f64; 3],
    pub bodies: usize,
    pub faces: usize,
    /// The design after each step that is not suppressed or rolled back, in timeline order, so
    /// a script can name the first step that differs. Empty when SolidCraft could not measure
    /// them, and without a step where it could not measure every solid.
    pub steps: Vec<StepMeasure>,
}

/// The solids of a whole design, all components together, right after one step. Accurate as
/// [`Finished`] is. Before the first solid, the volume, the box, and the center are zero.
#[derive(Clone, Debug, PartialEq)]
pub struct StepMeasure {
    pub id: u64,
    pub name: String,
    pub bodies: usize,
    pub volume_mm3: f64,
    pub bbox_mm: [[f64; 3]; 2],
    /// The center of mass of the solids together, weighted by volume; zero before the first.
    pub center_mm: [f64; 3],
}

/// Whether the parts, each as often as it stands, make up the whole design: the check that
/// no part holds something that only the others explain.
pub fn parts_add_up(whole: &Finished, parts: &[(&Finished, usize)]) -> bool {
    let (mut volume, mut area, mut bodies) = (0.0, 0.0, 0_usize);
    for (part, times) in parts {
        let weight = u32::try_from(*times).map_or(f64::INFINITY, f64::from);
        volume += part.volume_mm3 * weight;
        area += part.area_mm2 * weight;
        bodies = bodies.saturating_add(part.bodies.saturating_mul(*times));
    }
    let close = |a: f64, b: f64| (a - b).abs() <= 1e-6 * a.abs().max(1.0);
    bodies == whole.bodies && close(whole.volume_mm3, volume) && close(whole.area_mm2, area)
}

fn unreadable(why: impl Into<String>) -> Error {
    Error::Decode(why.into())
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn format_of(document: &Value) -> Result<u32, Error> {
    let not_a_design = || unreadable("this file is not a SolidCraft design");
    match document.get("format") {
        Some(format) => {
            let format = format.as_str().ok_or_else(not_a_design)?;
            format
                .strip_prefix("solidcraft/")
                .or_else(|| format.strip_prefix("solvecraft/"))
                .and_then(|number| number.parse::<u32>().ok())
                .filter(|number| *number > 0)
                .ok_or_else(not_a_design)
        }
        // The first designs carried no format.
        None if document.get("features").is_some_and(Value::is_array) => Ok(1),
        None => Err(not_a_design()),
    }
}

/// Reads a `.sc` container or a bare JSON design.
pub fn read(bytes: &[u8]) -> Result<SavedDesign, Error> {
    let mut document = container::document(bytes)?;
    let format = format_of(&document)?;
    let count = list(&document, "features").len();
    if document.get("features").and_then(Value::as_array).is_none() {
        return Err(unreadable("the design has no feature list"));
    }
    if count > MAX_FEATURES {
        return Err(unreadable(
            "designs with more than 100000 features are not supported yet",
        ));
    }
    let mut notes = Vec::new();
    if format > KNOWN_FORMAT {
        notes.push(format!(
            "a newer SolidCraft saved this design (format {format}); it was read as format {KNOWN_FORMAT}, so check the result"
        ));
    }
    upgrade::apply(&mut document, format, &mut notes);
    check_identities(&document)?;
    imports::fill(bytes, &mut document, &mut notes);
    imports::join_main(&mut document);
    sheet::rules(&mut document);
    let parameters = parameters(&mut document, &mut notes)?;
    let blocked = upgrade::follow_sides(&mut document, &parameters, &mut notes);
    carried(&document, &mut notes);

    let name = text(&document, "name").unwrap_or("Design").to_owned();
    let marker = document
        .get("marker")
        .and_then(Value::as_u64)
        .map(|marker| usize::try_from(marker).unwrap_or(usize::MAX));
    if list(&document, "components").len() > MAX_COMPONENTS {
        return Err(too_many_components());
    }
    let components: HashMap<u64, &Value> = list(&document, "components")
        .iter()
        .filter_map(|c| Some((c.get("id")?.as_u64()?, c)))
        .collect();
    let mut history = Vec::new();
    let mut placing = Vec::new();
    let mut hidden = HashSet::new();
    for (index, row) in list(&document, "features").iter().enumerate() {
        if places_components(row) {
            if let Some(why) = left_out(row, index, marker) {
                hidden.extend(list(row, "occurrences").iter().filter_map(Value::as_u64));
                placing.push((index, row, why));
            } else {
                placing.push((
                    index,
                    row,
                    "it places components, whose placements are kept",
                ));
            }
        } else {
            history.push((index, row));
        }
    }
    let placed = Components::of(&document, hidden);
    let owned = Ownership::of(list(&document, "features"));
    let mut moved = components::moved_bodies(&document, &owned);
    let Grouped {
        order,
        mut groups,
        unshared,
    } = group(&history)?;

    let parameters: Arc<[SavedParameter]> = parameters.into();
    let values: BTreeMap<String, String> = parameters.iter().filter_map(quantity).collect();
    let several = order.len() > 1;
    let mut parts = Vec::new();
    for component in order {
        let rows = groups.remove(&component).unwrap_or_default();
        let part_name = components
            .get(&component)
            .and_then(|c| text(c, "name"))
            .unwrap_or(&name)
            .to_owned();
        let mut features = Vec::new();
        let mut sketches = Vec::new();
        let mut outcomes = Vec::new();
        let mut reason = moved.remove(&component);
        let placements = placed.placements(component).unwrap_or_else(|why| {
            reason.get_or_insert_with(|| why.to_owned());
            Vec::new()
        });
        if placements.is_empty() && reason.is_none() {
            notes.push(format!(
                "component {part_name:?} is not placed in the design"
            ));
        }
        if unshared.contains(&component) {
            reason.get_or_insert_with(|| {
                "sketches shared by this many components are not supported yet".to_owned()
            });
        }
        let parameter_values = if several {
            read_by(&rows, &values)
        } else {
            values.clone()
        };
        for (index, row) in rows {
            let kind = text(row, "type").unwrap_or("unknown");
            let left_out = left_out(row, index, marker);
            let id = row.get("id").and_then(Value::as_u64);
            if left_out.is_none() {
                let why = id
                    .and_then(|id| blocked.get(&id).map(|why| (*why).to_owned()))
                    .or_else(|| {
                        owned
                            .shared()
                            .then(|| owned.outside(row, component, &placed))
                            .flatten()
                    });
                if let Some(why) = why {
                    reason.get_or_insert_with(|| {
                        format!("feature {:?}: {why}", text(row, "name").unwrap_or(kind))
                    });
                }
                if kind == "sketch" {
                    sketches.push(row.clone());
                }
                features.push(row.clone());
            }
            outcomes.push(outcome(row, index, left_out));
        }
        parts.push(SavedPart {
            name: part_name,
            mapping: MappedHistory {
                features: match reason {
                    Some(why) => Err(why),
                    None => Ok(features),
                },
                sketches,
                outcomes,
                parameter_values,
            },
            parameters: Arc::clone(&parameters),
            component,
            placements,
        });
    }
    if let Some(first) = parts.first_mut() {
        let steps = placing
            .into_iter()
            .map(|(index, row, why)| outcome(row, index, Some(why)));
        first.mapping.outcomes.extend(steps);
        first
            .mapping
            .outcomes
            .sort_by_key(|outcome| outcome.ordinal);
    }
    let assembly = joints::read(&document, &placed);
    let looks = looks::read(&document);
    Ok(SavedDesign {
        name,
        format,
        parts,
        assembly,
        looks,
        notes,
    })
}

/// Why a step is not part of the shape, when it is not.
fn left_out(row: &Value, index: usize, marker: Option<usize>) -> Option<&'static str> {
    if marker.is_some_and(|marker| index >= marker) {
        Some("rolled back in the timeline")
    } else if row.get("suppressed").and_then(Value::as_bool) == Some(true) {
        Some("suppressed in the design")
    } else {
        None
    }
}

fn outcome(row: &Value, index: usize, left_out: Option<&str>) -> FeatureOutcome {
    FeatureOutcome {
        source_id: row
            .get("id")
            .and_then(Value::as_u64)
            .map(|id| id.to_string()),
        selected_face_ids: Vec::new(),
        fillet_order_evidence: None,
        blend_diagnostics: Vec::new(),
        output: FeatureOutput::default(),
        name: text(row, "name").map(str::to_owned),
        kind: text(row, "type").unwrap_or("unknown").to_owned(),
        status: if left_out.is_some() {
            FeatureStatus::LeftOut
        } else {
            FeatureStatus::Mapped
        },
        reason: left_out.map(str::to_owned),
        ordinal: u64::try_from(index).ok(),
        variant: None,
        profile_unverified: false,
        reapplied: false,
        final_body: false,
        inferred: None,
    }
}

impl SavedDesign {
    /// The part that `wanted` names: a component's name, or a number from 1.
    pub fn part_number(&self, wanted: &str) -> Result<usize, String> {
        let named: Vec<usize> = (1..)
            .zip(&self.parts)
            .filter(|(_, part)| part.name == wanted)
            .map(|(number, _)| number)
            .collect();
        let total = self.parts.len();
        match named.as_slice() {
            [number] => Ok(*number),
            [] => match wanted.parse::<usize>() {
                Ok(number) if (1..=total).contains(&number) => Ok(number),
                _ => Err(self.no_part(wanted)),
            },
            several => Err(format!(
                "{} parts are named {wanted:?}; choose one by its number, from 1 to {total}",
                several.len()
            )),
        }
    }

    /// The refusal for a part the design does not have.
    pub fn no_part(&self, wanted: &str) -> String {
        let total = self.parts.len();
        if total == 0 {
            return format!("there is no part {wanted}: this design has no parts");
        }
        format!(
            "there is no part {wanted}: this design has {total} {} (numbered 1 to {total}, in the order of their first features)",
            if total == 1 { "part" } else { "parts" }
        )
    }

    /// The whole design as one history, for a writer that writes one part. Features in several
    /// components, or in a component that stands elsewhere, cannot be one history, so it holds
    /// only the reason.
    pub fn history(&self) -> Option<(MappedHistory, Arc<[SavedParameter]>)> {
        let first = self.parts.first()?;
        if self.parts.len() == 1 {
            let mut mapping = first.mapping.clone();
            if let Some(why) = first.elsewhere() {
                if mapping.features.is_ok() {
                    mapping.features = Err(why.to_owned());
                }
            }
            return Some((mapping, Arc::clone(&first.parameters)));
        }
        let mut sketches = Vec::new();
        let mut outcomes = Vec::new();
        let mut parameter_values = BTreeMap::new();
        for part in &self.parts {
            sketches.extend(part.mapping.sketches.iter().cloned());
            parameter_values.extend(part.mapping.parameter_values.clone());
            outcomes.extend(part.mapping.outcomes.iter().cloned().map(|mut outcome| {
                outcome.name = Some(format!(
                    "{}: {}",
                    part.name,
                    outcome.name.as_deref().unwrap_or(&outcome.kind)
                ));
                outcome
            }));
        }
        // Parts share sketches, and each step is listed once, in the design's order.
        outcomes.sort_by_key(|outcome| outcome.ordinal);
        outcomes.dedup_by_key(|outcome| outcome.ordinal);
        let order: HashMap<&str, Option<u64>> = outcomes
            .iter()
            .filter_map(|outcome| Some((outcome.source_id.as_deref()?, outcome.ordinal)))
            .collect();
        sketches.sort_by_cached_key(|row| {
            let id = row.get("id").and_then(Value::as_u64)?.to_string();
            order.get(id.as_str()).copied().flatten()
        });
        sketches.dedup();
        Some((
            MappedHistory {
                features: Err("features in several components are not supported yet".to_owned()),
                sketches,
                outcomes,
                parameter_values,
            },
            Arc::clone(&first.parameters),
        ))
    }
}

fn check_identities(document: &Value) -> Result<(), Error> {
    let mut ids = BTreeSet::new();
    for row in list(document, "features") {
        if !row.is_object() {
            return Err(unreadable("a feature in the design is not an object"));
        }
        if let Some(id) = row.get("id").and_then(Value::as_u64) {
            if !ids.insert(id) {
                return Err(unreadable(format!(
                    "two features have the id {id}; open and save the design in a current SolidCraft"
                )));
            }
        }
    }
    Ok(())
}

fn too_many_components() -> Error {
    unreadable("designs with more than 1000 components are not supported yet")
}

/// The features of each component, in timeline order.
struct Grouped<'a> {
    /// Components in the order their first feature appears.
    order: Vec<u64>,
    groups: HashMap<u64, Vec<(usize, &'a Value)>>,
    /// Components that were not given every sketch they use.
    unshared: HashSet<u64>,
}

/// The sketches a feature is made from.
fn sketches_of(row: &Value) -> impl Iterator<Item = u64> + '_ {
    ["/sketch", "/path_sketch", "/points/sketch", "/axis/sketch"]
        .into_iter()
        .filter_map(move |pointer| row.pointer(pointer)?.as_u64())
        .chain(
            list(row, "sections")
                .iter()
                .filter_map(|section| section.get("sketch")?.as_u64()),
        )
}

/// Groups the features by component. A sketch also goes to every component whose features use
/// it: New Component puts the feature (`component`, `started_component`) in the new component
/// and leaves its sketch behind. A component left with nothing but sketches that others took is
/// not a part of its own.
fn group<'a>(features: &[(usize, &'a Value)]) -> Result<Grouped<'a>, Error> {
    let is_sketch = |row: &Value| text(row, "type") == Some("sketch");
    let mut solid = HashSet::new();
    let mut users: HashMap<u64, BTreeSet<u64>> = HashMap::new();
    let mut seen = HashSet::new();
    for (_, row) in features {
        let component = component_of(row);
        seen.insert(component);
        if seen.len() > MAX_COMPONENTS {
            return Err(too_many_components());
        }
        if !is_sketch(row) {
            solid.insert(component);
            for sketch in sketches_of(row) {
                users.entry(sketch).or_default().insert(component);
            }
        }
    }
    let mut grouped = Grouped {
        order: Vec::new(),
        groups: HashMap::new(),
        unshared: HashSet::new(),
    };
    let mut shared = 0;
    for &(index, row) in features {
        let own = component_of(row);
        let mut others: Vec<u64> = row
            .get("id")
            .and_then(Value::as_u64)
            .filter(|_| is_sketch(row))
            .and_then(|id| users.get(&id))
            .map(|users| users.iter().copied().filter(|c| *c != own).collect())
            .unwrap_or_default();
        if !is_sketch(row) || solid.contains(&own) || others.is_empty() {
            others.insert(0, own);
        }
        for (n, component) in others.into_iter().enumerate() {
            if n > 0 {
                shared += 1;
                if shared > MAX_SHARED_SKETCHES {
                    grouped.unshared.insert(component);
                    continue;
                }
            }
            grouped
                .groups
                .entry(component)
                .or_insert_with(|| {
                    grouped.order.push(component);
                    Vec::new()
                })
                .push((index, row));
        }
    }
    Ok(grouped)
}

/// The values the rows of one part read.
fn read_by(
    rows: &[(usize, &Value)],
    values: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut read = BTreeMap::new();
    for (_, row) in rows {
        for input in inputs::of(row) {
            let Some(Value::String(source)) = row.pointer(&input.pointer) else {
                continue;
            };
            for name in expr::names(source) {
                if let Some(value) = values.get(&name) {
                    read.insert(name, value.clone());
                }
            }
        }
    }
    read
}

/// Notes for what the design holds that a rebuild script does not carry.
fn carried(document: &Value, notes: &mut Vec<String>) {
    fn filled(value: &Value) -> bool {
        match value {
            Value::Null | Value::Bool(false) => false,
            Value::Array(a) => !a.is_empty(),
            Value::Object(o) => o.values().any(filled),
            _ => true,
        }
    }
    for (keys, what) in [
        (&["assembly"][..], "joints"),
        (&["cable_routes"], "cable routes"),
        (&["appearances"], "appearances"),
        (
            &["materials", "file_materials", "user_materials"],
            "materials",
        ),
        (&["configs"], "other configurations"),
        (&["drawings"], "drawings"),
        (
            &["canvases", "point_clouds"],
            "reference images and point clouds",
        ),
        (&["notes", "annotations"], "notes and annotations"),
        (&["welds"], "welds"),
        (&["links"], "links to other designs"),
        (&["text_params"], "text parameters"),
    ] {
        if keys.iter().any(|key| document.get(key).is_some_and(filled)) {
            notes.push(format!("{what} are not carried over"));
        }
    }
}

/// The value of a parameter as the writers' rows use it.
fn quantity(parameter: &SavedParameter) -> Option<(String, String)> {
    let value = parameter.value?;
    let unit = match expr::kind_of_unit(&parameter.unit) {
        InputKind::Length => " mm",
        InputKind::Angle => " deg",
        InputKind::Unitless => "",
        InputKind::Other => return None,
    };
    Some((parameter.name.clone(), format!("{value}{unit}")))
}

/// Reads the parameters and the named feature inputs, and evaluates them. In a design whose
/// unit is not the millimeter, inputs that hold bare numbers are rewritten in millimeters.
fn parameters(document: &mut Value, notes: &mut Vec<String>) -> Result<Vec<SavedParameter>, Error> {
    let scale = expr::length_scale(text(document, "units").unwrap_or("mm"));
    let mut sources = Vec::new();
    for row in list(document, "params") {
        let (Some(name), Some(expression)) = (text(row, "name"), text(row, "expr")) else {
            return Err(unreadable("a parameter has no name or expression"));
        };
        let unit = text(row, "unit").unwrap_or("mm");
        sources.push(expr::Source {
            name: name.to_owned(),
            expression: expression.to_owned(),
            unit: unit.to_owned(),
            model: row.get("model").and_then(Value::as_bool) == Some(true),
            refused: None,
        });
    }
    let design_unit = text(document, "units").unwrap_or("mm");
    for row in list(document, "features") {
        let kind = text(row, "type").unwrap_or("unknown");
        let known = inputs::known(row);
        let why = match known {
            Some(_) => format!("this input of a {kind} feature is not read yet"),
            None => format!("it is an input of a {kind} feature, which is not supported yet"),
        };
        let mut fields = known
            .into_iter()
            .flatten()
            .filter(|input| input.role == Role::Input);
        for name in list(row, "param_names") {
            let input = fields.next();
            let Some(name) = name.as_str().filter(|name| !name.is_empty()) else {
                continue;
            };
            let source = input.and_then(|input| match row.pointer(&input.pointer) {
                Some(Value::String(text)) => Some((input.kind, text.clone())),
                Some(Value::Number(number)) => Some((input.kind, number.to_string())),
                _ => None,
            });
            sources.push(match source {
                // As SolidCraft lists it: a bare number is in millimeters, and only an
                // expression reads bare numbers in the design's unit.
                Some((kind, expression)) => expr::Source {
                    name: name.to_owned(),
                    unit: match kind {
                        InputKind::Length if !expr::is_literal(&expression) => design_unit,
                        kind => kind.unit(),
                    }
                    .to_owned(),
                    expression,
                    model: true,
                    refused: None,
                },
                None => expr::Source {
                    name: name.to_owned(),
                    expression: String::new(),
                    unit: String::new(),
                    model: true,
                    refused: Some(why.clone()),
                },
            });
        }
    }
    if sources.len() > MAX_PARAMETERS {
        return Err(unreadable(
            "designs with more than 100000 parameters are not supported yet",
        ));
    }
    if let Some(twice) = repeated(&sources) {
        return Err(unreadable(format!(
            "two parameters are called {twice:?}; open and save the design in a current SolidCraft"
        )));
    }
    let values = expr::resolve(&sources, scale);
    let comments: HashMap<String, String> = list(document, "params")
        .iter()
        .filter_map(|row| {
            Some((
                text(row, "name")?.to_owned(),
                text(row, "comment")?.to_owned(),
            ))
        })
        .collect();
    let mut parameters = Vec::with_capacity(sources.len());
    let mut failed = 0_usize;
    for source in sources {
        let value = match values.get(&source.name) {
            Some(Ok(value)) => Some(expr::reported(*value, expr::kind_of_unit(&source.unit))),
            Some(Err(why)) => {
                failed += 1;
                if failed <= 5 {
                    notes.push(format!(
                        "parameter {:?} was not evaluated: {why}",
                        source.name
                    ));
                }
                None
            }
            None => None,
        };
        parameters.push(SavedParameter {
            comment: comments.get(&source.name).cloned().unwrap_or_default(),
            name: source.name,
            expression: source.expression,
            unit: source.unit,
            value,
            model: source.model,
        });
    }
    if failed > 5 {
        notes.push(format!("{} more parameters were not evaluated", failed - 5));
    }
    if (scale - 1.0).abs() > f64::EPSILON {
        in_millimeters(document, &values, scale, notes);
    }
    Ok(parameters)
}

/// The first parameter name used twice.
fn repeated(sources: &[expr::Source]) -> Option<&str> {
    let mut seen = BTreeSet::new();
    sources
        .iter()
        .map(|source| source.name.as_str())
        .find(|name| !seen.insert(*name))
}

/// Rewrites every length whose value depends on the design's unit as millimeters.
fn in_millimeters(
    document: &mut Value,
    values: &HashMap<String, Result<expr::Value, String>>,
    scale: f64,
    notes: &mut Vec<String>,
) {
    let Some(rows) = document.get_mut("features").and_then(Value::as_array_mut) else {
        return;
    };
    let lookup = |name: &str| values.get(name).cloned();
    let mut changed = false;
    for row in rows {
        for input in inputs::of(row) {
            if input.kind != InputKind::Length {
                continue;
            }
            let Some(slot) = row.pointer_mut(&input.pointer) else {
                continue;
            };
            // A plain number is already in millimeters.
            let Value::String(text) = slot else {
                continue;
            };
            if expr::is_literal(text) {
                continue;
            }
            let read = |scale| expr::evaluate(text, &lookup, InputKind::Length, scale);
            let (Ok(in_unit), Ok(in_mm)) = (read(scale), read(1.0)) else {
                continue;
            };
            if in_unit.to_bits() != in_mm.to_bits() {
                *text = format!("{} mm", expr::rounded(in_unit));
                changed = true;
            }
        }
    }
    if changed {
        notes.push(
            "expressions that read bare numbers in the design's unit were written in millimeters, so those inputs no longer follow them"
                .to_owned(),
        );
    }
}

/// `rows` with every expression replaced by its value, for a writer that cannot evaluate them:
/// lengths as `12 mm`, angles as `30 deg`, counts as `3`, and positions as numbers.
pub fn evaluated_rows(rows: &[Value], parameters: &[SavedParameter]) -> Result<Vec<Value>, String> {
    let known: HashMap<&str, Option<expr::Value>> = parameters
        .iter()
        .map(|p| {
            (
                p.name.as_str(),
                p.value.map(|v| expr::from_reported(v, &p.unit)),
            )
        })
        .collect();
    let lookup = |name: &str| {
        known
            .get(name)
            .map(|value| value.ok_or_else(|| format!("parameter {name:?} has no value")))
    };
    let mut rows = rows.to_vec();
    for row in &mut rows {
        let name = text(row, "name").unwrap_or("feature").to_owned();
        for input in inputs::of(row) {
            // Inside a sheet rule, `Thickness` is the rule's own, whatever the design's
            // parameters are named. The thickness comes first, so it is a value by now.
            let thickness = (input.pointer == "/sheet_rule/bend_radius")
                .then(|| row.pointer("/sheet_rule/thickness").and_then(Value::as_str))
                .flatten()
                .and_then(|text| expr::evaluate(text, &lookup, InputKind::Length, 1.0).ok())
                .map(|value| expr::from_reported(value, "mm"));
            let Some(slot) = row.pointer_mut(&input.pointer) else {
                continue;
            };
            let Value::String(source) = slot else {
                continue;
            };
            let own = |name: &str| match thickness {
                Some(value) if name == "Thickness" => Some(Ok(value)),
                _ => lookup(name),
            };
            let value = expr::evaluate(source, &own, input.kind, 1.0)
                .map_err(|why| format!("feature {name:?}: {why}"))?;
            let value = expr::rounded(value);
            *slot = match (input.role, input.kind) {
                (Role::Placement, _) => Value::from(value),
                (Role::Input, InputKind::Length) => Value::from(format!("{value} mm")),
                (Role::Input, InputKind::Angle) => Value::from(format!("{value} deg")),
                (Role::Input, _) => Value::from(format!("{value}")),
            };
        }
    }
    Ok(rows)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests;
