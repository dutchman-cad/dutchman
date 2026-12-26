//! Rigid groups that reach into a linked Fusion design inserted twice, from the decoded design
//! to the written SolidCraft document. Everything is built here: the parts are the synthetic
//! cube, and the designs state no more than a decoded Fusion archive does.
//!
//! The archive's own design ("Bench") places a post and a cap for each insertion of a linked
//! design. A linked design's parts are named in the bench's groups only by occurrence keys.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use std::collections::BTreeMap;

use dutchman_core::placement::{compose, inverse, Placement3x4, IDENTITY};
use dutchman_core::{Model, Report, Severity};
use serde_json::{json, Value};

use crate::assembly::{document, placed_twice, written, written_worlds};

const BENCH: &str = "f3d:model:component#bench";
const CLAMP: &str = "f3d:clamp@model:component#clamp";
const RIG: &str = "f3d:rig@model:component#rig";

/// What the report says of a group that holds a part inside a copy to a part outside it.
const WHOLE_COPY: &str =
    "it holds the whole copy of the component placed more than once that its part is in";

/// A placement at `origin`, turned a quarter turn about z when `turned`.
fn at(origin: [f64; 3], turned: bool) -> Placement3x4 {
    let (s, c) = if turned { (1.0, 0.0) } else { (0.0, 1.0) };
    [
        [c, -s, 0.0, origin[0]],
        [s, c, 0.0, origin[1]],
        [0.0, 0.0, 1.0, origin[2]],
    ]
}

/// The archive member an identity of `owner` belongs to, with its separator.
fn member(owner: &str) -> String {
    owner
        .strip_prefix("f3d:")
        .and_then(|local| local.split_once('@'))
        .map_or(String::new(), |(member, _)| format!("{member}@"))
}

/// The design being built: definitions, occurrences, their Fusion records, and rigid groups.
struct Design {
    part: Model,
    wire: Value,
    definitions: Vec<Value>,
    occurrences: Vec<Value>,
    placed: Vec<Value>,
    linked: Vec<Value>,
    groups: BTreeMap<String, Vec<Value>>,
}

impl Design {
    fn new() -> Self {
        let part = placed_twice().assembly.unwrap().parts[0].clone();
        let wire = dutchman_core::ir_wire::to_value(&part.ir).unwrap();
        let mut design = Self {
            part,
            wire,
            definitions: Vec::new(),
            occurrences: Vec::new(),
            placed: Vec::new(),
            linked: Vec::new(),
            groups: BTreeMap::new(),
        };
        let storage = json!({"kind":"file", "document":{}});
        design.define(BENCH, "Bench", storage, json!([]));
        design
    }

    fn define(&mut self, id: &str, name: &str, storage: Value, bodies: Value) {
        let mut row = json!({"id":id, "source_name":name, "storage":storage,
            "bodies":bodies, "bom_properties":{}, "occurrences":[], "instance_bodies":[]});
        if row["storage"]["kind"] == "file" {
            // The label is the file's own name, apart from its root component's.
            row["label"] = json!(format!("{name} file"));
        }
        self.definitions.push(row);
    }

    /// A design of its own file in the archive.
    fn define_linked(&mut self, id: &str, name: &str) {
        let source = self.wire["source"].clone();
        let storage = json!({"kind":"file", "source":source,
            "document":{"path":format!("{name}.f3d")}});
        self.define(id, name, storage, json!([]));
    }

    fn insert(&mut self, owner: &str, id: &str, prototype: &str, record: &str, pose: Placement3x4) {
        self.occurrences.push(json!({"id":id, "prototype":prototype,
            "native_ref":record, "transform":pose, "overrides":[]}));
        self.definitions
            .iter_mut()
            .find(|definition| definition["id"] == owner)
            .unwrap()["occurrences"]
            .as_array_mut()
            .unwrap()
            .push(json!(id));
    }

    /// Places a cube of its own component `key` in `owner`, and returns the occurrence's id,
    /// which ends in its key as cadmpeg writes it.
    fn part(&mut self, owner: &str, key: &str, pose: Placement3x4) -> String {
        let member = member(owner);
        let component = format!("f3d:{member}model:component#{key}");
        let body = self.wire["geometry"]["bodies"][0]["id"].clone();
        self.define(&component, key, json!({"kind":"embedded"}), json!([body]));
        let id = format!("f3d:{member}model:occurrence#{key}");
        let record = format!("f3d:{member}Design:occurrence#{key}");
        self.placed
            .push(json!({"id":record, "occurrence_guid":key, "transform":pose}));
        self.insert(owner, &id, &component, &record, pose);
        id
    }

