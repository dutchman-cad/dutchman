//! Lines that no face uses, as sketches of the component they are drawn in.
//!
//! The reader joins such edges into wires. A wire that lies in one plane becomes lines, arcs, and
//! circles of a sketch there, together with the others of its component, tag, and plane. One that
//! leaves its plane is split where it does, and each flat part goes into a sketch in the same way.
//! One with too many such bends, or one too many, is counted and said.
//!
//! The neutral model holds sketches in a design scope, and such a scope answers for each component
//! placed below it that has none of its own. No two may answer for the same one. So as soon as one
//! component has a sketch, all have a scope: one with bodies says that they are stored as they are,
//! and one that only places others lists those placements. A component whose steps were worked out
//! from its shape, in [`super::history`], has them there instead, after its sketches.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;
use std::ops::Range;

use cadmpeg_ir::design::construction::{Construction, FrameValue};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback, UnorderedKind};
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, PlanarCurve, Sketch, SketchEntity, SketchPlane, SketchSolve,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::scope::{DesignScope, OccurrenceDesign};
use cadmpeg_ir::ids::{Identity, IdentityKey};
use cadmpeg_ir::math::{Point2, Vector3};
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::units::{FinitePoint2, FinitePoint3, UnitVector3};
use cadmpeg_ir::{identity_namespace, CadIr};
use dutchman_skp::{Point, Wire, WireArc};

use super::history::Steps;
use super::{minus, point};
use crate::{sketchup_notes, Error, Report, Severity};

pub use crate::sketchup_notes::{HIDDEN_LINES, LINES_IN_SKETCHES, LINES_NOT_WRITTEN};

/// How far a point may be from the plane of its sketch, or from its arc, in millimeters.
const OFF: f64 = 1e-3;
/// Pieces up to this long, in millimeters, are joined to the next one. SolidCraft takes points that
/// are closer still for one, and refuses a sketch with a line that has no length.
const SHORT: f64 = 1e-3;
/// Lines, arcs, and circles in one sketch. More go into another one in the same plane, as the time
/// a sketch takes grows with the square of these.
const MOST_IN_SKETCH: usize = 2_000;
/// Lines, arcs, and circles in the whole design.
const MOST_CURVES: usize = 20_000;
/// Points of all lines looked at. Each is held against the planes found so far, so this bounds the
/// work.
const MOST_POINTS: usize = 200_000;
/// Planes with sketches in the whole design.
const MOST_PLANES: usize = 1_000;
/// Flat parts that one wire is split into. One with more, such as a coil, would only fill the
/// design with sketches of a few lines each.
const MOST_PARTS: usize = 12;
/// How far a point may be from the plane of a flat part while that is looked for, in millimeters.
/// The sketch takes its plane from three of the points, and they may each be off by this much. The
/// others are then within [`OFF`] of it.
const FLAT: f64 = OFF / 8.0;
/// Characters of a tag that a sketch is named after.
const MOST_NAME: usize = 60;

/// The sketches written so far, and what to say about them.
#[derive(Default)]
pub(super) struct Drawings {
    /// The sketches of each definition, by its number.
    features: BTreeMap<usize, Vec<FeatureId>>,
    planes: usize,
    curves: usize,
    points: usize,
    written: usize,
    /// Wires among the written ones that are split into flat parts.
    split: usize,
    hidden: usize,
    /// Wires that are not in one plane, nor in a few.
    bent: usize,
    /// Wires past what a design can take.
    many: usize,
    /// Wires with no piece long enough to draw.
    short: usize,
}

/// The wires of one component that share a plane and a tag.
struct Group<'a> {
    plane: Plane,
    layer: Option<&'a str>,
    hidden: bool,
    curves: Vec<PlanarCurve>,
}

/// Why a wire has no sketch.
enum Miss {
    Bent,
    Many,
    Short,
}

/// Where a wire runs.
enum Way {
    /// Not along a line. If it lies in a plane, this is its normal.
    Flat(Vector3),
    /// Along a line in this direction.
    Straight(Vector3),
}

