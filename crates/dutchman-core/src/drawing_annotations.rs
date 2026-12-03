//! Plain-text and dimension data projected from typed PMI presentations.
use cadmpeg_ir::ids::{Identity, PmiId};
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};
use cadmpeg_ir::units::FiniteVector;
use std::collections::BTreeMap;

pub type SemanticAnnotationId = PmiId;
#[derive(Clone, Debug)]
pub enum SemanticAnnotationKind {
    Dimension,
    Text,
}
#[derive(Clone, Debug, PartialEq)]
pub enum AnnotationDimensionKind {
    Distance,
    HorizontalDistance,
    VerticalDistance,
    Radius,
    Diameter,
    Angle,
    ThreePointAngle,
    Area {},
    Extent {},
    Other {},
}
#[derive(Default, Clone, Debug)]
pub struct AnnotationTextStyle {
    pub height: Option<PositiveLength>,
}
#[derive(Clone, Debug)]
pub struct SemanticAnnotation {
    pub id: PmiId,
    pub object: Identity,
    pub kind: SemanticAnnotationKind,
    pub text: Vec<String>,
    pub value: Option<FiniteReal>,
    pub reference_anchors: Vec<FiniteVector<2>>,
    pub position: Option<FiniteVector<3>>,
    pub text_style: AnnotationTextStyle,
    pub dimension_kind: Option<AnnotationDimensionKind>,
    pub text_override: Option<String>,
    pub upper_tolerance: Option<FiniteReal>,
    pub lower_tolerance: Option<FiniteReal>,
    pub parameters: BTreeMap<String, String>,
    pub references: BTreeMap<String, String>,
    pub assets: Vec<String>,
    pub format: Option<String>,
    pub anchor: Option<cadmpeg_ir::pmi::TextAnchor>,
    /// Orientation of the placement's sheet axes in the output sheet.
    pub frame_rotation: f64,
}
impl SemanticAnnotation {
    pub fn new(
        id: PmiId,
        object: Identity,
        kind: SemanticAnnotationKind,
        _runtime_type: Option<String>,
        _native_ref: Option<String>,
    ) -> Self {
        Self {
            id,
            object,
            kind,
            text: Vec::new(),
            value: None,
            reference_anchors: Vec::new(),
            position: None,
            text_style: AnnotationTextStyle::default(),
            dimension_kind: None,
            text_override: None,
            upper_tolerance: None,
            lower_tolerance: None,
            parameters: BTreeMap::new(),
            references: BTreeMap::new(),
            assets: Vec::new(),
            format: None,
            anchor: None,
            frame_rotation: 0.0,
        }
    }
}

