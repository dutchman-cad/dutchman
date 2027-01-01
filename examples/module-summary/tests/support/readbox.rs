//! Test-only: a module that reads an invented text file, a list of boxes, and writes a
//! placed-parts package. It behaves in the way its file name says (`dutchman-boxes` reads well;
//! `dutchman-slow`, `dutchman-fail` and the others do not).
//!
//! The file has one box a line: `name width depth height x y z`, in mm. Lines that are empty or
//! start with `#` are skipped. Every program run leaves `<program>.ran` beside it, so a test can
//! tell that Dutchman started the module. It is not an example to copy: see `src/main.rs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write;
use std::path::Path;
use std::time::Duration;

use serde_json::json;

fn main() {
    let exe = std::env::current_exe().unwrap();
    let stem = exe.file_stem().unwrap().to_string_lossy().into_owned();
    let mode = stem.strip_prefix("dutchman-").unwrap().to_owned();
    let mut ran = exe.clone().into_os_string();
    ran.push(".ran");
    std::fs::write(ran, "").unwrap();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("info") => {
            let reads = if mode == "readstep" { "step" } else { "boxes" };
            println!(
                "{}",
                json!({"schema": "dutchman.module-info/1", "name": mode, "version": "0.4.2",
                       "interface": 1, "extensions": [reads]})
            );
        }
        Some("read") => read(&mode, Path::new(&args[1]), Path::new(&args[3])),
        _ => std::process::exit(2),
    }
}

fn read(mode: &str, input: &Path, out: &Path) {
    match mode {
        "slow" => {
            std::thread::sleep(Duration::from_secs(60));
            return;
        }
        "fail" => {
            println!(
                "{}",
                json!({"ok": false, "message": "this is not a list of boxes"})
            );
            std::process::exit(1);
        }
        "flood" => {
            let chunk = vec![b'x'; 65536];
            let mut stdout = std::io::stdout();
            for _ in 0..1024 {
                if stdout.write_all(&chunk).is_err() {
                    return;
                }
            }
            return;
        }
        "nomanifest" => {
            println!("{}", json!({"ok": true}));
            return;
        }
        _ => {}
    }
    let text = std::fs::read_to_string(input).unwrap();
    let mut models: BTreeMap<String, [f64; 3]> = BTreeMap::new();
    let mut parts = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split_whitespace().collect();
        let number = |i: usize| fields[i].parse::<f64>().unwrap();
        let size = [number(1), number(2), number(3)];
        let id = format!("box-{}x{}x{}", size[0], size[1], size[2]);
        models.insert(id.clone(), size);
        parts.push(json!({"name": fields[0], "model": id,
            "transform": [[1, 0, 0, number(4)], [0, 1, 0, number(5)], [0, 0, 1, number(6)]]}));
    }
    let mut entries = Vec::new();
    for (id, size) in &models {
        let file = if mode == "escape" {
            "../outside.step".to_owned()
        } else {
            format!("{id}.step")
        };
        if mode != "escape" {
            std::fs::write(out.join(&file), box_step(*size)).unwrap();
        }
        entries.push(json!({"id": id, "file": file}));
    }
    let manifest = json!({"schema": "dutchman.parts/1", "ok": true, "name": "Boxes",
        "units": "mm", "models": entries, "parts": parts,
        "notes": [{"severity": "Info", "message": "read from a list of boxes"}]});
    std::fs::write(out.join("manifest.json"), manifest.to_string()).unwrap();
    println!("{}", json!({"ok": true}));
    eprintln!("read {} boxes", parts.len());
}

/// Numbered STEP entities.
#[derive(Default)]
struct Step(Vec<String>);

impl Step {
    fn add(&mut self, entity: String) -> usize {
        self.0.push(entity);
        self.0.len()
    }

    fn point(&mut self, p: [f64; 3]) -> usize {
        self.add(format!(
            "CARTESIAN_POINT('',({:?},{:?},{:?}))",
            p[0], p[1], p[2]
        ))
    }

    fn direction(&mut self, d: [f64; 3]) -> usize {
        self.add(format!("DIRECTION('',({:?},{:?},{:?}))", d[0], d[1], d[2]))
    }

    fn placement(&mut self, origin: [f64; 3], axis: [f64; 3], reference: [f64; 3]) -> usize {
        let (p, a, r) = (
            self.point(origin),
            self.direction(axis),
            self.direction(reference),
        );
        self.add(format!("AXIS2_PLACEMENT_3D('',#{p},#{a},#{r})"))
    }
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    [v[0] / len, v[1] / len, v[2] / len]
}

