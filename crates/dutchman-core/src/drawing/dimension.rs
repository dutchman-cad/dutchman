//! FreeCAD TechDraw dimensions, matched to the edges and corners of the model they measure.
//!
//! A dimension is planned only when its saved reference geometry confirms a value and two
//! anchors, and the anchors are found on exactly one straight edge or full circle of the
//! objects its view shows. The writer then checks that SolidCraft reads the same value there.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::parameter::Tolerance;
use cadmpeg_ir::drawings::{Drawing, DrawingDefinition, DrawingId, ViewDerivation};
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::pmi::{
    DimensionDisplay, MeasuredAlong, MeasuredIn, PmiAnnotation, PmiDefinition, PmiDimension,
    PmiDimensionKind, PmiTarget, Presentation,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use super::{code, cross, dot, unit, Arena, Located, CAP_PER_EM, MAX_OBJECTS};
use crate::{Report, Severity};

/// How far a model point may lie from the source's anchor, in millimeters.
const TOLERANCE_MM: f64 = 1e-6;
/// The angles, in degrees from the paper's right, at which a circle is picked. A pick on a
/// circle must lie on no other edge, so several are offered; none is a likely seam or corner.
const PICK_DEGREES: [f64; 5] = [37.0, 127.0, 217.0, 307.0, 73.0];
/// The most dimensions written into one drawing.
pub(super) const MAX_DIMENSIONS: usize = 100;

// Why the edges a view shows cannot be matched against.
const TOO_MANY_EDGES: &str =
    "the model has too many edges to match dimensions against; the dimension was left out";
const PLACED_BODY: &str = "the model has a body placed away from its own origin, and no dimension of such a model is written yet; it was left out";
const PLACED_OBJECT: &str = "an object this dimension's view shows is placed, or copied to another place, by a part or an assembly, which is not supported yet; it was left out";
const CURVED_EDGES: &str = "an object this dimension's view shows has an arc, a spline, or another edge that is neither straight nor a full circle, which is not supported yet; it was left out";
const EDGE_ON_CIRCLE: &str = "this dimension's view shows a circle edge-on or at a slant, which is not supported yet; it was left out";
const NOT_FOUND: &str = "the edges of the objects this dimension's view shows were not found in the model; it was left out";
const NO_DIRECTION: &str =
    "the file does not say which way this dimension's view looks; it was left out";

/// The direction a linear dimension measures along on the paper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Along {
    /// Along the line between its two corners.
    Aligned,
    /// Across the paper.
    Horizontal,
    /// Up the paper.
    Vertical,
}

impl Along {
    /// The name SolidCraft's drawing commands take.
    pub fn as_str(self) -> &'static str {
        match self {
            Along::Aligned => "aligned",
            Along::Horizontal => "horizontal",
            Along::Vertical => "vertical",
        }
    }
}

/// What a dimension measures, as points of the model in millimeters.
#[derive(Clone, Debug, PartialEq)]
pub enum Measure {
    /// The distance between two corners.
    Linear {
        /// The first corner.
        a: [f64; 3],
        /// The second corner.
        b: [f64; 3],
        /// The direction measured along.
        along: Along,
    },
    /// A circle's radius or diameter.
    Radial {
        /// Points on the circle, any one of which picks it.
        picks: Vec<[f64; 3]>,
        /// Whether the diameter is shown.
        diameter: bool,
    },
}

/// One dimension to write on a view.
#[derive(Clone, Debug, PartialEq)]
pub struct DimensionPlan {
    /// The dimension's name in the source.
    pub name: String,
    /// The view it measures: its index in its sheet's views.
    pub view: usize,
    /// What it measures.
    pub measure: Measure,
    /// The value the source states, in millimeters.
    pub value: f64,
    /// Where its text goes, in paper millimeters from the sheet's lower-left corner.
    pub text_mm: Option<[f64; 2]>,
    /// The height of its text in millimeters.
    pub text_height_mm: Option<f64>,
    /// The digits shown after the point.
    pub decimals: Option<u8>,
    /// Text shown instead of the plain number, `{value}` standing for the number.
    pub override_text: Option<String>,
    /// The upper and lower deviations, in millimeters.
    pub tolerance: Option<(f64, f64)>,
    /// Whether it is a theoretically exact (basic) dimension.
    pub exact: bool,
}

