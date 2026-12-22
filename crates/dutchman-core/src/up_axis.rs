//! Which way is up in a source design, where that was learned, and what a conversion did
//! about it.
//!
//! A source states its up axis through some origin: the design file itself (Fusion), the Fusion
//! exporter's export manifest, or the SolidWorks format convention. [`SourceUpAxis::Unknown`]
//! never stands for a guess: the format fallback is reported separately from a file statement.

use serde_json::{json, Value};

/// The up axis a source states.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SourceUpAxis {
    /// +Y is up: the design is stood upright by rotating +90 degrees about X.
    Y,
    /// +Z is up: SolidCraft's own convention.
    Z,
    /// Nothing states it.
    #[default]
    Unknown,
}

impl SourceUpAxis {
    /// The name used in reports.
    pub fn name(self) -> &'static str {
        match self {
            Self::Y => "y",
            Self::Z => "z",
            Self::Unknown => "unknown",
        }
    }
}

/// Where a stated up axis came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UpAxisOrigin {
    /// The Fusion exporter's `manifest.json`.
    ExportManifest,
    /// The design file itself.
    File,
    /// The source format's documented coordinate convention.
    FormatConvention,
    /// Nothing stated it.
    #[default]
    None,
}

impl UpAxisOrigin {
    /// The name used in reports.
    pub fn name(self) -> &'static str {
        match self {
            Self::ExportManifest => "export_manifest",
            Self::File => "file",
            Self::FormatConvention => "format_convention",
            Self::None => "none",
        }
    }

    fn phrase(self) -> &'static str {
        match self {
            Self::ExportManifest => "the export",
            Self::File => "the file",
            Self::FormatConvention => "the format convention",
            Self::None => "nothing",
        }
    }
}

/// An up axis a source states (or doesn't), with its origin.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpAxisFinding {
    /// The stated axis.
    pub axis: SourceUpAxis,
    /// Where it was read.
    pub origin: UpAxisOrigin,
    /// Why the axis is unknown, when it is.
    pub reason: Option<String>,
}

impl UpAxisFinding {
    /// An axis stated by `origin`.
    pub fn stated(axis: SourceUpAxis, origin: UpAxisOrigin) -> Self {
        Self {
            axis,
            origin,
            reason: None,
        }
    }

    /// No up axis is stated, for `reason`.
    pub fn unknown(origin: UpAxisOrigin, reason: impl Into<String>) -> Self {
        Self {
            axis: SourceUpAxis::Unknown,
            origin,
            reason: Some(reason.into()),
        }
    }
}

/// The up axis the decoded design states itself, as cadmpeg's CADIR carries it. `None` when
/// the file states none. This is the one place that reads it.
pub(crate) fn from_file(model: &crate::Model) -> Option<UpAxisFinding> {
    let axis = match model.ir.up_axis? {
        cadmpeg_ir::up_axis::UpAxis::Y => SourceUpAxis::Y,
        cadmpeg_ir::up_axis::UpAxis::Z => SourceUpAxis::Z,
    };
    Some(UpAxisFinding::stated(axis, UpAxisOrigin::File))
}

/// The report subject of the note on a circuit board that an earlier version would have stood
/// up, so that an update of such a board can keep it standing.
pub const BOARD_ORIENTATION: &str = "board orientation";

/// Records the up axis of a design read without its export folder: the file's own statement,
/// or its format's convention. Formats that state no up axis record nothing.
pub(crate) fn record(format: crate::Format, model: &crate::Model, report: &mut crate::Report) {
    if matches!(
        format,
        crate::Format::FusionArchive
            | crate::Format::FusionMultiDocument
            | crate::Format::SolidWorksPart
            | crate::Format::SolidWorksAssembly
    ) {
        report.record_up_axis(for_format(format, from_file(model)), None);
    }
}

/// Whether automatic orientation stood the design at `source` up before Dutchman read the up
/// axis from the file itself: the export manifest or the format convention only. `None` for a
/// format with no up axis to state. An update of a design converted then keeps this answer.
pub fn earlier_auto_stands_up(
    source: &std::path::Path,
    project: Option<&std::path::Path>,
) -> Option<bool> {
    let format = crate::Format::from_path(source)?;
    let found = match format {
        crate::Format::FusionArchive | crate::Format::FusionMultiDocument => {
            crate::export_folder::up_axis(source, project)
        }
        crate::Format::SolidWorksPart | crate::Format::SolidWorksAssembly => {
            for_format(format, None)
        }
        _ => return None,
    };
    Some(Orientation::Auto.stands_up(&found))
}

