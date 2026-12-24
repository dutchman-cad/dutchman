//! Which rebuilt edge an open input edge is.
//!
//! [`locate`] goes by position: the edge through the input's midpoint, or the pieces that
//! together are the input, with its ends, length, kind and direction. Where several rebuilt
//! edges pass through that point, [`resolve`] looks at each body on its own and takes the one
//! edge that agrees with everything the source states: the body it belongs to, or, where that is
//! not known, the planes and cylinders of its two faces. Where the rebuilt body holds as one
//! edge what the source splits, [`joined`] matches the selected edges that run on into each
//! other together. Anything else is refused with the case it was.

use std::collections::{BTreeSet, VecDeque};

use super::curve;
use super::{
    add, circle_through, closest_on, cross, distance, dot, measured_arc_length, measured_open_arc,
    measured_open_arc_point, named_edge_faces, near, nearest, on_segment, on_segment_tolerant,
    open_arc_chain, parallel, rebuilt_length, same, same_length, scale, stored_ends_fit, straight,
    straight_chain, sub, unit, Circle, Input, Pending, Segment, INPUT, INPUT_ENDS, INPUT_KIND,
    INPUT_LENGTH, INPUT_MANY, INPUT_NONE, INPUT_TANGENT, NEAR, TOLERANCE, V3,
};
use crate::verify::{ReplayedCircle, ReplayedEdge, ReplayedFace};

/// A rebuilt body: its name and its edges.
pub(super) type Body = (String, Vec<ReplayedEdge>);

const REPEATED: &str = "its input edge selection repeats a rebuilt edge";
const REPEATED_PATH: &str = "its rebuilt edge path exceeds the blend limit or repeats an edge";

const PAST: &str = "it runs on past the source's edge, which is only part of it";
const PART: &str = "it is only part of the source's edge";
/// The end of the refusal that the replayed faces may still settle ([`super::wants_faces`]).
pub(super) const WHICH_BODY: &str = "several rebuilt bodies touch there, and what the source states about the edge's body and faces does not say which of them it is on";
const SAME_BODY: &str = "one rebuilt body has several edges there that cannot be told apart";
const NO_FIT: &str = "none of them has the ends, the length and the curve of the source's edge";
const NO_OWNER: &str = "the body the source has the edge on is not one of the rebuilt bodies";
const OWNER_OTHER: &str =
    "the body the source has the edge on has no edge there with its ends, length and curve";
const OTHER_FACES: &str = "the one with its ends joins other faces than the source's edge";
const UNMEASURED: &str = "one of them is a curve whose circle could not be measured";

/// The rebuilt edges an input edge is, each with the point that picks it.
pub(super) struct Found {
    pub(super) picks: Vec<(usize, usize, V3)>,
    /// Why the blend is refused when one of them is taken already.
    pub(super) repeated: &'static str,
}

impl Found {
    fn one(body: usize, edge: usize, point: V3) -> Self {
        Self {
            picks: vec![(body, edge, point)],
            repeated: REPEATED,
        }
    }

    /// The same picks, found on the one body with index `body`.
    fn on(mut self, body: usize) -> Self {
        for pick in &mut self.picks {
            pick.0 = body;
        }
        self
    }
}

/// The rebuilt edges the open input edge `at` of `pending` is, and the input edges they answer:
/// `at` alone, or every selected edge that runs on into it when they are matched together.
/// `done` are the input edges answered already.
pub(super) fn find(
    pending: &Pending,
    at: usize,
    done: &BTreeSet<usize>,
    bodies: &[Body],
    faces: &[Vec<ReplayedFace>],
) -> Result<(Found, Vec<usize>), String> {
    let input = pending.edges.get(at).ok_or(INPUT)?;
    match settle(pending, input, bodies, faces) {
        Ok(found) => Ok((found, vec![at])),
        Err(why) => joined(pending, at, done, bodies, faces).ok_or(why),
    }
}

/// [`locate`], with several rebuilt edges at one place told apart by [`resolve`].
fn settle(
    pending: &Pending,
    input: &Input,
    bodies: &[Body],
    faces: &[Vec<ReplayedFace>],
) -> Result<Found, String> {
    match locate(pending, input, bodies) {
        Err(why) if why == INPUT_MANY => resolve(pending, input, bodies, faces),
        located => located,
    }
}

