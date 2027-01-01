use std::fmt;
use std::sync::Arc;

use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::report::Severity as CadmpegSeverity;

use crate::assembly::part_losses::PartLosses;

/// How much a [`Loss`] matters to the person reading the converted design.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// Detail that has no effect on the geometry (a color, a note).
    Info,
    /// Something carried across in a degraded form (history flattened to a body).
    Degraded,
    /// Something dropped entirely (a body or feature that is missing from the output).
    Dropped,
}

impl From<CadmpegSeverity> for Severity {
    /// How a cadmpeg finding reads to someone looking at the converted design.
    fn from(severity: CadmpegSeverity) -> Self {
        match severity {
            CadmpegSeverity::Info => Severity::Info,
            CadmpegSeverity::Warning => Severity::Degraded,
            CadmpegSeverity::Error | CadmpegSeverity::Blocking => Severity::Dropped,
        }
    }
}

/// Where in a conversion a loss or a failure arose, so a report of it reaches the code that
/// can fix it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stage {
    /// The file itself, or how it was asked for: missing, too large, the wrong kind.
    Input,
    /// cadmpeg reading the file's bytes.
    Decode,
    /// cadmpeg turning what it read into its neutral model.
    Project,
    /// Dutchman mapping the neutral model onto SolidCraft's.
    Map,
    /// Writing the design: Dutchman's writer, and cadmpeg's STEP restatement within it.
    Write,
    /// SolidCraft opening or checking the written design.
    SolidCraft,
}

impl Stage {
    /// Its name in the reports.
    pub fn id(self) -> &'static str {
        match self {
            Stage::Input => "input",
            Stage::Decode => "decode",
            Stage::Project => "project",
            Stage::Map => "map",
            Stage::Write => "write",
            Stage::SolidCraft => "solidcraft",
        }
    }

    /// Every stage, in conversion order.
    pub const ALL: [Stage; 6] = [
        Stage::Input,
        Stage::Decode,
        Stage::Project,
        Stage::Map,
        Stage::Write,
        Stage::SolidCraft,
    ];
}

/// The cadmpeg loss-code words that say the source's bytes could not be read (a record
/// undecoded, unparsed, untyped or badly framed; a stream missing or unreadable), rather than
/// read and not carried into the neutral model (unprojected, unresolved, unbound, kept native,
/// capped).
const DECODE_WORDS: [&str; 11] = [
    "undecoded",
    "not-decoded",
    "unparsed",
    "untyped",
    "framing",
    "unreadable",
    "container-missing",
    "missing-geometry-stream",
    "not-transferred",
    "truncated",
    "malformed",
];

/// The stage of a cadmpeg loss reported while reading a file, from its code.
pub fn read_stage(code: &str) -> Stage {
    if DECODE_WORDS.iter().any(|word| code.contains(word)) {
        Stage::Decode
    } else {
        Stage::Project
    }
}

/// Stable, name-free categories for appearance assignments left out of the output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppearanceLoss {
    /// A redundant face color (retained assignments do not produce a loss).
    RedundantFace,
    /// A wire body or saved free edge.
    Wire,
    /// Face geometry could not supply an output pick.
    FacePickMissed,
    /// The assignment's target is absent from the decoded model.
    TargetAbsent,
    /// The target belongs to a body with no writable geometry.
    UnwritableBody,
    /// Any other appearance mapping gap.
    Other,
}

impl AppearanceLoss {
    /// Its stable report code, never derived from design contents.
    pub fn code(self) -> &'static str {
        match self {
            Self::RedundantFace => "dutchman/appearance.redundant-face",
            Self::Wire => "dutchman/appearance.wire",
            Self::FacePickMissed => "dutchman/appearance.face-pick-missed",
            Self::TargetAbsent => "dutchman/appearance.target-absent",
            Self::UnwritableBody => "dutchman/appearance.unwritable-body",
            Self::Other => "dutchman/appearance.other",
        }
    }
}

/// A feature the source program already flagged as failed in the file itself, before
/// Dutchman read it. These are kept apart from [`Loss`]es, which are Dutchman's own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceError {
    /// The object's internal name in the source document.
    pub name: String,
    /// The name its program shows for it (the label); the internal name when it has none.
    pub label: String,
    /// The program's own message, when it saved one.
    pub message: Option<String>,
}

/// One thing that did not survive the conversion intact.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loss {
    /// How much it matters.
    pub severity: Severity,
    /// What was affected, in the source's terms (for example `feature "Extrusion3"`), or the
    /// loss code when cadmpeg reported it.
    pub subject: String,
    /// A stable cadmpeg or Dutchman loss code, when available.
    pub code: Option<String>,
    /// What happened to it.
    pub detail: String,
    /// Where in the conversion it arose.
    pub stage: Stage,
}

impl Loss {
    /// The project whose code the loss arose in, when it is not Dutchman's own: `cadmpeg` for
    /// what cadmpeg reported, `solidcraft` for what SolidCraft found.
    pub fn upstream(&self) -> Option<&'static str> {
        match self.stage {
            Stage::Decode | Stage::Project => Some("cadmpeg"),
            Stage::Write if self.code.is_some() => Some("cadmpeg"),
            Stage::SolidCraft => Some("solidcraft"),
            _ => None,
        }
    }
}

impl Loss {
    /// What kind of loss this is, in plain words, the same for every loss of its kind: a heading
    /// a front end can group losses under ("Parts of the file kept as-is"), with each loss's code
    /// and detail kept for whoever reports it. It names the part of the design the loss is about,
    /// from its code's area (`f3d/sketch.…` is about sketches) or else its subject's first word,
    /// and what happened to it, from its severity.
    pub fn title(&self) -> String {
        let area = match self.code.as_deref() {
            Some(code) => code
                .split_once('/')
                .map_or(code, |(_, rest)| rest)
                .split('.')
                .next()
                .unwrap_or_default(),
            None => self
                .subject
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                .next()
                .unwrap_or_default(),
        };
        let noun = area_noun(&area.to_ascii_lowercase(), self.stage);
        let kept = self.code.as_deref().is_some_and(|code| {
            ["retained", "kept", "native", "preserved", "opaque"]
                .iter()
                .any(|word| code.contains(word))
        });
        // Records kept unread are kept as they were, whatever their severity says about it.
        let title = match self.severity {
            Severity::Dropped => format!("{noun} left out"),
            _ if kept => format!("{noun} kept as-is"),
            Severity::Degraded => format!("{noun} carried over with changes"),
            Severity::Info => format!("Notes about {noun}"),
        };
        let mut chars = title.chars();
        chars.next().map_or_else(String::new, |first| {
            first.to_uppercase().chain(chars).collect()
        })
    }
}

/// The part of a design a loss code's area (or a loss subject's first word) is about, as a plain
/// noun phrase.
fn area_noun(area: &str, stage: Stage) -> &'static str {
    match area {
        "feature" | "features" | "history" => "features",
        "sketch" | "sketches" | "section" | "curve-expression" => "sketches",
        "geometry" | "carrier" | "curve" | "pcurve" | "curve-on-surface" | "exact" | "brep"
        | "tspline" | "cage" | "morph" | "surface" | "shape" => "shapes",
        "topology" | "body" | "bodies" | "body-reference" | "body-recipe" | "edge" | "vertex"
        | "polyedge" | "entity" | "element-map" | "face" => "bodies, faces, and edges",
        "assembly" | "occurrence" | "product" | "placement" | "part" | "parts" | "component"
        | "scope" | "graph" => "assembly structure",
        "xref" | "reference" => "links to other files",
        "joint" | "joints" => "joints",
        "parameter" | "parameters" | "config" | "configuration" | "expression" => {
            "parameters and configurations"
        }
        "pmi" | "annotation" | "dimension" | "drawing" | "drawings" | "detail" | "hatch" => {
            "annotations and drawings"
        }
        "appearance" | "material" | "presentation" | "scene" | "layer" | "viewport" | "colour"
        | "color" => "appearances",
        "metadata" | "attributes" | "attribute" | "property-set" | "global" | "object"
        | "asset" | "header" => "properties",
        "tessellation" | "mesh" => "display meshes",
        "work-plane" | "plane" | "datum" => "construction planes and axes",
        "source" | "container" | "structure" | "parse" | "decode" | "directory" | "framing"
        | "native" | "legacy" | "card" | "validation" => "parts of the file",
        "design" => "design details",
        "tool" | "tools" => "tools",
        "writer" | "export" | "target" => "details of the converted design",
        _ => match stage {
            Stage::Input | Stage::Decode => "parts of the file",
            Stage::Project | Stage::Map => "design details",
            Stage::Write | Stage::SolidCraft => "details of the converted design",
        },
    }
}

impl fmt::Display for Loss {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self.severity {
            Severity::Info => "Info",
            Severity::Degraded => "Degraded",
            Severity::Dropped => "Dropped",
        };
        write!(f, "{label}: {}: {}", self.subject, self.detail)
    }
}

/// One file a board was built from: a path relative to the project root (`/` separators, `..`
/// where the file lies outside it) and the SHA-256 the module took of its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardInput {
    pub path: String,
    pub sha256: String,
}

/// The most names one report records: enough for any real design, bounded for a hostile one.
const MAX_NAMES: usize = 100_000;

/// What a SketchUp file holds, as `dutchman inspect` lists it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SketchUpContents {
    /// The unit the file shows lengths in, in words, when it was read.
    pub unit: Option<&'static str>,
    /// The components and groups that are placed, one for each size a component is placed at.
    pub parts: usize,
    /// How often they are placed, those inside each placed copy of another one included.
    pub placements: usize,
    /// Bodies whose faces close, counted once for each part.
    pub closed_bodies: usize,
    /// Bodies whose faces do not close, counted the same way.
    pub open_bodies: usize,
    /// Drawn lines that no face uses, counted the same way. Edges that join end to end are one.
    pub drawn_lines: usize,
}

/// The one part chosen from a design, and what was reported until then.
#[derive(Clone, Debug)]
struct Chosen {
    /// The losses until then that are about the part or one below it.
    own: Vec<Loss>,
    /// How many there were in all.
    until: usize,
    /// All of them, by the part of the whole design they are about.
    sorted: Arc<PartLosses>,
}

/// Everything a conversion could not carry across. A conversion that returns a report
/// succeeded; the report says how faithfully.
#[derive(Clone, Debug, Default)]
pub struct Report {
    /// The writer was asked for no history (`--import-only`): a history the decoder left out
    /// is then not a stop.
    history_not_asked: bool,
    /// The reader was asked to work sketches and extrusions out from the shape of a file that
    /// holds no history.
    worked_out_history: bool,
    /// Part files an assembly places that were not there to read, where no other record of
    /// the assembly says so: its placement was kept empty.
    missing_parts: std::collections::BTreeSet<String>,
    /// What to tell the person about the result, when it is not a failure and not a loss: a
    /// part that holds only sketches.
    result_note: Option<String>,
    /// Bodies mode used by the electronics module; absent when unsupported or not a board.
    pub board_bodies: Option<String>,
    pub board_summary: Option<String>,
    /// Validated, bounded electronics module model provenance.
    pub board_model_details: Option<serde_json::Map<String, serde_json::Value>>,
    pub board_mask: Option<String>,
    pub board_variant: Option<String>,
    pub board_variants: Vec<String>,
    /// Files a board was built from, as the module's manifest lists them (`source_inputs`);
    /// empty when the module reports none.
    pub board_source_inputs: Vec<BoardInput>,
    /// Whether `board_source_inputs` leaves out files the manifest listed (over the cap, or
    /// not a usable entry).
    pub board_source_inputs_incomplete: bool,
    /// The version of the program that saved the input file, as `major.minor.revision`.
    source_version: Option<String>,
    /// What the input holds, when it is a SketchUp file.
    sketchup: Option<SketchUpContents>,
    threads: Option<(usize, usize)>,
    part_positions: Option<(crate::PartPositions, crate::PartPositionCounts)>,
    placement_assumptions: Vec<(String, crate::PlacementAssumption)>,
    history_check_skipped: Option<(u64, u64)>,
    verification_tolerances: Option<serde_json::Value>,
    verification_checks: Vec<serde_json::Value>,
    /// The commands of features SolidCraft refused on its verified replay, in the order it
    /// refused them; only `--write-replay` reads them, they are not part of the report.
    refused_commands: Vec<serde_json::Value>,
    losses: Vec<Loss>,
    chosen: Option<Chosen>,
    source_errors: Vec<SourceError>,
    source_error_total: u64,
    outcome: Option<Outcome>,
    parts: Vec<PartHistory>,
    completeness: Option<Completeness>,
    /// Parts whose written geometry lacks something the source has, one entry per part.
    missing_geometry: Vec<MissingGeometry>,
    /// STEP writer evidence, scoped to its source part. Kept through opening checks and report
    /// appends; not serialized, and not replaced by a later missing-geometry verdict.
    step_face_losses: Vec<(MissingGeometry, Vec<LossNote>)>,
    /// Bodies whose edges lie off their faces; see [`Report::record_edge_gaps`].
    pub(crate) edge_gaps: Vec<crate::EdgeGap>,
    /// Steps SolidCraft can't rebuild; see [`Report::record_failed_steps`].
    pub(crate) failed_steps: Vec<crate::FailedStep>,
    /// Bodies that are not the original ones; see [`Report::record_wrong_bodies`].
    pub(crate) wrong_bodies: Vec<String>,
    /// Parts that do not stand where the file says; see [`Report::record_misplaced_parts`].
    pub(crate) misplaced_parts: Vec<String>,
    /// See [`Report::record_opens_empty`].
    pub(crate) opens_empty: bool,
    /// See [`Report::record_no_solid`].
    pub(crate) no_solid: Vec<crate::NoSolidCause>,
    /// What a script says that the design does not have; see
    /// [`Report::record_script_differences`].
    pub(crate) script_differences: Vec<String>,
    /// What the last check didn't reach; see [`Report::record_unchecked_steps`].
    pub(crate) unchecked_steps: Option<crate::UncheckedSteps>,
    /// Source sheet bodies written beside solids, once per part.
    open_surfaces: Vec<OpenSurfaces>,
    /// The check the writer gave, before anything missing made it partial.
    written_check: Option<Check>,
    joints: std::collections::BTreeMap<String, u64>,
    names: std::collections::BTreeSet<String>,
    /// Linked components the source file places but doesn't contain: how many, and why the
    /// design can't be verified complete.
    missing_links: Option<(u64, String)>,
    missing_link_names: Vec<String>,
    missing_link_designs: Vec<(String, u64)>,
    missing_link_design_count: usize,
    up_axis: Option<crate::UpAxisReport>,
    /// What the decoder said about the role of the file's bodies, for a file that another one
    /// copies a body from. It is about that one file, so no other report takes it over.
    pub(crate) body_roles: BodyRoles,
    /// The measures of display meshes that were released after reading, for the writer's check
    /// of the converted shape. They are not part of the report.
    released_meshes: Vec<crate::source_shape::ReleasedMesh>,
}

