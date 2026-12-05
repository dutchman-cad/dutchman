//! The one place Dutchman calls cadmpeg's decoders.

use std::io::Cursor;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, ResourceLimits, View,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, DecodeFailure, DecodeOptions};
use cadmpeg_ir::report::Severity as CadmpegSeverity;
use cadmpeg_ir::validate::validate_neutral_for_decode;
use cadmpeg_registry::{
    forced_input, InputCatalog, ResolveSourceError, ResolvedSource, DETECTION_PREFIX_LEN,
};

use crate::{Error, Format, Model, Report, Severity, Stage, FILE_DID_NOT_CONVERT, MAX_INPUT_BYTES};

/// Uses cadmpeg's bounded detector to distinguish Creo and NX part files.
pub(crate) fn detect_part(path: &Path) -> Option<Format> {
    use std::io::Read;
    catch_unwind(AssertUnwindSafe(|| {
        if !std::fs::metadata(path).ok()?.is_file() {
            return None;
        }
        let file = std::fs::File::open(path).ok()?;
        let mut prefix = Vec::new();
        file.take(DETECTION_PREFIX_LEN as u64)
            .read_to_end(&mut prefix)
            .ok()?;
        let arena = DecodeArena::new();
        let policy = policy();
        let (ctx, root) = DecodeContext::from_root_bytes(&prefix, &arena, &policy).ok()?;
        let catalog = InputCatalog::with_builtins();
        let found = match catalog.resolve_source(&ctx, root, None).ok()? {
            ResolvedSource::Native { codec, .. } => Format::from_codec_id(codec.id().as_str()),
            _ => None,
        };
        ctx.finish_session().ok()?;
        found.filter(|f| matches!(f, Format::CreoPart | Format::NxPart))
    }))
    .ok()
    .flatten()
}

/// cadmpeg's desktop ceilings. With the default strictness, which refuses nothing, a successful
/// decode keeps going past a loss and reports it, rather than refusing the whole file. The input
/// cap is Dutchman's own.
pub(crate) fn policy() -> DecodePolicy {
    DecodePolicy {
        limits: ResourceLimits {
            max_input_bytes: MAX_INPUT_BYTES,
            ..ResourceLimits::desktop()
        },
    }
}

/// Decodes `bytes`, the contents of the `format` file at `path`, into the neutral model.
///
/// cadmpeg is third-party code run on hostile input, so a panic inside it is caught and
/// returned as [`Error::Decode`] instead of taking the process down.
pub(crate) fn decode_with_progress(
    format: Format,
    path: &Path,
    bytes: &[u8],
    report: &mut Report,
    progress: Option<&crate::Progress<'_>>,
) -> Result<Model, Error> {
    let codec_id = format.codec_id().ok_or(Error::NotSupportedYet { format })?;
    let recovered = recover_fusion_archive(format, bytes);
    let bytes = recovered
        .as_ref()
        .map_or(bytes, |found| found.bytes.as_slice());
    let result = catch_unwind(AssertUnwindSafe(|| {
        decode_unguarded(
            format,
            codec_id,
            path,
            bytes,
            DecodeDepth::Design,
            policy(),
            None,
            false,
            report,
            progress,
        )
    }))
    .unwrap_or_else(|_| {
        Err(Error::Decode(format!(
            "the {} decoder failed unexpectedly on this file",
            format.name()
        )))
    });
    let result = finish_recovered(recovered.as_ref(), result, report);
    explain_missing_geometry(format, bytes, result)
}

/// A whole Fusion archive that cadmpeg refuses as malformed because its geometry part is missing
/// says what the export holds and what it lacks, like one with no geometry at all.
fn explain_missing_geometry(
    format: Format,
    bytes: &[u8],
    result: Result<Model, Error>,
) -> Result<Model, Error> {
    match result {
        Err(Error::Decode(_)) if format == Format::FusionArchive => {
            match crate::fusion_archive::missing_geometry(bytes) {
                Some(why) => Err(Error::EmptyExport(format!(
                    "cannot read this design: {}. {why}",
                    no_geometry_message(format)
                ))),
                None => result,
            }
        }
        other => other,
    }
}

/// A Fusion archive whose end is missing, rebuilt from the members that are whole.
fn recover_fusion_archive(
    format: Format,
    bytes: &[u8],
) -> Option<crate::fusion_archive::Recovered> {
    matches!(format, Format::FusionArchive | Format::FusionMultiDocument)
        .then(|| crate::fusion_archive::recover(bytes))
        .flatten()
}

/// Says in the report that a recovered archive is incomplete, and when nothing could be read from
/// what remains, in the error.
fn finish_recovered(
    recovered: Option<&crate::fusion_archive::Recovered>,
    result: Result<Model, Error>,
    report: &mut Report,
) -> Result<Model, Error> {
    let Some(recovered) = recovered else {
        return result;
    };
    let note = crate::fusion_archive::recovered_note(recovered);
    match result {
        Ok(model) => {
            report.push_at(Stage::Decode, Severity::Degraded, "incomplete-export", note);
            Ok(model)
        }
        Err(Error::EmptyExport(message)) => Err(Error::EmptyExport(format!(
            "{message} The file also ends early: its zip end record is missing, so only the {} part(s) before that point could be read.",
            recovered.kept
        ))),
        Err(error @ Error::Decode(_)) => Err(Error::EmptyExport(format!(
            "{error}. {}",
            incomplete_sentence(&note)
        ))),
        Err(other) => Err(other),
    }
}

/// The note, capitalized for the start of a sentence.
fn incomplete_sentence(note: &str) -> String {
    let mut chars = note.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect::<String>() + ".")
        .unwrap_or_default()
}

/// Planning needs design history; this depth includes geometry but skips process data.
pub(crate) fn planned(
    format: Format,
    path: &Path,
    bytes: &[u8],
    max_bytes: u64,
    max_features: usize,
    deadline: Option<crate::time::Instant>,
    report: &mut Report,
) -> PlannedRead {
    let Some(codec_id) = format.codec_id() else {
        return PlannedRead {
            model: Err(PlanningError::Decode(Error::NotSupportedYet { format })),
            features: 0,
        };
    };
    let mut policy = policy();
    policy.limits.max_input_bytes = policy.limits.max_input_bytes.min(max_bytes);
    policy.limits.max_decompressed_bytes_total =
        policy.limits.max_decompressed_bytes_total.min(max_bytes);
    policy.limits.max_decompressed_bytes_per_expand = policy
        .limits
        .max_decompressed_bytes_per_expand
        .min(max_bytes);
    policy.limits.max_retained_bytes = policy.limits.max_retained_bytes.min(max_bytes);
    let limits = PlanningLimits {
        max_features,
        deadline,
        features: std::cell::Cell::new(0),
        stop: std::cell::Cell::new(None),
    };
    let recovered = recover_fusion_archive(format, bytes);
    let bytes = recovered
        .as_ref()
        .map_or(bytes, |found| found.bytes.as_slice());
    let result = catch_unwind(AssertUnwindSafe(|| {
        decode_unguarded(
            format,
            codec_id,
            path,
            bytes,
            DecodeDepth::Design,
            policy,
            Some(&limits),
            false,
            report,
            None,
        )
    }))
    .unwrap_or_else(|_| {
        Err(Error::Decode(
            "the decoder failed unexpectedly during planning".to_owned(),
        ))
    });
    let result = finish_recovered(recovered.as_ref(), result, report);
    let model = match limits.stop.get() {
        Some(PlanningStop::Features) => Err(PlanningError::FeatureBudget),
        Some(PlanningStop::Time) => Err(PlanningError::TimeBudget),
        None => result.map_err(PlanningError::Decode),
    };
    PlannedRead {
        model,
        features: limits.features.get(),
    }
}

pub(crate) struct PlannedRead {
    pub(crate) model: Result<Model, PlanningError>,
    pub(crate) features: usize,
}

pub(crate) enum PlanningError {
    Decode(Error),
    FeatureBudget,
    TimeBudget,
}

#[derive(Clone, Copy)]
enum PlanningStop {
    Features,
    Time,
}

struct PlanningLimits {
    max_features: usize,
    deadline: Option<crate::time::Instant>,
    features: std::cell::Cell<usize>,
    stop: std::cell::Cell<Option<PlanningStop>>,
}

impl PlanningLimits {
    fn check_time(&self) -> Result<(), Error> {
        if self
            .deadline
            .is_some_and(|deadline| crate::time::Instant::now() >= deadline)
        {
            self.stop.set(Some(PlanningStop::Time));
            return Err(Error::Decode("planning time budget reached".to_owned()));
        }
        Ok(())
    }

    fn check_features(&self, features: usize) -> Result<(), Error> {
        self.features.set(features);
        self.check_time()?;
        if features > self.max_features {
            self.stop.set(Some(PlanningStop::Features));
            return Err(Error::Decode("planning feature budget reached".to_owned()));
        }
        Ok(())
    }
}

#[cfg(feature = "onshape")]
pub(crate) fn onshape_failure(error: CodecError) -> Error {
    let message = match &error {
        CodecError::ResourceLimit(resource) => format!("{error} during {}", resource.operation),
        _ => error.to_string(),
    };
    Error::Decode(message)
}

/// Decode a bundle's STEP member in its parent's resource session and panic guard.
#[cfg(feature = "onshape")]
pub(crate) fn onshape_step(
    ctx: &DecodeContext<'_>,
    path: &Path,
    bytes: &[u8],
    report: &mut Report,
    progress: Option<&crate::Progress<'_>>,
) -> Result<Model, Error> {
    if let Some(progress) = progress {
        progress.stage(Stage::Decode);
    }
    let catalog = InputCatalog::with_builtins();
    let forced = forced_input("step").map_err(|error| Error::Decode(error.to_string()))?;
    let root = View::over_retained(bytes);
    let ResolvedSource::Native { codec, .. } = catalog
        .resolve_source(ctx, root, forced)
        .map_err(|error| Error::Decode(error.to_string()))?
    else {
        return Err(Error::Decode(
            "Onshape STEP decoder is not available".into(),
        ));
    };
    let _depth = ctx
        .enter_nested("Onshape STEP member")
        .map_err(|error| Error::Decode(error.to_string()))?;
    let decoded = codec
        .decode_with_context(
            ctx,
            root,
            &cadmpeg_ir::report::strictness::Strictness::default(),
        )
        .map_err(|error| decode_failure(Format::Step, error))?;
    let (ir, decoded_report, fidelity) = decoded.into_parts();
    if !decoded_report.geometry_transferred() {
        return Err(Error::Decode(
            "no geometry could be read from the Onshape STEP member".into(),
        ));
    }
    report.extend_from_cadmpeg(&decoded_report.losses);
    Ok(Model {
        ir,
        fidelity: Some(fidelity),
        name: design_name(path),
        source_file: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
        assembly: None,
        source_step: None,
        configuration_geometry: Default::default(),
        merge_bodies: false,
        openscad: None,
    })
}

/// Whether `format` is one of the Solid Edge document kinds read through cadmpeg.
fn solid_edge(format: Format) -> bool {
    matches!(
        format,
        Format::SolidEdgePart | Format::SolidEdgeSheetMetal | Format::SolidEdgeAssembly
    )
}

/// Says in the report that a Solid Edge document's bodies arrive as geometry only, when cadmpeg
/// reads no feature history from it.
fn solid_edge_history_note(format: Format, ir: &cadmpeg_ir::CadIr, report: &mut Report) {
    if !solid_edge(format) || !ir.model.features.is_empty() || !ir.design.features.is_empty() {
        return;
    }
    let detail = if format == Format::SolidEdgeAssembly {
        "the bodies the assembly file holds are written as geometry; Solid Edge feature history and component placements are not read yet, so neither is written"
    } else {
        "the bodies are written as geometry; Solid Edge feature history is not read yet, so no history, sketches or parameters are written"
    };
    report.push_at(Stage::Decode, Severity::Degraded, "feature history", detail);
}

/// Name the history Dutchman does not write when converting an Alibre body.
fn alibre_history_note(format: Format, report: &mut Report) {
    if format == Format::AlibrePart {
        report.push_coded(
            Severity::Degraded,
            "feature history",
            "alibre/history.not-supported",
            "the part's ACIS body is written as geometry; writing the Alibre feature model as editable history, sketches and parameters is not supported yet. Edit the geometry in SolidCraft or keep the original Alibre file for history edits",
        );
    }
}

/// What to say when cadmpeg read a file but found no body in it. Creo parts keep much of their
/// geometry in features cadmpeg does not resolve yet, so they point to a STEP export.
pub(crate) fn no_geometry_message(format: Format) -> String {
    let mut message = format!("no geometry could be read from this {} file", format.name());
    if format == Format::AlibrePart {
        message.push_str(
            "; no usable ACIS body was found. Export a STEP file from Alibre Design and convert that instead",
        );
    }
    if format == Format::CreoPart {
        message.push_str(
            "; Dutchman reads only the Creo features it can resolve to a solid. Export a STEP file from Creo and convert that instead",
        );
    }
    if format == Format::SolidEdgeAssembly {
        message.push_str(
            "; an assembly holds its parts in their own files and Dutchman does not read Solid Edge component placements yet. Convert the part files (.par, .psm) instead",
        );
    } else if solid_edge(format) {
        message.push_str(
            "; Dutchman reads the bodies a Solid Edge file stores, not its feature history, which is not supported yet",
        );
    }
    message
}

/// Full drawing decode uses the same detector, limits, validation and panic guard. A
/// geometry-only retry would discard the drawing graph, so its errors are returned directly.
pub(crate) fn drawings(
    format: Format,
    path: &Path,
    bytes: &[u8],
    report: &mut Report,
) -> Result<Model, Error> {
    let codec_id = format.codec_id().ok_or(Error::NotSupportedYet { format })?;
    catch_unwind(AssertUnwindSafe(|| {
        decode_unguarded(
            format,
            codec_id,
            path,
            bytes,
            DecodeDepth::Design,
            policy(),
            None,
            true,
            report,
            None,
        )
    }))
    .unwrap_or_else(|_| {
        Err(Error::Decode(
            "the drawing decoder failed unexpectedly on this file".into(),
        ))
    })
}

/// Recheck the existing neutral model after discarding only data the retry can remove.
fn with_fallback(
    ir: &mut cadmpeg_ir::CadIr,
    report: &mut Report,
    policy: &DecodePolicy,
    input_bytes: u64,
) -> Result<(), Error> {
    let why = match validate_decoded(ir, DecodeDepth::Design, policy, input_bytes, report) {
        Ok(()) => return Ok(()),
        Err(Error::Checks { message, facts }) if facts.retry => message,
        Err(Error::Checks { message, facts }) => return Err(Error::Checks {
            message: format!("{message}; a geometry-only retry was not needed: the failing checks do not involve history, sketches or parameters"),
            facts,
        }),
        Err(error) => return Err(error),
    };
    match validate_decoded(ir, DecodeDepth::Geometry, policy, input_bytes, report) {
        Ok(()) => {
            report.push_at(Stage::Project, Severity::Degraded, "history", format!(
                "the feature history, sketches and parameters are left out and the geometry is written alone: {why}"
            ));
            Ok(())
        }
        Err(Error::Checks { message, facts }) => Err(Error::Checks {
            message: format!("{why}; checked as geometry alone, without its history, sketches and parameters, it still fails them {}", message.strip_prefix(CHECKS).unwrap_or(&message)),
            facts,
        }),
        Err(error) => Err(error),
    }
}