/// The rebuilt edges of `bodies` that are `input`, by position alone. Exactly [`INPUT_MANY`]
/// when several pass through one place.
fn locate(pending: &Pending, input: &Input, bodies: &[Body]) -> Result<Found, String> {
    if let Some(curve) = &input.curve {
        let (b, e) = curve::select(input, curve, bodies)?;
        return Ok(Found::one(b, e, input.point));
    }
    if !pending.path && !pending.trimmed && pending.unequal.is_none() {
        let chain = if input.straight {
            straight_chain(input, bodies)?
        } else {
            open_arc_chain(input, bodies)?
        };
        if let Some(chain) = chain {
            let picks = chain
                .into_iter()
                .map(|(b, e)| {
                    let edge = bodies
                        .get(b)
                        .and_then(|(_, edges)| edges.get(e))
                        .ok_or(INPUT)?;
                    let hits = bodies
                        .iter()
                        .flat_map(|(_, edges)| edges)
                        .filter(|other| {
                            if straight(other) {
                                on_segment(edge.mid, (other.start, other.end))
                            } else {
                                near(edge.mid, other.mid)
                                    || (!input.straight && measured_open_arc_point(edge.mid, other))
                            }
                        })
                        .count();
                    if hits != 1 {
                        return Err(INPUT_MANY.to_owned());
                    }
                    Ok((b, e, edge.mid))
                })
                .collect::<Result<Vec<_>, String>>()?;
            return Ok(Found {
                picks,
                repeated: if input.straight {
                    REPEATED_PATH
                } else {
                    INPUT_MANY
                },
            });
        }
    }
    let mut on = bodies.iter().enumerate().flat_map(|(b, (_, edges))| {
        edges
            .iter()
            .enumerate()
            .filter(|(_, edge)| passes(input, edge))
            .map(move |(e, edge)| (b, e, edge))
    });
    let Some((b, e, edge)) = on.next() else {
        return Err(missing(input, bodies));
    };
    if on.next().is_some() {
        return Err(INPUT_MANY.to_owned());
    }
    agrees(pending, input, edge)?;
    Ok(Found::one(b, e, pick(input, edge)))
}

/// Whether the rebuilt `edge` passes through the middle of `input`.
fn passes(input: &Input, edge: &ReplayedEdge) -> bool {
    if straight(edge) {
        on_segment(input.point, (edge.start, edge.end))
    } else {
        near(input.point, edge.mid) || measured_open_arc(input, edge)
    }
}

/// The point that picks the rebuilt `edge` for `input`.
fn pick(input: &Input, edge: &ReplayedEdge) -> V3 {
    if measured_open_arc(input, edge) {
        edge.mid
    } else {
        input.point
    }
}

/// Whether a rebuilt `edge` through the middle of `input` has its kind, ends, length and
/// direction. The error says what differs.
fn agrees(pending: &Pending, input: &Input, edge: &ReplayedEdge) -> Result<(), String> {
    // A straight edge an earlier group shortened still runs along the input edge, inside it.
    let shortened = pending.trimmed
        && input.straight
        && straight(edge)
        && on_segment(edge.start, input.ends)
        && on_segment(edge.end, input.ends);
    if !shortened {
        if straight(edge) != input.straight {
            return Err(INPUT_KIND.to_owned());
        }
        let slack = if same(input.ends, (edge.start, edge.end)) {
            0.0
        } else if !pending.path && stored_ends_fit(input, edge) {
            input.slack
        } else {
            return Err(other_ends(input, edge));
        };
        // A curved sweep path needs its exact measured arc; other edges use the rebuilt
        // length check, which allows a curve's displayed polyline.
        let fits = if pending.path && !input.straight {
            let measured = measured_arc_length(edge).ok_or(
                "its curved input path edge has no proven rebuilt circular arc measurement yet",
            )?;
            same_length(measured, input.length)
        } else {
            rebuilt_length(edge, input, slack)
        };
        if !fits {
            return Err(INPUT_LENGTH.to_owned());
        }
    }
    if input.straight && !parallel(sub(edge.end, edge.start), input.tangent) {
        return Err(INPUT_TANGENT.to_owned());
    }
    Ok(())
}

/// Why a rebuilt `edge` with other ends than `input` is not it: the rebuilt body holds as one
/// edge what the source splits, or splits what the source holds as one.
fn other_ends(input: &Input, edge: &ReplayedEdge) -> String {
    let within = |point: V3, edge: &ReplayedEdge| {
        near(point, edge.start)
            || near(point, edge.end)
            || if straight(edge) {
                on_segment_tolerant(point, (edge.start, edge.end))
            } else {
                measured_open_arc_point(point, edge)
            }
    };
    let (start, end) = input.ends;
    if within(start, edge) && within(end, edge) {
        return format!("{INPUT_ENDS}; {PAST}");
    }
    let inside = if input.straight {
        [edge.start, edge.end]
            .into_iter()
            .all(|point| on_segment_tolerant(point, input.ends))
    } else {
        arc(input).is_some_and(|(_, source)| {
            [edge.start, edge.end]
                .into_iter()
                .all(|point| within(point, &source))
        })
    };
    if inside {
        format!("{INPUT_ENDS}; {PART}")
    } else {
        INPUT_ENDS.to_owned()
    }
}

