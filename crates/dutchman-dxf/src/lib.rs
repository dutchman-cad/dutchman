//! DXF pages from the neutral drawing arena. Native formats are decoded by cadmpeg.

mod dimensions;
pub mod entities;
mod geometry;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::drawings::{CurveSource, CurveVisibility};
use dutchman_core::drawing_records::{Drawing, DrawingKind};
use dutchman_core::{Error, Model, Report, Severity, Stage};
use entities::{Document, Entity};

/// One encoded drawing page and its own mapping report.
pub struct Page {
    pub name: String,
    pub bytes: Vec<u8>,
    pub report: Report,
    pub entities_per_layer: BTreeMap<String, usize>,
    pub dimension_representation: &'static str,
}

/// Filename-safe source object name; suffixes are assigned by the caller on collisions.
pub fn safe_name(name: &str) -> String {
    let result: String = name
        .chars()
        .take(100)
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if result.is_empty() {
        "Page".into()
    } else {
        result
    }
}

fn name(drawing: &Drawing) -> &str {
    if let Some(name) = &drawing.source_name {
        return name;
    }
    drawing
        .object
        .as_str()
        .rsplit('#')
        .next()
        .unwrap_or(drawing.object.as_str())
}

/// V11 retains a local drawing object's source name as an unresolved reference.
/// Match a complete name to one decoded drawing, never a model sub-element or
/// an external/instance target. Ambiguous names stay unresolved.
fn drawing_target<'a>(
    link: &dutchman_core::drawing_records::DrawingLink,
    objects: &BTreeMap<&str, Option<&'a str>>,
) -> Option<&'a str> {
    if link.native.as_ref()?.codec.as_str() != "fcstd" {
        return None;
    }
    objects.get(link.native_text()?).copied().flatten()
}

