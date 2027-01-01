//! DXF pages from the neutral drawing arena. Native formats are decoded by cadmpeg.

#[cfg(test)]
mod check;
mod dimensions;
mod document;
pub mod entities;
mod geometry;
mod marks;
mod places;
mod roles;
mod splines;
mod tags;
mod text;
#[cfg(test)]
mod whole_file_tests;
mod window;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::parameter::Tolerance;
use cadmpeg_ir::drawings::{
    CurveSource, CurveVisibility, Drawing, DrawingDefinition, ViewDerivation,
};
use cadmpeg_ir::pmi::{
    DimensionDisplay, HorizontalAnchor, PmiAnnotation, PmiDefinition, Presentation,
    PresentationForm, TextAnchor, VerticalAnchor,
};
use document::Document;
use dutchman_core::drawing::{annotation_name, items, name, Arena, Frame};
use dutchman_core::{Error, Model, Report, Severity, Stage};
use entities::{Align, Entity};
use places::{spot, Spot};
use roles::Role;
use window::{Window, Windows};

/// A capital letter's height as a share of the em size a template states for its text.
const CAPITAL_PER_EM: f64 = 0.7;
/// The text height used where the source states none.
const DEFAULT_TEXT: f64 = 2.5;
/// The most characters of one annotation.
const MAX_TEXT: usize = 1_000_000;

/// How a page's dimensions are written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Dimensions {
    /// As DXF dimensions, which a CAD program can edit.
    #[default]
    Real,
    /// As the lines and text they are drawn with, for a program that does not show dimensions.
    Plain,
}

/// A drawing record still to be written, as its lister places it.
#[derive(Clone, Copy)]
struct Listed<'a> {
    id: &'a str,
    frame: Frame,
    /// Whether every listing from the sheet down states a position.
    placed: bool,
    /// The clip's window it shows through.
    window: Option<usize>,
}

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

/// Map selected pages. An absent selection exports all pages in source order.
pub fn pages(
    model: &Model,
    selected: Option<&str>,
    dimensions: Dimensions,
    report: &mut Report,
) -> Result<Vec<Page>, Error> {
    pages_from_records(
        &model.ir.model.drawings,
        &model.ir.model.pmi,
        selected,
        dimensions,
        report,
    )
}