/// Why no rebuilt edge of `bodies` has the middle of `input`.
fn missing(input: &Input, bodies: &[Body]) -> String {
    // A rebuilt arc through it has its own middle elsewhere when its ends differ.
    let through = bodies
        .iter()
        .flat_map(|(_, edges)| edges)
        .find(|edge| {
            !input.straight && !straight(edge) && measured_open_arc_point(input.point, edge)
        });
    if let Some(edge) = through {
        return if same(input.ends, (edge.start, edge.end)) {
            INPUT_LENGTH.to_owned()
        } else {
            other_ends(input, edge)
        };
    }
    match nearest(input.point, bodies) {
        Some(far) if far > NEAR => format!(
            "{INPUT_NONE}; the nearest rebuilt edge is {far:.1} mm away, so the body \
             SolidCraft rebuilds before it differs from the source there"
        ),
        Some(far) => format!(
            "{INPUT_NONE}; the nearest rebuilt edge is {far:.1e} mm away, outside the \
             {TOLERANCE:e} mm tolerance"
        ),
        None => format!("{INPUT_NONE}; the rebuilt history has no edges"),
    }
}

/// The one body's edges that are `input`, where several rebuilt edges pass through its middle.
/// The edge must be on the source's own body where that is known. Otherwise exactly one body
/// may hold it, by its curve or, where bodies touch along it, by the faces it joins.
fn resolve(
    pending: &Pending,
    input: &Input,
    bodies: &[Body],
    faces: &[Vec<ReplayedFace>],
) -> Result<Found, String> {
    let refuse = |why: &str| format!("{INPUT_MANY}; {why}");
    if let Some(owner) = &input.owner {
        let mut own = bodies
            .iter()
            .enumerate()
            .filter(|(_, (name, _))| name == owner);
        let (Some((b, body)), None) = (own.next(), own.next()) else {
            return Err(refuse(NO_OWNER));
        };
        let found = on_body(pending, input, body)
            .map_err(|why| {
                if why.starts_with(INPUT_MANY) {
                    why
                } else {
                    refuse(OWNER_OTHER)
                }
            })?
            .on(b);
        return if joins(input, &found, bodies, faces) == Some(false) {
            Err(refuse(OTHER_FACES))
        } else {
            Ok(found)
        };
    }
    let mut held = Vec::new();
    for (b, body) in bodies.iter().enumerate() {
        match on_body(pending, input, body) {
            Ok(found) => held.push(found.on(b)),
            Err(why) if why.starts_with(INPUT_MANY) => return Err(why),
            // It could be the same edge, so the others are not the only choice.
            Err(_) if unmeasured(input, &body.1) => return Err(refuse(UNMEASURED)),
            Err(_) => {}
        }
    }
    if held.is_empty() {
        return Err(refuse(NO_FIT));
    }
    let verdicts: Vec<Option<bool>> = held
        .iter()
        .map(|found| joins(input, found, bodies, faces))
        .collect();
    // An edge an earlier group shortened agrees by less than its ends, so its faces must too.
    if (held.len() > 1 || pending.trimmed) && verdicts.contains(&None) {
        return Err(refuse(WHICH_BODY));
    }
    let mut fits = held
        .into_iter()
        .zip(verdicts)
        .filter(|(_, verdict)| *verdict != Some(false))
        .map(|(found, _)| found);
    let Some(found) = fits.next() else {
        return Err(refuse(OTHER_FACES));
    };
    // The pick names its body, so that name must be one body's.
    let name = found
        .picks
        .first()
        .and_then(|(b, ..)| bodies.get(*b))
        .map(|(name, _)| name);
    if fits.next().is_some() || bodies.iter().filter(|(n, _)| Some(n) == name).count() != 1 {
        return Err(refuse(WHICH_BODY));
    }
    Ok(found)
}

/// The edges of `body` alone that are `input`. Where several pass through its middle, the one
/// with its ends, length and direction, picked at a point no other edge of the body comes near.
fn on_body(pending: &Pending, input: &Input, body: &Body) -> Result<Found, String> {
    let why = match locate(pending, input, std::slice::from_ref(body)) {
        Err(why) if why == INPUT_MANY => format!("{INPUT_MANY}; {SAME_BODY}"),
        located => return located,
    };
    // An unequal chamfer's sides are found from the edge at the input's own middle.
    if input.curve.is_some() || pending.unequal.is_some() {
        return Err(why);
    }
    let (_, edges) = body;
    let mut fits = edges
        .iter()
        .enumerate()
        .filter(|(_, edge)| passes(input, edge) && agrees(pending, input, edge).is_ok());
    let (Some((e, _)), None) = (fits.next(), fits.next()) else {
        return Err(why);
    };
    let point = apart(e, edges).ok_or(why)?;
    Ok(Found::one(0, e, point))
}

/// Whether the rebuilt edges `found` join faces on the surfaces of the source's two faces.
/// `None` when either pair is not known.
fn joins(
    input: &Input,
    found: &Found,
    bodies: &[Body],
    faces: &[Vec<ReplayedFace>],
) -> Option<bool> {
    let [first, second] = input.sides?;
    let mut all = true;
    for (b, e, _) in &found.picks {
        let edge = bodies.get(*b)?.1.get(*e)?;
        let [a, z] = named_edge_faces(edge, faces.get(*b)?)?;
        all &= (first.fits(a) && second.fits(z)) || (first.fits(z) && second.fits(a));
    }
    Some(all)
}

