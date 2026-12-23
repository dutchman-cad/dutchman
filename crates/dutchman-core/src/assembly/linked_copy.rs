//! The bodies a part copies from other files.
//!
//! A Solid Edge part copy brings in the body of another part, and keeps a link to that part's
//! file. The file with the copy stores only its final body, so a copy that later features
//! change has no stored body of its own. Its body is in the linked file, which is found the way
//! an assembly's part files are ([`Finder::sibling_first`]).
//!
//! Every file stores its own final body, so a linked file is read for that body alone and the
//! links it holds itself are never followed: a chain of copies costs one read, and two files
//! that copy from each other cannot recurse.

use std::path::Path;
use std::sync::Arc;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, Link, StoredOrigin};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{DefinitionRef, PickContext, Picks};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::products::Storage;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::transform::Transform;

use super::{file_name, input_folder, Decode, MAX_PARTS};
use crate::locate::Finder;
use crate::placement::{mirror_plane, rigid};
use crate::{Format, Model, Report, MAX_INPUT_BYTES};

/// The body a linked copy starts from, or why there is none to start from. A reason names the
/// linked file by its role, never by its name.
#[derive(Clone, Debug)]
pub enum LinkedCopy {
    /// The body in the linked file.
    Found(LinkedBody),
    /// The linked file gives no body to use.
    Unavailable(String),
}

/// One solid body of a linked file.
#[derive(Clone, Debug)]
pub struct LinkedBody {
    /// The linked file's geometry, without its history.
    pub source: Arc<Model>,
    /// The body copied from it, by its id in `source`.
    pub body: String,
    /// Where the copy places the body, with its scale, before any mirror. It never reverses
    /// the hand of the body.
    pub transform: Transform,
    /// The plane the placed body is then mirrored about, for a mirrored copy.
    pub mirror: Option<MirrorPlane>,
}

/// The plane a copy mirrors its body about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MirrorPlane {
    /// A point on the plane.
    pub origin: [f64; 3],
    /// Its unit normal.
    pub normal: [f64; 3],
}

impl LinkedBody {
    /// The linked file's geometry holding only the copied body, placed as the copy places it
    /// and named `name`. A mirrored copy still needs its [`mirror`](Self::mirror) step.
    pub fn placed(&self, name: String) -> Result<Model, String> {
        let mut part = crate::with_bodies(&self.source, &[self.body.as_str()], name)?;
        for body in &mut part.ir.geometry.bodies {
            let own = body.transform.unwrap_or_default();
            body.transform = Some(
                self.transform
                    .compose(own)
                    .map_err(|_| "its placement is out of range".to_owned())?,
            );
        }
        Ok(part)
    }
}

/// Records the body each unresolved linked copy of `model`, read from `input`, starts from.
/// A copy whose body the file stores itself needs no linked file, and none is read for it.
pub(super) fn attach(
    model: &mut Model,
    input: &Path,
    report: &mut Report,
    decode: &Decode,
    finder: &Finder,
) {
    let copies: Vec<(String, Link)> = model
        .ir
        .design
        .features
        .iter()
        .filter(|feature| feature.suppressed != Some(Dimension::Literal(true)))
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Stored {
                bodies: None,
                origin: StoredOrigin::Linked(link),
                ..
            } => Some((feature.id.as_str().to_owned(), Link::clone(link))),
            _ => None,
        })
        .collect();
    for (feature, link) in copies {
        let copy = find(model, &link, input, report, decode, finder)
            .map_or_else(LinkedCopy::Unavailable, LinkedCopy::Found);
        model.linked_copies.insert(feature, copy);
    }
}

