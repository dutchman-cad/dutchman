//! The model's geometry restated as STEP text, the form a SolidCraft Import keeps.

mod bounds;
mod split;
mod surfaces;
pub(crate) use split::split_sheet_edges;
pub(crate) use surfaces::Item;
pub(crate) use surfaces::{bare_items, holds_geometry, items, restate_items, MARK};

use cadmpeg_ir::codec::write::target::TargetRequest;
use cadmpeg_ir::codec::write::EncodeInput;
use cadmpeg_registry::{build_encoder, Format};
use dutchman_core::{Error, Model, Report, Severity, Stage};
use std::io::{self, Write};

/// The STEP schema written: AP214, which SolidCraft writes and reads natively.
const SCHEMA: &str = "ap214";

/// The name cadmpeg's STEP writer gives a product it has no name for.
const PLACEHOLDER: &str = "'cadmpeg_model'";

/// cadmpeg's code for procedural surfaces its STEP writer had no form for.
const PROCEDURAL_NOT_WRITTEN: &str = "step/geometry.procedural-definition-not-written";

/// The largest STEP text SolidCraft's reader accepts.
pub(crate) const MAX_STEP_BYTES: usize = 512 << 20;

/// Holds a restatement up to the import limit. Past it the bytes are dropped and only
/// counted, so a refusal can state the size without keeping an oversized STEP in memory.
struct StepBuffer {
    bytes: Vec<u8>,
    limit: usize,
    len: usize,
}

impl StepBuffer {
    fn new(limit: usize) -> Self {
        Self {
            bytes: Vec::new(),
            limit,
            len: 0,
        }
    }

    fn exceeded(&self) -> bool {
        self.len > self.limit
    }
}

impl Write for StepBuffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.len = self.len.saturating_add(bytes.len());
        if self.exceeded() {
            self.bytes = Vec::new();
        } else {
            self.bytes.extend_from_slice(bytes);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn step_too_large(model: &Model, bytes: usize, limit: usize) -> Error {
    if let [body] = model.ir.geometry.bodies.as_slice() {
        let id = body.id.to_string();
        return Error::Encode(format!(
            "body {} needs {bytes} bytes of STEP, over SolidCraft's {limit} byte import limit; simplify it in the source application and convert again",
            body.name.as_deref().unwrap_or(&id)
        ));
    }
    Error::Encode(
        "the design's STEP restatement is over SolidCraft's 512 MB import limit; convert parts separately with `dutchman convert FILE --part N` (use `dutchman diagnose FILE` to find part numbers), or export fewer components from the source application and convert again".to_owned(),
    )
}

/// Restates the model as STEP AP214 text, recording what the restatement drops.
///
/// cadmpeg is third-party code run on models decoded from hostile input, so a panic inside it
/// is caught and returned as [`Error::Encode`] instead of taking the process down.
pub(crate) fn restate(model: &Model, report: &mut Report) -> Result<String, Error> {
    guarded(model, report, MAX_STEP_BYTES, false)
}

/// [`restate`] for text that is stored with [`Container::add_imports`]: a design over the
/// import limit is restated whole when each of its bodies fits an import of its own.
///
/// [`Container::add_imports`]: crate::container::Container::add_imports
pub(crate) fn restate_for_imports(model: &Model, report: &mut Report) -> Result<String, Error> {
    guarded(model, report, MAX_STEP_BYTES, true)
}

fn guarded(model: &Model, report: &mut Report, limit: usize, split: bool) -> Result<String, Error> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        restate_with_limit(model, report, limit, split)
    }))
    .unwrap_or_else(|_| {
        Err(Error::Restate(
            "cadmpeg's STEP writer failed unexpectedly on this model".to_owned(),
        ))
    })
}

/// Whether the model has geometry a STEP restatement can carry, found by planning the
/// restatement without writing it; `Err` with what conversion would say otherwise.
pub(crate) fn restatable(model: &Model) -> Result<(), Error> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| plan(model).map(|_| ())))
        .unwrap_or_else(|_| {
            Err(Error::Restate(
                "cadmpeg's STEP writer failed unexpectedly on this model".to_owned(),
            ))
        })
}

/// cadmpeg's plan for restating the model as STEP, refused when it carries no geometry.
fn plan(model: &Model) -> Result<cadmpeg_ir::codec::write::ExportPlan, Error> {
    if crate::sketches_only(model) {
        let subject = if model
            .source_file
            .as_deref()
            .is_some_and(|name| name.ends_with(".onshape-bundle"))
        {
            "the Part Studio"
        } else {
            "the design"
        };
        return Err(Error::NoGeometry(format!(
            "{subject} has only sketches, no bodies"
        )));
    }
    geometry_plan(model)
}

/// Check geometry alone, without consulting sketch-only history classification.
pub(crate) fn geometry_restatable(model: &Model) -> Result<(), Error> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        geometry_plan(model).map(|_| ())
    }))
    .unwrap_or_else(|_| {
        Err(Error::Restate(
            "cadmpeg's STEP writer failed unexpectedly on this model".to_owned(),
        ))
    })
}

fn geometry_plan(model: &Model) -> Result<cadmpeg_ir::codec::write::ExportPlan, Error> {
    geometry_plan_checked(model, true)
}

fn geometry_plan_checked(
    model: &Model,
    check_voids: bool,
) -> Result<cadmpeg_ir::codec::write::ExportPlan, Error> {
    // With no bodies at all, cadmpeg plans an empty file rather than saying so. Without a face,
    // cadmpeg writes what is left (wire edges, points), none of it a solid or a surface.
    if model.ir.geometry.bodies.is_empty() || model.ir.geometry.faces.is_empty() {
        return Err(no_geometry());
    }
    let input = EncodeInput::new(&model.ir, model.fidelity.as_ref())
        .with_target(TargetRequest::Explicit(SCHEMA));
    let plan = build_encoder(Format::Step)
        .plan(input)
        .map_err(|err| Error::Restate(format!("cannot restate the model as STEP: {err}")))?;
    let losses = &plan.report().losses;
    if losses
        .iter()
        .any(|loss| loss.code.to_string() == "step/export.no-exportable-solids")
    {
        return Err(no_geometry());
    }
    // cadmpeg keeps what survives of a body whose faces cannot be bounded (its edges as wires,
    // its vertices as points) and says so once per face: when that is every face, nothing it
    // writes is a solid or a surface.
    let unbounded = losses
        .iter()
        .filter(|loss| loss.code.to_string() == "step/topology.face-no-writable-bounds")
        .count();
    if unbounded >= model.ir.geometry.faces.len() {
        return Err(no_geometry());
    }
    // Native SolidWorks regions can include cavity shells. cadmpeg writes a region of one outer
    // shell and closed void shells as one BREP_WITH_VOIDS, which SolidCraft imports as a single
    // solid with its cavities. When it cannot (a shell with no writable faces, or open shells
    // written as a surface model), the shells would import separately and lose the solid/void
    // relationship; refuse before writing a wrong shape.
    if check_voids
        && is_solidworks_part(model)
        && has_multi_shell_solid_region(model)
        && losses
            .iter()
            .any(|loss| loses_void_relationship(&loss.code.to_string()))
    {
        return Err(Error::Restate(
            "SolidWorks solid regions with voids that STEP cannot write as closed shells are not supported yet: STEP fallback cannot preserve their solid/void relationship; export STEP from the source application and convert that instead".to_owned(),
        ));
    }
    Ok(plan)
}

