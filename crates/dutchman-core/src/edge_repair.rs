//! Repair an edge when one of its saved copies is wrong and the others agree.
//!
//! A file can state one edge several times: its two vertices, its 3D curve, a use curve per
//! face, and a curve on each face it bounds. When one copy fails cadmpeg's geometric check and
//! the others prove it wrong, that copy is dropped and the whole model is checked again. No
//! geometry is moved or invented, and no tolerance changes. Anything unclear stays refused.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::write::edge_recovery::recover_edge_curves;
use cadmpeg_ir::declared_measures::{DeclaredMeasure, DeclaredQuantity, DeclaredTarget};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::{
    analytic_surface_parameters, decode::pcurve_uv,
    model_curve_parameter_near_point_in_index_with_tolerance, model_curve_point_by_id,
    model_surface_point_by_id, nurbs_curve_parameter_domain,
    nurbs_surface_parameter_within_tolerance,
};
use cadmpeg_ir::geometry::{Curve, SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::check::{Check, Finding, ValidationReport};
use cadmpeg_ir::report::Severity as CadmpegSeverity;
use cadmpeg_ir::topology::{BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Sense};
use cadmpeg_ir::units::binding_allowance;
use cadmpeg_ir::validate::validate_neutral_for_decode;
use cadmpeg_ir::CadIr;

use crate::{Report, Severity, Stage};

/// The loss code of an edge repaired by dropping one of its copies.
pub(crate) const EDGE_CHECK_FAILED: &str = "edge.check-failed";

const FACE_CURVE_MISSES: &str = "geometry_consistency.pcurve-mapped-through-face-surface-misses";
const USE_CURVE_MISSES: &str = "geometry_consistency.coedge-use-curve-endpoints-miss-traversal";
const CURVE_MISSES: &str = "geometry_consistency.edge-curve-endpoints-miss-edge-vertex";
const RUNS_AGAINST: &str = "geometry_consistency.edge-runs-against-curve-start-vertex";

/// How many intervals two copies of an edge are compared over along it.
const AGREEMENT_STEPS: u32 = 32;

/// The checks a left-out body failed, by body id.
pub(crate) type FailedBodies = BTreeMap<String, BTreeSet<String>>;

/// A model that passes every check once some edges lost a wrong copy.
pub(crate) struct Repaired {
    pub(crate) ir: CadIr,
    /// The full check of `ir`, which has no errors.
    pub(crate) validation: ValidationReport,
    /// The bodies left out because their failures could not be repaired.
    pub(crate) left_out: FailedBodies,
    edges: Vec<EdgeLine>,
}

/// What the report says of one repaired edge.
struct EdgeLine {
    subject: String,
    detail: String,
}

impl Repaired {
    /// One line per repaired edge.
    pub(crate) fn report(&self, report: &mut Report) {
        for edge in &self.edges {
            report.push_coded_at(
                Stage::Project,
                Severity::Degraded,
                edge.subject.clone(),
                EDGE_CHECK_FAILED,
                edge.detail.clone(),
            );
        }
    }
}

/// The copy of an edge that a check found wrong. Coedges are named by arena position.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Wrong {
    FaceCurve(usize),
    UseCurve(usize),
    Curve,
    Direction,
}

/// A copy to drop, and by how much it missed, where that could be measured.
struct Fix {
    copy: Wrong,
    miss: Option<f64>,
}

/// The edge and copy a finding names, when it is one this repair knows. A finding about a
/// stored history state names that state in `related` and is not about the final model.
fn named_copy(finding: &Finding, lookup: &Lookup<'_>) -> Option<(usize, Wrong)> {
    if finding.check != Check::GeometricConsistency || !finding.related.is_empty() {
        return None;
    }
    let entity = finding.entity.as_deref()?;
    let coedge = || {
        let at = *lookup.coedges.get(entity)?;
        let edge = lookup.ir.geometry.coedges.get(at)?.edge.as_str();
        Some((*lookup.edges.get(edge)?, at))
    };
    let edge = || lookup.edges.get(entity).copied();
    match finding.rule.as_str() {
        FACE_CURVE_MISSES => coedge().map(|(edge, at)| (edge, Wrong::FaceCurve(at))),
        USE_CURVE_MISSES => coedge().map(|(edge, at)| (edge, Wrong::UseCurve(at))),
        CURVE_MISSES => edge().map(|edge| (edge, Wrong::Curve)),
        RUNS_AGAINST => edge().map(|edge| (edge, Wrong::Direction)),
        _ => None,
    }
}

struct Lookup<'a> {
    ir: &'a CadIr,
    index: ModelIndex<'a>,
    edges: BTreeMap<&'a str, usize>,
    coedges: BTreeMap<&'a str, usize>,
    /// The positions of each edge's coedges, by edge id.
    uses: BTreeMap<&'a str, Vec<usize>>,
    /// How many edges and faces have each short key, the part of an identity after `#`.
    edge_keys: BTreeMap<&'a str, usize>,
    face_keys: BTreeMap<&'a str, usize>,
}

