//! Whether a written part is clearly smaller than the mesh its file keeps for the screen.
//!
//! A reader can miss a whole body without noticing, and then everything it read is there. The
//! file's own mesh still shows the body: beside the others it makes the part larger, and
//! inside them it adds area. Only a smaller result counts. The mesh follows curves with
//! straight chords, so its area is a little under the exact one, never clearly over.

use cadmpeg_ir::declared_measures::{DeclaredQuantity, DeclaredTarget};
use cadmpeg_ir::topology::BodyKind;
use dutchman_core::{Area, MissingGeometry, Model, PreviewArea, PreviewSize, Size};

use crate::tolerances::{POSITION_MIN_MM, PREVIEW_AREA_RELATIVE, PREVIEW_SIZE_RELATIVE};
use crate::verify::Opened;

/// Adds to `found`, which says that nothing is missing, what the display mesh of `model` shows
/// beyond the `opened` result.
pub(crate) fn compare(model: &Model, opened: &Opened, found: MissingGeometry) -> MissingGeometry {
    if !found.is_none() {
        return found;
    }
    let Some(preview) = model.display_preview() else {
        return found;
    };
    let preview_size = opened
        .size
        .filter(|written| larger(preview.size, *written))
        .map(|written| PreviewSize {
            preview: Size::from_mm(preview.size),
            written: Size::from_mm(written),
        });
    let allowed = preview.area * PREVIEW_AREA_RELATIVE;
    let preview_area = opened
        .area
        .filter(|written| preview.area - written > allowed)
        .map(|written| PreviewArea {
            preview: Area::from_mm2(preview.area),
            written: Area::from_mm2(written),
            // The saved area can be older than the bodies, so alone it says nothing. It is
            // named only when it agrees with the mesh and not with the result.
            stated: stated_area(model)
                .filter(|(stated, precision)| {
                    (stated - preview.area).abs() <= allowed + precision
                        && stated - precision - written > allowed
                })
                .map(|(stated, _)| Area::from_mm2(stated)),
        });
    MissingGeometry {
        preview_size,
        preview_area,
        ..found
    }
}

/// Whether an assembly's `part` needs opening on its own: its mesh shows an area apart from
/// every body that was read, or reaches past their corners with one. Opening the part settles
/// it.
pub(crate) fn in_doubt(part: &Model) -> bool {
    part.display_preview().is_some_and(|preview| {
        preview.apart > preview.area * PREVIEW_AREA_RELATIVE
            || (preview.apart > 0.0 && larger(preview.size, preview.corners))
    })
}

/// Whether the box `shown` is clearly larger than `held`. The sides are compared by length,
/// since a part can be written with another axis up.
fn larger(mut shown: [f64; 3], mut held: [f64; 3]) -> bool {
    shown.sort_by(f64::total_cmp);
    held.sort_by(f64::total_cmp);
    let diagonal = shown.iter().map(|side| side * side).sum::<f64>().sqrt();
    let allowed = (diagonal * PREVIEW_SIZE_RELATIVE).max(POSITION_MIN_MM);
    shown
        .iter()
        .zip(held)
        .any(|(shown, held)| shown - held > allowed)
}