/// Which bodies of a file its decoder marked as construction geometry. CADIR has no field for
/// it, and whether a body is shown is a different fact: a hidden body can be the design.
#[derive(Clone, Debug, Default)]
pub(crate) struct BodyRoles {
    /// The bodies marked, by CADIR id.
    pub(crate) construction: std::collections::BTreeSet<String>,
    /// How many marks name no one body.
    pub(crate) unmatched: usize,
}

/// How much of an assembly was placed: every placement its file and its placed sub-assemblies'
/// files record, each sub-assembly counted as often as it is placed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Completeness {
    /// Placements with geometry, including assembly holders of child placements.
    pub placed: u64,
    /// Placements of leaf parts with no bodies. These retain their component and joints.
    pub placed_empty: u64,
    /// Unproven occurrence positions, by part name, including dependent children.
    pub unplaced: std::collections::BTreeMap<String, u64>,
    /// The placements left out, by the file each places and why, most first.
    pub left_out: Vec<LeftOutGroup>,
}

/// Placements of one file left out for one reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftOutGroup {
    /// The file they place, by name, when they name one.
    pub file: Option<String>,
    /// The part's name when no separate file can be supplied for these placements.
    pub part_without_file: Option<String>,
    /// Why they are left out.
    pub reason: String,
    /// The stage they were lost at.
    pub stage: Stage,
    /// How many there are.
    pub count: u64,
}

impl Completeness {
    /// Parts whose placements name no separate file, grouped across repeated placements.
    pub fn parts_without_files(&self) -> std::collections::BTreeMap<String, u64> {
        let mut parts = std::collections::BTreeMap::<String, u64>::new();
        for group in &self.left_out {
            if let Some(name) = &group.part_without_file {
                let count = parts.entry(name.clone()).or_default();
                *count = count.saturating_add(group.count);
            }
        }
        parts
    }

    /// Shared explanation for placements that cannot be recovered by supplying a file.
    pub fn parts_without_files_message(&self) -> Option<String> {
        const NAMED: usize = 3;
        let parts = self.parts_without_files();
        if parts.is_empty() {
            return None;
        }
        let mut shown: Vec<String> = parts
            .iter()
            .take(NAMED)
            .map(|(name, count)| {
                format!(
                    "{name} ({count} placement{})",
                    if *count == 1 { "" } else { "s" }
                )
            })
            .collect();
        if parts.len() > shown.len() {
            shown.push(format!("{} more", parts.len().saturating_sub(shown.len())));
        }
        let mut message = format!(
            "The assembly is missing {} part{} without a separate file: {}. Reading parts saved inside an assembly is not supported yet.",
            parts.len(),
            if parts.len() == 1 { "" } else { "s" },
            crate::join_list(&shown, crate::Conjunction::And),
        );
        let files: std::collections::BTreeSet<&str> = self
            .left_out
            .iter()
            .filter(|group| group.stage == Stage::Input && group.part_without_file.is_none())
            .filter_map(|group| group.file.as_deref())
            .collect();
        if !files.is_empty() {
            let mut shown: Vec<String> =
                files.iter().take(NAMED).map(|s| (*s).to_owned()).collect();
            if files.len() > shown.len() {
                shown.push(format!("{} more", files.len().saturating_sub(shown.len())));
            }
            message.push_str(&format!(
                " The assembly also needs {} part file{}: {}. Supply the referenced files beside the assembly or in the project folder.",
                files.len(),
                if files.len() == 1 { "" } else { "s" },
                crate::join_list(&shown, crate::Conjunction::And),
            ));
        }
        Some(message)
    }

    /// Shared text headline using the report's disjoint placement counts.
    pub fn summary_headline(placed: u64, placements: u64, empty: u64) -> String {
        if placed == placements && empty == 0 {
            return format!("assembly: all {placements} placements placed");
        }
        let mut summary = format!("assembly: {placed} of {placements} placements placed");
        if empty > 0 {
            summary.push_str(&format!("; {empty} placed empty"));
        }
        let omitted = placements.saturating_sub(placed).saturating_sub(empty);
        if omitted > 0 {
            summary.push_str(&format!("; {omitted} left out:"));
        }
        summary
    }

    /// Every placement recorded, placed or not.
    pub fn placements(&self) -> u64 {
        self.left_out.iter().fold(
            self.placed
                .saturating_add(self.placed_empty)
                .saturating_add(self.unplaced_count()),
            |total, group| total.saturating_add(group.count),
        )
    }

    /// How many positions could not be read.
    pub fn unplaced_count(&self) -> u64 {
        self.unplaced
            .values()
            .fold(0u64, |n, count| n.saturating_add(*count))
    }

    /// Why a copy that its assembly pattern doesn't list is left out.
    pub const EXCLUDED_COPY: &'static str =
        "the file stores this copy of a pattern, and the pattern does not list it";

    /// How many pattern copies are left out for [`Self::EXCLUDED_COPY`].
    fn excluded_copies(&self) -> u64 {
        self.left_out
            .iter()
            .filter(|group| group.reason == Self::EXCLUDED_COPY)
            .fold(0u64, |total, group| total.saturating_add(group.count))
    }

    /// Plain explanation of `count` pattern copies left out for [`Self::EXCLUDED_COPY`].
    pub fn excluded_copies_message(count: u64) -> Option<String> {
        match count {
            0 => None,
            1 => Some(
                "1 pattern copy is left out because its pattern does not list it; compare the \
                 assembly with the original."
                    .into(),
            ),
            n => Some(format!(
                "{n} pattern copies are left out because their patterns do not list them; \
                 compare the assembly with the original."
            )),
        }
    }

    /// Plain explanation of unreadable positions, when present.
    pub fn unplaced_message(&self) -> Option<String> {
        match self.unplaced_count() {
            0 => None,
            1 => Some(
                "1 part couldn't be placed (its position in the archive couldn't be read).".into(),
            ),
            n => Some(format!(
                "{n} parts couldn't be placed (their position in the archive couldn't be read)."
            )),
        }
    }

    /// How many placements were left out.
    pub fn left_out_count(&self) -> u64 {
        self.left_out
            .iter()
            .fold(0u64, |total, group| total.saturating_add(group.count))
    }

    /// Whether every placement has geometry or holds child placements.
    pub fn is_complete(&self) -> bool {
        self.placed_empty == 0 && self.left_out.is_empty() && self.unplaced.is_empty()
    }
}

/// The sides of a box, in thousandths of a millimeter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size([u64; 3]);

impl Size {
    /// The size with these sides in millimeters.
    pub fn from_mm(sides: [f64; 3]) -> Self {
        // A side is finite and not negative; anything else becomes 0 in the cast.
        Self(sides.map(|side| (side * 1000.0).round() as u64))
    }

    /// The sides in millimeters.
    pub fn mm(&self) -> [f64; 3] {
        self.0.map(|side| side as f64 / 1000.0)
    }
}

impl std::fmt::Display for Size {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [x, y, z] = self.mm();
        write!(out, "{x:.1} × {y:.1} × {z:.1} mm")
    }
}

/// An area, in thousandths of a square millimeter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area(u64);

impl Area {
    /// The area with this many square millimeters.
    pub fn from_mm2(area: f64) -> Self {
        Self((area * 1000.0).round() as u64)
    }

    /// The area in square millimeters.
    pub fn mm2(&self) -> f64 {
        self.0 as f64 / 1000.0
    }
}

impl std::fmt::Display for Area {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "{:.1} mm²", self.mm2())
    }
}

/// The size of the mesh a file keeps to draw a part, beside the smaller part that was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreviewSize {
    /// The size of the mesh.
    pub preview: Size,
    /// The size of the result.
    pub written: Size,
}

/// The area of the mesh a file keeps to draw a part, beside the smaller area that was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreviewArea {
    /// The area of the mesh.
    pub preview: Area,
    /// The area of the result.
    pub written: Area,
    /// The area the file states for the part, when it agrees with the mesh.
    pub stated: Option<Area>,
}

/// Source sheet bodies written beside at least one source solid. This is an observation,
/// not a geometry loss, and says nothing about whether the surfaces were intentional.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenSurfaces {
    /// The part's name, independent of how often an assembly places it.
    pub part: String,
    /// Source body names, or their stable body identities when unnamed.
    pub names: Vec<String>,
}

impl OpenSurfaces {
    /// Stable informational code, distinct from `geometry/solid-written-open`.
    pub const CODE: &'static str = "geometry/source-open-surfaces";

    /// What the person opening the design needs to know.
    pub fn message(&self) -> String {
        let n = self.names.len();
        let names: Vec<String> = self
            .names
            .iter()
            .map(|name| format!("\"{name}\""))
            .collect();
        format!(
            "{n} open surface{} {} written beside the solid geometry of part \"{}\": {} (marked as sheets in the source).",
            if n == 1 { "" } else { "s" },
            if n == 1 { "is" } else { "are" },
            self.part,
            crate::join_list(&names, crate::Conjunction::And),
        )
    }
}

/// What a written part lacks of the source's geometry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MissingGeometry {
    /// The body's name when the part is one body, and the part's name otherwise.
    pub name: String,
    /// Source faces that the result does not show, the unread ones included.
    pub faces_missing: u64,
    /// Every face the source holds.
    pub faces: u64,
    /// Edges whose curve could not be read, when nothing checked the result.
    pub edges_unread: u64,
    /// Source solids that open as open surfaces.
    pub open_solids: u64,
    /// Source solids that open closed, but without a valid volume.
    pub no_volume: u64,
    /// The mesh the file keeps for the screen is clearly larger than the result, and nothing
    /// else here says what is missing.
    pub preview_size: Option<PreviewSize>,
    /// That mesh has clearly more area than the result, and nothing else says what is missing.
    pub preview_area: Option<PreviewArea>,
    /// Source solids in the part.
    pub solids: u64,
    /// Source bodies that the result does not show.
    pub bodies_missing: u64,
    /// Source bodies in the part.
    pub bodies: u64,
    /// The reader could rebuild only the first feature of the part and gave its stored faces up,
    /// so what the later features change is missing, and nobody knows how many faces that is.
    pub first_feature_only: bool,
    /// SolidCraft did not open the result, so only what was read is known.
    pub unchecked: bool,
    /// The solids that are there with every face, but whose volume is not the source's.
    pub volumes: Vec<VolumeDifference>,
    /// Its ball faces, when one may cover the wrong side and the source does not confirm it.
    pub balls: Option<crate::UnconfirmedBalls>,
    /// The missing bodies that SolidCraft named, at most as many as are missing.
    pub missing_bodies: Vec<MissingBody>,
    /// The part's own file, when it is known: parts that share a name differ by it.
    pub source_file: Option<String>,
    /// The part's name before a file or package prefix was put before [`Self::name`].
    pub unprefixed: Option<String>,
    /// The source shows another object here, once or as several copies, and none of it is in
    /// the design.
    pub missing_copies: Option<MissingCopies>,
    /// The part is flexible: the assembly gives it a shape that its own file does not have, and
    /// it has the shape of that file.
    pub flexible_part: bool,
    /// The part's file does not say which of its bodies are the part's own, and which a Smart
    /// Feature only refers to or another configuration has, so all of them are there.
    pub own_bodies_unknown: bool,
    /// A SolidWorks assembly with parts holds this many bodies itself. They can be its parts with
    /// a cut or hole made in the assembly, and the whole parts are there too.
    pub assembly_bodies: u64,
    /// This many parts that a Fusion design no longer has can still be there: its timeline removes
    /// them, or the step that inserts them is rolled back.
    pub removed_parts: u64,
    /// The assembly places this configuration of the part, and the shape is another
    /// configuration's: the file's shape for this one could not be told.
    pub configuration_not_found: Option<String>,
    /// With [`Self::missing_copies`] or [`Self::flexible_part`]: the component definitions
    /// (CADIR product definition ids) it belongs to. Empty when it is in none, and for what a linked file lacks.
    pub held_in: Vec<String>,
}

/// The loss code for a shown object without the shape it shows.
pub(crate) const SHAPE_MISSING: &str = "freecad/shown-shape-missing";