/// Whether one of `edges` is a curve without a measured circle that may lie on the arc `input`.
fn unmeasured(input: &Input, edges: &[ReplayedEdge]) -> bool {
    if input.straight || input.curve.is_some() {
        return false;
    }
    let circle = arc(input).map(|(circle, _)| circle);
    edges
        .iter()
        .filter(|edge| !straight(edge) && edge.circle.is_none())
        .any(|edge| {
            near(edge.mid, input.point)
                || circle.as_ref().is_some_and(|circle| {
                    [edge.start, edge.mid, edge.end]
                        .into_iter()
                        .all(|point| circle.angle(point).is_some())
                })
        })
}

/// A point of the edge `own` of `edges` that no other of them comes near.
fn apart(own: usize, edges: &[ReplayedEdge]) -> Option<V3> {
    const ALONG: [f64; 5] = [0.5, 0.25, 0.75, 0.125, 0.875];
    let edge = edges.get(own)?;
    let points = if straight(edge) {
        ALONG.map(|share| add(edge.start, scale(sub(edge.end, edge.start), share)))
    } else {
        let circle = carrier(edge)?;
        let (from, to) = circle.interval(edge)?;
        ALONG.map(|share| at_angle(&circle, from + (to - from) * share).0)
    };
    points.into_iter().find(|point| {
        edges
            .iter()
            .enumerate()
            .all(|(index, other)| index == own || clear(*point, other))
    })
}

/// Whether the rebuilt `edge` provably stays more than [`NEAR`] away from `point`.
fn clear(point: V3, edge: &ReplayedEdge) -> bool {
    if straight(edge) {
        return distance(point, closest_on(point, (edge.start, edge.end))) > NEAR;
    }
    let off_circle = edge.circle.as_ref().is_some_and(|circle| {
        unit(circle.axis).is_some_and(|axis| {
            let radial = sub(point, circle.center);
            let height = dot(radial, axis);
            let across = distance(radial, scale(axis, height)) - circle.radius;
            height.hypot(across) > NEAR
        })
    });
    // A curve through `point` is at least as long as the way over it from end to end. The
    // reported length follows a polyline, at most a hundredth shorter than the curve.
    off_circle
        || distance(point, edge.start) + distance(point, edge.end) > edge.length / 0.99 + 2.0 * NEAR
}

/// The measured circle of a rebuilt `edge`, with angles counted from its start.
fn carrier(edge: &ReplayedEdge) -> Option<Circle> {
    let measured = edge.circle.as_ref()?;
    let normal = unit(measured.axis)?;
    let x = unit(sub(edge.start, measured.center))?;
    Some(Circle {
        center: measured.center,
        radius: measured.radius,
        normal,
        x,
        y: unit(cross(normal, x))?,
    })
}

/// The point of `circle` at `angle`, and the unit direction to it from the center.
fn at_angle(circle: &Circle, angle: f64) -> (V3, V3) {
    let out = add(scale(circle.x, angle.cos()), scale(circle.y, angle.sin()));
    (add(circle.center, scale(out, circle.radius)), out)
}

/// The circle of the open arc `input`, with angles counted from its first end, and the arc as
/// SolidCraft would report it with that circle measured.
pub(super) fn arc(input: &Input) -> Option<(Circle, ReplayedEdge)> {
    let (center, normal) = circle_through(input.point, input.ends)?;
    let radius = distance(input.point, center);
    let x = unit(sub(input.ends.0, center))?;
    let circle = Circle {
        center,
        normal,
        radius,
        x,
        y: unit(cross(normal, x))?,
    };
    let edge = ReplayedEdge {
        start: input.ends.0,
        end: input.ends.1,
        mid: input.point,
        length: input.length,
        name: String::new(),
        index: None,
        circle: Some(ReplayedCircle {
            center,
            axis: normal,
            radius,
            length: input.length,
            whole: false,
        }),
    };
    Some((circle, edge))
}

/// Selected input edges that run on into each other on one line or circle, as one edge.
enum Run {
    Open(Input),
    /// They close to a full circle.
    Whole(Circle),
}

/// One selected edge along a run's line or circle: where it starts and ends there.
struct Span {
    from: f64,
    to: f64,
    start: V3,
    end: V3,
    index: usize,
}

