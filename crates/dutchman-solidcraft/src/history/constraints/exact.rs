//! Source constraints SolidCraft has no constraint of the same kind for, written as other
//! constraints that take exactly the same freedom from the sketch.
//!
//! Each of them is written only where the solved sketch shows it. Construction lines and circles
//! drawn here add no freedom of their own that the constraints beside them do not take back.

use serde_json::{json, Value};

use super::super::sketch::{distance, number, Curve, COINCIDENT, GAP, P2};
use super::{coincident, point_line, shown, signed_angle, spoken, Mapper, Shape};
use crate::VersionGate;

/// The sketch's own axes, each through two points of it.
const AXES: [(&str, [P2; 2]); 2] = [
    ("x_axis", [[1.0, 0.0], [2.0, 0.0]]),
    ("y_axis", [[0.0, 1.0], [0.0, 2.0]]),
];

/// What a kept constraint is counted under, and whether it is written as another kind.
pub(super) fn counted(definition: &Value, rows: &[Value]) -> (String, bool) {
    let name = spoken(definition);
    let own: &[&str] = match definition.get("kind").and_then(Value::as_str) {
        Some("coincident" | "coincident_loci" | "point_on_object" | "at_intersection") => {
            &["coincident", "point_on_curve"]
        }
        Some("point_coordinate_values" | "fixed") => &["coincident", "fix"],
        Some("concentric") => &["concentric", "coincident"],
        Some("tangent" | "tangent_loci") => &["tangent", "collinear", "coincident"],
        Some("curvature") => &["smooth"],
        Some("collinear") => &["collinear"],
        Some("parallel") => &["parallel"],
        Some("perpendicular") => &["perpendicular"],
        // A sketch that is written a quarter turn around has them the other way.
        Some("horizontal" | "vertical") => &["horizontal", "vertical"],
        Some("midpoint") => &["midpoint"],
        Some("equal" | "equal_members") => &["equal"],
        Some("same_coordinate") => &["horizontal_points", "vertical_points"],
        Some("symmetric") => &["symmetric", "equal", "point_on_curve"],
        Some("offset") => &[
            "parallel",
            "point_line_distance",
            "concentric",
            "circle_circle_distance",
        ],
        Some("rectangular_pattern" | "circular_pattern" | "linear_pattern" | "projected_copy") => {
            &["pattern_point", "pattern_radius"]
        }
        Some(
            "distance"
            | "distance_loci"
            | "distance_loci_value"
            | "axis_distance"
            | "repeated_distance"
            | "horizontal_distance"
            | "vertical_distance"
            | "repeated_length",
        ) => &[
            "length",
            "distance",
            "distance_x",
            "distance_y",
            "parallel",
            "point_line_distance",
            "point_circle_distance",
            "circle_circle_distance",
        ],
        Some("parallel_line_set_distance") => &["parallel", "collinear", "point_line_distance"],
        Some("radius" | "minor_radius" | "repeated_radius") => &["radius"],
        Some("major_radius") => &["distance"],
        Some("diameter" | "repeated_diameter") => &["diameter"],
        Some("angle" | "angle_to_axis") => &["angle", "line_angle"],
        Some("arc_angle") => &["arc_sweep"],
        // Its rows are the counterpart the solved sketch proves.
        Some("native") => return (name, false),
        _ => &[],
    };
    let mut written: Vec<&str> = Vec::new();
    for kind in rows
        .iter()
        .filter_map(|row| row.get("type").and_then(Value::as_str))
    {
        if !written.contains(&kind) {
            written.push(kind);
        }
    }
    if written.iter().all(|kind| own.contains(kind)) {
        return (name, false);
    }
    let written: Vec<String> = written.iter().map(|kind| kind.replace('_', " ")).collect();
    (format!("{name} as {}", written.join(" and ")), true)
}

