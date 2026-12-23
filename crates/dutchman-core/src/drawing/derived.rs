//! FreeCAD TechDraw section and detail views, planned only when SolidCraft can draw the same
//! thing from the converted model.
//!
//! SolidCraft cuts and enlarges a view that is already on the sheet, so both are written from
//! their parent view. A view that cannot be shown as the source shows it is left out with
//! the reason.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::drawings::{Drawing, DrawingDefinition, ViewDerivation};
use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_ir::CadIr;

use super::{code, cross, dot, name, scale_text, unit, Arena, ViewPlan};
use crate::{Report, Severity};

/// The most section and detail views written into one drawing.
pub(super) const MAX_DERIVED: usize = 100;

/// Where a section's cutting line runs on its parent view. Coordinates are millimeters on the
/// parent's plane, measured from the model's origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CutLine {
    /// Up the parent view, at this distance to the right.
    Up(f64),
    /// Across the parent view, at this height.
    Across(f64),
}

/// What a derived view shows of its parent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DerivedKind {
    /// The model cut by a plane square to the parent view.
    Section {
        /// The cutting line.
        line: CutLine,
        /// Whether the side kept is to the right of the line walked up, or across to the
        /// right. SolidCraft's `arrows`.
        arrows_right: bool,
        /// Where the source's section origin falls on the section view's own plane, in
        /// model millimeters. The view's place on the sheet is this point's.
        anchor: [f64; 2],
    },
    /// A circle of the parent view, enlarged.
    Detail {
        /// The circle's center, from the center of the parent view, in model millimeters.
        center: [f64; 2],
        /// The circle's radius in model millimeters.
        radius: f64,
    },
}

/// One section or detail view to write after the views of its sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct DerivedPlan {
    /// The view's name in the source.
    pub name: String,
    /// The view it is made from: its index in its sheet's views.
    pub parent: usize,
    /// Where the source places it, in paper millimeters from the sheet's lower-left corner.
    pub position_mm: [f64; 2],
    /// Its scale as paper:model text, when the source has one SolidCraft takes.
    pub scale: Option<String>,
    /// The letter the source gives it.
    pub mark: Option<String>,
    /// What it shows.
    pub kind: DerivedKind,
}

/// The source objects of a model as it is converted, to tell whether a view shows all of it.
/// SolidCraft cuts and enlarges everything its parent view draws, which is the whole
/// converted model.
pub(super) struct Whole {
    /// The objects the converted model's geometry comes from.
    objects: BTreeSet<String>,
    /// The objects the file has geometry for that are not converted, as hidden ones are.
    left_out: BTreeSet<String>,
    features: BTreeMap<String, String>,
    /// Whether an object is placed a second time, or placed by a link to it.
    copied: bool,
}

fn tail(identity: &str) -> &str {
    identity.rsplit('#').next().unwrap_or(identity)
}

/// The objects the meshes of a model come from.
fn meshed(ir: &CadIr) -> impl Iterator<Item = String> + '_ {
    ir.model
        .tessellations
        .iter()
        .filter_map(|mesh| mesh.source_object.as_ref())
        .map(|source| tail(source.object_id.as_str()).to_owned())
}

/// The objects a model's curves, surfaces and meshes come from.
fn sources(ir: &CadIr) -> BTreeSet<String> {
    let geometry = &ir.geometry;
    geometry
        .curves
        .iter()
        .map(|curve| &curve.source_object)
        .chain(geometry.surfaces.iter().map(|s| &s.source_object))
        .flatten()
        .map(|source| tail(source.object_id.as_str()).to_owned())
        .chain(meshed(ir))
        .collect()
}

/// Whether the model holds a copy: something with geometry placed twice, or placed by
/// another object than itself, as a link does. A copy carries its original's names, so the
/// objects a view lists do not tell whether it shows the copy.
fn has_copy(ir: &CadIr) -> bool {
    let bodies: BTreeSet<&str> = ir.geometry.bodies.iter().map(|b| b.id.as_str()).collect();
    let meshes: BTreeSet<String> = meshed(ir).collect();
    let definitions: BTreeMap<&str, _> = ir
        .model
        .product_definitions
        .iter()
        .map(|d| (d.id.as_str(), d))
        .collect();
    let mut placed = BTreeSet::new();
    ir.model.occurrences.iter().any(|occurrence| {
        let Some(definition) = definitions.get(occurrence.prototype.as_str()) else {
            return false;
        };
        let object = definition.native_ref.as_ref().map(|n| tail(n.as_str()));
        let holds = !definition.occurrences.is_empty()
            || definition
                .bodies
                .iter()
                .any(|b| bodies.contains(b.as_str()))
            || object.is_some_and(|o| meshes.contains(o));
        holds
            && (!placed.insert(definition.id.as_str())
                || occurrence
                    .native_ref
                    .as_ref()
                    .is_some_and(|source| object != Some(tail(source.as_str()))))
    })
}