/// The area the source states for all its solids together, and how far off its rounding can be.
fn stated_area(model: &Model) -> Option<(f64, f64)> {
    let mut areas = model
        .ir
        .model
        .declared_measures
        .iter()
        .filter_map(|measure| {
            let DeclaredQuantity::SolidArea { value } = &measure.quantity else {
                return None;
            };
            let whole = match &measure.target {
                DeclaredTarget::Bodies { bodies } => model
                    .ir
                    .geometry
                    .bodies
                    .iter()
                    .filter(|body| body.kind == BodyKind::Solid)
                    .all(|body| bodies.contains(&body.id)),
                DeclaredTarget::Definition { .. } => model.ir.model.product_definitions.len() == 1,
                _ => false,
            };
            let precision = measure.precision.map_or(0.0, |precision| precision.get());
            whole.then(|| (value.get(), precision))
        });
    let area = areas.next()?;
    areas.next().is_none().then_some(area)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::declared_measures::{DeclaredMeasure, MeasureBasis};
    use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal};
    use dutchman_core::{Preview, Report};

    const EXPORT: &str =
        "Export the part as STEP from the program that made it to get the whole shape.";

    /// A part whose mesh has this size and area.
    fn shown(size: [f64; 3], area: f64) -> Model {
        let mut model = crate::testing::cube();
        model.name = "Cover".to_owned();
        model.preview = Some(Preview {
            size,
            area,
            corners: size,
            apart: 0.0,
        });
        model
    }

    fn written(size: [f64; 3], area: f64) -> Opened {
        Opened {
            bodies: 1,
            with_volume: 1,
            faces: Some(6),
            volume: 1000.0,
            size: Some(size),
            area: Some(area),
            ..Opened::default()
        }
    }

    fn message(model: &Model, opened: &Opened) -> Option<String> {
        let mut report = Report::default();
        crate::missing::opened(model, opened, &mut report);
        report.missing_geometry_message()
    }

    fn state(model: &mut Model, area: f64, precision: f64) {
        let bodies = model
            .ir
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect();
        model.ir.model.declared_measures = vec![DeclaredMeasure::new(
            "synthetic:data:declared_measure#area".try_into().unwrap(),
            DeclaredTarget::Bodies { bodies },
            DeclaredQuantity::SolidArea {
                value: FiniteReal::new(area).unwrap(),
            },
        )
        .with_basis(MeasureBasis::Cache)
        .with_precision(NonNegativeReal::new(precision).unwrap())];
    }

    #[test]
    fn a_part_smaller_than_its_mesh_gives_both_sizes() {
        let model = shown([10.0, 97.0, 24.0], 8000.0);
        assert_eq!(
            message(&model, &written([10.0, 20.0, 5.0], 700.0)),
            Some(format!("geometry is missing from \"Cover\": the preview in the file measures 10.0 × 97.0 × 24.0 mm, the result only 10.0 × 20.0 × 5.0 mm. {EXPORT}"))
        );
        // A thin body far away adds size, but hardly any area.
        assert!(message(&model, &written([10.0, 20.0, 24.0], 7990.0)).is_some());
    }

    #[test]
    fn a_body_lost_inside_another_gives_both_areas() {
        let size = [10.0, 20.0, 5.0];
        assert_eq!(
            message(&shown(size, 900.0), &written(size, 700.0)),
            Some(format!("geometry is missing from \"Cover\": the preview in the file has an area of 900.0 mm², the result only 700.0 mm². {EXPORT}"))
        );
    }

    #[test]
    fn a_part_as_large_as_its_mesh_is_complete() {
        let model = shown([10.0, 20.0, 5.0], 700.0);
        for (size, area) in [
            ([10.0, 20.0, 5.0], 700.0),
            // Written with another axis up.
            ([20.0, 5.0, 10.0], 700.0),
            // Slightly smaller, and larger, as a mesh of a curved part is.
            ([9.9, 19.8, 4.9], 690.0),
            ([11.0, 21.0, 6.0], 760.0),
        ] {
            assert_eq!(message(&model, &written(size, area)), None, "{size:?}");
        }
        // Just past each tolerance.
        assert!(message(&model, &written([10.0, 19.7, 5.0], 700.0)).is_some());
        assert!(message(&model, &written([10.0, 20.0, 5.0], 685.0)).is_some());
    }

    #[test]
    fn without_a_mesh_or_a_measure_nothing_is_said() {
        let mut model = shown([10.0, 97.0, 24.0], 8000.0);
        let unmeasured = Opened {
            size: None,
            area: None,
            ..written([0.0; 3], 0.0)
        };
        assert_eq!(message(&model, &unmeasured), None);
        model.preview = None;
        assert_eq!(message(&model, &written([10.0, 20.0, 5.0], 700.0)), None);
    }

    #[test]
    fn a_stated_area_only_confirms_the_mesh() {
        let size = [10.0, 20.0, 5.0];
        // Older than the bodies: the mesh and the result agree, so it does not count.
        let mut whole = shown(size, 700.0);
        state(&mut whole, 5000.0, 0.5);
        assert_eq!(message(&whole, &written(size, 700.0)), None);
        whole.preview = None;
        assert_eq!(message(&whole, &written(size, 700.0)), None);

        let said = |stated: f64, precision: f64| {
            let mut model = shown(size, 900.0);
            state(&mut model, stated, precision);
            message(&model, &written(size, 700.0)).unwrap()
        };
        let confirmed = "the result only 700.0 mm². The area saved in the file, ";
        assert!(
            said(901.0, 0.5).contains(&format!("{confirmed}901.0 mm², agrees with the preview."))
        );
        // Stale, or too coarse to tell the two apart: not named, and the mesh still decides.
        for (stated, precision) in [(5000.0, 0.5), (700.0, 0.5), (1000.0, 500.0)] {
            let text = said(stated, precision);
            assert!(text.contains("the result only 700.0 mm². Export"), "{text}");
        }
    }

    #[test]
    fn what_is_known_to_be_missing_is_said_instead() {
        let model = shown([10.0, 97.0, 24.0], 8000.0);
        let opened = Opened {
            with_volume: 0,
            ..written([10.0, 20.0, 5.0], 700.0)
        };
        assert_eq!(
            message(&model, &opened).as_deref(),
            Some("\"Cover\" opens as an open surface, not a solid.")
        );
    }

    #[test]
    fn a_part_of_an_assembly_is_opened_when_its_mesh_shows_more() {
        let doubt = |apart: f64, corners: [f64; 3]| {
            let mut model = shown([10.0, 20.0, 5.0], 700.0);
            if let Some(preview) = &mut model.preview {
                preview.apart = apart;
                preview.corners = corners;
            }
            in_doubt(&model)
        };
        let size = [10.0, 20.0, 5.0];
        assert!(!doubt(0.0, size));
        // A round face reaches past its corners.
        assert!(!doubt(0.0, [10.0, 0.0, 5.0]));
        assert!(!doubt(5.0, size));
        assert!(doubt(5.0, [10.0, 0.0, 5.0]));
        assert!(doubt(100.0, size));
    }
}