#[derive(Clone, Copy, Debug)]
struct Circle {
    center: [f64; 3],
    axis: [f64; 3],
    radius: f64,
}

#[derive(Clone, Debug, Default)]
struct Object {
    lines: Vec<[[f64; 3]; 2]>,
    circles: Vec<Circle>,
    /// Whether it has an edge that is neither a straight line nor a full circle.
    other: bool,
}

/// The straight and circular edges of each source object of a model.
#[derive(Clone, Debug, Default)]
pub(super) struct Shapes {
    objects: BTreeMap<String, Object>,
    /// The source object each design feature comes from.
    features: BTreeMap<String, String>,
    /// The objects a part or an assembly places away from where their edges are.
    moved: BTreeSet<String>,
    /// Why no edge of the model is read.
    unread: Option<&'static str>,
}

fn is_identity(transform: Transform) -> bool {
    let identity = Transform::identity().affine_rows();
    transform
        .affine_rows()
        .iter()
        .flatten()
        .zip(identity.iter().flatten())
        .all(|(a, b)| (a - b).abs() <= 1e-9)
}

/// The objects placed, or copied, somewhere other than where their edges are stored: those
/// an occurrence places by anything but the identity, and everything those hold.
fn moved(ir: &CadIr) -> BTreeSet<String> {
    let definitions: BTreeMap<_, _> = ir
        .model
        .product_definitions
        .iter()
        .map(|d| (d.id.as_str(), d))
        .collect();
    let occurrences: BTreeMap<_, _> = ir
        .model
        .occurrences
        .iter()
        .map(|o| (o.id.as_str(), o))
        .collect();
    let mut queue: Vec<_> = ir
        .model
        .occurrences
        .iter()
        .filter(|o| !o.transform.is_some_and(is_identity))
        .map(|o| o.prototype.as_str())
        .collect();
    let mut seen = BTreeSet::new();
    let mut objects = BTreeSet::new();
    while let Some(id) = queue.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(definition) = definitions.get(id) else {
            continue;
        };
        if let Some(object) = &definition.native_ref {
            objects.insert(tail(object.as_str()).to_owned());
        }
        queue.extend(
            definition
                .occurrences
                .iter()
                .filter_map(|o| occurrences.get(o.as_str()))
                .map(|o| o.prototype.as_str()),
        );
    }
    objects
}

/// The object a source identity names.
fn tail(identity: &str) -> &str {
    identity.rsplit('#').next().unwrap_or(identity)
}