impl<'a> Lookup<'a> {
    fn new(ir: &'a CadIr) -> Self {
        let mut uses: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (at, coedge) in ir.geometry.coedges.iter().enumerate() {
            uses.entry(coedge.edge.as_str()).or_default().push(at);
        }
        Self {
            ir,
            index: ModelIndex::build(ir),
            edges: positions(ir.geometry.edges.iter().map(|edge| edge.id.as_str())),
            coedges: positions(ir.geometry.coedges.iter().map(|coedge| coedge.id.as_str())),
            uses,
            edge_keys: keys(ir.geometry.edges.iter().map(|edge| edge.id.as_str())),
            face_keys: keys(ir.geometry.faces.iter().map(|face| face.id.as_str())),
        }
    }

    fn uses(&self, edge: &Edge) -> &[usize] {
        self.uses.get(edge.id.as_str()).map_or(&[], Vec::as_slice)
    }

    fn face(&self, coedge: &Coedge) -> Option<&'a cadmpeg_ir::topology::Face> {
        let boundary = self
            .index
            .loops(coedge.owner_loop.as_str(), StandardIndex)?;
        self.index.faces(boundary.face.as_str(), StandardIndex)
    }

    /// Whether every use of `edge` is on a face of its own. A seam's two face curves say which
    /// side is meant, so neither is a spare copy.
    fn uses_distinct_faces(&self, edge: &Edge) -> bool {
        let mut faces = BTreeSet::new();
        let uses = self.uses(edge);
        !uses.is_empty()
            && uses.iter().all(|at| {
                self.ir
                    .geometry
                    .coedges
                    .get(*at)
                    .and_then(|coedge| self.face(coedge))
                    .is_some_and(|face| faces.insert(face.id.as_str()))
            })
    }
}

fn positions<'a>(ids: impl Iterator<Item = &'a str>) -> BTreeMap<&'a str, usize> {
    ids.enumerate().map(|(at, id)| (id, at)).collect()
}

fn short_key(id: &str) -> &str {
    id.rsplit_once('#').map_or(id, |(_, key)| key)
}

fn keys<'a>(ids: impl Iterator<Item = &'a str>) -> BTreeMap<&'a str, usize> {
    let mut keys = BTreeMap::new();
    for id in ids {
        *keys.entry(short_key(id)).or_default() += 1;
    }
    keys
}

/// An edge's vertex positions and the distance within which a copy meets them: cadmpeg's own
/// allowance for binding a carrier to topology, never a wider one.
#[derive(Clone, Copy)]
struct Ends {
    start: Point3,
    end: Point3,
    allowance: f64,
}

impl Ends {
    fn of(lookup: &Lookup<'_>, edge: &Edge, curve: Option<&CurveId>) -> Option<Self> {
        let ends = edge.ends.as_ref()?;
        let &(start, start_tolerance) = lookup.index.vertex_position(ends.start.as_str())?;
        let &(end, end_tolerance) = lookup.index.vertex_position(ends.end.as_str())?;
        let fit = curve
            .and_then(|curve| {
                lookup
                    .index
                    .procedural_curves_for_curve(curve.as_str(), StandardIndex)
            })
            .and_then(|curves| curves.first().copied())
            .and_then(|curve| curve.cache_fit_tolerance())
            .map(|fit| fit.get());
        let allowance = binding_allowance(
            lookup.ir.tolerances.linear,
            &[
                edge.tolerance.map(|tolerance| tolerance.get()),
                start_tolerance,
                end_tolerance,
                fit,
            ],
        );
        Some(Self {
            start,
            end,
            allowance,
        })
    }

    fn miss(&self, [first, last]: [Point3; 2]) -> f64 {
        worse(first.distance(self.start), last.distance(self.end))
    }

    fn miss_reversed(&self, [first, last]: [Point3; 2]) -> f64 {
        worse(first.distance(self.end), last.distance(self.start))
    }

    fn meets(&self, miss: f64) -> bool {
        miss.is_finite() && miss <= self.allowance
    }
}

/// The larger of two distances; a distance that is not a number stays one.
fn worse(first: f64, second: f64) -> f64 {
    if first.is_nan() || second.is_nan() {
        f64::NAN
    } else {
        first.max(second)
    }
}

fn curve_point(
    ctx: &DecodeContext<'_>,
    index: &ModelIndex<'_>,
    curve: &CurveId,
    parameter: f64,
) -> Option<Point3> {
    model_curve_point_by_id(EvaluationAdmission::Decode(ctx), index, curve, parameter)
        .ok()
        .map(|point| point.get())
}

fn curve_at(
    ctx: &DecodeContext<'_>,
    index: &ModelIndex<'_>,
    curve: &CurveId,
    [first, last]: [f64; 2],
) -> Option<[Point3; 2]> {
    Some([
        curve_point(ctx, index, curve, first)?,
        curve_point(ctx, index, curve, last)?,
    ])
}

/// The interval a curve states for itself, as cadmpeg's direction check reads it.
fn own_domain(curve: &Curve) -> Option<[f64; 2]> {
    if let Some(range) = curve.parameter_range {
        return Some(range.endpoints());
    }
    match curve.geometry.solved() {
        Some(SolvedCurveGeometry::Nurbs(nurbs)) if !nurbs.periodic() => {
            nurbs_curve_parameter_domain(nurbs).map(|domain| domain.endpoints())
        }
        _ => None,
    }
}

