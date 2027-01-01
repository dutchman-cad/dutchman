//! Test support: reads a written DXF file back and checks that it holds together.

use std::collections::{BTreeMap, BTreeSet};

/// One record of the file: what a group 0 starts, up to the next one.
#[derive(Clone, Debug)]
pub struct Record {
    pub section: String,
    pub kind: String,
    pub tags: Vec<(u16, String)>,
}

impl Record {
    pub fn all(&self, code: u16) -> impl Iterator<Item = &str> {
        self.tags
            .iter()
            .filter(move |(found, _)| *found == code)
            .map(|(_, value)| value.as_str())
    }

    pub fn text(&self, code: u16) -> Option<&str> {
        self.all(code).next()
    }

    pub fn number(&self, code: u16) -> f64 {
        self.text(code)
            .unwrap_or_else(|| panic!("{} has no group {code}: {self:?}", self.kind))
            .parse()
            .unwrap()
    }

    pub fn point(&self, code: u16) -> [f64; 2] {
        [self.number(code), self.number(code + 10)]
    }

    fn handle(&self) -> Option<&str> {
        // A dimension style has 5 for a setting of its own.
        if self.kind == "DIMSTYLE" {
            self.text(105)
        } else {
            self.text(5)
        }
    }
}

const SECTIONS: [&str; 6] = [
    "HEADER", "CLASSES", "TABLES", "BLOCKS", "ENTITIES", "OBJECTS",
];
const TABLES: [&str; 9] = [
    "VPORT",
    "LTYPE",
    "LAYER",
    "STYLE",
    "VIEW",
    "UCS",
    "APPID",
    "DIMSTYLE",
    "BLOCK_RECORD",
];

/// The parts of each entity's data after its common part, in order.
fn subclasses(entity: &str, dimension: Option<u16>) -> &'static [&'static str] {
    match (entity, dimension) {
        ("LINE", _) => &["AcDbLine"],
        ("ARC", _) => &["AcDbCircle", "AcDbArc"],
        ("CIRCLE", _) => &["AcDbCircle"],
        ("ELLIPSE", _) => &["AcDbEllipse"],
        ("LWPOLYLINE", _) => &["AcDbPolyline"],
        ("SPLINE", _) => &["AcDbSpline"],
        ("SOLID", _) => &["AcDbTrace"],
        ("TEXT", _) => &["AcDbText", "AcDbText"],
        ("MTEXT", _) => &["AcDbMText"],
        ("BLOCK", _) => &["AcDbBlockBegin"],
        ("ENDBLK", _) => &["AcDbBlockEnd"],
        ("DIMENSION", Some(0)) => &[
            "AcDbDimension",
            "AcDbAlignedDimension",
            "AcDbRotatedDimension",
        ],
        ("DIMENSION", Some(1)) => &["AcDbDimension", "AcDbAlignedDimension"],
        ("DIMENSION", Some(3)) => &["AcDbDimension", "AcDbDiametricDimension"],
        ("DIMENSION", Some(4)) => &["AcDbDimension", "AcDbRadialDimension"],
        _ => panic!("unexpected entity {entity}"),
    }
}

fn hex(handle: &str) -> u64 {
    u64::from_str_radix(handle, 16).unwrap_or_else(|_| panic!("{handle} is not a handle"))
}

/// The groups of each header variable, by its name.
type Header = BTreeMap<String, Vec<(u16, String)>>;

/// The groups of the file, each a code and its value.
fn groups(bytes: &[u8]) -> Vec<(u16, String)> {
    assert!(bytes.is_ascii());
    let text = std::str::from_utf8(bytes).unwrap();
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines.len() % 2, 0, "a code has no value");
    lines
        .chunks(2)
        .map(|pair| (pair[0].parse().unwrap(), pair[1].to_owned()))
        .collect()
}

/// Reads the file into records, checking the order of its sections.
fn records(bytes: &[u8]) -> (Header, Vec<Record>) {
    let mut header = Header::new();
    let mut variable = None;
    let mut found: Vec<Record> = Vec::new();
    let mut sections = Vec::new();
    let mut section: Option<String> = None;
    let mut opening = false;
    let mut ended = false;
    for (code, value) in groups(bytes) {
        assert!(!ended, "the file goes on after its end");
        if opening {
            assert_eq!(code, 2, "a section has no name");
            sections.push(value.clone());
            section = Some(value);
            opening = false;
            continue;
        }
        match (code, value.as_str()) {
            (0, "SECTION") => {
                assert!(section.is_none(), "a section starts inside another");
                opening = true;
            }
            (0, "ENDSEC") => {
                assert!(section.take().is_some(), "a section ends twice");
            }
            (0, "EOF") => {
                assert!(section.is_none(), "the file ends inside a section");
                ended = true;
            }
            _ if section.as_deref() == Some("HEADER") => {
                if code == 9 {
                    assert!(
                        header.insert(value.clone(), Vec::new()).is_none(),
                        "{value}"
                    );
                    variable = Some(value);
                } else {
                    let name = variable.as_ref().expect("a value before its name");
                    header.get_mut(name).unwrap().push((code, value));
                }
            }
            (0, _) => found.push(Record {
                section: section.clone().expect("a record outside every section"),
                kind: value,
                tags: Vec::new(),
            }),
            _ => found
                .last_mut()
                .expect("a group before every record")
                .tags
                .push((code, value)),
        }
    }
    assert!(ended, "the file has no end");
    assert_eq!(sections, SECTIONS);
    (header, found)
}

