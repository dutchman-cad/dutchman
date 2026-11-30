//! The OpenSCAD tree, flattened to solids: every primitive carries its whole placement, so
//! later stages never walk transforms. Two-dimensional shapes are pushed through their
//! extrusion, which is exact for twist-free, scale-free extrusions: the extrusion of a boolean
//! of profiles is the boolean of the extrusions.

use dutchman_core::Severity;
use solidcraft_scad::ir::{BooleanOp, Node, Primitive2, Primitive3, Value};

use super::geometry::{apply2, col, conjugate, finite, invert, mul, power, same, IDENTITY, M, V};
use super::Notes;

/// What a leaf of the flattened tree is, in its own frame (before its placement).
#[derive(Clone, Debug)]
pub(crate) enum Shape {
    /// An axis-aligned box from `lo` with edge lengths `size`.
    Box {
        lo: V,
        size: V,
    },
    /// A cylinder or cone standing on `z0` along local Z, with radii at its two ends.
    Cyl {
        z0: f64,
        h: f64,
        r1: f64,
        r2: f64,
    },
    Sphere {
        r: f64,
    },
    /// A planar profile (loops in local xy, even-odd) swept from `z0` up by `h`.
    Prism {
        loops: Vec<Vec<[f64; 2]>>,
        z0: f64,
        h: f64,
    },
    /// A profile in the local xz half plane (x is the radius) swept about local Z.
    Revolve {
        profile: Profile,
        angle: f64,
    },
}

#[derive(Clone, Debug)]
pub(crate) enum Profile {
    Loops(Vec<Vec<[f64; 2]>>),
    Circle { center: [f64; 2], r: f64 },
}

#[derive(Clone, Debug)]
pub(crate) struct Leaf {
    pub(crate) shape: Shape,
    /// Local frame to model.
    pub(crate) m: M,
    pub(crate) color: Option<[f64; 4]>,
}

#[derive(Clone, Debug)]
pub(crate) enum Expr {
    Leaf(Leaf),
    Op(BooleanOp, Vec<Expr>),
    /// `count` copies of `first`; copy `k` is `step^k` applied to it, in model space.
    Repeat {
        count: usize,
        step: M,
        first: Box<Expr>,
    },
}

impl Expr {
    /// The expression with `by` applied to every leaf and carried into every repeat's step.
    pub(crate) fn placed(&self, by: &M) -> Option<Expr> {
        Some(match self {
            Expr::Leaf(leaf) => Expr::Leaf(Leaf {
                shape: leaf.shape.clone(),
                m: mul(by, &leaf.m),
                color: leaf.color,
            }),
            Expr::Op(op, kids) => Expr::Op(
                op.clone(),
                kids.iter()
                    .map(|kid| kid.placed(by))
                    .collect::<Option<Vec<_>>>()?,
            ),
            Expr::Repeat { count, step, first } => Expr::Repeat {
                count: *count,
                step: conjugate(by, step)?,
                first: Box::new(first.placed(by)?),
            },
        })
    }

    /// Every leaf's colour, in order.
    pub(crate) fn colors(&self, out: &mut Vec<Option<[f64; 4]>>) {
        match self {
            Expr::Leaf(leaf) => out.push(leaf.color),
            Expr::Op(_, kids) => kids.iter().for_each(|kid| kid.colors(out)),
            Expr::Repeat { first, .. } => first.colors(out),
        }
    }
}

/// A 2D tree, with each profile's placement in the frame of the extrusion.
enum T2 {
    Leaf {
        shape: Primitive2,
        m: M,
        color: Option<[f64; 4]>,
    },
    Op(BooleanOp, Vec<T2>),
    Repeat {
        count: usize,
        step: M,
        first: Box<T2>,
    },
}

pub(crate) struct Flatten<'a> {
    pub(crate) notes: &'a mut Notes,
    /// The most copies of a pattern that are written out one by one.
    pub(crate) budget: usize,
}

fn positive(v: f64) -> bool {
    v.is_finite() && v > 0.0
}