/// Prefer a recorded axis to the SolidWorks coordinate convention.
pub(crate) fn for_format(format: crate::Format, file: Option<UpAxisFinding>) -> UpAxisFinding {
    let fallback = if matches!(
        format,
        crate::Format::SolidWorksPart | crate::Format::SolidWorksAssembly
    ) {
        UpAxisFinding::stated(SourceUpAxis::Y, UpAxisOrigin::FormatConvention)
    } else {
        UpAxisFinding::default()
    };
    resolve(file, fallback)
}

/// The source's up axis: the file's own statement first, then the export manifest's.
pub(crate) fn resolve(file: Option<UpAxisFinding>, manifest: UpAxisFinding) -> UpAxisFinding {
    match file {
        Some(file) if file.axis != SourceUpAxis::Unknown => file,
        _ => manifest,
    }
}

/// What a person asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Orientation {
    /// Stand a design up when its source says it is Y-up; keep the axes otherwise.
    #[default]
    Auto,
    /// Always rotate +90 degrees about X.
    StandUp,
    /// Never rotate.
    KeepAxes,
}

impl Orientation {
    /// The name used in reports and settings.
    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::StandUp => "stand_up",
            Self::KeepAxes => "keep_axes",
        }
    }

    /// Reads a name from [`Orientation::name`].
    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Auto, Self::StandUp, Self::KeepAxes]
            .into_iter()
            .find(|choice| choice.name() == name)
    }

    /// Whether to rotate, given what the source states.
    pub fn stands_up(self, found: &UpAxisFinding) -> bool {
        match self {
            Self::Auto => found.axis == SourceUpAxis::Y,
            Self::StandUp => true,
            Self::KeepAxes => false,
        }
    }

    /// The sentence that says what was done and why.
    pub fn sentence(self, found: &UpAxisFinding) -> String {
        let stands = self.stands_up(found);
        let source = match found.axis {
            SourceUpAxis::Y => format!("{} says this design is Y-up", found.origin.phrase()),
            SourceUpAxis::Z => format!("{} says this design is Z-up", found.origin.phrase()),
            SourceUpAxis::Unknown => match &found.reason {
                Some(reason) => format!("up axis unknown ({reason})"),
                None => "up axis unknown".to_owned(),
            },
        };
        match (self, stands) {
            (Self::Auto, true) => format!("Stood up: {source}"),
            (Self::Auto, false) => format!("Kept the file's axes: {source}"),
            (Self::StandUp, _) => format!("Stood up as asked (--stand-up); {source}"),
            (Self::KeepAxes, _) => format!("Kept the file's axes as asked (--keep-axes); {source}"),
        }
    }
}

/// What a conversion found and did about the up axis.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpAxisReport {
    /// What the source states.
    pub found: UpAxisFinding,
    /// What was asked for, once a writer has acted on it.
    pub applied: Option<(Orientation, bool)>,
    /// Designs of an assembly whose axis differs from the root design's.
    pub disagreement: Option<String>,
}

impl UpAxisReport {
    /// Whether the report has something to say: the source stated or explained its axis, a
    /// design of an assembly disagrees, or a person overrode the automatic choice. A design
    /// from a format that has no up axis to state, converted automatically, says nothing.
    pub fn worth_stating(&self) -> bool {
        self.found.origin != UpAxisOrigin::None
            || self.found.reason.is_some()
            || self.disagreement.is_some()
            || self
                .applied
                .is_some_and(|(mode, _)| mode != Orientation::Auto)
    }