/// Attribute each void loss; an unknown subject conservatively selects all cavity bodies.
pub(crate) fn void_bodies(
    ir: &cadmpeg_ir::CadIr,
    losses: &[cadmpeg_ir::report::loss::LossNote],
) -> std::collections::BTreeSet<String> {
    let candidates: std::collections::BTreeSet<_> = ir
        .geometry
        .regions
        .iter()
        .filter(|region| region.stated_shells().count() > 1)
        .filter(|region| {
            ir.geometry.bodies.iter().any(|body| {
                body.id == region.body && body.kind == cadmpeg_ir::topology::BodyKind::Solid
            })
        })
        .map(|region| region.body.to_string())
        .collect();
    let Some(owners) = dutchman_core::body_owners(ir) else {
        return candidates;
    };
    let mut budget = 1_000_000usize;
    let mut omitted = std::collections::BTreeSet::new();
    for loss in losses
        .iter()
        .filter(|loss| loses_void_relationship(&loss.code.to_string()))
    {
        let Ok(value) = serde_json::to_value(loss) else {
            return candidates;
        };
        let mut attributed = std::collections::BTreeSet::new();
        // Subject and entity may be a typed identity wrapper. Never attribute from message text.
        for key in ["subject", "entity"] {
            if let Some(value) = value.get(key) {
                let text = value.to_string();
                for (id, bodies) in &owners {
                    let Some(left) = budget.checked_sub(1) else {
                        return candidates;
                    };
                    budget = left;
                    if text.split('"').any(|token| token == id) {
                        attributed.extend(bodies.iter().cloned());
                    }
                }
            }
        }
        if attributed.is_empty() {
            return candidates;
        }
        omitted.extend(attributed);
    }
    omitted
}

/// Prepare a single consistent source for geometry, history and replay. Successful designs
/// retain their original model. The second plan must preserve every remaining void.
pub(crate) fn recover_voids(model: &Model, report: &mut Report) -> Option<Model> {
    each_part(model, report, &|part, _, report| {
        recover_part_voids(part, report)
    })
}

/// `model` with `recover` applied to it and to every part it places, at any depth; `None` when
/// that changes nothing. `recover` is told whether an assembly places the part.
fn each_part(
    model: &Model,
    report: &mut Report,
    recover: &dyn Fn(&Model, bool, &mut Report) -> Option<Model>,
) -> Option<Model> {
    fn visit(
        model: &Model,
        report: &mut Report,
        depth: usize,
        budget: &mut usize,
        recover: &dyn Fn(&Model, bool, &mut Report) -> Option<Model>,
    ) -> Option<Model> {
        *budget = budget.checked_sub(1)?;
        if depth >= dutchman_core::MAX_DEPTH {
            return None;
        }
        let mut reduced = recover(model, depth > 0, report);
        if let Some(assembly) = &model.assembly {
            for (index, part) in assembly
                .parts
                .iter()
                .take(dutchman_core::MAX_PARTS)
                .enumerate()
            {
                if let Some(part) = visit(part, report, depth + 1, budget, recover) {
                    let target = reduced.get_or_insert_with(|| model.clone());
                    if let Some(slot) = target
                        .assembly
                        .as_mut()
                        .and_then(|assembly| assembly.parts.get_mut(index))
                    {
                        *slot = part;
                    }
                }
            }
        }
        reduced
    }
    let mut budget = dutchman_core::MAX_PARTS;
    visit(model, report, 0, &mut budget, recover)
}

/// The loss code of a body left out because SolidCraft can't hold one of its numbers.
const NUMBER_OUT_OF_RANGE: &str = "body.number-out-of-range";

/// `model` without the bodies whose STEP text has a number SolidCraft can't hold, each named in
/// `report`; `None` when no such body is found or nothing else is left to write. Only for a
/// design the container refused for such a number: finding the bodies restates each part.
pub(crate) fn recover_numbers(model: &Model, report: &mut Report) -> Option<Model> {
    let mut notes = Report::default();
    // The writer leaves out bodies with a lost void before it restates anything.
    let voids = recover_voids(model, &mut notes);
    let model = voids.as_ref().unwrap_or(model);
    // An assembly written as one part has its own bodies restated, not its parts'.
    let flat = crate::flattened_assembly(model).is_some();
    let reduced = if flat {
        recover_part_numbers(model, false, &mut notes)?
    } else {
        each_part(model, &mut notes, &|part, placed, report| {
            // An assembly's bodies are written with its parts.
            part.assembly
                .is_none()
                .then(|| recover_part_numbers(part, placed, report))
                .flatten()
        })?
    };
    if let (false, Some(assembly)) = (flat, &reduced.assembly) {
        // Leaving out all there is would write an empty design instead of the refusal.
        if !crate::any_part(assembly) {
            return None;
        }
    }
    report.append(notes);
    Some(reduced)
}

/// The STEP text of `model` as an import stores it, checked for numbers SolidCraft can't hold:
/// `None` when it has no text to check.
fn numbers_fit(model: &Model) -> Option<bool> {
    let text = guarded(model, &mut Report::default(), usize::MAX, false).ok()?;
    Some(crate::container::validate_step_numbers(text.as_bytes()).is_ok())
}

/// The bodies of `ids` whose own STEP text has a number SolidCraft can't hold, found by halving
/// so that one bad body among many takes few restatements. When a group is refused but no body
/// in it is refused alone, the number can't be told apart from its bodies: all are named.
fn number_bodies(model: &Model, ids: &[&str], found: &mut std::collections::BTreeSet<String>) {
    let fits = dutchman_core::with_bodies(model, ids, model.name.clone())
        .ok()
        .and_then(|part| numbers_fit(&part));
    // Without text (a body with no face, say) a single body is not known to be at fault, but
    // it must not hide the others of its group.
    if fits == Some(true) || (fits.is_none() && ids.len() < 2) {
        return;
    }
    if ids.len() < 2 {
        found.extend(ids.iter().map(|id| (*id).to_owned()));
        return;
    }
    let before = found.len();
    let (left, right) = ids.split_at(ids.len() / 2);
    number_bodies(model, left, found);
    number_bodies(model, right, found);
    if fits == Some(false) && found.len() == before {
        found.extend(ids.iter().map(|id| (*id).to_owned()));
    }
}

fn recover_part_numbers(model: &Model, placed: bool, report: &mut Report) -> Option<Model> {
    if model.ir.geometry.bodies.is_empty() {
        return None;
    }
    // A STEP input is stored as it is, so its own text decides. When none of the bodies read
    // from it has such a number, no body is to blame and the refusal stands.
    let fits = match &model.source_step {
        Some(text) => Some(crate::container::validate_step_numbers(text.as_bytes()).is_ok()),
        None => numbers_fit(model),
    };
    if fits != Some(false) {
        return None;
    }
    let ids: Vec<&str> = model
        .ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .collect();
    let mut omitted = std::collections::BTreeSet::new();
    number_bodies(model, &ids, &mut omitted);
    if omitted.is_empty() {
        return None;
    }
    let mut history = Report::default();
    let reduced = without_bodies(model, &omitted, placed, &mut history)
        .filter(|reduced| numbers_fit(reduced) == Some(true));
    let reduced = match reduced {
        Some(reduced) => {
            report.append(history);
            reduced
        }
        // Nothing of the part can be written. An assembly keeps its component, empty, so what
        // is placed in or joined to it still holds.
        None if placed => {
            omitted.extend(ids.iter().map(|id| (*id).to_owned()));
            let mut reduced = model.clone();
            reduced.ir.geometry = Default::default();
            for definition in &mut reduced.ir.model.product_definitions {
                definition.bodies.clear();
            }
            reduced.ir.design = Default::default();
            reduced.configuration_geometry = Default::default();
            reduced.source_step = None;
            reduced
        }
        None => return None,
    };
    if model.source_step.is_some() {
        report.push_at(
            Stage::Write,
            Severity::Info,
            crate::GEOMETRY,
            "the STEP file is restated, not passed on as it is, because a body is left out",
        );
    }
    for body in model
        .ir
        .geometry
        .bodies
        .iter()
        .filter(|body| omitted.contains(body.id.as_str()))
    {
        let name = body.name.as_deref().unwrap_or(body.id.as_str());
        let part = model
            .ir
            .model
            .product_definitions
            .iter()
            .find(|part| part.bodies.contains(&body.id))
            // Only a name people see; an internal id helps no one.
            .and_then(|part| part.label.as_deref().or(part.source_name.as_deref()))
            .or(placed.then_some(model.name.as_str()))
            .filter(|part| !part.is_empty());
        let name = part.map_or_else(|| name.to_owned(), |part| format!("{name} in part {part}"));
        report.saw(&name);
        report.push_coded_at(
            Stage::Project,
            Severity::Dropped,
            format!("body {name}"),
            NUMBER_OUT_OF_RANGE,
            "left out: a number in its geometry is not finite or is over 1e9, more than a design can hold; not supported yet",
        );
    }
    Some(reduced)
}

