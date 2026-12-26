//! Copies of `design_history.FCStd` whose PartDesign Body has a Placement of its own, built in
//! memory: the Placement goes into the document, and into the root location of the Body's
//! stored shape, as FreeCAD writes both.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Where a Body stands: its position, its rotation as FreeCAD writes it, and the same rotation
/// as rows.
#[derive(Clone, Copy)]
pub struct Stand {
    pub position: [f64; 3],
    pub quaternion: [f64; 4],
    pub rows: [[f64; 3]; 3],
}

const THIRD: f64 = 1.0 / 3.0;

/// No turn.
pub const LEVEL: ([f64; 4], [[f64; 3]; 3]) = (
    [0.0, 0.0, 0.0, 1.0],
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
);

/// 60 degrees about the diagonal (1, 1, 1): X goes to (2, 2, -1)/3, Y to (-1, 2, 2)/3, and Z to
/// (2, -1, 2)/3.
pub fn tilted() -> ([f64; 4], [[f64; 3]; 3]) {
    let part = 1.0 / 12.0_f64.sqrt();
    (
        [part, part, part, 0.75_f64.sqrt()],
        [
            [2.0 * THIRD, -THIRD, 2.0 * THIRD],
            [2.0 * THIRD, 2.0 * THIRD, -THIRD],
            [-THIRD, 2.0 * THIRD, 2.0 * THIRD],
        ],
    )
}

impl Stand {
    pub fn new(position: [f64; 3], (quaternion, rows): ([f64; 4], [[f64; 3]; 3])) -> Self {
        Self {
            position,
            quaternion,
            rows,
        }
    }

    /// Where a point of the Body's own frame stands.
    pub fn point(&self, local: [f64; 3]) -> [f64; 3] {
        let turned = self.direction(local);
        [0, 1, 2].map(|axis| turned[axis] + self.position[axis])
    }

    pub fn direction(&self, local: [f64; 3]) -> [f64; 3] {
        self.rows
            .map(|row| row[0] * local[0] + row[1] * local[1] + row[2] * local[2])
    }
}

const UNPLACED: &str = r#"Px="0.0000000000000000" Py="0.0000000000000000" Pz="0.0000000000000000" Q0="0.0000000000000000" Q1="0.0000000000000000" Q2="0.0000000000000000" Q3="1.0000000000000000""#;

/// The files of a FreeCAD document, in memory.
pub struct Document(BTreeMap<String, Vec<u8>>);