/// How a failure of cadmpeg's checks begins.
const CHECKS: &str = "cadmpeg's model of it fails its checks ";

#[allow(clippy::too_many_arguments)]
fn decode_unguarded(
    format: Format,
    codec_id: &str,
    path: &Path,
    bytes: &[u8],
    depth: DecodeDepth,
    policy: DecodePolicy,
    planning: Option<&PlanningLimits>,
    drawings: bool,
    report: &mut Report,
    progress: Option<&crate::Progress<'_>>,
) -> Result<Model, Error> {
    if let Some(planning) = planning {
        planning.check_time()?;
    }
    if format == Format::OpenScad {
        return crate::openscad::read(path, bytes, report);
    }
    #[cfg(feature = "onshape")]
    if !drawings && format == Format::OnshapeBundle {
        let failure = |error| {
            if planning.is_some() && matches!(&error, CodecError::ResourceLimit(_)) {
                Error::MemoryBudget(format!("planning decoder resource limit reached: {error}"))
            } else {
                onshape_failure(error)
            }
        };
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &policy).map_err(failure)?;
        let result = crate::onshape::read(&ctx, path, bytes, report, progress);
        ctx.finish_session().map_err(failure)?;
        let mut model = result?;
        if let Some(planning) = planning {
            planning.check_features(
                model
                    .ir
                    .model
                    .features
                    .len()
                    .max(model.ir.design.features.len()),
            )?;
        }
        with_fallback(&mut model.ir, report, &policy, bytes.len() as u64)?;
        if let Some(planning) = planning {
            planning.check_time()?;
        }
        return Ok(model);
    }
    let catalog = InputCatalog::with_builtins();
    let selection = Phase::new(
        progress.and_then(|p| p.members.clone()),
        "codec_selection",
        bytes.len() as u64,
    );
    let codec = select_codec(&catalog, &policy, format, codec_id, bytes)?;
    drop(selection);
    if let Some(planning) = planning {
        planning.check_time()?;
    }

    if let Some(progress) = progress {
        progress.stage(Stage::Decode);
    }
    let reading_name = path.file_name().map(|name| name.to_string_lossy());
    let reading = progress.map(|p| p.stage_step(crate::StepKind::Reading, reading_name.as_deref()));
    let options = DecodeOptions {
        depth,
        policy,
        strictness: cadmpeg_ir::report::strictness::Strictness::default(),
    };
    let decode = || codec.decode(&mut Cursor::new(bytes), &options);
    let members = progress.and_then(|p| p.members.clone()).map(|sink| {
        std::rc::Rc::new(Members {
            phase: std::cell::RefCell::new(Some(Phase::new(
                Some(sink.clone()),
                "container_prepare",
                bytes.len() as u64,
            ))),
            step: Default::default(),
            sink,
            bytes: bytes.len() as u64,
            started: Default::default(),
            compose: true,
        })
    });
    let parallel = format == Format::FusionMultiDocument
        && depth == DecodeDepth::Design
        && planning.is_none()
        && !drawings
        && parallel_archive_enabled();
    let decoded = match parallel
        .then(|| decode_archive_parallel(bytes, &options, None, members.as_ref()))
        .flatten()
    {
        Some(decoded) => decoded,
        None => match &members {
            Some(observer) => cadmpeg_codec_f3d::observe_f3z_members(observer.clone(), decode),
            None => decode(),
        },
    };
    // Also closes preparation on a refusal before the first member callback.
    drop(members);
    drop(reading);
    let decoded = decoded.map_err(|err| {
        if depth == DecodeDepth::Design
            && matches!(&err, DecodeFailure::Codec(CodecError::ResourceLimit(_)))
        {
            Error::MemoryBudget(format!("planning decoder resource limit reached: {err}"))
        } else {
            decode_failure(format, err)
        }
    })?;
    let (mut ir, decode_report, fidelity) = decoded.into_parts();
    if let Some(planning) = planning {
        planning.check_features(ir.model.features.len().max(ir.design.features.len()))?;
    }

    // A design of decoded mesh bodies alone is read: writers that keep meshes (SolidCraft)
    // write them, the others refuse it with `mesh_only_refusal`.
    let meshes_only =
        !drawings && mesh_only_error(format, &ir, decode_report.geometry_transferred()).is_some();
    if let Some(error) =
        undecoded_mesh_only_error(format, &ir, &decode_report.losses).filter(|_| !drawings)
    {
        return Err(error);
    }
    // Assemblies may carry only placements; their geometry lives in linked designs.
    if !drawings
        && !meshes_only
        && !decode_report.geometry_transferred()
        && !format.is_assembly()
        && !has_assembly_content(&ir, &decode_report.losses)
    {
        if format == Format::Step && step_holds_no_shapes(bytes) {
            return Err(Error::EmptyExport(EMPTY_STEP_MESSAGE.to_owned()));
        }
        if format == Format::FusionArchive {
            if let Some(why) = crate::fusion_archive::missing_geometry(bytes) {
                return Err(Error::EmptyExport(format!(
                    "cannot read this design: {}. {why}",
                    no_geometry_message(format)
                )));
            }
        }
        return Err(Error::Decode(no_geometry_message(format)));
    }
    report.extend_from_cadmpeg(&decode_report.losses);
    crate::cam_note::record(&ir, report);
    solid_edge_history_note(format, &ir, report);
    alibre_history_note(format, report);
    if format == Format::FreeCadDocument {
        crate::source_errors::record(&ir, report);
    }

    if let Some(progress) = progress {
        progress.stage(Stage::Project);
    }
    let _projecting = progress.map(|p| {
        p.step(
            crate::StepKind::Projecting,
            reading_name.as_deref(),
            None,
            None,
        )
    });
    let _validation = Phase::new(
        progress.and_then(|p| p.members.clone()),
        "model_validation",
        bytes.len() as u64,
    );
    let checked = if drawings {
        validate_decoded(&mut ir, depth, &policy, bytes.len() as u64, report)
    } else {
        with_fallback(&mut ir, report, &policy, bytes.len() as u64)
    };
    if let Some(planning) = planning {
        planning.check_time()?;
    }
    drop_removed_bodies(&mut ir, report);
    let configuration_geometry = if format == Format::SolidWorksPart {
        retain_configuration_geometry(&ir)
    } else {
        Default::default()
    };
    drop_inactive_configuration_bodies(&mut ir, report);
    crate::design_history::project(&mut ir, report);

    let model = Model {
        ir,
        fidelity: Some(fidelity),
        name: design_name(path),
        source_file: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
        assembly: None,
        source_step: (format == Format::Step)
            .then(|| String::from_utf8(bytes.to_vec()).ok())
            .flatten(),
        configuration_geometry,
        merge_bodies: false,
        openscad: None,
    };
    if let Some(sink) = progress.and_then(|p| p.members.as_ref()) {
        sink.model(&model);
    }
    checked?;
    Ok(model)
}

/// The refusal of a writer that cannot keep mesh bodies, for a design whose only bodies are
/// decoded meshes; `None` for any other design.
pub fn mesh_only_refusal(ir: &cadmpeg_ir::CadIr) -> Option<Error> {
    mesh_only_error(Format::FusionArchive, ir, false)
}

/// Count mesh bodies from decoded tessellations and typed mesh selections with known members.
/// An unresolved import or an undecoded-container loss alone does not establish how many mesh
/// bodies exist.
fn mesh_only_error(
    format: Format,
    ir: &cadmpeg_ir::CadIr,
    geometry_transferred: bool,
) -> Option<Error> {
    use cadmpeg_ir::features::mesh::MeshSelection;
    use cadmpeg_ir::FeatureOperation;
    use std::collections::BTreeSet;

    if !matches!(format, Format::FusionArchive | Format::FusionMultiDocument)
        || !ir.geometry.bodies.is_empty()
        || !ir.model.occurrences.is_empty()
    {
        return None;
    }
    let mut bodies = BTreeSet::new();
    let mut suppressed = BTreeSet::new();
    for feature in &ir.model.features {
        let FeatureOperation::MeshImport { tessellations } =
            feature.evaluation.definition().operation()
        else {
            continue;
        };
        if feature.suppressed == Some(true) {
            if let MeshSelection::Tessellations(ids) = tessellations {
                suppressed.extend(ids.iter().map(|id| id.as_str()));
            }
            continue;
        }
        match tessellations {
            MeshSelection::Tessellations(ids) => {
                for id in ids {
                    bodies.insert((None, id.as_str()));
                }
            }
            MeshSelection::Native {
                native,
                members: Some(members),
            } => {
                for member in members.as_slice() {
                    bodies.insert((Some(native.as_str()), member.as_str()));
                }
            }
            _ => return None,
        }
    }
    // Every Fusion tessellation is a decoded mesh body, also one without a mesh-import feature.
    for tessellation in &ir.model.tessellations {
        let id = tessellation.id.as_str();
        if !suppressed.contains(id) {
            bodies.insert((None, id));
        }
    }
    if bodies.is_empty() {
        return None;
    }
    let message = format!(
        "it has mesh bodies ({}), which Dutchman doesn't convert yet, and no solid bodies could be read. Convert the meshes to solids in Fusion, then save a new copy",
        bodies.len()
    );
    Some(if geometry_transferred {
        Error::NoGeometry(message)
    } else {
        Error::Decode(message)
    })
}

/// What to tell the user when a STEP file's writer exported a design with nothing in it.
pub const EMPTY_STEP_MESSAGE: &str = "This STEP file contains no shapes: it has a product but no solids, surfaces or curves, so the program that wrote it exported an empty design. Check the design has bodies, then export it again; mesh bodies are not written to STEP, so turn a design's meshes into solid bodies before exporting (in Fusion: Mesh > Modify > Convert Mesh), or export the mesh as STL and open that in SolidCraft directly.";

/// True when `bytes` is a STEP exchange text with a product and no geometric entity at all: no
/// solid, shell, face, surface, curve, edge, vertex or tessellation. Presentation styles
/// (`SURFACE_STYLE_USAGE`, `CURVE_STYLE`) and units (`SOLID_ANGLE_UNIT`) are not geometry. A
/// file that is not STEP text, or that has no product, is not judged empty.
fn step_holds_no_shapes(bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    if !text.trim_start().starts_with("ISO-10303-21") {
        return false;
    }
    let mut product = false;
    let mut in_string = false;
    let mut in_comment = false;
    let mut word = String::new();
    let mut previous = '\0';
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if in_comment {
            if previous == '*' && c == '/' {
                in_comment = false;
            }
            previous = c;
            continue;
        }
        if in_string {
            // A doubled quote inside a string is an escaped quote.
            if c == '\'' {
                if chars.peek() == Some(&'\'') {
                    chars.next();
                } else {
                    in_string = false;
                }
            }
            continue;
        }
        if c.is_ascii_alphanumeric() || c == '_' {
            word.push(c.to_ascii_uppercase());
            previous = c;
            continue;
        }
        if !word.is_empty() {
            let mut next = c;
            if c.is_whitespace() {
                while let Some(&n) = chars.peek() {
                    if !n.is_whitespace() {
                        break;
                    }
                    chars.next();
                }
                next = chars.peek().copied().unwrap_or(' ');
            }
            if next == '(' {
                if word == "PRODUCT" {
                    product = true;
                } else if is_geometric_entity(&word) {
                    return false;
                }
            }
            word.clear();
        }
        if c == '\'' {
            in_string = true;
        } else if previous == '/' && c == '*' {
            in_comment = true;
        }
        previous = c;
    }
    product
}

fn is_geometric_entity(name: &str) -> bool {
    if name.contains("STYLE") || name.contains("PRESENTATION") || name.ends_with("_UNIT") {
        return false;
    }
    matches!(
        name,
        "LINE" | "CIRCLE" | "ELLIPSE" | "PARABOLA" | "HYPERBOLA" | "POLYLINE" | "POINT_CLOUD"
    ) || [
        "BREP",
        "SHELL",
        "FACE",
        "SURFACE",
        "CURVE",
        "EDGE",
        "SOLID",
        "TESSELLATED",
        "VERTEX",
    ]
    .iter()
    .any(|part| name.contains(part))
}

/// cadmpeg's loss for a Fusion part whose stored mesh bodies, its only bodies, did not decode.
const MESH_ONLY_UNTRANSFERRED: (&str, &str) = ("f3d", "design.mesh-only-untransferred");

/// Name a Fusion design whose only bodies are meshes that cadmpeg could not read. The loss
/// carries no structured count, so the message names none.
fn undecoded_mesh_only_error(
    format: Format,
    ir: &cadmpeg_ir::CadIr,
    losses: &[cadmpeg_ir::report::loss::LossNote],
) -> Option<Error> {
    if !matches!(format, Format::FusionArchive | Format::FusionMultiDocument)
        || !ir.geometry.bodies.is_empty()
        || !ir.model.occurrences.is_empty()
    {
        return None;
    }
    let (namespace, code) = MESH_ONLY_UNTRANSFERRED;
    losses
        .iter()
        .any(|note| note.code.namespace() == namespace && note.code.local_code() == code)
        .then(|| {
            Error::Decode(
                "it holds only mesh bodies, which Dutchman doesn't convert yet, and none of them could be read. Convert the meshes to solids in Fusion, then save a new copy"
                    .to_owned(),
            )
        })
}

/// cadmpeg's loss for a Fusion design whose components live in other files.
const COMPONENTS_EXTERNAL: (&str, &str) = ("f3d", "assembly.components-external");

/// A decoder can identify linked components even when their designs are unavailable.
fn has_assembly_content(
    ir: &cadmpeg_ir::CadIr,
    losses: &[cadmpeg_ir::report::loss::LossNote],
) -> bool {
    let (namespace, code) = COMPONENTS_EXTERNAL;
    let has_loss = |code: &str| {
        losses
            .iter()
            .any(|note| note.code.namespace() == namespace && note.code.local_code() == code)
    };
    // Missing local body ownership is a decoder gap, not an external-only assembly.
    has_loss(code)
        || (!ir.model.occurrences.is_empty() && !has_loss("assembly.local-occurrence-unplaced"))
}

