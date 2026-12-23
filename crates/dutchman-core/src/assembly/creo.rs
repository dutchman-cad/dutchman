//! The components a Creo assembly places. cadmpeg reads the assembly's component list: each
//! component's name, whether it is a part or an assembly, and its placement, in millimeters
//! whatever the assembly's own length unit. The list names a component's model, not its file, so
//! the file is the model's name with `.prt` or `.asm`.
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, ProductDefinitionKind, Storage};

use super::*;

/// The code of a component left out because its stored position is not rigid.
const NOT_RIGID: &str = "dutchman/creo.component-not-rigid";
/// The code of the note that part of the component list was not read.
const UNREAD: &str = "dutchman/creo.components-unread";

/// The file a component is read from.
pub(super) struct Component {
    /// Its name without a save number: `BRACKET.prt`.
    pub file: String,
    /// The save number the assembly names, when it names one.
    pub version: Option<String>,
    pub format: Format,
}

/// The definition each occurrence places, by the occurrence's id.
pub(super) struct Components<'a>(BTreeMap<&'a str, &'a ProductDefinition>);

impl<'a> Components<'a> {
    pub fn of(model: &'a Model) -> Self {
        let definitions: BTreeMap<&str, &ProductDefinition> = model
            .ir
            .model
            .product_definitions
            .iter()
            .map(|definition| (definition.id.as_str(), definition))
            .collect();
        Components(
            model
                .ir
                .model
                .occurrences
                .iter()
                .filter_map(|row| {
                    let definition = definitions.get(row.prototype.as_str())?;
                    Some((row.id.as_str(), *definition))
                })
                .collect(),
        )
    }

    /// The file `occurrence` is read from, or why Dutchman cannot tell.
    pub fn file(&self, occurrence: &Value) -> Result<Component, String> {
        let unnamed = || "its part is not in a separate file Dutchman can find".to_owned();
        let definition = occurrence
            .get("id")
            .and_then(Value::as_str)
            .and_then(|id| self.0.get(id))
            .ok_or_else(unnamed)?;
        let Storage::External(ExternalDocument {
            object, version, ..
        }) = &definition.storage
        else {
            return Err(unnamed());
        };
        let name = object
            .as_ref()
            .map(|object| object.as_str())
            .or(definition.source_name.as_deref())
            .ok_or_else(unnamed)?;
        let (extension, format) = match definition.kind {
            Some(ProductDefinitionKind::Part) => ("prt", Format::CreoPart),
            Some(ProductDefinitionKind::Assembly) => ("asm", Format::CreoAssembly),
            _ => {
                return Err(format!(
                    "{name}: only parts and assemblies are read; this type of component is not \
                     supported yet"
                ))
            }
        };
        // The row names another model as its family: the file holds that one, not this version.
        if definition.unstated.is_some() {
            return Err(format!(
                "{name}: a version from a Creo family table is not supported yet; export a STEP \
                 file from Creo to keep it"
            ));
        }
        Ok(Component {
            file: format!("{name}.{extension}"),
            version: version.as_ref().map(|version| version.as_str().to_owned()),
            format,
        })
    }
}

/// The files the assembly `model` in `folder` places, those that are there.
pub(crate) fn references(model: &Model, finder: &Finder, folder: &Path) -> BTreeSet<PathBuf> {
    let components = Components::of(model);
    components
        .0
        .keys()
        .take(MAX_PLACEMENTS)
        .filter_map(|id| components.file(&serde_json::json!({ "id": id })).ok())
        .filter_map(|part| {
            finder
                .creo(&part.file, part.version.as_deref(), folder)
                .ok()
        })
        .map(|found| found.path)
        .collect()
}

/// Leaves out a component whose stored position is not a rotation and a translation.
pub(super) fn leave_out_not_rigid(
    report: &mut Report,
    left_out: &mut Vec<LeftOut>,
    (subject, name, file): (&str, Option<String>, Option<&str>),
    why: &str,
) {
    let reason = format!(
        "its stored position is not a rotation and a translation ({why}), so it is left out"
    );
    report.push_coded_at(
        Stage::Map,
        Severity::Dropped,
        subject,
        NOT_RIGID,
        reason.clone(),
    );
    left_out.push(LeftOut {
        name,
        file: file.map(str::to_owned),
        reason,
        stage: Stage::Map,
    });
}