impl Drawings {
    /// Adds sketches for the wires of definition `number`.
    pub(super) fn add(
        &mut self,
        ir: &mut CadIr,
        number: usize,
        wires: &[Wire],
    ) -> Result<(), Error> {
        let mut groups = Vec::new();
        let mut bent = Vec::new();
        let mut straight = Vec::new();
        for wire in wires {
            self.points = self.points.saturating_add(wire.points.len());
            if self.points > MOST_POINTS {
                self.many += 1;
                continue;
            }
            match way(wire) {
                Some(Way::Flat(normal)) => {
                    let first = wire.points.first();
                    let plane = first.and_then(|&at| Plane::through(at, normal));
                    let placed = self.place(&mut groups, wire, wire, plane);
                    if matches!(placed, Err(Miss::Bent)) {
                        bent.push(wire);
                    } else {
                        self.count(wire, placed);
                    }
                }
                Some(Way::Straight(along)) => straight.push((wire, along)),
                None => self.short += 1,
            }
        }
        for wire in bent {
            let placed = self.place_parts(&mut groups, wire);
            self.split += usize::from(placed.is_ok());
            self.count(wire, placed);
        }
        // A straight line lies in many planes, so it joins one that has a sketch if it can.
        for (wire, along) in straight {
            let placed = self.place(&mut groups, wire, wire, plane_along(wire, along));
            self.count(wire, placed);
        }
        self.planes += groups.len();
        let mut sketch = 0_u64;
        for group in &groups {
            for curves in group.curves.chunks(MOST_IN_SKETCH) {
                let key = IdentityKey::from(number as u64).colon(sketch);
                sketch += 1;
                let feature = write(ir, &key, group, name(sketch, group), curves)?;
                self.features.entry(number).or_default().push(feature);
            }
        }
        Ok(())
    }

    /// Counts a wire as written or not.
    fn count(&mut self, wire: &Wire, placed: Result<(), Miss>) {
        match placed {
            Ok(()) => {
                self.written += 1;
                self.hidden += usize::from(wire.hidden);
            }
            Err(Miss::Bent) => self.bent += 1,
            Err(Miss::Many) => self.many += 1,
            Err(Miss::Short) => self.short += 1,
        }
    }

