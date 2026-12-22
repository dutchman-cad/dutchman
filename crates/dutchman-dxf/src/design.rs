//! Experimental scoped DXF read. The converter continues to call `pages`.
//!
//! Paper coordinates and measurements are the pinned model drawing facts,
//! admitted by core's drawing reader, rather than authoring design frames.

use std::collections::BTreeMap;

use dutchman_core::drawing::design_port::{self, Fallback, ReadView, ScopeRead, Source};
use dutchman_core::{Error, Model, Report};

use crate::{drawing_target, name, pages_from_records, Page};

/// Reports and pages commit together; an incomplete prefix cannot leak notes.
struct Output {
    pages: Vec<Page>,
    report: Report,
}

/// Read exactly one definition. Model-wide drawings cannot be assigned to one
/// of several definitions at this pin, so core refuses that scope by name.
fn read(
    view: &ReadView,
    definition: &str,
    model: &Model,
    selected: Option<&str>,
) -> Result<ScopeRead<Output, String>, Error> {
    let admitted = design_port::read(view, definition, Vec::new);
    let mut fallback = admitted.fallback;
    if admitted.source == Source::Design {
        if let Some((drawings, annotations)) = admitted.rows.into_iter().next() {
            // Core validates typed links and Group/Anchor. DXF also consumes
            // Views relationships, which need the same complete-target proof.
            let mut objects = BTreeMap::new();
            for drawing in &drawings {
                objects
                    .entry(name(drawing))
                    .and_modify(|target| *target = None)
                    .or_insert(Some(drawing.id.as_str()));
            }
            let mut count = 0usize;
            let mut reason = None;
            for drawing in &drawings {
                for link in drawing.relationships.get("Views").into_iter().flatten() {
                    count = count.saturating_add(1);
                    if count > 100_000 {
                        reason = Some("DXF Views references exceed the read limit".to_owned());
                        break;
                    }
                    if drawing_target(link, &objects).is_none() {
                        reason = Some(format!(
                            "the drawing {} Views reference could not be resolved",
                            name(drawing)
                        ));
                        break;
                    }
                }
                if reason.is_some() {
                    break;
                }
            }
            if let Some(reason) = reason {
                fallback = Some(Fallback::Incomplete(reason));
            } else {
                let mut report = Report::default();
                let pages = pages_from_records(&drawings, &annotations, selected, &mut report)?;
                return Ok(ScopeRead {
                    rows: vec![Output { pages, report }],
                    source: Source::Design,
                    fallback: None,
                });
            }
        }
    }
    let mut report = Report::default();
    let pages = crate::pages(model, selected, &mut report)?;
    Ok(ScopeRead {
        rows: vec![Output { pages, report }],
        source: Source::Legacy,
        fallback,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::{
        drawings::{Drawing, DrawingCurveGeometry, DrawingId, DrawingKind},
        ids::Identity,
        scalar::{FiniteReal, PositiveLength},
        semantic_annotations::{
            AnnotationDimensionKind, SemanticAnnotation, SemanticAnnotationId,
            SemanticAnnotationKind,
        },
        units::FiniteVector,
    };
    use serde_json::{json, Value};

    fn drawing(id: &str, kind: DrawingKind) -> Drawing {
        Drawing::new(
            DrawingId::mint(format!("synthetic:test:drawing#{id}")).unwrap(),
            Identity::new(format!("synthetic:test:object#{id}")).unwrap(),
            kind,
            Some(id.into()),
            None,
        )
    }

    fn model() -> Model {
        let mut page = drawing("Page", DrawingKind::Page);
        let mut view = drawing("Front", DrawingKind::View);
        view.position = FiniteVector::new([20.0, 30.0]);
        // Use the public wire constructor for the curve envelope.
        let curve = DrawingCurveGeometry::Line {
            start: FiniteVector::new([1.0, 2.0]).unwrap(),
            end: FiniteVector::new([8.0, 9.0]).unwrap(),
        };
        let mut wire = serde_json::to_value(&view).unwrap();
        wire["curves"] = json!([{
            "geometry": curve,
            "source": "projected_model_edge",
            "visibility": "visible"
        }]);
        view = serde_json::from_value(wire).unwrap();
        page.views.push(view.id.clone());
        let mut ir = cadmpeg_ir::CadIr::empty();
        ir.model.drawings = vec![page, view];
        Model {
            ir,
            fidelity: None,
            name: "Synthetic".into(),
            source_file: None,
            assembly: None,
            source_step: None,
            preview: None,
            merge_bodies: false,
            openscad: None,
            configuration_geometry: Default::default(),
        }
    }

    fn document(model: &Model) -> Value {
        // Only drawing arenas are needed: no legacy history is projected into
        // a design feature and no design coordinate frame supplies placement.
        json!({
            "model": {
                "drawings": model.ir.model.drawings,
                "semantic_annotations": model.ir.model.semantic_annotations
            },
            "design": {"scopes": [{"definition": "part"}]}
        })
    }

    fn compare(model: &Model, view: Value, expected: Source) -> ScopeRead<Output, String> {
        let before = serde_json::to_value(&model.ir).unwrap();
        let mut report = Report::default();
        let baseline = crate::pages(model, None, &mut report).unwrap();
        let result = read(&ReadView::from_test_document(view), "part", model, None).unwrap();
        assert_eq!(result.source, expected);
        let output = &result.rows[0];
        assert_eq!(output.pages.len(), baseline.len());
        assert_eq!(output.report.losses(), report.losses());
        assert_eq!(output.report.outcome(), report.outcome());
        for (actual, legacy) in output.pages.iter().zip(&baseline) {
            assert_eq!(actual.name, legacy.name);
            assert_eq!(actual.bytes, legacy.bytes);
            assert_eq!(actual.entities_per_layer, legacy.entities_per_layer);
            assert_eq!(
                actual.dimension_representation,
                legacy.dimension_representation
            );
            assert_eq!(actual.report.losses(), legacy.report.losses());
            assert_eq!(actual.report.outcome(), legacy.report.outcome());
        }
        assert_eq!(serde_json::to_value(&model.ir).unwrap(), before);
        result
    }

    fn dimension(model: &mut Model, kind: AnnotationDimensionKind) {
        let mut dimension = drawing("Dimension", DrawingKind::Dimension);
        dimension.position = FiniteVector::new([40.0, 50.0]);
        let mut annotation = SemanticAnnotation::new(
            SemanticAnnotationId::mint("synthetic:test:annotation#dimension").unwrap(),
            dimension.object.clone(),
            SemanticAnnotationKind::Dimension,
            None,
            None,
        );
        annotation.dimension_kind = Some(kind);
        annotation.value = FiniteReal::new(12.0);
        annotation.reference_anchors = vec![
            FiniteVector::new([0.0, 0.0]).unwrap(),
            FiniteVector::new([12.0, 0.0]).unwrap(),
        ];
        model.ir.model.drawings[0].views.push(dimension.id.clone());
        model.ir.model.drawings.push(dimension);
        model.ir.model.semantic_annotations.push(annotation);
    }

    #[test]
    fn linear_radial_and_angular_dimensions_keep_exact_dxf_and_warnings() {
        for kind in [
            AnnotationDimensionKind::Distance,
            AnnotationDimensionKind::HorizontalDistance,
            AnnotationDimensionKind::VerticalDistance,
            AnnotationDimensionKind::Radius,
            AnnotationDimensionKind::Diameter,
            AnnotationDimensionKind::Angle,
            AnnotationDimensionKind::ThreePointAngle,
        ] {
            let mut model = model();
            dimension(&mut model, kind);
            let result = compare(&model, document(&model), Source::Design);
            assert!(result.fallback.is_none());
            let text = std::str::from_utf8(&result.rows[0].pages[0].bytes).unwrap();
            assert!(text.contains("$INSUNITS\n70\n4\n"));
            assert!(text.contains("DIMENSIONS"));
        }
    }

    #[test]
    fn geometry_and_units_are_read_without_legacy_history() {
        let model = model();
        let result = compare(&model, document(&model), Source::Design);
        let text = std::str::from_utf8(&result.rows[0].pages[0].bytes).unwrap();
        assert!(text.contains("LINE"));
        assert!(text.contains("$INSUNITS"));
    }

    #[test]
    fn missing_typed_reference_falls_back_with_reason_and_no_prefix_notes() {
        let mut model = model();
        model.ir.model.drawings[0]
            .views
            .push(DrawingId::mint("synthetic:test:drawing#missing").unwrap());
        let result = compare(&model, document(&model), Source::Legacy);
        assert!(matches!(result.fallback, Some(Fallback::Incomplete(reason))
            if reason.contains("reference") && reason.contains("could not be resolved")));
    }

    #[test]
    fn empty_missing_and_ambiguous_scopes_preserve_legacy_output() {
        let model = model();
        for scopes in [
            json!([]),
            json!([{"definition":"other"}]),
            json!([{"definition":"part"}, {"definition":"part"}]),
        ] {
            let mut wire = document(&model);
            wire["design"]["scopes"] = scopes;
            assert!(compare(&model, wire, Source::Legacy).fallback.is_some());
        }
    }

    #[test]
    fn cycles_and_duplicate_drawing_ids_are_refused_atomically() {
        let mut model = model();
        let page = model.ir.model.drawings[0].id.clone();
        model.ir.model.drawings[1].views.push(page);
        let result = compare(&model, document(&model), Source::Legacy);
        assert!(matches!(result.fallback, Some(Fallback::Incomplete(reason))
            if reason.contains("cycles")));
        model.ir.model.drawings[1].views.clear();
        model
            .ir
            .model
            .drawings
            .push(model.ir.model.drawings[1].clone());
        let result = compare(&model, document(&model), Source::Legacy);
        assert!(matches!(result.fallback, Some(Fallback::Incomplete(reason))
            if reason.contains("repeated")));
    }

    #[test]
    fn optional_measurement_and_position_keep_named_omissions() {
        let mut model = model();
        dimension(&mut model, AnnotationDimensionKind::Radius);
        model.ir.model.semantic_annotations[0].value = None;
        compare(&model, document(&model), Source::Design);
        model.ir.model.semantic_annotations[0].text_override = Some("TYP".into());
        compare(&model, document(&model), Source::Design);
        model.ir.model.drawings[2].position = None;
        compare(&model, document(&model), Source::Design);
    }

    #[test]
    fn unresolved_views_relationship_preserves_the_reference_reason() {
        let mut model = model();
        let link = cadmpeg_ir::design::read::from_str(
            r#"{"target":{"kind":"unresolved"},"native":{"codec":"fcstd","value":{"kind":"text","value":"Missing"}}}"#,
            &Default::default(),
        ).unwrap();
        model.ir.model.drawings[0]
            .relationships
            .insert(serde_json::from_value(json!("Views")).unwrap(), vec![link]);
        let result = compare(&model, document(&model), Source::Legacy);
        assert!(matches!(result.fallback, Some(Fallback::Incomplete(reason))
            if reason.contains("Views reference could not be resolved")));
    }

    #[test]
    fn multiple_definitions_and_configuration_overrides_are_named_fallbacks() {
        let model = model();
        let mut wire = document(&model);
        wire["design"]["scopes"] = json!([{"definition":"part"}, {"definition":"other"}]);
        let result = compare(&model, wire, Source::Legacy);
        assert!(matches!(result.fallback, Some(Fallback::Incomplete(reason))
            if reason.contains("multiple scopes")));
        let mut wire = document(&model);
        wire["design"]["scopes"][0]["active_configuration"] = json!("alternate");
        let result = compare(&model, wire, Source::Legacy);
        assert!(matches!(result.fallback, Some(Fallback::Incomplete(reason))
            if reason.contains("configuration overrides")));
    }

    #[test]
    fn circle_geometry_uses_paper_coordinates() {
        let curve = DrawingCurveGeometry::Circle {
            center: FiniteVector::new([2.0, 3.0]).unwrap(),
            radius: PositiveLength::new(4.0).unwrap(),
        };
        let mut model = model();
        let mut wire = serde_json::to_value(&model.ir.model.drawings[1]).unwrap();
        wire["curves"][0]["geometry"] = serde_json::to_value(curve).unwrap();
        model.ir.model.drawings[1] = serde_json::from_value(wire).unwrap();
        compare(&model, document(&model), Source::Design);
    }
}
