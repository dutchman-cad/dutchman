//! The colors, opacity, visibility, names, and materials of a saved design, applied after the
//! bodies are built. They go on the rebuilt history and on the finished shape alike.
//!
//! FreeCAD saves colors with its window's view objects. The macro also keeps every value in
//! document properties, which are saved without a window.

use std::sync::Arc;

use dutchman_core::Error;
use dutchman_solidcraft::saved::{PlacedLooks, SavedLooks, SavedPaint, SavedPlacement};
use serde_json::{json, Value};

use crate::{generate, FreeCadWriter};

/// Marks what a component's steps make, so that only those take its looks.
pub(crate) const BEFORE: &str = "looks_before = set(obj.Name for obj in doc.Objects)\n";

impl FreeCadWriter {
    /// Applies `looks` to what the macro builds.
    pub fn looks(mut self, looks: Arc<SavedLooks>) -> Self {
        self.looks = Some(looks);
        self
    }

    /// Adds the looks to the end of a macro of one history. `places` are the components and
    /// places the history stands for; `in_design` says it is built where the design has them.
    /// `component` names a component to put the bodies in.
    pub fn append_looks(
        &self,
        script: &mut Vec<u8>,
        places: &[(u64, usize, &SavedPlacement)],
        in_design: bool,
        component: Option<&str>,
    ) -> Result<(), Error> {
        let Some(looks) = &self.looks else {
            return Ok(());
        };
        let mut all = PlacedLooks {
            hidden: false,
            bodies: Vec::new(),
        };
        for (of, index, placement) in places {
            let placed = looks.placed(*of, *index, placement, in_design);
            let hidden = placed.hidden;
            all.bodies.extend(placed.bodies.into_iter().map(|mut body| {
                body.hidden |= hidden;
                body
            }));
        }
        if all.bodies.is_empty() {
            return Ok(());
        }
        script.extend_from_slice(PRELUDE.as_bytes());
        script.extend_from_slice(b"looks_before = set()\n");
        script.extend_from_slice(call(&all, component)?.as_bytes());
        Ok(())
    }
}

fn channels(color: [u8; 3]) -> Value {
    json!(color.map(|channel| f64::from(channel) / 255.0))
}

/// The line that applies `placed` to the objects made since `looks_before`.
pub(crate) fn call(placed: &PlacedLooks, component: Option<&str>) -> Result<String, Error> {
    let bodies: Vec<Value> = placed
        .bodies
        .iter()
        .map(|body| {
            let faces: Vec<Value> = body
                .faces
                .iter()
                .map(|face| {
                    let SavedPaint { color, opacity } = face.paint;
                    json!({"points": face.points, "color": channels(color), "alpha": opacity})
                })
                .collect();
            json!({
                "name": body.name,
                "color": body.color.map(channels),
                "alpha": body.opacity,
                "faces": faces,
                "material": body.material.as_ref().map(|material| &material.name),
                "density": body.material.as_ref().map(|m| m.density_g_cm3 * 1000.0),
                "hidden": body.hidden,
                "volume": body.measure.map(|(volume, _)| volume),
                "center": body.measure.map(|(_, center)| center),
            })
        })
        .collect();
    let data = json!({"hidden": placed.hidden, "component": component, "bodies": bodies});
    Ok(format!(
        "dutchman_looks(looks_before, {})\n",
        generate::data(&data)?
    ))
}

pub(crate) const PRELUDE: &str = include_str!("looks.py");

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use dutchman_core::Report;
    use dutchman_solidcraft::saved;

    use super::*;

    fn design() -> saved::SavedDesign {
        let design = json!({"format": "solidcraft/98", "name": "Ball", "features": [
            {"id": 1, "name": "Ball", "type": "sphere", "center": [0, 0, 0],
             "radius": "5 mm", "body_names": ["Marble"]}],
            "appearances": {"bodies": {"Marble": {"color": [255, 0, 0], "opacity": 0.5}}},
            "materials": {"Marble": "Glass"}});
        saved::read(&serde_json::to_vec(&design).unwrap()).unwrap()
    }

    fn written(writer: &FreeCadWriter) -> String {
        let design = design();
        let part = design.parts.first().unwrap();
        let mut out = Vec::new();
        writer
            .write_parts(&[(part, None)], &mut out, &mut Report::default())
            .unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn a_macro_applies_looks_only_when_it_is_given_them() {
        assert!(!written(&FreeCadWriter::new()).contains("dutchman_looks"));
        let script = written(&FreeCadWriter::new().looks(Arc::new(design().looks)));
        assert_eq!(script.matches("def dutchman_looks(").count(), 1);
        assert_eq!(script.matches("\ndutchman_looks(looks_before, ").count(), 1);
        // Density in kg/m3 and opacity, as the macro writes numbers.
        for value in [
            "Marble",
            "Glass",
            "2.50000000000000000e3",
            "5.00000000000000000e-1",
        ] {
            assert!(script.contains(value), "{value}");
        }
    }

    #[test]
    fn one_history_takes_the_looks_at_its_end() {
        let design = design();
        let part = design.parts.first().unwrap();
        let writer = FreeCadWriter::new().looks(Arc::new(design.looks.clone()));
        let mut script = b"built\n".to_vec();
        let places: Vec<_> = part
            .placements
            .iter()
            .enumerate()
            .map(|(index, placement)| (part.component, index, placement))
            .collect();
        writer
            .append_looks(&mut script, &places, true, Some("Toy"))
            .unwrap();
        let script = String::from_utf8(script).unwrap();
        assert!(script.starts_with("built\n"));
        assert!(script.contains("looks_before = set()\ndutchman_looks("));
        assert!(script.contains("Toy"));
    }
}