    /// Inserts the linked design `linked` in `owner`. Only the record states its key: cadmpeg
    /// numbers the occurrence of a linked design.
    fn link(&mut self, owner: &str, linked: &str, key: &str, pose: Placement3x4) {
        let member = member(owner);
        let number = self.linked.len();
        let id = format!("f3d:{member}model:occurrence#xref-{number}-0");
        let record = format!("f3d:{member}xref:reference#{number}");
        self.linked.push(json!({"id":record, "transform":pose,
            "placement_source":{"occurrence_guid":key}}));
        self.insert(owner, &id, linked, &record, pose);
    }

    /// A rigid group of `owner`. `members` are occurrences of `owner` itself and `inside` the
    /// parts of linked designs, by their keys; each with its pose in `owner`.
    fn group(
        &mut self,
        owner: &str,
        members: &[(&str, Placement3x4)],
        inside: &[(&str, Placement3x4)],
    ) {
        let text = |text: String| json!({"kind":"text", "value":{"kind":"literal", "value":text}});
        let mut options = serde_json::Map::new();
        for (number, (path, pose)) in members.iter().chain(inside).enumerate() {
            // A locator states the group's frame as its member sees it.
            let frame: Vec<String> = inverse(pose)
                .iter()
                .flatten()
                .map(ToString::to_string)
                .collect();
            options.insert(
                format!("f3d:locator.{number}"),
                text(format!("{path}: {}", frame.join(" "))),
            );
            if number >= members.len() {
                options.insert(
                    format!("f3d:unresolved_member.{number}"),
                    text((*path).to_owned()),
                );
            }
        }
        let mut paths: Vec<&str> = members.iter().map(|(id, _)| *id).collect();
        paths.sort_unstable();
        let paths: Vec<Value> = paths
            .iter()
            .map(|id| json!([{"occurrence":{"kind":"occurrence", "value":id}}]))
            .collect();
        let groups = self.groups.entry(owner.to_owned()).or_default();
        let id = format!("{owner}-group-{}", groups.len()).replace("component", "feature");
        groups.push(json!({"id":id, "name":"Rigid group",
            "suppressed":{"kind":"literal", "value":false},
            "definition":{"operation":{"kind":"rigid_group", "value":{
                "members":paths, "native_options":options, "source_settings":{}}}}}));
    }

    fn model(self) -> Model {
        let mut wire = self.wire;
        wire["model"]["product_definitions"] = json!(self.definitions);
        wire["model"]["occurrences"] = json!(self.occurrences);
        wire["native"]["f3d"] = json!({"design_component_occurrences":self.placed,
            "xref_references":self.linked});
        let (mut scopes, mut containers, mut features) = (Vec::new(), Vec::new(), Vec::new());
        for (owner, groups) in self.groups {
            let timeline = owner.replace("component", "timeline");
            let members: Vec<Value> = groups
                .iter()
                .map(|group| json!({"kind":"feature", "value":group["id"]}))
                .collect();
            scopes.push(json!({"definition":owner, "roots":[timeline],
                "active_arrangements":[], "occurrences":{}, "current":[], "unproduced":[]}));
            containers.push(json!({"kind":"ordered", "value":{"id":timeline,
                "kind":"timeline", "members":members, "folders":[],
                "rollback":{"kind":"end"}}}));
            features.extend(groups);
        }
        wire["design"]["scopes"] = json!(scopes);
        wire["design"]["containers"] = json!(containers);
        wire["design"]["features"] = json!(features);
        // The cube's own history is not part of these designs.
        for arena in ["parameters", "sketches", "sketch_entities"] {
            wire["design"][arena] = json!([]);
        }
        let mut model = Model {
            ir: dutchman_core::ir_wire::from_value(wire).unwrap(),
            name: "bench".to_owned(),
            source_file: Some("bench.f3z".to_owned()),
            ..self.part
        };
        model.assembly = dutchman_core::local_assembly(&model).unwrap();
        model
    }
}

fn post(copy: usize) -> Placement3x4 {
    at([[0.0, 400.0][copy], 0.0, 0.0], false)
}

fn cap(copy: usize) -> Placement3x4 {
    at([[0.0, 400.0][copy], 0.0, 60.0], false)
}

/// The two insertions: apart, and the second one turned.
fn insertion(copy: usize) -> Placement3x4 {
    [at([80.0, 5.0, 0.0], false), at([500.0, 40.0, 7.0], true)][copy]
}