impl Mapper<'_, '_> {
    /// Draws the sketch axes `definition` names, as fixed infinite construction lines, so that a
    /// relation to one maps like a relation to a line. An axis is drawn once, and only when the
    /// other operand is in the sketch.
    pub(super) fn draw_axes(&mut self, kind: &str, definition: &Value) {
        if !matches!(
            kind,
            "parallel"
                | "perpendicular"
                | "collinear"
                | "tangent"
                | "angle"
                | "axis_distance"
                | "point_on_object"
        ) {
            return;
        }
        let ids: Vec<&str> = ["first", "second", "entity", "point"]
            .iter()
            .filter_map(|key| {
                let operand = definition.get(*key)?;
                operand
                    .as_str()
                    .or_else(|| operand.get("value").and_then(Value::as_str))
            })
            .collect();
        let is_axis = |id: &str| AXES.iter().any(|(name, _)| *name == id);
        let others: Vec<&&str> = ids.iter().filter(|id| !is_axis(id)).collect();
        if others.is_empty()
            || others
                .iter()
                .any(|id| !self.builder.shapes.contains_key(**id))
        {
            return;
        }
        for (name, [from, to]) in AXES {
            if !ids.contains(&name) || self.builder.shapes.contains_key(name) {
                continue;
            }
            let (from, to) = (self.builder.turned(from), self.builder.turned(to));
            let a = self.builder.own_point(from);
            let b = self.builder.own_point(to);
            let index = self.builder.curve_count();
            self.builder.curve(
                Some(name),
                "l",
                true,
                json!({"type": "line", "a": a, "b": b}),
                &[("infinite", json!(true)), ("fixed", json!(true))],
            );
            self.builder.axes.push(index);
        }
    }

    /// The axes are no entities of the source sketch, so nothing after the constraints names them.
    pub(super) fn forget_axes(&mut self) {
        for (name, _) in AXES {
            self.builder.shapes.remove(name);
        }
    }

    /// `rows`, unless one of them states a relation to a sketch axis that the solved sketch does
    /// not show: SolidCraft would move the sketch onto the axis.
    pub(super) fn shown_on_axes(&self, rows: Vec<Value>) -> Option<Vec<Value>> {
        for row in &rows {
            let Some(kind) = row.get("type").and_then(Value::as_str) else {
                continue;
            };
            let (curve, other) = match kind {
                "parallel" | "perpendicular" | "collinear" | "tangent" => ("a", "b"),
                "point_on_curve" => ("c", "p"),
                _ => continue,
            };
            let at = |key: &str| usize::try_from(row.get(key)?.as_u64()?).ok();
            let (Some(curve), Some(other)) = (at(curve), at(other)) else {
                continue;
            };
            let drawn = |index: usize| self.builder.axes.contains(&index);
            let (axis, other) = if drawn(curve) {
                (curve, other)
            } else if kind != "point_on_curve" && drawn(other) {
                (other, curve)
            } else {
                continue;
            };
            let Some(off) = self.off_axis(kind, axis, other) else {
                return self.refuse("the solved sketch cannot be checked against the axis");
            };
            if off > GAP {
                return self.refuse(format!(
                    "the solved sketch is {} mm off the axis",
                    shown(off)
                ));
            }
        }
        Some(rows)
    }

    /// How far (mm) the solved sketch is from the relation `kind` of `other` to the line `axis`.
    fn off_axis(&self, kind: &str, axis: usize, other: usize) -> Option<f64> {
        let point = |curve: usize, key: &str| {
            self.position(usize::try_from(self.builder_curve(curve)?.get(key)?.as_u64()?).ok()?)
        };
        let (from, to) = (point(axis, "a")?, point(axis, "b")?);
        let away = |p: P2| point_line(p, from, to);
        if kind == "point_on_curve" {
            return away(self.position(other)?);
        }
        if kind == "tangent" {
            let center = point(other, "c")?;
            let radius = match self.builder_curve(other)?.get("type")?.as_str()? {
                "circle" => number(self.builder_curve(other)?.get("r"))?,
                "arc" => distance(center, point(other, "a")?),
                _ => return None,
            };
            return Some((away(center)? - radius).abs());
        }
        let (start, end) = (point(other, "a")?, point(other, "b")?);
        let length = distance(from, to);
        let axis = [(to[0] - from[0]) / length, (to[1] - from[1]) / length];
        let line = [end[0] - start[0], end[1] - start[1]];
        match kind {
            "collinear" => Some(away(start)?.max(away(end)?)),
            // How far one end of the line lies from where the other end asks for it.
            "parallel" => Some((axis[0] * line[1] - axis[1] * line[0]).abs()),
            "perpendicular" => Some((axis[0] * line[0] + axis[1] * line[1]).abs()),
            _ => None,
        }
    }