/// Copies of another object that the source shows and the design does not have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MissingCopies {
    /// The copies are an array's, not a single link's.
    pub array: bool,
    /// How many there are, when the source says.
    pub count: Option<u64>,
}

impl MissingCopies {
    /// The value in the JSON report.
    pub fn kind(self) -> &'static str {
        if self.array {
            "array"
        } else {
            "link"
        }
    }

    /// The clause for the object called `name`, in quotes where it has a name.
    fn words(self, name: &str) -> String {
        match (self.array, self.count) {
            (true, Some(1)) => format!(
                "the shape of {name} is missing: it is an array of 1 copy, and arrays like this \
                 are not supported yet"
            ),
            (true, Some(count)) => format!(
                "the shape of {name} is missing: it is an array of {count} copies, and arrays \
                 like this are not supported yet"
            ),
            (true, None) => format!(
                "the shape of {name} is missing: it is an array, and arrays like this are not \
                 supported yet"
            ),
            (false, _) => format!(
                "the shape of {name} is missing: it is a link to another object, and links like \
                 this are not supported yet"
            ),
        }
    }
}

/// A body of the source that SolidCraft did not import.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingBody {
    pub name: String,
    /// Why, when SolidCraft says so in words that are known here.
    pub reason: Option<MissingReason>,
}

/// Why SolidCraft did not import a body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MissingReason {
    FacesDoNotFit,
    NotClosed,
}

impl MissingReason {
    /// The value in the JSON report.
    pub fn id(self) -> &'static str {
        match self {
            Self::FacesDoNotFit => "faces_do_not_fit",
            Self::NotClosed => "solid_not_closed",
        }
    }

    fn words(self) -> &'static str {
        match self {
            Self::FacesDoNotFit => "its faces don't fit together",
            Self::NotClosed => "it isn't closed",
        }
    }
}

/// The most missing bodies that a message names one by one.
const NAMED_BODIES: usize = 3;

/// The most solids with another volume that a message names one by one.
const NAMED_VOLUMES: usize = 3;

/// A solid whose volume in the result clearly differs from what the source gives for it.
#[derive(Clone, Debug, PartialEq)]
pub struct VolumeDifference {
    /// The solid's name, when it has one of its own.
    pub body: Option<String>,
    /// Its volume in the result, in cubic millimeters.
    pub written: f64,
    /// Its volume by the source, in cubic millimeters.
    pub source: f64,
    /// Where the source gives it.
    pub from: crate::ShapeSource,
}

/// Both volumes are finite: only measured numbers are compared.
impl Eq for VolumeDifference {}

impl VolumeDifference {
    /// The sentence for a solid of the part called `part`, in quotes where it has a name.
    pub fn words(&self, part: &str) -> String {
        let name = match &self.body {
            Some(body) if !body.trim().is_empty() && format!("\"{body}\"") != part => {
                format!("\"{body}\" in {part}")
            }
            _ => part.to_owned(),
        };
        // Small solids need more places to tell the two apart.
        let places = if self.written.min(self.source) < 1.0 {
            6
        } else {
            3
        };
        format!(
            "{name} has a volume of {:.places$} mm³, but {} gives {:.places$} mm³, so its shape \
             may be wrong",
            self.written,
            self.from.words(),
            self.source,
        )
    }
}

impl MissingGeometry {
    /// Whether the part is complete.
    pub fn is_none(&self) -> bool {
        self.faces_missing == 0
            && self.edges_unread == 0
            && self.open_solids == 0
            && self.no_volume == 0
            && self.preview_size.is_none()
            && self.preview_area.is_none()
            && self.bodies_missing == 0
            && self.volumes.is_empty()
            && self.balls.is_none()
            && self.missing_copies.is_none()
            && !self.flexible_part
            && !self.own_bodies_unknown
            && self.assembly_bodies == 0
            && self.removed_parts == 0
            && self.configuration_not_found.is_none()
            && !self.first_feature_only
    }

    /// Whether both describe the same part of the design, with or without a prefix before
    /// its name.
    pub fn same_part(&self, other: &Self) -> bool {
        let same_file = match (&self.source_file, &other.source_file) {
            (Some(one), Some(another)) => one == another,
            _ => true,
        };
        // An empty part that opens as it was written says nothing of the copies it lacks, and
        // one with the shape of its file says nothing of the shape it has in the assembly.
        same_file
            && self.missing_copies.is_some() == other.missing_copies.is_some()
            && self.flexible_part == other.flexible_part
            && self.own_bodies_unknown == other.own_bodies_unknown
            && self.assembly_bodies == other.assembly_bodies
            && self.removed_parts == other.removed_parts
            && self.configuration_not_found == other.configuration_not_found
            && (self.own_name(), self.faces, self.solids, self.bodies)
                == (other.own_name(), other.faces, other.solids, other.bodies)
    }

    fn own_name(&self) -> &str {
        self.unprefixed.as_deref().unwrap_or(&self.name)
    }

    /// The missing bodies by name, or nothing when none is known.
    fn named_bodies(&self) -> String {
        let mut named: Vec<String> = self
            .missing_bodies
            .iter()
            .take(NAMED_BODIES)
            .map(|body| match body.reason {
                Some(reason) => format!("\"{}\" ({})", body.name, reason.words()),
                None => format!("\"{}\"", body.name),
            })
            .collect();
        if named.is_empty() {
            return String::new();
        }
        let more = usize::try_from(self.bodies_missing)
            .unwrap_or(usize::MAX)
            .saturating_sub(named.len());
        if more > 0 {
            named.push(format!("{more} more"));
        }
        let last = named.pop().unwrap_or_default();
        match named.len() {
            0 => format!(": {last}"),
            1 => format!(": {} and {last}", named.join("")),
            _ => format!(": {}, and {last}", named.join(", ")),
        }
    }

    /// Says what is missing, for the person who converted the file.
    pub fn message(&self) -> String {
        let name = if self.name.trim().is_empty() {
            "the part".to_owned()
        } else {
            format!("\"{}\"", self.name)
        };
        let are = |n: u64| if n == 1 { "is" } else { "are" };
        // The part is named once, in the first clause.
        let mut said: Vec<String> = Vec::new();
        said.extend(self.missing_copies.map(|copies| copies.words(&name)));
        if self.flexible_part {
            said.push(if self.name.trim().is_empty() {
                "a part of the assembly is flexible and has the shape of its own file here, not \
                 the shape the assembly gives it"
                    .to_owned()
            } else {
                format!(
                    "{name} is a flexible part and has the shape of its own file here, not the \
                     shape the assembly gives it"
                )
            });
        }
        if self.own_bodies_unknown {
            said.push(format!(
                "the file does not say which of its bodies belong to {name}, so all of them are \
                 here"
            ));
        }
        if self.removed_parts > 0 {
            let whose = if self.name.trim().is_empty() {
                "the design"
            } else {
                name.as_str()
            };
            said.push(match self.removed_parts {
                1 => format!("1 part that {whose} no longer has can still be here"),
                count => {
                    format!("{count} parts that {whose} no longer has can still be here")
                }
            });
        }
        if let Some(configuration) = &self.configuration_not_found {
            said.push(format!(
                "the assembly places the configuration \"{configuration}\" of {name}, which could \
                 not be read, so the part can have the wrong size or shape"
            ));
        }
        if self.assembly_bodies > 0 {
            let whose = if self.name.trim().is_empty() {
                "the assembly".to_owned()
            } else {
                format!("the assembly {name}")
            };
            said.push(match self.assembly_bodies {
                1 => format!(
                    "{whose} holds 1 body itself, which can be a part that is cut in the assembly; \
                     the part without the cut is then here too"
                ),
                count => format!(
                    "{whose} holds {count} bodies itself, which can be parts that are cut in the \
                     assembly; the parts without the cut are then here too"
                ),
            });
        }
        if self.bodies_missing > 0 {
            let which = self.named_bodies();
            said.push(if self.bodies == 0 {
                format!("a body is missing from {name}{which}")
            } else {
                format!(
                    "{} of {} bodies {} missing from {name}{which}",
                    self.bodies_missing,
                    self.bodies,
                    are(self.bodies_missing)
                )
            });
        }
        if self.faces_missing > 0 {
            let from = if said.is_empty() {
                format!(" from {name}")
            } else {
                String::new()
            };
            said.push(format!(
                "{} of {} faces {} missing{from}",
                self.faces_missing,
                self.faces,
                are(self.faces_missing)
            ));
        }
        if self.edges_unread > 0 {
            let of = if said.is_empty() {
                format!(" of {name}")
            } else {
                String::new()
            };
            let (edges, curves) = if self.edges_unread == 1 {
                ("edge", "its curve")
            } else {
                ("edges", "their curves")
            };
            said.push(format!(
                "{} {edges}{of} {} incomplete: we can't read {curves} yet",
                self.edges_unread,
                are(self.edges_unread)
            ));
        }
        if self.open_solids > 0 {
            said.push(match (self.solids <= 1, said.is_empty()) {
                (true, true) => format!("{name} opens as an open surface, not a solid"),
                (true, false) => "it opens as an open surface, not a solid".to_owned(),
                (false, first) => {
                    let (of, within) = if first {
                        ("of", format!(" in {name}"))
                    } else {
                        ("of its", String::new())
                    };
                    let opens = if self.open_solids == 1 {
                        "opens as an open surface"
                    } else {
                        "open as open surfaces"
                    };
                    format!(
                        "{} {of} {} solids{within} {opens}",
                        self.open_solids, self.solids
                    )
                }
            });
        }
        if self.no_volume > 0 {
            said.push(match (self.solids <= 1, said.is_empty()) {
                (true, true) => format!(
                    "SolidCraft can't measure a volume for {name}, so it isn't a complete solid"
                ),
                (true, false) => "SolidCraft can't measure its volume".to_owned(),
                (false, first) => {
                    let (of, within) = if first {
                        ("of the", format!(" in {name}"))
                    } else {
                        ("of its", String::new())
                    };
                    format!(
                        "SolidCraft can't measure a volume for {} {of} {} solids{within}",
                        self.no_volume, self.solids
                    )
                }
            });
        }
        let measures = match (&self.preview_size, &self.preview_area) {
            (Some(size), _) => Some(format!(
                "measures {}, the result only {}",
                size.preview, size.written
            )),
            (None, Some(area)) => {
                let agrees = area.stated.map_or_else(String::new, |stated| {
                    format!(". The area saved in the file, {stated}, agrees with the preview")
                });
                Some(format!(
                    "has an area of {}, the result only {}{agrees}",
                    area.preview, area.written
                ))
            }
            (None, None) => None,
        };
        if let Some(measures) = measures {
            said.push(format!(
                "geometry is missing from {name}: the preview in the file {measures}. Export the part as STEP from the program that made it to get the whole shape"
            ));
        }
        said.extend(
            self.volumes
                .iter()
                .take(NAMED_VOLUMES)
                .map(|volume| volume.words(&name)),
        );
        let more = self.volumes.len().saturating_sub(NAMED_VOLUMES);
        if more > 0 {
            said.push(format!(
                "{more} more solid{} with another volume than in the source",
                if more == 1 { "" } else { "s" }
            ));
        }
        said.extend(self.balls.as_ref().map(|balls| balls.words(&name)));
        if self.first_feature_only {
            said.push(if said.is_empty() {
                format!("only the first feature of {name} could be read, so later changes to its shape may be missing")
            } else {
                "only its first feature could be read, so more may be missing".to_owned()
            });
        }
        if self.unchecked {
            said.push("SolidCraft didn't check the result".to_owned());
        }
        format!("{}.", said.join("; "))
    }
}

/// What a writer made of the design: which form it wrote and what became of the history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// The form written.
    pub mode: Mode,
    /// Whether a written history was checked against the original geometry.
    pub check: Check,
    /// What became of each source feature, in timeline order.
    pub features: Vec<FeatureOutcome>,
}

/// The form a design was written in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// An editable prefix and sketches, hidden beside the visible original geometry.
    PartialHistory,
    /// Editable feature history, with the original geometry kept beside it.
    History,
    /// Imported geometry without body-building history, possibly with reference sketches.
    Import,
}

/// Loss code for a feature history the decoder read and left out, writing the geometry alone,
/// because the full model failed cadmpeg's checks. A writer's outcome is then never
/// `NotApplicable`: [`Report::set_outcome`] makes it `Flattened` with this loss's detail.
pub const HISTORY_LEFT_OUT: &str = "history/left-out-for-checks";

/// Loss code for an Onshape bundle that cadmpeg's Onshape decoder refused and Dutchman's own
/// reader took instead; the detail names the decoder's reason.
#[cfg(feature = "onshape")]
pub const ONSHAPE_IN_TREE_READER: &str = "onshape/in-tree-reader";

/// Loss code of a part whose history `--stop-at-feature` cut short: the features after the
/// named one are left out, and the finished design's stored shape stays as it is, so no kept
/// feature is the design's last.
pub const HISTORY_CUT: &str = "history/cut-on-request";

/// What became of the history's check, with the reason where there is one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Check {
    /// Only part of the history is retained; the reason states its replay check.
    Partial(String),
    /// The replayed history matched the original geometry.
    Verified,
    /// A rebuilt result differs from its source; original geometry is retained.
    Differs(String),
    /// The history was written without being checked.
    Unverified(String),
    /// No body-building prefix was retained: it did not map or could not replay.
    Flattened(String),
    /// There was no history to write, or it was not asked for.
    NotApplicable(String),
}

