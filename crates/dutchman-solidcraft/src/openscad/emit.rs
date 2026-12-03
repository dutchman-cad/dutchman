//! SolidCraft features for the flattened solids.
//!
//! Every solid is built as its own body and joined, cut or intersected with another body by a
//! Combine, because SolidCraft's own join, cut and intersect options act on every body they
//! touch. When only one body exists, a leaf applies its operation directly, which keeps the
//! common cases (a block with holes) short: one feature per solid.

use std::collections::BTreeSet;

use dutchman_core::Severity;
use serde_json::{json, Map, Value};
use solidcraft_scad::ir::BooleanOp;

use super::flatten::{Expr, Leaf, Profile, Shape};
use super::geometry::{
    add, axis_angle, col, cross, dot, norm, origin, same, scale, snap, square, sub, text, unit, V,
};
use super::sym::{Params, Place, Q};
use super::Notes;
use crate::SolidCraftVersion;

/// The most features one script may write.
pub(crate) const MAX_FEATURES: usize = 20_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    New,
    Join,
    Cut,
    Intersect,
}

impl Op {
    fn word(self) -> &'static str {
        match self {
            Op::New => "new_body",
            Op::Join => "join",
            Op::Cut => "cut",
            Op::Intersect => "intersect",
        }
    }
}

/// A leaf, ready to write: the fields of its body feature and what must come before and after.
struct Plan {
    label: &'static str,
    /// A sketch the feature reads, as the document's sketch feature without its id and name.
    sketch: Option<Value>,
    fields: Map<String, Value>,
    /// A rotation about the origin and then a translation, applied to the new body.
    moved: Option<(V, f64, [Q; 3])>,
    /// A primitive a pattern feature can copy.
    seed: bool,
}

pub(crate) struct Emitter<'a> {
    pub(crate) target: SolidCraftVersion,
    pub(crate) params: &'a Params,
    pub(crate) notes: &'a mut Notes,
    pub(crate) features: Vec<Value>,
    pub(crate) looks: Vec<(String, [f64; 4])>,
    next_id: u64,
    live: Vec<String>,
    bodies: BTreeSet<String>,
    over: bool,
}

fn snap3(v: V) -> V {
    v.map(snap)
}

impl<'a> Emitter<'a> {
    pub(crate) fn new(target: SolidCraftVersion, params: &'a Params, notes: &'a mut Notes) -> Self {
        Self {
            target,
            params,
            notes,
            features: Vec::new(),
            looks: Vec::new(),
            next_id: 1,
            live: Vec::new(),
            bodies: BTreeSet::new(),
            over: false,
        }
    }

    pub(crate) fn next_id(&self) -> u64 {
        self.next_id
    }

    /// Whether the script needed more features than Dutchman writes.
    pub(crate) fn too_big(&self) -> bool {
        self.over
    }

    /// The expression a number is written as, when it depends on the parameters and comes to the
    /// number the script gave once rebuilt from them.
    fn expression(&mut self, q: &Q) -> Option<String> {
        let written = q.expression()?;
        if self.params.agrees(&written, q.v) {
            return Some(written);
        }
        self.notes.push(
            Severity::Degraded,
            "openscad/parameter-expression",
            format!(
                "`{written}` comes to a different number than the script's {} when rebuilt from the parameters, so it is written as that number and editing the parameters will not update it",
                text(snap(q.v))
            ),
        );
        None
    }

    /// A length: the expression over the parameters, else the number in mm.
    fn length(&mut self, q: &Q) -> String {
        self.expression(q)
            .unwrap_or_else(|| format!("{} mm", text(snap(q.v))))
    }

    /// A count: the expression over the parameters, else the number.
    fn count(&mut self, q: &Q, n: usize) -> String {
        self.expression(q).unwrap_or_else(|| n.to_string())
    }

    fn coordinate(&mut self, q: &Q) -> Value {
        match self.expression(q) {
            Some(written) => json!(written),
            None => json!(snap(q.v)),
        }
    }

    /// A point of the model: numbers, with an expression for each coordinate that has one.
    fn point(&mut self, q: &[Q; 3]) -> Value {
        let [x, y, z] = q;
        json!([self.coordinate(x), self.coordinate(y), self.coordinate(z)])
    }

    /// Says that a dimension depends on parameters in a place SolidCraft cannot take them.
    fn unbound(&mut self, q: &Q, what: &str) {
        if let Some(written) = q.expression() {
            self.notes.push(
                Severity::Degraded,
                "openscad/parameter-expression",
                format!(
                    "{what} depends on `{written}`: SolidCraft cannot take that as an expression there, so it is written as its value {} and editing the parameters will not update it",
                    text(snap(q.v))
                ),
            );
        }
    }