pub fn read(
    ir: &cadmpeg_ir::CadIr,
    drawings: &mut Vec<crate::drawing_records::Drawing>,
    report: &mut crate::Report,
) -> Result<Vec<SemanticAnnotation>, String> {
    use crate::drawing_records::{Drawing, DrawingKind};
    use cadmpeg_ir::pmi::{Placement, PmiDefinition as D, PmiDimensionKind as K, PresentationForm};
    if ir.model.pmi.len() > 100_000 {
        return Err("drawing exceeds 100,000 annotations".to_owned());
    }
    let mut result = Vec::new();
    for pmi in &ir.model.pmi {
        let D::Presentation(presentation) = &pmi.definition else {
            continue;
        };
        if matches!(
            presentation.placement,
            Some(Placement::Point(_) | Placement::Plane { .. })
        ) {
            continue;
        }
        let mut model_space = false;
        let mut current = presentation;
        let mut offset = [0.0, 0.0];
        let mut inherited = None;
        for _ in 0..64 {
            match &current.placement {
                Some(Placement::Drawing { on, at, rotation }) => {
                    if let Some(at) = at {
                        let [x, y] = at.get();
                        inherited = Some((
                            on.clone(),
                            FiniteVector::new([x + offset[0], y + offset[1]]),
                            *rotation,
                        ));
                    }
                    break;
                }
                Some(Placement::Annotation { on, at, .. }) => {
                    let Some(at) = at else { break };
                    let [x, y] = at.get();
                    offset[0] += x;
                    offset[1] += y;
                    let Some(parent) = ir.model.pmi.iter().find(|row| row.id == *on) else {
                        break;
                    };
                    let D::Presentation(parent) = &parent.definition else {
                        break;
                    };
                    current = parent;
                }
                Some(Placement::Point(_) | Placement::Plane { .. }) => {
                    model_space = true;
                    break;
                }
                _ => break,
            }
        }
        if model_space {
            continue;
        }
        let Some((on, at, parent_rotation)) = inherited else {
            report.push_coded(
                crate::Severity::Dropped,
                pmi.name.as_deref().unwrap_or(pmi.id.as_str()),
                "dutchman/drawing.presentation-placement-unavailable",
                "the presentation has no resolved drawing placement; it is not supported yet",
            );
            continue;
        };
        let rotation = match &presentation.placement {
            Some(Placement::Annotation { rotation, .. }) => *rotation,
            _ => parent_rotation,
        };
        let semantic = presentation
            .semantics
            .iter()
            .filter_map(|id| ir.model.pmi.iter().find(|row| row.id == *id))
            .find_map(|row| match &row.definition {
                D::Dimension(dimension) => Some(dimension),
                _ => None,
            });
        let object = Identity::from(pmi.id.clone());
        let mut annotation = SemanticAnnotation::new(
            pmi.id.clone(),
            object.clone(),
            if semantic.is_some() {
                SemanticAnnotationKind::Dimension
            } else {
                SemanticAnnotationKind::Text
            },
            None,
            pmi.native_ref.as_ref().map(|id| id.as_str().to_owned()),
        );
        annotation.text = presentation.text.iter().cloned().collect();
        annotation.anchor = presentation.anchor;
        annotation.text_style.height = presentation
            .text_style
            .as_ref()
            .and_then(|style| style.height);
        annotation.assets = presentation
            .assets
            .iter()
            .map(ToString::to_string)
            .collect();
        if let Some(dimension) = semantic {
            annotation.value = dimension
                .literal_nominal()
                .and_then(|nominal| FiniteReal::new(nominal.value.get()));
            annotation.dimension_kind = Some(match dimension.dimension {
                K::Linear | K::Size | K::Location | K::DirectedLocation => match dimension.along {
                    Some(cadmpeg_ir::pmi::MeasuredAlong::SheetX) => {
                        AnnotationDimensionKind::HorizontalDistance
                    }
                    Some(cadmpeg_ir::pmi::MeasuredAlong::SheetY) => {
                        AnnotationDimensionKind::VerticalDistance
                    }
                    _ => AnnotationDimensionKind::Distance,
                },
                K::Radius => AnnotationDimensionKind::Radius,
                K::Diameter => AnnotationDimensionKind::Diameter,
                K::Angular | K::AngularSize | K::AngularLocation => AnnotationDimensionKind::Angle,
                K::Area { .. } => AnnotationDimensionKind::Area {},
                K::Extent => AnnotationDimensionKind::Extent {},
                _ => AnnotationDimensionKind::Other {},
            });
            annotation.text_override = presentation.text.clone();
            if let Some(cadmpeg_ir::design::parameter::Tolerance::Deviations(deviations)) =
                &dimension.tolerance
            {
                annotation.upper_tolerance = Some(deviations.upper);
                annotation.lower_tolerance = Some(deviations.lower);
            }
            if let Some(PresentationForm::Dimension(display)) = &presentation.form {
                annotation.reference_anchors = display.anchors.clone();
            }
        }
        let id = cadmpeg_ir::drawings::DrawingId::from(object.clone());
        let kind = if semantic.is_some()
            || matches!(presentation.form, Some(PresentationForm::Dimension(_)))
        {
            annotation.text_override = presentation.text.clone();
            DrawingKind::Dimension
        } else {
            match presentation.form {
                Some(PresentationForm::Image) => DrawingKind::Image,
                Some(PresentationForm::Symbol) => DrawingKind::Symbol,
                Some(PresentationForm::Balloon { .. }) => DrawingKind::Balloon,
                Some(PresentationForm::Leader { .. }) => DrawingKind::Leader,
                _ => DrawingKind::Annotation,
            }
        };
        let runtime = match kind {
            DrawingKind::Image => "image",
            DrawingKind::Symbol => "symbol",
            DrawingKind::Balloon => "balloon",
            DrawingKind::Leader => "leader",
            DrawingKind::Dimension => "dimension",
            _ => "annotation",
        };
        let mut drawing = Drawing::new(
            id.clone(),
            object,
            kind,
            Some(runtime.to_owned()),
            pmi.native_ref.as_ref().map(|id| id.as_str().to_owned()),
        );
        let parent_frame = drawings
            .iter()
            .find(|row| row.id == on)
            .map(|row| (row.frame_origin, row.frame_rotation));
        let (origin, angle) = parent_frame.unwrap_or(([0.0, 0.0], 0.0));
        annotation.frame_rotation = angle;
        let local_at = match &presentation.placement {
            Some(Placement::Drawing { at, .. } | Placement::Annotation { at, .. }) => {
                at.map(|point| point.get())
            }
            _ => None,
        };
        if let Some((resolved, local)) = at.map(|point| point.get()).zip(local_at) {
            let [dx, dy] = [resolved[0] - local[0], resolved[1] - local[1]];
            annotation.reference_anchors = annotation
                .reference_anchors
                .iter()
                .filter_map(|point| {
                    let [x, y] = point.get();
                    FiniteVector::new([
                        origin[0] + angle.cos() * (x + dx) - angle.sin() * (y + dy),
                        origin[1] + angle.sin() * (x + dx) + angle.cos() * (y + dy),
                    ])
                })
                .collect();
        }
        drawing.position = at.and_then(|point| {
            let [x, y] = point.get();
            FiniteVector::new([
                origin[0] + angle.cos() * x - angle.sin() * y,
                origin[1] + angle.sin() * x + angle.cos() * y,
            ])
        });
        drawing.rotation =
            cadmpeg_ir::scalar::Angle::new(angle + rotation.map_or(0.0, |angle| angle.get()));
        drawing.visible = pmi.visible;
        crate::drawing_records::source_options(
            &mut drawing,
            &pmi.native_options,
            &pmi.source_settings,
        )?;
        drawing.source_name = pmi
            .native_ref
            .as_ref()
            .map(|name| name.as_str())
            .map(|name| name.rsplit('#').next().unwrap_or(name).to_owned())
            .or_else(|| pmi.name.clone());
        if let Some(parent) = drawings.iter_mut().find(|row| row.id == on) {
            parent.views.push(id);
        }
        drawings.push(drawing);
        result.push(annotation);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::drawings::{Drawing, DrawingDefinition, DrawingId, Sheet};
    use cadmpeg_ir::pmi::{Placement, PmiAnnotation, PmiDefinition, Presentation};
    use cadmpeg_ir::scalar::Angle;

    #[test]
    fn an_annotation_offset_uses_the_hosts_frame_not_its_text_rotation() {
        let sheet = DrawingId::mint("test:frames:drawing#sheet").unwrap();
        let parent = PmiId::mint("test:frames:pmi#parent").unwrap();
        let child = PmiId::mint("test:frames:pmi#child").unwrap();
        let mut ir = cadmpeg_ir::CadIr::empty();
        ir.model.drawings.push(Drawing::new(
            sheet.clone(),
            DrawingDefinition::Sheet(Sheet::default()),
        ));
        ir.model.pmi.push(PmiAnnotation::new(
            parent.clone(),
            Vec::new(),
            PmiDefinition::Presentation(Presentation::new(
                Some("parent".to_owned()),
                Some(Placement::Drawing {
                    on: sheet,
                    at: FiniteVector::new([100.0, 200.0]),
                    rotation: Some(Angle::QUARTER_TURN),
                }),
                Vec::new(),
            )),
        ));
        ir.model.pmi.push(PmiAnnotation::new(
            child.clone(),
            Vec::new(),
            PmiDefinition::Presentation(Presentation::new(
                Some("child".to_owned()),
                Some(Placement::Annotation {
                    on: parent,
                    at: FiniteVector::new([10.0, 0.0]),
                    rotation: None,
                }),
                Vec::new(),
            )),
        ));
        ir.model.pmi.last_mut().unwrap().native_ref =
            Some(Identity::new("test:frames:native#child-source").unwrap());
        let mut drawings = crate::drawing_records::read(&ir).unwrap();
        let annotations = read(&ir, &mut drawings, &mut crate::Report::default()).unwrap();
        assert_eq!(annotations.len(), 2);
        let child = drawings
            .iter()
            .find(|row| row.object.as_str() == child.as_str())
            .unwrap();
        assert_eq!(
            child.native_ref.as_deref(),
            Some("test:frames:native#child-source")
        );
        assert_eq!(child.source_name.as_deref(), Some("child-source"));
        assert_eq!(child.position.unwrap().get(), [110.0, 200.0]);
        assert_eq!(child.rotation.unwrap().get(), 0.0);
    }
}