impl Shapes {
    /// Reads the edges of `ir`. A model with placed bodies, or with more edges than one
    /// drawing reads, has none, so no dimension is matched against it.
    pub(super) fn of(ir: &CadIr) -> Self {
        let geometry = &ir.geometry;
        let mut shapes = Shapes {
            moved: moved(ir),
            ..Shapes::default()
        };
        if geometry.edges.len() > MAX_OBJECTS {
            shapes.unread = Some(TOO_MANY_EDGES);
        } else if geometry
            .bodies
            .iter()
            .any(|body| body.transform.is_some_and(|t| !is_identity(t)))
        {
            shapes.unread = Some(PLACED_BODY);
        }
        if shapes.unread.is_some() {
            return shapes;
        }
        for feature in &ir.design.features {
            if let Some(object) = &feature.native_ref {
                shapes.features.insert(
                    feature.id.as_str().to_owned(),
                    tail(object.as_str()).to_owned(),
                );
            }
        }
        let curves: BTreeMap<_, _> = geometry.curves.iter().map(|c| (&c.id, c)).collect();
        let points: BTreeMap<_, _> = geometry
            .points
            .iter()
            .map(|p| (&p.id, p.position().get()))
            .collect();
        let vertices: BTreeMap<_, _> = geometry
            .vertices
            .iter()
            .filter_map(|v| points.get(&v.point).map(|p| (&v.id, [p.x, p.y, p.z])))
            .collect();
        for edge in &geometry.edges {
            let Some(curve) = edge.curve().and_then(|id| curves.get(id)) else {
                continue;
            };
            let Some(source) = &curve.source_object else {
                continue;
            };
            let object = shapes
                .objects
                .entry(tail(source.object_id.as_str()).to_owned())
                .or_default();
            let mut solved = curve.geometry.solved();
            let mut offset = [0.0; 3];
            let mut moved_only = true;
            while let Some(SolvedCurveGeometry::Transformed(placed)) = solved {
                let [x, y, z] = placed.transform().affine_rows();
                moved_only &= [x, y, z].map(|row| [row[0], row[1], row[2]])
                    == [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
                offset = [offset[0] + x[3], offset[1] + y[3], offset[2] + z[3]];
                solved = Some(placed.basis());
            }
            match solved {
                Some(SolvedCurveGeometry::Line(_)) if moved_only => {
                    let ends = edge
                        .start()
                        .and_then(|id| vertices.get(id))
                        .zip(edge.end().and_then(|id| vertices.get(id)));
                    match ends {
                        Some((a, b)) => object.lines.push([*a, *b]),
                        None => object.other = true,
                    }
                }
                Some(SolvedCurveGeometry::Circle(circle))
                    if moved_only
                        && edge
                            .param_range()
                            .is_some_and(|r| r.get() == [0.0, std::f64::consts::TAU]) =>
                {
                    let center = circle.center().get();
                    let axis = circle.frame().axis().as_raw();
                    object.circles.push(Circle {
                        center: [
                            center.x + offset[0],
                            center.y + offset[1],
                            center.z + offset[2],
                        ],
                        axis: [axis.x, axis.y, axis.z],
                        radius: circle.radius().get(),
                    });
                }
                _ => object.other = true,
            }
        }
        shapes
    }

    /// The objects a view shows: its own list, or its projection group's when it has none.
    /// The error says why their edges cannot be matched against.
    fn shown(&self, view: &Drawing, group: Option<&Drawing>) -> Result<Vec<&Object>, &'static str> {
        if let Some(why) = self.unread {
            return Err(why);
        }
        let own = match &view.definition {
            DrawingDefinition::View(view) => view.shows.as_slice(),
            _ => return Err(NOT_FOUND),
        };
        let shows = match group.map(|g| &g.definition) {
            Some(DrawingDefinition::ProjectionGroup(group)) if own.is_empty() => {
                group.shows.as_slice()
            }
            _ => own,
        };
        let mut names = BTreeSet::new();
        for shown in shows {
            let name = match &shown.entity {
                PmiTarget::Feature { feature } => {
                    self.features.get(feature.as_str()).map(String::as_str)
                }
                // The decoder names an object that a part or an assembly holds by its place there.
                PmiTarget::Occurrence { .. } | PmiTarget::Product { .. } => {
                    return Err(PLACED_OBJECT)
                }
                other => other.unresolved_text().map(tail),
            };
            names.insert(name.ok_or(NOT_FOUND)?);
        }
        if names.iter().any(|name| self.moved.contains(*name)) {
            return Err(PLACED_OBJECT);
        }
        let objects = names
            .iter()
            .map(|name| self.objects.get(*name).ok_or(NOT_FOUND))
            .collect::<Result<Vec<_>, _>>()?;
        if objects.is_empty() {
            return Err(NOT_FOUND);
        }
        if objects.iter().any(|object| object.other) {
            return Err(CURVED_EDGES);
        }
        Ok(objects)
    }
}

/// A view's frame: the unit vectors toward the viewer, to the paper's right and up the paper,
/// and the point of the paper its anchors are measured from, the center of what it shows.
pub(super) struct Sight<'a> {
    toward: [f64; 3],
    right: [f64; 3],
    up: [f64; 3],
    center: [f64; 2],
    objects: Vec<&'a Object>,
}