/// Map selected pages. An absent selection exports all pages in source order.
pub fn pages(
    model: &Model,
    selected: Option<&str>,
    report: &mut Report,
) -> Result<Vec<Page>, Error> {
    let mut records = dutchman_core::drawing_records::read(&model.ir).map_err(Error::Encode)?;
    let annotation_records =
        dutchman_core::drawing_annotations::read(&model.ir, &mut records, report)
            .map_err(Error::Encode)?;
    let drawings = &records;
    if drawings.len() > 100_000
        || annotation_records.len() > 100_000
        || drawings.iter().map(|d| d.curves.len()).sum::<usize>() > 100_000
        || drawings
            .iter()
            .flat_map(|d| d.relationships.values())
            .map(Vec::len)
            .sum::<usize>()
            > 100_000
    {
        return Err(Error::Encode("drawing exceeds 100,000 objects".into()));
    }
    let mut source: Vec<_> = drawings
        .iter()
        .filter(|d| d.kind == DrawingKind::Page)
        .collect();
    if source.len() > 1000 {
        return Err(Error::Encode("drawing exceeds 1000 pages".into()));
    }
    if source.is_empty() {
        return Err(Error::Encode("this file has no TechDraw page; add a page in FreeCAD and save it before converting to DXF".into()));
    }
    if let Some(selected) = selected {
        source.retain(|d| name(d) == selected);
    }
    if source.is_empty() {
        return Err(Error::Encode(format!(
            "no TechDraw page named {}; choose a page's object name in FreeCAD",
            selected.unwrap_or_default()
        )));
    }
    let drawing_order: BTreeMap<_, _> = drawings
        .iter()
        .enumerate()
        .map(|(order, drawing)| (drawing.id.as_str(), order))
        .collect();
    let by_id: BTreeMap<_, _> = drawings.iter().map(|d| (d.id.as_str(), d)).collect();
    let mut objects = BTreeMap::new();
    for drawing in drawings {
        objects
            .entry(name(drawing))
            .and_modify(|target| *target = None)
            .or_insert(Some(drawing.id.as_str()));
    }
    let annotations: BTreeMap<_, _> = annotation_records
        .iter()
        .map(|a| (a.object.as_str(), a))
        .collect();
    let mut reached = BTreeSet::new();
    let mut result = Vec::new();
    let mut total_bytes = 0_usize;
    let mut mapped_objects = 0_usize;
    let mut text_lines = 0_usize;
    for page in source {
        let mut document = Document::default();
        document
            .layers
            .extend(["DIMENSIONS", "ANNOTATIONS", "TITLE_BLOCK", "FRAME"].map(str::to_owned));
        let mut notes = Report::default();
        let mut saw_dimensions = false;
        let mut written_dimensions = 0_usize;
        let mut omitted_dimensions = 0_usize;
        let mut lined_dimensions = 0_usize;
        notes.push(Severity::Info, name(page), "DXF R2000 in millimeters; one file per page; page selection uses the source object name");
        if let Some(sheet) = page.sheet.as_ref().or_else(|| {
            page.template
                .as_ref()
                .and_then(|id| by_id.get(id.as_str()))
                .and_then(|template| template.sheet.as_ref())
        }) {
            document.sheet = Some([sheet.width_mm.get(), sheet.height_mm.get()]);
        } else {
            notes.push_at(Stage::Project, Severity::Dropped, name(page), "sheet dimensions are unavailable in the neutral drawing; DXF page limits are not set");
        }
        let mut queue = vec![(page.id.as_str(), [0.0, 0.0])];
        if let Some(template) = &page.template {
            queue.push((template.as_str(), [0.0, 0.0]));
        }
        let mut visited = BTreeSet::new();
        while let Some((id, offset)) = queue.pop() {
            if !visited.insert(id) {
                continue;
            }
            mapped_objects = mapped_objects.saturating_add(1);
            if mapped_objects > 100_000 {
                return Err(Error::Encode(
                    "drawing exceeds 100,000 page object placements".into(),
                ));
            }
            reached.insert(id);
            let Some(drawing) = by_id.get(id).copied() else {
                notes.push(
                    Severity::Dropped,
                    name(page),
                    format!("drawing relationship {id} is not available in the IR"),
                );
                continue;
            };
            let visible = drawing.visible;
            // A page's or view collection's views are typed drawing ids, in source order.
            for view in drawing.views.iter().rev() {
                let child_offset = if drawing.is_group {
                    drawing.position.map_or(offset, |p| {
                        let [x, y] = p.get();
                        let [ox, oy] = offset;
                        [x + ox, y + oy]
                    })
                } else {
                    offset
                };
                if by_id.contains_key(view.as_str()) {
                    queue.push((view.as_str(), child_offset));
                } else {
                    notes.push(
                        Severity::Dropped,
                        name(drawing),
                        "a listed view is not a drawing of the document",
                    );
                }
            }
            for role in ["Views", "Group"] {
                if let Some(links) = drawing.relationships.get(role) {
                    for link in links.iter().rev() {
                        if let Some(target) = drawing_target(link, &objects) {
                            let child_offset = if drawing.is_group && role == "Views" {
                                drawing.position.map_or(offset, |p| {
                                    let [x, y] = p.get();
                                    let [ox, oy] = offset;
                                    [x + ox, y + oy]
                                })
                            } else {
                                offset
                            };
                            queue.push((target, child_offset));
                        } else {
                            notes.push(
                                Severity::Dropped,
                                name(drawing),
                                format!("{role} relationship has no local drawing target"),
                            );
                        }
                    }
                }
            }
            if matches!(
                drawing.kind,
                DrawingKind::View
                    | DrawingKind::Projection
                    | DrawingKind::Section
                    | DrawingKind::Detail
            ) {
                document.layers.insert(format!(
                    "VIEW_{}_{}",
                    drawing_order
                        .get(drawing.id.as_str())
                        .copied()
                        .unwrap_or_default(),
                    safe_name(name(drawing))
                ));
            }
            if visible == Some(false) && drawing.kind != DrawingKind::Page {
                notes.push(
                    Severity::Info,
                    name(drawing),
                    "hidden drawing object left out",
                );
                continue;
            }
            match drawing.kind {
                DrawingKind::Page => {}
                DrawingKind::Template => {
                    if let Some(template) = &drawing.template_geometry {
                        if template.curves.len().saturating_add(template.texts.len()) > 100_000 {
                            return Err(Error::Encode(
                                "template exceeds 100,000 primitives".into(),
                            ));
                        }
                        for curve in &template.curves {
                            if let Some(entity) =
                                geometry::placed_curve(curve, [0.0, 0.0], 1.0, 0.0)
                            {
                                document.entities.push(("FRAME".into(), entity));
                            } else {
                                notes.push_coded(Severity::Dropped, name(drawing), "dutchman/drawing.curve-not-supported", format!("{} template curves are not supported yet; supported primitives are retained", geometry::unsupported_kind(curve).unwrap_or("unresolved")));
                            }
                        }
                        for text in &template.texts {
                            // A text with no stored height has no size to write.
                            let Some(height) = text.height else {
                                continue;
                            };
                            document.entities.push((
                                "TITLE_BLOCK".into(),
                                Entity::Text {
                                    position: text.position.get(),
                                    height: height.get(),
                                    rotation: 0.0,
                                    text: text.text.clone(),
                                },
                            ));
                        }
                        notes.push(Severity::Degraded, name(drawing), "template primitives and resolved baseline text are kept; stroke, fill, font appearance and editable field associations are not carried");
                    } else {
                        notes.push_at(Stage::Project, Severity::Dropped, name(drawing), "template has no neutral primitives or resolved text; frame and title block cannot be written");
                    }
                }
                DrawingKind::View
                | DrawingKind::Projection
                | DrawingKind::Section
                | DrawingKind::Detail => {
                    if drawing.curves.is_empty() {
                        notes.push_at(Stage::Project, Severity::Dropped, name(drawing), "view curves are unavailable in the neutral drawing; no model projection is substituted");
                    }
                    if !drawing.curves.is_empty() && drawing.scale.is_none() {
                        notes.push_coded(Severity::Degraded, name(drawing), "dutchman/drawing.scale-unstated", "the effective view scale is unavailable; curves use 1:1 scale; set a fixed scale in the source drawing to retain its paper size");
                    }
                    for curve in &drawing.curves {
                        if curve.displayed == Some(false) {
                            continue;
                        }
                        let suffix = match curve.source {
                            None => "",
                            Some(CurveSource::Cosmetic) => "_COSMETIC",
                            Some(CurveSource::CenterLine) => "_CENTER",
                        };
                        let hidden = curve.visibility == Some(CurveVisibility::Hidden);
                        let layer = format!(
                            "VIEW_{}_{}{}{}",
                            drawing_order
                                .get(drawing.id.as_str())
                                .copied()
                                .unwrap_or_default(),
                            safe_name(name(drawing)),
                            suffix,
                            if hidden { "_HIDDEN" } else { "" }
                        );
                        document.layers.insert(layer.clone());
                        if hidden {
                            document.hidden_layers.insert(layer.clone());
                        }
                        if curve.source == Some(CurveSource::CenterLine) {
                            document.center_layers.insert(layer.clone());
                        }
                        if let Some(kind) = geometry::unsupported_kind(&curve.geometry) {
                            notes.push_coded(Severity::Dropped, name(drawing), "dutchman/drawing.curve-not-supported", format!("{kind} drawing curves are not supported yet; supported view curves are retained"));
                            continue;
                        }
                        if let Some(entity) = geometry::curve(&curve.geometry, drawing, offset) {
                            document.entities.push((layer, entity));
                        } else {
                            notes.push_at(
                                Stage::Project,
                                Severity::Dropped,
                                name(drawing),
                                "view curve has no resolved page origin",
                            );
                        }
                    }
                }
                DrawingKind::Annotation
                | DrawingKind::Balloon
                | DrawingKind::Leader
                | DrawingKind::Symbol => {
                    if drawing.kind != DrawingKind::Annotation {
                        notes.push(Severity::Dropped, name(drawing), "callout, leader or symbol geometry is not typed in Drawing; only resolved text can be carried");
                    }
                    if let Some(annotation) = annotations.get(drawing.object.as_str()) {
                        if !annotation.parameters.is_empty()
                            || !annotation.references.is_empty()
                            || !annotation.assets.is_empty()
                            || annotation.format.is_some()
                            || annotation.value.is_some()
                        {
                            notes.push(Severity::Dropped, name(drawing), "semantic annotation parameters, formatting expression, measurement, resource assets and associations are not carried; only resolved plain text and position are used");
                        }
                        let position = drawing.position.map(|p| p.get());
                        if let Some([x, y]) = position.filter(|_| !annotation.text.is_empty()) {
                            let height = annotation.text_style.height.map_or(2.5, |h| h.get());
                            let angle = drawing.rotation.map_or(0.0, |r| r.get());
                            let rotation = angle.to_degrees();
                            let line_count = annotation
                                .text
                                .iter()
                                .flat_map(|fragment| fragment.split('\n'))
                                .take(100_001)
                                .count();
                            if line_count > 100_000 {
                                return Err(Error::Encode(
                                    "drawing exceeds 100,000 text lines".into(),
                                ));
                            }
                            let preceding = u32::try_from(line_count.saturating_sub(1))
                                .map_err(|_| Error::Encode("drawing has too many lines".into()))?;
                            let block_shift = annotation.anchor.map_or(0.0, |anchor| match anchor
                                .vertical
                            {
                                cadmpeg_ir::pmi::VerticalAnchor::Middle => {
                                    f64::from(preceding) * height * 1.4 / 2.0
                                }
                                cadmpeg_ir::pmi::VerticalAnchor::Bottom => {
                                    f64::from(preceding) * height * 1.4
                                }
                                _ => 0.0,
                            });
                            let mut line_index = 0_u32;
                            let mut written_lines = 0_u32;
                            for fragment in &annotation.text {
                                for line in fragment.split('\n') {
                                    let line = line.strip_suffix('\r').unwrap_or(line);
                                    text_lines = text_lines.saturating_add(1);
                                    if text_lines > 100_000 {
                                        return Err(Error::Encode(
                                            "drawing exceeds 100,000 text lines".into(),
                                        ));
                                    }
                                    if line.chars().take(4097).count() > 4096 {
                                        return Err(Error::Encode(
                                            "DXF text needs lines of at most 4096 characters"
                                                .into(),
                                        ));
                                    }
                                    if !line.is_empty() {
                                        let offset =
                                            f64::from(line_index) * height * 1.4 - block_shift;
                                        let position =
                                            [x + offset * angle.sin(), y - offset * angle.cos()];
                                        let entity = if let Some(anchor) = annotation.anchor {
                                            Entity::AnchoredText {
                                                position,
                                                height,
                                                rotation,
                                                text: line.to_owned(),
                                                anchor,
                                            }
                                        } else {
                                            Entity::Text {
                                                position,
                                                height,
                                                rotation,
                                                text: line.to_owned(),
                                            }
                                        };
                                        if entity.approximate_baseline() {
                                            notes.push_coded(Severity::Degraded, name(drawing), "dutchman/drawing.mtext-baseline", "long text uses the MTEXT bottom anchor; exact font baseline placement is not supported yet");
                                        }
                                        document.entities.push(("ANNOTATIONS".into(), entity));
                                        written_lines = written_lines.saturating_add(1);
                                    }
                                    line_index = line_index.saturating_add(1);
                                }
                            }
                            notes.push(Severity::Info, name(drawing), format!("kept {written_lines} text entities across {line_index} lines at the page position on ANNOTATIONS"));
                            notes.push(Severity::Degraded, name(drawing), "text keeps neutral physical height when available, otherwise 2.5 mm, with line spacing at 1.4 times height; font family and rich styling are not mapped yet");
                        } else {
                            notes.push(Severity::Dropped, name(drawing), "annotation has no resolved text or page position in SemanticAnnotation / Drawing");
                        }
                    } else {
                        notes.push(
                            Severity::Dropped,
                            name(drawing),
                            "annotation has no SemanticAnnotation text record",
                        );
                    }
                }
                DrawingKind::Dimension => {
                    saw_dimensions = true;
                    if let Some(annotation) = annotations.get(drawing.object.as_str()) {
                        if let Some((label, [x, y])) = dimensions::label(annotation)
                            .zip(dimensions::text_position(drawing, annotation))
                        {
                            let height = annotation.text_style.height.map_or(2.5, |h| h.get());
                            let rotation = drawing
                                .rotation
                                .map_or(0.0, |angle| angle.get().to_degrees());
                            let entity = match annotation.anchor {
                                Some(anchor) => Entity::AnchoredText {
                                    position: [x, y],
                                    height,
                                    rotation,
                                    text: label,
                                    anchor,
                                },
                                None => Entity::Text {
                                    position: [x, y],
                                    height,
                                    rotation,
                                    text: label,
                                },
                            };
                            if entity.approximate_baseline() {
                                notes.push_coded(Severity::Degraded, name(drawing), "dutchman/drawing.mtext-baseline", "long text uses the MTEXT bottom anchor; exact font baseline placement is not supported yet");
                            }
                            document.entities.push(("DIMENSIONS".into(), entity));
                            written_dimensions += 1;
                            if dimensions::lines(annotation, Some([x, y]), &mut document.entities) {
                                lined_dimensions += 1;
                                notes.push(Severity::Degraded, name(drawing), "dimension uses neutral reference anchors with generated non-associative lines and open arrows; source line spacing, arrow styling, font family, numeric formatting and associations are not carried");
                            } else {
                                notes.push(Severity::Degraded, name(drawing), "dimension is text only: neutral reference anchors or a supported linear/radial kind are unavailable; lines and arrows cannot be placed; font family, numeric formatting and associations are not carried");
                            }
                        } else {
                            omitted_dimensions += 1;
                            notes.push_at(Stage::Project, Severity::Dropped, name(drawing), "dimension has no neutral measurement or replacement text, supported kind, or resolved text position");
                        }
                    } else {
                        omitted_dimensions += 1;
                        notes.push_at(
                            Stage::Project,
                            Severity::Dropped,
                            name(drawing),
                            "dimension has no neutral semantic annotation record",
                        );
                    }
                }
                _ => notes.push(
                    Severity::Dropped,
                    name(drawing),
                    format!(
                        "{} drawing geometry is not supported yet",
                        drawing.runtime_type.as_deref().unwrap_or("unknown")
                    ),
                ),
            }
            if document.entities.len() > 100_000 {
                return Err(Error::Encode("DXF page exceeds 100,000 entities".into()));
            }
            if !drawing.parameters.is_empty()
                || !drawing.relationships.is_empty()
                || drawing.base_view.is_some()
                || !drawing.assets.is_empty()
            {
                notes.push(Severity::Dropped, name(drawing), format!("remaining source metadata, associations and resources are not carried in DXF (parameters: {}; relationship roles: {}; assets: {}); typed placement is used for page entities, Views/Group and template links for page membership", drawing.parameters.keys().map(|s| s.as_str()).collect::<Vec<_>>().join(", "), drawing.relationships.keys().map(|s| s.as_str()).collect::<Vec<_>>().join(", "), drawing.assets.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
            }
        }
        let mut counts: BTreeMap<_, _> = document.layers.iter().map(|l| (l.clone(), 0)).collect();
        counts.entry("0".to_owned()).or_default();
        for (layer, _) in &document.entities {
            *counts.entry(layer.clone()).or_default() += 1;
        }
        let bytes = document.encode()?;
        total_bytes = total_bytes.saturating_add(bytes.len());
        if total_bytes > 64 * 1024 * 1024 {
            return Err(Error::Encode("drawing DXF outputs exceed 64 MiB".into()));
        }
        result.push(Page {
            name: name(page).to_owned(),
            bytes,
            report: notes,
            entities_per_layer: counts,
            dimension_representation: if !saw_dimensions {
                "none"
            } else if written_dimensions == 0 {
                "omitted_missing_ir"
            } else if lined_dimensions == written_dimensions && omitted_dimensions == 0 {
                "lines_and_text"
            } else if lined_dimensions > 0 {
                "partial_lines_and_text"
            } else if omitted_dimensions > 0 {
                "partial_text_only"
            } else {
                "text_only"
            },
        });
    }
    if selected.is_none() {
        for drawing in drawings.iter().filter(|d| !reached.contains(d.id.as_str())) {
            report.push(
                Severity::Dropped,
                name(drawing),
                "drawing object has no resolved membership in an exported page",
            );
        }
        let reached_objects: BTreeSet<_> = drawings
            .iter()
            .filter(|d| reached.contains(d.id.as_str()))
            .map(|d| d.object.as_str())
            .collect();
        for annotation in &annotation_records {
            if !reached_objects.contains(annotation.object.as_str()) {
                report.push(
                    Severity::Dropped,
                    annotation.object.as_str(),
                    "semantic annotation has no resolved membership in an exported drawing page",
                );
            }
        }
    }
    report.push(Severity::Info, "drawing output", "DXF carries pages only; 3D model geometry, feature history, sketches, assembly structure and non-drawing data are outside drawing output");
    Ok(result)
}

#[cfg(test)]
mod reference_tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn reference(wire: &str) -> dutchman_core::drawing_records::DrawingLink {
        cadmpeg_ir::design::read::from_str(wire, &Default::default()).unwrap()
    }

    #[test]
    fn local_drawing_links_follow_complete_source_object_names() {
        let objects = BTreeMap::from([("Front", Some("synthetic:model:drawing#front"))]);
        let link = reference(
            r#"{"target":{"kind":"unresolved"},"native":{"codec":"fcstd","value":{"kind":"text","value":"Front"}}}"#,
        );
        assert_eq!(
            drawing_target(&link, &objects),
            Some("synthetic:model:drawing#front")
        );
    }

    #[test]
    fn subelements_missing_objects_and_ambiguous_names_are_not_page_members() {
        let objects = BTreeMap::from([("Front", None)]);
        for source in ["Front", "Front.Edge1", "Missing"] {
            let wire = format!(
                r#"{{"target":{{"kind":"unresolved"}},"native":{{"codec":"fcstd","value":{{"kind":"text","value":"{source}"}}}}}}"#
            );
            assert_eq!(drawing_target(&reference(&wire), &objects), None);
        }
    }

    #[test]
    fn external_and_scoped_references_do_not_select_a_local_drawing() {
        let objects = BTreeMap::from([("Front", Some("synthetic:model:drawing#front"))]);
        for wire in [
            r#"{"target":{"kind":"external","value":{"document":"other.FCStd","object":"Front"}},"native":{"codec":"fcstd","value":{"kind":"text","value":"Front"}}}"#,
            r#"{"target":{"kind":"entity","value":{"entity":{"kind":"occurrence","value":"synthetic:model:occurrence#one"},"path":[]}},"native":{"codec":"fcstd","value":{"kind":"text","value":"Front"}}}"#,
            r#"{"target":{"kind":"entity","value":{"entity":{"kind":"occurrence","value":"synthetic:model:occurrence#one"},"state":{"of":{"kind":"tool","value":"synthetic:design:feature#earlier"}}}},"native":{"codec":"fcstd","value":{"kind":"text","value":"Front"}}}"#,
            r#"{"target":{"kind":"unresolved"},"native":{"codec":"other","value":{"kind":"text","value":"Front"}}}"#,
        ] {
            assert_eq!(drawing_target(&reference(wire), &objects), None);
        }
    }
}