    /// Adds the flat parts of a wire that leaves its plane, all of them or none.
    fn place_parts<'a>(&mut self, groups: &mut Vec<Group<'a>>, wire: &'a Wire) -> Result<(), Miss> {
        let parts = flat_parts(wire).ok_or(Miss::Bent)?;
        // As if each needed a sketch of its own and no two pieces were joined.
        if self.planes + groups.len() + parts.len() > MOST_PLANES
            || self.curves + wire.points.len() > MOST_CURVES
        {
            return Err(Miss::Many);
        }
        for (part, plane) in &parts {
            match self.place(groups, wire, part, Some(*plane)) {
                // What is too short to draw is no loss beside the rest of its wire.
                Ok(()) | Err(Miss::Short) => {}
                Err(miss) => return Err(miss),
            }
        }
        Ok(())
    }

    /// Adds `part`, which is `wire` or a part of it, to a group whose plane it lies in, or to a new
    /// one in `plane`.
    fn place<'a>(
        &mut self,
        groups: &mut Vec<Group<'a>>,
        wire: &'a Wire,
        part: &Wire,
        plane: Option<Plane>,
    ) -> Result<(), Miss> {
        if self.curves >= MOST_CURVES {
            return Err(Miss::Many);
        }
        let layer = wire.layer.as_deref();
        let found = groups.iter().position(|group| {
            group.layer == layer && group.hidden == wire.hidden && group.plane.holds(&part.points)
        });
        let plane = match found.and_then(|at| groups.get(at)) {
            Some(group) => Some(group.plane),
            None => plane.filter(|plane| plane.holds(&part.points)),
        };
        let plane = plane.ok_or(Miss::Bent)?;
        let curves = plane.curves(part).unwrap_or_default();
        if curves.is_empty() {
            return Err(Miss::Short);
        }
        let full = found.is_none() && self.planes + groups.len() >= MOST_PLANES;
        if full || self.curves + curves.len() > MOST_CURVES {
            return Err(Miss::Many);
        }
        self.curves += curves.len();
        match found.and_then(|at| groups.get_mut(at)) {
            Some(group) => group.curves.extend(curves),
            None => groups.push(Group {
                plane,
                layer,
                hidden: wire.hidden,
                curves,
            }),
        }
        Ok(())
    }

    /// States the scopes that hold the sketches, and the steps that make the bodies of some
    /// definitions. A design with neither needs none.
    pub(super) fn file(&self, ir: &mut CadIr, definitions: &[ProductDefinition], steps: &Steps) {
        if self.features.is_empty() && steps.is_empty() {
            return;
        }
        for (number, definition) in definitions.iter().enumerate() {
            let sketches = self.features.get(&number).into_iter().flatten().cloned();
            let mut members: Vec<Member> = sketches.map(Member::Feature).collect();
            let key = IdentityKey::from(number as u64);
            let steps = steps.get(&number).filter(|steps| !steps.is_empty());
            if let Some(steps) = steps {
                members.extend(steps.iter().cloned().map(Member::Feature));
            } else if !definition.bodies.is_empty() {
                let stored = id!(FeatureId, "feature", key.clone());
                // A person sees this in the timeline.
                let name = definition.source_name.clone();
                let name = name.unwrap_or_else(|| "Bodies".to_owned());
                let operation = FeatureOperation::Stored {
                    bodies: Some(definition.bodies.clone()),
                    tessellations: Vec::new(),
                    origin: StoredOrigin::Base {},
                    native_options: NativeOptions::new(),
                    source_settings: NativeOptions::new(),
                };
                ir.design
                    .features
                    .push(feature(stored.clone(), Some(name), operation));
                members.push(Member::Feature(stored));
            }
            // What makes the bodies, or stores them, comes last.
            let Some(last) = members.last().cloned() else {
                ir.design.scopes.push(without_design(definition));
                continue;
            };
            let current = (!definition.bodies.is_empty()).then(|| CurrentState {
                at: Position::After(last),
                bodies: definition.bodies.clone(),
                poses: BTreeMap::new(),
                status: EvaluationStatus::Current,
                native_ref: None,
            });
            let container = ContainerId::from(Identity::compose(
                &identity_namespace!("skp", "model", "container"),
                key,
            ));
            ir.design.containers.push(if steps.is_some() {
                Container::Ordered {
                    id: container.clone(),
                    name: None,
                    kind: OrderedKind::Timeline,
                    members,
                    folders: Vec::new(),
                    rollback: Some(Rollback::End),
                    placement: None,
                }
            } else {
                Container::Unordered {
                    id: container.clone(),
                    name: None,
                    kind: UnorderedKind::Group,
                    members: members.into_iter().collect(),
                }
            });
            ir.design.scopes.push(DesignScope {
                definition: definition.id.clone(),
                roots: vec![container],
                active_configuration: None,
                active_arrangements: BTreeSet::new(),
                occurrences: BTreeMap::new(),
                current: current.into_iter().collect(),
                unproduced: BTreeSet::new(),
                unstated: None,
            });
        }
    }

    pub(super) fn report(&self, report: &mut Report) {
        if self.written > 0 {
            let lines = plural(self.written, "drawn line is", "drawn lines are");
            let sketches: usize = self.features.values().map(Vec::len).sum();
            let sketches = plural(sketches, "sketch", "sketches");
            let split = match self.split {
                0 => String::new(),
                1 => ". 1 of them leaves its plane, so it is split into flat parts, each in the sketch of its plane".to_owned(),
                count => format!(". {count} of them leave their plane, so they are split into flat parts, each in the sketch of its plane"),
            };
            report.push_coded(
                Severity::Info,
                "lines",
                LINES_IN_SKETCHES,
                format!(
                    "{lines} in {sketches}, counting each copy written, and edges that join end to end as one line{split}. Next to bodies a sketch can start hidden: turn it on in SolidCraft's browser to see it"
                ),
            );
        }
        let reasons = [
            (self.bent, "with too many bends out of their plane"),
            (self.many, "past the number of lines a design can take"),
            (self.short, "too short to draw"),
        ];
        let found: Vec<String> = reasons
            .iter()
            .filter(|(count, _)| *count > 0)
            .map(|(count, what)| format!("{count} {what}"))
            .collect();
        if !found.is_empty() {
            let count = self.bent + self.many + self.short;
            let lines = plural(count, "drawn line is", "drawn lines are");
            report.push_coded(
                Severity::Dropped,
                "lines",
                LINES_NOT_WRITTEN,
                format!(
                    "{lines} left out, counting each copy written: {}. To keep one with many bends, draw it again in SolidCraft, or split it in SketchUp into shorter lines",
                    found.join("; ")
                ),
            );
        }
        if self.hidden > 0 {
            let lines = plural(
                self.hidden,
                "line hidden in SketchUp is",
                "lines hidden in SketchUp are",
            );
            report.push_coded(
                Severity::Degraded,
                "lines",
                HIDDEN_LINES,
                format!(
                    "{lines} in sketches of their own, with \"hidden\" in the name, which may show. Hide or delete those sketches in SolidCraft if you don't need them"
                ),
            );
        }
    }
}