/// The intervals of the edge's 3D curve that may run from its start vertex to its end vertex.
/// [`along_edge`] tells whether one does.
fn curve_intervals(ctx: &DecodeContext<'_>, lookup: &Lookup<'_>, edge: &Edge) -> Vec<[f64; 2]> {
    if let Some(range) = edge.param_range() {
        return vec![range.get()];
    }
    let found = || {
        let id = edge.curve()?;
        let ends = Ends::of(lookup, edge, Some(id))?;
        let curve = lookup.index.curves(id.as_str(), StandardIndex)?;
        let domain = own_domain(curve);
        let mut intervals: Vec<[f64; 2]> = domain.into_iter().collect();
        // An edge without a range uses the part of the curve between its vertices.
        let seed = domain.map_or(0.0, |[first, last]| f64::midpoint(first, last));
        let at = |point| {
            model_curve_parameter_near_point_in_index_with_tolerance(
                ctx,
                &lookup.index,
                id,
                point,
                seed,
                ends.allowance,
            )
            .ok()
            .flatten()
            .map(|parameter| parameter.get())
        };
        if let (Some(start), Some(end)) = (at(ends.start), at(ends.end)) {
            // Two points of a circle or ellipse bound an arc either way around it.
            let turns: &[f64] = match curve.geometry.solved() {
                Some(SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_)) => {
                    &[0.0, std::f64::consts::TAU, -std::f64::consts::TAU]
                }
                _ => &[0.0],
            };
            // An interval of no length would prove only its one point.
            intervals.extend(
                turns
                    .iter()
                    .map(|turn| [start, end + turn])
                    .filter(|[start, end]| (end - start).abs() > f64::EPSILON),
            );
        }
        Some(intervals)
    };
    found().unwrap_or_default()
}

/// The points of one copy of an edge at equal fractions of `interval`, ordered from the edge's
/// start vertex to its end vertex; nothing when the copy does not run between them.
fn along_edge(
    ends: &Ends,
    [mut from, mut to]: [f64; 2],
    point: impl Fn(f64) -> Option<Point3>,
) -> Option<Vec<Point3>> {
    let at = [point(from)?, point(to)?];
    if !ends.meets(ends.miss(at)) {
        if !ends.meets(ends.miss_reversed(at)) {
            return None;
        }
        std::mem::swap(&mut from, &mut to);
    }
    (0..=AGREEMENT_STEPS)
        .map(|step| {
            let fraction = f64::from(step) / f64::from(AGREEMENT_STEPS);
            point(from * (1.0 - fraction) + to * fraction)
        })
        .collect()
}

/// The one curve a face holds for an edge, along the edge.
fn face_curve_along(
    ctx: &DecodeContext<'_>,
    lookup: &Lookup<'_>,
    ends: &Ends,
    coedge: &Coedge,
) -> Option<Vec<Point3>> {
    let [used] = coedge.pcurves.as_slice() else {
        return None;
    };
    let surface = &lookup.face(coedge)?.surface;
    let pcurve = lookup.index.pcurves(used.pcurve.as_str(), StandardIndex)?;
    let range = used
        .parameter_range
        .map(|range| range.endpoints())
        .or_else(|| pcurve_extremes(ctx, pcurve))?;
    along_edge(ends, range, |parameter| {
        on_surface(ctx, &lookup.index, surface, &pcurve.geometry, parameter)
    })
}

/// Whether two copies, each along the edge, stay together all the way.
fn agree(ends: &Ends, first: &[Point3], second: &[Point3]) -> bool {
    first
        .iter()
        .zip(second)
        .all(|(first, second)| ends.meets(first.distance(*second)))
}

/// Whether the points of a kept copy, from the edge's start to its end, lie on the 3D curve within
/// `interval` and never run back along it. The two may run at any pace.
fn runs_along(
    ctx: &DecodeContext<'_>,
    lookup: &Lookup<'_>,
    ends: &Ends,
    curve: &CurveId,
    [from, to]: [f64; 2],
    points: &[Point3],
) -> bool {
    let turn = match lookup
        .index
        .curves(curve.as_str(), StandardIndex)
        .and_then(|curve| curve.geometry.solved())
    {
        Some(SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_)) => {
            Some(std::f64::consts::TAU)
        }
        _ => None,
    };
    let way = if to < from { -1.0 } else { 1.0 };
    let length = (to - from).abs();
    let mut travelled = 0.0_f64;
    let mut seed = from;
    points.iter().all(|&point| {
        let Some(found) = model_curve_parameter_near_point_in_index_with_tolerance(
            ctx,
            &lookup.index,
            curve,
            point,
            seed,
            ends.allowance,
        )
        .ok()
        .flatten() else {
            return false;
        };
        seed = found.get();
        let mut along = (seed - from) * way;
        if let Some(turn) = turn {
            along -= turn * ((along - travelled) / turn).round();
        }
        if along > travelled {
            travelled = along.min(length);
        }
        // Past the interval or behind the last point, the curve is read where it got to, so only
        // a step within the tolerance passes.
        curve_point(ctx, &lookup.index, curve, from + way * travelled)
            .is_some_and(|near| ends.meets(near.distance(point)))
    })
}

