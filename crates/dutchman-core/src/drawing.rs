//! Drawing files: identifying them by content, and the neutral plan of the sheets and views
//! that can be read, which a writer turns into a SolidCraft drawing.
//!
//! Every drawing file gets a report. FreeCAD TechDraw pages are read into a [`Plan`];
//! the other drawing formats are identified here and reported as not decoded yet.

use std::io::Read;
use std::path::Path;

use crate::{Format, Model, Report, Severity, Stage};

/// The schema of the `drawing` section of a report.
pub const SCHEMA: &str = "dutchman.drawing/1";

/// Reason codes of the `drawing` section, parallel to the model pipeline's loss codes.
pub mod code {
    /// The format is accepted and identified, but its contents are not decoded yet.
    pub const FORMAT_NOT_DECODED: &str = "drawing.format.not_decoded";
    /// The file's contents do not look like the format its suffix names.
    pub const FORMAT_CONTENT_MISMATCH: &str = "drawing.format.content_mismatch";
    /// A sheet's contents could not be read.
    pub const SHEET_UNREADABLE: &str = "drawing.sheet.unreadable";
    /// A view's model is not among the converted files.
    pub const VIEW_MODEL_MISSING: &str = "drawing.view.model_missing";
    /// The file could not be read to identify it.
    pub const FORMAT_UNREADABLE: &str = "drawing.format.unreadable";
    /// The file has no drawing sheet.
    pub const SHEET_NONE: &str = "drawing.sheet.none";
    /// A sheet's paper size is not in the file; A4 landscape was used.
    pub const SHEET_SIZE_ASSUMED: &str = "drawing.sheet.size_assumed";
    /// A sheet could not be written.
    pub const SHEET_NOT_WRITTEN: &str = "drawing.sheet.not_written";
    /// A view kind SolidCraft's drawing commands cannot take from this file.
    pub const VIEW_UNSUPPORTED_KIND: &str = "drawing.view.unsupported_kind";
    /// A view has no projection direction.
    pub const VIEW_NO_DIRECTION: &str = "drawing.view.no_direction";
    /// A view's scale is outside what SolidCraft takes; it was fitted to the sheet.
    pub const VIEW_SCALE_FITTED: &str = "drawing.view.scale_fitted";
    /// A view's rotation is not carried.
    pub const VIEW_ROTATION_DROPPED: &str = "drawing.view.rotation_dropped";
    /// The up direction of a view was not in the file; it was derived.
    pub const VIEW_UP_ASSUMED: &str = "drawing.view.up_assumed";
    /// A view could not be written.
    pub const VIEW_NOT_WRITTEN: &str = "drawing.view.not_written";
    /// A view draws the whole converted model, not only the objects the source named.
    pub const VIEW_SOURCE_WHOLE_MODEL: &str = "drawing.view.source_whole_model";
    /// Dimensions are not written yet.
    pub const DIMENSION_UNSUPPORTED: &str = "drawing.dimension.unsupported";
    /// Notes, balloons, leaders, symbols and images are not written yet.
    pub const ANNOTATION_UNSUPPORTED: &str = "drawing.annotation.unsupported";
    /// A page template (border and title block) is not carried; SolidCraft's own is used.
    pub const TEMPLATE_NOT_CARRIED: &str = "drawing.template.not_carried";
    /// No drawing could be written: SolidCraft's command line is not available.
    pub const WRITE_UNAVAILABLE: &str = "drawing.write.unavailable";
    /// SolidCraft refused the drawing commands.
    pub const WRITE_REFUSED: &str = "drawing.write.refused";
    /// The converted model is not a SolidCraft design, so no drawing can be added to it.
    pub const WRITE_NO_DESIGN: &str = "drawing.write.no_design";
    /// More objects than Dutchman reads from one drawing.
    pub const LIMIT: &str = "drawing.limit";
    /// A projection group's view is written as a view of its own, not projected from its
    /// group's front view; it keeps its direction, place and scale.
    pub const VIEW_WRITTEN_AS_BASE: &str = "drawing.view.written_as_base";
    /// A note could not be written.
    pub const NOTE_NOT_WRITTEN: &str = "drawing.note.not_written";
    /// A note's rotation on the page is not carried; it is written level.
    pub const NOTE_ROTATION_DROPPED: &str = "drawing.note.rotation_dropped";
    /// A note's font, color, line spacing and style are not carried.
    pub const NOTE_STYLE_NOT_CARRIED: &str = "drawing.note.style_not_carried";
}