/// The rebuilt edges that together are the input edge `at` and the other selected edges that run
/// on into it, where the rebuilt body splits that line or circle elsewhere than the source or
/// not at all. All of them get the same blend, so only their union must match. Never used where
/// the edges' own ends matter: a path, a radius law, unequal setbacks, or edges an earlier group
/// may have shortened.
fn joined(
    pending: &Pending,
    at: usize,
    done: &BTreeSet<usize>,
    bodies: &[Body],
    faces: &[Vec<ReplayedFace>],
) -> Option<(Found, Vec<usize>)> {
    let input = pending.edges.get(at)?;
    if pending.path
        || pending.trimmed
        || pending.chain
        || pending.unequal.is_some()
        || input.curve.is_some()
        || input.is_closed()
    {
        return None;
    }
    let peers: Vec<(usize, &Input)> = pending
        .edges
        .iter()
        .enumerate()
        .filter(|(index, other)| {
            !done.contains(index)
                && other.straight == input.straight
                && other.curve.is_none()
                && !other.is_closed()
                && other.owner == input.owner
        })
        .collect();
    let (run, members) = if input.straight {
        straight_run(input, at, &peers)?
    } else {
        arc_run(input, at, &peers)?
    };
    let found = match run {
        Run::Open(whole) => settle(pending, &whole, bodies, faces).ok()?,
        Run::Whole(circle) => Found {
            picks: circle.prove(bodies, input.owner.as_deref()).ok()?,
            repeated: REPEATED,
        },
    };
    // One rebuilt edge joins one pair of faces, which every source edge of it must join too.
    let contradicted = found.picks.len() == 1
        && members.iter().any(|index| {
            pending
                .edges
                .get(*index)
                .is_some_and(|member| joins(member, &found, bodies, faces) == Some(false))
        });
    (!contradicted).then_some((found, members))
}

/// `input` with the shape of a longer run it is part of.
fn whole(input: &Input, point: V3, ends: Segment, tangent: V3, length: f64) -> Input {
    Input {
        point,
        ends,
        tangent,
        length,
        straight: input.straight,
        circle: None,
        slack: input.slack,
        curve: None,
        owner: input.owner.clone(),
        sides: None,
    }
}

/// The straight edges of `peers` that run on into `input` without a gap or an overlap.
fn straight_run(input: &Input, at: usize, peers: &[(usize, &Input)]) -> Option<(Run, Vec<usize>)> {
    let origin = input.ends.0;
    let direction = unit(sub(input.ends.1, origin))?;
    let along = |point: V3| dot(sub(point, origin), direction);
    let on_line = |point: V3| near(point, add(origin, scale(direction, along(point))));
    let mut spans: Vec<Span> = peers
        .iter()
        .filter(|(_, other)| on_line(other.ends.0) && on_line(other.ends.1))
        .map(|(index, other)| {
            let (mut start, mut end) = other.ends;
            if along(start) > along(end) {
                std::mem::swap(&mut start, &mut end);
            }
            Span {
                from: along(start),
                to: along(end),
                start,
                end,
                index: *index,
            }
        })
        .collect();
    spans.sort_by(|a, b| a.from.total_cmp(&b.from));
    let own = spans.iter().position(|span| span.index == at)?;
    let (mut first, mut last) = (own, own);
    while let Some(before) = first.checked_sub(1) {
        let gap = spans.get(first)?.from - spans.get(before)?.to;
        if gap < -TOLERANCE {
            return None;
        }
        if gap > TOLERANCE {
            break;
        }
        first = before;
    }
    while let Some(after) = spans.get(last.saturating_add(1)) {
        let gap = after.from - spans.get(last)?.to;
        if gap < -TOLERANCE {
            return None;
        }
        if gap > TOLERANCE {
            break;
        }
        last = last.saturating_add(1);
    }
    let members = spans.get(first..=last)?;
    if members.len() < 2 {
        return None;
    }
    let ends = (members.first()?.start, members.last()?.end);
    let run = whole(
        input,
        scale(add(ends.0, ends.1), 0.5),
        ends,
        direction,
        distance(ends.0, ends.1),
    );
    Some((
        Run::Open(run),
        members.iter().map(|span| span.index).collect(),
    ))
}

/// The arcs of `peers` that run on into `input` around its circle without a gap or an overlap.
fn arc_run(input: &Input, at: usize, peers: &[(usize, &Input)]) -> Option<(Run, Vec<usize>)> {
    let tau = std::f64::consts::TAU;
    let (circle, _) = arc(input)?;
    let tolerance = TOLERANCE / circle.radius;
    let meet = |a: f64, b: f64| {
        let gap = (a - b).rem_euclid(tau);
        gap.min(tau - gap) <= tolerance
    };
    let mut left: Vec<Span> = peers
        .iter()
        .filter_map(|(index, other)| {
            let (_, edge) = arc(other)?;
            let (from, to) = circle.interval(&edge)?;
            let (mut start, mut end) = other.ends;
            if !meet(circle.angle(start)?, from) {
                std::mem::swap(&mut start, &mut end);
            }
            Some(Span {
                from,
                to,
                start,
                end,
                index: *index,
            })
        })
        .collect();
    let own = left.iter().position(|span| span.index == at)?;
    let own = left.swap_remove(own);
    let mut turn = own.to - own.from;
    let mut run = VecDeque::from([own]);
    // Forwards from the last arc, then backwards from the first.
    for forwards in [true, false] {
        loop {
            let (from, to) = (run.front()?.from, run.back()?.to);
            let mut next = left.iter().enumerate().filter(|(_, span)| {
                if forwards {
                    meet(span.from, to)
                } else {
                    meet(span.to, from)
                }
            });
            let Some((index, _)) = next.next() else {
                break;
            };
            if next.next().is_some() {
                return None;
            }
            let span = left.swap_remove(index);
            turn += span.to - span.from;
            if turn > tau + tolerance * peers.len() as f64 {
                return None;
            }
            if forwards {
                run.push_back(span);
            } else {
                run.push_front(span);
            }
        }
    }
    if run.len() < 2 {
        return None;
    }
    let members = run.iter().map(|span| span.index).collect();
    let (first, last) = (run.front()?, run.back()?);
    if meet(last.to, first.from) && (turn - tau).abs() <= tolerance * run.len() as f64 {
        return Some((Run::Whole(circle), members));
    }
    let (point, out) = at_angle(&circle, first.from + turn / 2.0);
    let tangent = unit(cross(circle.normal, out))?;
    let open = whole(
        input,
        point,
        (first.start, last.end),
        tangent,
        circle.radius * turn,
    );
    Some((Run::Open(open), members))
}

