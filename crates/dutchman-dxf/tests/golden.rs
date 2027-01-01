//! What each public TechDraw file is written as, read back from the written DXF.
//!
//! The expected entities were worked out by hand from the FreeCAD files: the template's SVG,
//! each view's place and scale, and each dimension's saved reference points and text place.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../src/check.rs"]
mod check;

use std::path::Path;

use check::Record;
use dutchman_core::Report;

const FRAME: [&str; 6] = [
    "LINE FRAME 10,10 10,287",
    "LINE FRAME 10,10 200,10",
    "LINE FRAME 10,287 200,287",
    "LINE FRAME 110,10 110,30",
    "LINE FRAME 110,30 200,30",
    "LINE FRAME 200,10 200,287",
];
const CURVES: [&str; 2] = ["ARC FRAME 20,267 r10 0..90", "CIRCLE FRAME 50,247 r10"];
const NOTE: &str = "MTEXT ANNOTATIONS 120,100 h5 at5 Synthetic box\\P30 x 20 x 10 mm";
const FRONT: [&str; 3] = [
    "DIMENSION DIMENSIONS aligned 35,190 95,190 line 95,340 text 155,340 value 30 x0.5 30",
    "DIMENSION DIMENSIONS linear 0 35,190 95,190 line 95,340 text 130,340 value 30 x0.5 30",
    "DIMENSION DIMENSIONS linear 90 95,170 95,190 line 155,190 text 155,340 value 10 x0.5 10",
];

/// The circle that the detail view puts on the front view, with its mark.
const DETAIL: [&str; 2] = [
    "CIRCLE VIEW_Front_DETAIL 65,180 r10",
    "TEXT VIEW_Front_DETAIL 72.513,187.513 h2.5 1",
];

/// A layer without the number that keeps views of one name apart.
fn layer(entity: &Record) -> String {
    let layer = entity.text(8).unwrap();
    match layer
        .strip_prefix("VIEW_")
        .and_then(|rest| rest.split_once('_'))
    {
        Some((_, name)) => format!("VIEW_{name}"),
        None => layer.to_owned(),
    }
}

/// A number to four places, without trailing zeros or a sign on zero.
fn short(value: f64) -> String {
    let rounded = (value * 1e4).round() / 1e4;
    format!("{}", if rounded == 0.0 { 0.0 } else { rounded })
}

fn at([x, y]: [f64; 2]) -> String {
    format!("{},{}", short(x), short(y))
}

/// One entity as a line of its kind, layer, and main values.
fn outline(entity: &Record) -> String {
    let number = |code| short(entity.number(code));
    let point = |code| at(entity.point(code));
    let text = entity.text(1).unwrap_or_default();
    let values = match entity.kind.as_str() {
        "LINE" => {
            let mut ends = [entity.point(10), entity.point(11)];
            ends.sort_by(|a, b| a.partial_cmp(b).unwrap());
            format!("{} {}", at(ends[0]), at(ends[1]))
        }
        "CIRCLE" => format!("{} r{}", point(10), number(40)),
        "ARC" => format!(
            "{} r{} {}..{}",
            point(10),
            number(40),
            number(50),
            number(51)
        ),
        "TEXT" => format!("{} h{} {text}", point(10), number(40)),
        "MTEXT" => format!("{} h{} at{} {text}", point(10), number(40), number(71)),
        "DIMENSION" => {
            let measure = match entity.number(70) as u16 & 7 {
                0 => format!(
                    "linear {} {} {} line {}",
                    number(50),
                    point(13),
                    point(14),
                    point(10)
                ),
                1 => format!("aligned {} {} line {}", point(13), point(14), point(10)),
                3 => format!("diameter {} {} leader {}", point(15), point(10), number(40)),
                4 => format!("radius {} {} leader {}", point(10), point(15), number(40)),
                other => panic!("dimension of kind {other}"),
            };
            let scale = entity
                .tags
                .windows(2)
                .find(|pair| pair[0] == (1070, "144".to_owned()))
                .map_or("1", |pair| pair[1].1.as_str());
            format!(
                "{measure} text {} value {} x{scale} {text}",
                point(11),
                number(42)
            )
        }
        other => panic!("unexpected {other}"),
    };
    format!("{} {} {values}", entity.kind, layer(entity))
}

/// Checks every page of a fixture against its expected entities, in any order.
fn assert_pages(fixture: &str, expected: &[(&str, Vec<&str>)]) {
    let input = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../dutchman-core/tests/fixtures/{fixture}.FCStd"));
    let model = dutchman_core::read_drawings(&input, &mut Report::default()).unwrap();
    let pages = dutchman_dxf::pages(
        &model,
        None,
        dutchman_dxf::Dimensions::Real,
        &mut Report::default(),
    )
    .unwrap();
    assert_eq!(pages.len(), expected.len(), "{fixture}");
    for (page, (name, expected)) in pages.iter().zip(expected) {
        assert_eq!(page.name, *name, "{fixture}");
        let (entities, _) = check::check(&page.bytes);
        let mut found: Vec<_> = entities.iter().map(outline).collect();
        found.sort();
        let mut expected: Vec<_> = expected.iter().map(|line| (*line).to_owned()).collect();
        expected.sort();
        assert_eq!(found, expected, "{fixture} {name}");
        assert_eq!(
            page.entities_per_layer.values().sum::<usize>(),
            entities.len(),
            "{fixture} {name}"
        );
    }
}

#[test]
fn a_box_with_a_length_and_a_note() {
    let mut lines = FRAME.to_vec();
    lines.extend(["TEXT TITLE_BLOCK 115,19 h2.8 Synthetic box", NOTE, FRONT[1]]);
    assert_pages("techdraw", &[("Page", lines)]);
}

