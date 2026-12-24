//! The macro for a saved design whose components stand apart: each is built in its own
//! coordinates, as [`FreeCadWriter::write_history`] writes it, inside a container for every
//! place it stands.

use dutchman_core::{Check, Error, Mode, Outcome, Report};
use dutchman_solidcraft::saved::{Finished, SavedAssembly, SavedPart};
use serde_json::json;

use crate::{generate, joints, looks, run, saved::SKETCHES, FreeCadWriter, SHOW};

/// The largest macro written.
const MAX_SCRIPT: usize = 256 << 20;

impl FreeCadWriter {
    /// Writes one macro for `parts`, each with its own finished shape. A part that is not
    /// placed is left out.
    pub fn write_parts(
        &self,
        parts: &[(&SavedPart, Option<&Finished>)],
        out: &mut dyn std::io::Write,
        report: &mut Report,
    ) -> Result<(), Error> {
        self.write_assembly("", &SavedAssembly::default(), parts, out, report)
    }

    /// As [`Self::write_parts`], then joins the parts of the design `name` as `assembly` says.
    pub fn write_assembly(
        &self,
        name: &str,
        assembly: &SavedAssembly,
        parts: &[(&SavedPart, Option<&Finished>)],
        out: &mut dyn std::io::Write,
        report: &mut Report,
    ) -> Result<(), Error> {
        if self.import_only {
            report.mark_history_not_asked();
        }
        let mut script = generate::PRELUDE.to_owned();
        script.push_str(SKETCHES);
        script.push_str(run::INIT);
        // Each part's macro wraps these functions for its own steps.
        script.push_str("dutchman_rebuild = rebuild\ndutchman_compare = compare_original\n");
        if self.looks.is_some() {
            script.push_str(looks::PRELUDE);
        }
        let none = SavedAssembly::default();
        let assembly = if self.import_only { &none } else { assembly };
        let joined = !assembly.is_empty();
        if joined {
            script.push_str("saved_parts = []\n");
        }
        let mut placed = Vec::new();
        let mut features = Vec::new();
        let mut rebuilt = false;
        let mut stopped = false;
        let mut compared = true;
        for (part, finished) in parts {
            // A part whose placements could not be read says why in its history.
            if part.placements.is_empty() {
                if let Err(why) = &part.mapping.features {
                    return Err(Error::Encode(why.clone()));
                }
                continue;
            }
            let mut own = Report::default();
            let mut one = Vec::new();
            self.write_history(
                &part.name,
                &part.mapping,
                &part.parameters,
                *finished,
                &mut one,
                &mut own,
            )?;
            let one = String::from_utf8(one).map_err(|error| Error::Encode(error.to_string()))?;
            // Without a finished shape, a warning follows the lines that show the document.
            let (body, after) = one
                .strip_prefix(generate::PRELUDE)
                .and_then(|rest| rest.strip_prefix(SKETCHES))
                .and_then(|rest| rest.strip_prefix(run::INIT))
                .and_then(|rest| rest.rsplit_once(SHOW))
                .ok_or_else(|| Error::Encode("a part's macro could not be placed".to_owned()))?;
            for (index, placement) in part.placements.iter().enumerate() {
                let label = if placement.name.is_empty() {
                    &part.name
                } else {
                    &placement.name
                };
                script.push_str(concat!(
                    "rebuild = dutchman_rebuild\n",
                    "compare_original = dutchman_compare\n",
                    "repeat_expected = None\n",
                    "for name in ('original', 'rebuild_bodies'):\n",
                    "    globals().pop(name, None)\n",
                ));
                script.push_str("parents.append(container(\n");
                script.push_str(&generate::quoted(label)?);
                script.push_str(", ");
                script.push_str(&generate::data(&json!(placement.transform))?);
                script.push_str("))\n");
                if joined {
                    script.push_str("saved_parts.append(parents[-1])\n");
                    placed.push(joints::Placed {
                        path: placement.path.clone(),
                        transform: placement.transform,
                    });
                }
                if self.looks.is_some() {
                    script.push_str(looks::BEFORE);
                }
                script.push_str(body);
                script.push_str(after);
                if let Some(all) = &self.looks {
                    let placed = all.placed(part.component, index, placement, false);
                    script.push_str(&looks::call(&placed, None)?);
                }
                script.push_str("parents.pop()\n");
                if script.len() > MAX_SCRIPT {
                    return Err(Error::Encode(
                        "a macro over 256 MiB is not supported yet".to_owned(),
                    ));
                }
            }
            if let Some(outcome) = own.outcome() {
                rebuilt |= outcome.mode == Mode::History;
                stopped |= outcome.mode == Mode::PartialHistory;
                features.extend(outcome.features.iter().cloned().map(|mut feature| {
                    feature.name = Some(format!(
                        "{}: {}",
                        part.name,
                        feature.name.as_deref().unwrap_or(&feature.kind)
                    ));
                    feature
                }));
            }
            compared &= finished.is_some();
            report.append_prefixed(own, &part.name);
        }
        joints::finish(name, assembly, &placed, &mut script, report)?;
        script.push_str(SHOW);
        let (mode, check) = if stopped {
            (
                Mode::PartialHistory,
                Check::Partial(
                    "not every component's history could be rebuilt; run the macro in FreeCAD"
                        .to_owned(),
                ),
            )
        } else if rebuilt {
            let how = if compared {
                "run the macro in FreeCAD; original STEP of each component is retained for comparison and recovery"
            } else {
                "run the macro in FreeCAD; not every component has a finished shape to compare the rebuild with"
            };
            (Mode::History, Check::Unverified(how.to_owned()))
        } else if self.import_only {
            (
                Mode::Import,
                Check::NotApplicable("parts kept as embedded STEP geometry".to_owned()),
            )
        } else {
            (
                Mode::Import,
                Check::Flattened(
                    "no component's history could be rebuilt; parts kept as embedded STEP geometry"
                        .to_owned(),
                ),
            )
        };
        report.set_outcome(Outcome {
            mode,
            check,
            features,
        });
        out.write_all(&script.into_bytes())
            .map_err(|error| Error::Encode(format!("cannot write the FreeCAD macro: {error}")))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use dutchman_solidcraft::saved;

    use super::*;

    #[test]
    fn every_place_a_component_stands_gets_the_part() {
        let design = json!({"format": "solidcraft/98", "name": "Pair", "features": [
            {"id": 1, "name": "Ball", "type": "sphere", "component": 2,
             "center": [0, 0, 0], "radius": "5 mm"}],
            "components": [{"id": 2, "name": "Ball part", "parent": 0}],
            "occurrences": [
                {"id": 3, "component": 2, "name": "Ball part:1"},
                {"id": 4, "component": 2, "name": "Ball part:2", "transform":
                    [[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [30, 0, 0, 1]]}]});
        let design = saved::read(&serde_json::to_vec(&design).unwrap()).unwrap();
        let part = design.parts.first().unwrap();
        let mut out = Vec::new();
        let mut report = Report::default();
        FreeCadWriter::new()
            .write_parts(&[(part, None)], &mut out, &mut report)
            .unwrap();
        let script = String::from_utf8(out).unwrap();
        assert_eq!(script.matches("parents.append(container(").count(), 2);
        assert!(script.contains("Ball part:2"));
        assert_eq!(script.matches(generate::PRELUDE).count(), 1);
        assert_eq!(script.matches(SKETCHES).count(), 1);
        let features = &report.outcome().unwrap().features;
        assert_eq!(
            features.first().unwrap().name.as_deref(),
            Some("Ball part: Ball")
        );
    }
}
