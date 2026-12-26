//! What a model costs to read, in time and memory.
//!
//! Each face of the file becomes a face, a surface, a loop, one coedge per corner, and a color
//! binding. Each edge becomes an edge and a curve, and each corner a vertex and a point. A record
//! is as large as its largest kind of geometry, and its ID is a text of its own on top.
//! [`what_a_file_costs`] prints the sizes and the counts, and what each step takes.

use crate::time::Instant;
use std::mem::size_of;
use std::path::Path;

use super::*;
use crate::Format;

/// The file to read, as a path. The test does nothing without it.
const FILE: &str = "DUTCHMAN_SKETCHUP_FILE";

/// The bytes of a record in its list, without its ID text or other lists it holds.
fn record_sizes() -> [(&'static str, usize); 11] {
    [
        ("face", size_of::<Face>()),
        ("surface", size_of::<Surface>()),
        ("loop", size_of::<Loop>()),
        ("coedge", size_of::<Coedge>()),
        ("edge", size_of::<Edge>()),
        ("curve", size_of::<Curve>()),
        ("vertex", size_of::<Vertex>()),
        ("point", size_of::<Point>()),
        ("binding", size_of::<AppearanceBinding>()),
        ("face in the file", size_of::<dutchman_skp::Face>()),
        ("corner in the file", size_of::<dutchman_skp::Point>()),
    ]
}

/// The most memory the test has held during the process, in megabytes. Nothing where
/// the system does not say.
fn peak() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("VmHWM:"))?;
    let kilobytes: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kilobytes / 1024)
}

fn step<T>(name: &str, work: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = work();
    let seconds = start.elapsed().as_secs_f64();
    match peak() {
        Some(peak) => println!("{name}: {seconds:.1} s, peak {peak} MB"),
        None => println!("{name}: {seconds:.1} s"),
    }
    result
}

fn print_records(ir: &CadIr) {
    let geometry = &ir.geometry;
    let counts = [
        ("bodies", geometry.bodies.len()),
        ("shells", geometry.shells.len()),
        ("faces", geometry.faces.len()),
        ("surfaces", geometry.surfaces.len()),
        ("loops", geometry.loops.len()),
        ("coedges", geometry.coedges.len()),
        ("edges", geometry.edges.len()),
        ("curves", geometry.curves.len()),
        ("vertices", geometry.vertices.len()),
        ("points", geometry.points.len()),
        ("bindings", ir.model.appearance_bindings.len()),
        ("definitions", ir.model.product_definitions.len()),
        ("placements", ir.model.occurrences.len()),
    ];
    for (what, count) in counts {
        println!("{what}: {count}");
    }
}

/// Counts repeated source shapes independently of their placement count.
fn print_copies(bytes: &[u8]) {
    let limits = dutchman_skp::Limits {
        max_bytes: MAX_INPUT_BYTES,
        ..Default::default()
    };
    let options = dutchman_skp::Options {
        cylinders: true,
        wires: true,
        sew: true,
        cells: true,
        ..Default::default()
    };
    let document = dutchman_skp::read_with(bytes, &limits, &options).unwrap();
    let document = with_rigid_placements(&document, &limits).unwrap();
    let mut different = BTreeSet::new();
    for part in &document.parts {
        let mut shape = DefaultHasher::new();
        for body in &part.bodies {
            for face in body.all_faces() {
                for outline in std::iter::once(&face.outer).chain(&face.holes) {
                    outline.len().hash(&mut shape);
                    for &at in outline {
                        corner(at).hash(&mut shape);
                    }
                }
                face.color.hash(&mut shape);
            }
        }
        different.insert(shape.finish());
    }
    println!(
        "parts: {}, distinct face sets: {}, placements: {}",
        document.parts.len(),
        different.len(),
        document.instances.len()
    );
}

/// Prints the time and the peak memory of each step for the file that `DUTCHMAN_SKETCHUP_FILE`
/// names. Run it alone, as the peak is that of the whole process.
#[test]
#[ignore = "needs a file named in DUTCHMAN_SKETCHUP_FILE"]
fn what_a_file_costs() {
    let Some(path) = std::env::var_os(FILE) else {
        println!("set {FILE} to a SketchUp file");
        return;
    };
    for (what, size) in record_sizes() {
        println!("one {what}: {size} bytes");
    }
    let bytes = std::fs::read(Path::new(&path)).unwrap();
    print_copies(&bytes);
    let ir = step("neutral model", || {
        read(&bytes, "model", false, &mut Report::default())
            .unwrap()
            .0
    });
    print_records(&ir);
    drop(ir);
    // The same again with every check, as a conversion does it.
    let model = step("neutral model and checks", || {
        let path = Path::new("model.skp");
        let mut report = Report::default();
        crate::source::decode_source_bytes(Format::SketchUp, path, &bytes, false, &mut report, None)
            .unwrap()
    });
    let assembly = step("components", || {
        crate::assembly::local_assembly(&model).unwrap()
    });
    println!(
        "parts at the top level: {}",
        assembly.map_or(0, |assembly| assembly.parts.len())
    );
}