/// Whether `point` is shown to lie on the surface. A surface whose nearest point cannot be found
/// shows nothing.
fn lies_on(
    ctx: &DecodeContext<'_>,
    lookup: &Lookup<'_>,
    ends: &Ends,
    surface: &SurfaceId,
    point: Point3,
) -> bool {
    let near = || {
        let geometry = &lookup
            .index
            .surfaces(surface.as_str(), StandardIndex)?
            .geometry;
        let uv = match geometry.solved() {
            Some(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                nurbs_surface_parameter_within_tolerance(ctx, nurbs, point, None, ends.allowance)
                    .ok()
                    .flatten()?
            }
            _ => analytic_surface_parameters(geometry, point)?,
        }
        .get();
        model_surface_point_by_id(
            EvaluationAdmission::Decode(ctx),
            &lookup.index,
            surface,
            uv.u,
            uv.v,
        )
        .ok()
        .map(|near| near.get())
    };
    near().is_some_and(|near| ends.meets(near.distance(point)))
}

/// Whether the edge's 3D curve is shown to be right where `dropped` copies are not: all along the
/// edge it runs between the vertices, lies on every face of the edge, and agrees with every copy
/// that stays.
fn curve_is_proven(
    ctx: &DecodeContext<'_>,
    lookup: &Lookup<'_>,
    edge: &Edge,
    dropped: &BTreeSet<Wrong>,
) -> bool {
    let Some(id) = edge.curve() else {
        return false;
    };
    let Some(ends) = Ends::of(lookup, edge, Some(id)) else {
        return false;
    };
    let proven = |interval: [f64; 2], along: &[Point3], at: usize| -> Option<bool> {
        let coedge = lookup.ir.geometry.coedges.get(at)?;
        let surface = &lookup.face(coedge)?.surface;
        if !along
            .iter()
            .all(|point| lies_on(ctx, lookup, &ends, surface, *point))
        {
            return Some(false);
        }
        if !coedge.pcurves.is_empty() && !dropped.contains(&Wrong::FaceCurve(at)) {
            let kept = face_curve_along(ctx, lookup, &ends, coedge)?;
            if !runs_along(ctx, lookup, &ends, id, interval, &kept) {
                return Some(false);
            }
        }
        if let Some(own) = &coedge.use_curve {
            if !dropped.contains(&Wrong::UseCurve(at)) {
                let range = own.parameter_range.endpoints();
                let kept = along_edge(&ends, range, |parameter| {
                    curve_point(ctx, &lookup.index, &own.curve, parameter)
                })?;
                if !runs_along(ctx, lookup, &ends, id, interval, &kept) {
                    return Some(false);
                }
            }
        }
        Some(true)
    };
    curve_intervals(ctx, lookup, edge)
        .into_iter()
        .any(|interval| {
            let along = along_edge(&ends, interval, |parameter| {
                curve_point(ctx, &lookup.index, id, parameter)
            });
            along.is_some_and(|along| {
                lookup
                    .uses(edge)
                    .iter()
                    .all(|at| proven(interval, &along, *at) == Some(true))
            })
        })
}

/// A finite distance, or none when it could not be measured.
fn measured(miss: f64) -> Option<f64> {
    miss.is_finite().then_some(miss)
}

/// How far the 3D curve is from the vertices, over the edge's range.
fn curve_miss(ctx: &DecodeContext<'_>, lookup: &Lookup<'_>, edge: &Edge) -> Option<f64> {
    let id = edge.curve()?;
    let ends = Ends::of(lookup, edge, None)?;
    let at = curve_at(ctx, &lookup.index, id, edge.param_range()?.get())?;
    measured(ends.miss(at))
}

fn use_curve_miss(
    ctx: &DecodeContext<'_>,
    lookup: &Lookup<'_>,
    edge: &Edge,
    coedge: &Coedge,
) -> Option<f64> {
    let own = coedge.use_curve.as_ref()?;
    let ends = Ends::of(lookup, edge, None)?;
    let range = own.parameter_range.endpoints();
    let at = curve_at(ctx, &lookup.index, &own.curve, range)?;
    measured(match coedge.sense {
        Sense::Forward => ends.miss(at),
        Sense::Reversed => ends.miss_reversed(at),
    })
}

fn on_surface(
    ctx: &DecodeContext<'_>,
    index: &ModelIndex<'_>,
    surface: &SurfaceId,
    pcurve: &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
    parameter: f64,
) -> Option<Point3> {
    let uv = pcurve_uv(ctx, pcurve, parameter).ok()?.get();
    model_surface_point_by_id(EvaluationAdmission::Decode(ctx), index, surface, uv.u, uv.v)
        .ok()
        .map(|point| point.get())
}