/// What the contents of a file say it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sniff {
    /// The container or text family the bytes are: `compound_document`, `zip`, `dwg`, `dxf`,
    /// `text`, or `unknown`.
    pub family: &'static str,
    /// The version the file names itself, when it does (`AC1032` for a DWG).
    pub version: Option<String>,
    /// A plain description of the version, when known.
    pub version_name: Option<&'static str>,
    /// Whether the contents are what the format's suffix names.
    pub matches_suffix: bool,
    /// Whether a compound document holds Solid Edge's draft stream.
    pub solid_edge_draft: bool,
    /// Bytes read.
    pub size: u64,
}

const HEAD: usize = 1 << 20;

/// Identifies `format`'s file at `path` from its first bytes.
pub fn sniff(format: Format, path: &Path) -> Result<Sniff, std::io::Error> {
    let file = std::fs::File::open(path)?;
    let size = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut head = Vec::new();
    file.take(HEAD as u64).read_to_end(&mut head)?;
    Ok(sniff_bytes(format, &head, size))
}

/// [`sniff`] on the first bytes of a file of `size` bytes.
pub fn sniff_bytes(format: Format, head: &[u8], size: u64) -> Sniff {
    let starts = |magic: &[u8]| head.starts_with(magic);
    let mut sniff = Sniff {
        family: "unknown",
        version: None,
        version_name: None,
        matches_suffix: false,
        solid_edge_draft: false,
        size,
    };
    if starts(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]) {
        sniff.family = "compound_document";
        sniff.solid_edge_draft = utf16_contains(head, "Draft")
            && utf16_contains(head, "Solid Edge")
            || utf16_contains(head, "SolidEdge");
        sniff.matches_suffix = match format {
            Format::SolidEdgeDrawing => sniff.solid_edge_draft,
            _ => matches!(
                format,
                Format::InventorDrawing | Format::SolidWorksDrawing | Format::DwgDrawing
            ),
        };
    } else if starts(b"PK\x03\x04") || starts(b"PK\x05\x06") {
        sniff.family = "zip";
        sniff.matches_suffix = matches!(
            format,
            Format::FusionDrawing | Format::SolidWorksDrawing | Format::InventorDrawing
        );
    } else if starts(b"AC10") && head.len() >= 6 {
        let version = String::from_utf8_lossy(head.get(..6).unwrap_or_default()).into_owned();
        sniff.version_name = dwg_version(&version);
        sniff.version = Some(version);
        sniff.family = "dwg";
        sniff.matches_suffix = format == Format::DwgDrawing;
    } else if starts(b"AutoCAD Binary DXF") || looks_like_dxf(head) {
        sniff.family = "dxf";
        sniff.matches_suffix = format == Format::DxfDrawing;
    } else if head.first().is_some_and(|b| *b == b'{' || *b == b'<')
        || std::str::from_utf8(head).is_ok_and(|text| text.trim_start().starts_with(['{', '<']))
    {
        sniff.family = "text";
        sniff.matches_suffix = format == Format::FusionDrawing;
    }
    sniff
}

fn utf16_contains(bytes: &[u8], needle: &str) -> bool {
    let wide: Vec<u8> = needle.encode_utf16().flat_map(u16::to_le_bytes).collect();
    !wide.is_empty()
        && bytes
            .windows(wide.len())
            .any(|window| window == wide.as_slice())
}

fn looks_like_dxf(head: &[u8]) -> bool {
    let text = String::from_utf8_lossy(head);
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    lines.next() == Some("0") && lines.next() == Some("SECTION")
}

fn dwg_version(version: &str) -> Option<&'static str> {
    Some(match version {
        "AC1006" => "AutoCAD R10",
        "AC1009" => "AutoCAD R11/R12",
        "AC1012" => "AutoCAD R13",
        "AC1014" => "AutoCAD R14",
        "AC1015" => "AutoCAD 2000",
        "AC1018" => "AutoCAD 2004",
        "AC1021" => "AutoCAD 2007",
        "AC1024" => "AutoCAD 2010",
        "AC1027" => "AutoCAD 2013",
        "AC1032" => "AutoCAD 2018",
        _ => return None,
    })
}

/// What to tell a user whose drawing is recognized but whose sheets are not read yet. The
/// result card shows it under the line that says the sheets are not supported yet, and above
/// the help steps that ask for a PDF or DXF export, so it says only what was not done.
pub fn not_decoded_message(format: Format) -> String {
    format!("{}: no drawing was written.", format.name())
}