/// What became of one assembly part's history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartHistory {
    /// The part's name.
    pub name: String,
    /// What became of its history: as for a whole design, with `NotApplicable` when it has
    /// no source features.
    pub check: Check,
    /// Its source features that mapped or need no feature, and all it has, suppressed ones
    /// not counted.
    pub mapped: usize,
    pub total: usize,
    /// Of those, the ones that became SolidCraft features, and the ones that need one: all but
    /// those that need none, such as a component insert or a joint.
    pub rebuilt: usize,
    pub needing: usize,
    /// Kept features that re-apply to a base body as the design ends, not counted as rebuilt.
    pub reapplied: usize,
    /// Of the rebuilt features, those whose body was not confirmed against the source's.
    pub unchecked: usize,
}

/// The features a source row produced in the saved design.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FeatureOutput {
    /// Final feature ids, in output timeline order. Empty when no feature was written.
    pub ids: Vec<u64>,
    /// How the link was established; never inferred from a feature's name.
    pub method: OutputMatch,
}

/// Evidence for a source-to-output link.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OutputMatch {
    /// Recorded while the writer emitted the feature, including any id rebasing.
    Emitted,
    /// No independently produced feature survives in the saved design.
    #[default]
    NoOutput,
    /// This report describes a plan; no design was saved.
    NotWritten,
}

/// What became of one source feature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeatureOutcome {
    /// The feature id in the source model, when available.
    pub source_id: Option<String>,
    /// Source face ids that could not be found during face-profile proof.
    pub selected_face_ids: Vec<String>,
    /// Face-order evidence for a two-offset fillet, or `none` when unproven.
    pub fillet_order_evidence: Option<String>,
    /// Enum-only blend decode rows: kind, cross-section, set kind, seed resolution.
    pub blend_diagnostics: Vec<[String; 4]>,
    /// Link to the features retained in the saved design.
    pub output: FeatureOutput,
    /// Its name in the source, when it has one.
    pub name: Option<String>,
    /// Its kind in cadmpeg's model (`extrude`, `sketch`, …).
    pub kind: String,
    /// Whether it mapped.
    pub status: FeatureStatus,
    /// Why it did not map, or was left out.
    pub reason: Option<String>,
    /// Its ordinal in the design's timeline, as the source model numbers it.
    pub ordinal: Option<u64>,
    /// A short description of its form (`extrude, to a plane`), without names or sizes.
    pub variant: Option<String>,
    /// It mapped, but its profile region was not checked against the source.
    pub profile_unverified: bool,
    /// It mapped and builds or edits a body, but the history stops later and nothing confirmed
    /// the kept bodies against the source's at that point: it could sit in the wrong place.
    pub body_unchecked: bool,
    /// It mapped, but re-applies to a base body that already holds its result (the body as
    /// the design ends), so editing it may not change the shape: kept, not rebuilt.
    pub reapplied: bool,
    /// A base feature written with its body as the design ends, which later features re-apply
    /// to.
    pub final_body: bool,
    /// It mapped with a selection the source does not record, which Dutchman inferred: never
    /// an exact reading of the source.
    pub inferred: Option<Inferred>,
    /// The kind and values the source states for a blocked feature, when one of its picks was
    /// not read. A step is never built from them.
    pub stated: Option<crate::design_history::StatedFeature>,
}

/// Where a partial history hands over to the imported rest of the design: the converted
/// features come first, then one imported body holds the source's final shape.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestImported {
    /// The part the history belongs to, when the rows of several parts are given together.
    pub part: Option<String>,
    /// How many features, from the first, are editable.
    pub converted: usize,
    /// The first feature that is not converted.
    pub from: String,
    /// Why it is not converted.
    pub reason: Option<String>,
}

impl RestImported {
    /// The first feature not converted in a design's rows, given as each row's status, name
    /// and reason in timeline order; `None` when every feature converted. Rows of an
    /// assembly are named "part: feature"; the first part to stop is the one reported.
    pub fn find<'a>(
        rows: impl IntoIterator<Item = (FeatureStatus, Option<&'a str>, Option<&'a str>)>,
    ) -> Option<Self> {
        let rows: Vec<_> = rows.into_iter().collect();
        let split = |name: &'a str| name.split_once(": ");
        let of_parts = !rows.is_empty()
            && rows
                .iter()
                .all(|(_, name, _)| name.is_some_and(|name| split(name).is_some()));
        let blocked = rows
            .iter()
            .position(|(status, _, _)| *status == FeatureStatus::Blocked)?;
        let (_, name, reason) = rows.get(blocked)?;
        let name = name.unwrap_or("the next feature");
        let (part, from) = match split(name) {
            Some((part, from)) if of_parts => (Some(part), from),
            _ => (None, name),
        };
        let converted = rows
            .iter()
            .take(blocked)
            .filter(|(status, row, _)| {
                *status == FeatureStatus::Mapped
                    && (!of_parts || row.and_then(split).map(|(of, _)| of) == part)
            })
            .count();
        Some(Self {
            part: part.map(str::to_owned),
            converted,
            from: from.to_owned(),
            reason: reason
                .map(|reason| reason.trim().trim_end_matches('.').to_owned())
                .filter(|reason| !reason.is_empty()),
        })
    }

    /// The same, from a report's feature rows.
    pub fn of(features: &[FeatureOutcome]) -> Option<Self> {
        Self::find(
            features
                .iter()
                .map(|f| (f.status, f.name.as_deref(), f.reason.as_deref())),
        )
    }

    /// The sentence every report gives: "Features 1-7 are editable; from Hole 1 on, the
    /// part is one imported body.", then why the first feature did not convert.
    pub fn sentence(&self) -> String {
        let editable = match self.converted {
            0 => "no feature is editable".to_owned(),
            1 => "feature 1 is editable".to_owned(),
            n => format!("features 1\u{2013}{n} are editable"),
        };
        let mut text = format!(
            "{editable}; from {} on, the part is one imported body.",
            self.from
        );
        match &self.part {
            Some(part) => text.insert_str(0, &format!("{part}: ")),
            None => {
                if let Some(first) = text.get_mut(..1) {
                    first.make_ascii_uppercase();
                }
            }
        }
        if let Some(reason) = &self.reason {
            text.push_str(&format!(" {}: {reason}.", self.from));
        }
        text
    }
}

/// How a selection the source does not record was inferred: candidates rebuilt in the target
/// and measured against the source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inferred {
    /// What was inferred.
    pub selection: InferredSelection,
    /// The candidates measured.
    pub candidates: usize,
    /// Of those, the ones that matched the source: the one kept.
    pub matches: usize,
    /// What the kept candidate was measured against.
    pub against: InferredAgainst,
    /// The largest distance between the kept candidate's surface and the source's, in
    /// nanometres, when the two solids were compared directly.
    pub deviation_nm: Option<u64>,
}

/// The selection a feature's source leaves out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InferredSelection {
    /// The sketch profile region an extrude, revolve or loft sweeps.
    ProfileRegion,
    /// The inward or outward direction of a one-sided shell.
    ShellDirection,
    /// The edges a fillet or chamfer rounds, or a flange stands on.
    Edges,
}

/// What an inferred candidate was measured against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InferredAgainst {
    /// The source's final solid: volume, area, box and, for one body, the distance between
    /// the surfaces.
    OriginalShape,
    /// The bodies the source stores right after the feature: where each one is.
    StoredBodies,
}

/// Whether a source feature mapped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeatureStatus {
    /// It became a feature of the target.
    Mapped,
    /// The target needs no feature for it (a principal datum plane).
    NotNeeded,
    /// It was suppressed in the source and left out.
    LeftOut,
    /// It stops body-building history, or follows the first blocking feature.
    Blocked,
    /// It can't be rebuilt, so the target holds the body the source stores right after it, as a
    /// fixed shape, and the later features build on that. Not rebuilt.
    Frozen,
}

impl Report {
    /// Features the source file already had flagged as failed in FreeCAD, before converting.
    pub fn source_errors(&self) -> &[SourceError] {
        &self.source_errors
    }

    /// How many features the source file had flagged as failed, which can exceed the rows kept.
    pub fn source_error_total(&self) -> u64 {
        self.source_error_total.max(self.source_errors.len() as u64)
    }

    /// Records features the source file already had flagged as failed in FreeCAD. `total`
    /// counts them all; `errors` holds the ones kept.
    pub fn record_source_errors(&mut self, errors: Vec<SourceError>, total: u64) {
        self.source_error_total += total.max(errors.len() as u64);
        self.source_errors.extend(errors);
    }

    /// The plain sentence for a file that already had errors in FreeCAD, or `None`.
    pub fn source_errors_message(&self) -> Option<String> {
        const SHOWN: usize = 10;
        if self.source_errors.is_empty() {
            return None;
        }
        let mut names: Vec<&str> = Vec::new();
        for error in &self.source_errors {
            if !names.contains(&error.label.as_str()) {
                names.push(&error.label);
            }
        }
        let total = names.len().max(self.source_error_total() as usize);
        let mut shown = names
            .iter()
            .take(SHOWN)
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>();
        let list = if total > SHOWN {
            shown.push(format!("{} more", total - SHOWN));
            crate::join_list(&shown, crate::Conjunction::And)
        } else {
            shown.join(", ")
        };
        Some(format!(
            "This file already had errors in FreeCAD before converting: {list} (fix them in \
             FreeCAD for a full conversion)."
        ))
    }

    /// Memory needed and available, in bytes, when a writer skipped the history check.
    pub fn history_check_skipped(&self) -> Option<(u64, u64)> {
        self.history_check_skipped
    }

    /// Record a history check skipped for memory; the converted design is still usable.
    pub fn skip_history_check(&mut self, needed: u64, available: u64) {
        self.history_check_skipped = Some((needed, available));
    }

    /// The tolerances the writer's history check used, as it states them, when it ran one.
    pub fn verification_tolerances(&self) -> Option<&serde_json::Value> {
        self.verification_tolerances.as_ref()
    }

    /// Records the tolerances the writer's history check used.
    pub fn set_verification_tolerances(&mut self, tolerances: serde_json::Value) {
        self.verification_tolerances = Some(tolerances);
    }

    /// The version of the program that saved the input file, as `major.minor.revision`, when
    /// the file states it as numbers (Inventor and SketchUp files do). Never read from a name or
    /// message.
    pub fn source_version(&self) -> Option<&str> {
        self.source_version.as_deref()
    }

    /// Records the saving program's version once; the first one recorded is kept.
    pub fn record_source_version(&mut self, version: String) {
        self.source_version.get_or_insert(version);
    }

    /// What the input holds, when it is a SketchUp file.
    pub fn sketchup(&self) -> Option<&SketchUpContents> {
        self.sketchup.as_ref()
    }

    /// Records what a SketchUp file holds.
    pub fn record_sketchup(&mut self, contents: SketchUpContents) {
        self.sketchup = Some(contents);
    }

    /// What the source states about its up axis and what the writer did about it.
    pub fn up_axis(&self) -> Option<&crate::UpAxisReport> {
        self.up_axis.as_ref()
    }

    /// Records what the source states about its up axis, with a note when the designs of an
    /// assembly disagree. The first one recorded is kept.
    pub fn record_up_axis(&mut self, found: crate::UpAxisFinding, disagreement: Option<String>) {
        if self.up_axis.is_none() {
            self.up_axis = Some(crate::UpAxisReport {
                found,
                applied: None,
                disagreement,
            });
        }
    }

    /// Records the orientation a writer applied. A source no reader recorded anything for is
    /// recorded as unknown.
    pub fn record_orientation(&mut self, mode: crate::Orientation, stands_up: bool) {
        let entry = self.up_axis.get_or_insert_with(|| crate::UpAxisReport {
            found: crate::UpAxisFinding::default(),
            applied: None,
            disagreement: None,
        });
        entry.applied = Some((mode, stands_up));
    }

    /// Requested and bounded maximum Dutchman part workers, excluding child-process threads.
    pub fn threads(&self) -> Option<(usize, usize)> {
        self.threads
    }

    /// Records the bounded number of part workers used by this conversion.
    pub fn set_threads(&mut self, requested: usize, used: usize) {
        let used = self
            .threads
            .filter(|(previous, _)| *previous == requested)
            .map_or(used, |(_, previous)| previous.max(used));
        self.threads = Some((requested, used));
    }

    /// Records a loss in Dutchman's own mapping.
    pub fn push(
        &mut self,
        severity: Severity,
        subject: impl Into<String>,
        detail: impl Into<String>,
    ) {
        self.push_at(Stage::Map, severity, subject, detail);
    }

    /// Takes back one loss recorded with [`Report::push`], for something that turned out not
    /// to be written.
    pub fn withdraw(&mut self, subject: &str, detail: &str) {
        let detail = crate::counted_text(detail);
        if let Some(at) = self
            .losses
            .iter()
            .position(|loss| loss.subject == subject && loss.detail == detail)
        {
            self.losses.remove(at);
        }
    }

    /// Keeps, of what was recorded since this report was `before`, only the losses `keep`
    /// accepts and no missing geometry.
    #[cfg(feature = "onshape")]
    pub(crate) fn retain_since(&mut self, before: &Report, keep: impl Fn(&Loss) -> bool) {
        let start = before.losses.len();
        let mut at = 0_usize;
        self.losses.retain(|loss| {
            at += 1;
            at <= start || keep(loss)
        });
        self.missing_geometry
            .truncate(before.missing_geometry.len());
    }