/// A closed box with a corner at the origin, as STEP text.
fn box_step(size: [f64; 3]) -> String {
    let [x, y, z] = size;
    let v = [
        [0.0, 0.0, 0.0],
        [x, 0.0, 0.0],
        [x, y, 0.0],
        [0.0, y, 0.0],
        [0.0, 0.0, z],
        [x, 0.0, z],
        [x, y, z],
        [0.0, y, z],
    ];
    // Vertex loops, counter-clockwise seen from outside.
    let faces = [
        [0, 3, 2, 1],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [1, 2, 6, 5],
        [2, 3, 7, 6],
        [3, 0, 4, 7],
    ];
    let mut w = Step::default();
    let vertices: Vec<usize> = v
        .iter()
        .map(|p| {
            let point = w.point(*p);
            w.add(format!("VERTEX_POINT('',#{point})"))
        })
        .collect();
    let mut edges: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let mut shell = Vec::new();
    for face in faces {
        let mut oriented = Vec::new();
        for k in 0..4 {
            let (a, b) = (face[k], face[(k + 1) % 4]);
            let key = (a.min(b), a.max(b));
            let edge = match edges.get(&key) {
                Some(edge) => *edge,
                None => {
                    let (from, to) = (v[key.0], v[key.1]);
                    let length = {
                        let d = sub(to, from);
                        (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
                    };
                    let p = w.point(from);
                    let dir = w.direction(unit(sub(to, from)));
                    let vector = w.add(format!("VECTOR('',#{dir},{length:?})"));
                    let line = w.add(format!("LINE('',#{p},#{vector})"));
                    let edge = w.add(format!(
                        "EDGE_CURVE('',#{},#{},#{line},.T.)",
                        vertices[key.0], vertices[key.1]
                    ));
                    edges.insert(key, edge);
                    edge
                }
            };
            let sense = if a < b { ".T." } else { ".F." };
            oriented.push(w.add(format!("ORIENTED_EDGE('',*,*,#{edge},{sense})")));
        }
        let list: Vec<String> = oriented.iter().map(|e| format!("#{e}")).collect();
        let edge_loop = w.add(format!("EDGE_LOOP('',({}))", list.join(",")));
        let bound = w.add(format!("FACE_OUTER_BOUND('',#{edge_loop},.T.)"));
        let (p0, p1, p2) = (v[face[0]], v[face[1]], v[face[2]]);
        let (d1, d2) = (sub(p1, p0), sub(p2, p1));
        let normal = [
            d1[1] * d2[2] - d1[2] * d2[1],
            d1[2] * d2[0] - d1[0] * d2[2],
            d1[0] * d2[1] - d1[1] * d2[0],
        ];
        let frame = w.placement(p0, unit(normal), unit(d1));
        let plane = w.add(format!("PLANE('',#{frame})"));
        shell.push(w.add(format!("ADVANCED_FACE('',(#{bound}),#{plane},.T.)")));
    }
    let list: Vec<String> = shell.iter().map(|f| format!("#{f}")).collect();
    let closed = w.add(format!("CLOSED_SHELL('',({}))", list.join(",")));
    let brep = w.add(format!("MANIFOLD_SOLID_BREP('Box',#{closed})"));
    let origin = w.placement([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let length = w.add("( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )".into());
    let angle = w.add("( NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.) )".into());
    let solid = w.add("( NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT() )".into());
    let uncertainty = w.add(format!(
        "UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-06),#{length},'distance_accuracy_value','confusion accuracy')"
    ));
    let context = w.add(format!(
        "( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{uncertainty})) GLOBAL_UNIT_ASSIGNED_CONTEXT((#{length},#{angle},#{solid})) REPRESENTATION_CONTEXT('Context #1','3D Context with UNIT and UNCERTAINTY') )"
    ));
    let representation = w.add(format!(
        "ADVANCED_BREP_SHAPE_REPRESENTATION('',(#{origin},#{brep}),#{context})"
    ));
    let app = w.add("APPLICATION_CONTEXT('automotive design')".into());
    w.add(format!(
        "APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2000,#{app})"
    ));
    let product_context = w.add(format!("PRODUCT_CONTEXT('',#{app},'mechanical')"));
    let product = w.add(format!("PRODUCT('Box','Box','',(#{product_context}))"));
    w.add(format!(
        "PRODUCT_RELATED_PRODUCT_CATEGORY('part',$,(#{product}))"
    ));
    let formation = w.add(format!("PRODUCT_DEFINITION_FORMATION('','',#{product})"));
    let definition_context = w.add(format!(
        "PRODUCT_DEFINITION_CONTEXT('part definition',#{app},'design')"
    ));
    let definition = w.add(format!(
        "PRODUCT_DEFINITION('design','',#{formation},#{definition_context})"
    ));
    let shape = w.add(format!("PRODUCT_DEFINITION_SHAPE('','',#{definition})"));
    w.add(format!(
        "SHAPE_DEFINITION_REPRESENTATION(#{shape},#{representation})"
    ));
    let mut out = String::from("ISO-10303-21;\nHEADER;\n");
    out.push_str("FILE_DESCRIPTION(('Box'),'2;1');\n");
    out.push_str("FILE_NAME('Box','2000-01-01T00:00:00',(''),(''),'boxes','boxes','');\n");
    out.push_str("FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\nENDSEC;\nDATA;\n");
    for (i, line) in w.0.iter().enumerate() {
        let _ = writeln!(out, "#{}={line};", i + 1);
    }
    out.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    out
}