impl Whole {
    /// Reads what of `stored`, the model as the file has it, `converted` keeps.
    pub(super) fn of(stored: &CadIr, converted: &CadIr) -> Self {
        let objects = sources(converted);
        let left_out = sources(stored).difference(&objects).cloned().collect();
        let features = converted
            .design
            .features
            .iter()
            .filter_map(|feature| {
                let object = feature.native_ref.as_ref()?;
                Some((
                    feature.id.as_str().to_owned(),
                    tail(object.as_str()).to_owned(),
                ))
            })
            .collect();
        Whole {
            objects,
            left_out,
            features,
            copied: has_copy(converted),
        }
    }

    /// Whether a view listing `shows` shows what the converted model holds, no less and no
    /// more. An object a part or an assembly holds is named by its place there, which is
    /// not matched.
    fn check(
        &self,
        shows: &[cadmpeg_ir::references::InstanceTarget<PmiTarget>],
    ) -> Result<(), &'static str> {
        const NOT_ALL: &str = "it or its parent view does not show the whole converted model, and a written section or detail would show more than the source does";
        if self.copied {
            return Err("the converted model holds a linked or repeated copy, and section and detail views of such a model are not supported yet");
        }
        let mut shown = BTreeSet::new();
        for target in shows {
            let name = match &target.entity {
                PmiTarget::Feature { feature } => {
                    self.features.get(feature.as_str()).map(String::as_str)
                }
                PmiTarget::Occurrence { .. } | PmiTarget::Product { .. } => None,
                other => other.unresolved_text().map(tail),
            };
            match name {
                Some(name) => shown.insert(name),
                None => return Err(NOT_ALL),
            };
        }
        if shown.iter().any(|name| self.left_out.contains(*name)) {
            return Err("it or its parent view shows an object that is not converted, as a hidden one is not");
        }
        if self.objects.is_empty() || !self.objects.iter().all(|o| shown.contains(o.as_str())) {
            return Err(NOT_ALL);
        }
        Ok(())
    }
}

/// A view read from the sheet, with how the listings from the sheet down place it.
#[derive(Clone, Copy)]
pub(super) struct Listed<'a> {
    pub(super) drawing: &'a Drawing,
    pub(super) group: Option<&'a Drawing>,
    pub(super) position_mm: [f64; 2],
    pub(super) turn: f64,
}

/// What a view looks along and which way is up, or `None` when the file states neither.
fn sight(listed: &Listed) -> Option<([f64; 3], [f64; 3])> {
    let DrawingDefinition::View(view) = &listed.drawing.definition else {
        return None;
    };
    let toward = view.direction.map(|d| *d.as_raw()).and_then(unit)?;
    let x = view.x_direction.map(|x| *x.as_raw()).and_then(unit)?;
    let up = unit(cross(toward, x))?;
    Some(([-toward[0], -toward[1], -toward[2]], up))
}

/// Whether a unit vector lies along a model axis.
fn along_axis(v: [f64; 3]) -> bool {
    v.iter().any(|c| c.abs() > 1.0 - 1e-9)
}

fn same(a: [f64; 3], b: [f64; 3]) -> bool {
    dot(a, b) > 1.0 - 1e-9
}

fn negated(a: [f64; 3]) -> [f64; 3] {
    [-a[0], -a[1], -a[2]]
}

fn turned(turn: f64) -> bool {
    !turn.is_finite() || turn.abs() > 1e-9
}

/// Whether a listed view shows the converted model, by its own list or its group's.
fn check_shows(whole: &Whole, listed: &Listed) -> Result<(), &'static str> {
    let DrawingDefinition::View(view) = &listed.drawing.definition else {
        return Err("it is not a view");
    };
    let shows = match listed.group.map(|g| &g.definition) {
        Some(DrawingDefinition::ProjectionGroup(group)) if view.shows.is_empty() => &group.shows,
        _ => &view.shows,
    };
    whole.check(shows)
}