    /// Names `owner` before the step that a loss's `; subject: ` suffix names, in the losses
    /// from number `start` on.
    #[cfg(feature = "onshape")]
    pub(crate) fn qualify_step_subjects(&mut self, start: usize, owner: &str) {
        for loss in self.losses.iter_mut().skip(start) {
            if let Some((note, subject)) = loss.detail.rsplit_once("; subject: ") {
                loss.detail = format!("{note}; subject: {owner}: {subject}");
            }
        }
    }

    /// Records a dropped appearance with a fixed cause and a human-readable explanation.
    pub fn push_appearance(&mut self, cause: AppearanceLoss, detail: impl Into<String>) {
        self.losses.push(Loss {
            severity: Severity::Dropped,
            subject: "appearance".to_owned(),
            code: Some(cause.code().to_owned()),
            detail: crate::counted_text(&detail.into()),
            stage: Stage::Map,
        });
    }

    /// Records a loss in Dutchman's own mapping under a stable `code`.
    pub fn push_coded(
        &mut self,
        severity: Severity,
        subject: impl Into<String>,
        code: &str,
        detail: impl Into<String>,
    ) {
        self.losses.push(Loss {
            severity,
            subject: subject.into(),
            code: Some(code.to_owned()),
            detail: crate::counted_text(&detail.into()),
            stage: Stage::Map,
        });
    }

    /// What to tell the person about a result that is neither a failure nor a loss.
    pub fn result_note(&self) -> Option<&str> {
        self.result_note.as_deref()
    }

    /// Records the note about the result; the first one recorded is kept.
    pub fn set_result_note(&mut self, note: &str) {
        self.result_note.get_or_insert_with(|| note.to_owned());
    }

    /// Takes back every loss with this code, for something that turned out not to be written.
    #[cfg(feature = "import-skp")]
    pub(crate) fn withdraw_code(&mut self, code: &str) {
        self.losses
            .retain(|loss| loss.code.as_deref() != Some(code));
    }

    /// Asks the reader to work sketches and extrusions out from the shape of a file that holds no
    /// history. Only SketchUp files are read this way.
    pub fn ask_for_worked_out_history(&mut self) {
        self.worked_out_history = true;
    }

    /// Whether [`Self::ask_for_worked_out_history`] was called.
    pub fn asks_for_worked_out_history(&self) -> bool {
        self.worked_out_history
    }

    /// Takes back every loss without a code that says `detail`, and returns how many there were.
    #[cfg(feature = "import-skp")]
    pub(crate) fn withdraw_uncoded(&mut self, detail: &str) -> usize {
        let before = self.losses.len();
        self.losses
            .retain(|loss| loss.code.is_some() || loss.detail != detail);
        before - self.losses.len()
    }

    /// Records that the writer was asked for no history (`--import-only`).
    pub fn mark_history_not_asked(&mut self) {
        self.history_not_asked = true;
    }

    /// Why the decoder left a history out and wrote the geometry alone, when it did: the
    /// design's own (`part` `None`), or that of the assembly part read from file `part`, whose
    /// losses are listed under its name.
    pub fn history_left_out(&self, part: Option<&str>) -> Option<&str> {
        let subject = match part {
            Some(file) => format!("{file}: history"),
            None => "history".to_owned(),
        };
        self.losses
            .iter()
            .find(|loss| loss.code.as_deref() == Some(HISTORY_LEFT_OUT) && loss.subject == subject)
            .map(|loss| loss.detail.as_str())
    }

    /// [`Report::push_at`] with a loss code.
    pub fn push_coded_at(
        &mut self,
        stage: Stage,
        severity: Severity,
        subject: impl Into<String>,
        code: &str,
        detail: impl Into<String>,
    ) {
        self.losses.push(Loss {
            severity,
            subject: subject.into(),
            code: Some(code.to_owned()),
            detail: crate::counted_text(&detail.into()),
            stage,
        });
    }

    pub fn push_at(
        &mut self,
        stage: Stage,
        severity: Severity,
        subject: impl Into<String>,
        detail: impl Into<String>,
    ) {
        self.losses.push(Loss {
            severity,
            subject: subject.into(),
            code: None,
            detail: crate::counted_text(&detail.into()),
            stage,
        });
    }

