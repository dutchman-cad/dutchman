//! A written file read back whole: every entity, and an empty page.

use crate::check::check;
use crate::document::Document;
use crate::entities::{Align, Entity};
use crate::roles::Role;

fn every_entity() -> Document {
    let mut document = Document {
        sheet: Some([210.0, 297.0]),
        ..Document::default()
    };
    document.layers.insert("PART".into(), Role::Visible);
    let anchors = [[35.0, 190.0], [95.0, 190.0]];
    let label = crate::dimensions::Label {
        main: "⌀30".into(),
        deviations: Some([0.2, -0.1]),
    };
    let mut entities = vec![
        Entity::Line {
            start: [0.0, 0.0],
            end: [1.0, 0.0],
        },
        Entity::Arc {
            center: [0.0, 0.0],
            radius: 1.0,
            start_degrees: -90.0,
            end_degrees: 450.0,
        },
        Entity::Circle {
            center: [0.0, 0.0],
            radius: 1.0,
        },
        Entity::Ellipse {
            center: [0.0, 0.0],
            major: [2.0, 0.0],
            ratio: 0.5,
            range: [5.0, 7.0],
        },
        Entity::Polyline {
            points: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]],
            closed: true,
        },
        Entity::Spline {
            degree: 2,
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            control_points: vec![[0.0, 0.0], [1.0, 1.0], [2.0, 0.0]],
            weights: vec![1.0, 0.5, 1.0],
        },
        Entity::Text {
            position: [0.0, 0.0],
            height: 2.0,
            rotation: 0.0,
            align: Align::Right,
            text: "Right".into(),
        },
        Entity::Text {
            position: [0.0, 0.0],
            height: 2.0,
            rotation: 90.0,
            align: Align::Center,
            text: "é".repeat(100),
        },
    ];
    for kind in [
        crate::dimensions::Kind::Distance,
        crate::dimensions::Kind::VerticalDistance,
        crate::dimensions::Kind::HorizontalDistance,
        crate::dimensions::Kind::Radius,
        crate::dimensions::Kind::Diameter,
    ] {
        let layout = crate::dimensions::Layout {
            kind: Some(kind),
            anchors: &anchors,
            text_at: [65.0, 160.0],
            line_at: None,
            directions: None,
            model_per_page: 0.5,
        };
        // The two points are level, so there is no vertical distance between them.
        if let Some(dimension) = crate::dimensions::drawn(&layout, &label, Some(30.0), 3.5) {
            entities.push(Entity::Dimension(Box::new(dimension)));
        }
    }
    document.entities = entities
        .into_iter()
        .map(|entity| ("PART".to_owned(), entity))
        .collect();
    document
}

#[test]
fn a_file_with_every_entity_reads_back_whole() {
    let (entities, blocks) = check(&every_entity().encode().unwrap());
    let kinds: Vec<_> = entities.iter().map(|entity| entity.kind.as_str()).collect();
    assert_eq!(
        kinds,
        [
            "LINE",
            "ARC",
            "CIRCLE",
            "ELLIPSE",
            "LWPOLYLINE",
            "SPLINE",
            "TEXT",
            "MTEXT",
            "DIMENSION",
            "DIMENSION",
            "DIMENSION",
            "DIMENSION",
        ]
    );
    assert_eq!(blocks.len(), 6);
    // The longest text is in pieces that join to the whole.
    let long: String = entities[7].all(3).chain(entities[7].all(1)).collect();
    assert_eq!(long, "\\U+00E9".repeat(100));
    assert_eq!(entities[7].text(71), Some("8"));
    let settings: Vec<_> = entities[8]
        .tags
        .iter()
        .skip_while(|(code, _)| *code != 1001)
        .map(|(code, value)| (*code, value.as_str()))
        .collect();
    assert_eq!(
        settings,
        [
            (1001, "ACAD"),
            (1000, "DSTYLE"),
            (1002, "{"),
            (1070, "140"),
            (1040, "3.5"),
            (1070, "144"),
            (1040, "0.5"),
            (1070, "71"),
            (1070, "1"),
            (1070, "47"),
            (1040, "0.2"),
            (1070, "48"),
            (1040, "0.1"),
            (1002, "}"),
        ]
    );
    assert_eq!(entities[8].text(1), Some("%%c30 {\\H0.7x;\\S+0.2^ -0.1;}"));
    let layer = "0\nLAYER\n5\n";
    let text = String::from_utf8(every_entity().encode().unwrap()).unwrap();
    assert_eq!(text.matches(layer).count(), 2);
}

#[test]
fn a_page_without_entities_or_size_is_a_whole_file() {
    let (entities, blocks) = check(&Document::default().encode().unwrap());
    assert!(entities.is_empty());
    assert_eq!(blocks.len(), 2);
}

#[test]
#[should_panic(expected = "a dimension without its drawing")]
fn the_check_notices_a_dimension_without_lines() {
    let mut document = every_entity();
    for (_, entity) in &mut document.entities {
        if let Entity::Dimension(dimension) = entity {
            dimension
                .drawing
                .retain(|part| matches!(part, Entity::Text { .. }));
        }
    }
    check(&document.encode().unwrap());
}

#[test]
#[should_panic(expected = "a record outside every section")]
fn the_check_notices_a_missing_section() {
    let text = String::from_utf8(every_entity().encode().unwrap()).unwrap();
    check(text.replacen("0\nSECTION\n2\nENTITIES\n", "", 1).as_bytes());
}

#[test]
#[should_panic(expected = "the LAYER table states another count")]
fn the_check_notices_a_wrong_count() {
    let text = String::from_utf8(every_entity().encode().unwrap()).unwrap();
    let layers = text.find("2\nLAYER\n").unwrap();
    let (before, after) = text.split_at(layers);
    check(format!("{before}{}", after.replacen("70\n2\n", "70\n3\n", 1)).as_bytes());
}