/// `model` without the `omitted` bodies and whatever refers to them. Its history is kept only
/// when the rest of it doesn't depend on them.
fn without_bodies(
    model: &Model,
    omitted: &std::collections::BTreeSet<String>,
    placed: bool,
    report: &mut Report,
) -> Option<Model> {
    let kept: Vec<&str> = model
        .ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .filter(|id| !omitted.contains(*id))
        .collect();
    if kept.is_empty() {
        return None;
    }
    let owners = dutchman_core::body_owners(&model.ir);
    let mut reduced = match owners
        .as_ref()
        .and_then(|owners| omit(model, owners, omitted))
    {
        Some(reduced) => reduced,
        // Too large to tell what belongs to which body: keep the geometry the others reach.
        None => {
            let mut reduced = dutchman_core::with_bodies(model, &kept, model.name.clone()).ok()?;
            reduced.assembly = model.assembly.clone();
            reduced.merge_bodies = model.merge_bodies;
            // No history was kept; the design it came from may have had one.
            if !model.ir.design.features.is_empty() {
                history_lost(omitted.len(), report);
            }
            reduced.ir.design = Default::default();
            return Some(reduced);
        }
    };
    reduced.source_step = None;
    let steps = owners
        .as_ref()
        .and_then(|owners| omitted_steps(model, owners, omitted));
    // Every left-out body must have a step known to make it, or that step would stay. The parts
    // of an assembly are mapped without the losses of the whole design, so such a step could
    // not be told to stay out there.
    let steps = steps.filter(|steps| {
        !placed
            && omitted
                .iter()
                .all(|body| steps.values().any(|made| made.contains(body)))
    });
    if let Some(steps) = steps {
        report_omitted_steps(&steps, report);
    } else if !reduced.ir.design.features.is_empty() {
        reduced.ir.design = Default::default();
        history_lost(omitted.len(), report);
    }
    Some(reduced)
}

fn recover_part_voids(model: &Model, report: &mut Report) -> Option<Model> {
    if !is_solidworks_part(model) || !has_multi_shell_solid_region(model) {
        return None;
    }
    let probe = geometry_plan_checked(model, false).ok()?;
    if !probe
        .report()
        .losses
        .iter()
        .any(|loss| loses_void_relationship(&loss.code.to_string()))
    {
        return None;
    }
    let omitted = void_bodies(&model.ir, &probe.report().losses);
    let owners = dutchman_core::body_owners(&model.ir)?;
    let mut reduced = omit(model, &owners, &omitted)?;
    if !reduced
        .ir
        .geometry
        .bodies
        .iter()
        .any(|body| body.kind == cadmpeg_ir::topology::BodyKind::Solid)
    {
        return None;
    }
    let second = geometry_plan(&reduced).ok()?;
    if second
        .report()
        .losses
        .iter()
        .any(|loss| loses_void_relationship(&loss.code.to_string()))
    {
        return None;
    }
    if let Some(steps) = omitted_steps(model, &owners, &omitted) {
        report_omitted_steps(&steps, report);
    } else if !reduced.ir.design.features.is_empty() {
        reduced.ir.design = Default::default();
        history_lost(1, report);
    }
    for body in model
        .ir
        .geometry
        .bodies
        .iter()
        .filter(|body| omitted.contains(body.id.as_str()))
    {
        let name = body.name.as_deref().unwrap_or(body.id.as_str());
        let part = model
            .ir
            .model
            .product_definitions
            .iter()
            .find(|part| part.bodies.contains(&body.id))
            .and_then(|part| {
                serde_json::to_value(part).ok().map(|value| {
                    value
                        .get("name")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or(part.id.as_str())
                        .to_owned()
                })
            })
            .unwrap_or_else(|| model.name.clone());
        report.push_coded_at(Stage::Project, Severity::Dropped, format!("body {name} in part {part}"), "body.voids-not-closed", "left out because STEP cannot preserve its solid/void relationship as closed shells; not supported yet");
    }
    Some(reduced)
}

/// `model` with the geometry only the `omitted` bodies use left out, in the retained
/// configurations too.
fn omit(
    model: &Model,
    owners: &std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    omitted: &std::collections::BTreeSet<String>,
) -> Option<Model> {
    let mut reduced = model.clone();
    dutchman_core::omit_bodies(&mut reduced.ir, owners, omitted);
    // A retained configuration snapshot must not reintroduce the omitted source bodies.
    for snapshot in reduced.configuration_geometry.values_mut() {
        let snapshot = std::sync::Arc::make_mut(snapshot);
        let snapshot_owners = dutchman_core::body_owners(snapshot)?;
        dutchman_core::omit_bodies(snapshot, &snapshot_owners, omitted);
        snapshot.design = Default::default();
    }
    Some(reduced)
}

/// The steps that make only `omitted` bodies, each with those bodies, when the other steps don't depend on them;
/// `None` when the history can't be kept.
///
/// Retain history only when every output names a final body and retained features
/// have no references into omitted geometry. Unknown intermediate states take the
/// geometry-only path rather than guessing independence.
fn omitted_steps(
    model: &Model,
    owners: &std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    omitted: &std::collections::BTreeSet<String>,
) -> Option<std::collections::BTreeMap<String, Vec<String>>> {
    let final_ids: std::collections::BTreeSet<_> = model
        .ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .collect();
    let projected = dutchman_core::design_history::project(&model.ir, &mut Report::default());
    let features = projected
        .as_ref()
        .and_then(|(rows, _)| rows.get("features"))
        .and_then(serde_json::Value::as_array);
    let outputs = |feature: &serde_json::Value| -> Vec<String> {
        feature
            .get("outputs")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_str)
            .map(str::to_owned)
            .collect()
    };
    let omitted_features: std::collections::BTreeMap<_, _> = features
        .into_iter()
        .flatten()
        .filter_map(|feature| {
            let made = outputs(feature);
            let id = feature.get("id").and_then(serde_json::Value::as_str)?;
            made.iter()
                .any(|id| omitted.contains(id))
                .then(|| (id.to_owned(), made))
        })
        .collect();
    let independent = model.ir.design.features.len() <= 10_000
        && !model
            .ir
            .design
            .evaluations
            .iter()
            .any(|state| state.content.is_some())
        && features.is_some_and(|features| {
            features.iter().all(|feature| {
                let outputs = outputs(feature);
                if outputs.iter().any(|id| !final_ids.contains(id.as_str())) {
                    return false;
                }
                let gone = outputs
                    .iter()
                    .filter(|id| omitted.contains(id.as_str()))
                    .count();
                if gone > 0 && gone != outputs.len() {
                    return false;
                }
                let text = feature.to_string();
                text.len() <= 1_000_000
                    && !text.contains("unresolved")
                    && !text.split('"').any(|id| {
                        (gone == 0 && omitted_features.contains_key(id))
                            || owners.get(id).is_some_and(|bodies| {
                                bodies
                                    .iter()
                                    .any(|body| omitted.contains(body) != (gone > 0))
                            })
                    })
            })
        });
    independent.then_some(omitted_features)
}

fn report_omitted_steps(
    steps: &std::collections::BTreeMap<String, Vec<String>>,
    report: &mut Report,
) {
    for id in steps.keys() {
        report.push_coded(
            Severity::Dropped,
            id.clone(),
            "history/omitted-solid",
            "it makes a solid that is left out",
        );
    }
}

fn history_lost(bodies: usize, report: &mut Report) {
    let (solids, them) = if bodies == 1 {
        ("one solid is".to_owned(), "it")
    } else {
        (format!("{bodies} solids are"), "them")
    };
    report.push(
        Severity::Degraded,
        "history",
        format!("written without history: {solids} left out, and we can't tell which features depend on {them}"),
    );
}