/// Visit independent F3Z members through cadmpeg's bounded session API. Models are released
/// after the callback; the caller may retain the first matching member. This is local only.
pub fn repro_members(
    input: &Path,
    visit: &mut crate::repro::MemberVisitor<'_>,
) -> Result<(), Error> {
    catch_unwind(AssertUnwindSafe(|| {
        crate::check_input(input)?;
        let bytes = std::fs::read(input).map_err(|source| Error::Io {
            path: input.into(),
            source,
        })?;
        let arena = DecodeArena::new();
        let policy = policy();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy)
            .map_err(|e| Error::Decode(e.to_string()))?;
        let session = cadmpeg_codec_f3d::F3dCodec
            .open_archive(&ctx, root)
            .map_err(|e| Error::Decode(e.to_string()))?;
        let count = session.members().len();
        for (index, member) in session.members().iter().enumerate().take(256) {
            use cadmpeg_codec_f3d::F3zMemberKind;
            if !matches!(
                member.kind(),
                F3zMemberKind::Design | F3zMemberKind::PlacementOnly
            ) {
                continue;
            }
            let result = session
                .decode_member(member.id())
                .map_err(|e| Error::Decode(e.to_string()))?;
            let model = match result.decoded() {
                Some(Ok(decoded)) => {
                    let mut ir = decoded.ir.clone();
                    // Apply the same in-memory recovery as the original conversion. A
                    // failed check still leaves its model available to the local visitor.
                    let _ =
                        with_fallback(&mut ir, &mut Report::default(), &policy, member.byte_size());
                    Ok(Model {
                        ir,
                        fidelity: None,
                        name: member.id().into(),
                        source_file: Some(member.id().into()),
                        assembly: None,
                        source_step: None,
                        configuration_geometry: Default::default(),
                        merge_bodies: false,
                        openscad: None,
                    })
                }
                Some(Err(error)) => Err(Error::Decode(error.to_string())),
                None => continue,
            };
            if visit(index + 1, count, member.id(), model) {
                break;
            }
        }
        ctx.finish_session()
            .map_err(|e| Error::Decode(e.to_string()))?;
        Ok(())
    }))
    .unwrap_or_else(|_| {
        Err(Error::Decode(
            "the archive member decoder failed unexpectedly".into(),
        ))
    })
}

/// Whether to read a Fusion archive's designs in parallel. Off by default and not yet a
/// documented setting: parallel reading holds every design's result until they are put
/// together, and its memory use on large archives is still being measured.
fn parallel_archive_enabled() -> bool {
    std::env::var("DUTCHMAN_PARALLEL_ARCHIVE").as_deref() == Ok("1")
}

/// Stack for each archive design worker, matching the command line's decode thread.
const ARCHIVE_WORKER_STACK: usize = 64 << 20;

/// One design's working estimate times this covers its parsed records and output.
const ARCHIVE_MEMBER_PEAK_FACTOR: u64 = 16;

/// The least memory set aside for each archive design worker.
const ARCHIVE_MEMBER_PEAK_FLOOR: u64 = 512 << 20;

/// Workers for an archive's designs: none past the CPUs, the designs, or the memory one
/// design's peak leaves free. Automatic work stays at two workers at most, as for parts.
fn archive_workers(
    members: &[cadmpeg_codec_f3d::F3zMember],
    largest_estimate: Option<u64>,
    available: Option<u64>,
) -> usize {
    // An estimate that overflows is a design too large to share memory with another.
    let Some(largest) = largest_estimate else {
        return 1;
    };
    let designs = members
        .iter()
        .filter(|member| {
            matches!(
                member.kind(),
                cadmpeg_codec_f3d::F3zMemberKind::Design
                    | cadmpeg_codec_f3d::F3zMemberKind::PlacementOnly
            )
        })
        .count();
    let peak = largest
        .saturating_mul(ARCHIVE_MEMBER_PEAK_FACTOR)
        .max(ARCHIVE_MEMBER_PEAK_FLOOR);
    crate::parallel::workers_with_memory(0, designs, peak, available)
}

/// Reads a Fusion archive's designs on several workers, then puts them together on this
/// thread in the archive's own order, giving the same result as cadmpeg's serial read.
/// `None` asks for the serial read: the bytes are not an archive session, one worker is
/// all that fits, or a design's worker panicked or could not start (the serial read then
/// decides whether that design matters to the result). `workers` overrides the automatic
/// count.
fn decode_archive_parallel(
    bytes: &[u8],
    options: &DecodeOptions,
    workers: Option<usize>,
    members: Option<&std::rc::Rc<Members>>,
) -> Option<Result<cadmpeg_ir::codec::DecodeResult, DecodeFailure>> {
    use cadmpeg_codec_f3d::observe_f3z_members;
    let available = crate::available_memory();
    // Without room for two workers at the smallest peak, skip opening the archive here:
    // the serial read would only open it again.
    if workers.is_none()
        && crate::parallel::workers_with_memory(0, 2, ARCHIVE_MEMBER_PEAK_FLOOR, available) < 2
    {
        return None;
    }
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::read_root(
        &mut Cursor::new(bytes),
        &arena,
        &options.policy,
        options.depth,
    )
    .ok()?;
    let open = || cadmpeg_codec_f3d::F3dCodec.open_archive(&ctx, root);
    let session = match members {
        Some(observer) => observe_f3z_members(observer.clone(), open),
        None => open(),
    };
    let session = match session {
        Ok(session) => session,
        Err(CodecError::WrongFormat(_)) => return None,
        Err(error) => return Some(Err(error.into())),
    };
    let workers = match workers {
        Some(workers) => workers.max(1),
        None => {
            let workers = archive_workers(
                session.members(),
                session.largest_member_working_bytes_estimate(),
                available,
            );
            if workers < 2 {
                return None;
            }
            workers
        }
    };
    let ids: Vec<&str> = session
        .members()
        .iter()
        .map(cadmpeg_codec_f3d::F3zMember::id)
        .collect();
    if let Some(observer) = members {
        observer.phase.borrow_mut().take();
    }
    let sink = members.map(|observer| observer.sink.clone());
    let source_bytes = bytes.len() as u64;
    let decoded = crate::parallel::prepare_ordered_on_stack(
        &ids,
        workers,
        Some(ARCHIVE_WORKER_STACK),
        |id| {
            let decode = || session.decode_member(id);
            match &sink {
                // The member observer is per thread, so each worker reports through its own.
                Some(sink) => observe_f3z_members(
                    std::rc::Rc::new(Members {
                        phase: Default::default(),
                        step: Default::default(),
                        bytes: source_bytes,
                        sink: sink.clone(),
                        started: Default::default(),
                        compose: false,
                    }),
                    decode,
                ),
                None => decode(),
            }
        },
    );
    let decoded = decoded.into_iter().collect::<Option<Vec<_>>>()?;
    let strictness = cadmpeg_ir::report::strictness::Strictness::default();
    let compose = || session.compose(decoded, &strictness);
    Some(match members {
        Some(observer) => {
            *observer.phase.borrow_mut() = Some(Phase::new(
                Some(observer.sink.clone()),
                "container_compose",
                source_bytes,
            ));
            observe_f3z_members(observer.clone(), compose)
        }
        None => compose(),
    })
}

/// Scoped phase records survive error returns and caught decoder panics.
struct Phase {
    sink: Option<std::sync::Arc<dyn crate::MemberObserver>>,
    name: &'static str,
    bytes: u64,
    started: crate::time::Instant,
}

impl Phase {
    fn new(
        sink: Option<std::sync::Arc<dyn crate::MemberObserver>>,
        name: &'static str,
        bytes: u64,
    ) -> Self {
        if let Some(sink) = &sink {
            sink.phase_event(name, crate::MemberEvent::Start, 0, bytes);
        }
        Self {
            sink,
            name,
            bytes,
            started: crate::time::Instant::now(),
        }
    }
}

impl Drop for Phase {
    fn drop(&mut self) {
        if let Some(sink) = &self.sink {
            sink.phase_event(
                self.name,
                crate::MemberEvent::Finish,
                u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX),
                self.bytes,
            );
        }
    }
}

struct Members {
    phase: std::cell::RefCell<Option<Phase>>,
    /// The preparation step running inside `container_prepare`.
    step: std::cell::RefCell<Option<Phase>>,
    bytes: u64,
    sink: std::sync::Arc<dyn crate::MemberObserver>,
    started: std::cell::RefCell<std::collections::BTreeMap<String, crate::time::Instant>>,
    /// Whether a finished member opens the composition phase. A parallel design worker
    /// leaves composition to the thread that puts the designs together.
    compose: bool,
}

impl cadmpeg_codec_f3d::F3zMemberObserver for Members {
    fn phase_started(&self, phase: cadmpeg_codec_f3d::F3zPhase) {
        let name = match phase {
            cadmpeg_codec_f3d::F3zPhase::Scan => "archive_scan",
            cadmpeg_codec_f3d::F3zPhase::Classify => "archive_classify",
            cadmpeg_codec_f3d::F3zPhase::SessionOpen => "archive_session_open",
        };
        *self.step.borrow_mut() = Some(Phase::new(Some(self.sink.clone()), name, self.bytes));
    }

    fn phase_finished(
        &self,
        _phase: cadmpeg_codec_f3d::F3zPhase,
        _outcome: Result<(), &CodecError>,
    ) {
        self.step.borrow_mut().take();
    }

    fn member_classified(
        &self,
        path: &str,
        elapsed: std::time::Duration,
        nested_scan: std::time::Duration,
        layers: std::time::Duration,
        metadata: std::time::Duration,
    ) {
        let ms =
            |duration: std::time::Duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
        self.sink
            .member_classified(path, ms(elapsed), ms(nested_scan), ms(layers), ms(metadata));
    }

    fn member_started(&self, path: &str) {
        // Test builds only: a named design that never finishes, for the stuck-design limit.
        #[cfg(debug_assertions)]
        if std::env::var_os("DUTCHMAN_TEST_STUCK_DESIGN").is_some_and(|stuck| stuck == path) {
            self.sink
                .member_event(path, crate::MemberEvent::Start, 0, None);
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
        self.phase.borrow_mut().take();
        let mut started = self.started.borrow_mut();
        // The decoder also caps archive members; bound diagnostics independently.
        if started.len() < 100_000 {
            started.insert(path.to_owned(), crate::time::Instant::now());
        }
        self.sink
            .member_event(path, crate::MemberEvent::Start, 0, None);
    }

    fn member_finished(&self, path: &str, outcome: Result<(), &CodecError>) {
        let ms = self.started.borrow_mut().remove(path).map_or(0, |start| {
            u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
        });
        let (event, code) = match outcome {
            Ok(()) => (crate::MemberEvent::Finish, None),
            Err(error) => (crate::MemberEvent::Fail, Some(member_error_code(error))),
        };
        self.sink.member_event(path, event, ms, code);
        if self.compose {
            *self.phase.borrow_mut() = Some(Phase::new(
                Some(self.sink.clone()),
                "container_compose",
                self.bytes,
            ));
        }
    }
}

impl Drop for Members {
    /// A parallel design worker that panicked ends its design for the stuck-design clock; the
    /// serial read that follows decides what the panic means for the file.
    fn drop(&mut self) {
        if self.compose || !std::thread::panicking() {
            return;
        }
        for (path, start) in std::mem::take(self.started.get_mut()) {
            let ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
            self.sink
                .member_event(&path, crate::MemberEvent::Fail, ms, Some("other"));
        }
    }
}

fn member_error_code(error: &CodecError) -> &'static str {
    match error {
        CodecError::WrongFormat(_) => "wrong_format",
        CodecError::Malformed(_) => "malformed",
        CodecError::InvalidInput(_) => "invalid_input",
        CodecError::Truncated { .. } => "truncated",
        CodecError::ResourceLimit(_) => "resource_limit",
        CodecError::UnsupportedDialect { .. } => "unsupported_dialect",
        CodecError::UnsupportedTarget(_) => "unsupported_target",
        CodecError::NotImplemented(_) => "not_implemented",
        CodecError::Io(_) => "io",
        _ => "other",
    }
}

/// Keep only the arenas needed to restate geometry and its assembly structure.
/// Rebuilding the model also removes the private feature-regeneration parent graph.
/// Leaves out the bodies an active Remove feature deletes. Fusion keeps a removed body in its
/// B-rep and only stops showing it, and cadmpeg still lists it among the model's bodies, so it
/// would otherwise be converted as part of the design. Only a Remove whose bodies cadmpeg
/// resolves can say which bodies those are; any other is left as it is. A stored body
/// produced again later has the same identity but is no longer the deleted state.
fn drop_removed_bodies(ir: &mut cadmpeg_ir::CadIr, report: &mut Report) {
    use cadmpeg_ir::features::operation_settings::BodyRetentionMode;
    use cadmpeg_ir::features::selections::BodySelection;
    use cadmpeg_ir::FeatureOperation;
    let mut removed: Vec<(cadmpeg_ir::ids::BodyId, String)> = Vec::new();
    for feature in &ir.model.features {
        if feature.suppressed == Some(true) {
            continue;
        }
        let FeatureOperation::DeleteBody {
            bodies,
            mode: BodyRetentionMode::DeleteSelected,
        } = feature.evaluation.definition().operation()
        else {
            continue;
        };
        let ids: Vec<&cadmpeg_ir::ids::BodyId> = match bodies {
            BodySelection::Bodies(bodies) | BodySelection::Resolved { bodies, .. } => {
                bodies.iter().collect()
            }
            _ => continue,
        };
        let name = feature
            .name
            .clone()
            .unwrap_or_else(|| "a Remove feature".to_owned());
        for id in ids {
            if ir.geometry.bodies.iter().any(|body| &body.id == id)
                && !ir.model.features.iter().any(|producer| {
                    producer.suppressed != Some(true)
                        && producer.ordinal >= feature.ordinal
                        && producer.id != feature.id
                        && producer.evaluation.outputs().contains(id)
                })
                && !removed.iter().any(|(known, _)| known == id)
            {
                removed.push((id.clone(), name.clone()));
            }
        }
    }
    if removed.is_empty() {
        return;
    }
    let gone = |id: &cadmpeg_ir::ids::BodyId| removed.iter().any(|(known, _)| known == id);
    ir.geometry.bodies.retain(|body| !gone(&body.id));
    for definition in &mut ir.model.product_definitions {
        definition.bodies.retain(|id| !gone(id));
    }
    let mut by_feature: Vec<(&str, usize)> = Vec::new();
    for (_, name) in &removed {
        match by_feature
            .iter_mut()
            .find(|(known, _)| *known == name.as_str())
        {
            Some((_, count)) => *count += 1,
            None => by_feature.push((name.as_str(), 1)),
        }
    }
    for (name, count) in by_feature {
        let bodies = if count == 1 { "body" } else { "bodies" };
        report.push(
            Severity::Info,
            format!("feature \"{name}\""),
            format!("{count} {bodies} it removes left out of the converted design"),
        );
    }
}