    /// Records cadmpeg's loss notes from reading a file, each under its loss code: at the
    /// decode stage when the code says the source could not be read, else at projection.
    pub fn extend_from_cadmpeg<'a>(&mut self, notes: impl IntoIterator<Item = &'a LossNote>) {
        for note in notes {
            let code = note.code.to_string();
            self.push_cadmpeg(read_stage(&code), note, code);
        }
    }

    /// Records cadmpeg's loss notes from restating the model as STEP, at the write stage.
    pub fn extend_from_cadmpeg_export<'a>(
        &mut self,
        notes: impl IntoIterator<Item = &'a LossNote>,
    ) {
        for note in notes {
            self.push_cadmpeg(Stage::Write, note, note.code.to_string());
        }
    }

    fn push_cadmpeg(&mut self, stage: Stage, note: &LossNote, code: String) {
        self.losses.push(Loss {
            severity: note.severity.into(),
            subject: code.clone(),
            code: Some(code.clone()),
            detail: if code == "f3d/material.not-transferred" {
                "Materials and appearances were not carried over.".to_owned()
            } else if code == "sldprt/geometry.carrier-approximated" {
                format!(
                    "SolidWorks geometry uses approximate curve carriers; exact curved boundaries are not guaranteed. {} Check curved faces against the source before using the converted shape; restoring exact carriers is not supported yet.",
                    note.message
                )
            } else {
                crate::counted_text(&note.message)
            },
            stage,
        });
    }

    // A child report can have a different local limit. Keep the conversion's request
    // and the largest part-worker count observed in any child or earlier phase.
    fn merge_threads(&mut self, other: Option<(usize, usize)>) {
        if let Some((requested, used)) = other {
            let (requested, used) = self
                .threads
                .map_or((requested, used), |(parent, previous)| {
                    (parent, previous.max(used))
                });
            self.set_threads(requested, used);
        }
    }

    fn merge_history_check(&mut self, other: Option<(u64, u64)>) {
        if let Some((needed, available)) = other {
            if self
                .history_check_skipped
                .is_none_or(|(previous, _)| needed > previous)
            {
                self.skip_history_check(needed, available);
            }
        }
    }

    /// Accumulate source-occurrence placement rules for this conversion.
    pub fn record_part_positions(
        &mut self,
        mode: crate::PartPositions,
        counts: crate::PartPositionCounts,
    ) {
        match &mut self.part_positions {
            Some((_, total)) => total.add(counts),
            None => self.part_positions = Some((mode, counts)),
        }
    }
    /// Forgets how a part was placed and the notes about it, for a part read on its own whose
    /// place something else states: a parts package says where each of its parts goes.
    pub(crate) fn forget_part_positions(&mut self) {
        self.part_positions = None;
        self.placement_assumptions.clear();
        self.misplaced_parts.clear();
        let gone = |loss: &Loss| loss.subject == "part positions";
        if let Some(Chosen { until, .. }) = &mut self.chosen {
            let earlier = self.losses.iter().take(*until);
            *until = until.saturating_sub(earlier.filter(|loss| gone(loss)).count());
        }
        self.losses.retain(|loss| !gone(loss));
    }
    /// Records a part placed by an assumption, by the names the design gives it.
    pub(crate) fn assume_placement(&mut self, part: String, why: crate::PlacementAssumption) {
        self.placement_assumptions.push((part, why));
    }
    /// The parts placed by an assumption, most doubtful reason first, then by name.
    pub fn placement_assumptions(&self) -> &[(String, crate::PlacementAssumption)] {
        &self.placement_assumptions
    }
    /// Selected policy and disjoint placement counts, with fallback reasons.
    pub fn part_positions(&self) -> Option<(crate::PartPositions, crate::PartPositionCounts)> {
        self.part_positions
    }
    /// One user-facing placement summary after the whole source has been read.
    pub(crate) fn note_part_positions(&mut self, mode: crate::PartPositions) {
        let (mode, counts) = *self
            .part_positions
            .get_or_insert((mode, Default::default()));
        self.push(Severity::Info, "part positions", format!(
            "{} parts placed as last shown in the original program ({} directly bound, {} holders derived from displayed children), {} at current poses, {} as first placed ({mode}); first-placement reasons: {} without a current pose, {} ambiguous, {} unsupported, {} joint checks, {} bounds checks, {} inserted-design checks; {} holder conflicts",
            counts.displayed, counts.displayed.saturating_sub(counts.derived_holders), counts.derived_holders, counts.current, counts.first_placed, counts.no_current_pose, counts.ambiguous, counts.unsupported, counts.joints, counts.bounds, counts.instances, counts.holder_conflicts
        ));
        self.placement_assumptions
            .sort_by(|a, b| (a.1, &a.0).cmp(&(b.1, &b.0)));
        self.note_placement_assumptions();
    }

    /// Names the parts placed by an assumption. A part the decoder put at the origin, and one
    /// with a later position that was not used, is a warning; a stored pose that nothing speaks
    /// against is usually right, so it stays a note.
    fn note_placement_assumptions(&mut self) {
        const SHOWN: usize = 20;
        const ISSUE: &str = "https://github.com/dutchman-cad/dutchman/issues/512";
        let names = |parts: &[&str]| {
            let mut shown = parts
                .iter()
                .take(SHOWN)
                .map(|part| (*part).to_owned())
                .collect::<Vec<_>>();
            match parts.len().saturating_sub(SHOWN) {
                0 => shown.join("; "),
                more => {
                    shown.push(format!("{more} more (all in the JSON report)"));
                    crate::join_list(&shown, crate::Conjunction::And)
                }
            }
        };
        let of = |wanted: &dyn Fn(crate::PlacementAssumption) -> bool| {
            self.placement_assumptions
                .iter()
                .filter(|(_, why)| wanted(*why))
                .map(|(part, _)| part.clone())
                .collect::<Vec<_>>()
        };
        let identity = of(&|why| why == crate::PlacementAssumption::Identity);
        let unused = of(&|why| why == crate::PlacementAssumption::LaterPoseUnused);
        let stored = of(&|why| why == crate::PlacementAssumption::OnlyStoredPose);
        if !identity.is_empty() {
            let parts: Vec<&str> = identity.iter().map(String::as_str).collect();
            self.push(Severity::Degraded, "part positions", format!(
                "{} parts sit at their design's origin because their placement could not be read, so they may not be where the source has them: {}. See {ISSUE}",
                parts.len(), names(&parts)
            ));
        }
        if !unused.is_empty() {
            let parts: Vec<&str> = unused.iter().map(String::as_str).collect();
            self.push(Severity::Degraded, "part positions", format!(
                "place not confirmed: the file holds a later position for {} parts, or for what holds them, that could not be used, so they may sit where they were first inserted: {}. See {ISSUE}",
                parts.len(), names(&parts)
            ));
        }
        if !stored.is_empty() {
            let parts: Vec<&str> = stored.iter().map(String::as_str).collect();
            self.push(Severity::Info, "part positions", format!(
                "{} parts rest on a stored pose that no joint, saved view, or usable later pose confirms. Most are right; check these if one looks misplaced: {}. See {ISSUE}",
                parts.len(), names(&parts)
            ));
        }
    }

    /// Source comparisons that ran, including explicit reasons for unavailable checks.
    pub fn verification_checks(&self) -> &[serde_json::Value] {
        &self.verification_checks
    }

    /// Records a bounded comparison report for one part.
    pub fn record_verification_checks(&mut self, checks: serde_json::Value) {
        if self.verification_checks.len() < MAX_NAMES {
            self.verification_checks.push(checks);
        }
    }

    /// Records the command of a feature SolidCraft refused on its verified replay and the
    /// conversion then dropped, so a written replay can keep it.
    pub fn record_refused_command(&mut self, command: serde_json::Value) {
        if self.refused_commands.len() < MAX_NAMES {
            self.refused_commands.push(command);
        }
    }

    /// The command of the feature SolidCraft refused last, when it refused one.
    pub fn refused_command(&self) -> Option<&serde_json::Value> {
        self.refused_commands.last()
    }

    /// Records the source sheets written beside a solid, once per part, without changing
    /// completeness, verification, or the exit status. Repeated placements share this note.
    pub fn record_open_surfaces(&mut self, surfaces: OpenSurfaces) {
        if surfaces.names.is_empty() || self.open_surfaces.contains(&surfaces) {
            return;
        }
        self.saw(&surfaces.part);
        for name in &surfaces.names {
            self.saw(name);
        }
        self.push_coded_at(
            Stage::Write,
            Severity::Info,
            format!("part \"{}\"", surfaces.part),
            OpenSurfaces::CODE,
            surfaces.message(),
        );
        self.open_surfaces.push(surfaces);
    }

    /// The source sheets written beside solids, grouped by part rather than placement.
    pub fn open_surfaces(&self) -> &[OpenSurfaces] {
        &self.open_surfaces
    }

    /// Records every loss of `other`, after this report's own.
    pub fn append(&mut self, other: Report) {
        for (part, losses) in &other.step_face_losses {
            self.record_step_face_losses(part.clone(), losses.clone());
        }
        self.missing_parts
            .extend(other.missing_parts.iter().cloned());
        for surfaces in other.open_surfaces.iter().cloned() {
            self.record_open_surfaces(surfaces);
        }
        self.missing_geometry
            .extend(other.missing_geometry.iter().cloned());
        self.edge_gaps.extend(other.edge_gaps.iter().cloned());
        self.failed_steps.extend(other.failed_steps.iter().cloned());
        self.wrong_bodies.extend(other.wrong_bodies.iter().cloned());
        self.misplaced_parts
            .extend(other.misplaced_parts.iter().cloned());
        self.opens_empty |= other.opens_empty;
        self.no_solid.extend(other.no_solid.iter().cloned());
        self.script_differences
            .extend(other.script_differences.iter().cloned());
        self.add_unchecked_steps(&other);
        self.released_meshes
            .extend(other.released_meshes.iter().cloned());
        self.refused_commands
            .extend(other.refused_commands.iter().cloned());
        if let Some(note) = &other.result_note {
            self.set_result_note(note);
        }
        if let Some(up) = other.up_axis.clone() {
            self.record_up_axis(up.found, up.disagreement);
        }
        for checks in other.verification_checks {
            self.record_verification_checks(checks);
        }
        if other.board_model_details.is_some() {
            self.board_model_details = other.board_model_details.clone();
        }
        if other.board_summary.is_some() {
            self.board_summary = other.board_summary.clone();
        }
        if other.board_mask.is_some() {
            self.board_mask = other.board_mask.clone();
        }
        if other.board_variant.is_some() {
            self.board_variant = other.board_variant.clone();
        }
        if !other.board_variants.is_empty() {
            self.board_variants = other.board_variants.clone();
        }
        if !other.board_source_inputs.is_empty() {
            self.board_source_inputs = other.board_source_inputs.clone();
            self.board_source_inputs_incomplete = other.board_source_inputs_incomplete;
        }
        if other.board_bodies.is_some() {
            self.board_bodies = other.board_bodies.clone();
        }
        if let Some(version) = other.source_version {
            self.record_source_version(version);
        }
        self.merge_threads(other.threads);
        if let Some((mode, counts)) = other.part_positions {
            self.record_part_positions(mode, counts);
        }
        self.placement_assumptions
            .extend(other.placement_assumptions);
        self.merge_history_check(other.history_check_skipped);
        if self.verification_tolerances.is_none() {
            self.verification_tolerances = other.verification_tolerances;
        }
        self.source_error_total += other.source_error_total;
        self.source_errors.extend(other.source_errors);
        self.losses.extend(
            other
                .losses
                .into_iter()
                .filter(|loss| loss.code.as_deref() != Some(OpenSurfaces::CODE)),
        );
        self.names.extend(other.names);
    }

    /// Records every loss of `other` under `prefix` (`part.ipt: …`), after this report's own.
    pub fn append_prefixed(&mut self, other: Report, prefix: &str) {
        for (part, losses) in &other.step_face_losses {
            self.record_step_face_losses(part.clone(), losses.clone());
        }
        self.missing_parts
            .extend(other.missing_parts.iter().cloned());
        self.released_meshes
            .extend(other.released_meshes.iter().cloned());
        for mut surfaces in other.open_surfaces.iter().cloned() {
            if surfaces.part != prefix && !surfaces.part.is_empty() {
                surfaces.part = format!("{prefix}: {}", surfaces.part);
            } else {
                surfaces.part = prefix.to_owned();
            }
            self.record_open_surfaces(surfaces);
        }
        for missing in &other.missing_geometry {
            let name = if missing.name == prefix || missing.name.is_empty() {
                prefix.to_owned()
            } else {
                format!("{prefix}: {}", missing.name)
            };
            let appended = MissingGeometry {
                name,
                unprefixed: Some(missing.own_name().to_owned()),
                ..missing.clone()
            };
            // What this report already holds of the part, recorded without the prefix, is
            // older than what comes with it.
            self.missing_geometry
                .retain(|known| known.unprefixed.is_some() || !known.same_part(&appended));
            self.missing_geometry.push(appended);
        }
        self.add_unchecked_steps(&other);
        // That one member opens empty says nothing of the whole design, so only the geometry it
        // lacks is said, under its name.
        self.wrong_bodies.extend(other.wrong_bodies.iter().cloned());
        self.misplaced_parts
            .extend(other.misplaced_parts.iter().cloned());
        self.script_differences
            .extend(other.script_differences.iter().cloned());
        for step in &other.failed_steps {
            self.failed_steps.push(crate::FailedStep {
                name: format!("{prefix}: {}", step.name),
                ..step.clone()
            });
        }
        for gap in &other.edge_gaps {
            let name = if gap.name == prefix || gap.name.is_empty() {
                prefix.to_owned()
            } else {
                format!("{prefix}: {}", gap.name)
            };
            self.edge_gaps.push(crate::EdgeGap {
                name,
                ..gap.clone()
            });
        }
        self.refused_commands
            .extend(other.refused_commands.iter().cloned());
        if let Some(up) = other.up_axis.clone() {
            self.record_up_axis(up.found, up.disagreement);
        }
        for checks in other.verification_checks {
            self.record_verification_checks(checks);
        }
        if other.board_model_details.is_some() {
            self.board_model_details = other.board_model_details.clone();
        }
        if other.board_summary.is_some() {
            self.board_summary = other.board_summary.clone();
        }
        if other.board_mask.is_some() {
            self.board_mask = other.board_mask.clone();
        }
        if other.board_variant.is_some() {
            self.board_variant = other.board_variant.clone();
        }
        if !other.board_variants.is_empty() {
            self.board_variants = other.board_variants.clone();
        }
        if !other.board_source_inputs.is_empty() {
            self.board_source_inputs = other.board_source_inputs.clone();
            self.board_source_inputs_incomplete = other.board_source_inputs_incomplete;
        }
        if other.board_bodies.is_some() {
            self.board_bodies = other.board_bodies.clone();
        }
        if let Some(version) = other.source_version {
            self.record_source_version(version);
        }
        if let Some(contents) = other.sketchup {
            self.record_sketchup(contents);
        }
        self.merge_threads(other.threads);
        if let Some((mode, counts)) = other.part_positions {
            self.record_part_positions(mode, counts);
        }
        self.placement_assumptions
            .extend(other.placement_assumptions);
        self.merge_history_check(other.history_check_skipped);
        if self.verification_tolerances.is_none() {
            self.verification_tolerances = other.verification_tolerances;
        }
        self.source_error_total += other.source_error_total;
        self.source_errors
            .extend(other.source_errors.into_iter().map(|error| SourceError {
                label: format!("{prefix}: {}", error.label),
                ..error
            }));
        self.losses.extend(
            other
                .losses
                .into_iter()
                .filter(|loss| loss.code.as_deref() != Some(OpenSurfaces::CODE))
                .map(|loss| Loss {
                    subject: format!("{prefix}: {}", loss.subject),
                    ..loss
                }),
        );
        self.names.extend(other.names);
    }

    /// Records a name the conversion met: a file's, folder's or path's, or one the design
    /// gives a part, component, body, feature, sketch or parameter. They are never reported;
    /// they are what an anonymous report must take out of messages.
    pub fn saw(&mut self, name: &str) {
        let name = name.trim();
        if !name.is_empty() && self.names.len() < MAX_NAMES {
            self.names.insert(name.to_owned());
        }
    }

    /// Whether [`Report::saw`] has no room left, so that no further name is recorded.
    pub(crate) fn names_full(&self) -> bool {
        self.names.len() >= MAX_NAMES
    }

    /// Records every name `seen` holds, or none and `false` when either report may lack the
    /// room for all of them.
    pub(crate) fn saw_every(&mut self, seen: Self) -> bool {
        let new = seen
            .names
            .iter()
            .filter(|name| !self.names.contains(*name))
            .count();
        if seen.names.len() >= MAX_NAMES || self.names.len().saturating_add(new) > MAX_NAMES {
            return false;
        }
        self.names.extend(seen.names);
        true
    }

    /// Every name the conversion met (see [`Report::saw`]).
    pub fn names(&self) -> &std::collections::BTreeSet<String> {
        &self.names
    }

    /// Records what the writer made of the design.
    pub fn set_outcome(&mut self, mut outcome: Outcome) {
        // A history the decoder had and left out (its full model failed cadmpeg's checks, so the
        // geometry was written alone) is a stop, not a design without history, unless no
        // history was asked for. An assembly part's is its own stop, which the writer names.
        if matches!(outcome.check, Check::NotApplicable(_)) && !self.history_not_asked {
            if let Some(why) = self.history_left_out(None) {
                outcome.check = Check::Flattened(why.to_owned());
            }
        }
        // A design missing linked components is never verified complete, whatever its replay says.
        if let (Some((_, why)), Check::Verified) = (&self.missing_links, &outcome.check) {
            outcome.check = Check::Unverified(why.clone());
        }
        self.written_check = Some(outcome.check.clone());
        self.outcome = Some(outcome);
        self.refresh_check();
    }

    /// Makes the outcome's check say what is missing now: partial while something is, and the
    /// writer's own check otherwise.
    pub(crate) fn refresh_check(&mut self) {
        let message = self.incomplete_message();
        if let (Some(outcome), Some(written)) = (&mut self.outcome, &self.written_check) {
            outcome.check = message.map_or_else(|| written.clone(), Check::Partial);
        }
    }

    /// Changes the check after a final look at the written file. The writer's own check changes
    /// with it, so what is recorded or withdrawn later can't bring the old one back.
    pub fn revise_check(&mut self, revise: impl Fn(&Check) -> Check) {
        if let Some(outcome) = &mut self.outcome {
            outcome.check = revise(&outcome.check);
        }
        if let Some(written) = &mut self.written_check {
            *written = revise(written);
        }
    }

    /// Why the written design lacks parts or geometry of the source, or holds a step that
    /// doesn't rebuild, when it does. The result
    /// is then partial, whatever the history's check says.
    pub fn incomplete_message(&self) -> Option<String> {
        let unplaced = self
            .completeness
            .as_ref()
            .and_then(Completeness::unplaced_message);
        let copies = self.completeness.as_ref().and_then(|completeness| {
            Completeness::excluded_copies_message(completeness.excluded_copies())
        });
        let geometry = self.missing_geometry_message();
        let without_files = self
            .completeness
            .as_ref()
            .and_then(Completeness::parts_without_files_message);
        let bodies = self.wrong_body_message();
        let places = self.misplaced_part_message();
        let edges = self.edge_gap_message();
        let steps = self.failed_step_message();
        let script = self.script_difference_message();
        if unplaced.is_none()
            && without_files.is_none()
            && copies.is_none()
            && geometry.is_none()
            && bodies.is_none()
            && places.is_none()
            && edges.is_none()
            && steps.is_none()
            && script.is_none()
        {
            return None;
        }
        // The missing designs are the larger cause: say so first.
        let links = self.missing_links.as_ref().map(|(_, why)| why.clone());
        let said: Vec<String> = [
            links,
            without_files,
            unplaced,
            copies,
            geometry,
            bodies,
            places,
            edges,
            steps,
            script,
        ]
        .into_iter()
        .flatten()
        .collect();
        Some(said.join(" "))
    }

    /// Keeps the STEP writer's face-loss evidence for one source part, independently of its
    /// later missing-geometry verdict. Replanning the same part replaces its earlier evidence.
    pub fn record_step_face_losses(&mut self, part: MissingGeometry, losses: Vec<LossNote>) {
        self.step_face_losses
            .retain(|(known, _)| !known.same_part(&part));
        self.step_face_losses.push((part, losses));
    }

    /// The STEP writer's own face losses for this part, before display wording and assembly
    /// prefixes. `None` means it has not been restated in this report.
    pub fn step_face_losses(&self, part: &MissingGeometry) -> Option<&[LossNote]> {
        self.step_face_losses
            .iter()
            .rev()
            .find(|(known, _)| known.same_part(part))
            .map(|(_, losses)| losses.as_slice())
    }

    /// Records what a part's written geometry lacks. A later record of the same part replaces
    /// the earlier one, and a complete one withdraws it: what SolidCraft opens says more than
    /// what was read.
    pub fn record_missing_geometry(&mut self, missing: MissingGeometry) {
        for body in &missing.missing_bodies {
            self.saw(&body.name);
        }
        self.missing_geometry
            .retain(|known| !known.same_part(&missing));
        if !missing.is_none() {
            self.missing_geometry.push(missing);
        }
        self.refresh_check();
    }

    /// Drops the missing copies and flexible parts that `keep` refuses, with the loss that names
    /// each: they are in a part that is not converted.
    pub(crate) fn keep_missing_copies(&mut self, keep: impl Fn(&MissingGeometry) -> bool) {
        let mut dropped = std::collections::BTreeSet::new();
        self.missing_geometry.retain(|missing| {
            let stays =
                (missing.missing_copies.is_none() && !missing.flexible_part) || keep(missing);
            if !stays {
                dropped.insert(missing.name.clone());
            }
            stays
        });
        self.losses.retain(|loss| match loss.code.as_deref() {
            Some(SHAPE_MISSING) => !dropped.contains(&loss.subject),
            Some(crate::flexible_parts::NOT_TRANSFERRED) => !dropped
                .iter()
                .any(|name| !name.is_empty() && loss.detail.contains(&format!("`{name}`"))),
            _ => true,
        });
        self.refresh_check();
    }

    /// Takes back that the flexible parts placed as `name` have the shape of their own file, once
    /// each of them has the shape that its assembly gives it. `solved` is how many do: the same
    /// name can stand in several assembly files, and as long as one is left, all stay named.
    pub fn withdraw_flexible_parts(&mut self, name: &str, solved: usize) {
        let quoted = format!("`{name}`");
        let names = |loss: &Loss| {
            loss.code.as_deref() == Some(crate::flexible_parts::NOT_TRANSFERRED)
                && loss.detail.contains(&quoted)
        };
        if name.is_empty() || self.losses.iter().filter(|loss| names(loss)).count() != solved {
            return;
        }
        self.losses.retain(|loss| !names(loss));
        self.missing_geometry
            .retain(|missing| !missing.flexible_part || missing.name != name);
        self.refresh_check();
    }

    /// The parts whose written geometry lacks something the source has.
    pub fn missing_geometry(&self) -> impl Iterator<Item = &MissingGeometry> {
        self.missing_geometry.iter()
    }

    /// What is missing of the geometry, in words: the first parts by name, and solids left out.
    pub fn missing_geometry_message(&self) -> Option<String> {
        const NAMED: usize = 3;
        let mut said: Vec<String> = self
            .opens_empty_message()
            .into_iter()
            .chain(self.no_solid_message())
            .chain(
                self.missing_geometry
                    .iter()
                    .take(NAMED)
                    .map(MissingGeometry::message),
            )
            .collect();
        match self.missing_geometry.len().saturating_sub(NAMED) {
            0 => {}
            1 => said.push("1 more part is incomplete.".to_owned()),
            n => said.push(format!("{n} more parts are incomplete.")),
        }
        let left_out = self
            .losses
            .iter()
            .filter(|loss| {
                loss.severity == Severity::Dropped
                    && matches!(
                        loss.code.as_deref(),
                        Some("body.check-failed" | "body.voids-not-closed")
                    )
            })
            .count();
        match left_out {
            0 => {}
            1 => said.push("1 solid is left out; the report names it.".to_owned()),
            n => said.push(format!("{n} solids are left out; the report names them.")),
        }
        // SolidCraft refused these when the written file was opened. A part that lacks geometry
        // already says so above, and may count the same body.
        if self.missing_geometry.is_empty() {
            let refused = self
                .losses
                .iter()
                .filter(|loss| {
                    loss.severity == Severity::Dropped
                        && matches!(
                            loss.code.as_deref(),
                            Some("geometry/import-failed" | "geometry/refused-body-left-out")
                        )
                })
                .count();
            match refused {
                0 => {}
                1 => said.push(
                    "1 imported shape is left out because SolidCraft refused it; the report names it."
                        .to_owned(),
                ),
                n => said.push(format!(
                    "{n} imported shapes are left out because SolidCraft refused them; the report names them."
                )),
            }
        }
        // A part file that was not found is not part of the source we were given, and linked
        // components have their own sentence. Every other part left out is missing.
        let links = self.missing_links.as_ref().map(|(_, why)| why);
        let parts = self
            .completeness
            .iter()
            .flat_map(|known| &known.left_out)
            .filter(|group| group.stage != Stage::Input && Some(&group.reason) != links)
            .fold(0u64, |total, group| total.saturating_add(group.count));
        match parts {
            0 => {}
            1 => said.push("1 part is left out; the report says why.".to_owned()),
            n => said.push(format!("{n} parts are left out; the report says why.")),
        }
        (!said.is_empty()).then(|| said.join(" "))
    }

    /// Notes that the part file `name` an assembly places was not there to read.
    pub(crate) fn record_missing_part(&mut self, name: &str) {
        let name = if name.is_empty() {
            "unnamed part"
        } else {
            name
        };
        self.missing_parts.insert(name.to_owned());
    }

    pub(crate) fn missing_parts(&self) -> &std::collections::BTreeSet<String> {
        &self.missing_parts
    }

    /// The source places linked components whose designs aren't in the file. The written
    /// design leaves them out, says so, and is not marked verified.
    pub fn record_missing_links(&mut self, names: &[String]) {
        self.record_missing(names, false);
    }

    /// A Fusion `.f3d` places components inserted from other Fusion designs that the file
    /// doesn't contain (cadmpeg states their prototype as unresolved). One Dropped loss names
    /// each missing design and one summary says what to do; the design is left out and never
    /// marked verified.
    pub fn record_missing_inserted_designs(&mut self, names: &[String]) {
        self.record_missing(names, true);
    }

    fn record_missing(&mut self, names: &[String], inserted: bool) {
        let count = names.len() as u64;
        if count == 0 {
            return;
        }
        let plural = count != 1;
        let why = if inserted {
            for name in names {
                let what = if name.is_empty() { "(unnamed)" } else { name };
                self.push(
                    Severity::Dropped,
                    format!("inserted design {what}"),
                    format!(
                        "the component {what} is inserted from another Fusion design that this \
                         .f3d doesn't contain, so it is left out"
                    ),
                );
            }
            format!(
                "{count} inserted component{} {} from other Fusion designs that this .f3d \
                 doesn't contain; convert the whole export folder (or its zip) so the \
                 inserted designs come along, or export the assembly as a Fusion Archive \
                 (.f3z) from Fusion's File > Export.",
                if plural { "s" } else { "" },
                if plural { "come" } else { "comes" },
            )
        } else {
            let named = if names.iter().all(|name| name.is_empty()) {
                String::new()
            } else {
                format!(" ({})", names.join(", "))
            };
            format!(
                "{count} linked component{} {} in this file{named}. In Fusion, export the \
                 assembly as .f3z, or put the linked designs' .f3d files next to it",
                if plural { "s" } else { "" },
                if plural { "aren't" } else { "isn't" },
            )
        };
        self.push(Severity::Dropped, "linked components", why.clone());
        let mut designs = std::collections::BTreeMap::<String, u64>::new();
        for name in names.iter().filter(|name| !name.is_empty()) {
            let copies = designs.entry(name.clone()).or_default();
            *copies = copies.saturating_add(1);
        }
        self.missing_link_design_count = designs.len();
        self.missing_link_designs = names
            .iter()
            .filter_map(|name| designs.remove(name).map(|copies| (name.clone(), copies)))
            .take(200)
            .collect();
        self.missing_link_names = names
            .iter()
            .filter(|name| !name.is_empty())
            .take(200)
            .cloned()
            .collect();
        self.missing_links = Some((count, why));
        if let Some(completeness) = self.completeness.take() {
            self.set_completeness(completeness);
        }
        if let Some(outcome) = self.outcome.take() {
            self.set_outcome(outcome);
        }
    }

    /// The sentence saying linked or inserted components are missing from the file, when some are.
    pub fn missing_links_message(&self) -> Option<&str> {
        self.missing_links.as_ref().map(|(_, why)| why.as_str())
    }

    /// Known missing component names, in source order, capped at 200.
    pub fn missing_link_names(&self) -> &[String] {
        &self.missing_link_names
    }

    /// Known designs and their complete copy counts, capped at 200 distinct designs.
    pub fn missing_link_designs(&self) -> &[(String, u64)] {
        &self.missing_link_designs
    }

    /// Distinct known designs before the display cap.
    pub fn missing_link_design_count(&self) -> usize {
        self.missing_link_design_count
    }

    /// How many linked or inserted components the file places but doesn't contain, with the
    /// sentence saying so, when some are missing.
    pub fn missing_links(&self) -> Option<(u64, &str)> {
        self.missing_links
            .as_ref()
            .map(|(count, why)| (*count, why.as_str()))
    }

    /// What the writer made of the design, when it said.
    pub fn outcome(&self) -> Option<&Outcome> {
        self.outcome.as_ref()
    }

    /// Update the writer's recorded outcome after a final check, without copying its features.
    /// Its check is changed with [`Report::revise_check`].
    pub fn outcome_mut(&mut self) -> Option<&mut Outcome> {
        self.outcome.as_mut()
    }

    /// Records what became of one assembly part's history.
    pub fn push_part(&mut self, part: PartHistory) {
        self.parts.push(part);
    }

    /// What became of each assembly part's history, in the order they were written.
    pub fn parts(&self) -> &[PartHistory] {
        &self.parts
    }

    /// Records how much of the assembly was placed.
    pub fn set_completeness(&mut self, mut completeness: Completeness) {
        if let Some((count, why)) = &self.missing_links {
            if !completeness
                .left_out
                .iter()
                .any(|group| &group.reason == why)
            {
                completeness.left_out.push(LeftOutGroup {
                    part_without_file: None,
                    file: None,
                    reason: why.clone(),
                    stage: Stage::Decode,
                    count: *count,
                });
            }
        }
        self.completeness = Some(completeness);
        if let Some(outcome) = self.outcome.take() {
            self.set_outcome(outcome);
        }
    }

    /// How much of the assembly was placed, for an assembly.
    pub fn completeness(&self) -> Option<&Completeness> {
        self.completeness.as_ref()
    }

    /// Records the joints written, by kind (`revolute`, `slider`, `rigid`).
    pub fn set_joints(&mut self, joints: std::collections::BTreeMap<String, u64>) {
        self.joints = joints;
    }

    /// The joints written, by kind; empty when none were.
    pub fn joints(&self) -> &std::collections::BTreeMap<String, u64> {
        &self.joints
    }

    /// Keeps the measures of a display mesh that is about to be released.
    pub(crate) fn keep_released_mesh(&mut self, released: crate::source_shape::ReleasedMesh) {
        if self.released_meshes.len() < MAX_NAMES {
            self.released_meshes.push(released);
        }
    }

    /// The measures of the display meshes released after reading.
    pub(crate) fn released_meshes(&self) -> &[crate::source_shape::ReleasedMesh] {
        &self.released_meshes
    }

    /// The recorded losses, in the order they occurred.
    pub fn losses(&self) -> &[Loss] {
        &self.losses
    }

    /// Notes that only `part` of `design` is converted from here on: of the losses so far, its
    /// history is judged by those about it. All of them stay in the report.
    pub(crate) fn choose_part(&mut self, design: &crate::Model, part: &crate::Model) {
        if design.assembly.is_none() {
            return;
        }
        // The part doesn't show what else the design holds, so they are sorted by the whole of it,
        // for the parts below this one too.
        let sorted = PartLosses::new(design, &self.losses);
        self.chosen = Some(Chosen {
            own: sorted.of_all(part),
            until: self.losses.len(),
            sorted: Arc::new(sorted),
        });
    }

    /// The losses of `design`, the design being converted, by the part they are about.
    pub(crate) fn part_losses(&self, design: &crate::Model) -> Arc<PartLosses> {
        match &self.chosen {
            Some(chosen) => Arc::clone(&chosen.sorted),
            None => Arc::new(PartLosses::new(design, &self.losses)),
        }
    }

    /// The losses that can be about the history being converted: all of them, unless one part
    /// was chosen from a design with several.
    pub fn history_losses(&self) -> std::borrow::Cow<'_, [Loss]> {
        match &self.chosen {
            None => std::borrow::Cow::Borrowed(&self.losses),
            Some(Chosen { own, until, .. }) => own
                .iter()
                .chain(self.losses.iter().skip(*until))
                .cloned()
                .collect(),
        }
    }

    /// Whether the conversion was lossless.
    pub fn is_lossless(&self) -> bool {
        self.losses.is_empty()
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn source_surfaces_are_named_counted_and_do_not_make_a_verified_part_partial() {
        let mut report = Report::default();
        report.record_open_surfaces(OpenSurfaces {
            part: "Box".into(),
            names: Vec::new(),
        });
        assert!(report.open_surfaces().is_empty());
        assert!(report.losses().is_empty());
        report.set_outcome(Outcome {
            mode: Mode::Import,
            check: Check::Verified,
            features: Vec::new(),
        });
        report.record_open_surfaces(OpenSurfaces {
            part: "Box and sheets".into(),
            names: vec!["Layout sheet".into(), "Cutting sheet".into()],
        });
        assert!(report.incomplete_message().is_none());
        assert_eq!(report.outcome().unwrap().check, Check::Verified);
        let note = &report.losses()[0];
        assert_eq!(note.severity, Severity::Info);
        assert_eq!(note.code.as_deref(), Some(OpenSurfaces::CODE));
        assert!(note.detail.contains("2 open surfaces are written beside"));
        assert!(note.detail.contains("Box and sheets"));
        assert!(note.detail.contains("Layout sheet"));
        assert!(note.detail.contains("Cutting sheet"));
        assert_eq!(report.open_surfaces()[0].names.len(), 2);
        assert!(plain_surface_note_is_shown(note));
    }

    fn plain_surface_note_is_shown(note: &Loss) -> bool {
        crate::plain_view(
            note.severity,
            note.code.as_deref(),
            &note.subject,
            &note.detail,
        )
        .shown
    }

    #[test]
    fn source_surface_notes_survive_both_merges_and_group_seven_placements() {
        for prefix in [None, Some("part.step")] {
            let mut report = Report::default();
            for _ in 0..7 {
                let mut part = Report::default();
                part.record_open_surfaces(OpenSurfaces {
                    part: "Box and sheets".into(),
                    names: vec!["Layout sheet".into()],
                });
                match prefix {
                    Some(prefix) => report.append_prefixed(part, prefix),
                    None => report.append(part),
                }
            }
            assert_eq!(report.open_surfaces().len(), 1);
            assert_eq!(report.losses().len(), 1);
            assert!(report.losses()[0]
                .detail
                .contains("1 open surface is written beside"));
            let part = &report.open_surfaces()[0].part;
            let expected = prefix.map_or_else(
                || "Box and sheets".to_owned(),
                |prefix| format!("{prefix}: Box and sheets"),
            );
            assert_eq!(part, &expected);
        }
    }

    #[test]
    fn missing_inserted_designs_are_named_one_each_with_one_summary() {
        let mut report = Report::default();
        report.set_completeness(Completeness {
            placed: 1,
            placed_empty: 0,
            unplaced: [("Local".to_owned(), 1)].into(),
            left_out: Vec::new(),
        });
        report.record_missing_inserted_designs(&["Washer".to_owned(), String::new()]);
        report.set_outcome(Outcome {
            mode: Mode::History,
            check: Check::Verified,
            features: Vec::new(),
        });
        let dropped: Vec<_> = report
            .losses()
            .iter()
            .filter(|loss| loss.severity == Severity::Dropped)
            .map(|loss| loss.subject.as_str())
            .collect();
        assert_eq!(
            dropped,
            [
                "inserted design Washer",
                "inserted design (unnamed)",
                "linked components"
            ]
        );
        let summary = "2 inserted components come from other Fusion designs that this .f3d \
                       doesn't contain; convert the whole export folder (or its zip) so the \
                       inserted designs come along, or export the assembly as a Fusion Archive \
                       (.f3z) from Fusion's File > Export.";
        let left_out = &report.completeness().unwrap().left_out;
        assert_eq!(
            (left_out[0].reason.as_str(), left_out[0].count),
            (summary, 2)
        );
        let Some(Check::Partial(why)) = report.outcome().map(|o| &o.check) else {
            panic!("expected partial");
        };
        assert!(why.starts_with(summary), "{why}");
        let mut one = Report::default();
        one.record_missing_inserted_designs(&["Washer".to_owned()]);
        assert!(one.losses().last().unwrap().detail.starts_with(
            "1 inserted component comes from other Fusion designs that this .f3d doesn't contain; \
             convert the whole export folder (or its zip) so the inserted designs come along, \
             or export the assembly as a Fusion Archive (.f3z) from Fusion's File > Export."
        ));
    }

    #[test]
    fn missing_linked_components_are_left_out_and_never_verified() {
        let mut report = Report::default();
        report.set_completeness(Completeness {
            placed: 2,
            placed_empty: 0,
            unplaced: Default::default(),
            left_out: Vec::new(),
        });
        report.record_missing_links(&["Pin".to_owned()]);
        report.set_outcome(Outcome {
            mode: Mode::History,
            check: Check::Verified,
            features: Vec::new(),
        });
        let Some(Check::Unverified(why)) = report.outcome().map(|outcome| &outcome.check) else {
            panic!("expected unverified");
        };
        assert!(
            why.contains("1 linked component isn't in this file (Pin)"),
            "{why}"
        );
        assert!(why.contains("export the assembly as .f3z"), "{why}");
        let left_out = &report.completeness().unwrap().left_out;
        assert_eq!(left_out.len(), 1);
        assert_eq!(left_out[0].count, 1);
        // A conversion with no missing links keeps its verified result.
        let mut clean = Report::default();
        clean.record_missing_links(&[]);
        clean.set_outcome(Outcome {
            mode: Mode::History,
            check: Check::Verified,
            features: Vec::new(),
        });
        assert_eq!(
            clean.outcome().map(|outcome| &outcome.check),
            Some(&Check::Verified)
        );
    }
    use super::*;

    #[test]
    fn verification_evidence_survives_both_report_merges() {
        let evidence = serde_json::json!({"part":"Cube", "geometry":{"body_count":{"status":"pass","source":1,"written":1}}});
        let mut a = Report::default();
        a.record_verification_checks(evidence.clone());
        let mut b = Report::default();
        b.append(a.clone());
        b.append_prefixed(a, "part");
        assert_eq!(b.verification_checks(), &[evidence.clone(), evidence]);
    }

    #[test]
    fn cadmpeg_losses_are_staged_by_their_code() {
        for code in [
            "f3d/geometry.not-transferred",
            "f3d/geometry.brep-blob-undecoded",
            "f3d/history.record-framing-failed",
            "f3d/parameter.record-unparsed",
            "f3d/source.archive-entry-unreadable",
            "f3d/container.missing-geometry-stream",
        ] {
            assert_eq!(read_stage(code), Stage::Decode, "{code}");
        }
        for code in [
            "f3d/feature.definition-incomplete",
            "f3d/feature.scope-payload-uninterpreted",
            "f3d/sketch.curve-unprojected",
            "f3d/feature.profile-selection-native",
            "f3d/assembly.components-external",
            "f3d/parameter.expression-unbound",
        ] {
            assert_eq!(read_stage(code), Stage::Project, "{code}");
        }
    }

    #[test]
    fn a_loss_has_a_plain_title_shared_by_its_kind() {
        let mut report = Report::default();
        let coded = |severity, code: &str| Loss {
            severity,
            subject: code.to_owned(),
            code: Some(code.to_owned()),
            detail: "detail".to_owned(),
            stage: Stage::Project,
        };
        report.push(Severity::Degraded, "feature \"Chamfer1\"", "not mapped yet");
        report.push(Severity::Dropped, "body \"Body2\"", "no geometry");
        report.push_appearance(AppearanceLoss::Wire, "a wire body");
        let titles: Vec<String> = [
            coded(Severity::Info, "f3d/source.unindexed-records-retained"),
            coded(Severity::Degraded, "f3d/source.unindexed-records-retained"),
            coded(Severity::Info, "f3d/source.manifest-metadata-unresolved"),
            coded(
                Severity::Degraded,
                "f3d/sketch.name-composed-from-feature-ordinal",
            ),
            coded(Severity::Dropped, "sldprt/unheard-of.thing"),
        ]
        .iter()
        .chain(report.losses())
        .map(Loss::title)
        .collect();
        assert_eq!(
            titles,
            [
                "Parts of the file kept as-is",
                "Parts of the file kept as-is",
                "Notes about parts of the file",
                "Sketches carried over with changes",
                "Design details left out",
                "Features carried over with changes",
                "Bodies, faces, and edges left out",
                "Appearances left out",
            ]
        );
    }

    #[test]
    fn a_loss_names_the_project_it_arose_in() {
        let mut report = Report::default();
        report.push(Severity::Degraded, "history", "a fillet is not mapped yet");
        report.push_at(Stage::SolidCraft, Severity::Info, "geometry", "not checked");
        report.push_at(Stage::Project, Severity::Info, "validation", "a finding");
        let upstream: Vec<_> = report.losses().iter().map(Loss::upstream).collect();
        assert_eq!(upstream, [None, Some("solidcraft"), Some("cadmpeg")]);
    }
}