    /// Several lines of one length, or circles and arcs of one radius: each equal to the first.
    pub(super) fn equal_members(&self, definition: &Value) -> Option<Vec<Value>> {
        let (first, others) = definition.get("entities")?.as_array()?.split_first()?;
        if others.is_empty() {
            return None;
        }
        let size = |id: &Value| {
            if let Some(line) = self.curve(id, &["line"]) {
                let [u, v] = self.direction(line)?;
                return Some(u.hypot(v));
            }
            Some(self.round(id)?.2)
        };
        let mut out = Vec::new();
        for other in others {
            out.extend(self.equal(&json!({"first": first, "second": other}))?);
            self.same_size(size(first)?, size(other)?)?;
        }
        Some(out)
    }

    /// Refuses to hold two sizes equal that the solved sketch shows apart: one of them would
    /// change. Curve ends that share a point can be off by [`GAP`].
    pub(super) fn same_size(&self, first: f64, second: f64) -> Option<()> {
        if (first - second).abs() <= GAP {
            return Some(());
        }
        self.refuse(format!(
            "the solved sketch shows {} mm and {} mm, which are not equal",
            shown(first),
            shown(second)
        ))
    }

    /// Lines held at the length or the angle they have: a dimension of that size.
    pub(super) fn fixed_lines(&self, kind: &str, definition: &Value) -> Option<Vec<Value>> {
        let lines = definition.get("entities")?.as_array()?;
        if lines.is_empty() {
            return None;
        }
        lines
            .iter()
            .map(|id| {
                let l = self.curve(id, &["line"])?;
                let [u, v] = self.direction(l)?;
                Some(if kind == "fixed_length" {
                    json!({"type": "length", "l": l.index, "value": u.hypot(v)})
                } else {
                    json!({"type": "line_angle", "l": l.index, "value": v.atan2(u)})
                })
            })
            .collect()
    }

    /// A point at the middle of an arc: it lies on the arc, as far from one end as from the
    /// other.
    pub(super) fn arc_midpoint(&mut self, definition: &Value) -> Option<Vec<Value>> {
        let p = self.point(definition.get("point")?)?;
        let arc = self.curve(definition.get("entity")?, &["arc"])?.clone();
        let (a, b) = (arc.start?, arc.end?);
        let center = self.position(arc.center?)?;
        let row = self.builder_curve(arc.index)?;
        let from = self.position(usize::try_from(row.get("a")?.as_u64()?).ok()?)?;
        let spoke = [from[0] - center[0], from[1] - center[1]];
        let (sin, cos) = (self.sweep(&arc)? / 2.0).sin_cos();
        let middle = [
            center[0] + spoke[0] * cos - spoke[1] * sin,
            center[1] + spoke[0] * sin + spoke[1] * cos,
        ];
        if distance(self.position(p)?, middle) > COINCIDENT {
            return self.refuse("its point is not at the middle of the arc in the solved sketch");
        }
        let to_start = self.carrier(p, a)?;
        let to_end = self.carrier(p, b)?;
        Some(vec![
            json!({"type": "point_on_curve", "p": p, "c": arc.index}),
            json!({"type": "equal", "a": to_start, "b": to_end}),
        ])
    }

    /// A line square to a circle or arc runs through its center.
    pub(super) fn square_to_circle(&self, definition: &Value) -> Option<Vec<Value>> {
        let (first, second) = (definition.get("first")?, definition.get("second")?);
        let (line, (_, center, _)) = match (self.curve(first, &["line"]), self.round(second)) {
            (Some(line), Some(round)) => (line, round),
            _ => (self.curve(second, &["line"])?, self.round(first)?),
        };
        let away = point_line(
            self.position(center)?,
            self.position(line.start?)?,
            self.position(line.end?)?,
        )?;
        if away > COINCIDENT {
            return self.refuse("its line does not run through the center in the solved sketch");
        }
        Some(vec![
            json!({"type": "point_on_curve", "p": center, "c": line.index}),
        ])
    }