    /// The report's JSON object.
    pub fn json(&self) -> Value {
        let mut out = serde_json::Map::new();
        out.insert("found".to_owned(), json!(self.found.axis.name()));
        out.insert("origin".to_owned(), json!(self.found.origin.name()));
        if let Some(reason) = &self.found.reason {
            out.insert("reason".to_owned(), json!(reason));
        }
        if let Some((mode, stood_up)) = self.applied {
            out.insert("mode".to_owned(), json!(mode.name()));
            out.insert(
                "applied".to_owned(),
                json!(if stood_up { "stood_up" } else { "kept_axes" }),
            );
            out.insert("summary".to_owned(), json!(mode.sentence(&self.found)));
        }
        if let Some(note) = &self.disagreement {
            out.insert("disagreement".to_owned(), json!(note));
        }
        Value::Object(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_format_conventions_and_overrides() {
        use crate::Format;
        for format in [Format::SolidWorksPart, Format::SolidWorksAssembly] {
            let found = for_format(format, None);
            assert_eq!(found.axis, SourceUpAxis::Y);
            assert_eq!(found.origin, UpAxisOrigin::FormatConvention);
            assert!(Orientation::Auto.stands_up(&found));
            assert!(!Orientation::KeepAxes.stands_up(&found));
            let explicit = UpAxisFinding::stated(SourceUpAxis::Z, UpAxisOrigin::File);
            assert_eq!(for_format(format, Some(explicit.clone())), explicit);
            assert!(!Orientation::Auto.stands_up(&explicit));
        }
        for format in [Format::InventorPart, Format::InventorAssembly] {
            let found = for_format(format, None);
            assert_eq!(found.axis, SourceUpAxis::Unknown);
            assert!(!Orientation::Auto.stands_up(&found));
            assert!(Orientation::StandUp.stands_up(&found));
        }
    }

    fn cube() -> crate::Model {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/generated_unit_cube.f3d");
        crate::read(
            crate::Format::FusionArchive,
            &path,
            &mut crate::Report::default(),
        )
        .unwrap()
    }

    #[test]
    fn a_design_that_states_its_axis_needs_no_manifest() {
        use crate::Format;
        let mut model = cube();
        for (stated, axis, stands_up) in [
            (cadmpeg_ir::up_axis::UpAxis::Y, SourceUpAxis::Y, true),
            (cadmpeg_ir::up_axis::UpAxis::Z, SourceUpAxis::Z, false),
        ] {
            model.ir.up_axis = Some(stated);
            for format in [Format::FusionArchive, Format::FusionMultiDocument] {
                let mut report = crate::Report::default();
                record(format, &model, &mut report);
                let found = &report.up_axis().unwrap().found;
                assert_eq!(found, &UpAxisFinding::stated(axis, UpAxisOrigin::File));
                assert_eq!(Orientation::Auto.stands_up(found), stands_up);
                assert!(!Orientation::KeepAxes.stands_up(found));
            }
        }
        assert_eq!(
            Orientation::Auto.sentence(&UpAxisFinding::stated(SourceUpAxis::Y, UpAxisOrigin::File)),
            "Stood up: the file says this design is Y-up"
        );
    }

    #[test]
    fn a_design_that_states_no_axis_keeps_its_axes() {
        let mut model = cube();
        model.ir.up_axis = None;
        assert_eq!(from_file(&model), None);
        let mut report = crate::Report::default();
        record(crate::Format::FusionArchive, &model, &mut report);
        let up = report.up_axis().unwrap();
        assert_eq!(up.found.axis, SourceUpAxis::Unknown);
        assert!(!Orientation::Auto.stands_up(&up.found));
        assert!(!up.worth_stating());
        let mut report = crate::Report::default();
        record(crate::Format::InventorPart, &model, &mut report);
        assert!(report.up_axis().is_none());
    }

    #[test]
    fn the_file_is_asked_before_the_export_manifest() {
        let mut model = cube();
        let manifest = UpAxisFinding::stated(SourceUpAxis::Z, UpAxisOrigin::ExportManifest);
        model.ir.up_axis = None;
        assert_eq!(resolve(from_file(&model), manifest.clone()), manifest);
        model.ir.up_axis = Some(cadmpeg_ir::up_axis::UpAxis::Y);
        assert_eq!(
            resolve(from_file(&model), manifest),
            UpAxisFinding::stated(SourceUpAxis::Y, UpAxisOrigin::File)
        );
    }

    #[test]
    fn earlier_automatic_orientation_never_asked_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let earlier = |name: &str| earlier_auto_stands_up(&dir.path().join(name), None);
        // No export manifest covers it, whatever the file itself states.
        assert_eq!(earlier("part.f3d"), Some(false));
        assert_eq!(earlier("part.sldprt"), Some(true));
        assert_eq!(earlier("part.step"), None);
    }

    #[test]
    fn auto_stands_up_only_a_stated_y() {
        let y = UpAxisFinding::stated(SourceUpAxis::Y, UpAxisOrigin::ExportManifest);
        let z = UpAxisFinding::stated(SourceUpAxis::Z, UpAxisOrigin::File);
        let unknown = UpAxisFinding::unknown(UpAxisOrigin::None, "no manifest");
        assert!(Orientation::Auto.stands_up(&y));
        assert!(!Orientation::Auto.stands_up(&z));
        assert!(!Orientation::Auto.stands_up(&unknown));
        assert!(Orientation::StandUp.stands_up(&z));
        assert!(!Orientation::KeepAxes.stands_up(&y));
        assert_eq!(
            Orientation::Auto.sentence(&y),
            "Stood up: the export says this design is Y-up"
        );
        assert_eq!(
            Orientation::Auto.sentence(&unknown),
            "Kept the file's axes: up axis unknown (no manifest)"
        );
    }
}