#[cfg(test)]
mod tests {
    use super::super::stated::Side;
    use super::super::{prove, wants_faces, Input, Pending, Selection};
    use super::{distance, scale, sub, Body, V3};
    use crate::verify::{ReplayedCircle, ReplayedEdge, ReplayedFace};

    const RADIUS: f64 = 5.0;

    fn pending(edges: Vec<Input>) -> Pending {
        Pending {
            feature: 0,
            outcome: 0,
            subject: "Fillet".to_owned(),
            edges,
            named_edges: Vec::new(),
            carriers: Vec::new(),
            angle_chamfer: false,
            offset_chamfer: false,
            curvature: false,
            square_faces: false,
            unequal: None,
            face: None,
            extra: None,
            trimmed: false,
            path: false,
            chain: false,
        }
    }

    /// A source edge along X from `from` to `to`.
    fn line(from: f64, to: f64) -> Input {
        Input {
            point: [(from + to) / 2.0, 0.0, 0.0],
            ends: ([from, 0.0, 0.0], [to, 0.0, 0.0]),
            tangent: [1.0, 0.0, 0.0],
            length: to - from,
            straight: true,
            circle: None,
            slack: 0.0,
            curve: None,
            owner: None,
            sides: None,
        }
    }

    fn segment(start: V3, end: V3) -> ReplayedEdge {
        ReplayedEdge {
            start,
            end,
            mid: scale(super::add(start, end), 0.5),
            length: distance(start, end),
            name: "a|b".to_owned(),
            index: None,
            circle: None,
        }
    }

    fn along(from: f64, to: f64) -> ReplayedEdge {
        segment([from, 0.0, 0.0], [to, 0.0, 0.0])
    }

    fn at(angle: f64) -> V3 {
        [RADIUS * angle.cos(), RADIUS * angle.sin(), 0.0]
    }

    /// A source arc about Z between two angles.
    fn arc(from: f64, to: f64) -> Input {
        let middle = (from + to) / 2.0;
        Input {
            point: at(middle),
            ends: (at(from), at(to)),
            tangent: [-middle.sin(), middle.cos(), 0.0],
            length: RADIUS * (to - from),
            straight: false,
            ..line(0.0, 1.0)
        }
    }

    fn bend(from: f64, to: f64) -> ReplayedEdge {
        let length = RADIUS * (to - from);
        ReplayedEdge {
            start: at(from),
            end: at(to),
            mid: at((from + to) / 2.0),
            length,
            name: "a|b".to_owned(),
            index: None,
            circle: Some(ReplayedCircle {
                center: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                radius: RADIUS,
                length,
                whole: (to - from - std::f64::consts::TAU).abs() < 1e-9,
            }),
        }
    }

    fn body(name: &str, edges: Vec<ReplayedEdge>) -> Body {
        (name.to_owned(), edges)
    }

    fn face(name: &str, normal: V3) -> ReplayedFace {
        ReplayedFace {
            name: name.to_owned(),
            area: 1.0,
            normal: Some(normal),
            cylinder: None,
            point: [0.0; 3],
        }
    }

    fn refusal(pending: &Pending, bodies: &Vec<Body>) -> String {
        let why = prove(pending, bodies, &[]).unwrap_err();
        assert!(why.starts_with(super::INPUT), "{why}");
        why
    }

    fn only(selections: Vec<Selection>) -> Selection {
        let [selection] = <[Selection; 1]>::try_from(selections).unwrap();
        selection
    }

    #[test]
    fn touching_bodies_are_told_apart_by_the_sources_own_body() {
        let bodies = vec![
            body("Block", vec![along(0.0, 10.0)]),
            body("Lid", vec![along(0.0, 10.0)]),
        ];
        let mut edge = line(0.0, 10.0);
        assert!(refusal(&pending(vec![edge.clone()]), &bodies).ends_with(super::WHICH_BODY));
        edge.owner = Some("Lid".to_owned());
        let chosen = only(prove(&pending(vec![edge.clone()]), &bodies, &[]).unwrap());
        assert_eq!((chosen.body.as_str(), chosen.points), ("Lid", vec![edge.point]));
        // The source's body is gone, or holds another edge there.
        edge.owner = Some("Pin".to_owned());
        assert!(refusal(&pending(vec![edge.clone()]), &bodies).ends_with(super::NO_OWNER));
        let mut other = bodies.clone();
        other.push(body("Pin", vec![along(0.0, 12.0)]));
        assert!(refusal(&pending(vec![edge]), &other).ends_with(super::OWNER_OTHER));
    }