/// The records of each table, by table, after checking that each table is whole.
fn tables(records: &[Record]) -> BTreeMap<String, Vec<Record>> {
    let mut tables = BTreeMap::new();
    let mut open: Option<(String, usize, Vec<Record>)> = None;
    let mut order = Vec::new();
    for record in records.iter().filter(|record| record.section == "TABLES") {
        match record.kind.as_str() {
            "TABLE" => {
                assert!(open.is_none(), "a table starts inside another");
                let name = record.text(2).unwrap().to_owned();
                assert_eq!(record.text(100), Some("AcDbSymbolTable"));
                order.push(name.clone());
                open = Some((name, record.number(70) as usize, Vec::new()));
            }
            "ENDTAB" => {
                let (name, count, rows) = open.take().expect("a table ends twice");
                assert_eq!(rows.len(), count, "the {name} table states another count");
                let names: BTreeSet<_> = rows
                    .iter()
                    .map(|row| row.text(2).unwrap().to_ascii_lowercase())
                    .collect();
                assert_eq!(names.len(), rows.len(), "the {name} table repeats a name");
                tables.insert(name, rows);
            }
            kind => {
                let (name, _, rows) = open.as_mut().expect("a table record outside every table");
                assert_eq!(kind, name.as_str());
                let classes: Vec<_> = record.all(100).collect();
                assert_eq!(classes.len(), 2, "{record:?}");
                assert_eq!(classes[0], "AcDbSymbolTableRecord");
                rows.push(record.clone());
            }
        }
    }
    assert!(open.is_none(), "a table does not end");
    assert_eq!(order, TABLES);
    tables
}