fn find(
    model: &Model,
    link: &Link,
    input: &Path,
    report: &mut Report,
    decode: &Decode,
    finder: &Finder,
) -> Result<LinkedBody, String> {
    let stored = definition(link)
        .and_then(|reference| {
            model
                .ir
                .model
                .product_definitions
                .iter()
                .find(|definition| definition.id == reference.definition)
        })
        .and_then(|definition| match &definition.storage {
            Storage::External(document) => document.path.as_ref(),
            _ => None,
        })
        .ok_or("the file its body was copied from is not stated in a form Dutchman reads yet")?
        .as_str();
    crate::names::saw_stored(stored, report);
    // Known before the linked file is read: a body that cannot be placed is no use.
    let (transform, mirror) = placement(link)?;
    let source = source(stored, input, report, decode, finder)?;
    let body = body(&source, link)?;
    Ok(LinkedBody {
        source,
        body,
        transform,
        mirror,
    })
}

/// Where a link places its body: the scale and rigid placement, then the plane it mirrors
/// about. A link that states no placement is refused, not read as the identity: many copies
/// are mirrored, and a body of the wrong hand can have the volume, area and bounds of the
/// right one.
fn placement(link: &Link) -> Result<(Transform, Option<MirrorPlane>), String> {
    let stated = link.transform.ok_or(
        "the file does not state where the copied body goes, or whether it is mirrored, in a form Dutchman reads yet",
    )?;
    let rows = stated.affine_rows();
    let (_, reflected) = rigid(&rows).map_err(|_| {
        "its copied body is placed with a stretch or a shear, which is not supported yet"
    })?;
    let (mut transform, mirror) = if reflected {
        let (origin, normal) = mirror_plane(&rows).ok_or(
            "its copied body is mirrored and also turned or moved, which is not supported yet",
        )?;
        (Transform::identity(), Some(MirrorPlane { origin, normal }))
    } else {
        (stated, None)
    };
    if let Some(scale) = link.scale {
        let s = scale.get();
        let scaling =
            Transform::affine([[s, 0.0, 0.0, 0.0], [0.0, s, 0.0, 0.0], [0.0, 0.0, s, 0.0]])
                .ok_or("the scale of the copy is out of range")?;
        transform = transform
            .compose(scaling)
            .map_err(|_| "the placement of the copy is out of range")?;
    }
    Ok((transform, mirror))
}

/// The definition a link reads: stated beside its picks, or by the one context they share.
fn definition(link: &Link) -> Option<&DefinitionRef> {
    if link.document.is_some() {
        return link.document.as_ref();
    }
    let Picks::Named(picks) = &link.source.as_ref()?.picks else {
        return None;
    };
    let mut stated = picks.as_slice().iter().map(|pick| match &pick.context {
        Some(PickContext::Definition(definition)) => Some(definition),
        _ => None,
    });
    let first = stated.next()??;
    stated.all(|other| other == Some(first)).then_some(first)
}

/// The geometry of the file `stored` names, read once however many copies link to it.
fn source(
    stored: &str,
    input: &Path,
    report: &mut Report,
    decode: &Decode,
    finder: &Finder,
) -> Result<Arc<Model>, String> {
    let file = file_name(stored);
    let format = match Format::from_path(Path::new(file)) {
        Some(format @ (Format::SolidEdgePart | Format::SolidEdgeSheetMetal)) => format,
        _ => {
            return Err(
                "its body was copied from a file that is not a Solid Edge part, which is not supported yet"
                    .to_owned(),
            )
        }
    };
    let path = finder
        .sibling_first(file, input_folder(input))
        .map_err(|_| {
            "the file its body was copied from was not found beside this file or in the search \
             folders; keep that file beside this one, or give the folder that holds it"
                .to_owned()
        })?
        .path;
    crate::names::saw_path(&path, report);
    let key = path.canonicalize().unwrap_or_else(|_| path.clone());
    if key == input.canonicalize().unwrap_or_else(|_| input.to_path_buf()) {
        return Err(
            "its link leads back to this same file, so it gives no body to start from".to_owned(),
        );
    }
    if let Some(known) = finder.linked.borrow().get(&key) {
        return known.clone();
    }
    let read = if finder.linked.borrow().len() >= MAX_PARTS {
        Err(format!("over Dutchman's limit of {MAX_PARTS} linked files"))
    } else {
        read(format, &path, input, report, decode)
    };
    finder.linked.borrow_mut().insert(key, read.clone());
    read
}