    fn id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn push(&mut self, feature: Value) {
        if self.features.len() >= MAX_FEATURES {
            self.over = true;
            return;
        }
        self.features.push(feature);
    }

    fn fresh(&mut self, base: &str) -> String {
        let mut n = 1u32;
        let mut name = base.to_owned();
        while self.bodies.contains(&name) {
            n += 1;
            name = format!("{base} {n}");
        }
        self.bodies.insert(name.clone());
        name
    }

    /// Builds the whole expression as the body `name`.
    pub(crate) fn solid(&mut self, expr: &Expr, name: &str) -> bool {
        let name = self.fresh(name);
        let made = self.build(expr, &name);
        if made {
            let mut colors = Vec::new();
            expr.colors(&mut colors);
            let mut seen: Vec<[f64; 4]> = Vec::new();
            for c in colors.into_iter().flatten() {
                if !seen.contains(&c) {
                    seen.push(c);
                }
            }
            if let Some(first) = seen.first() {
                self.looks.push((name, *first));
            }
            if seen.len() > 1 {
                self.notes.push(
                    Severity::Degraded,
                    "openscad/color-mixed",
                    "the script colors parts of one solid differently; SolidCraft colors a body, so the whole body takes the first color".to_owned(),
                );
            }
        }
        made
    }

    fn build(&mut self, expr: &Expr, body: &str) -> bool {
        if self.over {
            return false;
        }
        match expr {
            Expr::Leaf(leaf) => {
                let Some(plan) = self.plan(leaf) else {
                    return false;
                };
                self.make(plan, Op::New, body);
                true
            }
            Expr::Op(op, kids) => {
                let mut made = false;
                for kid in kids {
                    if !made {
                        made = self.build(kid, body);
                        if !made && *op != BooleanOp::Union {
                            return false;
                        }
                        continue;
                    }
                    let how = match op {
                        BooleanOp::Union => Op::Join,
                        BooleanOp::Difference => Op::Cut,
                        BooleanOp::Intersection => Op::Intersect,
                    };
                    if !self.apply(body, how, kid) && how == Op::Intersect {
                        self.notes.push(
                            Severity::Degraded,
                            "openscad/empty-solid",
                            "an intersection operand could not be built, so the other operands are kept without it".to_owned(),
                        );
                    }
                }
                made
            }
            Expr::Repeat {
                count,
                count_q,
                step,
                first,
            } => {
                if let Some(layout) = self.layout(step, *count, count_q) {
                    if let Expr::Leaf(leaf) = first.as_ref() {
                        if let Some(plan) = self.plan(leaf).filter(|p| p.seed && p.moved.is_none())
                        {
                            let seed = self.make(plan, Op::New, body);
                            if count_q.sym() {
                                // The count can change with its parameter, so the copies are
                                // joined by the pattern itself: a second copy of the shape,
                                // joined to the body, is what the pattern repeats.
                                let again = self.plan(leaf).filter(|p| p.seed && p.moved.is_none());
                                if let Some(again) = again {
                                    let joined = self.make(again, Op::Join, "");
                                    self.pattern(&joined, layout, None);
                                    return true;
                                }
                            }
                            let copies: Vec<String> = (1..*count)
                                .map(|k| self.fresh(&format!("{body} copy {k}")))
                                .collect();
                            self.pattern(&seed, layout, Some(&copies));
                            self.live.extend(copies.iter().cloned());
                            self.combine(body, &copies, Op::Join);
                            return true;
                        }
                    }
                }
                let Some(copies) = self.copies(first, step, *count, count_q) else {
                    return false;
                };
                self.build(&Expr::Op(BooleanOp::Union, copies), body)
            }
        }
    }

    /// The copies of a repeat written out, or `None` when there are too many.
    fn copies(
        &mut self,
        first: &Expr,
        step: &Place,
        count: usize,
        count_q: &Q,
    ) -> Option<Vec<Expr>> {
        if count > MAX_FEATURES {
            self.over = true;
            return None;
        }
        self.unbound(
            count_q,
            "the number of copies in a repeat written out one by one",
        );
        self.notes.push(
            Severity::Info,
            "openscad/pattern-expanded",
            "a repeated shape that SolidCraft's patterns cannot repeat the same way is written out copy by copy".to_owned(),
        );
        (0..count)
            .map(|k| first.placed(&step.power(k)))
            .collect::<Option<Vec<_>>>()
    }