/// The scope of a component with no body and no sketch. It says nothing about the placements it lists
/// but that they are there. When there are none either, nothing was read of the component.
fn without_design(definition: &ProductDefinition) -> DesignScope {
    let placed = OccurrenceDesign {
        configuration: None,
        arrangements: Vec::new(),
        grounded: None,
        flexible: None,
        parameters: BTreeMap::new(),
    };
    let occurrences = definition.occurrences.iter().cloned();
    let occurrences: BTreeMap<_, _> = occurrences.map(|id| (id, placed.clone())).collect();
    DesignScope {
        definition: definition.id.clone(),
        roots: Vec::new(),
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        unstated: occurrences.is_empty().then_some(Unstated::Members),
        occurrences,
        current: Vec::new(),
        unproduced: BTreeSet::new(),
    }
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// The name of sketch `number` of a component, with the tag of its lines.
fn name(number: u64, group: &Group<'_>) -> String {
    let tag: String = group
        .layer
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(MOST_NAME)
        .collect();
    match (tag.is_empty(), group.hidden) {
        (true, false) => format!("Lines {number}"),
        (true, true) => format!("Lines {number} (hidden)"),
        (false, false) => format!("Lines {number} ({tag})"),
        (false, true) => format!("Lines {number} ({tag}, hidden)"),
    }
}

fn feature(id: FeatureId, name: Option<String>, operation: FeatureOperation) -> Feature {
    Feature {
        id,
        name,
        suppressed: None,
        definition: FeatureDefinition {
            operation,
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        unstated: None,
        native_ref: None,
    }
}

/// Adds a sketch with the feature that holds it.
fn write(
    ir: &mut CadIr,
    key: &IdentityKey,
    group: &Group<'_>,
    name: String,
    curves: &[PlanarCurve],
) -> Result<FeatureId, Error> {
    let sketch = id!(SketchId, "sketch", key.clone());
    let owner = id!(FeatureId, "feature", key.clone());
    let frame = group.plane.frame();
    let frame =
        frame.ok_or_else(|| Error::SketchUp(sketchup_notes::SKETCH_NOT_STATED.to_owned()))?;
    ir.design.sketches.push(Sketch {
        id: sketch.clone(),
        owner: owner.clone(),
        // Its feature has the name.
        name: None,
        plane: SketchPlane::Placed(Box::new(Construction {
            inputs: Vec::new(),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: Some(frame),
            resolved_in: BTreeMap::new(),
        })),
        origin: None,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        loops: Vec::new(),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: None,
    });
    for (index, curve) in curves.iter().enumerate() {
        ir.design.sketch_entities.push(SketchEntity {
            id: id!(
                SketchEntityId,
                "sketch-entity",
                key.clone().colon(index as u64)
            ),
            sketch: sketch.clone(),
            definition: EntityDefinition::Free(curve.clone()),
            roles: Vec::new(),
            construction: Some(false),
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        });
    }
    let operation = FeatureOperation::Sketch(sketch);
    ir.design
        .features
        .push(feature(owner.clone(), Some(name), operation));
    Ok(owner)
}

/// Where a wire runs, or nothing when all its points are in one place.
fn way(wire: &Wire) -> Option<Way> {
    let base = *wire.points.first()?;
    let longest = |a: &Vector3, b: &Vector3| a.norm().total_cmp(&b.norm());
    let from_base = || wire.points.iter().map(move |&at| minus(at, base));
    let along = from_base().max_by(longest)?.unit()?;
    let aside = from_base()
        .map(|from| from - along.scale(from.dot(along)))
        .max_by(longest)?;
    if aside.norm() > OFF {
        return Some(Way::Flat(along.cross(aside)));
    }
    Some(match wire.arcs.first() {
        Some(arc) => Way::Flat(vector(arc.axis)),
        None => Way::Straight(along),
    })
}

/// The corner of a wire with this number. After the last one of a closed wire comes the first.
fn corner(wire: &Wire, at: usize) -> Option<Point> {
    let first_again = wire.closed && at == wire.points.len();
    wire.points.get(if first_again { 0 } else { at }).copied()
}

/// The corners at the ends of these pieces of a wire.
fn corners<'a>(wire: &'a Wire, cut: &Range<usize>) -> impl Iterator<Item = Point> + 'a {
    (cut.start..=cut.end).filter_map(move |at| corner(wire, at))
}