/// The section or detail view `listed` is written as, or why it is not.
fn derive(
    listed: &Listed,
    parent: &Listed,
    index: usize,
    whole: &Whole,
) -> Result<(DerivedKind, usize), &'static str> {
    let DrawingDefinition::View(view) = &listed.drawing.definition else {
        return Err("it is not a view");
    };
    let DrawingDefinition::View(from) = &parent.drawing.definition else {
        return Err("its parent is not a view");
    };
    if view.perspective.is_some() || from.perspective.is_some() {
        return Err("perspective section and detail views are not supported yet");
    }
    if turned(listed.turn) || turned(parent.turn) {
        return Err(
            "it or its parent view is rotated on the page, which is not supported yet for section and detail views",
        );
    }
    let (Some((direction, up)), Some((parent_direction, parent_up))) =
        (sight(listed), sight(parent))
    else {
        return Err("the file does not say which way it or its parent view looks");
    };
    if !along_axis(parent_direction) || !along_axis(parent_up) {
        return Err(
            "its parent view does not look along a model axis with another axis up, which is not supported yet for section and detail views",
        );
    }
    // A detail may state no objects of its own and show its parent's.
    let inherits =
        matches!(view.derivation, Some(ViewDerivation::Detail { .. })) && view.shows.is_empty();
    check_shows(whole, parent)?;
    if !inherits {
        check_shows(whole, listed)?;
    }
    let right = cross(parent_direction, parent_up);
    match &view.derivation {
        Some(ViewDerivation::Section { origin, normal, .. }) => {
            let (Some(origin), Some(normal)) = (origin, normal) else {
                return Err(
                    "its cut follows a profile, or the file gives no cutting plane; only a single flat cut is supported yet",
                );
            };
            let origin = origin.get();
            let origin = [origin.x, origin.y, origin.z];
            let Some(normal) = unit(*normal.as_raw()) else {
                return Err("the file gives no cutting plane");
            };
            if !same(direction, negated(normal)) {
                return Err("it does not look straight at its cut");
            }
            // The cut must stand square to the parent view and run up or across it.
            let (line, arrows_right, upright) = if same(direction, right) {
                (CutLine::Up(dot(origin, right)), true, same(up, parent_up))
            } else if same(direction, negated(right)) {
                (CutLine::Up(dot(origin, right)), false, same(up, parent_up))
            } else if same(direction, parent_up) || same(direction, negated(parent_up)) {
                // Walked to the right, the line has its right side below.
                (
                    CutLine::Across(dot(origin, parent_up)),
                    same(direction, negated(parent_up)),
                    same(cross(direction, up), right),
                )
            } else {
                return Err(
                    "its cut does not run straight up or across its parent view, which is not supported yet",
                );
            };
            if !upright {
                return Err("it is turned on the paper from the way SolidCraft draws this section");
            }
            let anchor = [dot(origin, cross(direction, up)), dot(origin, up)];
            Ok((
                DerivedKind::Section {
                    line,
                    arrows_right,
                    anchor,
                },
                index,
            ))
        }
        Some(ViewDerivation::Detail { center, radius, .. }) => {
            if !same(direction, parent_direction) || !same(up, parent_up) {
                return Err("it does not look at the model the way its parent view does");
            }
            let (Some(center), Some(radius)) = (center, radius) else {
                return Err("the file does not say which circle of its parent view it enlarges");
            };
            Ok((
                DerivedKind::Detail {
                    center: center.get(),
                    radius: radius.get(),
                },
                index,
            ))
        }
        _ => Err("it is not a section or detail view"),
    }
}

/// Plans the section and detail views `derived` of a sheet, whose written views are `views`
/// with their ids in `index_of` and their listings in `listed`.
#[allow(clippy::too_many_arguments)]
pub(super) fn plan(
    arena: &Arena,
    sheet: &Drawing,
    derived: &[Listed],
    listed: &[Listed],
    index_of: &BTreeMap<&str, usize>,
    views: &[ViewPlan],
    whole: &Whole,
    room: usize,
    report: &mut Report,
) -> Vec<DerivedPlan> {
    let mut plans = Vec::new();
    for item in derived {
        let subject = name(item.drawing);
        let DrawingDefinition::View(view) = &item.drawing.definition else {
            continue;
        };
        let (of, mark) = match &view.derivation {
            Some(ViewDerivation::Section { of, mark, .. })
            | Some(ViewDerivation::Detail { of, mark, .. }) => (of.as_ref(), mark.as_ref()),
            _ => continue,
        };
        let parent = of.and_then(|of| {
            let index = *index_of.get(of.as_str())?;
            Some((listed.get(index)?, index))
        });
        let outcome = match parent {
            None => Err(
                "its parent view is not written on this page; a section or detail of another section or detail is not supported yet",
            ),
            Some(_) if plans.len() >= room => Err("a drawing takes at most 100 section and detail views"),
            Some((parent, index)) => derive(item, parent, index, whole),
        };
        match outcome {
            Ok((kind, parent)) => {
                let scale = arena.scale(item.drawing, sheet).and_then(scale_text);
                let detail = matches!(kind, DerivedKind::Detail { .. });
                if scale.is_none() {
                    let chosen = if detail {
                        "twice its parent view's scale"
                    } else {
                        "its parent view's scale"
                    };
                    report.push_coded(
                        Severity::Degraded,
                        subject,
                        code::VIEW_SCALE_MISSING,
                        format!("the view has no scale in the file that SolidCraft takes; it is written at {chosen}"),
                    );
                }
                // A section follows its parent's scale unless it has its own.
                let inherited = views.get(parent).and_then(|v| v.scale.as_ref());
                let scale = scale.filter(|s| detail || inherited != Some(s));
                plans.push(DerivedPlan {
                    name: subject.to_owned(),
                    parent,
                    position_mm: item.position_mm,
                    scale,
                    mark: mark.map(|m| m.as_str().to_owned()),
                    kind,
                });
            }
            Err(why) => report.push_coded(
                Severity::Dropped,
                subject,
                code::VIEW_UNSUPPORTED_KIND,
                format!("{why}; the view is left out"),
            ),
        }
    }
    plans
}