const JAW: [f64; 3] = [3.0, 70.0, 0.0];
const PAD: [f64; 3] = [3.0, 140.0, 20.0];

/// The clamp: a linked design whose own rigid group holds its jaw and its pad.
fn define_clamp(design: &mut Design) {
    design.define_linked(CLAMP, "Clamp");
    let jaw = design.part(CLAMP, "jaw", at(JAW, false));
    let pad = design.part(CLAMP, "pad", at(PAD, false));
    design.group(
        CLAMP,
        &[
            (jaw.as_str(), at(JAW, false)),
            (pad.as_str(), at(PAD, false)),
        ],
        &[],
    );
}

/// Places a post, a cap and `linked` for each copy, and a rigid group for each of `held` that
/// holds the copy's post, its cap, and the part that `keys` names at `inner` in that copy.
fn bench(design: &mut Design, linked: &str, keys: &str, inner: Placement3x4, held: &[usize]) {
    let mut members = Vec::new();
    for copy in 0..2 {
        members.push([
            design.part(BENCH, &format!("post{copy}"), post(copy)),
            design.part(BENCH, &format!("cap{copy}"), cap(copy)),
        ]);
    }
    for copy in 0..2 {
        design.link(BENCH, linked, &format!("link{copy}"), insertion(copy));
    }
    for copy in held.iter().copied() {
        let [first, second] = &members[copy];
        let inside = format!("link{copy}/{keys}");
        design.group(
            BENCH,
            &[(first.as_str(), post(copy)), (second.as_str(), cap(copy))],
            &[(inside.as_str(), compose(&insertion(copy), &inner))],
        );
    }
}

const BEAM: [f64; 3] = [0.0, 0.0, 90.0];
const BRACE: [f64; 3] = [0.0, 0.0, 150.0];

/// Where the rig places its clamps.
fn clamp(number: usize) -> Placement3x4 {
    [
        at([10.0, 20.0, 30.0], true),
        at([-90.0, 25.0, 35.0], false),
        at([40.0, -75.0, 15.0], true),
    ][number]
}

/// The rig: a linked design with a beam, a brace, and `clamps` insertions of the clamp. Its
/// own rigid group holds the beam, the brace, and the jaw of the clamp `reached`, if any.
fn define_rig(design: &mut Design, clamps: usize, reached: Option<usize>) {
    define_clamp(design);
    design.define_linked(RIG, "Rig");
    let beam = design.part(RIG, "beam", at(BEAM, false));
    let brace = design.part(RIG, "brace", at(BRACE, false));
    for number in 0..clamps {
        design.link(RIG, CLAMP, &format!("clamp{number}"), clamp(number));
    }
    let keys = reached.map(|number| format!("clamp{number}/jaw"));
    let inside: Vec<(&str, Placement3x4)> = keys
        .as_deref()
        .zip(reached)
        .map(|(keys, number)| (keys, compose(&clamp(number), &at(JAW, false))))
        .into_iter()
        .collect();
    design.group(
        RIG,
        &[
            (beam.as_str(), at(BEAM, false)),
            (brace.as_str(), at(BRACE, false)),
        ],
        &inside,
    );
}

fn occurrence_named<'a>(document: &'a Value, name: &str) -> &'a Value {
    let mut named = document["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|occurrence| occurrence["name"] == name);
    let found = named
        .next()
        .unwrap_or_else(|| panic!("no {name} in {}", document["occurrences"]));
    assert!(named.next().is_none(), "{name} is written once");
    found
}

fn assert_placed(document: &Value, name: &str, expected: &[Placement3x4]) {
    let found = written_worlds(document, occurrence_named(document, name), 0);
    assert_eq!(found.len(), expected.len(), "{name}: {found:?}");
    for want in expected {
        assert!(
            found.iter().any(|world| {
                world
                    .iter()
                    .flatten()
                    .zip(want.iter().flatten())
                    .all(|(a, b)| (a - b).abs() < 1e-9)
            }),
            "{name}: {want:?} is not in {found:?}"
        );
    }
}