fn read(
    format: Format,
    path: &Path,
    input: &Path,
    report: &mut Report,
    decode: &Decode,
) -> Result<Arc<Model>, String> {
    // A reader without file access has no sizes to ask for; it caps each file itself.
    let size = |path: &Path| std::fs::metadata(path).map_or(0, |meta| meta.len());
    affordable(format, size(path), size(input), crate::available_memory())?;
    // What the linked file could not bring over says nothing about this design: the rebuilt
    // body is accepted only when it matches the body this file stores.
    let mut source = decode(format, path, &mut Report::default())
        .map_err(|_| "the file its body was copied from could not be read".to_owned())?;
    crate::names::saw_model(&source, report);
    crate::decode::geometry_only(&mut source.ir);
    source.ir.model.tessellations.clear();
    source.fidelity = None;
    // Nothing written from this geometry may name the linked file.
    "Linked file".clone_into(&mut source.name);
    source.source_file = None;
    Ok(Arc::new(source))
}

/// Whether a linked file of `bytes` can be read beside an input of `input` bytes: both count
/// against the input size limit, and reading it must fit in the memory free now.
fn affordable(
    format: Format,
    bytes: u64,
    input: u64,
    available: Option<u64>,
) -> Result<(), String> {
    if bytes.saturating_add(input) > MAX_INPUT_BYTES {
        return Err(format!(
            "this file and the file its body was copied from are together over the {MAX_INPUT_BYTES}-byte limit"
        ));
    }
    let needed = crate::estimate::Sizes {
        format,
        bytes,
        members: 1,
    }
    .calculate(&crate::estimate::Choices { history: false })
    .map_or(0, |estimate| estimate.peak_bytes);
    if available.is_some_and(|available| needed > available) {
        return Err(
            "there is not enough free memory to read the file its body was copied from; close other programs and convert again"
                .to_owned(),
        );
    }
    Ok(())
}

/// The body the link copies: the one it names, else the one body of the linked file. The link
/// does not say which body it means when the file has several, so none is chosen.
fn body(source: &Model, link: &Link) -> Result<String, String> {
    let bodies = &source.ir.geometry.bodies;
    if let Some(named) = named_body(link) {
        return bodies
            .iter()
            .find(|body| body.id == *named && body.kind == BodyKind::Solid)
            .map(|body| body.id.as_str().to_owned())
            .ok_or_else(|| {
                "the file its body was copied from no longer holds the solid body it names"
                    .to_owned()
            });
    }
    // Construction bodies are hidden, and are no part of the design.
    let mut shown = bodies.iter().filter(|body| body.visible != Some(false));
    match (shown.next(), shown.next()) {
        (Some(body), None) if body.kind == BodyKind::Solid => Ok(body.id.as_str().to_owned()),
        (Some(_), Some(_)) => Err(
            "the file its body was copied from holds several bodies, and the link does not say which one was copied"
                .to_owned(),
        ),
        _ => Err("the file its body was copied from holds no solid body".to_owned()),
    }
}