/// Checks the whole file and returns the records of its ENTITIES section, in order. `blocks`
/// holds what each block draws, by name.
pub fn check(bytes: &[u8]) -> (Vec<Record>, BTreeMap<String, Vec<Record>>) {
    let (header, records) = records(bytes);
    assert_eq!(header["$ACADVER"], [(1, "AC1015".to_owned())]);
    let tables = tables(&records);

    // Every handle is its own record's, and the header names one that is still free.
    let mut handles = BTreeSet::new();
    for record in &records {
        if record.kind == "ENDTAB" {
            continue;
        }
        let handle = record
            .handle()
            .unwrap_or_else(|| panic!("no handle: {record:?}"));
        assert!(
            hex(handle) > 0 && handles.insert(hex(handle)),
            "handle {handle} is used twice"
        );
    }
    let free = hex(&header["$HANDSEED"][0].1);
    assert!(handles.iter().all(|handle| *handle < free));
    for record in &records {
        for (code, value) in &record.tags {
            if matches!(code, 330 | 340 | 350) && value != "0" {
                assert!(
                    handles.contains(&hex(value)),
                    "{code} {value} refers to nothing: {record:?}"
                );
            }
        }
    }

    let named = |table: &str| -> BTreeSet<String> {
        tables[table]
            .iter()
            .map(|row| row.text(2).unwrap().to_ascii_lowercase())
            .collect()
    };
    let (layers, line_types, styles) = (named("LAYER"), named("LTYPE"), named("STYLE"));
    let (dimension_styles, applications) = (named("DIMSTYLE"), named("APPID"));
    for required in ["byblock", "bylayer", "continuous"] {
        assert!(line_types.contains(required));
    }
    assert!(layers.contains("0") && applications.contains("acad"));
    for layer in &tables["LAYER"] {
        assert!(line_types.contains(&layer.text(6).unwrap().to_ascii_lowercase()));
    }
    for line_type in &tables["LTYPE"] {
        assert_eq!(line_type.number(73) as usize, line_type.all(49).count());
    }
    let block_handles: BTreeMap<_, _> = tables["BLOCK_RECORD"]
        .iter()
        .map(|row| (row.text(2).unwrap(), row.text(5).unwrap()))
        .collect();

    let mut blocks = BTreeMap::new();
    let mut open: Option<(String, Vec<Record>)> = None;
    for record in records.iter().filter(|record| record.section == "BLOCKS") {
        let owner = match record.kind.as_str() {
            "BLOCK" => {
                assert!(open.is_none(), "a block starts inside another");
                let name = record.text(2).unwrap().to_owned();
                assert_eq!(record.text(3), Some(name.as_str()));
                open = Some((name.clone(), Vec::new()));
                name
            }
            "ENDBLK" => {
                let (name, rows) = open.take().expect("a block ends twice");
                assert!(blocks.insert(name.clone(), rows).is_none(), "{name}");
                name
            }
            _ => {
                let (name, rows) = open.as_mut().expect("an entity outside every block");
                rows.push(record.clone());
                name.clone()
            }
        };
        assert_eq!(record.text(330), Some(block_handles[owner.as_str()]));
    }
    assert!(open.is_none(), "a block does not end");
    assert_eq!(blocks.len(), block_handles.len());

    let mut dimension_blocks = BTreeSet::new();
    for record in records
        .iter()
        .filter(|record| matches!(record.section.as_str(), "BLOCKS" | "ENTITIES"))
    {
        check_entity(record);
        assert!(layers.contains(&record.text(8).unwrap().to_ascii_lowercase()));
        if matches!(record.kind.as_str(), "TEXT" | "MTEXT") {
            assert!(styles.contains(&record.text(7).unwrap().to_ascii_lowercase()));
        }
        if let Some(application) = record.text(1001) {
            assert!(applications.contains(&application.to_ascii_lowercase()));
        }
        if record.kind == "DIMENSION" {
            assert!(dimension_styles.contains(&record.text(3).unwrap().to_ascii_lowercase()));
            let block = record.text(2).unwrap();
            assert!(dimension_blocks.insert(block), "{block} is used twice");
            // A program that does not work a dimension out itself shows its block, so the block
            // must hold the lines and arrows too.
            for kind in ["LINE", "SOLID"] {
                assert!(
                    blocks[block].iter().any(|part| part.kind == kind),
                    "a dimension without its drawing"
                );
            }
            // The block shows the dimension's text as plain lines, around the place that the
            // dimension states for it.
            let shown: Vec<_> = blocks[block]
                .iter()
                .filter(|part| part.kind == "TEXT")
                .collect();
            assert!(!shown.is_empty(), "a dimension without its text");
            let text: Vec<_> = shown.iter().filter_map(|part| part.text(1)).collect();
            let stated = record.text(1).unwrap();
            let stated = stated.replace("{\\H0.7x;\\S", "").replace("^ ", "/");
            assert_eq!(text.join("\\P"), stated.replace(";}", ""));
            let [x, y] = record.point(11);
            let (first, last) = (shown[0].point(11), shown[shown.len() - 1].point(11));
            let middle = (first[1] + last[1] + shown[0].number(40)) / 2.0;
            assert!((first[0] - x).abs() < 1e-9 && (middle - y).abs() < 1e-9);
        }
    }
    let own_blocks = blocks.keys().filter(|name| name.starts_with("*D")).count();
    assert_eq!(dimension_blocks.len(), own_blocks, "a block is not used");

    let mut objects = records.iter().filter(|record| record.section == "OBJECTS");
    let root = objects.next().expect("no root dictionary");
    assert_eq!(
        (root.kind.as_str(), root.text(330)),
        ("DICTIONARY", Some("0"))
    );
    assert!(root.all(3).any(|name| name == "ACAD_GROUP"));
    assert_eq!(root.all(3).count(), root.all(350).count());
    assert!(objects.all(|object| object.text(330) == root.text(5)));

    let page = block_handles["*Model_Space"];
    let entities: Vec<_> = records
        .iter()
        .filter(|record| record.section == "ENTITIES")
        .cloned()
        .collect();
    assert!(entities.iter().all(|entity| entity.text(330) == Some(page)));
    (entities, blocks)
}

/// Checks one entity's groups: the common ones first and in order, then its own parts, with
/// every number finite and every count right.
fn check_entity(record: &Record) {
    let start: Vec<u16> = record.tags.iter().take(5).map(|(code, _)| *code).collect();
    assert_eq!(start, [5, 330, 100, 8, 100], "{record:?}");
    let kind = (record.kind == "DIMENSION").then(|| record.number(70) as u16 & 7);
    let classes: Vec<_> = record.all(100).collect();
    assert_eq!(classes[0], "AcDbEntity");
    assert_eq!(classes[1..], *subclasses(&record.kind, kind), "{record:?}");
    for (code, value) in &record.tags {
        if matches!(code, 10..=59 | 1040) {
            assert!(value.parse::<f64>().unwrap().is_finite(), "{record:?}");
        }
    }
    let turn = |code| (0.0..=360.0).contains(&record.number(code));
    match record.kind.as_str() {
        "ARC" => assert!(turn(50) && turn(51) && record.number(40) > 0.0),
        "CIRCLE" => assert!(record.number(40) > 0.0),
        "ELLIPSE" => {
            let sweep = record.number(42) - record.number(41);
            assert!(sweep > 0.0 && sweep <= std::f64::consts::TAU * (1.0 + 1e-9));
            assert!(record.number(40) > 0.0 && record.number(40) <= 1.0);
        }
        "LWPOLYLINE" => assert_eq!(record.number(90) as usize, record.all(10).count()),
        "SPLINE" => {
            let points = record.all(10).count();
            assert_eq!(record.number(73) as usize, points);
            assert_eq!(record.number(72) as usize, record.all(40).count());
            assert_eq!(
                record.number(72) as usize,
                points + record.number(71) as usize + 1
            );
            let rational = record.number(70) as u16 & 4 != 0;
            assert_eq!(record.all(41).count(), if rational { points } else { 0 });
        }
        "TEXT" | "MTEXT" => assert!(record.number(40) > 0.0),
        _ => {}
    }
}