/// Capture only memberships that CADIR resolves; unknown membership is never guessed.
pub(crate) fn retain_configuration_geometry(
    ir: &cadmpeg_ir::CadIr,
) -> std::collections::BTreeMap<String, std::sync::Arc<cadmpeg_ir::CadIr>> {
    let mut source = None;
    ir.model
        .configurations
        .iter()
        .filter_map(|configuration| {
            let name = configuration.name.as_ref()?;
            configuration.bodies.as_ref()?;
            if ir
                .model
                .configurations
                .iter()
                .filter(|other| other.name.as_ref() == Some(name))
                .count()
                != 1
            {
                return None;
            }
            Some((
                name.clone(),
                std::sync::Arc::clone(source.get_or_insert_with(|| {
                    let mut snapshot = ir.clone();
                    snapshot.model.tessellations = Vec::new();
                    snapshot.model.appearance_bindings.retain(|binding| {
                        !matches!(
                            binding.target.entity,
                            cadmpeg_ir::appearance::AppearanceTarget::Tessellation(_)
                                | cadmpeg_ir::appearance::AppearanceTarget::TriangleGroup { .. }
                        )
                    });
                    std::sync::Arc::new(snapshot)
                })),
            ))
        })
        .collect()
}

/// Leaves out bodies known only to inactive configurations. Only one active configuration
/// with resolved bodies can say which to keep; a body no configuration lists stays because
/// unknown membership does not mean absence from the saved configuration.
fn drop_inactive_configuration_bodies(ir: &mut cadmpeg_ir::CadIr, report: &mut Report) {
    use std::collections::BTreeSet;
    let mut active = ir
        .model
        .configurations
        .iter()
        .filter(|config| config.active);
    let Some(config) = active.next() else {
        return;
    };
    if active.next().is_some() {
        return;
    }
    let Some(bodies) = &config.bodies else {
        return;
    };
    let kept: BTreeSet<_> = bodies.iter().collect();
    let removed: BTreeSet<_> = ir
        .model
        .configurations
        .iter()
        .filter(|config| !config.active)
        .filter_map(|config| config.bodies.as_ref())
        .flat_map(|bodies| bodies.iter())
        .filter(|id| !kept.contains(id))
        .cloned()
        .collect();
    let name = config.name.as_deref().unwrap_or("unnamed").to_owned();
    let before = ir.geometry.bodies.len();
    ir.geometry
        .bodies
        .retain(|body| !removed.contains(&body.id));
    for definition in &mut ir.model.product_definitions {
        definition.bodies.retain(|id| !removed.contains(id));
    }
    let count = before - ir.geometry.bodies.len();
    if count != 0 {
        let bodies = if count == 1 { "body" } else { "bodies" };
        report.push_coded(
            Severity::Info,
            "configurations",
            "dutchman/configuration.inactive-bodies-left-out",
            format!(
                "{count} {bodies} of other configurations left out; converted the saved configuration \"{name}\""
            ),
        );
    }
}

pub(crate) fn geometry_only(ir: &mut cadmpeg_ir::CadIr) {
    ir.design = Default::default();
    let mut source = std::mem::take(&mut ir.model);
    macro_rules! keep {
        ($($arena:ident),+ $(,)?) => {
            $(ir.model.$arena = std::mem::take(&mut source.$arena);)+
        };
    }
    keep!(
        assets,
        product_definitions,
        occurrences,
        tessellations,
        appearances,
        appearance_bindings,
        attributes,
    );
    // The sketches are gone, so what a definition owned must not name them.
    for definition in &mut ir.model.product_definitions {
        definition.sketches.clear();
    }
}

/// Leave out failing stored states until cadmpeg can mark a derived history-body
/// tolerance through the CADIR annotation-key extension in cadmpeg/cadmpeg#2454;
/// remove this rule once history nests carry those derived vertex tolerances.
fn omit_inconsistent_history_states(
    ir: &mut cadmpeg_ir::CadIr,
    findings: &mut Vec<cadmpeg_ir::report::check::Finding>,
    report: &mut Report,
) {
    use cadmpeg_ir::report::check::Check;
    use std::collections::BTreeSet;

    let errors: Vec<_> = findings
        .iter()
        .filter(|f| f.severity >= CadmpegSeverity::Error)
        .collect();
    if errors.is_empty() {
        return;
    }
    let geometric = |finding: &cadmpeg_ir::report::check::Finding| {
        finding.check == Check::GeometricConsistency
            || (finding.check == Check::Design
                && finding.rule.as_str().starts_with("geometry_consistency."))
    };
    let holder = |finding: &cadmpeg_ir::report::check::Finding| {
        if finding.check == Check::Design {
            finding.entity.clone()
        } else {
            finding.related.first().cloned()
        }
    };
    let mut states = BTreeSet::new();
    for finding in errors {
        let id = holder(finding);
        let state = id.as_ref().and_then(|id| {
            ir.design
                .evaluations
                .iter()
                .find(|state| state.id.as_str() == id)
        });
        let Some(state) = state.filter(|_| geometric(finding)) else {
            return;
        };
        states.insert(state.id.as_str().to_owned());
    }
    // A dependent delta cannot be resolved after its base's content is removed.
    loop {
        let before = states.len();
        for state in &ir.design.evaluations {
            if state.content.as_ref().is_some_and(|content| matches!(&content.base,
                cadmpeg_ir::design::evaluation::StateBase::Evaluation(base) if states.contains(base.as_str()))) {
                states.insert(state.id.as_str().to_owned());
            }
        }
        if before == states.len() {
            break;
        }
    }
    let steps: BTreeSet<_> = ir
        .design
        .evaluations
        .iter()
        .filter(|state| states.contains(state.id.as_str()))
        .filter_map(|state| match &state.of {
            cadmpeg_ir::design::refs::Evaluated::State(
                cadmpeg_ir::design::refs::Position::After(
                    cadmpeg_ir::design::refs::Member::Feature(id),
                ),
            ) => Some(id.as_str().to_owned()),
            cadmpeg_ir::design::refs::Evaluated::Tool(id) => Some(id.as_str().to_owned()),
            _ => None,
        })
        .collect();
    for step in &steps {
        report.push_at(Stage::Project, Severity::Degraded, step.clone(), format!(
            "{} history steps' stored states left out: this step's stored states were left out because their edges don't meet their vertices within cadmpeg's tolerance; history checks that need them are skipped", steps.len()
        ));
    }
    // A current evaluation cannot legally have no content. Remove the complete
    // failed chain instead of leaving an internally inconsistent status record.
    ir.design
        .evaluations
        .retain(|state| !states.contains(state.id.as_str()));
    findings.retain(|finding| {
        !(finding.severity >= CadmpegSeverity::Error
            && geometric(finding)
            && holder(finding).is_some_and(|id| states.contains(&id)))
    });
}

/// The validator rule a scope's unproduced body breaks when no definition the scope spans
/// owns it.
const UNOWNED_UNPRODUCED: &str = "design.unproduced-body-must-owned-definition-scope";

/// A design scope that lists, as unproduced, bodies that no definition it spans owns must not
/// discard the whole design's history. cadmpeg's Fusion archive reader lists the bodies of an
/// inserted design that has no scope of its own (its definitions lie outside every span) in
/// the root document's unproduced set. The unproduced set only says that no history member
/// produces a body; Dutchman's history reads features and their evaluations, not that set,
/// and the bodies stay in the geometry and with the definitions that own them. Remove only
/// those entries, from only the scopes the findings name; the caller revalidates the
/// complete remaining model before using any history.
fn omit_unowned_unproduced_bodies(
    ir: &mut cadmpeg_ir::CadIr,
    findings: &[cadmpeg_ir::report::check::Finding],
    report: &mut Report,
) -> bool {
    use cadmpeg_ir::report::check::Check;
    use std::collections::BTreeSet;

    let named: BTreeSet<&str> = findings
        .iter()
        .filter(|finding| {
            finding.severity >= CadmpegSeverity::Error
                && finding.check == Check::Design
                && finding.rule.as_str() == UNOWNED_UNPRODUCED
        })
        .filter_map(|finding| finding.entity.as_deref())
        .collect();
    if named.is_empty() {
        return false;
    }
    let mut unowned: std::collections::BTreeMap<usize, BTreeSet<String>> = Default::default();
    for (at, scope) in ir.design.scopes.iter().enumerate() {
        if !named.contains(scope.definition.as_str()) {
            continue;
        }
        let spanned = ir.spanned_definitions(&scope.definition);
        let owned: BTreeSet<&str> = ir
            .model
            .product_definitions
            .iter()
            .filter(|definition| spanned.contains(definition.id.as_str()))
            .flat_map(|definition| {
                definition.bodies.iter().chain(
                    definition
                        .instance_bodies
                        .iter()
                        .flat_map(|entry| &entry.bodies),
                )
            })
            .map(cadmpeg_ir::ids::BodyId::as_str)
            .collect();
        let bodies: BTreeSet<String> = scope
            .unproduced
            .iter()
            .map(cadmpeg_ir::ids::BodyId::as_str)
            .filter(|body| !owned.contains(body))
            .map(str::to_owned)
            .collect();
        if !bodies.is_empty() {
            unowned.insert(at, bodies);
        }
    }
    if unowned.is_empty() {
        return false;
    }
    for (at, scope) in ir.design.scopes.iter_mut().enumerate() {
        let Some(bodies) = unowned.get(&at) else {
            continue;
        };
        scope
            .unproduced
            .retain(|body| !bodies.contains(body.as_str()));
        report.push_coded(
            Severity::Info,
            scope.definition.as_str(),
            "dutchman/history.unowned-unproduced-omitted",
            format!(
                "{} bodies outside this design scope's definitions were listed as its unproduced bodies; that listing is left out, and the bodies, their definitions and the feature history are kept",
                bodies.len()
            ),
        );
    }
    true
}

/// A rejected auxiliary tool cache must not discard an otherwise usable recipe.
/// Drop only the evaluation named by this specific validator finding and its deltas;
/// the caller revalidates the complete remaining model before using any history.
fn omit_rejected_tool_states(
    ir: &mut cadmpeg_ir::CadIr,
    findings: &[cadmpeg_ir::report::check::Finding],
    report: &mut Report,
) -> bool {
    use cadmpeg_ir::design::{evaluation::StateBase, refs::Evaluated};
    use cadmpeg_ir::report::check::Check;
    use std::collections::{BTreeMap, BTreeSet};

    let mut removed = BTreeSet::new();
    let mut reasons = Vec::new();
    for finding in findings {
        if finding.severity < CadmpegSeverity::Error
            || finding.check != Check::Design
            || finding.rule.as_str() != "design.evaluation-evaluates-tool-body-operation-evaluation"
        {
            continue;
        }
        let Some(state) = ir
            .design
            .evaluations
            .iter()
            .find(|state| finding.entity.as_deref() == Some(state.id.as_str()))
        else {
            continue;
        };
        let Evaluated::Tool(feature) = &state.of else {
            continue;
        };
        removed.insert(state.id.clone());
        reasons.push((feature.clone(), finding.message.clone()));
    }
    if removed.is_empty() {
        return false;
    }
    let mut dependents: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for state in &ir.design.evaluations {
        if let Some(StateBase::Evaluation(base)) =
            state.content.as_ref().map(|content| &content.base)
        {
            dependents
                .entry(base.clone())
                .or_default()
                .push(state.id.clone());
        }
    }
    let mut pending: Vec<_> = removed.iter().cloned().collect();
    while let Some(base) = pending.pop() {
        for id in dependents.get(&base).into_iter().flatten() {
            if removed.insert(id.clone()) {
                pending.push(id.clone());
            }
        }
    }
    ir.design
        .evaluations
        .retain(|state| !removed.contains(&state.id));
    for (feature, reason) in reasons {
        report.push_coded(Severity::Dropped, feature.as_str(),
            "dutchman/history.tool-evaluation-omitted", format!(
                "{} stored evaluations omitted after cadmpeg rejected a tool state: {reason}; feature recipes and final geometry are retained if they pass validation; checks needing the omitted states are skipped", removed.len()
            ));
    }
    true
}

pub(crate) fn validate_decoded(
    ir: &mut cadmpeg_ir::CadIr,
    depth: DecodeDepth,
    policy: &DecodePolicy,
    input_bytes: u64,
    report: &mut Report,
) -> Result<(), Error> {
    if depth == DecodeDepth::Geometry {
        let joints = crate::joint_features::joints(ir).count();
        let grounds = ir
            .design
            .scopes
            .iter()
            .flat_map(|scope| scope.occurrences.values())
            .filter(|state| state.grounded == Some(true))
            .count();
        if joints != 0 || grounds != 0 {
            report.push_coded(Severity::Dropped, "joints", "dutchman/joints.geometry-fallback",
                "assembly joint definitions are left out with the design history during the geometry-only retry; stored part placements are retained");
        }
        geometry_only(ir);
    }

    // Check the model the way cadmpeg's own conversion does before anything is built on it.
    let arena = DecodeArena::new();
    let decode_error = |err: &dyn std::fmt::Display| Error::Decode(err.to_string());
    let ctx = DecodeContext::for_loaded_input(&arena, policy, input_bytes)
        .map_err(|err| decode_error(&err))?;
    let mut validation =
        validate_neutral_for_decode(&ctx, ir, Vec::new()).map_err(|err| decode_error(&err))?;
    let tools = omit_rejected_tool_states(ir, &validation.findings, report);
    let unproduced = omit_unowned_unproduced_bodies(ir, &validation.findings, report);
    if tools || unproduced {
        validation =
            validate_neutral_for_decode(&ctx, ir, Vec::new()).map_err(|err| decode_error(&err))?;
    }
    ctx.finish_session().map_err(|err| decode_error(&err))?;
    omit_inconsistent_history_states(ir, &mut validation.findings, report);
    if !validation.is_ok() {
        let first = validation
            .findings
            .iter()
            .find(|finding| finding.severity >= CadmpegSeverity::Error)
            .map(|finding| format!(": {}", finding.message))
            .unwrap_or_default();
        return Err(Error::Checks {
            message: format!("{CHECKS}({} errors){first}", validation.error_count()),
            facts: check_facts(ir, &validation.findings),
        });
    }
    for finding in &validation.findings {
        report.push_at(
            Stage::Project,
            finding.severity.into(),
            "validation",
            finding.message.clone(),
        );
    }

    Ok(())
}