/// How many pieces a wire has.
fn pieces(wire: &Wire) -> usize {
    let last = wire.points.len().saturating_sub(1);
    if wire.closed {
        last + 1
    } else {
        last
    }
}

/// Points in one plane, as far as they are known.
#[derive(Clone, Copy)]
struct Run {
    base: Point,
    along: Option<Vector3>,
    normal: Option<Vector3>,
}

impl Run {
    fn from(base: Point) -> Run {
        Run {
            base,
            along: None,
            normal: None,
        }
    }

    /// The run with more points, or nothing when one of them is not in its plane.
    fn with(mut self, points: impl Iterator<Item = Point>) -> Option<Run> {
        for at in points {
            let from = minus(at, self.base);
            match (self.along, self.normal) {
                (_, Some(normal)) if from.dot(normal).abs() > FLAT => return None,
                (_, Some(_)) => {}
                (Some(along), None) => {
                    let aside = from - along.scale(from.dot(along));
                    if aside.norm() > FLAT {
                        self.normal = along.cross(aside).unit();
                    }
                }
                (None, None) if from.norm() > FLAT => self.along = from.unit(),
                (None, None) => {}
            }
        }
        Some(self)
    }
}

/// A wire that leaves its plane as parts that are each flat, with their planes. Each part goes on
/// for as long as it can, and an arc is never cut. Nothing when that takes too many.
fn flat_parts(wire: &Wire) -> Option<Vec<(Wire, Plane)>> {
    let count = pieces(wire);
    let mut arcs = wire.arcs.iter().peekable();
    let mut cuts = Vec::new();
    let (mut from, mut at) = (0, 0);
    let mut run = Run::from(corner(wire, 0)?);
    while at < count {
        while arcs.next_if(|arc| arc.segments.start < at).is_some() {}
        let here = |arc: &&WireArc| {
            arc.segments.start == at && arc.segments.end > at && arc.segments.end <= count
        };
        let to = arcs.next_if(here).map_or(at + 1, |arc| arc.segments.end);
        let step = at..to;
        run = match run.with(corners(wire, &step)) {
            Some(run) => run,
            None => {
                cuts.push(from..at);
                if cuts.len() >= MOST_PARTS {
                    return None;
                }
                from = at;
                Run::from(corner(wire, at)?).with(corners(wire, &step))?
            }
        };
        at = to;
    }
    cuts.push(from..count);
    let mut parts = Vec::with_capacity(cuts.len());
    for cut in cuts {
        let part = part_of(wire, cut);
        let plane = match way(&part) {
            Some(Way::Flat(normal)) => Plane::through(*part.points.first()?, normal),
            Some(Way::Straight(along)) => plane_along(&part, along),
            // All its corners are in one place.
            None => continue,
        };
        let plane = plane.filter(|plane| plane.holds(&part.points))?;
        parts.push((part, plane));
    }
    Some(parts)
}

/// The pieces of a wire with these numbers, as a wire.
fn part_of(wire: &Wire, cut: Range<usize>) -> Wire {
    let inside = wire.arcs.iter().filter(|arc| {
        let Range { start, end } = arc.segments;
        cut.start <= start && start < end && end <= cut.end
    });
    let arcs = inside.map(|arc| WireArc {
        segments: arc.segments.start - cut.start..arc.segments.end - cut.start,
        ..arc.clone()
    });
    Wire {
        arcs: arcs.collect(),
        points: corners(wire, &cut).collect(),
        ..Default::default()
    }
}

/// A plane for a straight wire: level if it can be, else along one of the other axes, else upright.
fn plane_along(wire: &Wire, along: Vector3) -> Option<Plane> {
    let at = *wire.points.first()?;
    let up = Vector3::new(0.0, 0.0, 1.0);
    let normals = [
        up,
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        along.cross(up),
    ];
    normals
        .into_iter()
        .filter_map(|normal| Plane::through(at, normal))
        .find(|plane| plane.holds(&wire.points))
}

/// The plane of a sketch, with its axes.
#[derive(Clone, Copy)]
struct Plane {
    origin: Point,
    x: Vector3,
    y: Vector3,
    normal: Vector3,
}