    /// A point concentric with a circle, an arc, or an ellipse is its center.
    pub(super) fn centered_point(&self, definition: &Value) -> Option<Vec<Value>> {
        let (first, second) = (
            self.shape(definition.get("first")?)?,
            self.shape(definition.get("second")?)?,
        );
        match (first, second) {
            (Shape::Point(p), Shape::Curve(c)) | (Shape::Curve(c), Shape::Point(p)) => {
                let center = c.center?;
                if distance(self.position(center)?, self.position(*p)?) > GAP {
                    return self.refuse("its point is not at the center in the solved sketch");
                }
                Some(coincident(&[center, *p]))
            }
            _ => None,
        }
    }

    /// Two points, lines, circles, or arcs mirrored about a point: that point is in the middle
    /// between each point and its image.
    pub(super) fn point_symmetric(&mut self, definition: &Value) -> Option<Vec<Value>> {
        let center = self.point(definition.get("center")?)?;
        let [u, v] = self.position(center)?;
        let mirrored = self.mirrored_points(
            definition.get("first")?,
            definition.get("second")?,
            &|[x, y]| Some([2.0 * u - x, 2.0 * v - y]),
            false,
        )?;
        let mut out = Vec::new();
        if let Some((a, b)) = mirrored.circles.filter(|(a, b)| a != b) {
            out.push(json!({"type": "equal", "a": a, "b": b, "mirrored": true}));
        }
        for (p, q) in mirrored.points {
            if p == q {
                // One point that is its own image is the mirror point.
                out.extend(coincident(&[p, center]));
            } else {
                let l = self.carrier(p, q)?;
                out.push(json!({"type": "midpoint", "p": center, "l": l}));
            }
        }
        Some(out)
    }

    /// The circle through a regular polygon's corners, whose solved `center`, corner radius, and
    /// inner radius are given, and what ties the polygon's own center point and circle to it.
    pub(super) fn polygon_circle(
        &mut self,
        polygon: &Value,
        edge: usize,
        (center, corners, inner): (P2, f64, f64),
    ) -> Option<(usize, Vec<Value>)> {
        let stated = |key: &str| polygon.get(key).filter(|value| !value.is_null());
        let middle = match stated("center") {
            Some(locus) => {
                let point = self.point(locus)?;
                if distance(self.position(point)?, center) > COINCIDENT {
                    return self.refuse("its center point is not its center in the solved sketch");
                }
                Some(point)
            }
            None => None,
        };
        let circle = match stated("circle") {
            Some(id) => {
                let (index, point, radius) = self.round(id)?;
                let inside = polygon.get("inscribed").and_then(Value::as_bool);
                let near = |size: f64| (radius - size).abs() <= COINCIDENT;
                let through = inside != Some(true) && near(corners);
                let touching = inside != Some(false) && near(inner);
                if distance(self.position(point)?, center) > COINCIDENT || !(through || touching) {
                    return self.refuse(format!(
                        "its circle has a radius of {} mm, and the polygon in the solved sketch \
                         {} mm to its corners and {} mm to its sides",
                        shown(radius),
                        shown(corners),
                        shown(inner)
                    ));
                }
                Some((index, point, through))
            }
            None => None,
        };
        let middle = match middle.or(circle.map(|(_, point, _)| point)) {
            Some(point) => point,
            None => self.builder.own_point(center),
        };
        let mut out = Vec::new();
        if let Some((index, point, through)) = circle {
            out.extend(coincident(&[middle, point]));
            if through {
                return Some((index, out));
            }
            // Touching one side of a regular polygon is touching them all.
            out.push(json!({"type": "tangent", "a": edge, "b": index}));
        }
        let index = self.construction_circle(middle, corners);
        Some((index, out))
    }