/// One view to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewPlan {
    /// The view's name in the source.
    pub name: String,
    /// Where its centre goes, in paper millimetres from the sheet's lower-left corner.
    pub position_mm: [f64; 2],
    /// The scale as paper:model text, when SolidCraft takes it.
    pub scale: Option<String>,
    /// The line of sight, from the viewer into the model.
    pub direction: [f64; 3],
    /// The way up the paper.
    pub up: [f64; 3],
    /// When the view is projected from another view of its sheet, which one and on which side.
    pub projected: Option<Projected>,
}

/// First- or third-angle projection: which side of its parent a projected view sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Angle {
    /// The view of the model's right side sits on the parent's left.
    First,
    /// The view of the model's right side sits on the parent's right.
    Third,
}

impl Angle {
    /// The name SolidCraft's drawing commands take.
    pub fn as_str(self) -> &'static str {
        match self {
            Angle::First => "first",
            Angle::Third => "third",
        }
    }
}

/// The side of its parent a projected view sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Left of the parent.
    Left,
    /// Right of the parent.
    Right,
    /// Above the parent.
    Above,
    /// Below the parent.
    Below,
}

impl Side {
    /// The name SolidCraft's drawing commands take.
    pub fn as_str(self) -> &'static str {
        match self {
            Side::Left => "left",
            Side::Right => "right",
            Side::Above => "above",
            Side::Below => "below",
        }
    }
}

/// A view projected from another view of the same sheet. SolidCraft derives its direction from
/// the parent's and the drawing's [`Angle`], and its scale from the parent's unless it has its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Projected {
    /// The parent view's index in its sheet's views; the parent is never projected itself.
    pub parent: usize,
    /// The side of the parent it sits on.
    pub side: Side,
}

/// One free text note to write on a sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct NotePlan {
    /// The note's name in the source.
    pub name: String,
    /// Where its center goes, in paper millimeters from the sheet's lower-left corner.
    pub position_mm: [f64; 2],
    /// The text, one line per source line.
    pub text: String,
    /// The height of a capital letter in millimetres, when the source gives a text size.
    pub cap_mm: Option<f64>,
}

/// One sheet to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetPlan {
    /// The sheet's name in the source.
    pub name: String,
    /// The paper, width and height in millimetres, when the source says.
    pub size_mm: Option<[f64; 2]>,
    /// The views kept, in source order.
    pub views: Vec<ViewPlan>,
    /// The free text notes kept, in source order.
    pub notes: Vec<NotePlan>,
}

/// What a file's drawing holds that can be written, and counts of what was read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// The sheets, in source order.
    pub sheets: Vec<SheetPlan>,
    /// Pages read, kept or not.
    pub sheets_read: usize,
    /// Views read, kept or not.
    pub views_read: usize,
    /// Views read by kind: base, projected, section, detail, other.
    pub by_kind: [usize; 5],
    /// Dimensions read.
    pub dimensions_read: usize,
    /// Notes, balloons, leaders, symbols and images read.
    pub annotations_read: usize,
    /// The drawing's projection angle, set when a view is written as projected.
    pub projection: Option<Angle>,
}

/// The scale as `paper:model` text within SolidCraft's 1:100000 to 1000:1.
pub fn scale_text(scale: f64) -> Option<String> {
    if !scale.is_finite() || !(1e-5..=1000.0).contains(&scale) {
        return None;
    }
    let trimmed = |value: f64| {
        let text = format!("{value:.6}");
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    };
    Some(if scale >= 1.0 {
        format!("{}:1", trimmed(scale))
    } else {
        format!("1:{}", trimmed(1.0 / scale))
    })
}

/// Reads the pages of a drawing into a plan of sheets and views. Drawings are not read through
/// the design layer yet: the plan is empty, and `report` says so under [`code::FORMAT_NOT_DECODED`].
pub fn plan(model: &Model, report: &mut Report) -> Plan {
    if !model.ir.model.drawings.is_empty() {
        report.push_coded(
            Severity::Dropped,
            "drawing",
            code::FORMAT_NOT_DECODED,
            "drawings are not read through the design layer yet; no sheet or view was written",
        );
    }
    Plan::default()
}

/// The loss stage the drawing codes are recorded at.
pub const STAGE: Stage = Stage::Map;