impl<'a> Sight<'a> {
    fn new(toward: [f64; 3], x: [f64; 3], objects: Vec<&'a Object>) -> Result<Self, &'static str> {
        let toward = unit(toward).ok_or(NO_DIRECTION)?;
        let k = dot(toward, x);
        let right = unit([
            x[0] - k * toward[0],
            x[1] - k * toward[1],
            x[2] - k * toward[2],
        ])
        .ok_or(NO_DIRECTION)?;
        let up = cross(toward, right);
        // An edge-on circle draws as a line the source's projection does not confirm.
        let face_on = |c: &Circle| dot(toward, c.axis).abs() > 1.0 - 1e-9;
        if !objects.iter().flat_map(|o| o.circles.iter()).all(face_on) {
            return Err(EDGE_ON_CIRCLE);
        }
        let mut low = [f64::INFINITY; 2];
        let mut high = [f64::NEG_INFINITY; 2];
        for object in &objects {
            let ends = object.lines.iter().flatten().map(|p| (*p, 0.0));
            let centers = object.circles.iter().map(|c| (c.center, c.radius));
            for (point, radius) in ends.chain(centers) {
                let at = [dot(right, point), dot(up, point)];
                for ((low, high), at) in low.iter_mut().zip(high.iter_mut()).zip(at) {
                    *low = low.min(at - radius);
                    *high = high.max(at + radius);
                }
            }
        }
        let center = [(low[0] + high[0]) / 2.0, (low[1] + high[1]) / 2.0];
        if !center.iter().all(|c| c.is_finite()) {
            return Err(NOT_FOUND);
        }
        Ok(Sight {
            toward,
            right,
            up,
            center,
            objects,
        })
    }

    fn project(&self, point: [f64; 3]) -> [f64; 2] {
        [
            dot(self.right, point) - self.center[0],
            dot(self.up, point) - self.center[1],
        ]
    }

    /// The one line drawn from `a` to `b`, the nearest to the viewer, ordered as they are.
    fn line(&self, a: [f64; 2], b: [f64; 2]) -> Result<[[f64; 3]; 2], Unmatched> {
        let found = self
            .objects
            .iter()
            .flat_map(|o| o.lines.iter())
            .filter_map(|&[p, q]| {
                let (at_p, at_q) = (self.project(p), self.project(q));
                let ends = if near(at_p, a) && near(at_q, b) {
                    [p, q]
                } else if near(at_q, a) && near(at_p, b) {
                    [q, p]
                } else {
                    return None;
                };
                Some(((dot(self.toward, p) + dot(self.toward, q)) / 2.0, ends))
            });
        nearest(found, |x, y| {
            same_point(x[0], y[0]) && same_point(x[1], y[1])
        })
    }

    /// The one circle drawn around `center` with `radius`, the nearest to the viewer.
    fn circle(&self, center: [f64; 2], radius: f64) -> Result<Circle, Unmatched> {
        let found = self
            .objects
            .iter()
            .flat_map(|o| o.circles.iter())
            .filter(|c| {
                near(self.project(c.center), center) && (c.radius - radius).abs() <= TOLERANCE_MM
            })
            .map(|c| (dot(self.toward, c.center), *c));
        nearest(found, |x, y| same_point(x.center, y.center))
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Unmatched {
    None,
    Several,
    /// Two or more edges at exactly the same place, which no point tells apart.
    Coincident,
}

/// The candidate with the greatest depth, when it is alone there.
fn nearest<T: Copy>(
    found: impl Iterator<Item = (f64, T)>,
    same: impl Fn(&T, &T) -> bool,
) -> Result<T, Unmatched> {
    let found: Vec<_> = found.collect();
    let depth = found.iter().map(|f| f.0).fold(f64::NEG_INFINITY, f64::max);
    let mut front = found.iter().filter(|f| f.0 >= depth - TOLERANCE_MM);
    let (_, first) = front.next().ok_or(Unmatched::None)?;
    let mut copies = false;
    for (_, other) in front {
        if !same(first, other) {
            return Err(Unmatched::Several);
        }
        copies = true;
    }
    if copies {
        Err(Unmatched::Coincident)
    } else {
        Ok(*first)
    }
}

fn near(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).hypot(a[1] - b[1]) <= TOLERANCE_MM
}

fn same_point(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= TOLERANCE_MM)
}

/// What a dimension of `dimension`'s kind measures in `frame`, from the source's `anchors`.
fn measure(
    frame: &Sight,
    dimension: &PmiDimension,
    anchors: [[f64; 2]; 2],
    value: f64,
) -> Result<Measure, Unmatched> {
    let [a, b] = anchors;
    let between = [b[0] - a[0], b[1] - a[1]];
    match dimension.dimension {
        PmiDimensionKind::Diameter | PmiDimensionKind::Radius => {
            let diameter = dimension.dimension == PmiDimensionKind::Diameter;
            let (center, radius) = if diameter {
                (
                    [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0],
                    between[0].hypot(between[1]) / 2.0,
                )
            } else {
                (a, between[0].hypot(between[1]))
            };
            let stated = if diameter { value / 2.0 } else { value };
            if (stated - radius).abs() > TOLERANCE_MM {
                return Err(Unmatched::None);
            }
            let circle = frame.circle(center, radius)?;
            let picks = PICK_DEGREES
                .iter()
                .map(|degrees| {
                    let (sin, cos) = degrees.to_radians().sin_cos();
                    let mut point = circle.center;
                    for ((p, right), up) in point.iter_mut().zip(frame.right).zip(frame.up) {
                        *p += circle.radius * (cos * right + sin * up);
                    }
                    point
                })
                .collect();
            Ok(Measure::Radial { picks, diameter })
        }
        _ => {
            let (along, stated) = match dimension.along {
                Some(MeasuredAlong::SheetX) => (Along::Horizontal, between[0].abs()),
                Some(MeasuredAlong::SheetY) => (Along::Vertical, between[1].abs()),
                _ => (Along::Aligned, between[0].hypot(between[1])),
            };
            if (stated - value).abs() > TOLERANCE_MM {
                return Err(Unmatched::None);
            }
            let [a, b] = frame.line(a, b)?;
            Ok(Measure::Linear { a, b, along })
        }
    }
}

/// `text` with the braces SolidCraft reads as a field doubled.
fn literal(text: &str) -> String {
    text.replace('{', "{{").replace('}', "}}")
}

/// The digits shown after the point for `value`: `places`, or fewer where trailing zeros
/// are removed.
fn shown_places(value: f64, places: u8, trim: bool) -> u8 {
    if !trim {
        return places;
    }
    let precision = usize::from(places);
    let text = format!("{value:.precision$}");
    let after = text
        .split_once('.')
        .map_or(0, |(_, tail)| tail.trim_end_matches('0').len());
    u8::try_from(after).unwrap_or(places)
}

/// The text, places, tolerance and style of a dimension, and what of them is not carried.
fn dress(
    plan: &mut DimensionPlan,
    semantic: &PmiAnnotation,
    dimension: &PmiDimension,
    annotation: &PmiAnnotation,
    presentation: &Presentation,
    display: &DimensionDisplay,
) -> Vec<&'static str> {
    let mut lost = Vec::new();
    let stored = |name: &str| {
        let key = format!("fcstd:{name}");
        semantic.native_options.contains_key(key.as_str())
            || annotation.native_options.contains_key(key.as_str())
    };
    match &dimension.tolerance {
        None => {}
        Some(Tolerance::Deviations(deviations)) => {
            plan.tolerance = Some((deviations.upper.get(), deviations.lower.get()));
        }
        Some(Tolerance::Basic) => plan.exact = true,
        Some(_) => lost.push("its tolerance"),
    }
    if stored("ArbitraryTolerances") {
        lost.push("its typed tolerance text");
    } else if plan.tolerance.is_none() && (stored("OverTolerance") || stored("UnderTolerance")) {
        lost.push("its tolerance");
    }
    if let Some(text) = &presentation.text {
        // SolidCraft shows typed text alone, without the tolerance.
        if plan.tolerance.take().is_some() {
            lost.push("its tolerance");
        }
        plan.override_text = Some(literal(&text.replace(['\r', '\n'], " ")));
    } else if let Some(format) = &display.number_format {
        if let Some(places) = format.decimals {
            if places > 6 {
                lost.push("decimal places past the sixth");
            }
            plan.decimals = Some(shown_places(
                plan.value,
                places.min(6),
                format.trim_zeros == Some(true),
            ));
        }
        if format.round_to.is_some() {
            lost.push("its rounding step");
        }
        if format.unit_shown == Some(true) {
            lost.push("its unit symbol");
        }
        // SolidCraft writes the diameter and radius symbols itself.
        let symbols: &[char] = match plan.measure {
            Measure::Radial { diameter: true, .. } => &['⌀', 'Ø', 'ø'],
            Measure::Radial {
                diameter: false, ..
            } => &['R'],
            Measure::Linear { .. } => &[],
        };
        let prefix = format.prefix.as_deref().unwrap_or_default();
        let prefix = prefix.trim_end().strip_suffix(symbols).unwrap_or(prefix);
        // SolidCraft's own diameter sign, where the text keeps one.
        let prefix = prefix.replace('⌀', "Ø");
        let suffix = format
            .suffix
            .as_deref()
            .unwrap_or_default()
            .replace('⌀', "Ø");
        if !prefix.is_empty() || !suffix.is_empty() {
            plan.override_text = Some(format!("{}{{value}}{}", literal(&prefix), literal(&suffix)));
        }
    } else if stored("FormatSpec") {
        lost.push("its number format");
    }
    if display.line_directions.is_some() {
        lost.push("its slanted lines");
    }
    plan.text_height_mm = presentation
        .text_style
        .as_ref()
        .and_then(|style| style.height)
        .map(|h| (h.get() * CAP_PER_EM).clamp(1.0, 50.0))
        .filter(|h| h.is_finite());
    lost
}