/// How far the curve on a face is from the vertices: the closest of the intervals the file
/// states for it, as the check measures it.
fn face_curve_miss(
    ctx: &DecodeContext<'_>,
    lookup: &Lookup<'_>,
    edge: &Edge,
    coedge: &Coedge,
) -> Option<f64> {
    let surface = &lookup.face(coedge)?.surface;
    let ends = Ends::of(lookup, edge, None)?;
    let (first_use, last_use) = coedge.pcurves.first().zip(coedge.pcurves.last())?;
    let first = lookup
        .index
        .pcurves(first_use.pcurve.as_str(), StandardIndex)?;
    let last = lookup
        .index
        .pcurves(last_use.pcurve.as_str(), StandardIndex)?;
    let own = |stated: Option<[f64; 2]>, pcurve: &cadmpeg_ir::geometry::pcurve::Pcurve| {
        stated
            .or_else(|| pcurve.parameter_range().map(|range| range.get()))
            .or_else(|| pcurve.geometry.trim_range(ctx).ok().flatten())
    };
    let first_own = own(
        first_use.parameter_range.map(|range| range.endpoints()),
        first,
    );
    let mut ranges = Vec::new();
    if coedge.pcurves.len() == 1 {
        ranges.extend(first_own);
        ranges.extend(pcurve_extremes(ctx, first));
        if let Some([start, end]) = edge.param_range().map(|range| range.get()) {
            ranges.extend([[start, end], [-start, -end]]);
        }
        if !ranges.is_empty() {
            let domain = first.geometry.parameter_domain(ctx).ok().flatten();
            ranges.extend(domain.map(|domain| domain.endpoints()));
        }
    } else {
        let last_own = own(
            last_use.parameter_range.map(|range| range.endpoints()),
            last,
        );
        if let (Some([start, _]), Some([_, end])) = (first_own, last_own) {
            ranges.push([start, end]);
        }
    }
    ranges
        .into_iter()
        .filter_map(|[start, end]| {
            let at = [
                on_surface(ctx, &lookup.index, surface, &first.geometry, start)?,
                on_surface(ctx, &lookup.index, surface, &last.geometry, end)?,
            ];
            measured(ends.miss(at).min(ends.miss_reversed(at)))
        })
        .reduce(f64::min)
}

/// The interval a face curve's own record states, apart from its use by the edge.
fn pcurve_extremes(
    ctx: &DecodeContext<'_>,
    pcurve: &cadmpeg_ir::geometry::pcurve::Pcurve,
) -> Option<[f64; 2]> {
    match pcurve.parameter_range() {
        Some(range) => Some(range.get()),
        None => pcurve.geometry.trim_range(ctx).ok().flatten(),
    }
}

/// By how much the unreversed direction misses, when the reversed ends meet the vertices.
fn direction_miss(ctx: &DecodeContext<'_>, lookup: &Lookup<'_>, edge: &Edge) -> Option<f64> {
    let id = edge.curve()?;
    if edge.param_range().is_some() {
        return None;
    }
    let ends = Ends::of(lookup, edge, Some(id))?;
    let domain = own_domain(lookup.index.curves(id.as_str(), StandardIndex)?)?;
    let at = curve_at(ctx, &lookup.index, id, domain)?;
    ends.meets(ends.miss_reversed(at))
        .then(|| measured(ends.miss(at)))
        .flatten()
}

/// The repairs for one edge, or nothing when it is not clear which copy is wrong.
fn plan_edge(
    ctx: &DecodeContext<'_>,
    lookup: &Lookup<'_>,
    edge: &Edge,
    copies: &BTreeSet<Wrong>,
) -> Option<Vec<Fix>> {
    if edge.ends.is_none() || !lookup.uses_distinct_faces(edge) {
        return None;
    }
    let coedge = |at: usize| lookup.ir.geometry.coedges.get(at);
    if copies.contains(&Wrong::Curve) || copies.contains(&Wrong::Direction) {
        // The 3D curve or its direction is in doubt, so no other copy may be.
        if copies.len() != 1 {
            return None;
        }
        let copy = *copies.first()?;
        let miss = if copy == Wrong::Direction {
            Some(direction_miss(ctx, lookup, edge)?)
        } else {
            let [first, second] = lookup.uses(edge) else {
                return None;
            };
            // Each neighboring face must hold one curve for the edge. That both meet the
            // vertices and agree is proven by `rebuilt_from_faces`.
            if [first, second]
                .iter()
                .any(|at| coedge(**at).is_none_or(|coedge| coedge.pcurves.len() != 1))
            {
                return None;
            }
            curve_miss(ctx, lookup, edge)
        };
        return Some(vec![Fix { copy, miss }]);
    }
    if !curve_is_proven(ctx, lookup, edge, copies) {
        return None;
    }
    copies
        .iter()
        .map(|copy| {
            let miss = match *copy {
                Wrong::FaceCurve(at) => face_curve_miss(ctx, lookup, edge, coedge(at)?),
                Wrong::UseCurve(at) => use_curve_miss(ctx, lookup, edge, coedge(at)?),
                Wrong::Curve | Wrong::Direction => return None,
            };
            Some(Fix { copy: *copy, miss })
        })
        .collect()
}

fn free_curve(edge: &mut Edge) {
    edge.carrier = EdgeCarrier::Free;
}