    fn construction_circle(&mut self, center: usize, radius: f64) -> usize {
        let index = self.builder.curve_count();
        self.builder.curve(
            None,
            "c",
            true,
            json!({"type": "circle", "c": center, "r": radius}),
            &[],
        );
        index
    }

    /// A slot along a line or along an arc.
    pub(super) fn slot(&mut self, slot: &Value) -> Option<Vec<Value>> {
        match slot.pointer("/kind/kind")?.as_str()? {
            "straight" | "center_straight" => self.straight_slot(slot),
            "arc" | "center_arc" => self.arc_slot(slot),
            _ => None,
        }
    }

    /// A slot along an arc: two sides about one center, and an arc at each end that touches both.
    /// Touching arcs that share an end give a solver nothing to turn them by, so a construction
    /// line across each end holds the centers of both arcs instead: the end arc's center is then
    /// halfway between the sides, and square to both.
    fn arc_slot(&mut self, slot: &Value) -> Option<Vec<Value>> {
        // An edge with its center, its ends counterclockwise, and its radius.
        type Edge = (usize, usize, [usize; 2], f64);
        let mut arcs: Vec<Edge> = Vec::new();
        for id in slot.get("edges")?.as_array()? {
            let (index, center, radius) = self.round(id)?;
            let row = self.builder_curve(index)?;
            let end = |key: &str| usize::try_from(row.get(key)?.as_u64()?).ok();
            arcs.push((index, center, [end("a")?, end("b")?], radius));
        }
        // The sides are the two that share no end; each of them shares one with each end arc.
        let [first, rest @ ..] = arcs.as_slice() else {
            return None;
        };
        let apart = |other: &[usize; 2]| !other.iter().any(|p| first.2.contains(p));
        let (across, beside): (Vec<&Edge>, Vec<&Edge>) = rest.iter().partition(|arc| apart(&arc.2));
        let ([across], [one, other]) = (across.as_slice(), beside.as_slice()) else {
            return None;
        };
        let about = |a: usize, b: usize| Some(distance(self.position(a)?, self.position(b)?));
        // Either pair can be the sides, whichever the source lists first. Only the sides turn
        // about one center.
        let (sides, ends) = if about(first.1, across.1)? <= COINCIDENT {
            ([first, *across], [*one, *other])
        } else {
            ([*one, *other], [first, *across])
        };
        let [inner, outer] = sides;
        if about(inner.1, outer.1)? > COINCIDENT {
            return None;
        }
        let width = (inner.3 - outer.3).abs();
        if width <= GAP {
            return None;
        }
        let mut across = Vec::new();
        for (from, to) in inner.2.into_iter().zip(outer.2) {
            // Both sides run counterclockwise, so they start at one end of the slot.
            let end = ends
                .iter()
                .find(|end| end.2.contains(&from) && end.2.contains(&to))?;
            let (a, b) = (self.position(from)?, self.position(to)?);
            self.same_size(distance(a, b), width)?;
            for center in [end.1, inner.1] {
                if point_line(self.position(center)?, a, b)? > GAP {
                    return self.refuse("its end does not touch both of its sides");
                }
            }
            across.push((from, to, end.1));
        }
        let (center, other_center) = (inner.1, outer.1);
        let (a, b) = (inner.0, outer.0);
        let mut out = Vec::new();
        if center != other_center {
            out.push(json!({"type": "concentric", "a": a, "b": b}));
        }
        let mut middles = Vec::new();
        for (from, to, middle) in across {
            let line = self.carrier(from, to)?;
            for p in [middle, center] {
                out.push(json!({"type": "point_on_curve", "p": p, "c": line}));
            }
            middles.push(middle);
        }
        out.extend(self.slot_centers(slot, middles)?);
        Some(out)
    }

    /// Ties the center points a slot names to the centers of its end arcs, `middles`.
    fn slot_centers(&self, slot: &Value, mut middles: Vec<usize>) -> Option<Vec<Value>> {
        let mut out = Vec::new();
        for locus in slot.get("centers")?.as_array()? {
            let p = self.point(locus)?;
            let at = self.position(p)?;
            let found = middles.iter().position(|c| {
                self.position(*c)
                    .is_some_and(|center| distance(center, at) <= COINCIDENT)
            })?;
            out.extend(coincident(&[middles.remove(found), p]));
        }
        Some(out)
    }

