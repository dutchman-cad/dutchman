//! The add-on rules on records written here, without a file.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::{json, Value};

use super::*;

const IDENTITY_AT: [(&str, &str); 7] = [
    ("Px", "0"),
    ("Py", "0"),
    ("Pz", "0"),
    ("Q0", "0"),
    ("Q1", "0"),
    ("Q2", "0"),
    ("Q3", "1"),
];

/// A document's records. Each object's identity is its name.
#[derive(Default)]
struct Records {
    objects: Vec<Value>,
    properties: Vec<Value>,
}

impl Records {
    fn object(&mut self, name: &str, type_name: &str) -> &mut Self {
        self.objects
            .push(json!({"id": name, "name": name, "type_name": type_name}));
        self
    }

    fn property(
        &mut self,
        owner: &str,
        name: &str,
        type_name: &str,
        links: Value,
        attributes: Value,
    ) -> &mut Self {
        self.properties.push(json!({
            "owner": owner, "name": name, "type_name": type_name,
            "links": links, "values": [{"attributes": attributes}],
        }));
        self
    }

    fn list(&mut self, owner: &str, name: &str, objects: &[&str]) -> &mut Self {
        let links: Vec<Value> = objects
            .iter()
            .map(|object| json!({"object": object}))
            .collect();
        self.property(
            owner,
            name,
            "App::PropertyLinkList",
            json!(links),
            json!({}),
        )
    }

    fn text(&mut self, owner: &str, name: &str, value: &str) -> &mut Self {
        self.property(
            owner,
            name,
            "App::PropertyString",
            json!([]),
            json!({"value": value}),
        )
    }

    fn placed_at_origin(&mut self, owner: &str, name: &str) -> &mut Self {
        let attributes: BTreeMap<&str, &str> = IDENTITY_AT.into_iter().collect();
        self.property(
            owner,
            name,
            "App::PropertyPlacement",
            json!([]),
            json!(attributes),
        )
    }

    /// A Python object with a list and the property saying which of it is shown.
    fn container(&mut self, name: &str, type_name: &str, members: &[&str]) -> &mut Self {
        self.object(name, type_name)
            .list(name, "Group", members)
            .property(
                name,
                "VisibilityList",
                "App::PropertyBoolList",
                json!([]),
                json!({"value": ""}),
            )
    }

    /// An assembly that lists one box in its parts list.
    fn assembly() -> Records {
        let mut records = Records::default();
        records
            .object("Box", "Part::Box")
            .container("Constraints", "App::FeaturePython", &[])
            .container("Parts", "App::FeaturePython", &["Box"])
            .container("Assembly", "Part::FeaturePython", &["Constraints", "Parts"]);
        records
    }

    fn read(&self) -> Document {
        Document::new(self.objects.iter(), self.properties.iter())
    }
}

#[test]
fn a_draft_link_array_is_no_container_and_is_not_named() {
    let mut records = Records::default();
    records
        .object("Array", "Part::FeaturePython")
        .list("Array", "ElementList", &["Array_i0"])
        .property(
            "Array",
            "VisibilityList",
            "App::PropertyBoolList",
            json!([]),
            json!({"value": "1"}),
        )
        .object("Array_i0", "App::LinkElement");
    let document = records.read();
    assert!(!document.is_from_addon());
    assert_eq!(document.unsure().count(), 0);
}

#[test]
fn a_lone_python_container_is_named_and_not_followed() {
    let mut records = Records::default();
    records
        .object("Box", "Part::Box")
        .container("Collection", "Part::FeaturePython", &["Box"]);
    let document = records.read();
    assert!(!document.is_from_addon());
    let Err(reason) = document.containers() else {
        panic!("followed");
    };
    assert!(reason.starts_with("Collection "), "{reason}");
    let mut report = Report::default();
    name_findings(&document, &mut report);
    assert_eq!(report.losses().len(), 1);
    assert_eq!(report.losses()[0].subject, "Collection");
}

#[test]
fn a_container_shows_its_members_only_where_it_holds_them() {
    let document = Records::assembly().read();
    let occurrences = json!([{"id": "o1", "native_ref": "Box"}]);
    let flat = json!({"model": {"occurrences": occurrences, "product_definitions": []}});
    assert!(exempt(&document, &flat).is_empty());
    let nested = json!({"model": {"occurrences": occurrences, "product_definitions": [
        {"native_ref": "Assembly", "occurrences": ["o1"]},
    ]}});
    assert_eq!(
        exempt(&document, &nested).into_iter().collect::<Vec<_>>(),
        ["Box"]
    );
}

#[test]
fn a_member_from_another_file_is_named() {
    let mut records = Records::assembly();
    // The second property of this name replaces the first.
    records.property(
        "Parts",
        "Group",
        "App::PropertyLinkList",
        json!([{"object": "Box"}, {"object": "Bolt", "document": "bolts"}]),
        json!({}),
    );
    let mut report = Report::default();
    name_external_members(&records.read(), &mut report);
    assert_eq!(report.losses().len(), 1);
    assert_eq!(report.losses()[0].subject, "Parts");
    assert!(report.losses()[0].detail.contains("Bolt"));
}

#[test]
fn a_hidden_folder_hides_what_it_holds() {
    let mut records = Records::default();
    records
        .object("Folder", "App::DocumentObjectGroup")
        .text("Folder", "Visibility", "false")
        .list("Folder", "Group", &["Box"])
        .object("Box", "Part::Box")
        .object("Other", "Part::Box");
    let document = records.read();
    assert!(document.hidden("Box"));
    assert!(!document.hidden("Other"));
}