fn is_solidworks_part(model: &Model) -> bool {
    model.source_file.as_deref().is_some_and(|path| {
        std::path::Path::new(path)
            .extension()
            .and_then(std::ffi::OsStr::to_str)
            .is_some_and(|ext| ext.eq_ignore_ascii_case("sldprt"))
    })
}

fn has_multi_shell_solid_region(model: &Model) -> bool {
    model.ir.geometry.regions.iter().any(|region| {
        region.stated_shells().count() > 1
            && model.ir.geometry.bodies.iter().any(|body| {
                body.id == region.body && body.kind == cadmpeg_ir::topology::BodyKind::Solid
            })
    })
}

/// The cadmpeg STEP losses after which a region's void shells no longer import as voids.
fn loses_void_relationship(code: &str) -> bool {
    matches!(
        code,
        "step/topology.region-omitted-void-shell"
            | "step/topology.region-no-writable-outer-shell"
            | "step/topology.region-solid-reduced-to-sheet"
    )
}

fn no_geometry() -> Error {
    Error::NoGeometry("the model has no solids or surfaces SolidCraft can import".to_owned())
}

fn restate_with_limit(
    model: &Model,
    report: &mut Report,
    limit: usize,
    split: bool,
) -> Result<String, Error> {
    let plan = plan(model)?;
    let endpoints_unstated = dutchman_core::ir_wire::to_value(&model.ir)
        .ok()
        .and_then(|wire| bounds::endpoints_unstated(&wire))
        .unwrap_or(0);
    if endpoints_unstated > 0 {
        report.push_at(
            Stage::Write,
            Severity::Info,
            "geometry",
            format!(
                "{} face bound(s) use an edge with no stated end vertices: their coedge order is kept as decoded, because endpoints are not evaluated from the edge's curve",
                endpoints_unstated
            ),
        );
    }
    report.extend_from_cadmpeg_export(&plan.report().losses);
    let reduced = plan
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.to_string() == "step/topology.region-solid-reduced-to-sheet")
        .count();
    if reduced > 0 {
        let what = if reduced == 1 {
            "solid region converted to an open sheet"
        } else {
            "solid regions converted to open sheets"
        };
        report.push_coded_at(
            Stage::Write,
            Severity::Degraded,
            "geometry",
            "geometry/solid-written-open",
            format!(
                "{reduced} {what} in part \"{}\": solid shells are incomplete or open in the STEP text. If the part opens incomplete in SolidCraft, export STEP from the source application and convert that instead",
                model.name
            ),
        );
    }
    crate::missing::written(model, reduced, report);
    if plan
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.to_string() == PROCEDURAL_NOT_WRITTEN)
    {
        if let Some(detail) = unwritten_surfaces(model) {
            report.push(Severity::Degraded, "geometry", detail);
        }
    }

    // A design of several bodies can be stored as one import per body, so only a single
    // import is bounded while it is written.
    let splittable = split && model.ir.geometry.bodies.len() > 1;
    let mut output = StepBuffer::new(if splittable { usize::MAX } else { limit });
    plan.write_to(&mut output)
        .map_err(|err| Error::Restate(format!("cannot write STEP: {err}")))?;
    if output.exceeded() {
        return Err(step_too_large(model, output.len, limit));
    }
    let text = String::from_utf8(output.bytes)
        .map_err(|_| Error::Restate("cadmpeg wrote STEP that is not UTF-8".to_owned()))?;
    let (shells, edges) = open_closed_shells(&text);
    if shells > 0 {
        report.push_at(
            Stage::Write,
            Severity::Degraded,
            "geometry",
            format!(
                "{shells} closed shell(s) in the STEP restatement leave {edges} edge(s) bounding one face or more than two, so they import open or as separate bodies; check the source geometry and convert again"
            ),
        );
    }
    let text = component_product_name(text, &model.name);
    if text.len() > limit {
        if !splittable {
            return Err(step_too_large(model, text.len(), limit));
        }
        // Refuse a body that is too large on its own before any further work is done.
        imports(model, &text, limit)?;
    }
    if let Some(surfaces) = model.source_open_surfaces() {
        report.record_open_surfaces(surfaces);
    }
    Ok(text)
}

fn component_product_name(text: String, design: &str) -> String {
    // A restatement is one component, even when its source carries product metadata.
    // Keep the import name used before the STEP writer began retaining product ids.
    let text = if text
        .lines()
        .filter(|line| line.contains("= PRODUCT(") || line.contains("=PRODUCT("))
        .count()
        == 1
    {
        if let Some(id) = import_name(&text) {
            let prefix = format!("PRODUCT('{}',", id.replace('\'', "''"));
            // SolidCraft reads the display name too. Retained product metadata must
            // not split the import's body name from its appearance correspondence.
            let label = text
                .split_once(&prefix)
                .and_then(|(_, rest)| import_name(&format!("#1=PRODUCT({rest}")));
            let paired = label.as_deref() == Some(id.as_str());
            let old = label.filter(|_| paired).map_or(prefix.clone(), |label| {
                format!("{prefix}'{}'", label.replace('\'', "''"))
            });
            let name: String = design
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'))
                .collect();
            if name.trim().is_empty() {
                text
            } else {
                let replacement = if paired {
                    format!("PRODUCT('{name}','{name}'")
                } else {
                    format!("PRODUCT('{name}',")
                };
                text.replacen(&old, &replacement, 1)
            }
        } else {
            text
        }
    } else {
        text
    };
    name_unnamed_product(text, design)
}

/// The closed shells of written STEP text in which some edge is not used by exactly two
/// oriented edges of the shell's faces, and how many edges that is in all.
fn open_closed_shells(text: &str) -> (usize, usize) {
    use std::collections::HashMap;
    fn refs(args: &str) -> impl Iterator<Item = u64> + '_ {
        args.split('#').skip(1).filter_map(|part| {
            let end = part
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(part.len());
            part.get(..end)?.parse().ok()
        })
    }
    let mut rows: HashMap<u64, (&str, &str)> = HashMap::new();
    for line in text.lines() {
        let Some((id, rest)) = line.split_once('=') else {
            continue;
        };
        let (Some(id), Some((kind, args))) = (
            id.trim().strip_prefix('#').and_then(|id| id.parse().ok()),
            rest.trim_start().split_once('('),
        ) else {
            continue;
        };
        rows.insert(id, (kind.trim(), args));
    }
    let of_kind = |id: u64, kinds: &[&str]| {
        rows.get(&id)
            .filter(|(kind, _)| kinds.contains(kind))
            .map(|(_, args)| *args)
    };
    let (mut shells, mut edges) = (0, 0);
    for (kind, args) in rows.values() {
        if *kind != "CLOSED_SHELL" {
            continue;
        }
        let mut uses: HashMap<u64, usize> = HashMap::new();
        for face in refs(args) {
            let Some(face) = of_kind(face, &["ADVANCED_FACE"]) else {
                continue;
            };
            for bound in
                refs(face).filter_map(|id| of_kind(id, &["FACE_BOUND", "FACE_OUTER_BOUND"]))
            {
                for lp in refs(bound).filter_map(|id| of_kind(id, &["EDGE_LOOP"])) {
                    for oriented in refs(lp).filter_map(|id| of_kind(id, &["ORIENTED_EDGE"])) {
                        for edge in refs(oriented) {
                            *uses.entry(edge).or_default() += 1;
                        }
                    }
                }
            }
        }
        let bad = uses.values().filter(|&&n| n != 2).count();
        if bad > 0 {
            shells += 1;
            edges += bad;
        }
    }
    (shells, edges)
}