/// The names each written joint joins, sorted. Every side must be a written occurrence, and
/// the two connector frames must meet where the parts are, in every copy of the joint.
fn joined(document: &Value) -> Vec<[String; 2]> {
    let occurrences = document["occurrences"].as_array().unwrap();
    let mut out: Vec<[String; 2]> = document["assembly"]["joints"]
        .as_array()
        .unwrap()
        .iter()
        .map(|joint| {
            assert_eq!(joint["kind"], "rigid", "{joint}");
            assert_ne!(joint["suppressed"], true, "{joint}");
            let sides = ["a", "b"].map(|side| {
                let id = &joint[side]["occurrence"];
                let occurrence = occurrences
                    .iter()
                    .find(|occurrence| occurrence["id"] == *id)
                    .unwrap_or_else(|| panic!("{joint} joins no written occurrence"));
                let snap = &joint[side]["snap"]["origin"];
                let mut connector = IDENTITY;
                for (row, value) in connector.iter_mut().zip(snap.as_array().unwrap()) {
                    row[3] = value.as_f64().unwrap();
                }
                let worlds: Vec<Placement3x4> = written_worlds(document, occurrence, 0)
                    .iter()
                    .map(|world| compose(world, &connector))
                    .collect();
                (occurrence["name"].as_str().unwrap().to_owned(), worlds)
            });
            let [(a, at_a), (b, at_b)] = sides;
            assert_eq!(at_a.len(), at_b.len(), "{joint}");
            for (one, other) in at_a.iter().zip(&at_b) {
                for (one, other) in one.iter().zip(other) {
                    assert!((one[3] - other[3]).abs() < 1e-9, "{a} and {b}: {joint}");
                }
            }
            let mut names = [a, b];
            names.sort();
            names
        })
        .collect();
    out.sort();
    out
}

fn pairs(expected: &[[&str; 2]]) -> Vec<[String; 2]> {
    let mut out: Vec<[String; 2]> = expected
        .iter()
        .map(|pair| pair.map(str::to_owned))
        .collect();
    out.sort();
    out
}

/// The design is written whole: the only thing the report says of its joints and placements
/// is that a group which reaches into a copy holds that whole copy, for each of `groups` that do.
fn assert_nothing_lost(report: &Report, groups: usize) {
    let losses: Vec<String> = report
        .losses()
        .iter()
        .filter(|loss| loss.severity != Severity::Info)
        .filter(|loss| {
            [
                "joints",
                "placements",
                "assembly",
                "components",
                "component bodies",
            ]
            .contains(&loss.subject.as_str())
                || loss.subject.contains("Rigid group")
        })
        .map(|loss| format!("{}: {}", loss.subject, loss.detail))
        .collect();
    assert_eq!(losses.len(), groups, "{losses:?}");
    assert!(
        losses.iter().all(|loss| loss.ends_with(WHOLE_COPY)),
        "{losses:?}"
    );
}

#[test]
fn each_insertion_of_a_linked_design_is_held_by_the_group_that_names_it() {
    let _integration_test = crate::parallel_test();
    let mut design = Design::new();
    define_clamp(&mut design);
    bench(&mut design, CLAMP, "jaw", at(JAW, false), &[0, 1]);
    let (bytes, report) = written(&design.model());
    let document = document(&bytes);

    assert_eq!(
        joined(&document),
        pairs(&[
            ["cap0:1", "post0:1"],
            ["Clamp file:1", "post0:1"],
            ["cap1:1", "post1:1"],
            ["Clamp file:2", "post1:1"],
            // The clamp's own group, once, in the component both insertions place.
            ["jaw:1", "pad:1"],
        ])
    );
    for copy in 0..2 {
        assert_placed(&document, &format!("post{copy}:1"), &[post(copy)]);
        assert_placed(&document, &format!("cap{copy}:1"), &[cap(copy)]);
        let link = format!("Clamp file:{}", copy + 1);
        assert_placed(&document, &link, &[insertion(copy)]);
    }
    for (name, inner) in [("jaw:1", JAW), ("pad:1", PAD)] {
        let worlds = [0, 1].map(|copy| compose(&insertion(copy), &at(inner, false)));
        assert_placed(&document, name, &worlds);
    }
    assert_nothing_lost(&report, 2);
}

#[test]
fn an_insertion_of_a_linked_design_that_no_group_names_stays_free() {
    let _integration_test = crate::parallel_test();
    for held in 0..2 {
        let mut design = Design::new();
        define_clamp(&mut design);
        bench(&mut design, CLAMP, "pad", at(PAD, false), &[held]);
        let (bytes, report) = written(&design.model());
        let document = document(&bytes);

        let post = format!("post{held}:1");
        let cap = format!("cap{held}:1");
        let link = format!("Clamp file:{}", held + 1);
        assert_eq!(
            joined(&document),
            pairs(&[
                [cap.as_str(), post.as_str()],
                [link.as_str(), post.as_str()],
                ["jaw:1", "pad:1"],
            ])
        );
        let free = occurrence_named(&document, &format!("Clamp file:{}", 2 - held));
        assert_eq!(free["grounded"], false, "{free}");
        for copy in 0..2 {
            let link = format!("Clamp file:{}", copy + 1);
            assert_placed(&document, &link, &[insertion(copy)]);
        }
        let worlds = [0, 1].map(|copy| compose(&insertion(copy), &at(PAD, false)));
        assert_placed(&document, "pad:1", &worlds);
        assert_nothing_lost(&report, 1);
    }
}