/// Classify structured findings while the private model is still available.
pub(crate) fn check_facts(
    ir: &cadmpeg_ir::CadIr,
    findings: &[cadmpeg_ir::report::check::Finding],
) -> crate::CheckFacts {
    use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::report::check::Check;
    use std::collections::{BTreeMap, BTreeSet};
    let mut design = BTreeSet::new();
    macro_rules! design_ids {
        ($($arena:ident),+ $(,)?) => { $(
            design.extend(ir.model.$arena.iter().map(|entity| entity.id.as_str()));
        )+ };
    }
    design_ids!(
        features,
        feature_input_topologies,
        feature_result_topologies,
        configurations,
        parameters,
        sketches,
        sketch_constraints,
        spatial_sketches,
        spatial_sketch_constraints
    );
    design.extend(ir.design.features.iter().map(|row| row.id.as_str()));
    design.extend(ir.design.containers.iter().map(|row| row.id().as_str()));
    design.extend(ir.design.evaluations.iter().map(|row| row.id.as_str()));
    design.extend(ir.design.parameters.iter().map(|row| row.id.as_str()));
    design.extend(ir.design.scopes.iter().map(|row| row.definition.as_str()));
    design.extend(ir.design.spreadsheets.iter().map(|sheet| sheet.id.as_str()));
    design.extend(
        ir.model
            .sketch_entities
            .iter()
            .map(|entity| entity.id().as_str()),
    );
    design.extend(
        ir.model
            .spatial_sketch_entities
            .iter()
            .map(|entity| entity.id().as_str()),
    );
    let curves: BTreeMap<_, _> = ir
        .geometry
        .curves
        .iter()
        .map(|c| (c.id.as_str(), &c.geometry))
        .collect();
    let pcurves: BTreeMap<_, _> = ir
        .geometry
        .pcurves
        .iter()
        .map(|c| (c.id.as_str(), &c.geometry))
        .collect();
    let edges: BTreeMap<_, _> = ir
        .geometry
        .edges
        .iter()
        .map(|e| (e.id.as_str(), e))
        .collect();
    let coedges: BTreeMap<_, _> = ir
        .geometry
        .coedges
        .iter()
        .map(|c| (c.id.as_str(), c))
        .collect();
    let mut facts = crate::CheckFacts::default();
    for finding in findings
        .iter()
        .filter(|f| f.severity >= CadmpegSeverity::Error)
    {
        *facts.findings.entry(finding.check.to_string()).or_default() += 1;
        let ids = finding
            .entity
            .iter()
            .chain(&finding.related)
            .map(String::as_str);
        facts.retry |= ids.clone().any(|id| design.contains(id));
        if !matches!(
            finding.check,
            Check::ParameterDomain | Check::CarrierReachability | Check::GeometricConsistency
        ) {
            continue;
        }
        // Count each referenced carrier once per finding, even if reached by two references.
        let mut referenced = BTreeSet::new();
        for id in ids {
            if curves.contains_key(id) || pcurves.contains_key(id) {
                referenced.insert(id);
            }
            if let Some(edge) = edges.get(id) {
                if let Some(curve) = edge.curve() {
                    referenced.insert(curve.as_str());
                }
            }
            if let Some(coedge) = coedges.get(id) {
                referenced.extend(coedge.pcurves.iter().map(|use_| use_.pcurve.as_str()));
                if let Some(curve) = &coedge.use_curve {
                    referenced.insert(curve.curve.as_str());
                }
            }
        }
        for id in referenced {
            let kind = match curves.get(id) {
                Some(CurveGeometry::Procedural { .. }) => "procedural",
                Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))) => "nurbs",
                Some(CurveGeometry::Solved(
                    SolvedCurveGeometry::Line(_)
                    | SolvedCurveGeometry::Circle(_)
                    | SolvedCurveGeometry::Ellipse(_)
                    | SolvedCurveGeometry::Parabola(_)
                    | SolvedCurveGeometry::Hyperbola(_),
                )) => "analytic",
                Some(_) => "other",
                None => match pcurves.get(id) {
                    Some(PcurveGeometry::Nurbs { .. } | PcurveGeometry::PolarNurbs { .. }) => {
                        "nurbs"
                    }
                    Some(
                        PcurveGeometry::Transformed(_)
                        | PcurveGeometry::Trimmed(_)
                        | PcurveGeometry::Offset(_),
                    ) => "other",
                    Some(_) => "analytic",
                    None => "unavailable",
                },
            };
            *facts.curve_kinds.entry(kind.into()).or_default() += 1;
        }
    }
    facts
}

/// Keep cadmpeg's cause, and give a recovery step for unreadable containers.
fn decode_failure(format: Format, err: DecodeFailure) -> Error {
    let recovery = matches!(
        &err,
        DecodeFailure::Codec(
            CodecError::Malformed(_) | CodecError::WrongFormat(_) | CodecError::Truncated { .. }
        )
    );
    let cause = match err {
        DecodeFailure::Codec(err) => err.to_string(),
        other => other.to_string(),
    };
    if format == Format::AlibrePart {
        return Error::Decode(format!(
            "{cause}. The ACIS body could not be read from this Alibre file; export a STEP file from Alibre Design and convert that instead"
        ));
    }
    if recovery {
        Error::Decode(format!(
            "{cause}. The file may be incomplete or not a {} file; download or copy it again, \
             or check its extension. If the original opens in {}, report it with the file's \
             anonymous report: {FILE_DID_NOT_CONVERT}",
            format.name(),
            format.family()
        ))
    } else {
        Error::Decode(cause)
    }
}

/// Picks the codec for `bytes`: the one cadmpeg recognises from the contents, or, when the
/// contents are not conclusive, the one the extension named. Contents that clearly belong to
/// a different format are refused rather than decoded with the wrong codec.
fn select_codec<'a>(
    catalog: &'a InputCatalog,
    policy: &DecodePolicy,
    format: Format,
    codec_id: &str,
    bytes: &[u8],
) -> Result<&'a dyn Codec, Error> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, policy)
        .map_err(|err| Error::Decode(err.to_string()))?;
    let prefix = bytes.get(..DETECTION_PREFIX_LEN).unwrap_or(bytes);
    let detected = catalog.resolve_seekable_source(
        &ctx,
        View::over_retained(prefix),
        &mut Cursor::new(bytes),
        None,
    );
    let resolved = match detected {
        Ok(native @ ResolvedSource::Native { .. }) => Ok(native),
        Ok(ResolvedSource::Cadir | ResolvedSource::Unrecognized)
        | Err(ResolveSourceError::Ambiguous(_)) => {
            let forced = forced_input(codec_id).map_err(|err| Error::Decode(err.to_string()))?;
            catalog.resolve_source(&ctx, View::over_retained(prefix), forced)
        }
        Err(err) => Err(err),
    };
    ctx.finish_session()
        .map_err(|err| Error::Decode(err.to_string()))?;
    match resolved.map_err(|err| Error::Decode(err.to_string()))? {
        ResolvedSource::Native { codec, .. } if codec.id().as_str() == codec_id => Ok(codec),
        ResolvedSource::Native { codec, .. } => {
            let found = Format::from_codec_id(codec.id().as_str()).map_or_else(
                || format!("{} data", codec.id().as_str()),
                |found| found.name().to_owned(),
            );
            Err(Error::Decode(format!(
                "its contents are {found}, not {}; rename it to match",
                format.name()
            )))
        }
        ResolvedSource::Cadir | ResolvedSource::Unrecognized => Err(Error::Decode(format!(
            "its contents are not {}",
            format.name()
        ))),
    }
}

/// The design's name: the input file's stem, or `Design` when it has none.
fn design_name(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .filter(|stem| !stem.trim().is_empty())
        .unwrap_or_else(|| "Design".to_owned())
}