impl Document {
    /// The fixture as it is: one Body at the origin with a 24 x 16 x 10 mm pad, a pocket of 6 mm
    /// diameter and depth at (12, 8), and a 1 mm fillet.
    pub fn fixture() -> Self {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../dutchman-core/tests/fixtures/design_history.FCStd");
        let mut archive = zip::ZipArchive::new(std::fs::File::open(source).unwrap()).unwrap();
        let mut files = BTreeMap::new();
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).unwrap();
            let name = entry.name().unwrap().into_owned();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            files.insert(name, bytes);
        }
        Self(files)
    }

    fn text(&self, name: &str) -> String {
        String::from_utf8(self.0[name].clone()).unwrap()
    }

    fn set(&mut self, name: &str, text: String) {
        self.0.insert(name.to_owned(), text.into_bytes());
    }

    /// Give the Body `name`, whose shape is the file `shape`, a Placement.
    pub fn place(&mut self, name: &str, shape: &str, stand: &Stand) {
        let text = self.text("Document.xml");
        let start = text.find(&format!("<Object name=\"{name}\"")).unwrap();
        let (before, after) = text.split_at(start);
        assert!(after.contains(UNPLACED));
        let [x, y, z] = stand.position;
        let [a, b, c, w] = stand.quaternion;
        let stated = format!(r#"Px="{x}" Py="{y}" Pz="{z}" Q0="{a}" Q1="{b}" Q2="{c}" Q3="{w}""#);
        let placed = format!("{before}{}", after.replacen(UNPLACED, &stated, 1));
        self.set("Document.xml", placed);

        let text = self.text(shape);
        let count: usize = text
            .split_once("Locations ")
            .and_then(|(_, rest)| rest.split_whitespace().next())
            .unwrap()
            .parse()
            .unwrap();
        let location: String = stand
            .rows
            .iter()
            .zip(stand.position)
            .map(|([a, b, c], d)| format!("{a} {b} {c} {d} \n"))
            .collect();
        let next = count + 1;
        let text = text
            .replacen(
                &format!("Locations {count}"),
                &format!("Locations {next}"),
                1,
            )
            .replacen("Curve2ds", &format!("1\n{location}Curve2ds"), 1);
        let root = text.trim_end().rfind("+1 1").unwrap();
        self.set(shape, format!("{}+1 {next} \n", &text[..root]));
    }

    /// Add a second Body, `BodyB`, that repeats the first and its steps under names of its own.
    pub fn add_second_body(&mut self) {
        let text = self.text("Document.xml");
        let between = |from: &str, to: &str| {
            let start = text.find(from).unwrap();
            let end = start + text[start..].find(to).unwrap();
            text[start..end].to_owned()
        };
        let first = r#"<Object type="App::FeaturePython""#;
        let depends = between(r#"<ObjectDeps Name="Body""#, first);
        let listed = between(r#"<Object type="PartDesign::Body""#, "</Objects>");
        let data = between(r#"<Object name="Body""#, "</ObjectData>");
        let names: Vec<&str> = listed
            .split(" name=\"")
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
            .collect();
        assert_eq!(names.len(), 14);
        let renamed = |text: &str| {
            let mut text = text.replace("file=\"", "file=\"B_");
            for name in &names {
                for (before, after) in [
                    ("<Object name=\"", ""),
                    ("Name=\"", ""),
                    ("value=\"", ""),
                    (" name=\"", " id="),
                ] {
                    text = text.replace(
                        &format!("{before}{name}\"{after}"),
                        &format!("{before}{name}B\"{after}"),
                    );
                }
            }
            text
        };
        let mut listed_again = renamed(&listed);
        for id in (2..=15).rev() {
            listed_again =
                listed_again.replace(&format!("id=\"{id}\""), &format!("id=\"{}\"", id + 14));
        }
        let text = text
            .replacen(first, &format!("{}{first}", renamed(&depends)), 1)
            .replacen("</Objects>", &format!("{listed_again}</Objects>"), 1)
            .replacen(
                "</ObjectData>",
                &format!("{}</ObjectData>", renamed(&data)),
                1,
            )
            .replacen("<Objects Count=\"15\"", "<Objects Count=\"29\"", 1)
            .replacen("<ObjectData Count=\"15\"", "<ObjectData Count=\"29\"", 1);
        self.set("Document.xml", text);
        let copies: Vec<_> = self
            .0
            .iter()
            .filter(|(name, _)| !matches!(name.as_str(), "Document.xml" | "StringHasher.Table.txt"))
            .map(|(name, bytes)| (format!("B_{name}"), bytes.clone()))
            .collect();
        self.0.extend(copies);
    }

    /// Put the Body in an App::Part that stands `x` mm along X.
    pub fn put_in_a_part(&mut self, x: f64) {
        let data = format!(
            r#"<Object name="Part"><Properties Count="4" TransientCount="0">
<Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="Body"/></LinkList></Property>
<Property name="Label" type="App::PropertyString"><String value="Part"/></Property>
<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="{x}" Py="0.0" Pz="0.0" Q0="0.0" Q1="0.0" Q2="0.0" Q3="1.0"/></Property>
<Property name="Visibility" type="App::PropertyBool"><Bool value="true"/></Property>
</Properties></Object></ObjectData>"#
        );
        let first = r#"<Object type="App::FeaturePython""#;
        let depends = r#"<ObjectDeps Name="Part" Count="1"><Dep Name="Body"/></ObjectDeps>"#;
        let text = self
            .text("Document.xml")
            .replacen(first, &format!("{depends}{first}"), 1)
            .replacen(
                "</Objects>",
                r#"<Object type="App::Part" name="Part" id="16" /></Objects>"#,
                1,
            )
            .replacen("</ObjectData>", &data, 1)
            .replacen("<Objects Count=\"15\"", "<Objects Count=\"16\"", 1)
            .replacen("<ObjectData Count=\"15\"", "<ObjectData Count=\"16\"", 1);
        self.set("Document.xml", text);
    }

    /// Write the document to `dir`.
    pub fn write(&self, dir: &Path) -> PathBuf {
        let path = dir.join("placed.FCStd");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        for (name, bytes) in &self.0 {
            writer
                .start_file(name.as_str(), zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
        path
    }
}