impl Flatten<'_> {
    fn lose(&mut self, severity: Severity, code: &'static str, detail: impl Into<String>) {
        self.notes.push(severity, code, detail.into());
    }

    /// The solid a 3D node builds under `m`, or `None` when nothing of it can be kept.
    pub(crate) fn node(&mut self, node: &Node, m: &M, color: Option<[f64; 4]>) -> Option<Expr> {
        match node {
            Node::Primitive3 { shape, .. } => self.primitive(shape, m, color),
            Node::Primitive2 { .. } => {
                self.lose(
                    Severity::Dropped,
                    "openscad/flat-shape",
                    "a 2D shape outside linear_extrude or rotate_extrude has no solid, so it is left out",
                );
                None
            }
            Node::Transform { matrix, child } => {
                let placed = mul(m, matrix);
                if !finite(&placed) {
                    self.lose(
                        Severity::Dropped,
                        "openscad/empty-solid",
                        "a transform leaves the range of numbers, so its solid is left out",
                    );
                    return None;
                }
                if invert(&placed).is_none() {
                    self.lose(
                        Severity::Dropped,
                        "openscad/empty-solid",
                        "a transform flattens its solid to nothing, so it is left out",
                    );
                    return None;
                }
                self.node(child, &placed, color)
            }
            Node::Color { rgba, child } => {
                let own = rgba.iter().all(|v| v.is_finite()).then_some(*rgba);
                self.node(child, m, own.or(color))
            }
            Node::Boolean { op, children } => self.boolean(op, children, m, color),
            Node::LinearExtrude {
                height,
                center,
                twist,
                scale,
                child2d,
                ..
            } => {
                if !same(*twist, 0.0) {
                    self.lose(
                        Severity::Degraded,
                        "openscad/extrude-twist",
                        "linear_extrude with a twist is kept as a straight extrusion: SolidCraft's extrude has no twist",
                    );
                }
                if !(same(scale[0], 1.0) && same(scale[1], 1.0)) {
                    self.lose(
                        Severity::Degraded,
                        "openscad/extrude-scale",
                        "linear_extrude with a scale is kept at its start size: SolidCraft's extrude has no end scale",
                    );
                }
                if !positive(*height) {
                    self.lose(
                        Severity::Dropped,
                        "openscad/empty-solid",
                        "a linear_extrude with no height builds no solid, so it is left out",
                    );
                    return None;
                }
                let tree = self.tree2(child2d, &IDENTITY, color)?;
                self.extruded(&tree, m, *height, *center)
            }
            Node::RotateExtrude { angle, child2d } => {
                let sweep = if *angle > 360.0 { 360.0 } else { *angle };
                if !positive(sweep) {
                    self.lose(
                        Severity::Dropped,
                        "openscad/empty-solid",
                        "a rotate_extrude with no sweep builds no solid, so it is left out",
                    );
                    return None;
                }
                let tree = self.tree2(child2d, &IDENTITY, color)?;
                self.revolved(&tree, m, sweep, &IDENTITY)
            }
            Node::Projection { .. } => {
                self.lose(
                    Severity::Dropped,
                    "openscad/projection",
                    "projection is not converted: SolidCraft has no feature that flattens a solid to a profile, so it is left out",
                );
                None
            }
            Node::Pattern {
                count, step, child, ..
            } => {
                let first = self.node(child, m, color)?;
                self.repeat(*count, step, m, first)
            }
            Node::Unsupported {
                kind,
                reason,
                children,
            } => {
                let kept: Vec<Expr> = children
                    .iter()
                    .filter_map(|child| self.node(child, m, color))
                    .collect();
                self.stand_in(kind, reason, kept)
            }
        }
    }

    fn stand_in(&mut self, kind: &str, reason: &str, kept: Vec<Expr>) -> Option<Expr> {
        let reason = reason.trim_end_matches('.');
        if kept.is_empty() {
            self.lose(
                Severity::Dropped,
                "openscad/unsupported-dropped",
                format!("{kind} is not converted ({reason}) and holds no solid to keep, so it is left out"),
            );
            return None;
        }
        self.lose(
            Severity::Degraded,
            "openscad/unsupported-kept",
            format!("{kind} is not converted ({reason}): the solids inside it are kept as they are, without {kind} applied"),
        );
        Some(union(kept))
    }

    fn boolean(
        &mut self,
        op: &BooleanOp,
        children: &[Node],
        m: &M,
        color: Option<[f64; 4]>,
    ) -> Option<Expr> {
        let mut kids: Vec<Option<Expr>> = children
            .iter()
            .map(|child| self.node(child, m, color))
            .collect();
        match op {
            BooleanOp::Union => {
                let kept: Vec<Expr> = kids.into_iter().flatten().collect();
                (!kept.is_empty()).then(|| union(kept))
            }
            BooleanOp::Difference => {
                if kids.is_empty() {
                    return None;
                }
                let first = kids.remove(0)?;
                let rest: Vec<Expr> = kids.into_iter().flatten().collect();
                if rest.is_empty() {
                    return Some(first);
                }
                let mut all = vec![first];
                all.extend(rest);
                Some(Expr::Op(BooleanOp::Difference, all))
            }
            BooleanOp::Intersection => {
                let total = kids.len();
                let kept: Vec<Expr> = kids.into_iter().flatten().collect();
                if kept.len() != total {
                    self.lose(
                        Severity::Dropped,
                        "openscad/empty-solid",
                        "an intersection with an operand that builds no solid is empty, so it is left out",
                    );
                    return None;
                }
                match kept.len() {
                    0 => None,
                    1 => kept.into_iter().next(),
                    _ => Some(Expr::Op(BooleanOp::Intersection, kept)),
                }
            }
        }
    }

    fn repeat(&mut self, count: usize, step: &M, m: &M, first: Expr) -> Option<Expr> {
        if count == 0 {
            return None;
        }
        if count == 1 {
            return Some(first);
        }
        let Some(world) = conjugate(m, step) else {
            self.lose(
                Severity::Dropped,
                "openscad/empty-solid",
                "a pattern in a flattened frame is left out",
            );
            return None;
        };
        Some(Expr::Repeat {
            count,
            step: world,
            first: Box::new(first),
        })
    }

    fn primitive(&mut self, shape: &Primitive3, m: &M, color: Option<[f64; 4]>) -> Option<Expr> {
        let leaf = |shape| {
            Some(Expr::Leaf(Leaf {
                shape,
                m: *m,
                color,
            }))
        };
        match shape {
            Primitive3::Cube { size, center } => {
                if !size.iter().all(|s| positive(*s)) {
                    self.lose(
                        Severity::Dropped,
                        "openscad/empty-solid",
                        "a cube with no volume builds no solid, so it is left out",
                    );
                    return None;
                }
                let lo = if *center {
                    [-size[0] / 2.0, -size[1] / 2.0, -size[2] / 2.0]
                } else {
                    [0.0; 3]
                };
                leaf(Shape::Box { lo, size: *size })
            }
            Primitive3::Sphere { r } => {
                if !positive(*r) {
                    self.lose(
                        Severity::Dropped,
                        "openscad/empty-solid",
                        "a sphere with no radius builds no solid, so it is left out",
                    );
                    return None;
                }
                leaf(Shape::Sphere { r: *r })
            }
            Primitive3::Cylinder { h, r1, r2, center } => {
                let radii = r1.is_finite()
                    && r2.is_finite()
                    && *r1 >= 0.0
                    && *r2 >= 0.0
                    && (*r1 > 0.0 || *r2 > 0.0);
                if !positive(*h) || !radii {
                    self.lose(
                        Severity::Dropped,
                        "openscad/empty-solid",
                        "a cylinder with no height or no radius builds no solid, so it is left out",
                    );
                    return None;
                }
                leaf(Shape::Cyl {
                    z0: if *center { -h / 2.0 } else { 0.0 },
                    h: *h,
                    r1: *r1,
                    r2: *r2,
                })
            }
            Primitive3::Polyhedron { .. } => {
                self.lose(
                    Severity::Dropped,
                    "openscad/polyhedron",
                    "polyhedron is not converted: SolidCraft has no polyhedron feature and Dutchman does not build faceted solids, so it is left out. Export it from OpenSCAD as STL and open that in SolidCraft",
                );
                None
            }
        }
    }

    fn tree2(&mut self, node: &Node, m: &M, color: Option<[f64; 4]>) -> Option<T2> {
        match node {
            Node::Primitive2 { shape, .. } => Some(T2::Leaf {
                shape: shape.clone(),
                m: *m,
                color,
            }),
            Node::Transform { matrix, child } => {
                let placed = mul(m, matrix);
                if !finite(&placed) {
                    return None;
                }
                self.tree2(child, &placed, color)
            }
            Node::Color { rgba, child } => {
                let own = rgba.iter().all(|v| v.is_finite()).then_some(*rgba);
                self.tree2(child, m, own.or(color))
            }
            Node::Boolean { op, children } => {
                let mut kids: Vec<Option<T2>> = children
                    .iter()
                    .map(|child| self.tree2(child, m, color))
                    .collect();
                match op {
                    BooleanOp::Union => {
                        let kept: Vec<T2> = kids.into_iter().flatten().collect();
                        (!kept.is_empty()).then_some(T2::Op(BooleanOp::Union, kept))
                    }
                    BooleanOp::Difference => {
                        if kids.is_empty() {
                            return None;
                        }
                        let first = kids.remove(0)?;
                        let mut all = vec![first];
                        all.extend(kids.into_iter().flatten());
                        Some(T2::Op(BooleanOp::Difference, all))
                    }
                    BooleanOp::Intersection => {
                        let total = kids.len();
                        let kept: Vec<T2> = kids.into_iter().flatten().collect();
                        (kept.len() == total && !kept.is_empty())
                            .then_some(T2::Op(BooleanOp::Intersection, kept))
                    }
                }
            }
            Node::Pattern {
                count, step, child, ..
            } => {
                let first = self.tree2(child, m, color)?;
                if *count == 0 {
                    return None;
                }
                let local = conjugate(m, step)?;
                Some(T2::Repeat {
                    count: *count,
                    step: local,
                    first: Box::new(first),
                })
            }
            Node::Unsupported {
                kind,
                reason,
                children,
            } => {
                let kept: Vec<T2> = children
                    .iter()
                    .filter_map(|child| self.tree2(child, m, color))
                    .collect();
                let reason = reason.trim_end_matches('.');
                if kept.is_empty() {
                    self.lose(
                        Severity::Dropped,
                        "openscad/unsupported-dropped",
                        format!("{kind} is not converted ({reason}) and holds no profile to keep, so it is left out"),
                    );
                    return None;
                }
                self.lose(
                    Severity::Degraded,
                    "openscad/unsupported-kept",
                    format!("{kind} is not converted ({reason}): the profiles inside it are kept as they are, without {kind} applied"),
                );
                Some(T2::Op(BooleanOp::Union, kept))
            }
            _ => {
                self.lose(
                    Severity::Dropped,
                    "openscad/flat-shape",
                    "a solid inside a 2D profile has no outline, so it is left out",
                );
                None
            }
        }
    }

    /// Whether a profile's placement keeps the extrusion direction: no z in the xy action.
    fn plane_only(m: &M) -> bool {
        let z = col(m, 2);
        let origin_z = col(m, 3).get(2).copied().unwrap_or(0.0);
        let row = |i: usize| m.get(2).and_then(|r| r.get(i)).copied().unwrap_or(0.0);
        z[0].abs() < 1e-12
            && z[1].abs() < 1e-12
            && same(z[2], 1.0)
            && row(0).abs() < 1e-12
            && row(1).abs() < 1e-12
            && origin_z.abs() < 1e-12
    }

    fn extruded(&mut self, tree: &T2, frame: &M, h: f64, centered: bool) -> Option<Expr> {
        match tree {
            T2::Leaf { shape, m, color } => {
                if !Self::plane_only(m) {
                    self.lose(
                        Severity::Dropped,
                        "openscad/empty-solid",
                        "a 2D transform that moves a profile out of its plane is not converted, so its solid is left out",
                    );
                    return None;
                }
                let z0 = if centered { -h / 2.0 } else { 0.0 };
                let color = *color;
                match shape {
                    Primitive2::Square { size, center } => {
                        if !size.iter().all(|s| positive(*s)) {
                            return None;
                        }
                        let lo = if *center {
                            [-size[0] / 2.0, -size[1] / 2.0, z0]
                        } else {
                            [0.0, 0.0, z0]
                        };
                        Some(Expr::Leaf(Leaf {
                            shape: Shape::Box {
                                lo,
                                size: [size[0], size[1], h],
                            },
                            m: mul(frame, m),
                            color,
                        }))
                    }
                    Primitive2::Circle { r } => {
                        if !positive(*r) {
                            return None;
                        }
                        Some(Expr::Leaf(Leaf {
                            shape: Shape::Cyl {
                                z0,
                                h,
                                r1: *r,
                                r2: *r,
                            },
                            m: mul(frame, m),
                            color,
                        }))
                    }
                    Primitive2::Polygon { points, paths } => {
                        let loops = self.loops(points, paths)?;
                        let loops = loops
                            .into_iter()
                            .map(|l| l.into_iter().map(|p| apply2(m, p)).collect())
                            .collect();
                        Some(Expr::Leaf(Leaf {
                            shape: Shape::Prism { loops, z0, h },
                            m: *frame,
                            color,
                        }))
                    }
                }
            }
            T2::Op(op, kids) => {
                let kids: Vec<Expr> = kids
                    .iter()
                    .filter_map(|kid| self.extruded(kid, frame, h, centered))
                    .collect();
                match (op, kids.len()) {
                    (_, 0) => None,
                    (_, 1) => kids.into_iter().next(),
                    (op, _) => Some(Expr::Op(op.clone(), kids)),
                }
            }
            T2::Repeat { count, step, first } => {
                let first = self.extruded(first, frame, h, centered)?;
                self.repeat(*count, step, frame, first)
            }
        }
    }

    /// `pre` is a copy's placement within the profile's own plane (a pattern's step to a power).
    fn revolved(&mut self, tree: &T2, frame: &M, angle: f64, pre: &M) -> Option<Expr> {
        match tree {
            T2::Leaf { shape, m, color } => {
                let at = mul(pre, m);
                if !Self::plane_only(&at) {
                    return None;
                }
                let profile = match shape {
                    Primitive2::Square { size, center } => {
                        if !size.iter().all(|s| positive(*s)) {
                            return None;
                        }
                        let (x0, y0) = if *center {
                            (-size[0] / 2.0, -size[1] / 2.0)
                        } else {
                            (0.0, 0.0)
                        };
                        let corners = [
                            [x0, y0],
                            [x0 + size[0], y0],
                            [x0 + size[0], y0 + size[1]],
                            [x0, y0 + size[1]],
                        ];
                        Profile::Loops(vec![corners.iter().map(|p| apply2(&at, *p)).collect()])
                    }
                    Primitive2::Circle { r } => {
                        let a = col(&at, 0);
                        let b = col(&at, 1);
                        let (la, lb) = (
                            (a[0] * a[0] + a[1] * a[1]).sqrt(),
                            (b[0] * b[0] + b[1] * b[1]).sqrt(),
                        );
                        let round =
                            same(la, lb) && (a[0] * b[0] + a[1] * b[1]).abs() < 1e-9 * la * lb;
                        if !positive(*r) || !round {
                            self.lose(
                                Severity::Dropped,
                                "openscad/non-rigid-transform",
                                "a circle stretched into an ellipse inside rotate_extrude is not converted, so it is left out",
                            );
                            return None;
                        }
                        Profile::Circle {
                            center: apply2(&at, [0.0, 0.0]),
                            r: r * la,
                        }
                    }
                    Primitive2::Polygon { points, paths } => {
                        let loops = self.loops(points, paths)?;
                        Profile::Loops(
                            loops
                                .into_iter()
                                .map(|l| l.into_iter().map(|p| apply2(&at, p)).collect())
                                .collect(),
                        )
                    }
                };
                let crosses = match &profile {
                    Profile::Loops(loops) => loops.iter().flatten().any(|p| p[0] < -1e-9),
                    Profile::Circle { center, r } => center[0] - r < -1e-9,
                };
                if crosses {
                    self.lose(
                        Severity::Dropped,
                        "openscad/revolve-crosses-axis",
                        "a rotate_extrude profile that reaches across the axis is not converted, so it is left out",
                    );
                    return None;
                }
                Some(Expr::Leaf(Leaf {
                    shape: Shape::Revolve { profile, angle },
                    m: *frame,
                    color: *color,
                }))
            }
            T2::Op(op, kids) => {
                let kids: Vec<Expr> = kids
                    .iter()
                    .filter_map(|kid| self.revolved(kid, frame, angle, pre))
                    .collect();
                match (op, kids.len()) {
                    (_, 0) => None,
                    (_, 1) => kids.into_iter().next(),
                    (op, _) => Some(Expr::Op(op.clone(), kids)),
                }
            }
            T2::Repeat { count, step, first } => {
                if *count > self.budget {
                    self.lose(
                        Severity::Dropped,
                        "openscad/pattern-too-large",
                        format!("a pattern of {count} profiles inside rotate_extrude is too large to write out, so it is left out"),
                    );
                    return None;
                }
                let copies: Vec<Expr> = (0..*count)
                    .filter_map(|k| {
                        let moved = mul(pre, &power(step, k));
                        self.revolved(first, frame, angle, &moved)
                    })
                    .collect();
                (!copies.is_empty()).then(|| union(copies))
            }
        }
    }

    /// The loops of a polygon: its `paths` as indices into `points`, or all points as one loop.
    fn loops(&mut self, points: &[Value], paths: &[Value]) -> Option<Vec<Vec<[f64; 2]>>> {
        let coordinates: Option<Vec<[f64; 2]>> = points
            .iter()
            .map(|point| match point {
                Value::List(xy) => match xy.as_slice() {
                    [Value::Number(x), Value::Number(y), ..] if x.is_finite() && y.is_finite() => {
                        Some([*x, *y])
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect();
        let bad = |this: &mut Self| {
            this.lose(
                Severity::Dropped,
                "openscad/polygon-invalid",
                "a polygon without usable points or paths is not converted, so it is left out",
            );
            None
        };
        let Some(coordinates) = coordinates else {
            return bad(self);
        };
        let mut loops: Vec<Vec<[f64; 2]>> = Vec::new();
        if paths.is_empty() {
            loops.push(coordinates.clone());
        } else {
            for path in paths {
                let Value::List(indices) = path else {
                    return bad(self);
                };
                let mut ring = Vec::new();
                for index in indices {
                    let Value::Number(n) = index else {
                        return bad(self);
                    };
                    if !(n.is_finite() && *n >= 0.0 && n.fract() == 0.0) {
                        return bad(self);
                    }
                    let Some(point) = coordinates.get(*n as usize) else {
                        return bad(self);
                    };
                    ring.push(*point);
                }
                loops.push(ring);
            }
        }
        if loops.is_empty() || loops.iter().any(|l| l.len() < 3) {
            return bad(self);
        }
        Some(loops)
    }
}

pub(crate) fn union(mut kids: Vec<Expr>) -> Expr {
    if kids.len() == 1 {
        if let Some(only) = kids.pop() {
            return only;
        }
    }
    Expr::Op(BooleanOp::Union, kids)
}