/// The edges among `dropped` whose two face curves meet the vertices, agree with each other all
/// along the edge, and give the writers a curve again. Any other edge would leave the solid open
/// once written, however well it passes the check.
fn rebuilt_from_faces(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    dropped: &BTreeSet<usize>,
) -> Option<BTreeSet<usize>> {
    let mut trial = CadIr::empty();
    trial.tolerances = ir.tolerances;
    trial.geometry = ir.geometry.clone();
    for at in dropped {
        free_curve(trial.geometry.edges.get_mut(*at)?);
    }
    let recovery = recover_edge_curves(&trial, ctx).ok()?;
    let document = recovery.document.as_ref();
    let lookup = Lookup::new(document);
    let agrees = |edge: &Edge| -> Option<bool> {
        let [first, second] = lookup.uses(edge) else {
            return None;
        };
        let ends = Ends::of(&lookup, edge, None)?;
        let side = |at: usize| {
            let coedge = document.geometry.coedges.get(at)?;
            face_curve_along(ctx, &lookup, &ends, coedge)
        };
        Some(agree(&ends, &side(*first)?, &side(*second)?))
    };
    Some(
        dropped
            .iter()
            .copied()
            .filter(|at| {
                document.geometry.edges.get(*at).is_some_and(|edge| {
                    recovery.recovered_edges.contains(&edge.id) && agrees(edge) == Some(true)
                })
            })
            .collect(),
    )
}

/// Drop the planned copies, and the carriers nothing else uses then.
fn apply(ir: &mut CadIr, lookup: &Lookup<'_>, plan: &BTreeMap<usize, Vec<Fix>>) -> Option<()> {
    let mut unused = BTreeSet::new();
    for (at, fixes) in plan {
        for fix in fixes {
            match fix.copy {
                Wrong::FaceCurve(coedge) => {
                    let coedge = ir.geometry.coedges.get_mut(coedge)?;
                    unused.extend(coedge.pcurves.drain(..).map(|used| used.pcurve.to_string()));
                }
                Wrong::UseCurve(coedge) => {
                    let own = ir.geometry.coedges.get_mut(coedge)?.use_curve.take()?;
                    unused.insert(own.curve.to_string());
                }
                Wrong::Curve => {
                    let edge = ir.geometry.edges.get_mut(*at)?;
                    unused.insert(edge.curve()?.to_string());
                    free_curve(edge);
                }
                Wrong::Direction => {
                    // Swapping the ends and every use's sense leaves each loop's traversal,
                    // and the curve itself, as they were.
                    let edge = ir.geometry.edges.get_mut(*at)?;
                    let ends = edge.ends.take()?;
                    edge.ends = Some(EdgeEnds::new(ends.end, ends.start));
                    for coedge in lookup.uses(edge) {
                        let coedge = ir.geometry.coedges.get_mut(*coedge)?;
                        coedge.sense = match coedge.sense {
                            Sense::Forward => Sense::Reversed,
                            Sense::Reversed => Sense::Forward,
                        };
                    }
                }
            }
        }
    }
    drop_unused_carriers(ir, unused)
}

/// Remove the dropped carriers that no other record names; cadmpeg refuses a carrier nothing
/// reaches. A curve's own construction goes with it.
fn drop_unused_carriers(ir: &mut CadIr, mut unused: BTreeSet<String>) -> Option<()> {
    let constructions: Vec<String> = ir
        .geometry
        .curves
        .iter()
        .filter(|curve| unused.contains(curve.id.as_str()))
        .filter_map(|curve| curve.geometry.procedural_construction())
        .map(ToString::to_string)
        .collect();
    unused.extend(constructions);
    if unused.is_empty() {
        return Some(());
    }
    let namers = crate::ir_retain::namers(&ir.geometry, &unused)?;
    // Keep what a kept record names, until nothing changes.
    loop {
        let kept: Vec<String> = unused
            .iter()
            .filter(|id| {
                namers
                    .get(*id)
                    .is_some_and(|by| by.iter().any(|namer| !unused.contains(namer)))
            })
            .cloned()
            .collect();
        if kept.is_empty() {
            break;
        }
        for id in kept {
            unused.remove(&id);
        }
    }
    crate::ir_retain::retain_geometry(&mut ir.geometry, &|id| !unused.contains(id));
    Some(())
}

/// Whether `body` is one closed solid: a solid body of one region, every part of it stated,
/// whose faces share each edge, running it once each way. cadmpeg's check only warns of two uses
/// that run the same way.
fn is_closed_solid(index: &ModelIndex<'_>, body: &str) -> bool {
    let closed = || {
        let body = index.bodies(body, StandardIndex)?;
        if body.kind != BodyKind::Solid {
            return None;
        }
        let children = index.child_lists();
        let [region] = children.complete_body_regions(&body.id)? else {
            return None;
        };
        let shells = children.complete_shells(region)?;
        let mut faces = BTreeSet::new();
        for shell in shells {
            let of_shell = children.complete_shell_faces(shell)?;
            if of_shell.is_empty() {
                return None;
            }
            faces.extend(of_shell.iter().map(|face| face.id.as_str()));
        }
        if faces.is_empty() {
            return None;
        }
        // Each edge's uses along it less its uses against it.
        let mut uses: BTreeMap<&str, i64> = BTreeMap::new();
        for coedge in &index.ir().geometry.coedges {
            let boundary = index.loops(coedge.owner_loop.as_str(), StandardIndex)?;
            if faces.contains(boundary.face.as_str()) {
                *uses.entry(coedge.edge.as_str()).or_default() += match coedge.sense {
                    Sense::Forward => 1,
                    Sense::Reversed => -1,
                };
            }
        }
        Some(uses.iter().all(|(edge, balance)| {
            *balance == 0
                || index
                    .edges(edge, StandardIndex)
                    .is_some_and(|edge| is_point(index, edge))
        }))
    };
    closed() == Some(true)
}