/// The body a link's one pick resolves to.
fn named_body(link: &Link) -> Option<&BodyId> {
    let Picks::Named(picks) = &link.source.as_ref()?.picks else {
        return None;
    };
    let [pick] = picks.as_slice() else {
        return None;
    };
    let [EntityRef::Body(body)] = pick.resolved.as_deref()? else {
        return None;
    };
    Some(body)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use std::cell::RefCell;

    use serde_json::json;

    use super::*;
    use crate::{Error, PartSearch};

    const COPY: &str = "test:design:feature#1";

    fn model(ir: cadmpeg_ir::CadIr) -> Model {
        Model {
            ir,
            fidelity: None,
            name: "part".to_owned(),
            source_file: Some("part.par".to_owned()),
            assembly: None,
            source_step: None,
            configuration_geometry: Default::default(),
            linked_copies: Default::default(),
            merge_bodies: false,
            openscad: None,
        }
    }

    fn cube() -> Model {
        model(cadmpeg_ir::examples::unit_cube().unwrap())
    }

    fn identity() -> serde_json::Value {
        json!([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ])
    }

    /// The reflection about the plane x = 15.
    fn mirrored() -> serde_json::Value {
        json!([
            [-1.0, 0.0, 0.0, 30.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ])
    }

    /// A cube whose history starts with a copy linked to the file at `path`, in place unless
    /// `link` says otherwise; `link` adds what else the link states, and null takes a field out.
    fn copied(path: &str, link: serde_json::Value) -> Model {
        let mut wire = crate::ir_wire::to_value(&cube().ir).unwrap();
        wire["model"]["product_definitions"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "id": "test:model:definition#linked",
                "storage": {"kind": "external", "path": path},
                "bom_properties": {}, "bodies": [], "occurrences": [], "instance_bodies": [],
            }));
        let mut origin = json!({"kind": "linked", "transform": identity(),
            "document": {"definition": "test:model:definition#linked"}});
        for (key, value) in link.as_object().unwrap() {
            origin[key] = value.clone();
        }
        origin
            .as_object_mut()
            .unwrap()
            .retain(|_, value| !value.is_null());
        wire["design"]["features"] = json!([{"id": COPY, "name": "Part Copy 1",
            "definition": {"operation": {"kind": "stored", "value": {
                "tessellations": [], "origin": origin,
                "native_options": {}, "source_settings": {}}}}}]);
        model(crate::ir_wire::from_str(&wire.to_string()).unwrap())
    }

    /// A folder of placeholder part files, each decoding to the model given for its name, and
    /// the files decoded so far.
    struct Project {
        dir: tempfile::TempDir,
        parts: Vec<(&'static str, Model)>,
        reads: RefCell<Vec<String>>,
    }

    impl Project {
        fn new(parts: Vec<(&'static str, Model)>) -> Self {
            let dir = tempfile::tempdir().unwrap();
            for (name, _) in &parts {
                std::fs::write(dir.path().join(name), b"").unwrap();
            }
            Project {
                dir,
                parts,
                reads: RefCell::default(),
            }
        }

        fn read(&self, name: &str) -> (Model, Report) {
            let finder = Finder::new(&PartSearch::project(self.dir.path()));
            self.read_with(name, &finder)
        }

        fn read_with(&self, name: &str, finder: &Finder) -> (Model, Report) {
            let decode = |_: Format, path: &Path, _: &mut Report| -> Result<Model, Error> {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                let (_, model) = self.parts.iter().find(|(part, _)| *part == name).unwrap();
                self.reads.borrow_mut().push(name);
                Ok(model.clone())
            };
            let mut report = Report::default();
            let model = crate::assembly::read(
                Format::SolidEdgePart,
                &self.dir.path().join(name),
                &mut report,
                &decode,
                finder,
                &mut Vec::new(),
            )
            .unwrap();
            (model, report)
        }
    }

    fn found(model: &Model) -> &LinkedBody {
        match &model.linked_copies[COPY] {
            LinkedCopy::Found(body) => body,
            LinkedCopy::Unavailable(why) => panic!("{why}"),
        }
    }

    fn unavailable(model: &Model) -> &str {
        match &model.linked_copies[COPY] {
            LinkedCopy::Unavailable(why) => {
                assert!(
                    !why.contains("source.par") && !why.contains("part.par"),
                    "{why}"
                );
                why
            }
            LinkedCopy::Found(_) => panic!("a body was found"),
        }
    }

    #[test]
    fn a_copy_starts_from_the_one_body_of_the_file_beside_it() {
        let project = Project::new(vec![
            ("part.par", copied(r"C:\work\parts\source.par", json!({}))),
            ("source.par", cube()),
        ]);
        let (model, _) = project.read("part.par");
        let body = found(&model);
        assert_eq!(body.body, cube().ir.geometry.bodies[0].id.as_str());
        assert_eq!(body.transform, Transform::identity());
        assert_eq!(body.mirror, None);
        assert_eq!(*project.reads.borrow(), ["part.par", "source.par"]);
        // Nothing written from it can name the linked file.
        assert_eq!(body.source.source_file, None);
        let placed = body.placed("Part Copy 1".to_owned()).unwrap();
        assert_eq!(placed.name, "Part Copy 1");
        assert_eq!(placed.ir.geometry.bodies.len(), 1);
        assert_eq!(placed.ir.geometry.faces.len(), 6);
    }

    #[test]
    fn a_stated_scale_applies_before_the_stated_placement() {
        let link = json!({"scale": 2.0, "transform":
            [[1.0, 0.0, 0.0, 5.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, -3.0]]});
        let project = Project::new(vec![
            ("part.par", copied("source.par", link)),
            ("source.par", cube()),
        ]);
        let (model, _) = project.read("part.par");
        let body = found(&model);
        assert_eq!(body.mirror, None);
        let placed = body.placed("Copy".to_owned()).unwrap();
        assert_eq!(
            placed.ir.geometry.bodies[0]
                .transform
                .unwrap()
                .affine_rows(),
            [
                [2.0, 0.0, 0.0, 5.0],
                [0.0, 2.0, 0.0, 0.0],
                [0.0, 0.0, 2.0, -3.0]
            ]
        );
    }

    #[test]
    fn a_stated_reflection_is_a_mirror_plane_and_not_a_placement() {
        let project = Project::new(vec![
            (
                "part.par",
                copied("source.par", json!({"transform": mirrored()})),
            ),
            ("source.par", cube()),
        ]);
        let (model, _) = project.read("part.par");
        let body = found(&model);
        assert_eq!(body.transform, Transform::identity());
        assert_eq!(
            body.mirror,
            Some(MirrorPlane {
                origin: [15.0, 0.0, 0.0],
                normal: [1.0, 0.0, 0.0],
            })
        );
    }

    #[test]
    fn a_copy_with_no_stated_placement_is_never_built_in_place() {
        for link in [
            json!({"transform": null}),
            json!({"transform": null, "scale": 1.0}),
        ] {
            let project = Project::new(vec![
                ("part.par", copied("source.par", link)),
                ("source.par", cube()),
            ]);
            let (model, _) = project.read("part.par");
            let why = unavailable(&model);
            assert!(why.contains("whether it is mirrored"), "{why}");
            assert_eq!(*project.reads.borrow(), ["part.par"]);
        }
    }

    #[test]
    fn a_placement_that_is_neither_rigid_nor_one_mirror_is_refused() {
        let slid = json!([
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 5.0],
            [0.0, 0.0, 1.0, 0.0]
        ]);
        let stretched = json!([
            [2.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ]);
        for (transform, reason) in [(slid, "also turned or moved"), (stretched, "a stretch")] {
            let project = Project::new(vec![
                (
                    "part.par",
                    copied("source.par", json!({"transform": transform})),
                ),
                ("source.par", cube()),
            ]);
            let (model, _) = project.read("part.par");
            let why = unavailable(&model);
            assert!(why.contains(reason), "{why}");
        }
    }

    #[test]
    fn two_copies_of_one_file_keep_their_own_placements() {
        const SECOND: &str = "test:design:feature#2";
        let mut part = copied("source.par", json!({"transform": mirrored()}));
        let mut wire = crate::ir_wire::to_value(&part.ir).unwrap();
        let mut second = wire["design"]["features"][0].clone();
        second["id"] = json!(SECOND);
        second["definition"]["operation"]["value"]["origin"]["transform"] = identity();
        wire["design"]["features"]
            .as_array_mut()
            .unwrap()
            .push(second);
        part.ir = crate::ir_wire::from_str(&wire.to_string()).unwrap();
        let project = Project::new(vec![("part.par", part), ("source.par", cube())]);
        let (model, _) = project.read("part.par");
        let LinkedCopy::Found(other) = &model.linked_copies[SECOND] else {
            panic!("the second copy has a body");
        };
        assert!(found(&model).mirror.is_some());
        assert_eq!(other.mirror, None);
        assert!(Arc::ptr_eq(&found(&model).source, &other.source));
        assert_eq!(*project.reads.borrow(), ["part.par", "source.par"]);
    }

    #[test]
    fn a_broken_link_still_gives_its_body() {
        let project = Project::new(vec![
            (
                "part.par",
                copied("source.par", json!({"associative": false})),
            ),
            ("source.par", cube()),
        ]);
        found(&project.read("part.par").0);
    }

    #[test]
    fn a_missing_file_is_named_by_its_role() {
        let project = Project::new(vec![("part.par", copied("source.par", json!({})))]);
        let (model, _) = project.read("part.par");
        assert!(unavailable(&model).contains("was not found beside this file"));
        assert_eq!(*project.reads.borrow(), ["part.par"]);
    }

    #[test]
    fn a_file_of_several_bodies_leaves_the_choice_open() {
        let mut two = cube();
        let second = two.ir.geometry.bodies[0].clone();
        two.ir.geometry.bodies.push(second);
        let project = Project::new(vec![
            ("part.par", copied("source.par", json!({}))),
            ("source.par", two.clone()),
        ]);
        let (model, _) = project.read("part.par");
        assert!(unavailable(&model).contains("holds several bodies"));

        // A hidden construction body is no part of the design.
        two.ir.geometry.bodies[1].visible = Some(false);
        let project = Project::new(vec![
            ("part.par", copied("source.par", json!({}))),
            ("source.par", two),
        ]);
        found(&project.read("part.par").0);
    }

    #[test]
    fn a_file_linked_to_itself_is_not_read_again() {
        let project = Project::new(vec![("part.par", copied("part.par", json!({})))]);
        let (model, _) = project.read("part.par");
        assert!(unavailable(&model).contains("back to this same file"));
        assert_eq!(*project.reads.borrow(), ["part.par"]);
    }

    #[test]
    fn two_files_that_copy_from_each_other_are_read_once_each() {
        let project = Project::new(vec![
            ("part.par", copied("source.par", json!({}))),
            ("source.par", copied("part.par", json!({}))),
        ]);
        let (model, _) = project.read("part.par");
        // The linked file stores its own final body, so its links are not followed.
        found(&model);
        assert_eq!(*project.reads.borrow(), ["part.par", "source.par"]);
    }

    #[test]
    fn parts_that_copy_from_one_file_read_it_once() {
        let project = Project::new(vec![
            ("part.par", copied("source.par", json!({}))),
            ("other.par", copied("source.par", json!({}))),
            ("source.par", cube()),
        ]);
        let finder = Finder::new(&PartSearch::project(project.dir.path()));
        let (first, _) = project.read_with("part.par", &finder);
        let (second, _) = project.read_with("other.par", &finder);
        assert!(Arc::ptr_eq(&found(&first).source, &found(&second).source));
        assert_eq!(
            *project.reads.borrow(),
            ["part.par", "source.par", "other.par"]
        );
    }

    #[test]
    fn a_copy_from_an_assembly_is_not_supported_yet() {
        let project = Project::new(vec![("part.par", copied("source.asm", json!({})))]);
        let (model, _) = project.read("part.par");
        assert!(unavailable(&model).contains("not supported yet"));
    }

    #[test]
    fn a_suppressed_copy_reads_no_file() {
        let mut part = copied("source.par", json!({}));
        part.ir.design.features[0].suppressed = Some(Dimension::Literal(true));
        let project = Project::new(vec![("part.par", part), ("source.par", cube())]);
        let (model, _) = project.read("part.par");
        assert!(model.linked_copies.is_empty());
        assert_eq!(*project.reads.borrow(), ["part.par"]);
    }

    #[test]
    fn the_linked_file_counts_against_the_size_and_memory_limits() {
        let check =
            |bytes, input, available| affordable(Format::SolidEdgePart, bytes, input, available);
        assert!(check(1_000, 1_000, None).is_ok());
        let over = check(MAX_INPUT_BYTES, 1, None).unwrap_err();
        assert!(over.contains("together over"), "{over}");
        assert!(check(u64::MAX, u64::MAX, None).is_err());
        let full = check(100_000_000, 1, Some(1)).unwrap_err();
        assert!(full.contains("not enough free memory"), "{full}");
    }
}