impl Plane {
    /// The plane through a point. Which side `normal` looks to makes no difference: lines have no
    /// sides, and those in one plane should agree.
    fn through(at: Point, normal: Vector3) -> Option<Plane> {
        let normal = normal.unit()?;
        let first = [normal.z, normal.y, normal.x]
            .into_iter()
            .find(|value| value.abs() > 1e-9)?;
        let normal = normal.scale(first.signum());
        // The x axis is level.
        let level = Vector3::new(0.0, 0.0, 1.0).cross(normal);
        let x = if level.norm() > 1e-6 {
            level.unit()?
        } else {
            (Vector3::new(1.0, 0.0, 0.0) - normal.scale(normal.x)).unit()?
        };
        let away = normal.scale(vector(at).dot(normal));
        Some(Plane {
            origin: [away.x, away.y, away.z],
            x,
            y: normal.cross(x).unit()?,
            normal,
        })
    }

    fn frame(&self) -> Option<FrameValue> {
        Some(FrameValue {
            origin: FinitePoint3::new(point(self.origin))?,
            x_axis: UnitVector3::normalized(self.x)?,
            y_axis: UnitVector3::normalized(self.y)?,
            z_axis: UnitVector3::normalized(self.normal)?,
        })
    }

    fn holds(&self, points: &[Point]) -> bool {
        let away = |&at: &Point| minus(at, self.origin).dot(self.normal).abs();
        points.iter().all(|at| away(at) <= OFF)
    }

    /// The coordinates of a point in the plane.
    fn flat(&self, at: Point) -> [f64; 2] {
        let from = minus(at, self.origin);
        [from.dot(self.x), from.dot(self.y)]
    }

    /// The pieces of a wire in this plane. Nothing when the wire has no points.
    fn curves(&self, wire: &Wire) -> Option<Vec<PlanarCurve>> {
        let count = pieces(wire);
        let corner = |at: usize| corner(wire, at);
        let mut arcs = wire.arcs.iter().peekable();
        let mut curves = Vec::new();
        let mut from = corner(0)?;
        let mut at = 0;
        while at < count {
            while arcs.next_if(|arc| arc.segments.start < at).is_some() {}
            let here = |arc: &&WireArc| {
                arc.segments.start == at && arc.segments.end > at && arc.segments.end <= count
            };
            if let Some(arc) = arcs.next_if(here) {
                let end = corner(arc.segments.end)?;
                if let Some(curve) = self.arc(arc, corner(at)?, end) {
                    curves.push(curve);
                    at = arc.segments.end;
                    from = end;
                    continue;
                }
            }
            at += 1;
            let to = corner(at)?;
            // Pieces that are too short add up until they are not.
            if minus(to, from).norm() > SHORT {
                curves.push(PlanarCurve::Line {
                    start: place(self.flat(from))?,
                    end: place(self.flat(to))?,
                });
                from = to;
            }
        }
        Some(curves)
    }

    /// An arc or a circle of a wire, or nothing when it does not fit here, or its corners.
    fn arc(&self, arc: &WireArc, start: Point, end: Point) -> Option<PlanarCurve> {
        let axis = vector(arc.axis).unit()?;
        let tilted = arc.radius * axis.cross(self.normal).norm();
        let full = arc.sweep >= TAU - 1e-9;
        let sound = self.holds(&[arc.center])
            && tilted <= OFF
            && arc.sweep > 0.0
            && (full || minus(end, start).norm() > SHORT);
        if !sound {
            return None;
        }
        let [u, v] = self.flat(arc.center);
        let near = |angle: f64, at: Point| {
            let [a, b] = self.flat(at);
            let (sin, cos) = angle.sin_cos();
            (a - u - arc.radius * cos).hypot(b - v - arc.radius * sin) <= OFF
        };
        let [a, b] = self.flat(start);
        let from = (b - v).atan2(a - u);
        // Arcs of a sketch run counterclockwise, so one that turns the other way starts at its end.
        let turn = arc.sweep * axis.dot(self.normal).signum();
        if !near(from, start) || !near(from + turn, end) {
            return None;
        }
        let center = place([u, v])?;
        let radius = PositiveLength::new(arc.radius)?;
        if full {
            return Some(PlanarCurve::Circle { center, radius });
        }
        Some(PlanarCurve::Arc {
            center,
            radius,
            start: Angle::new(from.min(from + turn))?,
            end: Angle::new(from.max(from + turn))?,
        })
    }
}

fn place([u, v]: [f64; 2]) -> Option<FinitePoint2> {
    FinitePoint2::new(Point2::new(u, v))
}

fn vector(at: Point) -> Vector3 {
    minus(at, [0.0; 3])
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests;