/// Split only oversized restatements, at whole-body boundaries. The original text is
/// retained verbatim on the common path, including STEP inputs supplied by the caller.
pub(crate) fn imports(model: &Model, text: &str, limit: usize) -> Result<Vec<String>, Error> {
    if text.len() <= limit {
        return Ok(vec![text.to_owned()]);
    }
    let mut parts = Vec::new();
    for body in &model.ir.geometry.bodies {
        let id = body.id.to_string();
        let part = dutchman_core::with_bodies(model, &[id.as_str()], model.name.clone())
            .map_err(Error::Restate)?;
        match guarded(&part, &mut Report::default(), limit, false) {
            Ok(text) => parts.push(text),
            Err(Error::NoGeometry(_)) => {}
            Err(err) => return Err(err),
        }
    }
    if parts.is_empty() {
        return Err(no_geometry());
    }
    Ok(parts)
}

/// What the procedural surfaces cadmpeg could not restate are, said plainly: a coil's helix
/// surface is left out of the STEP, so the solid it bounds opens with no volume.
fn unwritten_surfaces(model: &Model) -> Option<String> {
    let surfaces = serde_json::to_value(&model.ir.geometry.procedural_surfaces).ok()?;
    let surfaces = surfaces.as_array()?;
    let helices = surfaces
        .iter()
        .filter(|surface| {
            surface
                .get("definition")
                .and_then(|definition| definition.get("kind"))
                .and_then(serde_json::Value::as_str)
                == Some("helix")
        })
        .count();
    match helices {
        0 => None,
        1 => Some(
            "a helix surface (the swept face of a coil or thread) has no form cadmpeg writes \
             to STEP and is left out: the solid it bounds opens without it, with no volume"
                .to_owned(),
        ),
        n => Some(format!(
            "{n} helix surfaces (the swept faces of coils or threads) have no form cadmpeg \
             writes to STEP and are left out: the solids they bound open without them, with \
             no volume"
        )),
    }
}

/// Names the product cadmpeg left unnamed after the design, as SolidCraft does for files it
/// restates through cadmpeg. The name is reduced to plain STEP string characters.
fn name_unnamed_product(step: String, design: &str) -> String {
    let name: String = design
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'))
        .collect();
    if name.trim().is_empty() || !step.contains(PLACEHOLDER) {
        step
    } else {
        step.replace(PLACEHOLDER, &format!("'{name}'"))
    }
}