/// Where the dimensions of a sheet are looked up.
pub(super) struct Context<'a, 'b, 's> {
    pub(super) shapes: &'s Shapes,
    pub(super) arena: &'b Arena<'a>,
    pub(super) by_pmi: &'b BTreeMap<&'b str, &'a PmiAnnotation>,
    /// The written views of the sheet, by drawing id.
    pub(super) views: &'b BTreeMap<&'b str, usize>,
}

/// Each view looked at so far, by drawing id.
pub(super) type Sights<'a, 's> = BTreeMap<&'a str, Result<Sight<'s>, &'static str>>;

/// The dimension a source dimension is written as, or `None` with the reason in `report`.
pub(super) fn plan<'a, 's>(
    context: &Context<'a, '_, 's>,
    sights: &mut Sights<'a, 's>,
    annotation: &PmiAnnotation,
    presentation: &Presentation,
    display: &DimensionDisplay,
    located: &Located,
    report: &mut Report,
) -> Option<DimensionPlan> {
    let subject = super::annotation_name(annotation);
    let mut drop = |code: &str, why: &str| {
        report.push_coded(Severity::Dropped, subject, code, why.to_owned());
        None
    };
    let semantic: Vec<_> = presentation
        .semantics
        .iter()
        .filter_map(|id| context.by_pmi.get(id.as_str()).copied())
        .filter_map(|a| match &a.definition {
            PmiDefinition::Dimension(dimension) => Some((a, dimension)),
            _ => None,
        })
        .collect();
    let [(semantic, dimension)] = semantic.as_slice() else {
        return drop(
            code::DIMENSION_UNSUPPORTED,
            "the file does not say what this one dimension measures; it was left out",
        );
    };
    match dimension.dimension {
        PmiDimensionKind::Linear | PmiDimensionKind::Diameter | PmiDimensionKind::Radius => {}
        PmiDimensionKind::Angular => {
            return drop(
                code::DIMENSION_UNSUPPORTED,
                "angle dimensions are not supported yet: the file does not say where the measured lines are; it was left out",
            )
        }
        _ => {
            return drop(
                code::DIMENSION_UNSUPPORTED,
                "this kind of dimension is not supported yet; it was left out",
            )
        }
    }
    if annotation.visible == Some(false) {
        return drop(
            code::DIMENSION_UNSUPPORTED,
            "the dimension is hidden in the file; it was left out",
        );
    }
    let Some(MeasuredIn::View(view_id)) = &dimension.measured else {
        return drop(
            code::DIMENSION_UNSUPPORTED,
            "true (3D) measurements are not supported yet; the dimension was left out",
        );
    };
    let Some((view, stated)) = view_of(context.arena, view_id) else {
        return drop(
            code::DIMENSION_UNSUPPORTED,
            "the view this dimension measures is not in the file; it was left out",
        );
    };
    if matches!(
        stated.derivation,
        Some(ViewDerivation::Section { .. } | ViewDerivation::Detail { .. })
    ) {
        return drop(
            code::DIMENSION_UNSUPPORTED,
            "dimensions on section and detail views are not supported yet; it was left out",
        );
    }
    let Some(&index) = context.views.get(view.id.as_str()) else {
        return drop(
            code::DIMENSION_UNSUPPORTED,
            "the view this dimension measures is not written; it was left out",
        );
    };
    let anchors: Vec<[f64; 2]> = display.anchors.iter().map(|a| a.get()).collect();
    let value = dimension.literal_nominal().map(|v| v.value.get());
    let (Some(value), [a, b]) = (value, anchors.as_slice()) else {
        return drop(
            code::DIMENSION_UNSUPPORTED,
            "the file's saved reference geometry does not confirm a measurement of one straight edge or full circle (dimensions between picked points and on arcs are not supported yet); it was left out",
        );
    };
    if display.negated == Some(true) {
        return drop(
            code::DIMENSION_UNSUPPORTED,
            "a dimension shown as a negative number is not supported yet; it was left out",
        );
    }
    let group = context
        .arena
        .listing(view.id.as_str())
        .map(|(lister, _)| lister);
    let sight = sights.entry(view.id.as_str()).or_insert_with(|| {
        let objects = context.shapes.shown(view, group)?;
        let (toward, x) = stated
            .direction
            .zip(stated.x_direction)
            .ok_or(NO_DIRECTION)?;
        Sight::new(*toward.as_raw(), *x.as_raw(), objects)
    });
    let frame = match sight {
        Ok(frame) => frame,
        Err(why) => return drop(code::DIMENSION_NOT_VERIFIED, *why),
    };
    let measure = match measure(frame, dimension, [*a, *b], value) {
        Ok(measure) => measure,
        Err(Unmatched::None) => {
            return drop(
                code::DIMENSION_NOT_VERIFIED,
                "no edge of the model lies where the dimension measures; it was left out",
            )
        }
        Err(Unmatched::Several) => {
            return drop(
                code::DIMENSION_NOT_VERIFIED,
                "more than one edge of the model could be the one the dimension measures; it was left out",
            )
        }
        Err(Unmatched::Coincident) => {
            return drop(
                code::DIMENSION_NOT_VERIFIED,
                "two edges of the model lie exactly where the dimension measures, as where two bodies coincide, so neither can be picked; it was left out",
            )
        }
    };
    let mut planned = DimensionPlan {
        name: subject.to_owned(),
        view: index,
        measure,
        value,
        text_mm: located.at.map(|at| located.frame.apply(at)),
        text_height_mm: None,
        decimals: None,
        override_text: None,
        tolerance: None,
        exact: false,
    };
    let lost = dress(
        &mut planned,
        semantic,
        dimension,
        annotation,
        presentation,
        display,
    );
    if !lost.is_empty() {
        report.push_coded(
            Severity::Degraded,
            subject,
            code::DIMENSION_FORMAT_NOT_CARRIED,
            format!("the dimension is written without {}", lost.join(", ")),
        );
    }
    Some(planned)
}