/// An edge drawn at a surface's pole, which one face uses alone.
fn is_point(index: &ModelIndex<'_>, edge: &Edge) -> bool {
    match edge.curve() {
        Some(curve) => index
            .curves(curve.as_str(), StandardIndex)
            .is_some_and(|curve| {
                matches!(
                    curve.geometry.solved(),
                    Some(SolvedCurveGeometry::Degenerate(_))
                )
            }),
        None => edge
            .ends
            .as_ref()
            .is_some_and(|ends| ends.start == ends.end),
    }
}

/// Whether every volume the file states for a repaired body was measured and matches.
fn volumes_match(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    measures: &[DeclaredMeasure],
    bodies: &BTreeSet<String>,
) -> bool {
    let stated: Vec<DeclaredMeasure> = measures
        .iter()
        .filter(|measure| matches!(measure.quantity, DeclaredQuantity::Volume { .. }))
        .filter(|measure| match &measure.target {
            DeclaredTarget::Bodies { bodies: named } => {
                named.iter().any(|body| bodies.contains(body.as_str()))
            }
            DeclaredTarget::Definition { definition } => ir
                .model
                .product_definitions
                .iter()
                .find(|row| row.id == *definition)
                .is_none_or(|row| row.bodies.iter().any(|body| bodies.contains(body.as_str()))),
            // The volume of an earlier step says nothing about the finished shape.
            DeclaredTarget::State(_) => false,
            DeclaredTarget::Unresolved => true,
        })
        .cloned()
        .collect();
    if stated.is_empty() {
        return true;
    }
    // Measure what the writers write: an edge whose 3D curve was dropped gets its curve from the
    // two faces.
    let Ok(recovery) = recover_edge_curves(ir, ctx) else {
        return false;
    };
    let mut written = recovery.document.into_owned();
    written.model.declared_measures = stated;
    // A finding is a volume that differs or could not be compared.
    cadmpeg_measure::declared_findings(ctx, &written, cadmpeg_measure::MeasureOptions::default())
        .is_ok_and(|findings| findings.is_empty())
}

/// Drop the wrong copies `findings` name where the other copies prove them wrong, leave out the
/// bodies that cannot be repaired when others can, and check the result once in full. Nothing is
/// returned, and `ir` is as it was, unless that check passes and each repaired body is still one
/// closed solid. `measures` are the quantities the file states, which a geometry-only `ir` no
/// longer holds.
pub(crate) fn repair(
    ir: &CadIr,
    findings: &[Finding],
    measures: &[DeclaredMeasure],
    policy: &DecodePolicy,
    input_bytes: u64,
) -> Option<Repaired> {
    let errors: Vec<&Finding> = findings
        .iter()
        .filter(|finding| finding.severity >= CadmpegSeverity::Error)
        .collect();
    let lookup = Lookup::new(ir);
    let mut copies: BTreeMap<usize, BTreeSet<Wrong>> = BTreeMap::new();
    let mut others = Vec::new();
    for finding in &errors {
        match named_copy(finding, &lookup) {
            Some((edge, copy)) => {
                copies.entry(edge).or_default().insert(copy);
            }
            None => others.push(finding.entity.as_deref()?),
        }
    }
    if copies.is_empty() {
        return None;
    }
    let several = ir.geometry.bodies.len() > 1;
    if !several && !others.is_empty() {
        return None;
    }
    let owners = if several {
        crate::decode::body_owners(ir)?
    } else {
        BTreeMap::new()
    };
    let bodies_of = |id: &str| -> Option<BTreeSet<String>> {
        if several {
            owners.get(id).cloned()
        } else {
            let body = ir.geometry.bodies.first()?;
            Some(BTreeSet::from([body.id.to_string()]))
        }
    };
    let edge_bodies = |at: usize| bodies_of(ir.geometry.edges.get(at)?.id.as_str());
    let mut failed = BTreeSet::new();
    for id in others {
        failed.extend(bodies_of(id)?);
    }

    let arena = DecodeArena::new();
    let ctx = DecodeContext::for_loaded_input(&arena, policy, input_bytes).ok()?;
    let mut plan = BTreeMap::new();
    for (at, copies) in &copies {
        match plan_edge(&ctx, &lookup, ir.geometry.edges.get(*at)?, copies) {
            Some(fixes) => {
                plan.insert(*at, fixes);
            }
            None if several => failed.extend(edge_bodies(*at)?),
            None => return None,
        }
    }
    let without_curve: BTreeSet<usize> = plan
        .iter()
        .filter(|(_, fixes)| fixes.iter().any(|fix| fix.copy == Wrong::Curve))
        .map(|(at, _)| *at)
        .collect();
    if !without_curve.is_empty() {
        let rebuilt = rebuilt_from_faces(&ctx, ir, &without_curve)?;
        for at in without_curve.difference(&rebuilt) {
            if !several {
                return None;
            }
            failed.extend(edge_bodies(*at)?);
        }
    }
    ctx.finish_session().ok()?;

    // Dropping a copy never closes a body, so one that is not a closed solid now is not repaired.
    let mut planned = BTreeSet::new();
    for at in plan.keys() {
        planned.extend(edge_bodies(*at)?);
    }
    for body in planned {
        if !is_closed_solid(&lookup.index, &body) {
            if !several {
                return None;
            }
            failed.insert(body);
        }
    }
    // A body with one failure left is left out whole, so its edges need no repair. A repair the
    // full check or a stated volume refuses adds its body, and the others are checked again.
    let (candidate, validation) = loop {
        plan.retain(|at, _| edge_bodies(*at).is_some_and(|bodies| bodies.is_disjoint(&failed)));
        let repaired: BTreeSet<String> = plan
            .keys()
            .filter_map(|at| edge_bodies(*at))
            .flatten()
            .collect();
        if repaired.is_empty() {
            return None;
        }
        let mut candidate = ir.clone();
        apply(&mut candidate, &lookup, &plan)?;
        if !failed.is_empty() {
            crate::decode::omit_bodies(&mut candidate, &owners, &failed);
        }
        let arena = DecodeArena::new();
        let ctx = DecodeContext::for_loaded_input(&arena, policy, input_bytes).ok()?;
        let validation = validate_neutral_for_decode(&ctx, &candidate).ok()?;
        let mut wrong = BTreeSet::new();
        if !validation.is_ok() {
            for finding in &validation.findings {
                if finding.severity >= CadmpegSeverity::Error {
                    wrong.extend(bodies_of(finding.entity.as_deref()?)?);
                }
            }
            if wrong.is_empty() {
                return None;
            }
        } else if !volumes_match(&ctx, &candidate, measures, &repaired) {
            wrong = repaired
                .iter()
                .filter(|body| {
                    let body = BTreeSet::from([(*body).clone()]);
                    !volumes_match(&ctx, &candidate, measures, &body)
                })
                .cloned()
                .collect();
            if wrong.is_empty() {
                return None;
            }
        }
        ctx.finish_session().ok()?;
        if wrong.is_empty() {
            break (candidate, validation);
        }
        if !several || !wrong.is_subset(&repaired) {
            return None;
        }
        failed.extend(wrong);
    };
    let mut left_out = FailedBodies::new();
    if !failed.is_empty() {
        for finding in &errors {
            for body in bodies_of(finding.entity.as_deref()?)? {
                if failed.contains(&body) {
                    left_out
                        .entry(body)
                        .or_default()
                        .insert(finding.check.to_string());
                }
            }
        }
    }
    let edges = plan
        .iter()
        .map(|(at, fixes)| edge_line(&lookup, *at, fixes))
        .collect::<Option<Vec<_>>>()?;
    Some(Repaired {
        ir: candidate,
        validation,
        left_out,
        edges,
    })
}