    #[test]
    fn the_sources_own_body_may_hold_the_edge_in_pieces() {
        let bodies = vec![
            body("Block", vec![along(0.0, 10.0)]),
            body("Lid", vec![along(0.0, 4.0), along(4.0, 10.0)]),
        ];
        let mut edge = line(0.0, 10.0);
        edge.owner = Some("Lid".to_owned());
        let chosen = only(prove(&pending(vec![edge.clone()]), &bodies, &[]).unwrap());
        assert_eq!(chosen.body, "Lid");
        assert_eq!(chosen.points, vec![[2.0, 0.0, 0.0], [7.0, 0.0, 0.0]]);
        // Without it, both bodies hold the edge.
        edge.owner = None;
        assert!(refusal(&pending(vec![edge]), &bodies).ends_with(super::WHICH_BODY));
    }

    #[test]
    fn touching_bodies_are_told_apart_by_the_faces_of_the_edge() {
        let up = [0.0, 0.0, 1.0];
        let (front, back) = ([0.0, -1.0, 0.0], [0.0, 1.0, 0.0]);
        let bodies = vec![
            body("Block", vec![along(0.0, 10.0)]),
            body("Lid", vec![along(0.0, 10.0)]),
        ];
        let faces = vec![
            vec![face("a", up), face("b", front)],
            vec![face("a", back), face("b", up)],
        ];
        let mut edge = line(0.0, 10.0);
        edge.sides = Some([Side::Plane { outward: up }, Side::Plane { outward: back }]);
        let blend = pending(vec![edge.clone()]);
        // The faces are asked for only here, and settle it.
        assert!(wants_faces(&blend, &bodies));
        assert_eq!(only(prove(&blend, &bodies, &faces).unwrap()).body, "Lid");
        assert!(!wants_faces(&blend, &vec![bodies[0].clone()]));
        // Both bodies have such faces, or neither has.
        let same = vec![faces[1].clone(), faces[1].clone()];
        let why = prove(&blend, &bodies, &same).unwrap_err();
        assert!(why.ends_with(super::WHICH_BODY), "{why}");
        let neither = vec![faces[0].clone(), faces[0].clone()];
        let why = prove(&blend, &bodies, &neither).unwrap_err();
        assert!(why.ends_with(super::OTHER_FACES), "{why}");
        // The source's body is known, but its edge joins other faces.
        edge.owner = Some("Block".to_owned());
        let why = prove(&pending(vec![edge]), &bodies, &faces).unwrap_err();
        assert!(why.ends_with(super::OTHER_FACES), "{why}");
    }

    #[test]
    fn an_edge_of_another_body_with_other_ends_is_not_the_input_edge() {
        let bodies = vec![
            body("Rail", vec![along(-5.0, 15.0)]),
            body("Block", vec![along(0.0, 10.0)]),
        ];
        let blend = pending(vec![line(0.0, 10.0)]);
        assert_eq!(only(prove(&blend, &bodies, &[]).unwrap()).body, "Block");
        let neither = vec![
            body("Rail", vec![along(-5.0, 15.0)]),
            body("Block", vec![along(0.0, 11.0)]),
        ];
        assert!(refusal(&blend, &neither).ends_with(super::NO_FIT));
        // The pick names a body, so two bodies of one name cannot be told apart.
        let named = vec![
            body("Block", vec![along(-5.0, 15.0)]),
            body("Block", vec![along(0.0, 10.0)]),
        ];
        assert!(refusal(&blend, &named).ends_with(super::WHICH_BODY));
    }

    #[test]
    fn a_curve_without_a_measured_circle_keeps_touching_bodies_apart_from_a_choice() {
        let mut blind = bend(0.0, 1.0);
        blind.circle = None;
        blind.end = at(1.1);
        let bodies = vec![body("Block", vec![bend(0.0, 1.0)]), body("Lid", vec![blind])];
        assert!(refusal(&pending(vec![arc(0.0, 1.0)]), &bodies).ends_with(super::UNMEASURED));
    }

    #[test]
    fn an_edge_crossed_at_its_middle_is_picked_beside_the_crossing() {
        let crossing = segment([5.0, -3.0, 0.0], [5.0, 3.0, 0.0]);
        let blend = pending(vec![line(0.0, 10.0)]);
        let bodies = vec![body("Block", vec![crossing.clone(), along(0.0, 10.0)])];
        let chosen = only(prove(&blend, &bodies, &[]).unwrap());
        assert_eq!(chosen.points, vec![[2.5, 0.0, 0.0]]);
        // Two edges of one body with the same ends stay refused.
        let twice = vec![body("Block", vec![along(0.0, 10.0), along(0.0, 10.0)])];
        assert!(refusal(&blend, &twice).ends_with(super::SAME_BODY));
    }