/// The rigs, their clamps, and what those hold are where both insertions put them.
fn assert_rigs_placed(document: &Value, clamps: usize) {
    let both = |inner: &[Placement3x4]| -> Vec<Placement3x4> {
        [0, 1]
            .iter()
            .flat_map(|copy| {
                inner
                    .iter()
                    .map(|inner| compose(&insertion(*copy), inner))
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    for copy in 0..2 {
        let link = format!("Rig file:{}", copy + 1);
        assert_placed(document, &link, &[insertion(copy)]);
    }
    assert_placed(document, "beam:1", &both(&[at(BEAM, false)]));
    assert_placed(document, "brace:1", &both(&[at(BRACE, false)]));
    for number in 0..clamps {
        let name = format!("Clamp file:{}", number + 1);
        assert_placed(document, &name, &both(&[clamp(number)]));
    }
    for (name, inner) in [("jaw:1", JAW), ("pad:1", PAD)] {
        let inner: Vec<Placement3x4> = (0..clamps)
            .map(|number| compose(&clamp(number), &at(inner, false)))
            .collect();
        assert_placed(document, name, &both(&inner));
    }
}

#[test]
fn each_insertion_of_a_linked_design_that_holds_another_is_held_by_its_own_group() {
    let _integration_test = crate::parallel_test();
    // With one clamp, the rig's own group reaches into it. With two, the bench's groups name
    // the second, which only the whole path tells from the first.
    for (clamps, reached) in [(1, Some(0)), (2, None)] {
        let named = clamps - 1;
        let jaw = compose(&clamp(named), &at(JAW, false));
        let mut design = Design::new();
        define_rig(&mut design, clamps, reached);
        bench(&mut design, RIG, &format!("clamp{named}/jaw"), jaw, &[0, 1]);
        let (bytes, report) = written(&design.model());
        let document = document(&bytes);

        let mut expected = vec![
            ["cap0:1", "post0:1"],
            ["Rig file:1", "post0:1"],
            ["cap1:1", "post1:1"],
            ["Rig file:2", "post1:1"],
            ["beam:1", "brace:1"],
            ["jaw:1", "pad:1"],
        ];
        if reached.is_some() {
            expected.push(["beam:1", "jaw:1"]);
        }
        assert_eq!(joined(&document), pairs(&expected), "{clamps} clamps");
        assert_rigs_placed(&document, clamps);
        assert_nothing_lost(&report, 2);
    }
}

/// A rig with `clamps` equal clamps, inserted twice, whose own group names the jaw of the clamp
/// `reached`: the group holds that whole clamp, once, in the rig both insertions place.
fn assert_the_rigs_group_holds_its_clamp(clamps: usize, reached: usize) {
    let mut design = Design::new();
    define_rig(&mut design, clamps, Some(reached));
    let jaw = compose(&clamp(reached), &at(JAW, false));
    let keys = format!("clamp{reached}/jaw");
    bench(&mut design, RIG, &keys, jaw, &[0, 1]);
    let (bytes, report) = written(&design.model());
    let document = document(&bytes);

    let named = format!("Clamp file:{}", reached + 1);
    assert_eq!(
        joined(&document),
        pairs(&[
            ["cap0:1", "post0:1"],
            ["Rig file:1", "post0:1"],
            ["cap1:1", "post1:1"],
            ["Rig file:2", "post1:1"],
            ["beam:1", "brace:1"],
            // The jaw is in every clamp, so the group holds the whole clamp it names.
            [named.as_str(), "beam:1"],
            ["jaw:1", "pad:1"],
        ]),
        "clamp {reached} of {clamps}"
    );
    assert_rigs_placed(&document, clamps);
    assert_nothing_lost(&report, 3);
}

#[test]
fn a_rigs_own_group_holds_the_clamp_it_names_in_a_rig_inserted_twice() {
    let _integration_test = crate::parallel_test();
    for reached in 0..2 {
        assert_the_rigs_group_holds_its_clamp(2, reached);
    }
}

#[test]
fn a_rigs_own_group_holds_the_third_of_three_equal_clamps_it_names() {
    let _integration_test = crate::parallel_test();
    assert_the_rigs_group_holds_its_clamp(3, 2);
}
