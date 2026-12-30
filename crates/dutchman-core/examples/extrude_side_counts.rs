//! Counts the extrudes whose two sides are easy to mix up, over any number of designs.
//!
//! ```text
//! cargo run -p dutchman-core --features freecad --example extrude_side_counts -- <file or folder>...
//! ```
//!
//! It writes no file. The output holds only numbers, with a running number for each design and no
//! file, feature, or part name, so it can run over private designs and be shared.
//!
//! - `two_sided`: extrudes with a blind length on each side of the sketch plane. Suppressed ones
//!   count; ones with both ends on the same side of the plane don't.
//! - `against_normal`: of those, the ones whose first side runs against the sketch normal.
//! - `direction_unknown`: of `two_sided`, the ones whose sketch or direction isn't resolved.
//! - `first_side_parameter`: of `against_normal`, the ones with a parameter on the first side.
//! - `equal` and `unequal`: those, by whether the two lengths are the same.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use dutchman_core::{ir_wire, read, Format, Model, Report};
use serde_json::{json, Value};

/// How deep folders and sub-assemblies are followed.
const MAX_DEPTH: usize = 64;

#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Counts {
    two_sided: u64,
    against_normal: u64,
    direction_unknown: u64,
    first_side_parameter: u64,
    equal: u64,
    unequal: u64,
}

impl Counts {
    fn add(&mut self, other: Self) {
        for (sum, more) in [
            (&mut self.two_sided, other.two_sided),
            (&mut self.against_normal, other.against_normal),
            (&mut self.direction_unknown, other.direction_unknown),
            (&mut self.first_side_parameter, other.first_side_parameter),
            (&mut self.equal, other.equal),
            (&mut self.unequal, other.unequal),
        ] {
            *sum = sum.saturating_add(more);
        }
    }

    fn json(self) -> Value {
        json!({
            "two_sided": self.two_sided,
            "against_normal": self.against_normal,
            "direction_unknown": self.direction_unknown,
            "first_side_parameter": self.first_side_parameter,
            "equal": self.equal,
            "unequal": self.unequal,
        })
    }
}

fn rows<'a>(model: &'a Value, arena: &str) -> impl Iterator<Item = &'a Value> {
    model
        .get(arena)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn text<'a>(value: &'a Value, pointer: &str) -> Option<&'a str> {
    value.pointer(pointer)?.as_str()
}

/// The length of a blind side.
fn blind(extent: &Value, side: &str) -> Option<f64> {
    let termination = extent.get(side)?.get("termination")?;
    (text(termination, "/kind") == Some("blind"))
        .then(|| termination.get("length")?.as_f64())
        .flatten()
}

fn vector(value: Option<&Value>) -> Option<[f64; 3]> {
    let axis = |key: &str| value?.get(key)?.as_f64();
    Some([axis("x")?, axis("y")?, axis("z")?])
}

/// The sketch a profile is picked from.
fn profile_sketch(profile: &Value) -> Option<&str> {
    let planar = if text(profile, "/kind") == Some("planar") {
        profile.get("value")?
    } else {
        profile
    };
    let value = planar.get("value")?;
    value.as_str().or_else(|| text(value, "/sketch"))
}

/// Whether an extrude's first side runs against its sketch normal.
fn against(definition: &Value, normals: &BTreeMap<&str, [f64; 3]>) -> Option<bool> {
    match text(definition, "/direction/kind") {
        None | Some("profile_normal") => Some(false),
        Some("reversed_profile_normal") => Some(true),
        Some("explicit") => {
            let travel = vector(definition.pointer("/direction/vector"))?;
            let normal = normals.get(profile_sketch(definition.get("profile")?)?)?;
            let along: f64 = travel.iter().zip(normal).map(|(a, b)| a * b).sum();
            (along != 0.0).then_some(along < 0.0)
        }
        Some(_) => None,
    }
}

/// The counts of the history rows in one design's JSON view.
fn count_rows(model: &Value) -> Counts {
    let normals: BTreeMap<&str, [f64; 3]> = rows(model, "sketches")
        .filter_map(|sketch| {
            let normal = vector(sketch.pointer("/placement/frame/normal"))?;
            Some((text(sketch, "/id")?, normal))
        })
        .collect();
    let mut counts = Counts::default();
    for feature in rows(model, "features") {
        if text(feature, "/definition/value/kind") != Some("extrude") {
            continue;
        }
        let Some(definition) = feature.pointer("/definition/value/value") else {
            continue;
        };
        let extent = definition.get("extent").unwrap_or(&Value::Null);
        if text(extent, "/kind") != Some("two_sided") {
            continue;
        }
        let (Some(first), Some(second)) = (blind(extent, "first"), blind(extent, "second")) else {
            continue;
        };
        if first <= 0.0 || second <= 0.0 {
            continue;
        }
        counts.two_sided += 1;
        match against(definition, &normals) {
            Some(true) => counts.against_normal += 1,
            Some(false) => continue,
            None => {
                counts.direction_unknown += 1;
                continue;
            }
        }
        if extent
            .pointer("/first/termination/length_parameter")
            .is_none()
        {
            continue;
        }
        counts.first_side_parameter += 1;
        if (first - second).abs() <= 1e-6 * first.max(1.0) {
            counts.equal += 1;
        } else {
            counts.unequal += 1;
        }
    }
    counts
}

