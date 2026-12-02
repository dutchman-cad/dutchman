//! Dimension labels use neutral measurements and replacement text only.

use dutchman_core::drawing_annotations::{AnnotationDimensionKind, SemanticAnnotation};

pub(crate) fn label(annotation: &SemanticAnnotation) -> Option<String> {
    if let Some(text) = &annotation.text_override {
        return Some(text.clone());
    }
    let kind = annotation.dimension_kind.as_ref()?;
    let display_value = |value: f64| match kind {
        AnnotationDimensionKind::Angle | AnnotationDimensionKind::ThreePointAngle => {
            value.to_degrees()
        }
        _ => value,
    };
    let value = display_value(annotation.value?.get());
    let (prefix, suffix) = match kind {
        AnnotationDimensionKind::Distance
        | AnnotationDimensionKind::HorizontalDistance
        | AnnotationDimensionKind::VerticalDistance => ("", ""),
        AnnotationDimensionKind::Radius => ("R", ""),
        AnnotationDimensionKind::Diameter => ("⌀", ""),
        AnnotationDimensionKind::Angle | AnnotationDimensionKind::ThreePointAngle => ("", "°"),
        AnnotationDimensionKind::Area { .. }
        | AnnotationDimensionKind::Extent { .. }
        | AnnotationDimensionKind::Other { .. } => return None,
    };
    let mut text = format!("{prefix}{value}{suffix}");
    if annotation.upper_tolerance.is_some() || annotation.lower_tolerance.is_some() {
        let upper = annotation
            .upper_tolerance
            .map_or(0.0, |v| display_value(v.get()));
        let lower = annotation
            .lower_tolerance
            .map_or(0.0, |v| display_value(v.get()));
        text.push_str(&format!(" ({upper:+}/{lower:+})"));
    }
    Some(text)
}

/// A typed page origin takes precedence over the legacy annotation position.
pub(crate) fn text_position(
    drawing: &dutchman_core::drawing_records::Drawing,
    annotation: &SemanticAnnotation,
) -> Option<[f64; 2]> {
    drawing.position.map(|p| p.get()).or_else(|| {
        annotation.position.map(|p| {
            let [x, y, _] = p.get();
            [x, y]
        })
    })
}