fn view_of<'a>(
    arena: &Arena<'a>,
    id: &DrawingId,
) -> Option<(&'a Drawing, &'a cadmpeg_ir::drawings::View)> {
    let drawing = arena.by_id.get(id.as_str()).copied()?;
    match &drawing.definition {
        DrawingDefinition::View(view) => Some((drawing, view.as_ref())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 30 x 20 x 10 box from the origin.
    fn solid() -> Object {
        let mut lines = Vec::new();
        for y in [0.0, 20.0] {
            for z in [0.0, 10.0] {
                lines.push([[0.0, y, z], [30.0, y, z]]);
            }
        }
        for x in [0.0, 30.0] {
            for z in [0.0, 10.0] {
                lines.push([[x, 0.0, z], [x, 20.0, z]]);
            }
            for y in [0.0, 20.0] {
                lines.push([[x, y, 0.0], [x, y, 10.0]]);
            }
        }
        Object {
            lines,
            circles: Vec::new(),
            other: false,
        }
    }

    /// [`solid`] with a radius 4 hole through it along Z at (10, 10).
    fn drilled() -> Object {
        let circle = |z| Circle {
            center: [10.0, 10.0, z],
            axis: [0.0, 0.0, 1.0],
            radius: 4.0,
        };
        Object {
            circles: vec![circle(0.0), circle(10.0)],
            ..solid()
        }
    }

    fn front(object: &Object) -> Sight<'_> {
        Sight::new([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], vec![object]).unwrap()
    }

    fn top(object: &Object) -> Sight<'_> {
        Sight::new([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], vec![object]).unwrap()
    }

    #[test]
    fn anchors_are_measured_from_the_center_of_the_view() {
        let object = solid();
        assert_eq!(front(&object).center, [15.0, 5.0]);
        assert_eq!(front(&object).up, [0.0, 0.0, 1.0]);
    }

    #[test]
    fn a_line_is_the_nearest_one_drawn_there_in_the_anchors_order() {
        let object = solid();
        let frame = front(&object);
        assert_eq!(
            frame.line([-15.0, -5.0], [15.0, -5.0]),
            Ok([[0.0, 0.0, 0.0], [30.0, 0.0, 0.0]])
        );
        assert_eq!(
            frame.line([15.0, -5.0], [-15.0, -5.0]),
            Ok([[30.0, 0.0, 0.0], [0.0, 0.0, 0.0]])
        );
        assert_eq!(frame.line([-15.0, 0.0], [15.0, 0.0]), Err(Unmatched::None));
    }

    #[test]
    fn a_circle_is_picked_on_its_front_copy() {
        let object = drilled();
        let circle = top(&object).circle([-5.0, 0.0], 4.0).unwrap();
        assert_eq!(circle.center, [10.0, 10.0, 10.0]);
        // Seen edge-on, the view's saved geometry is not confirmed.
        assert_eq!(
            Sight::new([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], vec![&object]).err(),
            Some(EDGE_ON_CIRCLE)
        );
    }

    #[test]
    fn two_different_candidates_at_one_depth_are_ambiguous() {
        let found = [(1.0, 1), (1.0, 2), (0.0, 3)];
        assert_eq!(
            nearest(found.into_iter(), |a, b| a == b),
            Err(Unmatched::Several)
        );
    }

    #[test]
    fn two_bodies_at_one_place_cannot_be_picked() {
        let object = solid();
        let frame = Sight::new([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], vec![&object, &object]).unwrap();
        assert_eq!(
            frame.line([-15.0, -5.0], [15.0, -5.0]),
            Err(Unmatched::Coincident)
        );
    }

    #[test]
    fn trailing_zeros_are_left_out_only_where_the_source_trims_them() {
        assert_eq!(shown_places(30.0, 2, true), 0);
        assert_eq!(shown_places(12.5, 2, true), 1);
        assert_eq!(shown_places(30.0, 2, false), 2);
        assert_eq!(literal("{x}"), "{{x}}");
    }
}