/// The counts of a design, or of every part of an assembly. `None` when a part can't be viewed.
fn count(model: &Model, depth: usize) -> Option<Counts> {
    let Some(assembly) = &model.assembly else {
        let view = ir_wire::to_value(&model.ir).ok()?;
        return Some(count_rows(view.get("model")?));
    };
    let mut counts = Counts::default();
    if depth < MAX_DEPTH {
        for part in &assembly.parts {
            counts.add(count(part, depth + 1)?);
        }
    }
    Some(counts)
}

/// The files `path` names: itself, or every design in the folder, in name order. A folder that
/// can't be listed stands for itself, so it counts as unreadable. Links are not followed.
fn files(path: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    if !path.is_dir() {
        found.push(path.to_owned());
        return;
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        found.push(path.to_owned());
        return;
    };
    let mut entries: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    entries.sort();
    for entry in entries {
        if entry.is_symlink() {
            continue;
        }
        if entry.is_dir() {
            if depth < MAX_DEPTH {
                files(&entry, depth + 1, found);
            }
        } else if Format::from_path(&entry).is_some() {
            found.push(entry);
        }
    }
}

fn main() {
    let mut inputs = Vec::new();
    for path in std::env::args_os().skip(1) {
        files(Path::new(&path), 0, &mut inputs);
    }
    if inputs.is_empty() {
        println!("Give one or more CAD files or folders. No CAD file was found.");
        return;
    }
    let (mut total, mut unreadable) = (Counts::default(), 0_u64);
    for (index, input) in inputs.iter().enumerate() {
        let counts = Format::from_path(input)
            .and_then(|format| read(format, input, &mut Report::default()).ok())
            .and_then(|model| count(&model, 0));
        let mut line = match counts {
            Some(counts) => {
                total.add(counts);
                counts.json()
            }
            None => {
                unreadable += 1;
                json!({"unreadable": 1})
            }
        };
        if let Some(fields) = line.as_object_mut() {
            fields.insert("file".to_owned(), json!(index + 1));
        }
        println!("{line}");
    }
    let mut line = total.json();
    if let Some(fields) = line.as_object_mut() {
        fields.insert("files".to_owned(), json!(inputs.len()));
        fields.insert("unreadable".to_owned(), json!(unreadable));
    }
    println!("{}", json!({ "total": line }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extrude(direction: Value, first: Value, second: Value) -> Value {
        json!({"definition": {"kind": "operation", "value": {"kind": "extrude", "value": {
            "profile": {"kind": "planar", "value": {"kind": "sketch_profiles",
                "value": {"sketch": "synthetic:sketch", "profiles": [0]}}},
            "direction": direction,
            "extent": {"kind": "two_sided", "first": first, "second": second}}}}})
    }

    fn side(length: f64, bound: bool) -> Value {
        let mut termination = json!({"kind": "blind", "length": length});
        if bound {
            termination["length_parameter"] =
                json!({"kind": "parameter", "value": "synthetic:parameter"});
        }
        json!({"termination": termination})
    }

    #[test]
    fn only_first_sides_against_the_normal_with_a_parameter_are_split_by_length() {
        let along = || json!({"kind": "profile_normal"});
        let reversed = || json!({"kind": "reversed_profile_normal"});
        let explicit = |z: f64| json!({"kind": "explicit", "vector": {"x": 0.0, "y": 0.0, "z": z}});
        let model = json!({
            "sketches": [{"id": "synthetic:sketch", "placement": {"kind": "resolved", "frame": {
                "normal": {"x": 0.0, "y": 0.0, "z": -1.0}}}}],
            "features": [
                extrude(along(), side(7.0, true), side(2.0, true)),
                extrude(reversed(), side(7.0, true), side(2.0, false)),
                extrude(reversed(), side(5.0, true), side(5.0, true)),
                extrude(reversed(), side(7.0, false), side(2.0, true)),
                // This sketch faces down, so a sweep up runs against it.
                extrude(explicit(1.0), side(7.0, true), side(2.0, false)),
                extrude(explicit(-1.0), side(7.0, true), side(2.0, false)),
                extrude(json!({"kind": "unresolved"}), side(7.0, true), side(2.0, false)),
                // Not two blind sides around the plane.
                extrude(reversed(), side(7.0, true), side(-2.0, true)),
                extrude(
                    reversed(),
                    side(7.0, true),
                    json!({"termination": {"kind": "through_all"}}),
                ),
            ],
        });
        assert_eq!(
            count_rows(&model),
            Counts {
                two_sided: 7,
                against_normal: 4,
                direction_unknown: 1,
                first_side_parameter: 3,
                equal: 1,
                unequal: 2,
            }
        );
    }

    #[test]
    fn a_real_design_is_counted_and_a_folder_lists_only_designs() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let design = fixtures.join("extrude_two_sided_signs.f3d");
        let model = read(Format::FusionArchive, &design, &mut Report::default()).unwrap();
        let counts = count(&model, 0).unwrap();
        // One of its extrudes runs down 20 mm and up 5 mm, each set by a parameter.
        assert!(counts.unequal >= 1, "{counts:?}");
        assert_eq!(counts.first_side_parameter, counts.equal + counts.unequal);
        let mut found = Vec::new();
        files(&fixtures, 0, &mut found);
        assert!(found.contains(&design));
        assert!(!found.contains(&fixtures.join("README.md")));
    }
}