    /// A straight slot: its two lines touch both arcs at the ends they share, and the arcs have
    /// one radius.
    fn straight_slot(&self, slot: &Value) -> Option<Vec<Value>> {
        let edges: Vec<&Curve> = slot
            .get("edges")?
            .as_array()?
            .iter()
            .map(|id| self.curve(id, &["line", "arc"]))
            .collect::<Option<_>>()?;
        let of = |kind: &str| {
            edges
                .iter()
                .copied()
                .filter(|c| c.kind == kind)
                .collect::<Vec<_>>()
        };
        let (lines, arcs) = (of("line"), of("arc"));
        let ([_, _], [left, right]) = (lines.as_slice(), arcs.as_slice()) else {
            return None;
        };
        let mut out = Vec::new();
        for arc in &arcs {
            let center = self.position(arc.center?)?;
            let mut ends = vec![arc.start?, arc.end?];
            for line in &lines {
                let shared = [line.start?, line.end?]
                    .into_iter()
                    .find(|p| ends.contains(p))?;
                // The next line has to end at the arc's other end.
                ends.retain(|p| *p != shared);
                let at = self.position(shared)?;
                let [u, v] = self.direction(line)?;
                let spoke = [at[0] - center[0], at[1] - center[1]];
                // How far the arc's center lies along the line from the end they share, which can
                // be off by as much as a shared end.
                if (u * spoke[0] + v * spoke[1]).abs() > GAP * u.hypot(v) {
                    return None;
                }
                out.push(json!({"type": "tangent", "a": line.index, "b": arc.index}));
            }
        }
        let radius = |arc: &Curve| {
            Some(distance(
                self.position(arc.center?)?,
                self.position(arc.start?)?,
            ))
        };
        self.same_size(radius(left)?, radius(right)?)?;
        out.push(json!({"type": "equal", "a": left.index, "b": right.index}));
        out.extend(self.slot_centers(slot, vec![left.center?, right.center?])?);
        Some(out)
    }

    /// An ellipse's major radius: the distance from its center to the end of its major axis.
    pub(super) fn major_radius(&self, definition: &Value) -> Option<Vec<Value>> {
        let ellipse = self.curve(definition.get("entity")?, &["ellipse"])?;
        let center = ellipse.center?;
        let end = usize::try_from(self.builder_curve(ellipse.index)?.get("m")?.as_u64()?).ok()?;
        let value = distance(self.position(center)?, self.position(end)?);
        Some(self.dimension(
            json!({"type": "distance", "p": center, "q": end, "value": value}),
            definition,
        ))
    }

    /// The angle at the second of three points, between construction lines to the other two.
    pub(super) fn angle_at_points(&mut self, definition: &Value) -> Option<Vec<Value>> {
        let points = definition.get("points")?.as_array()?;
        let [first, corner, second] = points.as_slice() else {
            return None;
        };
        let (p, corner, q) = (self.point(first)?, self.point(corner)?, self.point(second)?);
        let at = self.position(corner)?;
        let toward = |end: usize| {
            let to = self.position(end)?;
            (distance(at, to) > COINCIDENT).then_some([to[0] - at[0], to[1] - at[1]])
        };
        let measured = signed_angle(toward(p)?, toward(q)?)?;
        let statement = self.angle_statement(measured, definition)?;
        let a = self.carrier(corner, p)?;
        let b = self.carrier(corner, q)?;
        Some(self.angle_between(a, b, statement, definition))
    }