#[test]
fn an_attachment_whose_part_is_not_placed_is_named_once() {
    let mut records = Records::default();
    records
        .object("Top", "App::Part")
        .list("Top", "Group", &["O", "L"])
        .object("P", "App::Part")
        .list("P", "Group", &["F"]);
    for frame in ["O", "F"] {
        records
            .object(frame, "PartDesign::CoordinateSystem")
            .placed_at_origin(frame, "Placement");
    }
    records
        .object("L", "App::Link")
        .property(
            "L",
            "LinkedObject",
            "App::PropertyXLink",
            json!([{"object": "P"}]),
            json!({}),
        )
        .text("L", "AttachedBy", "#F")
        .text("L", "AttachedTo", "Parent Assembly#O")
        .placed_at_origin("L", "AttachmentOffset")
        .placed_at_origin("L", "Placement");
    let document = records.read();
    assert!(attachment(&document, "L").is_some());
    let mut report = Report::default();
    assert!(joints_for(&document, &[], &mut report).is_empty());
    assert!(joints_for(&document, &[], &mut report).is_empty());
    assert_eq!(report.losses().len(), 1);
    assert_eq!(report.losses()[0].subject, "L");
}

#[test]
fn a_list_named_many_times_is_walked_once() {
    let mut records = Records::default();
    records
        .container("Seat", "App::FeaturePython", &[])
        .property(
            "Seat",
            "Type",
            "App::PropertyEnumeration",
            json!([]),
            json!({"value": "0"}),
        )
        .container("List", "App::FeaturePython", &["Seat"; 50])
        .container("Assembly", "Part::FeaturePython", &["List"; 50]);
    let document = records.read();
    assert_eq!(document.assembly_lists().len(), 1);
    assert_eq!(
        document.constraints().into_iter().collect::<Vec<_>>(),
        ["Seat"]
    );
    assert_eq!(document.unsure().count(), 0);
}

#[test]
fn copies_of_a_multiplied_array_stop_at_the_limit() {
    let document = Records::assembly().read();
    let mut structure = Structure::new(&document, 12);
    let definition =
        ProductDefinitionId::mint("fcstd:model:product_definition#Peg:definition").unwrap();
    let array: Vec<OccurrenceId> = (0..5)
        .map(|index| {
            let id = mint_occurrence(format!("fcstd:model:occurrence#Peg:{index}")).unwrap();
            structure.add(Occurrence::new(id.clone(), definition.clone(), None));
            id
        })
        .collect();
    assert_eq!(structure.copies(&array, "Parts").unwrap().len(), 5);
    assert_eq!(structure.copies(&array, "Parts").unwrap().len(), 5);
    let reason = structure.copies(&array, "Parts").unwrap_err();
    assert!(reason.starts_with("Parts holds itself"), "{reason}");
    assert_eq!(
        structure.occurrences.len(),
        15,
        "none of the refused copies"
    );
}

#[test]
fn a_group_in_a_parts_list_is_refused() {
    let mut records = Records::assembly();
    records
        .object("Bundle", "App::DocumentObjectGroup")
        .list("Bundle", "Group", &["Box"])
        .list("Parts", "Group", &["Bundle"]);
    let document = records.read();
    let Err(reason) = document.containers() else {
        panic!("followed");
    };
    assert!(reason.starts_with("Bundle is a group"), "{reason}");
    assert!(!document.applied(["Assembly"].into_iter()));
}

#[test]
fn a_member_with_a_shape_that_is_not_placed_is_found() {
    let mut records = Records::assembly();
    records
        .object("Sketch", "Sketcher::SketchObject")
        .property(
            "Sketch",
            "Shape",
            "Part::PropertyPartShape",
            json!([]),
            json!({}),
        )
        .object("Note", "App::FeaturePython")
        // The later list of this name replaces the first.
        .list("Parts", "Group", &["Box", "Sketch", "Note"]);
    let document = records.read();
    assert_eq!(
        document
            .not_put_in(|object| object == "Box")
            .into_iter()
            .collect::<Vec<_>>(),
        [("Sketch", "Parts")]
    );
}

#[test]
fn an_attachment_to_another_part_finds_it_and_its_frames() {
    let mut records = Records::default();
    records
        .object("Top", "App::Part")
        .list("Top", "Group", &["A", "B"])
        .object("P", "App::Part")
        .list("P", "Group", &["F"])
        .object("F", "PartDesign::CoordinateSystem")
        .placed_at_origin("F", "Placement");
    for link in ["A", "B"] {
        records
            .object(link, "App::Link")
            .property(
                link,
                "LinkedObject",
                "App::PropertyXLink",
                json!([{"object": "P"}]),
                json!({}),
            )
            .placed_at_origin(link, "Placement");
    }
    records
        .text("B", "AttachedBy", "#F")
        .text("B", "AttachedTo", "A#F")
        .placed_at_origin("B", "AttachmentOffset");
    let placed = [
        json!({"id": "a", "native_ref": "A"}),
        json!({"id": "b", "native_ref": "B"}),
    ];
    let mut report = Report::default();
    let joints = joints_for(&records.read(), &placed, &mut report);
    assert_eq!(joints.len(), 1, "{:?}", report.losses());
    assert_eq!(
        joints[0].pointer("/operands/value/connectors/0/operand/container/occurrence"),
        Some(&json!("a"))
    );
}