/// Generate a conventional presentation from reference points, never a source layout.
pub(crate) fn lines(
    annotation: &SemanticAnnotation,
    position: Option<[f64; 2]>,
    entities: &mut Vec<(String, crate::entities::Entity)>,
) -> bool {
    use crate::entities::Entity;
    let [a, b] = annotation.reference_anchors.as_slice() else {
        return false;
    };
    let Some([x, y]) = position.or_else(|| {
        annotation.position.map(|p| {
            let [x, y, _] = p.get();
            [x, y]
        })
    }) else {
        return false;
    };
    let angle = annotation.frame_rotation;
    let rotate = |[x, y]: [f64; 2], angle: f64| {
        [
            angle.cos() * x - angle.sin() * y,
            angle.sin() * x + angle.cos() * y,
        ]
    };
    let [x, y] = rotate([x, y], -angle);
    let a = rotate(a.get(), -angle);
    let b = rotate(b.get(), -angle);
    let [ax, ay] = a;
    let [bx, by] = b;
    let (start, end, extensions) = match annotation.dimension_kind {
        Some(AnnotationDimensionKind::HorizontalDistance) => ([ax, y], [bx, y], true),
        Some(AnnotationDimensionKind::VerticalDistance) => ([x, ay], [x, by], true),
        Some(AnnotationDimensionKind::Distance) => {
            let dx = bx - ax;
            let dy = by - ay;
            let length = dx.hypot(dy);
            if length <= 1e-12 {
                return false;
            }
            let offset = ((x - ax) * -dy + (y - ay) * dx) / length;
            let [sx, sy] = [-dy * offset / length, dx * offset / length];
            ([ax + sx, ay + sy], [bx + sx, by + sy], true)
        }
        Some(AnnotationDimensionKind::Radius | AnnotationDimensionKind::Diameter) => (a, b, false),
        _ => return false,
    };
    let [sx, sy] = start;
    let [ex, ey] = end;
    let dx = ex - sx;
    let dy = ey - sy;
    let length = dx.hypot(dy);
    if length <= 1e-12 {
        return false;
    }
    let mut line = |start, end| {
        entities.push((
            "DIMENSIONS".into(),
            Entity::Line {
                start: rotate(start, angle),
                end: rotate(end, angle),
            },
        ))
    };
    if extensions {
        line(a, start);
        line(b, end);
    }
    line(start, end);
    let size = (length / 4.0).min(2.5);
    for (tip, direction) in [(start, 1.0), (end, -1.0)] {
        if direction > 0.0
            && matches!(
                annotation.dimension_kind,
                Some(AnnotationDimensionKind::Radius)
            )
        {
            continue;
        }
        let [tx, ty] = tip;
        for side in [-1.0, 1.0] {
            line(
                tip,
                [
                    tx + size * (direction * dx - side * dy * 0.4) / length,
                    ty + size * (direction * dy + side * dx * 0.4) / length,
                ],
            );
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::scalar::FiniteReal;
    use dutchman_core::drawing_annotations::{SemanticAnnotationId, SemanticAnnotationKind};

    #[test]
    fn angular_labels_keep_degrees_and_signed_tolerances() {
        let mut annotation = SemanticAnnotation::new(
            SemanticAnnotationId::mint("synthetic:test:annotation#angle").unwrap(),
            cadmpeg_ir::ids::Identity::new("synthetic:test:object#angle").unwrap(),
            SemanticAnnotationKind::Dimension,
            Some("Dimension".into()),
            Some("native".into()),
        );
        annotation.value = FiniteReal::new(std::f64::consts::FRAC_PI_2);
        annotation.upper_tolerance = FiniteReal::new(1.0_f64.to_radians());
        annotation.lower_tolerance = FiniteReal::new(-0.5_f64.to_radians());
        for kind in [
            AnnotationDimensionKind::Angle,
            AnnotationDimensionKind::ThreePointAngle,
        ] {
            annotation.dimension_kind = Some(kind);
            assert_eq!(label(&annotation).as_deref(), Some("90° (+1/-0.5)"));
        }
    }

    #[test]
    fn labels_require_measurements_and_keep_replacements_and_tolerances() {
        let mut annotation = SemanticAnnotation::new(
            SemanticAnnotationId::mint("synthetic:test:annotation#dimension").unwrap(),
            cadmpeg_ir::ids::Identity::new("synthetic:test:object#dimension").unwrap(),
            SemanticAnnotationKind::Dimension,
            Some("Dimension".into()),
            Some("native".into()),
        );
        annotation.dimension_kind = Some(AnnotationDimensionKind::Diameter);
        assert_eq!(label(&annotation), None);
        annotation.value = FiniteReal::new(30.0);
        annotation.upper_tolerance = FiniteReal::new(0.2);
        annotation.lower_tolerance = FiniteReal::new(-0.1);
        assert_eq!(label(&annotation).as_deref(), Some("⌀30 (+0.2/-0.1)"));
        annotation.text_override = Some("TYP".into());
        assert_eq!(label(&annotation).as_deref(), Some("TYP"));
    }
}

#[cfg(test)]
mod anchor_tests {
    use super::*;
    use crate::entities::Entity;
    use cadmpeg_ir::units::FiniteVector;
    use dutchman_core::drawing_annotations::{SemanticAnnotationId, SemanticAnnotationKind};

    #[test]
    fn dimension_page_position_is_read_without_a_model_position() {
        let object = cadmpeg_ir::ids::Identity::new("synthetic:test:object#dimension").unwrap();
        let mut drawing = dutchman_core::drawing_records::Drawing::new(
            cadmpeg_ir::drawings::DrawingId::mint("synthetic:test:drawing#dimension").unwrap(),
            object.clone(),
            dutchman_core::drawing_records::DrawingKind::Dimension,
            None,
            None,
        );
        let mut annotation = SemanticAnnotation::new(
            SemanticAnnotationId::mint("synthetic:test:annotation#dimension").unwrap(),
            object,
            SemanticAnnotationKind::Dimension,
            None,
            None,
        );
        annotation.dimension_kind = Some(AnnotationDimensionKind::HorizontalDistance);
        annotation.reference_anchors = vec![
            FiniteVector::new([0.0, 0.0]).unwrap(),
            FiniteVector::new([12.0, 0.0]).unwrap(),
        ];
        assert_eq!(text_position(&drawing, &annotation), None);
        drawing.position = Some(FiniteVector::new([6.0, 4.0]).unwrap());
        let position = text_position(&drawing, &annotation);
        assert_eq!(position, Some([6.0, 4.0]));
        let mut entities = Vec::new();
        assert!(lines(&annotation, position, &mut entities));
        assert!(matches!(
            entities[2].1,
            Entity::Line {
                start: [0.0, 4.0],
                end: [12.0, 4.0]
            }
        ));
        assert!(annotation.position.is_none());
        annotation.position = Some(FiniteVector::new([90.0, 80.0, 70.0]).unwrap());
        assert_eq!(text_position(&drawing, &annotation), position);
    }

    #[test]
    fn a_rotated_dimension_uses_its_hosts_sheet_axes() {
        let mut annotation = SemanticAnnotation::new(
            SemanticAnnotationId::mint("synthetic:test:annotation#turned").unwrap(),
            cadmpeg_ir::ids::Identity::new("synthetic:test:object#turned").unwrap(),
            SemanticAnnotationKind::Dimension,
            None,
            None,
        );
        annotation.dimension_kind = Some(AnnotationDimensionKind::HorizontalDistance);
        annotation.frame_rotation = std::f64::consts::FRAC_PI_2;
        annotation.reference_anchors = vec![
            FiniteVector::new([10.0, 20.0]).unwrap(),
            FiniteVector::new([10.0, 30.0]).unwrap(),
        ];
        let mut entities = Vec::new();
        assert!(lines(&annotation, Some([5.0, 25.0]), &mut entities));
        let Entity::Line { start, end } = &entities[2].1 else {
            panic!("dimension line")
        };
        for (actual, expected) in start.iter().chain(end).zip([5.0, 20.0, 5.0, 30.0]) {
            assert!((actual - expected).abs() < 1e-10);
        }
    }

    #[test]
    fn anchors_generate_page_space_extensions_and_arrows_without_scaling_value() {
        let mut annotation = SemanticAnnotation::new(
            SemanticAnnotationId::mint("synthetic:test:annotation#width").unwrap(),
            cadmpeg_ir::ids::Identity::new("synthetic:test:object#width").unwrap(),
            SemanticAnnotationKind::Dimension,
            Some("Dimension".into()),
            Some("native".into()),
        );
        annotation.dimension_kind = Some(AnnotationDimensionKind::HorizontalDistance);
        annotation.reference_anchors = vec![
            FiniteVector::new([35.0, 180.0]).unwrap(),
            FiniteVector::new([95.0, 180.0]).unwrap(),
        ];
        annotation.position = Some(FiniteVector::new([65.0, 160.0, 0.0]).unwrap());
        let mut entities = Vec::new();
        assert!(lines(&annotation, None, &mut entities));
        assert_eq!(entities.len(), 7);
        assert!(matches!(
            entities[0].1,
            Entity::Line {
                start: [35.0, 180.0],
                end: [35.0, 160.0]
            }
        ));
        assert!(matches!(
            entities[2].1,
            Entity::Line {
                start: [35.0, 160.0],
                end: [95.0, 160.0]
            }
        ));
        annotation.dimension_kind = Some(AnnotationDimensionKind::Angle);
        assert!(!lines(&annotation, None, &mut entities));
        assert_eq!(entities.len(), 7);
        annotation.reference_anchors.clear();
        assert!(!lines(&annotation, None, &mut entities));
    }
}