    #[test]
    fn picks_that_run_on_match_a_rebuilt_line_split_elsewhere_or_not_at_all() {
        let blend = pending(vec![line(4.0, 10.0), line(0.0, 4.0)]);
        let points = |edges: Vec<ReplayedEdge>| {
            prove(&blend, &vec![body("Block", edges)], &[]).map(|found| only(found).points)
        };
        assert_eq!(points(vec![along(0.0, 10.0)]).unwrap(), vec![[5.0, 0.0, 0.0]]);
        assert_eq!(
            points(vec![along(0.0, 6.0), along(6.0, 10.0)]).unwrap(),
            vec![[3.0, 0.0, 0.0], [8.0, 0.0, 0.0]]
        );
        // Split as the source is, each pick is its own edge.
        assert_eq!(
            points(vec![along(0.0, 4.0), along(4.0, 10.0)]).unwrap().len(),
            2
        );
        // The rebuilt line runs further, or stops short.
        assert!(points(vec![along(0.0, 11.0)]).unwrap_err().ends_with(super::PAST));
        assert!(points(vec![along(0.0, 9.0)]).is_err());
    }

    #[test]
    fn picks_with_a_gap_an_overlap_or_another_direction_are_not_joined() {
        let whole = vec![body("Block", vec![along(0.0, 10.0)])];
        let mut turned = line(4.0, 10.0);
        turned.ends.1 = [10.0, 1.0, 0.0];
        turned.point = [7.0, 0.5, 0.0];
        turned.tangent = scale(sub(turned.ends.1, turned.ends.0), 1.0 / 37.0_f64.sqrt());
        turned.length = 37.0_f64.sqrt();
        for other in [line(5.0, 10.0), line(3.0, 10.0), turned] {
            assert!(prove(&pending(vec![line(0.0, 4.0), other]), &whole, &[]).is_err());
        }
        // One picked piece never takes the whole rebuilt edge.
        let alone = pending(vec![line(0.0, 4.0)]);
        assert!(refusal(&alone, &whole).ends_with(super::PAST));
        // Nor do pieces on different bodies of the source.
        let mut pieces = vec![line(0.0, 4.0), line(4.0, 10.0)];
        pieces[0].owner = Some("Block".to_owned());
        assert!(prove(&pending(pieces), &whole, &[]).is_err());
    }

    #[test]
    fn a_path_a_radius_law_and_a_later_group_keep_every_edge_its_own() {
        let whole = vec![body("Block", vec![along(0.0, 10.0)])];
        let blend = pending(vec![line(0.0, 4.0), line(4.0, 10.0)]);
        assert!(prove(&blend, &whole, &[]).is_ok());
        for set in [
            (|p: &mut Pending| p.path = true) as fn(&mut Pending),
            |p: &mut Pending| p.chain = true,
            |p: &mut Pending| p.trimmed = true,
        ] {
            let mut own = blend.clone();
            set(&mut own);
            assert!(prove(&own, &whole, &[]).is_err());
        }
    }

    #[test]
    fn a_later_groups_edge_on_touching_bodies_needs_its_body_or_faces() {
        let bodies = vec![
            body("Block", vec![along(1.0, 10.0)]),
            body("Lid", vec![along(-5.0, 15.0)]),
        ];
        let mut blend = pending(vec![line(0.0, 10.0)]);
        blend.trimmed = true;
        assert!(refusal(&blend, &bodies).ends_with(super::WHICH_BODY));
        blend.edges[0].owner = Some("Block".to_owned());
        assert_eq!(only(prove(&blend, &bodies, &[]).unwrap()).body, "Block");
    }

    #[test]
    fn picked_arcs_that_run_on_match_a_longer_arc_or_a_full_circle() {
        use std::f64::consts::{PI, TAU};
        let points = |edges: Vec<Input>, rebuilt: Vec<ReplayedEdge>| {
            prove(&pending(edges), &vec![body("Block", rebuilt)], &[])
                .map(|found| only(found).points)
        };
        let longer = bend(0.2, 2.2);
        assert_eq!(
            points(vec![arc(0.2, 1.0), arc(1.0, 2.2)], vec![longer.clone()]).unwrap(),
            vec![longer.mid]
        );
        let rim = bend(0.7, 0.7 + TAU);
        for halves in [
            vec![arc(0.0, PI), arc(PI, TAU)],
            vec![arc(0.0, 2.0), arc(4.0, TAU), arc(2.0, 4.0)],
        ] {
            assert_eq!(points(halves, vec![rim.clone()]).unwrap(), vec![rim.mid]);
        }
        // One arc of either is only part of the rebuilt edge.
        for rebuilt in [longer, rim] {
            let why = points(vec![arc(0.3, 1.0)], vec![rebuilt]).unwrap_err();
            assert!(why.ends_with(super::PAST), "{why}");
        }
    }
}