/// `edge 12` from an identity like `nx:brep:edge#12`, or the whole identity where another
/// record of the kind has the same key.
fn short_name(kind: &str, id: &str, keys: &BTreeMap<&str, usize>) -> String {
    let key = short_key(id);
    if keys.get(key) == Some(&1) {
        format!("{kind} {key}")
    } else {
        format!("{kind} {id}")
    }
}

fn distance_text(miss: Option<f64>) -> String {
    match miss {
        None => "by a distance that could not be measured".to_owned(),
        Some(miss) if miss < 0.001 => "by less than 0.001 mm".to_owned(),
        Some(miss) => {
            let text = format!("{miss:.3}");
            format!("by {} mm", text.trim_end_matches('0').trim_end_matches('.'))
        }
    }
}

fn edge_line(lookup: &Lookup<'_>, at: usize, fixes: &[Fix]) -> Option<EdgeLine> {
    let geometry = &lookup.ir.geometry;
    let edge = geometry.edges.get(at)?;
    let face = |at: usize| {
        let face = lookup.face(geometry.coedges.get(at)?)?;
        Some(short_name("face", face.id.as_str(), &lookup.face_keys))
    };
    let parts = fixes
        .iter()
        .map(|fix| {
            let miss = distance_text(fix.miss);
            Some(match fix.copy {
                Wrong::FaceCurve(at) => format!(
                    "its curve on {} missed the edge's ends {miss} and was dropped; the edge's 3D curve is used (check {FACE_CURVE_MISSES})",
                    face(at)?
                ),
                Wrong::UseCurve(at) => format!(
                    "its use curve on {} missed the edge's ends {miss} and was dropped; the edge's 3D curve is used (check {USE_CURVE_MISSES})",
                    face(at)?
                ),
                Wrong::Curve => {
                    let [first, second] = lookup.uses(edge) else {
                        return None;
                    };
                    format!(
                        "its 3D curve missed the edge's ends {miss} and was dropped; its curves on {} and {} are used (check {CURVE_MISSES})",
                        face(*first)?,
                        face(*second)?
                    )
                }
                Wrong::Direction => format!(
                    "its direction ran against its 3D curve and missed the edge's ends {miss}; the direction was reversed and no curve was dropped (check {RUNS_AGAINST})"
                ),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(EdgeLine {
        subject: short_name("edge", edge.id.as_str(), &lookup.edge_keys),
        detail: parts.join("; "),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests;