#[cfg(test)]
mod worker_report_tests {
    use super::Report;

    #[test]
    fn solidworks_approximation_notes_explain_the_shape_risk_and_keep_evidence() {
        use cadmpeg_ir::report::loss::{
            LossKind, LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind,
        };
        let kind = LossKind::Namespaced(NamespacedLossKind::new(
            LossNamespace::new("sldprt").unwrap(),
            "geometry.carrier-approximated",
            LossTaxonomy::ProceduralReduced,
        ));
        let note = LossNote::new(kind, "Synthetic curve carrier fit evidence.");
        let mut report = Report::default();
        report.extend_from_cadmpeg([&note]);
        let loss = &report.losses()[0];
        assert_eq!(
            loss.code.as_deref(),
            Some("sldprt/geometry.carrier-approximated")
        );
        assert!(loss
            .detail
            .starts_with("SolidWorks geometry uses approximate curve carriers"));
        assert!(loss
            .detail
            .contains("Synthetic curve carrier fit evidence."));
        assert!(loss
            .detail
            .contains("Check curved faces against the source"));
    }

    #[test]
    fn fusion_material_notes_use_plain_language_and_keep_the_code() {
        use cadmpeg_ir::report::loss::{
            LossKind, LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind,
        };
        let kind = LossKind::Namespaced(NamespacedLossKind::new(
            LossNamespace::new("f3d").unwrap(),
            "material.not-transferred",
            LossTaxonomy::MaterialNotTransferred,
        ));
        let note = LossNote::new(
            kind,
            "Materials/appearances (.protein assets, ACT/design assignments) were not transferred.",
        );
        let mut report = Report::default();
        report.extend_from_cadmpeg([&note]);
        assert_eq!(
            report.losses()[0].detail,
            "Materials and appearances were not carried over."
        );
        assert_eq!(
            report.losses()[0].code.as_deref(),
            Some("f3d/material.not-transferred")
        );
    }