    /// Applies `expr` to the body `target` with `op`; false when nothing could be built.
    fn apply(&mut self, target: &str, op: Op, expr: &Expr) -> bool {
        let alone = matches!(self.live.as_slice(), [only] if only == target);
        if alone && self.direct_ok(expr, op) {
            return self.direct(expr, op);
        }
        let tool = self.fresh("Tool");
        if !self.build(expr, &tool) {
            return false;
        }
        self.combine(target, std::slice::from_ref(&tool), op);
        true
    }

    fn direct_ok(&mut self, expr: &Expr, op: Op) -> bool {
        match expr {
            Expr::Leaf(leaf) => self.plan(leaf).is_some_and(|p| p.moved.is_none()),
            Expr::Op(BooleanOp::Union, kids) => {
                op != Op::Intersect && kids.iter().all(|k| self.direct_ok(k, op))
            }
            Expr::Op(..) => false,
            Expr::Repeat { first, .. } => op != Op::Intersect && self.direct_ok(first, op),
        }
    }

    /// Writes the leaves of `expr` straight onto the one body, with `op`.
    fn direct(&mut self, expr: &Expr, op: Op) -> bool {
        match expr {
            Expr::Leaf(leaf) => match self.plan(leaf) {
                Some(plan) => {
                    self.make(plan, op, "");
                    true
                }
                None => false,
            },
            Expr::Op(_, kids) => {
                let mut any = false;
                for kid in kids {
                    any |= self.direct(kid, op);
                }
                any
            }
            Expr::Repeat {
                count,
                count_q,
                step,
                first,
            } => {
                if let (Some(layout), Expr::Leaf(leaf)) =
                    (self.layout(step, *count, count_q), first.as_ref())
                {
                    if let Some(plan) = self.plan(leaf).filter(|p| p.seed && p.moved.is_none()) {
                        let seed = self.make(plan, op, "");
                        self.pattern(&seed, layout, None);
                        return true;
                    }
                }
                let Some(copies) = self.copies(first, step, *count, count_q) else {
                    return false;
                };
                let mut any = false;
                for copy in &copies {
                    any |= self.direct(copy, op);
                }
                any
            }
        }
    }