/// The product name of our single-part STEP restatement, used by SolidCraft
/// when an Import has no explicit body names. STEP escapes a quote by doubling it.
pub(crate) fn import_name(step: &str) -> Option<String> {
    let product = step.lines().find_map(|line| {
        let (_, definition) = line.split_once('=')?;
        definition.trim_start().strip_prefix("PRODUCT(")
    })?;
    let mut chars = product.trim_start().strip_prefix('\'')?.chars().peekable();
    let mut name = String::new();
    while let Some(c) = chars.next() {
        if c == '\'' {
            if chars.peek() == Some(&'\'') {
                chars.next();
            } else {
                return Some(name);
            }
        }
        name.push(c);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn component_restatements_keep_the_existing_import_name() {
        let step = "#1 = PRODUCT('synthetic:part#1','Part label','',());";
        let named = component_product_name(step.into(), "Stored solid");
        assert_eq!(import_name(&named).as_deref(), Some("Stored solid"));
        assert!(named.contains("'Part label'"));
        let multi = format!("{step}\n#2 = PRODUCT('second','Second','',());");
        assert_eq!(component_product_name(multi.clone(), "Block"), multi);
    }

    #[test]
    fn retained_product_names_follow_the_component_import_name() {
        let step = "#1 = PRODUCT('source','source','',());";
        let named = component_product_name(step.into(), "Block");
        assert!(named.contains("PRODUCT('Block','Block'"));
        assert_eq!(import_name(&named).as_deref(), Some("Block"));
    }

    #[test]
    fn bounded_imports_preserve_small_text_and_refuse_a_large_body() {
        let model = crate::testing::cube();
        let text = restate(&model, &mut Report::default()).unwrap();
        assert_eq!(
            imports(&model, &text, text.len()).unwrap(),
            vec![text.clone()]
        );
        let err = imports(&model, &text, 1).unwrap_err().to_string();
        assert!(err.contains("body "));
        assert!(err.contains("bytes of STEP"));
        assert!(err.contains("simplify"));
    }

    #[test]
    fn oversized_restatement_splits_at_body_boundaries() {
        let model = two_cubes();
        let text = restate(&model, &mut Report::default()).unwrap();
        let chunks = imports(&model, &text, text.len() - 1).unwrap();
        assert_eq!(chunks.len(), 2);
        assert!(chunks.iter().all(|chunk| chunk.len() < text.len()));
        assert!(chunks.iter().all(|chunk| import_name(chunk).is_some()));
    }

    #[test]
    fn oversized_design_of_several_bodies_is_restated_for_splitting() {
        let model = two_cubes();
        let text = restate(&model, &mut Report::default()).unwrap();
        let limit = text.len() - 1;
        assert_eq!(
            restate_with_limit(&model, &mut Report::default(), limit, true).unwrap(),
            text
        );
        // A caller that stores one import still refuses the whole design.
        let err = restate_with_limit(&model, &mut Report::default(), limit, false).unwrap_err();
        assert!(err.to_string().contains("dutchman convert FILE --part N"));
        // One body over the limit on its own cannot be split further.
        let err = restate_with_limit(&model, &mut Report::default(), 32, true).unwrap_err();
        assert!(matches!(err, Error::Encode(_)));
        assert!(err
            .to_string()
            .contains("simplify it in the source application"));
    }

    fn two_cubes() -> Model {
        fn renumber(value: &mut serde_json::Value) {
            match value {
                serde_json::Value::String(text) => {
                    if let Some((prefix, number)) = text.rsplit_once('#') {
                        if let Ok(number) = number.parse::<u64>() {
                            *text = format!("{prefix}#{}", number + 100000);
                        }
                    }
                }
                serde_json::Value::Array(values) => values.iter_mut().for_each(renumber),
                serde_json::Value::Object(values) => values.values_mut().for_each(renumber),
                _ => {}
            }
        }
        let mut model = crate::testing::cube();
        let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
        let mut second = wire["geometry"].clone();
        renumber(&mut second);
        for (key, values) in second.as_object().unwrap() {
            if let (Some(target), Some(extra)) =
                (wire["geometry"][key].as_array_mut(), values.as_array())
            {
                target.extend(extra.iter().cloned());
                // cadmpeg requires every arena in id order.
                target.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
            }
        }
        model.ir = dutchman_core::ir_wire::from_str(&wire.to_string()).unwrap();
        model
    }

    #[test]
    fn bounded_step_buffer_counts_but_drops_an_oversized_payload() {
        let mut output = StepBuffer::new(4);
        output.write_all(b"STEP").unwrap();
        assert_eq!(output.bytes, b"STEP");
        assert!(!output.exceeded());
        output.write_all(b"!").unwrap();
        output.write_all(b"more").unwrap();
        assert!(output.exceeded());
        assert_eq!(output.len, 9);
        assert!(output.bytes.is_empty());
    }

    #[test]
    fn restatement_limit_preserves_bytes_and_refuses_one_large_body() {
        let mut model = crate::testing::cube();
        model.name = "Synthetic design with a longer product name".into();
        let mut bytes = Vec::new();
        plan(&model).unwrap().write_to(&mut bytes).unwrap();
        let raw_len = bytes.len();
        let expected = component_product_name(String::from_utf8(bytes).unwrap(), &model.name);
        assert!(expected.len() > raw_len);
        for split in [false, true] {
            // Naming the product must not push an otherwise accepted stream over the limit.
            assert!(matches!(
                restate_with_limit(&model, &mut Report::default(), raw_len, split),
                Err(Error::Encode(_))
            ));
            let actual =
                restate_with_limit(&model, &mut Report::default(), expected.len(), split).unwrap();
            assert_eq!(actual, expected);
            let err = restate_with_limit(&model, &mut Report::default(), 32, split).unwrap_err();
            assert!(matches!(err, Error::Encode(_)));
            let message = err.to_string();
            assert!(message.contains(&format!("needs {raw_len} bytes of STEP")));
            assert!(message.contains("simplify it in the source application"));
        }
    }

    #[test]
    fn solidworks_multiple_shell_regions_are_refused_before_export() {
        let mut model = crate::testing::cube();
        model.source_file = Some("synthetic.SLDPRT".into());
        let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
        let shell = wire["geometry"]["regions"][0]["shells"][0].clone();
        let mut extra = wire["geometry"]["shells"][0].clone();
        extra["id"] = serde_json::json!("f3d:brep:shell#999999");
        extra["members"] = serde_json::json!([]);
        wire["geometry"]["shells"]
            .as_array_mut()
            .unwrap()
            .push(extra);
        wire["geometry"]["regions"][0]["shells"] =
            serde_json::json!([shell, "f3d:brep:shell#999999"]);
        model.ir = dutchman_core::ir_wire::from_str(&wire.to_string()).unwrap();
        let err = restate(&model, &mut Report::default()).unwrap_err();
        assert!(err.to_string().contains("solid/void relationship"));
        assert!(restatable(&model).is_err());
        model.ir.geometry.bodies[0].kind = cadmpeg_ir::topology::BodyKind::Sheet;
        assert!(geometry_restatable(&model).is_ok());
    }

    fn with_bad_void(mut model: Model) -> Model {
        model.source_file = Some("synthetic.sldprt".into());
        let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
        let mut shell = wire["geometry"]["shells"][0].clone();
        shell["id"] = serde_json::json!("f3d:brep:shell#999999");
        shell["members"] = serde_json::json!([]);
        wire["geometry"]["shells"]
            .as_array_mut()
            .unwrap()
            .push(shell);
        wire["geometry"]["regions"][0]["shells"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!("f3d:brep:shell#999999"));
        model.ir = dutchman_core::ir_wire::from_str(&wire.to_string()).unwrap();
        model
    }

    // The body whose region holds the cavity shell `with_bad_void` adds.
    fn cavity_body(model: &Model) -> String {
        model
            .ir
            .geometry
            .regions
            .iter()
            .find(|region| {
                region
                    .stated_shells()
                    .any(|shell| shell.as_str() == "f3d:brep:shell#999999")
            })
            .unwrap()
            .body
            .to_string()
    }

    #[test]
    fn void_recovery_keeps_one_solid_and_reports_dropped_body() {
        let model = with_bad_void(two_cubes());
        let mut report = Report::default();
        let reduced = recover_voids(&model, &mut report).unwrap();
        assert_eq!(reduced.ir.geometry.bodies.len(), 1);
        assert!(geometry_plan(&reduced).is_ok());
        assert_eq!(
            report
                .losses()
                .iter()
                .filter(|loss| loss.code.as_deref() == Some("body.voids-not-closed")
                    && loss.severity == Severity::Dropped)
                .count(),
            1
        );
    }

    #[test]
    fn all_void_bodies_keep_the_original_refusal() {
        let model = with_bad_void(crate::testing::cube());
        assert!(recover_voids(&model, &mut Report::default()).is_none());
        assert!(geometry_plan(&model).err().unwrap().to_string().contains("SolidWorks solid regions with voids that STEP cannot write as closed shells are not supported yet"));
    }

    #[test]
    fn void_recovery_preserves_other_parts_and_every_placement() {
        let bad = with_bad_void(two_cubes());
        let good = crate::testing::cube();
        let expected = restate(&good, &mut Report::default()).unwrap();
        let placements: Vec<_> = [0, 1, 0]
            .into_iter()
            .enumerate()
            .map(|(index, part)| dutchman_core::Placement {
                unproven: false,
                name: Some(format!("Occurrence {index}")),
                part,
                transform: [
                    [1.0, 0.0, 0.0, index as f64 * 10.0],
                    [0.0, 1.0, 0.0, 7.0],
                    [0.0, 0.0, 1.0, 3.0],
                ],
                hidden: false,
            })
            .collect();
        let mut root = crate::testing::cube();
        root.assembly = Some(dutchman_core::Assembly {
            own_part: None,
            parts: vec![bad, good],
            definitions: vec![],
            identities: vec![],
            placements: placements.clone(),
            joints: vec![],
            left_out: vec![],
            held: vec![],
            joint_notes: vec![],
            stored_placements: placements
                .iter()
                .map(|placement| placement.transform)
                .collect(),
        });
        let reduced = recover_voids(&root, &mut Report::default()).unwrap();
        let assembly = reduced.assembly.unwrap();
        assert_eq!(assembly.placements, placements);
        assert_eq!(assembly.parts[0].ir.geometry.bodies.len(), 1);
        assert_eq!(
            expected,
            restate(&assembly.parts[1], &mut Report::default()).unwrap()
        );
    }

    #[test]
    fn unknown_void_loss_subject_omits_all_cavity_bodies() {
        let model = with_bad_void(two_cubes());
        let probe = geometry_plan_checked(&model, false).unwrap();
        let mut losses = serde_json::to_value(&probe.report().losses).unwrap();
        for loss in losses.as_array_mut().unwrap() {
            loss.as_object_mut().unwrap().remove("subject");
            loss.as_object_mut().unwrap().remove("entity");
        }
        let losses: Vec<cadmpeg_ir::report::loss::LossNote> =
            serde_json::from_value(losses).unwrap();
        let cavity = cavity_body(&model);
        assert_eq!(
            void_bodies(&model.ir, &losses),
            [cavity].into_iter().collect()
        );
    }

    #[test]
    fn independent_good_body_history_survives_an_omitted_feature() {
        let mut model = with_bad_void(two_cubes());
        let bad = cavity_body(&model);
        let good = model
            .ir
            .geometry
            .bodies
            .iter()
            .find(|body| body.id.to_string() != bad)
            .unwrap()
            .id
            .to_string();
        // Each feature is an imported solid that states the final body it holds.
        let imported = |body: &str| {
            serde_json::json!({"kind":"stored","value":{
                "bodies":[body], "tessellations":[], "origin":{"kind":"imported"},
                "native_options":{}, "source_settings":{}}})
        };
        model = crate::testing::designed(
            model,
            vec![
                crate::testing::design_feature(1, "Bad solid", imported(&bad)),
                crate::testing::design_feature(2, "Good solid", imported(&good)),
            ],
            Vec::new(),
            Vec::new(),
        );
        let mut report = Report::default();
        let reduced = recover_voids(&model, &mut report).unwrap();
        assert_eq!(reduced.ir.design.features.len(), 2);
        let outcome = crate::SolidCraftWriter::new().plan(&reduced, &mut report);
        assert!(
            outcome
                .features
                .iter()
                .any(|feature| feature.name.as_deref() == Some("Bad solid")
                    && feature.reason.as_deref() == Some("it makes a solid that is left out")),
            "{:?} {:?}",
            outcome
                .features
                .iter()
                .map(|f| (&f.name, &f.status, &f.reason))
                .collect::<Vec<_>>(),
            report.losses()
        );
        assert!(outcome
            .features
            .iter()
            .any(|feature| feature.name.as_deref() == Some("Good solid")
                && feature.status == dutchman_core::FeatureStatus::Mapped));
    }

    /// `model` with one point of its body `at` moved to 1e12, and its bodies named.
    fn with_far_point(mut model: Model, at: usize) -> Model {
        for (index, body) in model.ir.geometry.bodies.iter_mut().enumerate() {
            let name = if index == at {
                "Far plate"
            } else {
                "Near plate"
            };
            body.name = Some(name.to_owned());
        }
        let body = model.ir.geometry.bodies[at].id.to_string();
        let owners = dutchman_core::body_owners(&model.ir).unwrap();
        let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
        let point = wire["geometry"]["points"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|point| {
                owners
                    .get(point["id"].as_str().unwrap())
                    .is_some_and(|bodies| bodies.contains(&body))
            })
            .unwrap();
        point["position"]["x"] = serde_json::json!(1e12);
        model.ir = dutchman_core::ir_wire::from_str(&wire.to_string()).unwrap();
        model
    }

    fn write(model: &Model) -> (Result<Vec<u8>, Error>, Report) {
        use dutchman_core::Writer;
        let mut report = Report::default();
        let mut bytes = Vec::new();
        let result = crate::SolidCraftWriter::new()
            .verification(crate::Verification::Off)
            .write(model, &mut bytes, &mut report);
        (result.map(|()| bytes), report)
    }

    /// The document of a written design and its STEP payloads, after checking that every
    /// payload, component, and occurrence the document refers to is in the file.
    fn contents(bytes: &[u8]) -> (serde_json::Value, Vec<String>) {
        use std::io::Read;
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let doc: serde_json::Value =
            serde_json::from_reader(zip.by_name("document.json").unwrap()).unwrap();
        let rows = |key: &str| doc[key].as_array().cloned().unwrap_or_default();
        let components: Vec<_> = rows("components")
            .iter()
            .map(|row| row["id"].clone())
            .collect();
        for row in rows("occurrences") {
            assert!(components.contains(&row["component"]), "{row}");
        }
        let mut payloads = Vec::new();
        for feature in rows("features") {
            if let Some(component) = feature["component"].as_u64().filter(|id| *id != 0) {
                assert!(components.contains(&component.into()), "{feature}");
            }
            if let Some(blob) = feature["step_blob"].as_str() {
                let mut text = String::new();
                zip.by_name(blob)
                    .unwrap()
                    .read_to_string(&mut text)
                    .unwrap();
                payloads.push(text);
            }
        }
        (doc, payloads)
    }

    fn out_of_range(report: &Report) -> Vec<&str> {
        report
            .losses()
            .iter()
            .filter(|loss| loss.code.as_deref() == Some(NUMBER_OUT_OF_RANGE))
            .map(|loss| {
                assert_eq!(loss.severity, Severity::Dropped);
                assert_eq!(loss.stage, Stage::Project);
                loss.subject.as_str()
            })
            .collect()
    }

    fn assert_partial(report: &Report) {
        assert!(matches!(
            report.outcome().map(|outcome| &outcome.check),
            Some(dutchman_core::Check::Partial(why)) if why.contains("1 solid is left out")
        ));
    }

    fn solids(payloads: &[String]) -> usize {
        payloads
            .iter()
            .map(|text| text.matches("MANIFOLD_SOLID_BREP(").count())
            .sum()
    }

    #[test]
    fn a_body_with_a_number_out_of_range_costs_only_itself() {
        for at in [0, 1] {
            let (bytes, report) = write(&with_far_point(two_cubes(), at));
            let (doc, payloads) = contents(&bytes.unwrap());
            assert_eq!(solids(&payloads), 1);
            assert!(!doc.to_string().contains("Far plate"));
            let named = out_of_range(&report);
            assert_eq!(named.len(), 1);
            assert!(named[0].starts_with("body Far plate"), "{named:?}");
            assert_partial(&report);
        }
    }

    #[test]
    fn a_design_with_only_an_out_of_range_body_keeps_its_refusal() {
        let (result, report) = write(&with_far_point(crate::testing::cube(), 0));
        assert_eq!(
            result.unwrap_err().to_string(),
            Error::Encode("cannot save the design: numeric-range guard in STEP geometry; reduce the geometry to supported finite lengths".to_owned())
                .to_string()
        );
        assert!(out_of_range(&report).is_empty());
    }

    #[test]
    fn two_bodies_in_range_are_both_written() {
        let model = two_cubes();
        assert!(recover_numbers(&model, &mut Report::default()).is_none());
        let expected = restate(&model, &mut Report::default()).unwrap();
        let (bytes, report) = write(&model);
        let (_, payloads) = contents(&bytes.unwrap());
        assert_eq!(solids(&payloads), solids(&[expected]));
        assert_eq!(solids(&payloads), 2);
        assert!(out_of_range(&report).is_empty());
        assert_eq!(report.missing_geometry_message(), None);
    }

    #[test]
    fn a_step_input_is_restated_without_its_out_of_range_body() {
        let mut model = with_far_point(two_cubes(), 1);
        model.source_step = Some(restate(&model, &mut Report::default()).unwrap());
        let (bytes, report) = write(&model);
        let (_, payloads) = contents(&bytes.unwrap());
        assert_eq!(solids(&payloads), 1);
        assert_eq!(out_of_range(&report).len(), 1);
        assert_partial(&report);
    }

    #[test]
    fn steps_that_use_an_out_of_range_body_leave_no_reference_to_it() {
        let imported = |bodies: &[&str]| {
            serde_json::json!({"kind":"stored","value":{
                "bodies":bodies, "tessellations":[], "origin":{"kind":"imported"},
                "native_options":{}, "source_settings":{}}})
        };
        let model = with_far_point(two_cubes(), 1);
        let near = model.ir.geometry.bodies[0].id.to_string();
        let far = model.ir.geometry.bodies[1].id.to_string();
        // One step per body: the good body's step stays. One step for both: no step can.
        for (steps, kept) in [
            (vec![vec![far.as_str()], vec![near.as_str()]], true),
            (vec![vec![near.as_str(), far.as_str()]], false),
        ] {
            let features = steps
                .iter()
                .zip(1..)
                .map(|(bodies, key)| {
                    crate::testing::design_feature(key, &format!("Step {key}"), imported(bodies))
                })
                .collect();
            let model = crate::testing::designed(model.clone(), features, Vec::new(), Vec::new());
            let (bytes, report) = write(&model);
            let (doc, payloads) = contents(&bytes.unwrap());
            assert!(solids(&payloads) >= 1);
            assert!(payloads
                .iter()
                .all(|text| text.matches("MANIFOLD_SOLID_BREP(").count() == 1));
            assert!(!doc.to_string().contains(&far));
            assert!(!doc.to_string().contains("Far plate"));
            assert_eq!(out_of_range(&report).len(), 1);
            assert_partial(&report);
            let losses = report.losses();
            assert_eq!(
                losses
                    .iter()
                    .any(|loss| loss.code.as_deref() == Some("history/omitted-solid")),
                kept
            );
            assert_eq!(
                losses
                    .iter()
                    .any(|loss| loss.detail.starts_with("written without history")),
                !kept
            );
        }
    }

    #[test]
    fn an_assembly_keeps_its_other_parts_and_every_placement() {
        let far = Model {
            name: "Far part".into(),
            ..with_far_point(crate::testing::cube(), 0)
        };
        let placements: Vec<_> = [0, 1, 0]
            .into_iter()
            .enumerate()
            .map(|(index, part)| dutchman_core::Placement {
                unproven: false,
                name: Some(format!("Occurrence {index}")),
                part,
                transform: [
                    [1.0, 0.0, 0.0, index as f64 * 10.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                ],
                hidden: false,
            })
            .collect();
        let assembly = |parts: Vec<Model>| {
            let mut root = crate::testing::cube();
            root.ir = cadmpeg_ir::CadIr::empty();
            root.assembly = Some(dutchman_core::Assembly {
                own_part: None,
                parts,
                definitions: vec![],
                identities: vec![],
                placements: placements.clone(),
                joints: vec![],
                left_out: vec![],
                held: vec![],
                joint_notes: vec![],
                stored_placements: vec![],
            });
            root
        };
        let (bytes, report) = write(&assembly(vec![crate::testing::cube(), far.clone()]));
        let (doc, payloads) = contents(&bytes.unwrap());
        assert_eq!(solids(&payloads), 1);
        assert_eq!(doc["occurrences"].as_array().unwrap().len(), 3);
        let named = out_of_range(&report);
        assert_eq!(named.len(), 1);
        assert!(named[0].starts_with("body Far plate in part "), "{named:?}");
        assert_partial(&report);
        // With nothing left to write, the refusal stands.
        let (result, _) = write(&assembly(vec![far.clone(), far]));
        assert!(crate::container::is_step_number_refusal(
            &result.unwrap_err()
        ));
    }

    #[test]
    fn passing_design_retains_identical_step_bytes() {
        let model = two_cubes();
        let before = restate(&model, &mut Report::default()).unwrap();
        assert!(recover_voids(&model, &mut Report::default()).is_none());
        assert_eq!(before, restate(&model, &mut Report::default()).unwrap());
    }

    #[test]
    fn only_losses_that_break_a_void_refuse_a_multi_shell_region() {
        assert!(loses_void_relationship(
            "step/topology.region-omitted-void-shell"
        ));
        assert!(loses_void_relationship(
            "step/topology.region-solid-reduced-to-sheet"
        ));
        assert!(!loses_void_relationship(
            "step/topology.face-no-writable-bounds"
        ));
    }

    #[test]
    fn default_import_names_read_the_written_product_and_escaped_quotes() {
        assert_eq!(
            import_name("#1 = PRODUCT('Bracket','id','',());"),
            Some("Bracket".into())
        );
        assert_eq!(
            import_name("#1=PRODUCT('Ray''s bracket','id','',());"),
            Some("Ray's bracket".into())
        );
        assert_eq!(import_name("#1=PRODUCT('unfinished"), None);
        assert_eq!(import_name("#1=MANIFOLD_SOLID_BREP('',#2);"), None);
    }

    /// A tetrahedron's STEP faces: `drop` leaves the named face out of the closed shell.
    fn tetrahedron(drop: Option<usize>) -> String {
        let faces = [(10, 20), (11, 21), (12, 22), (13, 23)];
        let mut text = String::new();
        // Edges 1..=6; each face is a loop of three oriented edges.
        let loops = [[1, 2, 3], [1, 4, 5], [2, 5, 6], [3, 4, 6]];
        for (i, (face, lp)) in faces.iter().enumerate() {
            text += &format!("#{} = ADVANCED_FACE('',(#{}),#90,.T.);\n", face, lp + 100);
            text += &format!("#{} = FACE_OUTER_BOUND('',#{},.T.);\n", lp + 100, lp);
            let edges: Vec<String> = loops[i]
                .iter()
                .enumerate()
                .map(|(k, e)| {
                    text += &format!(
                        "#{} = ORIENTED_EDGE('',*,*,#{},.T.);\n",
                        lp * 10 + k as i32,
                        e
                    );
                    format!("#{}", lp * 10 + k as i32)
                })
                .collect();
            text += &format!("#{} = EDGE_LOOP('',({}));\n", lp, edges.join(","));
        }
        let listed: Vec<String> = faces
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != drop)
            .map(|(_, (face, _))| format!("#{face}"))
            .collect();
        text + &format!("#99 = CLOSED_SHELL('',({}));\n", listed.join(","))
    }

    #[test]
    fn a_closed_shell_missing_a_face_is_counted_by_its_unpaired_edges() {
        assert_eq!(open_closed_shells(&tetrahedron(None)), (0, 0));
        assert_eq!(open_closed_shells(&tetrahedron(Some(3))), (1, 3));
    }

    #[test]
    fn an_incomplete_shell_report_does_not_change_the_written_geometry() {
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        // Leave the shell's face list alone: one referenced face is absent.
        // cadmpeg writes the surviving faces as an open sheet and reports the
        // reduction; diagnostics must preserve that output exactly.
        ir.geometry.faces.pop();
        let model = Model {
            ir,
            fidelity: None,
            name: "Synthetic incomplete cube".into(),
            source_file: None,
            source_step: None,
            configuration_geometry: Default::default(),
            merge_bodies: false,
            openscad: None,
            assembly: None,
        };
        let mut original = Vec::new();
        plan(&model).unwrap().write_to(&mut original).unwrap();
        let original = component_product_name(String::from_utf8(original).unwrap(), &model.name);
        let mut report = Report::default();
        let written = restate(&model, &mut report).unwrap();
        assert_eq!(written, original);
        assert!(written.contains("SHELL_BASED_SURFACE_MODEL"));
        assert_eq!(open_closed_shells(&written), (0, 0));
        assert!(report.losses().iter().any(|loss| {
            loss.stage == Stage::Write
                && loss.severity == Severity::Degraded
                && loss.subject == "geometry"
                && loss
                    .detail
                    .starts_with("1 solid region converted to an open sheet")
        }));
        assert!(!report.losses().iter().any(|loss| loss
            .detail
            .contains("closed shell(s) in the STEP restatement")));
    }

    #[test]
    fn an_unknown_surface_opens_a_closed_input_and_names_the_part() {
        assert_unwritten_surface_names_part(serde_json::json!({
            "kind": "solved", "value": {"kind": "unknown"}
        }));
    }

    #[test]
    fn an_unresolved_procedural_surface_names_the_part_written_open() {
        assert_unwritten_surface_names_part(serde_json::json!({
            "kind": "procedural",
            "value": {"construction": "synthetic:cover:procedural_surface#missing"}
        }));
    }

    fn assert_unwritten_surface_names_part(surface: serde_json::Value) {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let mut wire = dutchman_core::ir_wire::to_value(&ir).unwrap();
        wire["geometry"]["surfaces"][0]["geometry"] = surface;
        let model = Model {
            ir: dutchman_core::ir_wire::from_value(wire).unwrap(),
            fidelity: None,
            name: "Synthetic cover".into(),
            source_file: None,
            source_step: None,
            configuration_geometry: Default::default(),
            merge_bodies: false,
            openscad: None,
            assembly: None,
        };
        let mut report = Report::default();
        let text = restate(&model, &mut report).unwrap();
        assert!(text.contains("OPEN_SHELL"));
        assert!(!text.contains("MANIFOLD_SOLID_BREP"));
        assert_eq!(text.matches("ADVANCED_FACE(").count(), 5);
        assert!(report.losses().iter().any(|loss| {
            loss.stage == Stage::Write
                && loss.severity == Severity::Degraded
                && loss.code.as_deref() == Some("geometry/solid-written-open")
                && loss.detail.contains("in part \"Synthetic cover\"")
                && loss.detail.contains("converted to an open sheet")
        }));
    }

    #[test]
    fn a_solid_reduced_to_a_sheet_gets_a_counted_degraded_loss() {
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let removed = ir.geometry.edges[0].curve().unwrap().clone();
        ir.geometry.edges[0].carrier = cadmpeg_ir::topology::EdgeCarrier::Free;
        ir.geometry.curves.retain(|curve| curve.id != removed);
        let model = Model {
            ir,
            fidelity: None,
            name: "Synthetic open cube".into(),
            source_file: None,
            source_step: None,
            configuration_geometry: Default::default(),
            merge_bodies: false,
            openscad: None,
            assembly: None,
        };
        let mut report = Report::default();
        let step = restate(&model, &mut report).unwrap();
        assert!(step.contains("SHELL_BASED_SURFACE_MODEL"));
        assert!(report
            .losses()
            .iter()
            .any(|loss| loss.severity == Severity::Degraded
                && loss.stage == Stage::Write
                && loss.subject == "geometry"
                && loss
                    .detail
                    .starts_with("1 solid region converted to an open sheet")));
        let mut sheet = model;
        sheet.ir.geometry.bodies[0].kind = cadmpeg_ir::topology::BodyKind::Sheet;
        let mut report = Report::default();
        restate(&sheet, &mut report).unwrap();
        assert!(!report
            .losses()
            .iter()
            .any(|loss| loss.detail.contains("solid region converted")));
    }

    #[test]
    fn names_the_placeholder_product_after_the_design() {
        let step =
            "FILE_NAME('cadmpeg_model');\n#1=PRODUCT('cadmpeg_model','cadmpeg_model','',(#2));";
        assert_eq!(
            name_unnamed_product(step.to_owned(), "Bracket v2"),
            "FILE_NAME('Bracket v2');\n#1=PRODUCT('Bracket v2','Bracket v2','',(#2));"
        );
    }

    #[test]
    fn keeps_the_placeholder_when_the_name_has_no_plain_characters() {
        let step = "PRODUCT('cadmpeg_model')";
        assert_eq!(name_unnamed_product(step.to_owned(), "'''"), step);
    }

    #[test]
    fn strips_quotes_from_the_design_name() {
        let step = "PRODUCT('cadmpeg_model')";
        assert_eq!(
            name_unnamed_product(step.to_owned(), "it's"),
            "PRODUCT('its')"
        );
    }
}