/// What cadmpeg says about components it read no placement for. Its report is the only record of
/// them: a refused row leaves no occurrence, and a broken list ends at its first unread row.
#[derive(Debug, Default, PartialEq)]
struct Lost {
    /// Rows whose stored position is not rigid, by the component's number in the assembly.
    not_rigid: Vec<String>,
    /// Whether part of the list was not read.
    unread: bool,
    /// How many rows the list declares beyond those read.
    rows: usize,
}

fn lost(report: &Report) -> Lost {
    let mut lost = Lost::default();
    for loss in report.losses() {
        let detail = loss.detail.as_str();
        match loss.code.as_deref() {
            Some("decode/record.unreadable" | "decode/record.undecoded") => {
                if let Some(rest) = detail.strip_prefix("record creo:model:occurrence#member-") {
                    let number = rest
                        .split(|c: char| !c.is_ascii_digit())
                        .next()
                        .unwrap_or_default();
                    lost.not_rigid.push(number.to_owned());
                } else if detail.starts_with("part component-rows ")
                    || detail.starts_with("part component-table ")
                {
                    lost.unread = true;
                    lost.rows = lost.rows.saturating_add(missing_rows(detail));
                }
            }
            Some("creo/assembly.member-table-incomplete" | "creo/assembly.member-table-unread") => {
                lost.unread = true;
                lost.rows = lost.rows.saturating_add(missing_rows(detail));
            }
            _ => {}
        }
    }
    lost
}

/// N - M in "declares N row(s); M row(s) decoded before …"; 0 when the note gives no counts.
fn missing_rows(detail: &str) -> usize {
    let leading = |text: &str| {
        text.split(|c: char| !c.is_ascii_digit())
            .next()
            .and_then(|digits| digits.parse::<usize>().ok())
    };
    (|| {
        let (_, rest) = detail.split_once(" declares ")?;
        let (_, read) = rest.split_once("; ")?;
        Some(leading(rest)?.saturating_sub(leading(read)?))
    })()
    .unwrap_or(0)
}

/// Reports the components cadmpeg read no placement for, and counts them as left out.
pub(super) fn leave_out_lost(report: &mut Report, left_out: &mut Vec<LeftOut>) {
    let lost = lost(report);
    for number in &lost.not_rigid {
        let name = format!("component {number}");
        leave_out_not_rigid(
            report,
            left_out,
            (&name, Some(name.clone()), None),
            "it is scaled, mirrored, or skewed",
        );
    }
    if !lost.unread {
        return;
    }
    // The count is the file's own claim, so it is capped as placements are.
    let rows = lost.rows.min(MAX_PLACEMENTS);
    let detail = if rows == 0 {
        "part of the assembly's component list could not be read, so components may be missing"
            .to_owned()
    } else {
        format!(
            "{rows} {} of the assembly's component list could not be read, so {} left out",
            if rows == 1 { "row" } else { "rows" },
            if rows == 1 {
                "that component is"
            } else {
                "those components are"
            },
        )
    };
    report.push_coded_at(Stage::Decode, Severity::Dropped, "assembly", UNREAD, detail);
    left_out.extend((0..rows).map(|_| LeftOut {
        name: None,
        file: None,
        reason: "its row in the assembly's component list could not be read".to_owned(),
        stage: Stage::Decode,
    }));
}

/// The files of the components in `left_out`, for the message of an assembly that places none:
/// `: BRACKET.prt, PIN.prt, and 3 more`. Empty when none has a file.
pub(super) fn file_names(left_out: &[LeftOut]) -> String {
    const NAMED: usize = 10;
    let files: BTreeSet<&str> = left_out
        .iter()
        .filter_map(|left| left.file.as_deref())
        .collect();
    let mut names: Vec<String> = files.iter().take(NAMED).map(|f| (*f).to_owned()).collect();
    if let Some(more) = files.len().checked_sub(NAMED).filter(|more| *more > 0) {
        names.push(format!("and {more} more"));
    }
    if names.is_empty() {
        return String::new();
    }
    format!(": {}", names.join(", "))
}

/// Says that bodies the assembly file itself holds are not written.
pub(super) fn note_own_bodies(model: &Model, report: &mut Report) {
    let bodies = model.ir.geometry.bodies.len();
    if bodies > 0 {
        report.push_at(
            Stage::Map,
            Severity::Dropped,
            "assembly",
            format!(
                "{bodies} {} the assembly file itself holds {} left out: only the parts in their \
                 own files are supported yet",
                if bodies == 1 { "body" } else { "bodies" },
                if bodies == 1 { "is" } else { "are" },
            ),
        );
    }
}

#[cfg(test)]
#[path = "creo_tests.rs"]
mod tests;