    #[test]
    fn child_reports_keep_peak_workers_and_the_conversion_request() {
        let mut report = Report::default();
        report.set_threads(0, 4);
        let mut child = Report::default();
        child.set_threads(1, 1);
        report.append(child);
        assert_eq!(report.threads(), Some((0, 4)));
        let mut child = Report::default();
        child.set_threads(0, 6);
        report.append_prefixed(child, "part.f3d");
        report.set_threads(0, 1);
        assert_eq!(report.threads(), Some((0, 6)));
        let mut outer = Report::default();
        outer.append_prefixed(report, "assembly.f3z");
        assert_eq!(outer.threads(), Some((0, 6)));
    }
}

#[cfg(test)]
mod rest_imported_tests {
    use super::*;

    fn rows<'a>(
        rows: &'a [(FeatureStatus, &'a str, Option<&'a str>)],
    ) -> impl Iterator<Item = (FeatureStatus, Option<&'a str>, Option<&'a str>)> + 'a {
        rows.iter()
            .map(|(status, name, reason)| (*status, Some(*name), *reason))
    }

    #[test]
    fn a_part_says_where_its_editable_features_end() {
        use FeatureStatus::{Blocked, Mapped, NotNeeded};
        let table = [
            (Mapped, "Sketch 1", None),
            (NotNeeded, "Plane 1", None),
            (Mapped, "Extrude 1", None),
            (Blocked, "Hole 1", Some("hole is not mapped yet.")),
            (Blocked, "Hole 2", Some("after the first blocking feature")),
        ];
        let rest = RestImported::find(rows(&table)).unwrap();
        assert_eq!((rest.converted, rest.from.as_str()), (2, "Hole 1"));
        assert_eq!(
            rest.sentence(),
            "Features 1\u{2013}2 are editable; from Hole 1 on, the part is one imported body. \
             Hole 1: hole is not mapped yet."
        );
        let one = [(Mapped, "Sketch 1", None), (Blocked, "Loft 1", None)];
        assert_eq!(
            RestImported::find(rows(&one)).unwrap().sentence(),
            "Feature 1 is editable; from Loft 1 on, the part is one imported body."
        );
        let all = [(Mapped, "Sketch 1", None)];
        assert_eq!(RestImported::find(rows(&all)), None);
    }

    #[test]
    fn an_assembly_names_the_first_part_to_stop() {
        use FeatureStatus::{Blocked, Mapped};
        let table = [
            (Mapped, "a.ipt: Sketch 1", None),
            (Mapped, "a.ipt: Extrude 1", None),
            (Mapped, "b.ipt: Sketch 1", None),
            (Blocked, "b.ipt: Loft 1", Some("lofts are not mapped")),
        ];
        let rest = RestImported::find(rows(&table)).unwrap();
        assert_eq!(rest.part.as_deref(), Some("b.ipt"));
        assert_eq!(
            rest.sentence(),
            "b.ipt: feature 1 is editable; from Loft 1 on, the part is one imported body. \
             Loft 1: lofts are not mapped."
        );
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod history_left_out_tests {
    use super::*;

    fn none_applies() -> Outcome {
        Outcome {
            mode: Mode::Import,
            check: Check::NotApplicable("the design carries no feature history".to_owned()),
            features: Vec::new(),
        }
    }

    #[test]
    fn a_history_left_out_for_cadmpegs_checks_is_a_stop_not_an_absence_of_history() {
        let mut report = Report::default();
        report.set_outcome(none_applies());
        assert!(matches!(
            report.outcome().unwrap().check,
            Check::NotApplicable(_)
        ));

        let mut report = Report::default();
        report.push_coded_at(
            Stage::Project,
            Severity::Degraded,
            "history",
            HISTORY_LEFT_OUT,
            "the feature history, sketches, and parameters are left out and the geometry is written alone: a reason",
        );
        report.set_outcome(none_applies());
        assert!(
            matches!(&report.outcome().unwrap().check, Check::Flattened(why) if why.contains("left out") && why.contains("a reason")),
            "{:?}",
            report.outcome().unwrap().check
        );
    }

    fn left_out(report: &mut Report, subject: &str) {
        report.push_coded_at(
            Stage::Project,
            Severity::Degraded,
            subject,
            HISTORY_LEFT_OUT,
            "left out: a reason",
        );
    }

    #[test]
    fn no_history_asked_for_is_never_a_stop() {
        let mut report = Report::default();
        left_out(&mut report, "history");
        report.mark_history_not_asked();
        report.set_outcome(none_applies());
        assert!(matches!(
            report.outcome().unwrap().check,
            Check::NotApplicable(_)
        ));
    }

    #[test]
    fn a_parts_left_out_history_is_found_by_its_file_and_not_taken_for_the_designs() {
        let mut part = Report::default();
        left_out(&mut part, "history");
        let mut report = Report::default();
        report.append_prefixed(part, "bracket.ipt");
        assert_eq!(
            report.history_left_out(Some("bracket.ipt")),
            Some("left out: a reason")
        );
        assert_eq!(report.history_left_out(Some("plate.ipt")), None);
        assert_eq!(report.history_left_out(None), None);
        report.set_outcome(none_applies());
        assert!(matches!(
            report.outcome().unwrap().check,
            Check::NotApplicable(_)
        ));
    }
}

#[cfg(test)]
mod missing_names_tests {
    use super::*;

    #[test]
    fn report_retains_at_most_200_known_names_without_losing_count() {
        let mut report = Report::default();
        report.record_missing_links(&(0..205).map(|i| format!("Bracket {i}")).collect::<Vec<_>>());
        assert_eq!(report.missing_link_names().len(), 200);
        assert_eq!(report.missing_links().map(|(n, _)| n), Some(205));
    }
}
