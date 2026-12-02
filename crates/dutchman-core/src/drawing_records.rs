//! Drawing data projected into the existing downstream page mappers.
//! Placement and effective scale come from the typed drawing graph.
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::drawings::{
    DrawingCurve, DrawingId, HiddenLineMethod, ProjectionAngle, ScaleFrom, TemplateGeometry,
    TitleBlockField,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrawingLink {
    pub target: serde_json::Value,
    pub native: Option<NativeName>,
}
impl DrawingLink {
    pub fn unresolved(native: NativeName) -> Self {
        Self {
            target: serde_json::json!({"kind":"unresolved"}),
            native: Some(native),
        }
    }
    pub fn native_text(&self) -> Option<&str> {
        if self.target.get("kind").and_then(serde_json::Value::as_str) != Some("unresolved") {
            return None;
        }
        match &self.native.as_ref()?.value {
            NativeNameValue::Text(text) => Some(text.as_str()),
            _ => None,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrawingSheet {
    pub width_mm: cadmpeg_ir::scalar::PositiveLength,
    pub height_mm: cadmpeg_ir::scalar::PositiveLength,
    pub fields: Vec<TitleBlockField>,
}
/// Semantic role of a drawing entity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum DrawingKind {
    /// Sheet containing ordered views.
    Page,
    /// Page template or border resource.
    Template,
    /// Model-derived drawing view.
    View,
    /// Projected child view.
    Projection,
    /// Section or detail view.
    Section,
    /// Enlarged detail view.
    Detail,
    /// Measured drawing dimension.
    Dimension,
    /// Text annotation placed on a drawing.
    Annotation,
    /// Balloon or callout annotation.
    Balloon,
    /// Reusable drawing symbol.
    Symbol,
    /// Raster image placed on a drawing.
    Image,
    /// Leader geometry or annotation.
    Leader,
    /// Extension-defined drawing object.
    Other,
}

/// A page, template, view, projection, section, or drawing annotation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Drawing {
    /// Stable drawing identity.
    pub id: DrawingId,
    /// Application object persisting this drawing entity.
    pub object: cadmpeg_ir::ids::Identity,
    /// Format-neutral semantic role.
    pub kind: DrawingKind,
    pub is_group: bool,
    pub frame_origin: [f64; 2],
    pub frame_rotation: f64,
    pub source_name: Option<String>,
    /// Exact runtime type for extension-safe classification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_type: Option<String>,
    /// Whether the source explicitly displays this drawing entity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    /// Ordered relationships grouped by exact source-property role.
    pub relationships: BTreeMap<NonBlankString, Vec<DrawingLink>>,
    /// Page template drawing identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<DrawingId>,
    /// The drawing records a page shows or a view collection holds, in
    /// source order, or in id order where the source's list is a set.
    pub views: Vec<DrawingId>,
    /// The view a section or detail view is cut or magnified from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_view: Option<DrawingId>,
    /// Origin in millimetres from the page lower-left corner, x right and y up.
    /// Absent where the source origin is relative to another record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<cadmpeg_ir::units::FiniteVector<2>>,
    /// Positive view scale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<cadmpeg_ir::scalar::PositiveReal>,
    /// Nonzero direction from the model toward the viewer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<cadmpeg_ir::units::NonzeroVector<3>>,
    /// Counterclockwise view rotation on the page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<cadmpeg_ir::scalar::Angle>,
    /// Sheet dimensions in millimetres and ordered title-block fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet: Option<DrawingSheet>,
    /// Curves in source order. Origin is the view origin; X points right and Y points up.
    /// Coordinates are millimetres before view scale and rotation.
    pub curves: Vec<DrawingCurve>,
    /// Page-space template primitives and positioned text; template owners only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_geometry: Option<TemplateGeometry>,
    /// Explicit horizontal model axis; view owners only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_direction: Option<cadmpeg_ir::units::NonzeroVector<3>>,
    /// Where a view's scale comes from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale_from: Option<ScaleFrom>,
    /// A sheet's or a projection group's projection angle; a group with
    /// `None` takes its sheet's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projection: Option<ProjectionAngle>,
    /// The focus distance of a perspective view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub perspective: Option<cadmpeg_ir::scalar::PositiveLength>,
    /// How a view's hidden-line projection computes its curves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden_line: Option<HiddenLineMethod>,
    /// Remaining typed or exactly framed parameters by source name.
    pub parameters: BTreeMap<NonBlankString, String>,
    /// Template, image, symbol, or other retained assets.
    pub assets: Vec<cadmpeg_ir::ids::Identity>,
    /// Native drawing record supplying this entity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_ref: Option<String>,
}

impl Drawing {
    /// Construct a record with absent optional content and empty collections.
    #[must_use]
    pub fn new(
        id: DrawingId,
        object: cadmpeg_ir::ids::Identity,
        kind: DrawingKind,
        runtime_type: Option<String>,
        native_ref: Option<String>,
    ) -> Self {
        Self {
            id,
            object,
            kind,
            is_group: false,
            frame_origin: [0.0, 0.0],
            frame_rotation: 0.0,
            source_name: None,
            runtime_type,
            native_ref,
            visible: None,
            relationships: BTreeMap::new(),
            template: None,
            views: Vec::new(),
            base_view: None,
            position: None,
            scale: None,
            direction: None,
            rotation: None,
            template_geometry: None,
            x_direction: None,
            scale_from: None,
            projection: None,
            perspective: None,
            hidden_line: None,
            sheet: None,
            curves: Vec::new(),
            parameters: BTreeMap::new(),
            assets: Vec::new(),
        }
    }
}

/// Keep the source field names in reports when native options qualify them
/// with their codec. Values stay opaque; Dutchman does not decode source data.
pub(crate) fn source_options(
    drawing: &mut Drawing,
    options: &cadmpeg_ir::design::options::NativeOptions,
    settings: &cadmpeg_ir::design::options::NativeOptions,
) -> Result<(), String> {
    for (key, value) in options.iter().chain(settings) {
        let key = key
            .as_str()
            .split_once(':')
            .map_or(key.as_str(), |(_, field)| field);
        if let Some(key) = NonBlankString::new(key) {
            drawing.parameters.insert(
                key,
                serde_json::to_string(value).map_err(|err| err.to_string())?,
            );
        }
    }
    Ok(())
}

/// Read the typed sheet graph. Every placed item gets its effective scale;
/// parallel model axes are left unavailable rather than treated as a view frame.
pub fn read(ir: &cadmpeg_ir::CadIr) -> Result<Vec<Drawing>, String> {
    use cadmpeg_ir::drawings::{DrawingDefinition as D, ViewDerivation as V};
    if ir.model.drawings.len() > 100_000 {
        return Err("drawing exceeds 100,000 records".to_owned());
    }
    let indices: BTreeMap<&str, usize> = ir
        .model
        .drawings
        .iter()
        .enumerate()
        .map(|(index, row)| (row.id.as_str(), index))
        .collect();
    let mut out = Vec::new();
    for row in &ir.model.drawings {
        let kind = match &row.definition {
            D::Sheet(_) => DrawingKind::Page,
            D::Template(_) => DrawingKind::Template,
            D::ProjectionGroup(_) => DrawingKind::Projection,
            D::View(view) => match &view.derivation {
                Some(V::Section { .. }) => DrawingKind::Section,
                Some(V::Detail { .. }) => DrawingKind::Detail,
                Some(V::Projected { .. }) => DrawingKind::Projection,
                None => DrawingKind::View,
            },
            _ => DrawingKind::Other,
        };
        let object = row
            .native_ref
            .clone()
            .unwrap_or_else(|| cadmpeg_ir::ids::Identity::from(row.id.clone()));
        let mut drawing = Drawing::new(
            row.id.clone(),
            object,
            kind,
            None,
            row.native_ref.as_ref().map(ToString::to_string),
        );
        drawing.visible = row.visible;
        drawing.assets = row
            .assets
            .iter()
            .map(cadmpeg_ir::ids::Identity::from)
            .collect();
        source_options(&mut drawing, &row.native_options, &row.source_settings)?;
        drawing.source_name = row
            .native_ref
            .as_ref()
            .map(|id| {
                id.as_str()
                    .rsplit('#')
                    .next()
                    .unwrap_or(id.as_str())
                    .to_owned()
            })
            .or_else(|| row.name.clone());
        match &row.definition {
            D::Sheet(sheet) => {
                drawing.views = sheet
                    .items
                    .iter()
                    .map(|item| item.drawing.clone())
                    .collect();
                drawing.template = sheet.template.clone();
                drawing.scale = sheet.scale;
                drawing.projection = sheet.projection;
                drawing.sheet = sheet.size.map(|size| DrawingSheet {
                    width_mm: size.width,
                    height_mm: size.height,
                    fields: Vec::new(),
                });
            }
            D::Template(template) => {
                drawing.sheet = template.size.map(|size| DrawingSheet {
                    width_mm: size.width,
                    height_mm: size.height,
                    fields: template.fields.clone(),
                });
                drawing.template_geometry = template.geometry.clone();
            }
            D::ProjectionGroup(group) => {
                drawing.is_group = true;
                drawing.views = group
                    .items
                    .iter()
                    .map(|item| item.drawing.clone())
                    .collect();
                drawing.scale = group.scale;
                drawing.scale_from = group.scale_from;
                drawing.projection = group.projection;
                if let Some(anchor) = &group.anchor {
                    if let Some(target) = indices
                        .get(anchor.as_str())
                        .and_then(|index| ir.model.drawings.get(*index))
                    {
                        let name = target
                            .native_ref
                            .as_ref()
                            .map_or(target.id.as_str(), |id| id.as_str());
                        let name = name.rsplit('#').next().unwrap_or(name);
                        let native = cadmpeg_ir::design::names::NativeName {
                            codec: cadmpeg_ir::design::names::CodecId::new("fcstd")
                                .ok_or("drawing codec is not supported yet")?,
                            value: NativeNameValue::Text(
                                NonBlankString::new(name).ok_or("drawing has no name")?,
                            ),
                        };
                        drawing.relationships.insert(
                            NonBlankString::new("Anchor").ok_or("drawing anchor role is absent")?,
                            vec![DrawingLink::unresolved(native)],
                        );
                    }
                }
            }
            D::View(view) => {
                drawing.scale = view.scale;
                drawing.scale_from = view.scale_from;
                drawing.direction = view.direction;
                if let Some([x, _, _]) = view.axes() {
                    drawing.x_direction = cadmpeg_ir::units::NonzeroVector::new([x.x, x.y, x.z]);
                }
                drawing.curves = view.curves.clone();
                drawing.perspective = view.perspective;
                drawing.hidden_line = view.hidden_line;
                drawing.base_view = match &view.derivation {
                    Some(
                        V::Projected { of, .. } | V::Section { of, .. } | V::Detail { of, .. },
                    ) => of.clone(),
                    None => None,
                };
            }
            D::Clip(clip) => {
                drawing.views = clip.items.iter().map(|item| item.drawing.clone()).collect()
            }
            _ => {}
        }
        out.push(drawing);
    }
    let mut parents = BTreeMap::new();
    // A view's frame axes do not turn with its listing, while a group's and
    // a clip's axes do. Keep the listing on the child projection here.
    for parent in &ir.model.drawings {
        let items = match &parent.definition {
            D::Sheet(sheet) => &sheet.items,
            D::ProjectionGroup(group) => &group.items,
            D::Clip(clip) => &clip.items,
            _ => continue,
        };
        for item in items {
            if parents
                .insert(item.drawing.as_str(), parent.id.as_str())
                .is_some()
            {
                return Err("drawing/repeated-listing-not-supported: placing one drawing more than once is not supported yet".to_owned());
            }
            if let Some(child) = indices
                .get(item.drawing.as_str())
                .and_then(|index| out.get_mut(*index))
            {
                child.position = item.position;
                child.rotation = item.rotation;
                if child.scale.is_none() {
                    child.scale = match &parent.definition {
                        D::ProjectionGroup(group) => group.scale,
                        D::Sheet(sheet) if child.scale_from == Some(ScaleFrom::Sheet) => {
                            sheet.scale
                        }
                        _ => None,
                    };
                }
            }
        }
    }
    // Resolve group and sheet inheritance independently of arena identity order.
    for row in &mut out {
        if row.scale.is_some() {
            continue;
        }
        let mut sheet_scale = row.scale_from == Some(ScaleFrom::Sheet);
        let mut at = row.id.as_str();
        for _ in 0..64 {
            let Some(parent_id) = parents.get(at).copied() else {
                break;
            };
            let Some(parent) = indices
                .get(parent_id)
                .and_then(|index| ir.model.drawings.get(*index))
            else {
                break;
            };
            match &parent.definition {
                D::ProjectionGroup(group) => {
                    if group.scale.is_some() {
                        row.scale = group.scale;
                        break;
                    }
                    sheet_scale |= group.scale_from == Some(ScaleFrom::Sheet);
                }
                D::Sheet(sheet) => {
                    if sheet_scale {
                        row.scale = sheet.scale;
                    }
                    break;
                }
                _ => {}
            }
            at = parent_id;
        }
    }
    // Flatten sheet frames for the established mappers. Group and clip axes turn
    // their descendants; a view's model axes remain independent of its listing.
    let mut frames = BTreeMap::new();
    for row in &ir.model.drawings {
        if matches!(row.definition, D::Sheet(_)) {
            frames.insert(row.id.as_str(), ([0.0, 0.0], 0.0_f64));
        }
    }
    for _ in 0..64 {
        let mut added = false;
        for parent in &ir.model.drawings {
            let Some(&(origin, rotation)) = frames.get(parent.id.as_str()) else {
                continue;
            };
            let items = match &parent.definition {
                D::Sheet(sheet) => &sheet.items,
                D::ProjectionGroup(group) => &group.items,
                D::Clip(clip) => &clip.items,
                _ => continue,
            };
            for item in items {
                if frames.contains_key(item.drawing.as_str()) {
                    continue;
                }
                let [x, y] = item.position.map_or([0.0, 0.0], |point| point.get());
                let at = [
                    origin[0] + rotation.cos() * x - rotation.sin() * y,
                    origin[1] + rotation.sin() * x + rotation.cos() * y,
                ];
                let angle = rotation + item.rotation.map_or(0.0, |angle| angle.get());
                frames.insert(item.drawing.as_str(), (at, angle));
                added = true;
            }
        }
        if !added {
            break;
        }
    }
    for row in &mut out {
        if let Some(&(at, angle)) = frames.get(row.id.as_str()) {
            row.frame_origin = at;
            row.frame_rotation = if matches!(
                row.kind,
                DrawingKind::View
                    | DrawingKind::Projection
                    | DrawingKind::Section
                    | DrawingKind::Detail
            ) && !row.is_group
            {
                angle - row.rotation.map_or(0.0, |angle| angle.get())
            } else {
                angle
            };
            if row.views.is_empty() {
                row.position = cadmpeg_ir::units::FiniteVector::new(at);
                row.rotation = cadmpeg_ir::scalar::Angle::new(angle);
            } else {
                row.position = cadmpeg_ir::units::FiniteVector::new([0.0, 0.0]);
            }
        }
    }
    Ok(out)
}

/// Build typed drawing records from synthetic mapper inputs.
/// Used by downstream fixture builders while they exercise page planning.
pub fn write(records: &[Drawing]) -> Vec<cadmpeg_ir::drawings::Drawing> {
    use cadmpeg_ir::drawings::{
        DrawingDefinition as D, Placed, ProjectionGroup, Sheet, SheetSize, Template, View,
        ViewDerivation,
    };
    let items = |record: &Drawing| {
        record
            .views
            .iter()
            .map(|id| {
                let child = records.iter().find(|record| record.id == *id);
                Placed {
                    drawing: id.clone(),
                    position: child.and_then(|row| row.position),
                    rotation: child.and_then(|row| row.rotation),
                }
            })
            .collect()
    };
    records
        .iter()
        .map(|record| {
            let size = record.sheet.as_ref().map(|sheet| SheetSize {
                width: sheet.width_mm,
                height: sheet.height_mm,
            });
            let definition = match record.kind {
                DrawingKind::Page => D::Sheet(Sheet {
                    revision: None,
                    size,
                    template: record.template.clone(),
                    items: items(record),
                    scale: record.scale,
                    projection: record.projection,
                }),
                DrawingKind::Template => D::Template(Template {
                    size,
                    fields: record
                        .sheet
                        .as_ref()
                        .map_or_else(Vec::new, |sheet| sheet.fields.clone()),
                    geometry: record.template_geometry.clone(),
                }),
                DrawingKind::Projection if !record.views.is_empty() => {
                    let anchor = record
                        .relationships
                        .get("Anchor")
                        .and_then(|links| links.first())
                        .and_then(|link| link.native_text())
                        .and_then(|name| {
                            records
                                .iter()
                                .find(|row| row.object.as_str().rsplit('#').next() == Some(name))
                        })
                        .map(|row| row.id.clone());
                    D::ProjectionGroup(ProjectionGroup {
                        items: items(record),
                        anchor,
                        scale: record.scale,
                        scale_from: record.scale_from,
                        projection: record.projection,
                        ..ProjectionGroup::default()
                    })
                }
                DrawingKind::View
                | DrawingKind::Projection
                | DrawingKind::Section
                | DrawingKind::Detail => D::View(Box::new(View {
                    derivation: if record.kind == DrawingKind::Projection {
                        Some(ViewDerivation::Projected {
                            of: record.base_view.clone(),
                        })
                    } else {
                        None
                    },
                    scale: record.scale,
                    scale_from: record.scale_from,
                    direction: record.direction,
                    x_direction: record.x_direction,
                    curves: record.curves.clone(),
                    perspective: record.perspective,
                    hidden_line: record.hidden_line,
                    ..View::default()
                })),
                _ => D::Native { native_type: None },
            };
            let mut drawing = cadmpeg_ir::drawings::Drawing::new(record.id.clone(), definition);
            drawing.name = record.object.as_str().rsplit('#').next().map(str::to_owned);
            drawing.native_ref = Some(record.object.clone());
            drawing.visible = record.visible;
            drawing
        })
        .collect()
}

#[cfg(test)]
mod frame_tests {
    use super::*;
    use cadmpeg_ir::drawings::{
        Drawing as NativeDrawing, DrawingDefinition as D, Placed, ProjectionGroup, Sheet, View,
    };
    use cadmpeg_ir::scalar::{Angle, PositiveReal};
    use cadmpeg_ir::units::{FiniteVector, NonzeroVector};

    #[test]
    fn a_group_turns_sheet_offsets_without_turning_the_views_model_axes() {
        let id = |key| DrawingId::mint(format!("test:frames:drawing#{key}")).unwrap();
        let group = NativeDrawing::new(
            id("group"),
            D::ProjectionGroup(ProjectionGroup {
                items: vec![Placed {
                    drawing: id("view"),
                    position: FiniteVector::new([10.0, 0.0]),
                    rotation: Angle::new(std::f64::consts::FRAC_PI_4),
                }],
                scale_from: Some(ScaleFrom::Sheet),
                ..ProjectionGroup::default()
            }),
        );
        let sheet = NativeDrawing::new(
            id("sheet"),
            D::Sheet(Sheet {
                revision: None,
                size: None,
                template: None,
                projection: None,
                scale: PositiveReal::new(0.5),
                items: vec![Placed {
                    drawing: id("group"),
                    position: FiniteVector::new([100.0, 200.0]),
                    rotation: Some(Angle::QUARTER_TURN),
                }],
            }),
        );
        let view = NativeDrawing::new(
            id("view"),
            D::View(Box::new(View {
                direction: NonzeroVector::new([0.0, -1.0, 0.0]),
                x_direction: NonzeroVector::new([1.0, 0.0, 0.0]),
                ..View::default()
            })),
        );
        let mut ir = cadmpeg_ir::CadIr::empty();
        ir.model.drawings = vec![group, view, sheet];
        let projected = read(&ir).unwrap();
        let view = projected.iter().find(|row| row.id == id("view")).unwrap();
        let [x, y] = view.position.unwrap().get();
        assert!((x - 100.0).abs() < 1e-10);
        assert!((y - 210.0).abs() < 1e-10);
        assert_eq!(view.scale.unwrap().get(), 0.5);
        assert_eq!(*view.x_direction.unwrap().as_raw(), [1.0, 0.0, 0.0]);
        assert!((view.rotation.unwrap().get() - 3.0 * std::f64::consts::FRAC_PI_4).abs() < 1e-10);
        assert!((view.frame_rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-10);
    }
}