    /// The gap between a line and a circle or arc: a construction circle about the same center
    /// touches the line, and the gap is between the two circles.
    pub(super) fn line_circle_distance(
        &mut self,
        line: &Curve,
        (circle, center, radius): (usize, usize, f64),
        definition: &Value,
    ) -> Option<Vec<Value>> {
        if !VersionGate::SketchCircleDistance.supported(self.ctx.target_version) {
            return None;
        }
        let away = point_line(
            self.position(center)?,
            self.position(line.start?)?,
            self.position(line.end?)?,
        )?;
        if away < radius - COINCIDENT {
            return self.refuse("its line crosses the circle, so the solved sketch shows no gap");
        }
        let gap = (away - radius).max(0.0);
        self.states(definition, gap)?;
        if gap <= COINCIDENT {
            // Touching is a relation, which no parameter can drive.
            if definition.get("parameter").is_some_and(|id| !id.is_null()) {
                return self.refuse("its parameter holds a gap of zero, which is a tangency");
            }
            return Some(vec![
                json!({"type": "tangent", "a": line.index, "b": circle}),
            ]);
        }
        let around = self.construction_circle(center, away);
        let mut out = vec![json!({"type": "tangent", "a": line.index, "b": around})];
        out.extend(self.dimension(
            json!({"type": "circle_circle_distance", "a": circle, "b": around, "value": gap,
                "circles": "nested"}),
            definition,
        ));
        Some(out)
    }

    /// The distance between two points along a line: a construction line runs from one of them
    /// square onto that line, and the other point lies that far from it. The construction line
    /// ends on the measured line, which takes back the freedom of its own end.
    pub(super) fn distance_along(&mut self, definition: &Value) -> Option<Vec<Value>> {
        let (p, q) = (
            self.point(definition.get("first")?)?,
            self.point(definition.get("second")?)?,
        );
        let rail = self.curve(definition.get("line")?, &["line"])?.clone();
        let (from, [u, v]) = (self.position(rail.start?)?, self.direction(&rail)?);
        let square = u * u + v * v;
        if square <= 0.0 {
            return None;
        }
        let foot = |point: usize| {
            let [x, y] = self.position(point)?;
            let t = ((x - from[0]) * u + (y - from[1]) * v) / square;
            Some([from[0] + u * t, from[1] + v * t])
        };
        let (at_p, at_q) = (foot(p)?, foot(q)?);
        let value = distance(at_p, at_q);
        if self.distance_value(definition).is_some() {
            self.states(definition, value)?;
        }
        if value <= COINCIDENT {
            return self.refuse("the solved sketch shows no distance along the line");
        }
        // A point on the line has no square line to it, and one that is only rounded off it would
        // give the construction line any direction. The farther point gives the surest one.
        let off = |point: usize, foot: P2| Some(distance(self.position(point)?, foot));
        let (off_p, off_q) = (off(p, at_p)?, off(q, at_q)?);
        let (corner, other, end) = if off_q >= off_p {
            (q, p, at_q)
        } else {
            (p, q, at_p)
        };
        if off_p.max(off_q) <= GAP {
            return None;
        }
        let end = self.builder.own_point(end);
        let across = self.carrier(corner, end)?;
        let mut out = vec![
            json!({"type": "point_on_curve", "p": end, "c": rail.index}),
            json!({"type": "perpendicular", "a": across, "b": rail.index}),
        ];
        out.extend(self.dimension(
            json!({"type": "point_line_distance", "p": other, "l": across, "value": value}),
            definition,
        ));
        Some(out)
    }

    /// Why the length of the curve `id` is no SolidCraft dimension. `None` for an entity the
    /// sketch does not have.
    pub(super) fn curved_length(&self, id: &Value, definition: &Value) -> Option<String> {
        let measured = match self.shape(id)? {
            Shape::Curve(c) if c.kind == "circle" => {
                Some(self.round(id)?.2 * std::f64::consts::TAU)
            }
            Shape::Curve(c) if c.kind == "arc" => Some(self.round(id)?.2 * self.sweep(c)?),
            _ => None,
        };
        let reason = "SolidCraft has no dimension for the length along a curve";
        Some(match (measured, self.distance_value(definition)) {
            (Some(measured), Some(stated)) => format!(
                "{reason}; the source states {} mm, and the curve is {} mm long",
                shown(stated),
                shown(measured)
            ),
            _ => reason.to_owned(),
        })
    }
}

// Test helpers outside `#[test]` functions are not covered by clippy.toml's test allowances.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests;