/// Prefix evidence only: a weak container signature never selects a format.
pub(crate) fn preflight_codec(prefix: &[u8]) -> Option<&'static str> {
    catch_unwind(AssertUnwindSafe(|| {
        let arena = DecodeArena::new();
        let mut policy = policy();
        policy.limits.max_input_bytes = prefix.len() as u64;
        policy.limits.max_retained_bytes = prefix.len() as u64;
        policy.limits.max_entities = prefix.len() as u64;
        policy.limits.max_decompressed_bytes_total = 0;
        policy.limits.max_decompressed_bytes_per_expand = 0;
        let (ctx, root) = DecodeContext::from_root_bytes(prefix, &arena, &policy).ok()?;
        let catalog = InputCatalog::with_builtins();
        let found = match catalog.detect(&ctx, root).ok()? {
            cadmpeg_registry::DetectionOutcome::Detected {
                codec,
                confidence: cadmpeg_ir::codec::Confidence::High,
            } => Format::from_codec_id(codec.id().as_str()).and_then(Format::codec_id),
            _ => None,
        };
        ctx.finish_session().ok()?;
        found
    }))
    .ok()
    .flatten()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    #[test]
    fn alibre_geometry_names_history_loss() {
        let mut report = crate::Report::default();
        super::alibre_history_note(crate::Format::AlibrePart, &mut report);
        let loss = report
            .losses()
            .iter()
            .find(|loss| loss.code.as_deref() == Some("alibre/history.not-supported"))
            .unwrap();
        assert_eq!(loss.severity, crate::Severity::Degraded);
        assert!(loss.detail.contains("ACIS body"));
        assert!(loss
            .detail
            .contains("editable history, sketches and parameters"));
        let refusal = super::no_geometry_message(crate::Format::AlibrePart);
        assert!(refusal.contains("ACIS body"));
        assert!(refusal.contains("Export a STEP file from Alibre Design"));
    }

    use super::*;

    #[test]
    fn a_creo_part_with_no_body_points_to_a_step_export() {
        let creo = super::no_geometry_message(Format::CreoPart);
        assert!(creo.starts_with("no geometry could be read from this Creo part"));
        assert!(creo.contains("Export a STEP file from Creo"), "{creo}");
        let other = super::no_geometry_message(Format::CatiaPart);
        assert!(!other.contains("STEP"), "{other}");
    }

    #[test]
    fn step_shape_scan_tells_empty_from_geometry() {
        let head = "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n#1 = PRODUCT('a','a','',());\n";
        let tail = "ENDSEC;\nEND-ISO-10303-21;\n";
        let make = |body: &str| format!("{head}{body}{tail}");
        let styled = make(
            "#2 = SURFACE_STYLE_USAGE(.BOTH.,#3);\n#4 = ( NAMED_UNIT(*) SOLID_ANGLE_UNIT() );\n",
        );
        assert!(step_holds_no_shapes(styled.as_bytes()));
        for body in [
            "#2 = MANIFOLD_SOLID_BREP('',#3);\n",
            "#2 = ADVANCED_FACE('',(#3),#4,.T.);\n",
            "#2 = LINE('',#3,#4);\n",
            "#2 = SHELL_BASED_SURFACE_MODEL('',(#3));\n",
            "#2 = B_SPLINE_CURVE_WITH_KNOTS('',1,(#3),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);\n",
        ] {
            assert!(!step_holds_no_shapes(make(body).as_bytes()), "{body}");
        }
        // A name inside a string or comment is not an entity.
        let quoted = make("#2 = DESCRIPTION('MANIFOLD_SOLID_BREP(');\n/* FACE( */\n");
        assert!(step_holds_no_shapes(quoted.as_bytes()));
        // Not STEP text, or no product: not judged empty.
        assert!(!step_holds_no_shapes(b"\x00\x01 PRODUCT("));
        assert!(!step_holds_no_shapes(b"ISO-10303-21;\nDATA;\nENDSEC;\n"));
    }

    #[cfg(feature = "onshape")]
    #[test]
    fn onshape_resource_refusal_keeps_the_caller_operation() {
        let mut policy = policy();
        policy.limits.max_entities = 2;
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        assert!(ctx
            .charge_entities(3, "synthetic Onshape asset admission")
            .is_err());
        let error = onshape_failure(ctx.finish_session().unwrap_err()).to_string();
        assert!(
            error.contains("Entities") && error.contains("synthetic Onshape asset admission"),
            "{error}"
        );
    }

    #[test]
    fn recovery_advice_is_for_unreadable_containers_not_missing_capabilities() {
        for cause in [
            CodecError::Malformed("ZIP end record is absent".to_owned()),
            CodecError::WrongFormat("not a Fusion archive".to_owned()),
        ] {
            let message = decode_failure(Format::FusionArchive, cause.into());
            assert_eq!(message.stage(), Stage::Decode);
            assert_eq!(message.upstream(), Some("cadmpeg"));
            let message = message.to_string();
            assert!(message.contains("download or copy it again"), "{message}");
            assert!(
                message.contains("If the original opens in Fusion"),
                "{message}"
            );
        }
        let gap = decode_failure(
            Format::FusionArchive,
            CodecError::NotImplemented("a new container version".to_owned()).into(),
        );
        assert_eq!(
            gap.to_string(),
            "cannot read this design: not implemented yet: a new container version"
        );
    }

    fn cube() -> Model {
        crate::read(
            Format::InventorPart,
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/synthetic_cube.ipt"),
            &mut Report::default(),
        )
        .unwrap()
    }

    fn mesh_import(selection: serde_json::Value) -> cadmpeg_ir::features::Feature {
        serde_json::from_value(serde_json::json!({"id": "test:model:feature#mesh", "ordinal": 0, "suppressed": false, "definition": {"kind": "operation", "value": {"kind": "mesh_import", "value": {"tessellations": selection}}}, "dependencies": [], "source_properties": {}, "source_content": [], "outputs": []}))
        .unwrap()
    }

    #[test]
    fn mesh_only_diagnostic_uses_decoded_members_before_the_geometry_gate() {
        let mut model = cube();
        model.ir.model.features =
            vec![mesh_import(serde_json::json!({"kind": "native", "value": {
                "native": "test:model:source#mesh", "members": ["17", "23"]
            }}))];
        // A mixed design keeps its existing conversion and losses.
        assert!(mesh_only_error(Format::FusionArchive, &model.ir, false).is_none());
        model.ir.geometry.bodies.clear();
        let error = mesh_only_error(Format::FusionArchive, &model.ir, false).unwrap();
        assert_eq!(error.stage(), Stage::Decode);
        assert_eq!(error.upstream(), Some("cadmpeg"));
        let transferred = mesh_only_error(Format::FusionArchive, &model.ir, true).unwrap();
        assert_eq!(transferred.stage(), Stage::Project);
        assert_eq!(transferred.kind(), "no_geometry");
        assert!(transferred
            .to_string()
            .starts_with("cannot convert this design:"));
        assert_eq!(error.to_string(), "cannot read this design: it has mesh bodies (2), which Dutchman doesn't convert yet, and no solid bodies could be read. Convert the meshes to solids in Fusion, then save a new copy");
        assert!(mesh_only_error(Format::InventorPart, &model.ir, false).is_none());
        assert!(mesh_only_error(Format::FusionMultiDocument, &model.ir, false).is_some());
        model.ir.model.features[0].suppressed = Some(true);
        assert!(mesh_only_error(Format::FusionArchive, &model.ir, false).is_none());
    }

    #[test]
    fn mesh_only_diagnostic_does_not_invent_counts_for_unresolved_sources() {
        let mut model = cube();
        model.ir.geometry.bodies.clear();
        for selection in [
            serde_json::json!({"kind": "native", "value": {"native": "test:model:source#mesh"}}),
            serde_json::json!({"kind": "unresolved", "value": {"feature": "test:model:feature#mesh"}}),
        ] {
            model.ir.model.features = vec![mesh_import(selection)];
            assert!(mesh_only_error(Format::FusionArchive, &model.ir, false).is_none());
        }
        model.ir.model.features.clear();
        assert!(mesh_only_error(Format::FusionArchive, &model.ir, false).is_none());
    }

    fn mesh_only_untransferred(namespace: &str, code: &str) -> cadmpeg_ir::report::loss::LossNote {
        use cadmpeg_ir::report::loss::{LossNote, LossTaxonomy, NamespacedLossKind};
        LossNote::new(
            NamespacedLossKind::new_owned(
                namespace.to_owned(),
                code.to_owned(),
                LossTaxonomy::GeometryNotTransferred,
            )
            .unwrap(),
            "mesh-only design: the Design asset stores no BREP entry, and 1 of its mesh geometry container(s) transferred no mesh body",
        )
    }

    #[test]
    fn external_components_without_brep_pass_the_decode_gate() {
        let mut model = cube();
        model.ir.geometry.bodies.clear();
        assert!(!has_assembly_content(&model.ir, &[]));
        let losses = vec![mesh_only_untransferred(
            "f3d",
            "assembly.components-external",
        )];
        assert!(has_assembly_content(&model.ir, &losses));
        let other = vec![mesh_only_untransferred(
            "f3d",
            "design.mesh-only-untransferred",
        )];
        assert!(!has_assembly_content(&model.ir, &other));
    }

    #[test]
    fn missing_local_body_ownership_keeps_the_geometry_refusal() {
        let model = cube();
        let mut wire = serde_json::to_value(&model.ir).unwrap();
        wire["model"]["product_definitions"] = serde_json::json!([
            {"id":"f3d:model:component#empty", "kind":"part", "bodies":[], "bom_properties":{}, "sketches":[]}
        ]);
        wire["model"]["occurrences"] = serde_json::json!([{
            "id":"f3d:model:occurrence#empty",
            "prototype":{"kind":"local", "definition":"f3d:model:component#empty"},
            "parent":{"kind":"root"}, "ordinal":0,
            "transform":[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0]],
            "scale":[1.0,1.0,1.0]
        }]);
        let ir = crate::test_products::read(&wire);
        assert!(has_assembly_content(&ir, &[]));
        let mut losses = vec![mesh_only_untransferred(
            "f3d",
            "assembly.local-occurrence-unplaced",
        )];
        assert!(!has_assembly_content(&ir, &losses));
        losses.push(mesh_only_untransferred(
            "f3d",
            "assembly.components-external",
        ));
        assert!(has_assembly_content(&ir, &losses));
    }

    #[test]
    fn undecoded_mesh_only_design_is_named_from_cadmpeg_loss() {
        let mut model = cube();
        let losses = vec![mesh_only_untransferred(
            "f3d",
            "design.mesh-only-untransferred",
        )];
        // A design with B-rep bodies keeps its conversion.
        assert!(undecoded_mesh_only_error(Format::FusionArchive, &model.ir, &losses).is_none());
        model.ir.geometry.bodies.clear();
        let error = undecoded_mesh_only_error(Format::FusionArchive, &model.ir, &losses).unwrap();
        assert_eq!(error.stage(), Stage::Decode);
        assert_eq!(error.upstream(), Some("cadmpeg"));
        assert_eq!(error.to_string(), "cannot read this design: it holds only mesh bodies, which Dutchman doesn't convert yet, and none of them could be read. Convert the meshes to solids in Fusion, then save a new copy");
        assert!(
            undecoded_mesh_only_error(Format::FusionMultiDocument, &model.ir, &losses).is_some()
        );
        assert!(undecoded_mesh_only_error(Format::InventorPart, &model.ir, &losses).is_none());
        for (namespace, code) in [
            ("f3d", "mesh.container-undecoded"),
            ("inventor", "design.mesh-only-untransferred"),
        ] {
            let other = vec![mesh_only_untransferred(namespace, code)];
            assert!(undecoded_mesh_only_error(Format::FusionArchive, &model.ir, &other).is_none());
        }
    }

    #[test]
    fn mesh_only_diagnostic_deduplicates_resolved_tessellation_identities() {
        let mut model = cube();
        model.ir.geometry.bodies.clear();
        let feature = mesh_import(
            serde_json::json!({"kind": "tessellations", "value": ["test:model:tessellation#mesh"]}),
        );
        model.ir.model.features = vec![feature.clone(), feature];
        let error = mesh_only_error(Format::FusionArchive, &model.ir, false).unwrap();
        assert!(error.to_string().contains("has mesh bodies (1)"));
    }

    fn tessellation(id: &str) -> cadmpeg_ir::tessellation::Tessellation {
        use cadmpeg_ir::math::Point3;
        use cadmpeg_ir::tessellation::{Tessellation, TessellationId, TessellationMesh};
        let point = |x: f64, y: f64, z: f64| Point3 { x, y, z };
        let mesh = TessellationMesh::List {
            vertices: vec![
                point(0.0, 0.0, 0.0),
                point(10.0, 0.0, 0.0),
                point(0.0, 10.0, 0.0),
            ],
            triangles: vec![[0, 1, 2]],
        };
        Tessellation::new(TessellationId::mint(id).unwrap(), mesh, Vec::new()).unwrap()
    }

    #[test]
    fn mesh_only_diagnostic_counts_decoded_meshes_without_a_mesh_import() {
        let mut model = cube();
        model.ir.model.features.clear();
        model.ir.model.tessellations = vec![
            tessellation("test:model:tessellation#a"),
            tessellation("test:model:tessellation#b"),
        ];
        // A design with B-rep bodies keeps its conversion.
        assert!(mesh_only_error(Format::FusionArchive, &model.ir, true).is_none());
        model.ir.geometry.bodies.clear();
        let error = mesh_only_error(Format::FusionArchive, &model.ir, true).unwrap();
        assert_eq!(error.stage(), Stage::Project);
        assert_eq!(error.kind(), "no_geometry");
        assert_eq!(error.to_string(), "cannot convert this design: it has mesh bodies (2), which Dutchman doesn't convert yet, and no solid bodies could be read. Convert the meshes to solids in Fusion, then save a new copy");
        assert!(mesh_only_error(Format::InventorPart, &model.ir, true).is_none());
    }

    #[test]
    fn mesh_only_diagnostic_counts_an_imported_mesh_once() {
        let mut model = cube();
        model.ir.geometry.bodies.clear();
        model.ir.model.tessellations = vec![tessellation("test:model:tessellation#mesh")];
        model.ir.model.features = vec![mesh_import(
            serde_json::json!({"kind": "tessellations", "value": ["test:model:tessellation#mesh"]}),
        )];
        let error = mesh_only_error(Format::FusionArchive, &model.ir, true).unwrap();
        assert!(error.to_string().contains("has mesh bodies (1)"));
        model.ir.model.features[0].suppressed = Some(true);
        assert!(mesh_only_error(Format::FusionArchive, &model.ir, true).is_none());
    }

    #[test]
    fn mesh_only_diagnostic_adds_decoded_meshes_to_native_members() {
        let mut model = cube();
        model.ir.geometry.bodies.clear();
        model.ir.model.tessellations = vec![tessellation("test:model:tessellation#decoded")];
        model.ir.model.features =
            vec![mesh_import(serde_json::json!({"kind": "native", "value": {
                "native": "test:model:source#mesh", "members": ["17", "23"]
            }}))];
        let error = mesh_only_error(Format::FusionArchive, &model.ir, false).unwrap();
        assert!(error.to_string().contains("has mesh bodies (3)"));
    }

    #[test]
    fn duplicate_parameters_are_removed_before_geometry_validation() {
        let mut source = cube();
        for ordinal in 0..2 {
            source.ir.model.parameters.push(
                serde_json::from_value(serde_json::json!({"id": format!("test:design:parameter#{ordinal}"), "ordinal": ordinal, "name": "HoleOffset", "expression": "2 mm", "dependencies": [], "properties": {}}))
                .unwrap(),
            );
        }
        let failure = validate_decoded(
            &mut source.ir.clone(),
            DecodeDepth::Design,
            &policy(),
            0,
            &mut Report::default(),
        )
        .unwrap_err();
        assert!(
            matches!(failure, Error::Checks { ref message, .. }
            if message.contains("repeats parameter name `HoleOffset`")),
            "{failure:?}"
        );

        source.ir.model.sketches.push(
            serde_json::from_value(serde_json::json!({"id": "test:design:sketch#1", "placement": {"kind": "unresolved"}, "profiles": []}))
            .unwrap(),
        );
        for ordinal in 0..2 {
            source.ir.model.features.push(
                serde_json::from_value(serde_json::json!({"id": format!("test:design:feature#{ordinal}"), "ordinal": ordinal, "suppressed": false, "definition": {"kind": "operation", "value": {"kind": "sketch", "value": {"sketch": {"kind": "planar", "sketch": "test:design:sketch#1"}}}}, "dependencies": [], "source_properties": {}, "source_content": [], "outputs": []}))
                .unwrap(),
            );
        }
        let parent = source.ir.model.features[0].id.clone();
        let child = source.ir.model.features[1].id.clone();
        source
            .ir
            .model
            .set_feature_regeneration_parent(&child, &parent)
            .unwrap();
        source.ir.model.configurations.push(
            serde_json::from_value(serde_json::json!({"id": "test:design:configuration#1", "parameter_overrides": {"test:design:parameter#0": "HoleOffset + 1 mm"}, "properties": {"HoleOffset": "2 mm"}, "ordinal": 0, "active": false, "parameter_values": {}, "feature_states": {}}))
            .unwrap(),
        );
        // Grounding is occurrence state in the new design model. This fallback
        // fixture has one body and no placed occurrences, so there is no ground
        // constraint to retain after dropping its damaged design history.

        let mut report = Report::default();
        let mut model = source.clone();
        with_fallback(&mut model.ir, &mut report, &policy(), 0).unwrap();
        assert_eq!(model.ir.geometry.bodies.len(), 1);
        assert_eq!(model.ir.geometry.bodies, source.ir.geometry.bodies);
        assert_eq!(
            model.ir.model.product_definitions,
            source.ir.model.product_definitions
        );
        assert_eq!(model.ir.model.occurrences, source.ir.model.occurrences);
        assert_eq!(model.ir.model.appearances, source.ir.model.appearances);
        assert!(model.ir.model.parameters.is_empty());
        assert!(model
            .ir
            .populated_arena(cadmpeg_core::decode::ArenaClass::Design)
            .is_none());
        assert!(model.ir.model.feature_regeneration_parent(&child).is_none());
        assert!(crate::joint_features::joints(&model.ir).next().is_none());
        assert!(report.losses().iter().any(|loss| {
            loss.severity == Severity::Degraded
                && loss.stage == Stage::Project
                && loss
                    .to_string()
                    .contains("sketches and parameters are left out")
                && loss.to_string().contains("HoleOffset")
        }));
    }

    #[test]
    fn geometry_validation_still_rejects_duplicate_bodies() {
        let mut model = cube();
        model
            .ir
            .geometry
            .bodies
            .push(model.ir.geometry.bodies[0].clone());
        let failure = validate_decoded(
            &mut model.ir,
            DecodeDepth::Geometry,
            &policy(),
            0,
            &mut Report::default(),
        )
        .unwrap_err();
        assert!(matches!(failure, Error::Checks { .. }), "{failure:?}");
    }

    #[test]
    fn a_body_an_active_remove_deletes_is_left_out() {
        let remove = |suppressed: bool| -> cadmpeg_ir::Feature {
            serde_json::from_value(serde_json::json!({"id": format!("test:model:feature#{suppressed}"), "ordinal": 9, "name": "RemoveBody 1", "suppressed": suppressed, "definition": {"kind": "operation", "value": {"kind": "delete_body", "value": {"bodies": {"kind": "bodies", "value": [cube().ir.geometry.bodies[0].id.clone()]}, "mode": "delete_selected"}}}, "dependencies": [], "source_properties": {}, "source_content": [], "outputs": []}))
            .unwrap()
        };
        // A suppressed Remove deletes nothing.
        let mut model = cube();
        model.ir.model.features.push(remove(true));
        let mut report = Report::default();
        drop_removed_bodies(&mut model.ir, &mut report);
        assert_eq!(model.ir.geometry.bodies.len(), 1);
        assert!(report.losses().is_empty());

        let mut model = cube();
        model.ir.model.features.push(remove(false));
        let mut report = Report::default();
        drop_removed_bodies(&mut model.ir, &mut report);
        assert!(model.ir.geometry.bodies.is_empty());
        let loss = report.losses().first().unwrap();
        assert_eq!(loss.subject, "feature \"RemoveBody 1\"");
        assert_eq!(
            loss.detail,
            "1 body it removes left out of the converted design"
        );
    }

    #[test]
    fn recreated_stored_solid_survives_earlier_delete_with_open_mesh() {
        for (producer_ordinal, suppressed, kept) in
            [(10, false, true), (8, false, false), (10, true, false)]
        {
            let mut model = cube();
            let id = model.ir.geometry.bodies[0].id.clone();
            let feature = |ordinal, operation, outputs| -> cadmpeg_ir::Feature {
                serde_json::from_value(serde_json::json!({
                    "id": format!("test:model:feature#{ordinal}"), "ordinal": ordinal,
                    "suppressed": false, "definition": {"kind": "operation", "value": operation},
                    "dependencies": [], "source_properties": {}, "source_content": [], "outputs": outputs
                })).unwrap()
            };
            let delete = feature(
                9,
                serde_json::json!({"kind":"delete_body", "value": {
                    "bodies":{"kind":"bodies", "value":[id.clone()]}, "mode":"delete_selected"
                }}),
                serde_json::json!([]),
            );
            let mut producer = feature(
                producer_ordinal,
                serde_json::json!({"kind":"sketch", "value": {
                    "sketch":{"kind":"planar", "sketch":"test:model:sketch#1"}
                }}),
                serde_json::json!([id]),
            );
            producer.suppressed = Some(suppressed);
            // Deliberately reverse arena order: ordinal defines construction order.
            model.ir.model.features = vec![producer, delete];
            model.ir.model.tessellations = vec![tessellation("test:model:tessellation#1")];
            let mut report = Report::default();
            drop_removed_bodies(&mut model.ir, &mut report);
            assert_eq!(model.ir.geometry.bodies.len(), usize::from(kept));
            if kept {
                assert!(mesh_only_error(Format::FusionArchive, &model.ir, false).is_none());
                validate_decoded(
                    &mut model.ir,
                    DecodeDepth::Geometry,
                    &policy(),
                    0,
                    &mut report,
                )
                .unwrap();
                assert_eq!(model.ir.geometry.bodies.len(), 1);
                assert!(report.losses().is_empty());
            }
        }
    }

    fn configuration_bodies() -> cadmpeg_ir::CadIr {
        let mut ir = cadmpeg_ir::CadIr::empty();
        for id in ["test:model:body#A", "test:model:body#B"] {
            ir.geometry.bodies.push(
                serde_json::from_value(serde_json::json!({"id": id, "kind": "solid"})).unwrap(),
            );
        }
        ir.model.product_definitions.push(
            serde_json::from_value(serde_json::json!({"id": "test:product:definition#0", "kind": "part", "bodies": ["test:model:body#A", "test:model:body#B"], "bom_properties": {}, "storage":{"kind":"embedded"}, "occurrences":[], "instance_bodies":[]}))
            .unwrap(),
        );
        for (ordinal, name, body, active) in [(0, "Short", "A", true), (1, "Tall", "B", false)] {
            ir.model.configurations.push(
                serde_json::from_value(serde_json::json!({"id": format!("test:design:configuration#{ordinal}"), "ordinal": ordinal, "name": name, "active": active, "bodies": [format!("test:model:body#{body}")], "properties": {}, "parameter_overrides": {}, "parameter_values": {}, "feature_states": {}}))
                .unwrap(),
            );
        }
        ir
    }

    #[test]
    fn resolved_configuration_geometry_survives_active_filtering() {
        let mut ir = configuration_bodies();
        let retained = retain_configuration_geometry(&ir);
        drop_inactive_configuration_bodies(&mut ir, &mut Report::default());
        assert_eq!(ir.geometry.bodies.len(), 1);
        assert_eq!(
            retained["Short"].geometry.bodies[0].id.as_str(),
            "test:model:body#A"
        );
        assert_eq!(
            retained["Tall"].geometry.bodies[1].id.as_str(),
            "test:model:body#B"
        );
        ir.model.configurations[1].bodies = None;
        assert!(!retain_configuration_geometry(&ir).contains_key("Tall"));
    }

    #[test]
    fn inactive_configuration_bodies_are_left_out_and_reported() {
        let mut ir = configuration_bodies();
        let mut report = Report::default();
        drop_inactive_configuration_bodies(&mut ir, &mut report);
        assert_eq!(ir.geometry.bodies.len(), 1);
        assert_eq!(ir.geometry.bodies[0].id.as_str(), "test:model:body#A");
        assert_eq!(ir.model.product_definitions[0].bodies.len(), 1);
        assert_eq!(
            ir.model.product_definitions[0].bodies[0],
            ir.geometry.bodies[0].id
        );
        assert_eq!(report.losses().len(), 1);
        let loss = &report.losses()[0];
        assert_eq!(loss.severity, Severity::Info);
        assert_eq!(loss.subject, "configurations");
        assert_eq!(
            loss.code.as_deref(),
            Some("dutchman/configuration.inactive-bodies-left-out")
        );
        assert_eq!(
            loss.detail,
            "1 body of other configurations left out; converted the saved configuration \"Short\""
        );
        drop_inactive_configuration_bodies(&mut ir, &mut report);
        assert_eq!(report.losses().len(), 1);
    }

    #[test]
    fn bodies_with_unknown_configuration_membership_are_kept() {
        let mut ir = configuration_bodies();
        ir.geometry.bodies.push(
            serde_json::from_value(serde_json::json!({"id": "test:model:body#C", "kind": "solid"}))
                .unwrap(),
        );
        drop_inactive_configuration_bodies(&mut ir, &mut Report::default());
        assert_eq!(ir.geometry.bodies.len(), 2);
        assert_eq!(ir.geometry.bodies[0].id.as_str(), "test:model:body#A");
        assert_eq!(ir.geometry.bodies[1].id.as_str(), "test:model:body#C");
    }

    #[test]
    fn active_configuration_bodies_are_kept_even_when_shared() {
        let mut ir = configuration_bodies();
        ir.model.configurations[1].bodies = ir.model.configurations[0].bodies.clone();
        let source = ir.clone();
        let mut report = Report::default();
        drop_inactive_configuration_bodies(&mut ir, &mut report);
        assert_eq!(ir, source);
        assert!(report.losses().is_empty());
    }

    #[test]
    fn unresolved_active_configuration_bodies_leave_every_body() {
        let mut ir = configuration_bodies();
        ir.model.configurations[0].bodies = None;
        let source = ir.clone();
        let mut report = Report::default();
        drop_inactive_configuration_bodies(&mut ir, &mut report);
        assert_eq!(ir, source);
        assert!(report.losses().is_empty());
    }

    #[test]
    fn two_active_configurations_leave_every_body() {
        let mut ir = configuration_bodies();
        ir.model.configurations[1].active = true;
        let source = ir.clone();
        let mut report = Report::default();
        drop_inactive_configuration_bodies(&mut ir, &mut report);
        assert_eq!(ir, source);
        assert!(report.losses().is_empty());
    }

    #[test]
    fn no_active_configuration_leaves_every_body() {
        let mut ir = configuration_bodies();
        ir.model.configurations[0].active = false;
        let source = ir.clone();
        let mut report = Report::default();
        drop_inactive_configuration_bodies(&mut ir, &mut report);
        assert_eq!(ir, source);
        assert!(report.losses().is_empty());
        ir.model.configurations.clear();
        let source = ir.clone();
        drop_inactive_configuration_bodies(&mut ir, &mut report);
        assert_eq!(ir, source);
        assert!(report.losses().is_empty());
    }

    #[test]
    fn geometry_alone_leaves_no_definition_naming_a_removed_sketch() {
        let mut model = cube();
        model.ir.model.product_definitions.push(
            serde_json::from_value(serde_json::json!({"id": "test:product:definition#0", "kind": "part", "bom_properties": {}, "bodies": [], "storage":{"kind":"embedded"}, "occurrences":[], "instance_bodies":[]}))
            .unwrap(),
        );
        model.ir.model.product_definitions[0].sketches =
            serde_json::from_value(serde_json::json!(["test:model:sketch#0"])).unwrap();
        geometry_only(&mut model.ir);
        assert!(model
            .ir
            .model
            .product_definitions
            .iter()
            .all(|definition| definition.sketches.is_empty()));
    }

    #[test]
    fn geometry_retry_names_the_loss_of_design_joints() {
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let geometry = ir.geometry.clone();
        let frame = serde_json::json!({"kind":"frame","inputs":[],"after":[],"resolved_in":{},
            "resolved":{"origin":{"x":0.0,"y":0.0,"z":0.0},
                "x_axis":[1.0,0.0,0.0],"y_axis":[0.0,1.0,0.0],"z_axis":[0.0,0.0,1.0]}});
        ir.design.features.push(serde_json::from_value(serde_json::json!({
            "id":"test:design:feature#joint", "definition":{"operation":{"kind":"joint","value":{
                "connectors":[frame,frame],"alignment":{"kind":"aligned"},"native_options":{},"source_settings":{},
                "kind":{"kind":"motion","value":{"motion":{"kind":"rigid"},"offset":{},"limits":[],"drives":[]}}
            }}}})).unwrap());
        let mut report = Report::default();
        validate_decoded(&mut ir, DecodeDepth::Geometry, &policy(), 0, &mut report).unwrap();
        assert!(ir.design.features.is_empty());
        assert_eq!(ir.geometry, geometry);
        assert!(report
            .losses()
            .iter()
            .any(|loss| loss.code.as_deref() == Some("dutchman/joints.geometry-fallback")));
    }

    #[test]
    fn decode_gate_accepts_only_history_geometry_failures() {
        for (history, final_model) in [(true, false), (false, true), (true, true)] {
            let mut ir = crate::test_history::cube();
            let move_point = |point: &mut cadmpeg_ir::topology::Point| {
                let mut wire = serde_json::to_value(&*point).unwrap();
                wire["position"] = serde_json::json!({"x": 100.0, "y": 100.0, "z": 100.0});
                *point = serde_json::from_value(wire).unwrap();
            };
            if history {
                move_point(
                    &mut ir.design.evaluations[0]
                        .content
                        .as_mut()
                        .unwrap()
                        .delta
                        .records
                        .points[0],
                );
            }
            if final_model {
                move_point(&mut ir.geometry.points[0]);
            }
            let geometry = ir.geometry.clone();
            let mut report = Report::default();
            let result = validate_decoded(&mut ir, DecodeDepth::Design, &policy(), 0, &mut report);
            assert_eq!(result.is_ok(), !final_model, "{result:?}");
            assert_eq!(ir.geometry, geometry);
            if final_model {
                assert!(report.losses().is_empty());
                assert_eq!(
                    ir.design
                        .evaluations
                        .iter()
                        .filter(|state| state.content.is_some())
                        .count(),
                    1
                );
            } else {
                assert!(ir
                    .design
                    .evaluations
                    .iter()
                    .all(|state| state.content.is_none()));
                assert_eq!(
                    report
                        .losses()
                        .iter()
                        .filter(|l| l.severity == Severity::Degraded)
                        .count(),
                    1
                );
            }
        }
    }

    #[test]
    fn a_rejected_auxiliary_tool_state_keeps_the_valid_recipe_and_geometry() {
        use cadmpeg_ir::design::refs::Evaluated;
        let mut ir = crate::test_history::cube();
        let original = ir.design.evaluations[0].clone();
        let mut tool = original.clone();
        tool.id =
            cadmpeg_ir::design::ids::EvaluationId::mint("test:design:evaluation#tool").unwrap();
        tool.of = Evaluated::Tool(ir.model.features[0].id.clone());
        ir.design.evaluations.push(tool);
        let geometry = ir.geometry.clone();
        let features = ir.design.features.clone();
        let mut report = Report::default();
        let result = validate_decoded(&mut ir, DecodeDepth::Design, &policy(), 0, &mut report);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(ir.design.evaluations, vec![original]);
        assert_eq!(ir.geometry, geometry);
        assert_eq!(ir.design.features, features);
        assert!(report
            .losses()
            .iter()
            .any(|loss| loss.code.as_deref() == Some("dutchman/history.tool-evaluation-omitted")));
    }

    /// A Fusion archive's root scope can list, as unproduced, the bodies of an inserted design
    /// that has no scope of its own. That listing alone once sent the whole archive to the
    /// geometry-only retry, so no part kept its feature history.
    #[test]
    fn an_unproduced_body_outside_the_scope_keeps_the_history() {
        use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
        use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
        let mut ir = crate::test_history::cube();
        let body = ir.geometry.bodies[0].id.clone();
        // The history's scope is a placed component's; the body belongs to the root
        // definition, which the scope does not span, yet the scope lists it as unproduced.
        let component = ProductDefinitionId::mint("test:model:component#history").unwrap();
        let placed = OccurrenceId::mint("test:model:occurrence#history").unwrap();
        ir.model.product_definitions[0]
            .occurrences
            .push(placed.clone());
        ir.model
            .product_definitions
            .push(ProductDefinition::new(component.clone(), Storage::Embedded));
        ir.model
            .product_definitions
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        ir.model.occurrences.push(Occurrence::new(
            placed,
            component.clone(),
            Some(cadmpeg_ir::transform::Transform::identity()),
        ));
        ir.model
            .occurrences
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        ir.design.scopes[0].definition = component.clone();
        ir.design.scopes[0].current[0].bodies.clear();
        ir.design.scopes[0].unproduced.insert(body.clone());
        for evaluation in &mut ir.design.evaluations {
            evaluation.scope = component.clone();
        }
        let arena = DecodeArena::new();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy(), 0).unwrap();
        let before = validate_neutral_for_decode(&ctx, &ir, Vec::new()).unwrap();
        ctx.finish_session().unwrap();
        assert!(
            before
                .findings
                .iter()
                .any(|finding| finding.rule.as_str() == UNOWNED_UNPRODUCED),
            "{:?}",
            before.findings
        );
        let features = ir.model.features.clone();
        let design = ir.design.features.clone();
        let mut report = Report::default();
        let result = validate_decoded(&mut ir, DecodeDepth::Design, &policy(), 0, &mut report);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(ir.model.features, features);
        assert_eq!(ir.design.features, design);
        assert!(ir.design.scopes[0].unproduced.is_empty());
        assert_eq!(ir.geometry.bodies[0].id, body);
        assert!(ir
            .model
            .product_definitions
            .iter()
            .any(|definition| definition.bodies.contains(&body)));
        assert!(report.losses().iter().any(|loss| {
            loss.code.as_deref() == Some("dutchman/history.unowned-unproduced-omitted")
        }));
        assert!(!report
            .losses()
            .iter()
            .any(|loss| loss.detail.contains("written alone")));
    }

    #[test]
    fn history_state_exception_is_scoped_and_counts_steps() {
        use cadmpeg_ir::report::check::{Check, Finding};
        for count in [1, 2] {
            for final_error in [false, true] {
                let mut ir = crate::test_history::cube();
                if count == 2 {
                    let mut body = ir.design.evaluations[0].clone();
                    body.id = cadmpeg_ir::design::ids::EvaluationId::mint(
                        "test:history-body:nest#second",
                    )
                    .unwrap();
                    body.of = cadmpeg_ir::design::refs::Evaluated::Tool(
                        cadmpeg_ir::features::FeatureId::mint("test:model:feature#second").unwrap(),
                    );
                    ir.design.evaluations.push(body);
                }
                let mut findings: Vec<_> = ir
                    .design
                    .evaluations
                    .iter()
                    .map(|body| Finding {
                        check: Check::Design,
                        rule: cadmpeg_ir::rule_name!(
                            "geometry_consistency.edge-curve-endpoints-miss-edge-vertex"
                        ),
                        severity: CadmpegSeverity::Error,
                        message: "synthetic geometric mismatch".into(),
                        entity: Some(body.id.as_str().to_owned()),
                        related: vec!["test:geometry:edge#0".to_owned()],
                    })
                    .collect();
                if final_error {
                    let mut finding = findings[0].clone();
                    finding.related.clear();
                    finding.entity = None;
                    findings.push(finding);
                }
                let mut report = Report::default();
                omit_inconsistent_history_states(&mut ir, &mut findings, &mut report);
                if final_error {
                    assert_eq!(
                        ir.design
                            .evaluations
                            .iter()
                            .filter(|state| state.content.is_some())
                            .count(),
                        count
                    );
                    assert!(report.losses().is_empty());
                    assert!(!findings.is_empty());
                } else {
                    assert!(ir
                        .design
                        .evaluations
                        .iter()
                        .all(|state| state.content.is_none()));
                    assert!(findings.is_empty());
                    assert_eq!(report.losses().len(), count);
                    assert!(report
                        .losses()
                        .iter()
                        .all(|loss| loss.severity == Severity::Degraded
                            && loss.detail.starts_with(&format!("{count} history steps'"))));
                }
            }
        }
    }

    #[test]
    fn geometry_errors_stop_without_discarding_history() {
        let mut model = cube();
        model
            .ir
            .geometry
            .bodies
            .push(model.ir.geometry.bodies[0].clone());
        let error = with_fallback(&mut model.ir, &mut Report::default(), &policy(), 0).unwrap_err();
        assert!(error.to_string().contains("retry was not needed"));
        assert_eq!(error.stage(), Stage::Project);
        let Error::Checks { facts, .. } = error else {
            panic!("expected checks")
        };
        assert!(!facts.retry);
        assert!(facts.findings.values().sum::<u64>() > 0);
    }

    #[test]
    fn mixed_findings_recheck_only_the_existing_geometry() {
        let mut model = cube();
        for ordinal in 0..2 {
            model.ir.model.parameters.push(
                serde_json::from_value(serde_json::json!({"id": format!("test:design:parameter#{ordinal}"), "ordinal": ordinal, "name": "PrivateParameter", "expression": "2 mm", "dependencies": [], "properties": {}}))
                .unwrap(),
            );
        }
        model
            .ir
            .geometry
            .bodies
            .push(model.ir.geometry.bodies[0].clone());
        let error = with_fallback(&mut model.ir, &mut Report::default(), &policy(), 0).unwrap_err();
        assert!(error.to_string().contains("checked as geometry alone"));
        assert!(error.to_string().contains("it still fails them"));
        assert!(model.ir.model.parameters.is_empty());
        let Error::Checks { facts, .. } = error else {
            panic!("expected checks")
        };
        assert!(!facts.retry);
    }

    #[test]
    fn structured_findings_classify_references_and_never_keep_private_text() {
        use cadmpeg_ir::report::check::{Check, Finding};
        let mut model = cube();
        model.ir.geometry.coedges[0].pcurves.clear();
        let curve_id = model.ir.geometry.curves[0].id.clone();
        model.ir.geometry.coedges[0].use_curve = Some(
            serde_json::from_value(serde_json::json!({
                "curve": curve_id, "parameter_range": [0.0, 1.0]
            }))
            .unwrap(),
        );
        let findings = vec![Finding {
            check: Check::ParameterDomain,
            rule: cadmpeg_ir::report::check::RuleName::from_static("eval.parameter-domain"),
            severity: CadmpegSeverity::Error,
            entity: Some(model.ir.geometry.coedges[0].id.to_string()),
            related: Vec::new(),
            message: "PrivateName 123.456 /private/design.f3z".into(),
        }];
        let facts = check_facts(&model.ir, &findings);
        assert!(!facts.retry);
        assert_eq!(facts.findings.get("parameter_domain"), Some(&1));
        assert_eq!(facts.curve_kinds.get("analytic"), Some(&1));
        model.ir.geometry.curves[0].geometry = serde_json::from_value(serde_json::json!({
            "kind": "procedural", "value": {"construction": "test:model:procedural_curve#0"}
        }))
        .unwrap();
        assert_eq!(
            check_facts(&model.ir, &findings)
                .curve_kinds
                .get("procedural"),
            Some(&1)
        );
        model.ir.geometry.curves[0].geometry = cadmpeg_ir::geometry::CurveGeometry::Solved(serde_json::from_value(serde_json::json!({
            "kind": "nurbs", "degree": 1, "knots": [0.0, 0.0, 1.0, 1.0],
            "poles": {"kind": "polynomial", "points": [{"x": 0.0, "y": 0.0, "z": 0.0}, {"x": 1.0, "y": 0.0, "z": 0.0}]},
            "periodic": false
        })).unwrap());
        assert_eq!(
            check_facts(&model.ir, &findings).curve_kinds.get("nurbs"),
            Some(&1)
        );
        assert!(!format!("{facts:?}").contains("PrivateName"));
        let mut warning = findings[0].clone();
        warning.severity = CadmpegSeverity::Warning;
        assert!(check_facts(&model.ir, &[warning]).findings.is_empty());
    }

    #[test]
    fn phase_events_close_on_refusal_and_member_boundaries() {
        use cadmpeg_codec_f3d::F3zMemberObserver;
        use std::sync::{Arc, Mutex};
        type Event = (&'static str, crate::MemberEvent, u64, u64);
        #[derive(Default)]
        struct Events(Mutex<Vec<Event>>);
        impl crate::MemberObserver for Events {
            fn member_event(
                &self,
                _: &str,
                _: crate::MemberEvent,
                _: u64,
                _: Option<&'static str>,
            ) {
            }
            fn phase_event(
                &self,
                phase: &'static str,
                event: crate::MemberEvent,
                ms: u64,
                bytes: u64,
            ) {
                self.0.lock().unwrap().push((phase, event, ms, bytes));
            }
        }
        let events = Arc::new(Events::default());
        let make = || Members {
            phase: std::cell::RefCell::new(Some(Phase::new(
                Some(events.clone()),
                "container_prepare",
                42,
            ))),
            step: Default::default(),
            bytes: 42,
            sink: events.clone(),
            started: Default::default(),
            compose: true,
        };
        drop(make()); // No member callback on a container refusal.
        let members = make();
        members.member_started("PrivateMember.f3d");
        members.member_finished("PrivateMember.f3d", Ok(()));
        drop(members);
        let events = events.0.lock().unwrap();
        assert_eq!(events.len(), 6);
        for pair in events.as_chunks::<2>().0 {
            assert_eq!(pair[0].0, pair[1].0);
            assert_eq!(pair[0].1, crate::MemberEvent::Start);
            assert_eq!(pair[1].1, crate::MemberEvent::Finish);
            assert_eq!(pair[1].3, 42);
        }
        assert_eq!(events[4].0, "container_compose");
    }

    #[test]
    fn member_observer_times_repeated_decodes_and_sends_categories_only() {
        use crate::{MemberEvent, MemberObserver};
        use cadmpeg_codec_f3d::F3zMemberObserver;
        use std::sync::{Arc, Mutex};
        type Event = (String, MemberEvent, u64, Option<&'static str>);
        #[derive(Default)]
        struct Events(Mutex<Vec<Event>>);
        impl MemberObserver for Events {
            fn member_event(
                &self,
                path: &str,
                event: MemberEvent,
                ms: u64,
                code: Option<&'static str>,
            ) {
                self.0.lock().unwrap().push((path.into(), event, ms, code));
            }
        }
        let events = Arc::new(Events::default());
        let observer = Members {
            phase: Default::default(),
            step: Default::default(),
            bytes: 100,
            sink: events.clone(),
            started: Default::default(),
            compose: true,
        };
        observer.member_started("ZebraWidget.f3d");
        std::thread::sleep(std::time::Duration::from_millis(2));
        observer.member_finished(
            "ZebraWidget.f3d",
            Err(&CodecError::Malformed("Secret decoder message".into())),
        );
        observer.member_started("ZebraWidget.f3d");
        observer.member_finished("ZebraWidget.f3d", Ok(()));
        let events = events.0.lock().unwrap();
        assert_eq!(events.len(), 4);
        assert_eq!(events[0].1, MemberEvent::Start);
        assert_eq!(events[1].1, MemberEvent::Fail);
        assert!(events[1].2 >= 2);
        assert_eq!(events[1].3, Some("malformed"));
        assert_eq!(events[2].1, MemberEvent::Start);
        assert_eq!(events[3].1, MemberEvent::Finish);
        assert_eq!(events[3].3, None);
        assert!(observer.started.borrow().is_empty());
    }

    /// A synthetic Fusion archive: copies of `generated_unit_cube.f3d` under made-up names,
    /// with cadmpeg's public F3Z recipe (a `Manifest.json` naming the root and an empty
    /// `DesignDescription.json`).
    fn archive(root: &str, members: &[(&str, &[u8])], method: zip::CompressionMethod) -> Vec<u8> {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default().compression_method(method);
        for (name, bytes) in members {
            zip.start_file(*name, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.start_file("Manifest.json", options).unwrap();
        zip.write_all(format!(r#"{{"root":"{root}"}}"#).as_bytes())
            .unwrap();
        zip.start_file("DesignDescription.json", options).unwrap();
        zip.write_all(b"{}").unwrap();
        zip.finish().unwrap().into_inner()
    }

    fn unit_cube() -> Vec<u8> {
        std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/generated_unit_cube.f3d"
        ))
        .unwrap()
    }

    /// The same model, report and source fidelity, or the same refusal.
    fn assert_same_read(
        serial: &Result<cadmpeg_ir::codec::DecodeResult, DecodeFailure>,
        parallel: &Result<cadmpeg_ir::codec::DecodeResult, DecodeFailure>,
    ) {
        match (serial, parallel) {
            (Ok(serial), Ok(parallel)) => {
                assert_eq!(
                    serde_json::to_vec(serial.ir()).unwrap(),
                    serde_json::to_vec(parallel.ir()).unwrap()
                );
                assert_eq!(
                    serde_json::to_vec(serial.report()).unwrap(),
                    serde_json::to_vec(parallel.report()).unwrap()
                );
                assert!(serial == parallel, "source fidelity differs");
            }
            (Err(serial), Err(parallel)) => assert_eq!(serial.to_string(), parallel.to_string()),
            _ => panic!("serial and parallel reads differ: {serial:?}, {parallel:?}"),
        }
    }

    #[test]
    fn parallel_archive_reading_matches_the_serial_read() {
        let cube = unit_cube();
        let other: &[u8] = b"not a Fusion design";
        let spares: [(&str, &[u8]); 4] = [
            ("Root.f3d", &cube),
            ("Spare A.f3d", &cube),
            ("Spare B.f3d", &cube),
            ("Unreadable.f3d", other),
        ];
        let archives = [
            (
                true,
                archive("Root.f3d", &spares, zip::CompressionMethod::Stored),
            ),
            (
                true,
                archive("Root.f3d", &spares, zip::CompressionMethod::Deflated),
            ),
            (
                false,
                archive("Unreadable.f3d", &spares, zip::CompressionMethod::Deflated),
            ),
        ];
        let options = DecodeOptions {
            depth: DecodeDepth::Design,
            policy: policy(),
            strictness: cadmpeg_ir::report::strictness::Strictness::default(),
        };
        for (reads, bytes) in &archives {
            let serial = cadmpeg_codec_f3d::F3dCodec.decode(&mut Cursor::new(bytes), &options);
            assert_eq!(serial.is_ok(), *reads, "{serial:?}");
            for workers in [1, 2, 4] {
                for _ in 0..2 {
                    let parallel = decode_archive_parallel(bytes, &options, Some(workers), None)
                        .expect("an archive session");
                    assert_same_read(&serial, &parallel);
                }
            }
        }
        // A single design is not an archive session; the serial read takes it.
        assert!(decode_archive_parallel(&cube, &options, Some(2), None).is_none());
    }

    #[test]
    fn parallel_archive_phases_stay_paired_with_one_composition() {
        use crate::{MemberEvent, MemberObserver};
        use std::sync::{Arc, Mutex};
        #[derive(Debug, Clone, PartialEq)]
        enum Event {
            Phase(&'static str, MemberEvent),
            Member(String, MemberEvent),
        }
        #[derive(Default)]
        struct Events(Mutex<Vec<Event>>);
        impl MemberObserver for Events {
            fn phase_event(&self, phase: &'static str, event: MemberEvent, _: u64, _: u64) {
                self.0.lock().unwrap().push(Event::Phase(phase, event));
            }
            fn member_event(
                &self,
                path: &str,
                event: MemberEvent,
                _: u64,
                _: Option<&'static str>,
            ) {
                self.0
                    .lock()
                    .unwrap()
                    .push(Event::Member(path.into(), event));
            }
        }
        let cube = unit_cube();
        let bytes = archive(
            "Root.f3d",
            &[
                ("Root.f3d", &cube),
                ("Spare A.f3d", &cube),
                ("Spare B.f3d", &cube),
            ],
            zip::CompressionMethod::Deflated,
        );
        let events = Arc::new(Events::default());
        let members = std::rc::Rc::new(Members {
            phase: std::cell::RefCell::new(Some(Phase::new(
                Some(events.clone()),
                "container_prepare",
                bytes.len() as u64,
            ))),
            step: Default::default(),
            bytes: bytes.len() as u64,
            sink: events.clone(),
            started: Default::default(),
            compose: true,
        });
        let options = DecodeOptions {
            depth: DecodeDepth::Design,
            policy: policy(),
            strictness: cadmpeg_ir::report::strictness::Strictness::default(),
        };
        let read = decode_archive_parallel(&bytes, &options, Some(3), Some(&members));
        assert!(matches!(read, Some(Ok(_))), "{read:?}");
        drop(members);
        let events = events.0.lock().unwrap();
        let position = |wanted: &Event| events.iter().position(|event| event == wanted).unwrap();
        let prepared = position(&Event::Phase("container_prepare", MemberEvent::Finish));
        let composing = position(&Event::Phase("container_compose", MemberEvent::Start));
        for name in ["Root.f3d", "Spare A.f3d", "Spare B.f3d"] {
            let start = position(&Event::Member(name.into(), MemberEvent::Start));
            let finish = position(&Event::Member(name.into(), MemberEvent::Finish));
            assert!(
                prepared < start && start < finish && finish < composing,
                "{events:?}"
            );
        }
        for phase in ["container_prepare", "container_compose"] {
            let count = |event| {
                events
                    .iter()
                    .filter(|seen| **seen == Event::Phase(phase, event))
                    .count()
            };
            assert_eq!(count(MemberEvent::Start), 1, "{events:?}");
            assert_eq!(count(MemberEvent::Finish), 1, "{events:?}");
        }
        assert_eq!(
            events.last(),
            Some(&Event::Phase("container_compose", MemberEvent::Finish))
        );
    }

    #[test]
    fn archive_workers_follow_designs_and_memory() {
        const GIB: u64 = 1 << 30;
        let cube = unit_cube();
        let other: &[u8] = b"not a Fusion design";
        let bytes = archive(
            "Root.f3d",
            &[
                ("Root.f3d", &cube),
                ("Spare.f3d", &cube),
                ("Unreadable.f3d", other),
            ],
            zip::CompressionMethod::Stored,
        );
        let arena = DecodeArena::new();
        let policy = policy();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let session = cadmpeg_codec_f3d::F3dCodec
            .open_archive(&ctx, root)
            .unwrap();
        let members = session.members();
        let cpus = std::thread::available_parallelism().map_or(1, usize::from);
        // At most two automatic workers, and never more than the readable designs.
        assert_eq!(
            archive_workers(members, Some(1), Some(64 * GIB)),
            cpus.min(2)
        );
        assert_eq!(archive_workers(members, Some(1), None), cpus.min(2));
        // A design too large to estimate, or too large for two peaks, reads serially.
        assert_eq!(archive_workers(members, None, Some(64 * GIB)), 1);
        assert_eq!(archive_workers(members, Some(GIB), Some(16 * GIB)), 1);
        assert_eq!(archive_workers(&members[..1], Some(1), Some(64 * GIB)), 1);
    }
}