    /// The pattern layout that repeats a step `count` times, when SolidCraft has one.
    fn layout(&mut self, step: &Place, count: usize, count_q: &Q) -> Option<Value> {
        let sm = &step.m;
        let (a, b, c, t) = (col(sm, 0), col(sm, 1), col(sm, 2), origin(sm));
        let near = |v: V, w: V| norm(sub(v, w)) < 1e-9;
        if near(a, [1.0, 0.0, 0.0]) && near(b, [0.0, 1.0, 0.0]) && near(c, [0.0, 0.0, 1.0]) {
            let length = norm(t);
            let dir = unit(t)?;
            let along = step
                .t
                .iter()
                .zip(dir)
                .fold(Q::num(0.0), |sum, (q, d)| sum.add(&q.scaled(d)));
            let spacing = if along.sym() {
                along.with_value(length)
            } else {
                Q::num(length)
            };
            return Some(json!({
                "type": "rectangular",
                "dir1": snap3(dir),
                "count1": self.count(count_q, count),
                "spacing1": self.length(&spacing),
            }));
        }
        if !(square(a, b) && square(a, c) && square(b, c))
            || !(same(norm(a), 1.0) && same(norm(b), 1.0) && same(norm(c), 1.0))
            || dot(a, cross(b, c)) < 0.0
        {
            return None;
        }
        let (axis, angle) = axis_angle([a, b, c])?;
        let along = dot(t, axis);
        if along.abs() > 1e-9 * norm(t).max(1.0) {
            return None;
        }
        let helper = if axis[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let u = unit(cross(axis, cross(helper, axis)))?;
        let v = cross(axis, u);
        let (tu, tv) = (dot(t, u), dot(t, v));
        let (cos, sin) = (angle.cos(), angle.sin());
        let k = 2.0 * (1.0 - cos);
        let pivot = add(
            scale(u, ((1.0 - cos) * tu - sin * tv) / k),
            scale(v, (sin * tu + (1.0 - cos) * tv) / k),
        );
        let turn = std::f64::consts::TAU;
        let full = (angle * count as f64 - turn).abs() < 1e-9;
        let degrees = if full {
            360.0
        } else if angle * (count as f64 - 1.0) < turn - 1e-9 {
            (angle * (count as f64 - 1.0)).to_degrees()
        } else {
            return None;
        };
        // Around a full turn the copies share the circle however many there are, so the count
        // can follow its parameter; along an arc the angle depends on it.
        let count_text = if full {
            self.count(count_q, count)
        } else {
            self.unbound(count_q, "the number of copies around an arc");
            count.to_string()
        };
        Some(json!({
            "type": "circular",
            "origin": snap3(pivot),
            "axis": snap3(axis),
            "count": count_text,
            "angle": format!("{} deg", text(snap(degrees))),
        }))
    }

    fn pattern(&mut self, seed: &str, layout: Value, copies: Option<&[String]>) {
        let id = self.id();
        let mut feature = json!({
            "id": id,
            "name": format!("Pattern {id}"),
            "type": "pattern",
            "suppressed": false,
            "features": [seed],
            "pattern": layout,
        });
        if let (Some(names), Some(fields)) = (copies, feature.as_object_mut()) {
            fields.insert("body_names".to_owned(), json!(names));
        }
        self.push(feature);
    }

    fn combine(&mut self, target: &str, tools: &[String], op: Op) {
        let id = self.id();
        self.push(json!({
            "id": id,
            "name": format!("Combine {id}"),
            "type": "combine",
            "suppressed": false,
            "target": target,
            "tools": tools,
            "operation": op.word(),
            "keep_tools": false,
        }));
        self.live.retain(|body| !tools.contains(body));
    }

    /// Writes a planned leaf; returns the name of its body feature.
    fn make(&mut self, plan: Plan, op: Op, body: &str) -> String {
        if let Some(mut sketch) = plan.sketch {
            let id = self.id();
            if let Some(fields) = sketch.as_object_mut() {
                fields.insert("id".to_owned(), json!(id));
                fields.insert("name".to_owned(), json!(format!("Profile {id}")));
                fields.insert("type".to_owned(), json!("sketch"));
                fields.insert("suppressed".to_owned(), json!(false));
            }
            self.push(sketch);
            let mut fields = plan.fields;
            fields.insert("sketch".to_owned(), json!(id));
            return self.finish(plan.label, fields, plan.moved, op, body);
        }
        self.finish(plan.label, plan.fields, plan.moved, op, body)
    }

    fn finish(
        &mut self,
        label: &'static str,
        fields: Map<String, Value>,
        moved: Option<(V, f64, [Q; 3])>,
        op: Op,
        body: &str,
    ) -> String {
        let id = self.id();
        let name = format!("{label} {id}");
        let mut feature = Map::new();
        feature.insert("id".to_owned(), json!(id));
        feature.insert("name".to_owned(), json!(name));
        feature.insert("suppressed".to_owned(), json!(false));
        feature.insert("operation".to_owned(), json!(op.word()));
        feature.extend(fields);
        if op == Op::New {
            feature.insert("body_names".to_owned(), json!([body]));
            self.live.push(body.to_owned());
        }
        self.push(Value::Object(feature));
        if let Some((axis, angle, translate)) = moved {
            let id = self.id();
            let translate = translate.map(|q| self.length(&q));
            let mut mv = json!({
                "id": id,
                "name": format!("Place {id}"),
                "type": "move",
                "suppressed": false,
                "bodies": [body],
                "translate": translate,
                "copy": false,
            });
            if let Some(fields) = mv.as_object_mut() {
                fields.insert("rotate_axis".to_owned(), json!(snap3(axis)));
                fields.insert("angle".to_owned(), json!(format!("{} rad", text(angle))));
            }
            self.push(mv);
        }
        name
    }

    fn old_target(&mut self, what: &str, need: &str) {
        self.notes.push(
            Severity::Dropped,
            "openscad/target-too-old",
            format!("{what} needs SolidCraft {need} or newer, so it is left out of a design for an older SolidCraft"),
        );
    }

    /// A leaf as SolidCraft features, or `None` (after saying why) when SolidCraft has none.
    fn plan(&mut self, leaf: &Leaf) -> Option<Plan> {
        let place = &leaf.m;
        let m = &place.m;
        let (c1, c2, c3, t) = (col(m, 0), col(m, 1), col(m, 2), origin(m));
        let (l1, l2, l3) = (norm(c1), norm(c2), norm(c3));
        if !(l1 > 1e-12 && l2 > 1e-12 && l3 > 1e-12) {
            self.notes.push(
                Severity::Dropped,
                "openscad/empty-solid",
                "a transform flattens a solid to nothing, so it is left out".to_owned(),
            );
            return None;
        }
        let orthogonal = square(c1, c2) && square(c1, c3) && square(c2, c3);
        match &leaf.shape {
            Shape::Box { lo, size } => {
                if !orthogonal {
                    self.sheared("a box");
                }
                self.plan_box(lo, size, place, [c1, c2, c3], [l1, l2, l3])
            }
            Shape::Cyl { z0, h, r1, r2 } => {
                let round = same(l1, l2) && square(c1, c3) && square(c2, c3) && square(c1, c2);
                if !round {
                    self.sheared("a cylinder");
                }
                self.plan_cyl(place, [z0, h, r1, r2], (l1 + l2) / 2.0, l3)
            }
            Shape::Sphere { r } => {
                if !(orthogonal && same(l1, l2) && same(l2, l3)) {
                    self.sheared("a sphere");
                }
                let mut fields = Map::new();
                fields.insert("type".to_owned(), json!("sphere"));
                let center = self.point(&place.t);
                fields.insert("center".to_owned(), center);
                let s = (l1 + l2 + l3) / 3.0;
                let radius = self.length(&r.scaled(s));
                fields.insert("radius".to_owned(), json!(radius));
                Some(Plan {
                    label: "Sphere",
                    sketch: None,
                    fields,
                    moved: None,
                    seed: true,
                })
            }
            Shape::Prism { loops, z0, h } => self.plan_prism(place, loops, z0, h, (c1, c2, c3)),
            Shape::Revolve { profile, angle } => {
                self.plan_revolve(profile, *angle, place, (c1, c2, c3), t, (l1, l2, l3))
            }
        }
    }

    fn sheared(&mut self, what: &str) {
        self.notes.push(
            Severity::Degraded,
            "openscad/non-rigid-transform",
            format!("{what} that a scale or skew stretches unevenly keeps the closest upright shape: SolidCraft's primitives scale evenly"),
        );
    }

    fn plan_box(
        &mut self,
        lo: &[Q; 3],
        size: &[Q; 3],
        place: &Place,
        cols: [V; 3],
        lengths: [f64; 3],
    ) -> Option<Plan> {
        let [c1, c2, _] = cols;
        let f1 = unit(c1)?;
        let f2 = unit(sub(c2, scale(f1, dot(c2, f1))))?;
        let f3 = cross(f1, f2);
        let frame = [f1, f2, f3];
        // The edge lengths, as the parameters give them when the box is not stretched.
        let edges: Vec<Q> = size.iter().zip(lengths).map(|(q, l)| q.scaled(l)).collect();
        // Where the box's low corner is, and which way each edge runs.
        let mut start = place.apply(lo);
        for (j, f) in frame.iter().enumerate() {
            let (Some(q), Some(c)) = (size.get(j), cols.get(j)) else {
                continue;
            };
            if dot(scale(*c, q.v), *f) < 0.0 {
                start = add3(&start, &scale3(q, *c));
            }
        }
        // The frame lies along the model axes when each of its vectors does.
        let axis_of = |f: V| -> Option<(usize, f64)> {
            let mut found = None;
            for (i, v) in f.iter().enumerate() {
                if same(v.abs(), 1.0) {
                    if found.is_some() {
                        return None;
                    }
                    found = Some((i, v.signum()));
                } else if v.abs() > 1e-9 {
                    return None;
                }
            }
            found
        };
        let axes: Option<Vec<(usize, f64)>> = frame.iter().map(|f| axis_of(*f)).collect();
        let mut fields = Map::new();
        fields.insert("type".to_owned(), json!("box"));
        if let Some(axes) = axes.filter(|a| {
            let mut used: Vec<usize> = a.iter().map(|(i, _)| *i).collect();
            used.sort_unstable();
            used == [0, 1, 2]
        }) {
            let mut corner = start;
            let mut dims = [String::new(), String::new(), String::new()];
            for (j, (axis, sign)) in axes.iter().enumerate() {
                let (Some(edge), Some(slot), Some(c)) =
                    (edges.get(j), dims.get_mut(*axis), corner.get_mut(*axis))
                else {
                    continue;
                };
                *slot = self.length(edge);
                if *sign < 0.0 {
                    *c = c.add(&edge.scaled(-1.0));
                }
            }
            let [length, width, height] = dims;
            let corner = self.point(&corner);
            fields.insert("corner".to_owned(), corner);
            fields.insert("length".to_owned(), json!(length));
            fields.insert("width".to_owned(), json!(width));
            fields.insert("height".to_owned(), json!(height));
            return Some(Plan {
                label: "Box",
                sketch: None,
                fields,
                moved: None,
                seed: true,
            });
        }
        if !crate::VersionGate::MoveBody.supported(self.target) {
            self.old_target("a box turned off the model axes", "0.45");
            return None;
        }
        let (axis, angle) = axis_angle(frame)?;
        fields.insert("corner".to_owned(), json!([0.0, 0.0, 0.0]));
        for (name, edge) in ["length", "width", "height"].into_iter().zip(&edges) {
            let written = self.length(edge);
            fields.insert(name.to_owned(), json!(written));
        }
        Some(Plan {
            label: "Box",
            sketch: None,
            fields,
            moved: Some((axis, angle, start)),
            seed: false,
        })
    }

    /// A cylinder or cone from its `[z0, h, r1, r2]`.
    fn plan_cyl(&mut self, place: &Place, dims: [&Q; 4], radial: f64, along: f64) -> Option<Plan> {
        let [z0, h, r1, r2] = dims;
        let base_q = place.apply(&[Q::num(0.0), Q::num(0.0), z0.clone()]);
        let top_q = place.apply(&[Q::num(0.0), Q::num(0.0), z0.add(h)]);
        let base = base_q.clone().map(|q| q.v);
        let top = top_q.clone().map(|q| q.v);
        let span = sub(top, base);
        let height = norm(span);
        let axis = unit(span)?;
        let height_text = if same(along, 1.0) {
            self.length(h)
        } else {
            format!("{} mm", text(snap(height)))
        };
        let mut fields = Map::new();
        if same(r1.v, r2.v) {
            fields.insert("type".to_owned(), json!("cylinder"));
            let point = self.point(&base_q);
            fields.insert("base".to_owned(), point);
            fields.insert("axis".to_owned(), json!(snap3(axis)));
            let radius = self.length(&r1.scaled(radial));
            fields.insert("radius".to_owned(), json!(radius));
            fields.insert("height".to_owned(), json!(height_text));
            return Some(Plan {
                label: "Cylinder",
                sketch: None,
                fields,
                moved: None,
                seed: true,
            });
        }
        // SolidCraft's cone needs a positive radius at its base, so a point at the base stands
        // on the other end.
        let (base_q, axis, wide, narrow) = if r1.v <= 0.0 {
            (top_q, scale(axis, -1.0), r2, r1)
        } else {
            (base_q, axis, r1, r2)
        };
        fields.insert("type".to_owned(), json!("cone"));
        let point = self.point(&base_q);
        fields.insert("base".to_owned(), point);
        fields.insert("axis".to_owned(), json!(snap3(axis)));
        let radius = self.length(&wide.scaled(radial));
        fields.insert("radius".to_owned(), json!(radius));
        let top_radius = if narrow.v <= 0.0 {
            "0 mm".to_owned()
        } else {
            self.length(&narrow.scaled(radial))
        };
        fields.insert("top_radius".to_owned(), json!(top_radius));
        fields.insert("height".to_owned(), json!(height_text));
        Some(Plan {
            label: "Cone",
            sketch: None,
            fields,
            moved: None,
            seed: true,
        })
    }

    fn plan_prism(
        &mut self,
        place: &Place,
        loops: &[Vec<[Q; 2]>],
        z0: &Q,
        h: &Q,
        cols: (V, V, V),
    ) -> Option<Plan> {
        let (c1, c2, c3) = cols;
        let normal = unit(cross(c1, c2))?;
        let normal = if dot(c3, normal) < 0.0 {
            scale(normal, -1.0)
        } else {
            normal
        };
        let lift = dot(c3, normal);
        if norm(cross(c3, normal)) > 1e-9 * norm(c3).max(1e-12) {
            self.sheared("a profile");
        }
        let x_dir = unit(c1)?;
        let y_dir = cross(normal, x_dir);
        // Where the profile's plane starts. A plane's origin is a plain point, so what depends on
        // the parameters along the plane moves the profile's points instead; what depends on
        // them along the normal (a centered extrusion's start) stays a number.
        let start = place.apply(&[Q::num(0.0), Q::num(0.0), z0.clone()]);
        let mut origin_v = start.clone().map(|q| q.v);
        let mut shift = (Q::num(0.0), Q::num(0.0));
        let mut distance_follows = true;
        if start.iter().any(Q::sym) {
            let (u, v, n) = (
                dot3(&start, x_dir),
                dot3(&start, y_dir),
                dot3(&start, normal),
            );
            origin_v = sub(origin_v, add(scale(x_dir, u.v), scale(y_dir, v.v)));
            shift = (u, v);
            if n.sym() {
                self.unbound(&n, "where an extrusion starts along its direction");
                distance_follows = false;
            }
        }
        let (shift_u, shift_v) = shift;
        let (xa, xb) = (dot(c1, x_dir), dot(c2, x_dir));
        let (ya, yb) = (dot(c1, y_dir), dot(c2, y_dir));
        let (curves, points, rings) = self.sketch_loops(loops, |p| {
            [
                p[0].scaled(xa).add(&p[1].scaled(xb)).add(&shift_u),
                p[0].scaled(ya).add(&p[1].scaled(yb)).add(&shift_v),
            ]
        });
        let distance = if same(lift, 1.0) && distance_follows {
            self.length(h)
        } else {
            format!("{} mm", text(snap(h.v * lift)))
        };
        let flat: Vec<Vec<[f64; 2]>> = loops
            .iter()
            .map(|ring| ring.iter().map(|p| [p[0].v, p[1].v]).collect())
            .collect();
        let mut fields = Map::new();
        fields.insert("type".to_owned(), json!("extrude"));
        fields.insert("profiles".to_owned(), selector(&flat, &rings));
        fields.insert(
            "extent".to_owned(),
            json!({"direction": "positive", "distance": distance}),
        );
        Some(Plan {
            label: "Extrude",
            sketch: Some(json!({
                "plane": {"type": "custom", "plane": {
                    "origin": snap3(origin_v), "x_dir": snap3(x_dir), "y_dir": snap3(y_dir)}},
                "sketch": {"points": points, "curves": curves, "constraints": []},
            })),
            fields,
            moved: None,
            seed: false,
        })
    }

    fn plan_revolve(
        &mut self,
        profile: &Profile,
        angle: f64,
        place: &Place,
        cols: (V, V, V),
        t: V,
        lengths: (f64, f64, f64),
    ) -> Option<Plan> {
        let (c1, c2, c3) = cols;
        let (l1, l2, l3) = lengths;
        if !(square(c1, c3) && square(c2, c3) && square(c1, c2) && same(l1, l2)) {
            self.sheared("a revolved profile");
        }
        for q in &place.t {
            self.unbound(q, "where a rotate_extrude sits (its axis)");
        }
        let x_dir = unit(c1)?;
        let y_dir = unit(c3)?;
        let normal = cross(x_dir, y_dir);
        // SolidCraft turns toward the sketch normal; OpenSCAD turns from local x toward local y.
        let sign = if dot(unit(c2)?, normal) >= 0.0 {
            1.0
        } else {
            -1.0
        };
        let full = same(angle, 360.0);
        let sweep = if full {
            "360 deg".to_owned()
        } else {
            format!("{} deg", text(snap(sign * angle)))
        };
        let (curves, points, rings) = match profile {
            Profile::Loops(loops) => {
                self.sketch_loops(loops, |p| [p[0].scaled(l1), p[1].scaled(l3)])
            }
            Profile::Circle { center, r } => {
                if !same(l1, l3) {
                    self.sheared("a revolved circle");
                }
                self.unbound(r, "the radius of a revolved circle");
                let point = self.point2(
                    "p1".to_owned(),
                    &center[0].scaled(l1),
                    &center[1].scaled(l3),
                );
                let points = vec![
                    json!({"id": "origin", "fixed": true, "pos": [0.0, 0.0]}),
                    point,
                ];
                let curves = vec![json!({
                    "id": "c1", "construction": false, "type": "circle", "c": 1, "r": snap(r.v * l1)})];
                (curves, points, vec![vec!["c1".to_owned()]])
            }
        };
        let mut fields = Map::new();
        fields.insert("type".to_owned(), json!("revolve"));
        let flat: Vec<Vec<[f64; 2]>> = match profile {
            Profile::Loops(loops) => loops
                .iter()
                .map(|ring| ring.iter().map(|p| [p[0].v, p[1].v]).collect())
                .collect(),
            Profile::Circle { .. } => Vec::new(),
        };
        fields.insert("profiles".to_owned(), selector(&flat, &rings));
        fields.insert(
            "axis".to_owned(),
            json!({"type": "line", "origin": snap3(t), "dir": snap3(y_dir)}),
        );
        fields.insert("angle".to_owned(), json!(sweep));
        fields.insert("convention".to_owned(), json!("sketch_normal"));
        Some(Plan {
            label: "Revolve",
            sketch: Some(json!({
                "plane": {"type": "custom", "plane": {
                    "origin": snap3(t), "x_dir": snap3(x_dir), "y_dir": snap3(y_dir)}},
                "sketch": {"points": points, "curves": curves, "constraints": []},
            })),
            fields,
            moved: None,
            seed: false,
        })
    }

    /// A sketch point: where it is, and when its coordinates depend on the parameters, the
    /// expressions that place it (a fixed point, put where they come to).
    fn point2(&mut self, id: String, x: &Q, y: &Q) -> Value {
        let (ex, ey) = (self.expression(x), self.expression(y));
        let mut point = json!({"id": id, "fixed": false, "pos": [snap(x.v), snap(y.v)]});
        if ex.is_some() || ey.is_some() {
            let mut exprs = Map::new();
            if let Some(written) = ex {
                exprs.insert("x".to_owned(), json!(written));
            }
            if let Some(written) = ey {
                exprs.insert("y".to_owned(), json!(written));
            }
            if let Some(fields) = point.as_object_mut() {
                fields.insert("fixed".to_owned(), json!(true));
                fields.insert("exprs".to_owned(), Value::Object(exprs));
            }
        }
        point
    }

    /// The points, line curves and curve-id loops of closed polygons, each point given by `to`.
    fn sketch_loops(
        &mut self,
        loops: &[Vec<[Q; 2]>],
        to: impl Fn(&[Q; 2]) -> [Q; 2],
    ) -> (Vec<Value>, Vec<Value>, Vec<Vec<String>>) {
        let mut points = vec![json!({"id": "origin", "fixed": true, "pos": [0.0, 0.0]})];
        let mut curves = Vec::new();
        let mut rings = Vec::new();
        for ring in loops {
            let first = points.len();
            for p in ring {
                let [x, y] = to(p);
                let id = format!("p{}", points.len());
                let point = self.point2(id, &x, &y);
                points.push(point);
            }
            let mut ids = Vec::new();
            let count = ring.len();
            for i in 0..count {
                let id = format!("l{}", curves.len() + 1);
                let a = first + i;
                let b = first + (i + 1) % count;
                curves
                    .push(json!({"id": id, "construction": false, "type": "line", "a": a, "b": b}));
                ids.push(id);
            }
            rings.push(ids);
        }
        (curves, points, rings)
    }
}

/// `q` scaled by each coordinate of `v`.
fn scale3(q: &Q, v: V) -> [Q; 3] {
    v.map(|c| q.scaled(c))
}

fn add3(a: &[Q; 3], b: &[Q; 3]) -> [Q; 3] {
    let [a0, a1, a2] = a;
    let [b0, b1, b2] = b;
    [a0.add(b0), a1.add(b1), a2.add(b2)]
}

/// The dot product of a point's coordinates with a direction.
fn dot3(q: &[Q; 3], d: V) -> Q {
    q.iter()
        .zip(d)
        .fold(Q::num(0.0), |sum, (c, k)| sum.add(&c.scaled(k)))
}

/// Whether `p` is inside the polygon `ring` (crossing number).
fn inside(p: [f64; 2], ring: &[[f64; 2]]) -> bool {
    let mut crossings = false;
    let mut previous = ring.last();
    for current in ring {
        if let Some(before) = previous {
            let ([x1, y1], [x2, y2]) = (*before, *current);
            if (y1 > p[1]) != (y2 > p[1]) && p[0] < (x2 - x1) * (p[1] - y1) / (y2 - y1) + x1 {
                crossings = !crossings;
            }
        }
        previous = Some(current);
    }
    crossings
}

/// The profile selection for sketch loops: one loop as it is; several as outlines with the loops
/// inside them as holes (OpenSCAD fills by even-odd nesting).
fn selector(loops: &[Vec<[f64; 2]>], rings: &[Vec<String>]) -> Value {
    if rings.len() <= 1 || loops.len() != rings.len() {
        return json!({"type": "curves", "loops": rings});
    }
    let first = |i: usize| loops.get(i).and_then(|ring| ring.first()).copied();
    let contains = |outer: usize, inner: usize| match (first(inner), loops.get(outer)) {
        (Some(p), Some(ring)) if outer != inner => inside(p, ring),
        _ => false,
    };
    let depth: Vec<usize> = (0..loops.len())
        .map(|i| (0..loops.len()).filter(|j| contains(*j, i)).count())
        .collect();
    let mut profiles = Vec::new();
    for (i, ring) in rings.iter().enumerate() {
        if depth.get(i).is_none_or(|d| d % 2 == 1) {
            continue;
        }
        let holes: Vec<&Vec<String>> = rings
            .iter()
            .enumerate()
            .filter(|(h, _)| {
                depth
                    .get(*h)
                    .zip(depth.get(i))
                    .is_some_and(|(dh, di)| *dh == di + 1)
                    && contains(i, *h)
            })
            .map(|(_, hole)| hole)
            .collect();
        profiles.push(json!({"outer": ring, "holes": holes}));
    }
    json!({"type": "whole_boundaries", "profiles": profiles})
}