fn pages_from_records(
    drawings: &[Drawing],
    pmi: &[PmiAnnotation],
    selected: Option<&str>,
    style: Dimensions,
    report: &mut Report,
) -> Result<Vec<Page>, Error> {
    if drawings.len() > 100_000
        || pmi.len() > 100_000
        || drawings.iter().map(|d| d.curves().len()).sum::<usize>() > 100_000
    {
        return Err(Error::Encode("drawing exceeds 100,000 objects".into()));
    }
    let mut source: Vec<_> = drawings
        .iter()
        .filter(|d| matches!(d.definition, DrawingDefinition::Sheet(_)))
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
    let arena = Arena::new(drawings);
    let by_pmi: BTreeMap<&str, &PmiAnnotation> = pmi.iter().map(|a| (a.id.as_str(), a)).collect();
    // The drawn annotations of each sheet, in source order.
    let mut on_sheet: BTreeMap<&str, Vec<(&PmiAnnotation, Spot<'_>)>> = BTreeMap::new();
    for annotation in pmi {
        if let Some(spot) = spot(&arena, &by_pmi, annotation) {
            on_sheet
                .entry(spot.sheet.id.as_str())
                .or_default()
                .push((annotation, spot));
        }
    }
    let view_layer = |drawing: &Drawing, suffix: &str| {
        format!(
            "VIEW_{}_{}{suffix}",
            drawing_order
                .get(drawing.id.as_str())
                .copied()
                .unwrap_or_default(),
            safe_name(name(drawing))
        )
    };
    let mut reached = BTreeSet::new();
    let mut reached_annotations = BTreeSet::new();
    let mut result = Vec::new();
    let mut total_bytes = 0_usize;
    let mut mapped_objects = 0_usize;
    let mut text_lines = 0_usize;
    for page in source {
        let DrawingDefinition::Sheet(stated) = &page.definition else {
            continue;
        };
        let mut document = Document::default();
        document.layers.extend(
            [
                ("DIMENSIONS", Role::Dimension),
                ("ANNOTATIONS", Role::Annotation),
                ("TITLE_BLOCK", Role::TitleBlock),
                ("FRAME", Role::Frame),
            ]
            .map(|(layer, role)| (layer.to_owned(), role)),
        );
        let mut notes = Report::default();
        let mut saw_dimensions = false;
        let mut written_dimensions = 0_usize;
        let mut omitted_dimensions = 0_usize;
        let mut lined_dimensions = 0_usize;
        notes.push(Severity::Info, name(page), "DXF R2000 in millimeters; one file per page; page selection uses the source object name");
        let template = stated.template.as_ref();
        let size = stated
            .size
            .or_else(|| match &arena.by_id.get(template?.as_str())?.definition {
                DrawingDefinition::Template(template) => template.size,
                _ => None,
            });
        if let Some(size) = size {
            document.sheet = Some([size.width.get(), size.height.get()]);
        } else {
            notes.push_at(Stage::Project, Severity::Dropped, name(page), "sheet dimensions are unavailable in the neutral drawing; DXF page limits are not set");
        }
        let on_page = |id| Listed {
            id,
            frame: Frame::SHEET,
            placed: true,
            window: None,
        };
        let mut queue = vec![on_page(page.id.as_str())];
        if let Some(template) = template {
            queue.push(on_page(template.as_str()));
        }
        let mut windows = Windows::default();
        // Every record of the page, and its views that show a part of another view.
        let mut visited: BTreeMap<&str, Listed<'_>> = BTreeMap::new();
        let mut derived = Vec::new();
        while let Some(mut listed) = queue.pop() {
            let Listed { id, frame, .. } = listed;
            if visited.contains_key(id) {
                continue;
            }
            visited.insert(id, listed);
            mapped_objects = mapped_objects.saturating_add(1);
            if mapped_objects > 100_000 {
                return Err(Error::Encode(
                    "drawing exceeds 100,000 page object placements".into(),
                ));
            }
            reached.insert(id);
            let Some(drawing) = arena.by_id.get(id).copied() else {
                notes.push(
                    Severity::Dropped,
                    name(page),
                    format!("drawing relationship {id} is not available in the IR"),
                );
                continue;
            };
            let visible = drawing.visible;
            let window = match &drawing.definition {
                DrawingDefinition::Clip(clip) => clip.size.filter(|_| listed.placed),
                _ => None,
            };
            if let Some(size) = window {
                let window = Window::new(frame, [size.width.get(), size.height.get()]);
                listed.window = Some(windows.add(window, listed.window)?);
                visited.insert(id, listed);
            }
            // A page's, group's or clip's items are typed drawing ids, in source order.
            for placed in items(drawing).iter().rev() {
                if arena.by_id.contains_key(placed.drawing.as_str()) {
                    queue.push(Listed {
                        id: placed.drawing.as_str(),
                        frame: frame.place(placed),
                        placed: listed.placed && placed.position.is_some(),
                        window: listed.window,
                    });
                } else {
                    notes.push(
                        Severity::Dropped,
                        name(drawing),
                        "a listed view is not a drawing of the document",
                    );
                }
            }
            if matches!(drawing.definition, DrawingDefinition::View(_)) {
                document
                    .layers
                    .insert(view_layer(drawing, ""), Role::Visible);
            }
            if visible == Some(false) && !matches!(drawing.definition, DrawingDefinition::Sheet(_))
            {
                notes.push(
                    Severity::Info,
                    name(drawing),
                    "hidden drawing object left out",
                );
                continue;
            }
            match &drawing.definition {
                DrawingDefinition::Sheet(_) | DrawingDefinition::Set(_) => {}
                DrawingDefinition::ProjectionGroup(_) => {}
                DrawingDefinition::Clip(_) => notes.push(
                    Severity::Degraded,
                    name(drawing),
                    if window.is_some() {
                        "view curves are cut at the clip's window, and annotations placed on the clip outside it are left out; whether the window has a frame is not carried"
                    } else {
                        "the clip's window has no stated size or place; what it holds is written whole"
                    },
                ),
                DrawingDefinition::Template(template) => {
                    if let Some(template) = &template.geometry {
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
                                notes.push(
                                    Severity::Dropped,
                                    name(drawing),
                                    "a template curve has no DXF form; the curve was left out",
                                );
                            }
                        }
                        let mut without_size = 0_usize;
                        for text in &template.texts {
                            let Some(height) = text.height else {
                                without_size += 1;
                                continue;
                            };
                            document.entities.push((
                                "TITLE_BLOCK".into(),
                                Entity::Text {
                                    position: text.position.get(),
                                    height: height.get() * CAPITAL_PER_EM,
                                    rotation: 0.0,
                                    align: Align::Left,
                                    // An SVG text shows a line end as a space.
                                    text: text.text.replace(['\n', '\r'], " "),
                                },
                            ));
                        }
                        if without_size > 0 {
                            notes.push(
                                Severity::Dropped,
                                name(drawing),
                                format!("title block texts with no stated height were left out: {without_size}"),
                            );
                        }
                        notes.push(Severity::Degraded, name(drawing), "template primitives and resolved baseline text are kept; stroke, fill, font appearance, and editable field associations are not carried");
                    } else {
                        notes.push_at(Stage::Project, Severity::Dropped, name(drawing), "template has no neutral primitives or resolved text; frame and title block cannot be written");
                    }
                }
                DrawingDefinition::View(view) => {
                    if view.curves.is_empty() {
                        notes.push_at(Stage::Project, Severity::Dropped, name(drawing), "view curves are unavailable in the neutral drawing; no model projection is substituted");
                    }
                    if view.derivation.is_some() {
                        derived.push(drawing);
                    }
                    if view.caption.is_some() {
                        notes.push(
                            Severity::Dropped,
                            name(drawing),
                            "the caption under the view is not written, because its place is not stated",
                        );
                    }
                    let scale = arena.scale(drawing, page).unwrap_or_else(|| {
                        notes.push_at(
                            Stage::Project,
                            Severity::Degraded,
                            name(drawing),
                            "the view's scale is not stated; it is written at 1:1",
                        );
                        1.0
                    });
                    let mut not_shown = 0_usize;
                    let mut outside = 0_usize;
                    let mut uncut = 0_usize;
                    for curve in &view.curves {
                        if curve.displayed == Some(false) {
                            not_shown += 1;
                            continue;
                        }
                        let suffix = match curve.source {
                            None => "",
                            Some(CurveSource::Cosmetic) => "_COSMETIC",
                            Some(CurveSource::CenterLine) => "_CENTER",
                        };
                        let hidden = curve.visibility == Some(CurveVisibility::Hidden);
                        let layer = view_layer(
                            drawing,
                            &format!("{suffix}{}", if hidden { "_HIDDEN" } else { "" }),
                        );
                        let role = match curve.source {
                            _ if hidden => Role::Hidden,
                            Some(CurveSource::CenterLine) => Role::Center,
                            Some(CurveSource::Cosmetic) => Role::Cosmetic,
                            None => Role::Visible,
                        };
                        document.layers.insert(layer.clone(), role);
                        if !listed.placed {
                            notes.push_at(
                                Stage::Project,
                                Severity::Dropped,
                                name(drawing),
                                "view curve has no resolved page origin",
                            );
                        } else if let Some(entity) = geometry::curve(&curve.geometry, frame, scale)
                        {
                            let (shown, whole) = windows.cut(listed.window, entity);
                            outside += usize::from(shown.is_empty());
                            uncut += usize::from(whole);
                            document
                                .entities
                                .extend(shown.into_iter().map(|entity| (layer.clone(), entity)));
                        } else {
                            notes.push_at(
                                Stage::Project,
                                Severity::Dropped,
                                name(drawing),
                                "a curve has no DXF form (a NURBS curve of a degree above 10 or with a weight that is not positive, or a value out of range); the curve was left out",
                            );
                        }
                    }
                    if not_shown > 0 {
                        notes.push(
                            Severity::Info,
                            name(drawing),
                            format!("view curves that the drawing does not show were left out: {not_shown}"),
                        );
                    }
                    if outside > 0 {
                        notes.push(
                            Severity::Info,
                            name(drawing),
                            format!("view curves outside the clip's window were left out: {outside}"),
                        );
                    }
                    if uncut > 0 {
                        notes.push(
                            Severity::Degraded,
                            name(drawing),
                            format!("splines across the edge of the clip's window were written whole: {uncut}"),
                        );
                    }
                }
                DrawingDefinition::Native { native_type } => notes.push(
                    Severity::Dropped,
                    name(drawing),
                    format!(
                        "{} drawing geometry is not supported yet",
                        native_type.as_ref().map_or("unknown", |t| t.as_str())
                    ),
                ),
            }
            if document.entities.len() > 100_000 {
                return Err(Error::Encode("DXF page exceeds 100,000 entities".into()));
            }
            if !drawing.assets.is_empty() {
                notes.push(Severity::Dropped, name(drawing), format!("remaining source resources are not carried in DXF (assets: {}); typed placement is used for page entities, and listings and template links for page membership", drawing.assets.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
            }
        }
        for drawing in derived {
            let DrawingDefinition::View(view) = &drawing.definition else {
                continue;
            };
            let (parent, center, radius, mark) = match &view.derivation {
                Some(ViewDerivation::Section { .. }) => {
                    notes.push_at(Stage::Project, Severity::Dropped, name(drawing), "the hatch of the cut area, and the section line on the view it is cut from, are not written: the neutral drawing does not state the cut area or where the line lies");
                    continue;
                }
                Some(ViewDerivation::Detail {
                    of,
                    mark,
                    center,
                    radius,
                }) => (of, center, radius, mark),
                Some(ViewDerivation::Projected { .. }) | None => continue,
            };
            let parent = parent.as_ref().and_then(|id| {
                let listed = visited.get(id.as_str()).filter(|listed| listed.placed)?;
                let parent = arena.by_id.get(id.as_str()).copied()?;
                (parent.visible != Some(false)).then_some((parent, listed))
            });
            let Some((((parent, listed), center), radius)) = parent.zip(*center).zip(*radius)
            else {
                notes.push_at(Stage::Project, Severity::Dropped, name(drawing), "the circle around this detail is not written: its view, center, or radius is not available on this page");
                continue;
            };
            let scale = arena.scale(parent, page).unwrap_or(1.0);
            let center = center.get().map(|part| part * scale);
            let marks = marks::detail(
                listed.frame.apply(center),
                radius.get() * scale,
                mark.as_ref().map(|mark| mark.as_str()),
                DEFAULT_TEXT,
            );
            if !marks.iter().all(Entity::fits) {
                notes.push(
                    Severity::Dropped,
                    name(drawing),
                    "the circle around this detail is out of range and was left out",
                );
                continue;
            }
            let layer = view_layer(parent, "_DETAIL");
            document.layers.insert(layer.clone(), Role::Detail);
            for entity in marks {
                let (shown, _) = windows.cut(listed.window, entity);
                document
                    .entities
                    .extend(shown.into_iter().map(|entity| (layer.clone(), entity)));
            }
            notes.push(Severity::Degraded, name(drawing), "the circle around this detail is on the view it enlarges; the place and height of its mark, and its line style, are not carried");
        }
        for (annotation, spot) in on_sheet.remove(page.id.as_str()).unwrap_or_default() {
            let PmiDefinition::Presentation(presentation) = &annotation.definition else {
                continue;
            };
            reached_annotations.insert(annotation.id.as_str());
            let subject = annotation_name(annotation);
            if annotation.visible == Some(false) {
                notes.push(Severity::Info, subject, "hidden drawing object left out");
                continue;
            }
            if !spot.placed {
                if matches!(presentation.form, Some(PresentationForm::Dimension(_))) {
                    saw_dimensions = true;
                    omitted_dimensions += 1;
                }
                notes.push_at(
                    Stage::Project,
                    Severity::Dropped,
                    subject,
                    "what the annotation lies on has no resolved place on the page",
                );
                continue;
            }
            let position = spot.at;
            // The clip itself hides what is placed on it beyond its window.
            let window = matches!(spot.host.definition, DrawingDefinition::Clip(_))
                .then(|| visited.get(spot.host.id.as_str())?.window)
                .flatten();
            if position.is_some_and(|at| !windows.hold(window, at)) {
                notes.push(
                    Severity::Info,
                    subject,
                    "annotation outside its clip's window left out",
                );
                continue;
            }
            match &presentation.form {
                Some(PresentationForm::Dimension(display)) => {
                    saw_dimensions = true;
                    let semantic = presentation
                        .semantics
                        .iter()
                        .filter_map(|id| by_pmi.get(id.as_str()))
                        .find_map(|a| match &a.definition {
                            PmiDefinition::Dimension(dimension) => Some(dimension),
                            _ => None,
                        });
                    if semantic.is_none() {
                        omitted_dimensions += 1;
                        notes.push_at(
                            Stage::Project,
                            Severity::Dropped,
                            subject,
                            "dimension has no neutral semantic annotation record",
                        );
                    } else if let Some((label, text_at)) =
                        dimensions::label(presentation.text.as_deref(), semantic, Some(display))
                            .zip(position)
                    {
                        let height = text_height(presentation);
                        let kind = semantic.and_then(dimensions::kind);
                        let value = semantic
                            .and_then(|dimension| dimension.literal_nominal())
                            .map(|nominal| nominal.value.get());
                        note_height(presentation, subject, &mut notes);
                        let drawn = draw_dimension(display, kind, &spot, text_at, |layout| {
                            dimensions::drawn(layout, &label, value, height)
                        });
                        let drawn = match style {
                            Dimensions::Real => drawn,
                            Dimensions::Plain => drawn.map(Drawn::plain),
                        };
                        if presentation.text.is_some()
                            && semantic.is_some_and(|dimension| {
                                matches!(
                                    dimension.tolerance,
                                    Some(
                                        Tolerance::Deviations(_)
                                            | Tolerance::Fit { .. }
                                            | Tolerance::SingleLimit(_)
                                    )
                                )
                            })
                        {
                            notes.push(
                                Severity::Dropped,
                                subject,
                                "the dimension shows its replacement text without its tolerance",
                            );
                        }
                        written_dimensions += 1;
                        if let Some(Drawn::Lines(entities)) = drawn {
                            lined_dimensions += 1;
                            document.entities.extend(
                                entities
                                    .into_iter()
                                    .map(|entity| ("DIMENSIONS".to_owned(), entity)),
                            );
                            notes.push(Severity::Degraded, subject, if style == Dimensions::Plain {
                                "written as plain lines and text, as asked; no program can edit it as a dimension, and the source's line spacing, arrow style, and font family are not carried"
                            } else {
                                "written as loose lines, arrows, and text, because a DXF dimension cannot hold its text of more than 250 characters; the source's line spacing, arrow style, and font family, and its link to the model's edges, are not carried"
                            });
                        } else if let Some(Drawn::Dimension(entity)) = drawn {
                            lined_dimensions += 1;
                            document.entities.push(("DIMENSIONS".into(), entity));
                            notes.push(Severity::Degraded, subject, "written as a DXF dimension, with lines and arrows generated from its reference points; the source's line spacing, arrow style, and font family, and its link to the model's edges, are not carried");
                        } else {
                            let text = label.coded();
                            if text.len() > MAX_TEXT {
                                return Err(too_long());
                            }
                            let plain = match style {
                                Dimensions::Real => Vec::new(),
                                Dimensions::Plain => label.drawn(text_at, height),
                            };
                            if !plain.is_empty() && plain.iter().all(Entity::fits) {
                                document.entities.extend(
                                    plain
                                        .into_iter()
                                        .map(|line| ("DIMENSIONS".to_owned(), line)),
                                );
                            } else {
                                document.entities.push((
                                    "DIMENSIONS".into(),
                                    Entity::Paragraph {
                                        position: text_at,
                                        height,
                                        rotation: 0.0,
                                        attachment: 5,
                                        text,
                                    },
                                ));
                            }
                            if let Some(frame) = label.frame(text_at, height) {
                                document.entities.push(("DIMENSIONS".into(), frame));
                            }
                            notes.push(Severity::Degraded, subject, "dimension is text only: its reference points or a supported linear or radial kind are not available, so no lines or arrows are written; font family and its link to the model's edges are not carried");
                        }
                    } else {
                        omitted_dimensions += 1;
                        notes.push_at(Stage::Project, Severity::Dropped, subject, "dimension has no neutral measurement or replacement text, supported kind, or resolved text position");
                    }
                }
                Some(PresentationForm::Image | PresentationForm::CenterMark { .. }) => notes.push(
                    Severity::Dropped,
                    subject,
                    "image and center mark drawing geometry is not supported yet",
                ),
                Some(form) => {
                    // A balloon's place is the center of its text where the source says no other.
                    let anchor = presentation.anchor.or_else(|| {
                        matches!(form, PresentationForm::Balloon { .. }).then_some(TextAnchor {
                            horizontal: HorizontalAnchor::Center,
                            vertical: VerticalAnchor::Middle,
                        })
                    });
                    let marks = match form {
                        PresentationForm::Leader { path } => {
                            marks::leader(path.iter().map(|at| spot.beside(at.get())).collect())
                        }
                        PresentationForm::Balloon { tip } => presentation
                            .text
                            .as_deref()
                            .filter(|text| !text.trim().is_empty())
                            .zip(position)
                            .map(|(text, at)| {
                                let tip = tip.map(|tip| spot.in_view(tip.get()));
                                let height = text_height(presentation);
                                let center = anchor.map_or(at, |anchor| {
                                    marks::middle(text, at, height, anchor, spot.angle)
                                });
                                marks::balloon(text, center, height, tip)
                            }),
                        _ => None,
                    }
                    .filter(|marks| marks.iter().all(Entity::fits));
                    let written = marks.is_some();
                    document.entities.extend(
                        marks
                            .into_iter()
                            .flatten()
                            .map(|entity| ("ANNOTATIONS".to_owned(), entity)),
                    );
                    match form {
                        PresentationForm::Note => {}
                        PresentationForm::Leader { .. } if written => notes.push(Severity::Degraded, subject, "written as a line with an arrow at its first point; the source's end symbols, width, and color are not carried"),
                        PresentationForm::Leader { .. } => notes.push_at(Stage::Project, Severity::Dropped, subject, "the leader's points are not available, so it is not written"),
                        PresentationForm::Balloon { tip } if written => {
                            notes.push(Severity::Degraded, subject, "written as its text in a circle with a straight line to its tip; the source's outline, bend, and end symbol are not carried");
                            if tip.is_none() {
                                notes.push_at(
                                    Stage::Project,
                                    Severity::Dropped,
                                    subject,
                                    "the point the balloon shows is not available, so it has no line",
                                );
                            }
                        }
                        PresentationForm::Balloon { .. } => notes.push_at(Stage::Project, Severity::Dropped, subject, "the balloon has no resolved text or page position, so its outline is not written"),
                        _ => notes.push(Severity::Dropped, subject, "a symbol's picture is not supported yet; only its resolved text is written"),
                    }
                    if matches!(form, PresentationForm::Leader { .. })
                        && presentation.text.is_none()
                    {
                        if !presentation.assets.is_empty() {
                            notes.push(
                                Severity::Dropped,
                                subject,
                                "annotation resource assets and associations are not carried",
                            );
                        }
                        continue;
                    }
                    if let Some(text) = &presentation.text {
                        if !presentation.assets.is_empty() {
                            notes.push(Severity::Dropped, subject, "annotation resource assets and associations are not carried; only resolved plain text and position are used");
                        }
                        if let Some([x, y]) = position.filter(|_| !text.trim().is_empty()) {
                            if text.len() > MAX_TEXT {
                                return Err(too_long());
                            }
                            let height = text_height(presentation);
                            let angle = spot.angle;
                            note_height(presentation, subject, &mut notes);
                            let rotation = angle.to_degrees();
                            let mut written_lines = 0_u32;
                            let mut line_count = 0_u32;
                            for line in text::lines(text) {
                                text_lines = text_lines.saturating_add(1);
                                if text_lines > 100_000 {
                                    return Err(Error::Encode(
                                        "drawing exceeds 100,000 text lines".into(),
                                    ));
                                }
                                if line.chars().take(4097).count() > 4096 {
                                    return Err(Error::Encode(
                                        "DXF text needs lines of at most 4096 characters".into(),
                                    ));
                                }
                                line_count = line_count.saturating_add(1);
                                if !line.is_empty() {
                                    written_lines = written_lines.saturating_add(1);
                                }
                            }
                            if let Some(attachment) = anchor.and_then(attachment) {
                                // One text holds every line, placed from the point of it the
                                // source states.
                                document.entities.push((
                                    "ANNOTATIONS".into(),
                                    Entity::Paragraph {
                                        position: [x, y],
                                        height,
                                        rotation,
                                        attachment,
                                        text: text::paragraph(text),
                                    },
                                ));
                                notes.push(Severity::Degraded, subject, "text keeps its height, turn, and alignment; font family, line spacing, and rich styling are not carried");
                            } else {
                                let align = match anchor.map(|at| at.horizontal) {
                                    Some(HorizontalAnchor::Center) => Align::Center,
                                    Some(HorizontalAnchor::Right) => Align::Right,
                                    Some(HorizontalAnchor::Left) | None => Align::Left,
                                };
                                for (index, line) in text::lines(text).enumerate() {
                                    if line.is_empty() {
                                        continue;
                                    }
                                    let offset = index as f64 * height * 1.4;
                                    document.entities.push((
                                        "ANNOTATIONS".into(),
                                        Entity::Text {
                                            position: [
                                                x + offset * angle.sin(),
                                                y - offset * angle.cos(),
                                            ],
                                            height,
                                            rotation,
                                            align,
                                            text: line.to_owned(),
                                        },
                                    ));
                                }
                                notes.push(Severity::Degraded, subject, "text keeps its height and turn, with line spacing at 1.4 times its height; font family and rich styling are not carried");
                            }
                            notes.push(Severity::Info, subject, format!("kept {written_lines} of {line_count} text lines with characters at the page position on ANNOTATIONS"));
                        } else {
                            notes.push(
                                Severity::Dropped,
                                subject,
                                "annotation has no resolved text or page position",
                            );
                        }
                    } else {
                        notes.push(
                            Severity::Dropped,
                            subject,
                            "annotation has no resolved text record",
                        );
                    }
                }
                None => notes.push_at(
                    Stage::Project,
                    Severity::Dropped,
                    subject,
                    "the neutral drawing does not say what kind of annotation this is, so it is not written",
                ),
            }
            if document.entities.len() > 100_000 {
                return Err(Error::Encode("DXF page exceeds 100,000 entities".into()));
            }
        }
        let mut counts: BTreeMap<_, _> = document.layers.keys().map(|l| (l.clone(), 0)).collect();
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
        for drawing in drawings.iter().filter(|d| {
            !reached.contains(d.id.as_str()) && !matches!(d.definition, DrawingDefinition::Set(_))
        }) {
            report.push(
                Severity::Dropped,
                name(drawing),
                "drawing object has no resolved membership in an exported page",
            );
        }
        for annotation in pmi {
            if matches!(annotation.definition, PmiDefinition::Presentation(_))
                && !reached_annotations.contains(annotation.id.as_str())
            {
                report.push(
                    Severity::Dropped,
                    annotation_name(annotation),
                    "semantic annotation has no resolved membership in an exported drawing page",
                );
            }
        }
    }
    report.push(Severity::Info, "drawing output", "DXF carries pages only; 3D model geometry, feature history, sketches, assembly structure, and non-drawing data are outside drawing output");
    Ok(result)
}

/// The height of an annotation's capital letters.
fn text_height(presentation: &Presentation) -> f64 {
    stated_height(presentation).unwrap_or(DEFAULT_TEXT)
}

/// The height of an annotation's capital letters, where the source states one.
fn stated_height(presentation: &Presentation) -> Option<f64> {
    let height = presentation.text_style.as_ref()?.height?;
    Some(height.get())
}

/// Says so where the height of a written text is not the source's.
fn note_height(presentation: &Presentation, subject: &str, notes: &mut Report) {
    if stated_height(presentation).is_none() {
        notes.push(
            Severity::Degraded,
            subject,
            format!("the text's height is not stated; it is written {DEFAULT_TEXT} mm high"),
        );
    }
}

fn too_long() -> Error {
    Error::Encode("DXF text needs at most 1,000,000 characters".into())
}

/// What a dimension with lines is written as.
enum Drawn {
    /// A DIMENSION, whose block holds its lines, arrows, and text.
    Dimension(Entity),
    /// The same lines, arrows, and text by themselves, where the file cannot hold a DIMENSION or
    /// plain lines are asked for.
    Lines(Vec<Entity>),
}

impl Drawn {
    /// The drawing as lines and text alone: an arrow is its outline, because not every simple
    /// program shows a filled triangle.
    fn plain(self) -> Self {
        let drawing = match self {
            Self::Dimension(Entity::Dimension(dimension)) => dimension.drawing,
            Self::Dimension(entity) => vec![entity],
            Self::Lines(lines) => lines,
        };
        Self::Lines(
            drawing
                .into_iter()
                .flat_map(|entity| match entity {
                    Entity::Solid { corners: [a, b, c] } => [(a, b), (b, c), (c, a)]
                        .map(|(start, end)| Entity::Line { start, end })
                        .to_vec(),
                    other => vec![other],
                })
                .collect(),
        )
    }
}

/// What `draw` makes of the display's reference points once they are on the page, when the file
/// can hold it.
fn draw_dimension(
    display: &DimensionDisplay,
    kind: Option<dimensions::Kind>,
    spot: &Spot<'_>,
    text_at: [f64; 2],
    draw: impl FnOnce(&dimensions::Layout<'_>) -> Option<entities::Dimension>,
) -> Option<Drawn> {
    let anchors: Vec<_> = display
        .anchors
        .iter()
        .map(|at| spot.in_view(at.get()))
        .collect();
    let layout = dimensions::Layout {
        kind,
        anchors: &anchors,
        text_at,
        line_at: display.line_at.map(|at| spot.beside(at.get())),
        directions: display.line_directions.map(|stated| {
            [
                stated.dimension_line.get() + spot.axes_angle(),
                stated.extension_lines.get() + spot.axes_angle(),
            ]
        }),
        model_per_page: 1.0 / spot.scale,
    };
    let dimension = draw(&layout)?;
    if !dimension.drawing.iter().all(Entity::fits) {
        return None;
    }
    let lines = dimension.drawing.clone();
    let entity = Entity::Dimension(Box::new(dimension));
    Some(if entity.fits() {
        Drawn::Dimension(entity)
    } else {
        Drawn::Lines(lines)
    })
}

/// DXF's number for the point a text is placed from: 1 to 9, by rows from the top left. A text
/// placed on the baseline of its first line has none.
fn attachment(anchor: TextAnchor) -> Option<u8> {
    let row = match anchor.vertical {
        VerticalAnchor::Top => 1,
        VerticalAnchor::Middle => 4,
        VerticalAnchor::Bottom => 7,
        VerticalAnchor::Baseline => return None,
    };
    Some(
        row + match anchor.horizontal {
            HorizontalAnchor::Left => 0,
            HorizontalAnchor::Center => 1,
            HorizontalAnchor::Right => 2,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::drawings::{
        Clip, DrawingCurve, DrawingCurveGeometry, DrawingId, Placed, Sheet, SheetSize, Template,
        TemplateGeometry, TemplateText, View,
    };
    use cadmpeg_ir::ids::{Identity, PmiId};
    use cadmpeg_ir::pmi::display::LineDirections;
    use cadmpeg_ir::pmi::{
        MeasuredAlong, Placement, PmiDimension, PmiDimensionKind, PmiQuantity, PmiValue, TextStyle,
    };
    use cadmpeg_ir::scalar::{Angle, PositiveLength, PositiveReal};
    use cadmpeg_ir::units::FiniteVector;

    fn id(name: &str) -> DrawingId {
        DrawingId::mint(format!("synthetic:test:drawing#{name}")).unwrap()
    }

    fn record(name: &str, definition: DrawingDefinition) -> Drawing {
        let mut drawing = Drawing::new(id(name), definition);
        drawing.native_ref = Some(Identity::new(format!("synthetic:test:object#{name}")).unwrap());
        drawing
    }

    fn placed(name: &str, at: [f64; 2]) -> Placed {
        Placed {
            drawing: id(name),
            position: FiniteVector::new(at),
            rotation: None,
        }
    }

    fn line(
        source: Option<CurveSource>,
        visibility: CurveVisibility,
        displayed: bool,
    ) -> DrawingCurve {
        DrawingCurve {
            geometry: DrawingCurveGeometry::Line {
                start: FiniteVector::new([1.0, 2.0]).unwrap(),
                end: FiniteVector::new([8.0, 9.0]).unwrap(),
            },
            visibility: Some(visibility),
            displayed: Some(displayed),
            source,
        }
    }

    /// A page with a template and one view at (20, 30), with a single line.
    fn model() -> Model {
        let view = record(
            "Front",
            DrawingDefinition::View(Box::new(View {
                curves: vec![line(None, CurveVisibility::Visible, true)],
                ..View::default()
            })),
        );
        let template = record(
            "Template",
            DrawingDefinition::Template(Template {
                geometry: Some(TemplateGeometry {
                    curves: vec![DrawingCurveGeometry::Line {
                        start: FiniteVector::new([0.0, 0.0]).unwrap(),
                        end: FiniteVector::new([10.0, 0.0]).unwrap(),
                    }],
                    texts: vec![TemplateText {
                        text: "Synthetic box".into(),
                        position: FiniteVector::new([5.0, 5.0]).unwrap(),
                        height: PositiveLength::new(3.5),
                    }],
                }),
                ..Template::default()
            }),
        );
        let page = record(
            "Page",
            DrawingDefinition::Sheet(Sheet {
                items: vec![placed("Front", [20.0, 30.0])],
                template: Some(id("Template")),
                ..Sheet::default()
            }),
        );
        let mut model = Model {
            ir: cadmpeg_ir::CadIr::empty().into(),
            fidelity: None,
            name: "Synthetic".into(),
            source_file: None,
            assembly: None,
            source_step: None,
            merge_bodies: false,
            openscad: None,
            configuration_geometry: Default::default(),
            preview: None,
            linked_copies: Default::default(),
        };
        model.ir.model.drawings = vec![page, view, template];
        model
    }

    fn pages_of(model: &Model) -> Vec<Page> {
        pages(model, None, Dimensions::Real, &mut Report::default()).unwrap()
    }

    fn plain_pages_of(model: &Model) -> Vec<Page> {
        pages(model, None, Dimensions::Plain, &mut Report::default()).unwrap()
    }

    fn text_of(page: &Page) -> &str {
        std::str::from_utf8(&page.bytes).unwrap()
    }

    fn presentation(
        name: &str,
        form: PresentationForm,
        text: Option<&str>,
        place: Option<[f64; 2]>,
        semantics: Vec<PmiId>,
    ) -> PmiAnnotation {
        let placement = Placement::Drawing {
            on: id("Page"),
            at: place.and_then(FiniteVector::new),
            rotation: None,
        };
        let mut shown = Presentation::new(text.map(str::to_owned), Some(placement), semantics);
        shown.form = Some(form);
        shown.text_style = Some(TextStyle {
            height: PositiveLength::new(5.0),
            font_family: None,
        });
        let mut annotation = PmiAnnotation::new(
            PmiId::mint(format!("synthetic:test:pmi#{name}:presentation")).unwrap(),
            Vec::new(),
            PmiDefinition::Presentation(shown),
        );
        annotation.native_ref =
            Some(Identity::new(format!("synthetic:test:object#{name}")).unwrap());
        annotation
    }

    fn dimension(
        model: &mut Model,
        kind: PmiDimensionKind,
        along: Option<MeasuredAlong>,
        value: f64,
        quantity: PmiQuantity,
    ) {
        let semantic_id = PmiId::mint("synthetic:test:pmi#Dimension:dimension").unwrap();
        let mut semantic = PmiDimension::new(kind);
        semantic.nominal = PmiValue::new(value, quantity).map(Dimension::Literal);
        semantic.along = along;
        let anchors = vec![
            FiniteVector::new([0.0, 0.0]).unwrap(),
            FiniteVector::new([12.0, 8.0]).unwrap(),
        ];
        let display = DimensionDisplay {
            number_format: None,
            negated: None,
            line_directions: None,
            anchors,
            line_at: None,
        };
        model.ir.model.pmi = vec![
            PmiAnnotation::new(
                semantic_id.clone(),
                Vec::new(),
                PmiDefinition::Dimension(semantic),
            ),
            presentation(
                "Dimension",
                PresentationForm::Dimension(display),
                None,
                Some([40.0, 50.0]),
                vec![semantic_id],
            ),
        ];
    }

    #[test]
    fn linear_radial_and_angular_dimensions_write_text_and_lines() {
        for (kind, along, quantity, representation) in [
            (
                PmiDimensionKind::Linear,
                None,
                PmiQuantity::Length,
                "lines_and_text",
            ),
            (
                PmiDimensionKind::Linear,
                Some(MeasuredAlong::SheetX),
                PmiQuantity::Length,
                "lines_and_text",
            ),
            (
                PmiDimensionKind::Linear,
                Some(MeasuredAlong::SheetY),
                PmiQuantity::Length,
                "lines_and_text",
            ),
            (
                PmiDimensionKind::Radius,
                None,
                PmiQuantity::Length,
                "lines_and_text",
            ),
            (
                PmiDimensionKind::Diameter,
                None,
                PmiQuantity::Length,
                "lines_and_text",
            ),
            (
                PmiDimensionKind::Angular,
                None,
                PmiQuantity::Angle,
                "text_only",
            ),
        ] {
            let mut model = model();
            dimension(&mut model, kind, along, 12.0, quantity);
            let pages = pages_of(&model);
            let page = &pages[0];
            assert_eq!(page.dimension_representation, representation);
            assert!(text_of(page).contains("$INSUNITS\n70\n4\n"));
            assert!(page.entities_per_layer["DIMENSIONS"] > 0);
        }
    }

    #[test]
    fn geometry_template_and_units_are_written() {
        let model = model();
        let pages = pages_of(&model);
        let page = &pages[0];
        assert_eq!(page.name, "Page");
        let text = text_of(page);
        assert!(text.contains("LINE"));
        assert!(text.contains("$INSUNITS"));
        assert_eq!(page.entities_per_layer["FRAME"], 1);
        assert_eq!(page.entities_per_layer["TITLE_BLOCK"], 1);
        assert_eq!(page.entities_per_layer["VIEW_1_Front"], 1);
        // The view is at (20, 30): its line (1, 2)-(8, 9) runs (21, 32)-(28, 39).
        assert!(text.contains("10\n21\n20\n32\n11\n28\n21\n39\n"));
    }

    #[test]
    fn view_curves_keep_placement_visibility_and_source_layers() {
        let mut model = model();
        if let DrawingDefinition::View(view) = &mut model.ir.model.drawings[1].definition {
            view.curves = vec![
                line(Some(CurveSource::Cosmetic), CurveVisibility::Hidden, true),
                line(
                    Some(CurveSource::CenterLine),
                    CurveVisibility::Visible,
                    true,
                ),
                line(None, CurveVisibility::Visible, false),
            ];
        }
        let pages = pages_of(&model);
        let page = &pages[0];
        assert_eq!(page.entities_per_layer["VIEW_1_Front_COSMETIC_HIDDEN"], 1);
        assert_eq!(page.entities_per_layer["VIEW_1_Front_CENTER"], 1);
        assert_eq!(page.entities_per_layer["VIEW_1_Front"], 0);
        let text = text_of(page);
        assert!(
            text.contains("2\nVIEW_1_Front_COSMETIC_HIDDEN\n70\n0\n62\n3\n6\nHIDDEN\n370\n25\n")
        );
        assert!(text.contains("2\nVIEW_1_Front_CENTER\n70\n0\n62\n1\n6\nCENTER\n370\n25\n"));
    }

    #[test]
    fn a_view_listed_through_a_group_is_placed_and_scaled_with_it() {
        let mut model = model();
        let group = record(
            "Group",
            DrawingDefinition::ProjectionGroup(cadmpeg_ir::drawings::ProjectionGroup {
                items: vec![placed("Front", [20.0, 30.0])],
                scale: cadmpeg_ir::scalar::PositiveReal::new(2.0),
                ..Default::default()
            }),
        );
        if let DrawingDefinition::Sheet(sheet) = &mut model.ir.model.drawings[0].definition {
            sheet.items = vec![placed("Group", [100.0, 0.0])];
        }
        model.ir.model.drawings.push(group);
        let pages = pages_of(&model);
        // The view sits at (120, 30) at twice the size: (1, 2)-(8, 9) runs (122, 34)-(136, 48).
        assert!(text_of(&pages[0]).contains("10\n122\n20\n34\n11\n136\n21\n48\n"));
    }

    #[test]
    fn a_view_with_no_place_is_reported_not_written_at_the_origin() {
        let mut model = model();
        if let DrawingDefinition::Sheet(sheet) = &mut model.ir.model.drawings[0].definition {
            sheet.items[0].position = None;
        }
        let pages = pages_of(&model);
        assert_eq!(pages[0].entities_per_layer["VIEW_1_Front"], 0);
        assert!(pages[0]
            .report
            .losses()
            .iter()
            .any(|loss| loss.detail.contains("no resolved page origin")));
    }

    #[test]
    fn notes_are_written_line_by_line_and_hidden_ones_are_left_out() {
        let mut model = model();
        model.ir.model.pmi = vec![presentation(
            "Note",
            PresentationForm::Note,
            Some("first\n\nthird"),
            Some([60.0, 100.0]),
            Vec::new(),
        )];
        let pages = pages_of(&model);
        assert_eq!(pages[0].entities_per_layer["ANNOTATIONS"], 2);
        let text = text_of(&pages[0]);
        assert!(text.contains("20\n100\n40\n5\n"));
        assert!(text.contains("20\n86\n"));
        assert!(!text.contains("20\n93\n"));
        model.ir.model.pmi[0].visible = Some(false);
        let pages = pages_of(&model);
        assert_eq!(pages[0].entities_per_layer["ANNOTATIONS"], 0);
        assert!(pages[0]
            .report
            .losses()
            .iter()
            .any(|loss| loss.subject == "Note" && loss.detail.contains("hidden")));
    }

    #[test]
    fn dimensions_without_a_measurement_or_place_keep_named_omissions() {
        let mut model = model();
        dimension(
            &mut model,
            PmiDimensionKind::Radius,
            None,
            12.0,
            PmiQuantity::Length,
        );
        let reasons = |model: &Model| {
            let pages = pages_of(model);
            assert_eq!(pages[0].dimension_representation, "omitted_missing_ir");
            pages[0]
                .report
                .losses()
                .iter()
                .filter(|loss| loss.subject == "Dimension")
                .map(|loss| loss.detail.clone())
                .collect::<Vec<_>>()
        };
        if let PmiDefinition::Dimension(semantic) = &mut model.ir.model.pmi[0].definition {
            semantic.nominal = None;
        }
        assert!(reasons(&model)[0].contains("no neutral measurement"));
        if let PmiDefinition::Presentation(shown) = &mut model.ir.model.pmi[1].definition {
            shown.text = Some("TYP".into());
        }
        let pages = pages_of(&model);
        assert!(text_of(&pages[0]).contains("TYP"));
        if let PmiDefinition::Presentation(shown) = &mut model.ir.model.pmi[1].definition {
            shown.placement = Some(Placement::Drawing {
                on: id("Page"),
                at: None,
                rotation: None,
            });
        }
        assert!(reasons(&model)[0].contains("resolved text position"));
        model.ir.model.pmi.remove(0);
        assert!(reasons(&model)[0].contains("no neutral semantic annotation"));
    }

    #[test]
    fn pages_are_selected_by_object_name_and_unreached_objects_are_reported() {
        let mut model = model();
        let mut report = Report::default();
        assert!(matches!(
            pages(&model, Some("Missing"), Dimensions::Real, &mut report),
            Err(Error::Encode(message)) if message.contains("no TechDraw page named Missing")
        ));
        model
            .ir
            .model
            .drawings
            .push(record("Orphan", DrawingDefinition::View(Box::default())));
        let mut report = Report::default();
        let pages = pages(&model, None, Dimensions::Real, &mut report).unwrap();
        assert_eq!(pages.len(), 1);
        assert!(
            report
                .losses()
                .iter()
                .any(|loss| loss.subject == "Orphan"
                    && loss.detail.contains("no resolved membership"))
        );
        model
            .ir
            .model
            .drawings
            .retain(|d| matches!(d.definition, DrawingDefinition::View(_)));
        assert!(matches!(
            super::pages(&model, None, Dimensions::Real, &mut Report::default()),
            Err(Error::Encode(message)) if message.contains("no TechDraw page")
        ));
    }

    #[test]
    fn a_dimension_of_a_scaled_view_reaches_its_points_and_keeps_the_model_value() {
        let mut model = model();
        dimension(
            &mut model,
            PmiDimensionKind::Linear,
            Some(MeasuredAlong::SheetX),
            12.0,
            PmiQuantity::Length,
        );
        if let DrawingDefinition::View(view) = &mut model.ir.model.drawings[1].definition {
            view.scale = cadmpeg_ir::scalar::PositiveReal::new(2.0);
        }
        if let PmiDefinition::Presentation(shown) = &mut model.ir.model.pmi[1].definition {
            shown.placement = Some(Placement::Drawing {
                on: id("Front"),
                at: FiniteVector::new([12.0, -10.0]),
                rotation: None,
            });
        }
        let pages = pages_of(&model);
        let (entities, _) = check::check(&pages[0].bytes);
        let dimension = entities.iter().find(|e| e.kind == "DIMENSION").unwrap();
        // The view is at (20, 30) at twice the size: (0, 0) and (12, 8) of it are at (20, 30)
        // and (44, 46). The text is measured on the sheet.
        assert_eq!(dimension.point(13), [20.0, 30.0]);
        assert_eq!(dimension.point(14), [44.0, 46.0]);
        assert_eq!(dimension.point(11), [32.0, 20.0]);
        assert_eq!(dimension.point(10), [44.0, 20.0]);
        assert_eq!(
            (dimension.number(42), dimension.text(1)),
            (12.0, Some("12"))
        );
        assert_eq!(dimension.text(8), Some("DIMENSIONS"));

        // As plain lines it reaches the same points and shows the same number.
        let pages = plain_pages_of(&model);
        let (plain, blocks) = check::check(&pages[0].bytes);
        assert!(plain
            .iter()
            .all(|e| !matches!(e.kind.as_str(), "DIMENSION" | "SOLID")));
        assert!(blocks.keys().all(|name| !name.starts_with("*D")));
        let drawn: Vec<_> = plain
            .iter()
            .filter(|e| e.text(8) == Some("DIMENSIONS"))
            .collect();
        let from = |x: f64, y: f64| {
            drawn.iter().any(|e| {
                // An extension line starts a small gap away from its point.
                e.kind == "LINE"
                    && e.point(10)[0] == x
                    && (e.point(10)[1] - y).abs() <= dimensions::GAP + 1e-9
                    && e.point(11)[0] == x
            })
        };
        assert!(from(20.0, 30.0) && from(44.0, 46.0), "{drawn:?}");
        let texts: Vec<_> = drawn
            .iter()
            .filter(|e| e.kind == "TEXT")
            .filter_map(|e| e.text(1))
            .collect();
        assert_eq!(texts, ["12"]);
        assert!(says(
            &pages[0],
            "Dimension",
            "plain lines and text, as asked"
        ));
    }

    /// The front view turned a quarter, at twice its size.
    fn turned_model() -> Model {
        let mut model = model();
        if let DrawingDefinition::Sheet(sheet) = &mut model.ir.model.drawings[0].definition {
            sheet.items[0].rotation = Angle::new(std::f64::consts::FRAC_PI_2);
        }
        if let DrawingDefinition::View(view) = &mut model.ir.model.drawings[1].definition {
            view.scale = PositiveReal::new(2.0);
        }
        model
    }

    fn on_front(annotation: &mut PmiAnnotation, at: Option<[f64; 2]>) {
        if let PmiDefinition::Presentation(shown) = &mut annotation.definition {
            shown.placement = Some(Placement::Drawing {
                on: id("Front"),
                at: at.and_then(FiniteVector::new),
                rotation: None,
            });
        }
    }

    fn near(found: [f64; 2], expected: [f64; 2]) -> bool {
        (found[0] - expected[0]).abs() < 1e-9 && (found[1] - expected[1]).abs() < 1e-9
    }

    fn says(page: &Page, subject: &str, detail: &str) -> bool {
        page.report
            .losses()
            .iter()
            .any(|loss| loss.subject == subject && loss.detail.contains(detail))
    }

    #[test]
    fn a_turned_view_turns_its_reference_points_and_not_its_texts_or_lines() {
        let mut model = turned_model();
        dimension(
            &mut model,
            PmiDimensionKind::Linear,
            None,
            12.0,
            PmiQuantity::Length,
        );
        on_front(&mut model.ir.model.pmi[1], Some([30.0, 5.0]));
        if let PmiDefinition::Presentation(shown) = &mut model.ir.model.pmi[1].definition {
            if let Some(PresentationForm::Dimension(display)) = &mut shown.form {
                display.line_at = FiniteVector::new([10.0, 0.0]);
                display.line_directions = Angle::new(std::f64::consts::FRAC_PI_2)
                    .zip(Angle::new(0.0))
                    .map(|(dimension_line, extension_lines)| LineDirections {
                        dimension_line,
                        extension_lines,
                    });
            }
        }
        let pages = pages_of(&model);
        let (entities, _) = check::check(&pages[0].bytes);
        let dimension = entities.iter().find(|e| e.kind == "DIMENSION").unwrap();
        // The view is at (20, 30): its point (12, 8) is at (24, 16) in sheet millimeters, and
        // at (-16, 24) once turned.
        assert!(near(dimension.point(13), [20.0, 30.0]));
        assert!(near(dimension.point(14), [4.0, 54.0]));
        // The text and the upright line are placed along the sheet's axes.
        assert!(near(dimension.point(11), [50.0, 35.0]));
        assert!(near(dimension.point(10), [30.0, 54.0]));
        assert!((dimension.number(50) - 90.0).abs() < 1e-9);
        assert_eq!(dimension.text(52), None);
    }

    #[test]
    fn a_leader_and_a_balloon_are_drawn_from_their_points() {
        let mut model = turned_model();
        let path = [[0.0, 0.0], [10.0, 0.0], [15.0, 5.0]];
        model.ir.model.pmi = vec![
            presentation(
                "Leader",
                PresentationForm::Leader {
                    path: path.into_iter().filter_map(FiniteVector::new).collect(),
                },
                None,
                None,
                Vec::new(),
            ),
            presentation(
                "Balloon",
                PresentationForm::Balloon {
                    tip: FiniteVector::new([1.0, 0.0]),
                },
                Some("7"),
                None,
                Vec::new(),
            ),
        ];
        on_front(&mut model.ir.model.pmi[0], Some([0.0, 0.0]));
        on_front(&mut model.ir.model.pmi[1], Some([40.0, 0.0]));
        let pages = pages_of(&model);
        let (entities, _) = check::check(&pages[0].bytes);
        let of = |kind: &str| -> Vec<&check::Record> {
            entities
                .iter()
                .filter(|e| e.kind == kind && e.text(8) == Some("ANNOTATIONS"))
                .collect()
        };
        // The leader's path is along the sheet's axes, from the view at (20, 30).
        let [line] = of("LWPOLYLINE")[..] else {
            panic!("one leader was expected")
        };
        assert_eq!(line.all(10).collect::<Vec<_>>(), ["20", "30", "35"]);
        assert_eq!(line.all(20).collect::<Vec<_>>(), ["30", "30", "35"]);
        // The balloon's tip is a point of the view: scaled and turned, it is at (20, 32).
        let [line] = of("LINE")[..] else {
            panic!("one balloon line was expected")
        };
        assert!(near(line.point(10), [20.0, 32.0]));
        assert!(near(of("CIRCLE")[0].point(10), [60.0, 30.0]));
        assert_eq!(of("SOLID").len(), 2);
        let text = of("MTEXT")[0];
        assert_eq!((text.text(1), text.text(71)), (Some("7"), Some("5")));
        assert!(near(text.point(10), [60.0, 30.0]));
        assert!(says(&pages[0], "Leader", "arrow at its first point"));
        assert!(says(&pages[0], "Balloon", "circle with a straight line"));
        // Without a path there is nothing to write, and the report says so.
        if let PmiDefinition::Presentation(shown) = &mut model.ir.model.pmi[0].definition {
            shown.form = Some(PresentationForm::Leader { path: Vec::new() });
        }
        assert!(says(
            &pages_of(&model)[0],
            "Leader",
            "points are not available"
        ));
    }

    #[test]
    fn a_detail_view_has_its_circle_on_the_view_it_enlarges() {
        let mut model = model();
        if let DrawingDefinition::View(view) = &mut model.ir.model.drawings[1].definition {
            view.scale = PositiveReal::new(2.0);
        }
        let detail = |of: &str| {
            DrawingDefinition::View(Box::new(View {
                derivation: Some(ViewDerivation::Detail {
                    of: Some(id(of)),
                    mark: serde_json::from_value("B".into()).unwrap(),
                    center: FiniteVector::new([3.0, 4.0]),
                    radius: PositiveLength::new(5.0),
                }),
                scale: PositiveReal::new(1.0),
                ..View::default()
            }))
        };
        model
            .ir
            .model
            .drawings
            .push(record("Detail", detail("Front")));
        if let DrawingDefinition::Sheet(sheet) = &mut model.ir.model.drawings[0].definition {
            sheet.items.push(placed("Detail", [150.0, 30.0]));
        }
        let pages = pages_of(&model);
        let (entities, _) = check::check(&pages[0].bytes);
        let marks: Vec<_> = entities
            .iter()
            .filter(|e| e.text(8) == Some("VIEW_1_Front_DETAIL"))
            .collect();
        let [circle, mark] = marks[..] else {
            panic!("a circle and its mark were expected: {marks:?}")
        };
        assert_eq!((circle.point(10), circle.number(40)), ([26.0, 38.0], 10.0));
        assert_eq!(mark.text(1), Some("B"));
        assert!(says(&pages[0], "Detail", "on the view it enlarges"));
        model.ir.model.drawings[3].definition = detail("Missing");
        let pages = pages_of(&model);
        assert!(!pages[0]
            .entities_per_layer
            .contains_key("VIEW_1_Front_DETAIL"));
        assert!(says(
            &pages[0],
            "Detail",
            "circle around this detail is not"
        ));
    }

    #[test]
    fn a_section_a_caption_and_a_missing_scale_are_reported() {
        let mut model = model();
        if let DrawingDefinition::View(view) = &mut model.ir.model.drawings[1].definition {
            view.derivation = Some(ViewDerivation::Section {
                of: None,
                mark: None,
                origin: None,
                normal: None,
            });
            view.caption = serde_json::from_value("Cut".into()).unwrap();
        }
        let pages = pages_of(&model);
        for detail in ["hatch of the cut area", "caption", "scale is not stated"] {
            assert!(says(&pages[0], "Front", detail), "{detail}");
        }
    }

    #[test]
    fn a_clip_shows_what_lies_in_its_window() {
        let mut model = model();
        let clip = |size: Option<[f64; 2]>| {
            DrawingDefinition::Clip(Clip {
                items: vec![placed("Front", [0.0, 0.0])],
                size: size.and_then(|[width, height]| {
                    PositiveLength::new(width)
                        .zip(PositiveLength::new(height))
                        .map(|(width, height)| SheetSize { width, height })
                }),
            })
        };
        model
            .ir
            .model
            .drawings
            .push(record("Clip", clip(Some([10.0, 40.0]))));
        if let DrawingDefinition::Sheet(sheet) = &mut model.ir.model.drawings[0].definition {
            sheet.items = vec![placed("Clip", [100.0, 50.0])];
        }
        let far = DrawingCurve {
            geometry: DrawingCurveGeometry::Circle {
                center: FiniteVector::new([30.0, 0.0]).unwrap(),
                radius: PositiveLength::new(2.0).unwrap(),
            },
            visibility: None,
            displayed: None,
            source: None,
        };
        if let DrawingDefinition::View(view) = &mut model.ir.model.drawings[1].definition {
            view.curves.push(far);
        }
        let note = |name: &str, x: f64| {
            let mut note = presentation(name, PresentationForm::Note, Some(name), None, Vec::new());
            if let PmiDefinition::Presentation(shown) = &mut note.definition {
                shown.placement = Some(Placement::Drawing {
                    on: id("Clip"),
                    at: FiniteVector::new([x, 0.0]),
                    rotation: None,
                });
            }
            note
        };
        model.ir.model.pmi = vec![note("Inside", 2.0), note("Beyond", 9.0)];
        let pages = pages_of(&model);
        assert_eq!(pages[0].entities_per_layer["VIEW_1_Front"], 1);
        assert_eq!(pages[0].entities_per_layer["ANNOTATIONS"], 1);
        let (entities, _) = check::check(&pages[0].bytes);
        let line = entities
            .iter()
            .find(|e| e.text(8) == Some("VIEW_1_Front"))
            .unwrap();
        // The line (1, 2)-(8, 9) of the view leaves the window 5 mm right of its center.
        assert!(near(line.point(10), [101.0, 52.0]));
        assert!(near(line.point(11), [105.0, 56.0]));
        assert!(says(&pages[0], "Front", "window were left out: 1"));
        assert!(says(&pages[0], "Beyond", "outside its clip's window"));
        assert!(says(&pages[0], "Clip", "cut at the clip's window"));
        // Without a size the window cuts nothing.
        model.ir.model.drawings[3].definition = clip(None);
        let pages = pages_of(&model);
        assert_eq!(pages[0].entities_per_layer["VIEW_1_Front"], 2);
        assert!(says(&pages[0], "Clip", "written whole"));
    }

    #[test]
    fn an_annotation_of_a_view_without_a_place_is_reported() {
        let mut model = model();
        if let DrawingDefinition::Sheet(sheet) = &mut model.ir.model.drawings[0].definition {
            sheet.items[0].position = None;
        }
        dimension(
            &mut model,
            PmiDimensionKind::Linear,
            None,
            12.0,
            PmiQuantity::Length,
        );
        on_front(&mut model.ir.model.pmi[1], Some([12.0, -10.0]));
        let pages = pages_of(&model);
        assert_eq!(pages[0].entities_per_layer["DIMENSIONS"], 0);
        assert_eq!(pages[0].dimension_representation, "omitted_missing_ir");
        assert!(says(&pages[0], "Dimension", "no resolved place"));
    }

    #[test]
    fn a_replacement_text_names_the_tolerance_it_hides() {
        let mut model = model();
        dimension(
            &mut model,
            PmiDimensionKind::Linear,
            None,
            12.0,
            PmiQuantity::Length,
        );
        if let PmiDefinition::Dimension(semantic) = &mut model.ir.model.pmi[0].definition {
            semantic.tolerance = Some(Tolerance::Deviations(
                cadmpeg_ir::design::parameter::Deviations::from_limits(0.0, -0.1, 0.1).unwrap(),
            ));
        }
        assert!(!says(
            &pages_of(&model)[0],
            "Dimension",
            "without its tolerance"
        ));
        if let PmiDefinition::Presentation(shown) = &mut model.ir.model.pmi[1].definition {
            shown.text = Some("TYP".into());
            shown.text_style = None;
        }
        let pages = pages_of(&model);
        assert!(says(&pages[0], "Dimension", "without its tolerance"));
        assert!(says(&pages[0], "Dimension", "written 2.5 mm high"));
    }

    #[test]
    fn a_note_with_a_stated_anchor_is_one_text_of_all_its_lines() {
        let mut model = model();
        model.ir.model.pmi = vec![presentation(
            "Note",
            PresentationForm::Note,
            Some("first\n\nthird"),
            Some([60.0, 100.0]),
            Vec::new(),
        )];
        for (horizontal, vertical, attachment) in [
            (HorizontalAnchor::Left, VerticalAnchor::Top, "1"),
            (HorizontalAnchor::Center, VerticalAnchor::Middle, "5"),
            (HorizontalAnchor::Right, VerticalAnchor::Bottom, "9"),
        ] {
            if let PmiDefinition::Presentation(shown) = &mut model.ir.model.pmi[0].definition {
                shown.anchor = Some(TextAnchor {
                    horizontal,
                    vertical,
                });
            }
            let pages = pages_of(&model);
            assert_eq!(pages[0].entities_per_layer["ANNOTATIONS"], 1);
            let (entities, _) = check::check(&pages[0].bytes);
            let note = entities.iter().find(|e| e.kind == "MTEXT").unwrap();
            assert_eq!(note.text(1), Some("first\\P\\Pthird"));
            assert_eq!(note.text(71), Some(attachment));
            assert_eq!(note.point(10), [60.0, 100.0]);
        }
        if let PmiDefinition::Presentation(shown) = &mut model.ir.model.pmi[0].definition {
            shown.anchor = Some(TextAnchor {
                horizontal: HorizontalAnchor::Right,
                vertical: VerticalAnchor::Baseline,
            });
        }
        let pages = pages_of(&model);
        let (entities, _) = check::check(&pages[0].bytes);
        let lines: Vec<_> = entities
            .iter()
            .filter(|e| e.text(8) == Some("ANNOTATIONS"))
            .map(|e| (e.text(72), e.point(11)))
            .collect();
        assert_eq!(
            lines,
            [(Some("2"), [60.0, 100.0]), (Some("2"), [60.0, 86.0])]
        );
    }

    #[test]
    fn a_dimension_whose_text_is_too_long_keeps_its_lines_and_text() {
        let mut model = model();
        dimension(
            &mut model,
            PmiDimensionKind::Linear,
            None,
            12.0,
            PmiQuantity::Length,
        );
        if let PmiDefinition::Presentation(shown) = &mut model.ir.model.pmi[1].definition {
            shown.text = Some("Two lines\n".repeat(40));
        }
        let pages = pages_of(&model);
        assert_eq!(pages[0].dimension_representation, "lines_and_text");
        let (entities, _) = check::check(&pages[0].bytes);
        let count = |kind: &str| {
            entities
                .iter()
                .filter(|e| e.kind == kind && e.text(8) == Some("DIMENSIONS"))
                .count()
        };
        assert_eq!(count("DIMENSION"), 0);
        // The text covers the dimension line, so only the extension lines are sure to show.
        assert!(count("LINE") >= 2);
        assert_eq!((count("SOLID"), count("TEXT")), (2, 40));
    }

    #[test]
    fn what_a_page_does_not_show_and_texts_without_a_size_are_counted() {
        let mut model = model();
        if let DrawingDefinition::View(view) = &mut model.ir.model.drawings[1].definition {
            view.curves = vec![
                line(None, CurveVisibility::Visible, false),
                line(None, CurveVisibility::Visible, false),
                line(None, CurveVisibility::Visible, true),
            ];
        }
        if let DrawingDefinition::Template(template) = &mut model.ir.model.drawings[2].definition {
            template.geometry.as_mut().unwrap().texts[0].height = None;
        }
        let pages = pages_of(&model);
        assert_eq!(pages[0].entities_per_layer["VIEW_1_Front"], 1);
        assert_eq!(pages[0].entities_per_layer["TITLE_BLOCK"], 0);
        for detail in [
            "does not show were left out: 2",
            "no stated height were left out: 1",
        ] {
            assert!(
                pages[0]
                    .report
                    .losses()
                    .iter()
                    .any(|loss| loss.detail.contains(detail)),
                "{detail}"
            );
        }
    }

    #[test]
    fn a_missing_listed_view_is_reported() {
        let mut model = model();
        if let DrawingDefinition::Sheet(sheet) = &mut model.ir.model.drawings[0].definition {
            sheet.items.push(placed("Missing", [0.0, 0.0]));
        }
        let pages = pages_of(&model);
        assert!(pages[0]
            .report
            .losses()
            .iter()
            .any(|loss| loss.detail.contains("not a drawing of the document")));
    }
}
