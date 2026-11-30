//! Small vector and matrix helpers for the OpenSCAD mapping. Matrices are row-major 4x4 and
//! act on column vectors, as the reader's tree gives them. Nothing here indexes a slice.

pub(crate) type V = [f64; 3];
pub(crate) type M = [[f64; 4]; 4];

/// A tolerance for "the same number" after matrices have been multiplied.
pub(crate) const EPS: f64 = 1e-9;

pub(crate) const IDENTITY: M = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

fn cell(m: &M, row: usize, col: usize) -> f64 {
    m.get(row).and_then(|r| r.get(col)).copied().unwrap_or(0.0)
}

pub(crate) fn mul(a: &M, b: &M) -> M {
    let mut out = [[0.0; 4]; 4];
    for (out_row, a_row) in out.iter_mut().zip(a) {
        for (col, slot) in out_row.iter_mut().enumerate() {
            *slot = a_row
                .iter()
                .zip(b)
                .map(|(x, b_row)| x * b_row.get(col).copied().unwrap_or(0.0))
                .sum();
        }
    }
    out
}

pub(crate) fn finite(m: &M) -> bool {
    m.iter().flatten().all(|v| v.is_finite())
}

/// The linear part's column `j`: where the local axis `j` goes.
pub(crate) fn col(m: &M, j: usize) -> V {
    [cell(m, 0, j), cell(m, 1, j), cell(m, 2, j)]
}

/// Where the matrix puts the local origin.
pub(crate) fn origin(m: &M) -> V {
    col(m, 3)
}

pub(crate) fn apply(m: &M, p: V) -> V {
    let [x, y, z] = p;
    let row = |i: usize| cell(m, i, 0) * x + cell(m, i, 1) * y + cell(m, i, 2) * z + cell(m, i, 3);
    [row(0), row(1), row(2)]
}

/// The matrix's xy-plane action on a 2D point.
pub(crate) fn apply2(m: &M, p: [f64; 2]) -> [f64; 2] {
    let [x, y] = p;
    [
        cell(m, 0, 0) * x + cell(m, 0, 1) * y + cell(m, 0, 3),
        cell(m, 1, 0) * x + cell(m, 1, 1) * y + cell(m, 1, 3),
    ]
}

pub(crate) fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub(crate) fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(crate) fn scale(a: V, s: f64) -> V {
    [a[0] * s, a[1] * s, a[2] * s]
}

pub(crate) fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(crate) fn norm(a: V) -> f64 {
    dot(a, a).sqrt()
}

pub(crate) fn unit(a: V) -> Option<V> {
    let n = norm(a);
    (n.is_finite() && n > 1e-12).then(|| scale(a, 1.0 / n))
}

/// Whether two vectors are square to each other, relative to their lengths.
pub(crate) fn square(a: V, b: V) -> bool {
    dot(a, b).abs() <= EPS * norm(a).max(1e-12) * norm(b).max(1e-12) * 10.0
}

/// Whether two numbers agree to a relative tolerance.
pub(crate) fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

/// The inverse of an affine matrix, or `None` when its linear part is singular.
pub(crate) fn invert(m: &M) -> Option<M> {
    let (a, b, c) = (col(m, 0), col(m, 1), col(m, 2));
    let det = dot(a, cross(b, c));
    if !det.is_finite() || det.abs() < 1e-14 {
        return None;
    }
    // The rows of the inverse linear part are the cross products of the other two columns.
    let r0 = scale(cross(b, c), 1.0 / det);
    let r1 = scale(cross(c, a), 1.0 / det);
    let r2 = scale(cross(a, b), 1.0 / det);
    let t = origin(m);
    let row = |r: V, t_out: f64| [r[0], r[1], r[2], t_out];
    let out = [
        row(r0, -dot(r0, t)),
        row(r1, -dot(r1, t)),
        row(r2, -dot(r2, t)),
        [0.0, 0.0, 0.0, 1.0],
    ];
    finite(&out).then_some(out)
}

/// `step` carried into the frame `m` places things in: `m * step * m^-1`.
pub(crate) fn conjugate(m: &M, step: &M) -> Option<M> {
    Some(mul(&mul(m, step), &invert(m)?))
}

/// The matrix raised to the power `k`.
pub(crate) fn power(m: &M, k: usize) -> M {
    let mut out = IDENTITY;
    for _ in 0..k {
        out = mul(&out, m);
    }
    out
}

/// A rotation as an axis and an angle in radians, right-handed. `None` for the identity.
pub(crate) fn axis_angle(frame: [V; 3]) -> Option<(V, f64)> {
    let [f1, f2, f3] = frame;
    // The rotation's matrix has these vectors as columns.
    let (r00, r10, r20) = (f1[0], f1[1], f1[2]);
    let (r01, r11, r21) = (f2[0], f2[1], f2[2]);
    let (r02, r12, r22) = (f3[0], f3[1], f3[2]);
    let cos = ((r00 + r11 + r22 - 1.0) / 2.0).clamp(-1.0, 1.0);
    let v = [r21 - r12, r02 - r20, r10 - r01];
    let sin = norm(v) / 2.0;
    if sin > 1e-9 {
        let axis = scale(v, 1.0 / (2.0 * sin));
        return Some((axis, sin.atan2(cos)));
    }
    if cos > 0.0 {
        return None;
    }
    // A half turn: the axis is the column of (R + I) / 2 with the largest diagonal.
    let diag = [(r00 + 1.0) / 2.0, (r11 + 1.0) / 2.0, (r22 + 1.0) / 2.0];
    let columns = [
        [r00 + 1.0, r10, r20],
        [r01, r11 + 1.0, r21],
        [r02, r12, r22 + 1.0],
    ];
    let mut best = 0;
    for (i, d) in diag.iter().enumerate() {
        if diag.get(best).is_some_and(|b| d > b) {
            best = i;
        }
    }
    let axis = columns.get(best).copied().and_then(unit)?;
    Some((axis, std::f64::consts::PI))
}

/// Formats a number for an expression: shortest round-trip form, no `-0`.
pub(crate) fn text(v: f64) -> String {
    if v == 0.0 {
        "0".to_owned()
    } else {
        format!("{v}")
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn inverse_undoes_a_matrix() {
        let m: M = [
            [0.0, -2.0, 0.0, 5.0],
            [2.0, 0.0, 0.0, -3.0],
            [0.0, 0.0, 4.0, 1.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let product = mul(&m, &invert(&m).unwrap());
        for (i, row) in product.iter().enumerate() {
            for (j, v) in row.iter().enumerate() {
                assert!((v - IDENTITY[i][j]).abs() < 1e-12, "{product:?}");
            }
        }
        assert!(invert(&[[0.0; 4]; 4]).is_none());
    }

    #[test]
    fn axis_angle_reads_a_quarter_turn_about_z() {
        let (axis, angle) =
            axis_angle([[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]).unwrap();
        assert!((angle - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        assert!((axis[2] - 1.0).abs() < 1e-12);
        let half = axis_angle([[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]]).unwrap();
        assert!((half.1 - std::f64::consts::PI).abs() < 1e-12);
        assert!((half.0[1].abs() - 1.0).abs() < 1e-12);
        assert!(axis_angle([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]).is_none());
    }
}