#[test]
fn two_pages_with_a_note_each() {
    let page = |note| {
        let mut lines = FRAME.to_vec();
        lines.extend(["TEXT TITLE_BLOCK 115,19 h2.8 Synthetic box", note]);
        lines
    };
    assert_pages(
        "techdraw-pages",
        &[
            ("First", page("MTEXT ANNOTATIONS 20,30 h5 at5 First")),
            ("Second", page("MTEXT ANNOTATIONS 40,30 h5 at5 Second")),
        ],
    );
}

/// The border, title, note, and detail circle the three larger files share.
fn shared() -> Vec<&'static str> {
    let mut lines = FRAME.to_vec();
    lines.extend(CURVES);
    lines.extend(["TEXT TITLE_BLOCK 115,19 h2.8 Edited title", NOTE]);
    lines.extend(DETAIL);
    lines
}

#[test]
fn the_three_distances_of_a_view() {
    let mut lines = shared();
    lines.extend(FRONT);
    assert_pages("cadmpeg-techdraw-views", &[("Page", lines)]);
}

#[test]
fn a_radius_a_diameter_and_an_angle() {
    let mut lines = shared();
    lines.extend(FRONT);
    lines.extend([
        "DIMENSION DIMENSIONS radius 105,148.5 109.0142,154.2346 leader 234.9803 text 245,348.5 value 7 x1 R7",
        "DIMENSION DIMENSIONS diameter 109.0142,154.2346 100.9858,142.7654 leader 234.9803 text 245,348.5 value 14 x1 %%c14",
        "MTEXT DIMENSIONS 205,380 h2.5 at5 90\\U+00B0",
    ]);
    assert_pages("cadmpeg-techdraw-dimensions", &[("Page", lines)]);
}

#[test]
fn the_same_page_with_a_longer_box_a_wider_circle_and_a_triangle() {
    let mut lines = shared();
    lines.extend([
        "DIMENSION DIMENSIONS aligned 23,190 107,190 line 107,340 text 155,340 value 42 x0.5 42",
        "DIMENSION DIMENSIONS linear 0 23,190 107,190 line 107,340 text 130,340 value 42 x0.5 42",
        "DIMENSION DIMENSIONS linear 90 107,170 107,190 line 155,190 text 155,340 value 10 x0.5 10",
        "DIMENSION DIMENSIONS radius 105,148.5 111.3081,157.5116 leader 230.9803 text 245,348.5 value 11 x1 R11",
        "DIMENSION DIMENSIONS diameter 111.3081,157.5116 98.6919,139.4884 leader 230.9803 text 245,348.5 value 22 x1 %%c22",
        "DIMENSION DIMENSIONS aligned 65,138.5 145,138.5 line 145,248.5 text 185,248.5 value 40 x0.5 40",
        "MTEXT DIMENSIONS 205,380 h2.5 at5 90\\U+00B0",
    ]);
    assert_pages("cadmpeg-techdraw-variants", &[("Page", lines)]);
}

/// Both outputs of a page say the same: the numbers stand at the same places, and everything but
/// the dimensions is the same.
#[test]
fn plain_dimensions_show_the_same_numbers_at_the_same_places() {
    for fixture in [
        "techdraw",
        "cadmpeg-techdraw-views",
        "cadmpeg-techdraw-dimensions",
        "cadmpeg-techdraw-variants",
    ] {
        let input = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../dutchman-core/tests/fixtures/{fixture}.FCStd"));
        let model = dutchman_core::read_drawings(&input, &mut Report::default()).unwrap();
        let page = |dimensions| {
            let pages =
                dutchman_dxf::pages(&model, None, dimensions, &mut Report::default()).unwrap();
            check::check(&pages[0].bytes)
        };
        let on_dimensions = |entity: &&check::Record| layer(entity) == "DIMENSIONS";
        let texts = |entities: &[check::Record]| {
            let mut texts: Vec<_> = entities
                .iter()
                .filter(|entity| entity.kind == "TEXT")
                // A text inside a dimension's drawing takes the layer of the dimension.
                .map(|entity| outline(entity).replacen(&format!(" {} ", layer(entity)), " ", 1))
                .collect();
            texts.sort();
            texts
        };
        let others = |entities: &[check::Record]| {
            let mut others: Vec<_> = entities
                .iter()
                .filter(|entity| !on_dimensions(entity))
                .map(outline)
                .collect();
            others.sort();
            others
        };
        let (real, blocks) = page(dutchman_dxf::Dimensions::Real);
        let (plain, none) = page(dutchman_dxf::Dimensions::Plain);
        assert_eq!(others(&real), others(&plain), "{fixture}");
        assert!(none.keys().all(|name| !name.starts_with("*D")), "{fixture}");
        let plain: Vec<_> = plain.into_iter().filter(|e| on_dimensions(&e)).collect();
        assert!(
            plain
                .iter()
                .all(|e| ["LINE", "TEXT"].contains(&e.kind.as_str())),
            "{fixture}"
        );
        // An angle has no lines, so it is a text by itself in both.
        let angles = real
            .iter()
            .filter(|e| on_dimensions(e) && e.kind == "MTEXT");
        let drawn: Vec<_> = blocks
            .into_iter()
            .filter(|(name, _)| name.starts_with("*D"))
            .flat_map(|(_, entities)| entities)
            .collect();
        let (shown, found) = (texts(&drawn), texts(&plain));
        assert_eq!(found.len(), shown.len() + angles.count(), "{fixture}");
        assert!(!shown.is_empty(), "{fixture}");
        assert!(
            shown.iter().all(|text| found.contains(text)),
            "{fixture}: {shown:?} {found:?}"
        );
    }
}
