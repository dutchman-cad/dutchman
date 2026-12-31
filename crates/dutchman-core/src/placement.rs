//! Rigid placements, row-major 3 × 4 (a rotation and a translation in millimeters), and the
//! little arithmetic the assembly code needs on them.

/// A rigid placement: rows of a rotation followed by a translation, in millimeters.
pub type Placement3x4 = [[f64; 4]; 3];

/// The identity placement.
pub const IDENTITY: Placement3x4 = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];

/// Reflection in the YZ plane. Every improper orthogonal placement is `R * MIRROR_X`.
pub const MIRROR_X: Placement3x4 = [
    [-1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];

/// Rotation from a Y-up source coordinate system to SolidCraft's default Z-up
/// coordinate system (+90° about +X: X -> X, Y -> Z, Z -> -Y).
pub const STAND_UP_Y_TO_Z: Placement3x4 = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 0.0, -1.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
];

/// Admit orthogonal placements within 1e-6, remove numeric drift, and factor out an X
/// reflection when needed. The returned placement is always proper rigid; translation is
/// unchanged. Scaling and shear outside that tolerance are refused, never repaired.
pub fn rigid(placement: &Placement3x4) -> Result<(Placement3x4, bool), &'static str> {
    const TOLERANCE: f64 = 1e-6;
    if placement.iter().flatten().any(|v| !v.is_finite()) {
        return Err("non-finite placement");
    }
    let [mut x, mut y, z] = [0, 1, 2].map(|c| column(placement, c));
    let dot = |a: [f64; 3], b: [f64; 3]| a.into_iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    if [x, y, z]
        .into_iter()
        .any(|a| (dot(a, a) - 1.0).abs() > TOLERANCE)
    {
        return Err("scaled placement");
    }
    if [dot(x, y), dot(x, z), dot(y, z)]
        .into_iter()
        .any(|v| v.abs() > TOLERANCE)
    {
        return Err("sheared placement");
    }
    let cross =
        |[a, b, c]: [f64; 3], [d, e, f]: [f64; 3]| [b * f - c * e, c * d - a * f, a * e - b * d];
    let determinant = dot(cross(x, y), z);
    if (determinant.abs() - 1.0).abs() > TOLERANCE {
        return Err("non-orthogonal placement");
    }
    let reflected = determinant < 0.0;
    let length = dot(x, x).sqrt();
    x = x.map(|v| v / length * if reflected { -1.0 } else { 1.0 });
    let projection = dot(x, y);
    for (v, axis) in y.iter_mut().zip(x) {
        *v -= projection * axis;
    }
    let length = dot(y, y).sqrt();
    y = y.map(|v| v / length);
    let z = cross(x, y);
    let mut out = *placement;
    for (row, [x, y, z]) in out.iter_mut().zip((0..3).map(|i| {
        [
            x.get(i).copied().unwrap_or(0.0),
            y.get(i).copied().unwrap_or(0.0),
            z.get(i).copied().unwrap_or(0.0),
        ]
    })) {
        row[0] = x;
        row[1] = y;
        row[2] = z;
    }
    Ok((out, reflected))
}

/// The plane a placement reflects about, as a point on it and its unit normal, when the
/// placement is that reflection and nothing else. `None` for any other placement: one that
/// also turns, slides along the plane or scales is not a mirror image about one plane.
pub fn mirror_plane(placement: &Placement3x4) -> Option<([f64; 3], [f64; 3])> {
    const TOLERANCE: f64 = 1e-6;
    if placement.iter().flatten().any(|v| !v.is_finite()) {
        return None;
    }
    // A reflection is I - 2nn', so (I - A) / 2 is nn', and each of its rows is n times one
    // component of n. The row with the largest component gives n best.
    let [[a, b, c, x], [d, e, f, y], [g, h, i, z]] = *placement;
    let (square, row) = [
        ((1.0 - a) / 2.0, [1.0 - a, -b, -c]),
        ((1.0 - e) / 2.0, [-d, 1.0 - e, -f]),
        ((1.0 - i) / 2.0, [-g, -h, 1.0 - i]),
    ]
    .into_iter()
    .max_by(|(one, _), (other, _)| one.total_cmp(other))?;
    if square <= TOLERANCE {
        return None;
    }
    // Adding zero turns a negative zero into a plain one.
    let normal = row.map(|v| v / 2.0 / square.sqrt() + 0.0);
    let [nx, ny, nz] = normal;
    if (nx * nx + ny * ny + nz * nz - 1.0).abs() > TOLERANCE {
        return None;
    }
    let shift = x * nx + y * ny + z * nz;
    let reflects = placement
        .iter()
        .zip(&IDENTITY)
        .zip(normal)
        .all(|((row, unit), n)| {
            let expected = [
                unit[0] - 2.0 * n * nx,
                unit[1] - 2.0 * n * ny,
                unit[2] - 2.0 * n * nz,
                shift * n,
            ];
            row.iter()
                .zip(expected)
                .all(|(value, expected)| (value - expected).abs() <= TOLERANCE)
        });
    reflects.then(|| (normal.map(|n| n * shift / 2.0 + 0.0), normal))
}

/// `outer` after `inner`: a point placed by `inner`, then by `outer`.
pub fn compose(outer: &Placement3x4, inner: &Placement3x4) -> Placement3x4 {
    let mut out = [[0.0; 4]; 3];
    for (row, out_row) in outer.iter().zip(out.iter_mut()) {
        for (col, value) in out_row.iter_mut().enumerate() {
            let mut sum: f64 = row
                .iter()
                .take(3)
                .zip(inner.iter())
                .map(|(r, inner_row)| r * inner_row.get(col).copied().unwrap_or(0.0))
                .sum();
            if col == 3 {
                sum += row.get(3).copied().unwrap_or(0.0);
            }
            *value = sum;
        }
    }
    out
}

/// The inverse of a rigid placement.
pub fn inverse(placement: &Placement3x4) -> Placement3x4 {
    let mut out = [[0.0; 4]; 3];
    for (i, out_row) in out.iter_mut().enumerate() {
        // The rotation transposed, and the translation taken back through it.
        let mut moved = 0.0;
        for (j, row) in placement.iter().enumerate() {
            let r = row.get(i).copied().unwrap_or(0.0);
            if let Some(cell) = out_row.get_mut(j) {
                *cell = r;
            }
            moved -= r * row.get(3).copied().unwrap_or(0.0);
        }
        out_row[3] = moved;
    }
    out
}

/// `placement` with the rounding error of its rotation taken out, still reflected where it was.
/// A placement that is more than rounding away from a rotation stays as it is.
pub fn clean(placement: &Placement3x4) -> Placement3x4 {
    match rigid(placement) {
        Ok((rotation, false)) => rotation,
        Ok((rotation, true)) => compose(&rotation, &MIRROR_X),
        Err(_) => *placement,
    }
}

/// Column `c` of a placement: an axis for 0 to 2, the origin for 3.
pub fn column(placement: &Placement3x4, c: usize) -> [f64; 3] {
    [0, 1, 2].map(|r| {
        placement
            .get(r)
            .and_then(|row| row.get(c))
            .copied()
            .unwrap_or(0.0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_takes_out_rounding_and_keeps_reflections_and_scales() {
        let mut drift = IDENTITY;
        drift[0][0] += 1e-9;
        assert_eq!(clean(&drift), IDENTITY);
        assert_eq!(clean(&MIRROR_X), MIRROR_X);
        let mut scale = IDENTITY;
        scale[0][0] = 1.01;
        assert_eq!(clean(&scale), scale);
    }

    #[test]
    fn rigid_placements_factor_reflections_and_repair_only_small_drift() {
        let turn = [
            [0.0, -1.0, 0.0, 7.0],
            [1.0, 0.0, 0.0, -2.0],
            [0.0, 0.0, 1.0, 3.0],
        ];
        for source in [IDENTITY, turn, MIRROR_X, compose(&turn, &MIRROR_X)] {
            let (rotation, reflected) = rigid(&source).unwrap();
            assert!(!rigid(&rotation).unwrap().1);
            let restored = compose(&rotation, if reflected { &MIRROR_X } else { &IDENTITY });
            assert_eq!(restored, source);
        }
        let mut drift = turn;
        drift[0][0] += 1e-8;
        drift[1][0] += 1e-8;
        let (rotation, reflected) = rigid(&drift).unwrap();
        assert!(!reflected);
        for (row, expected) in compose(&inverse(&rotation), &rotation).iter().zip(IDENTITY) {
            for (value, expected) in row.iter().zip(expected) {
                assert!((value - expected).abs() < 1e-12);
            }
        }
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut bad = IDENTITY;
            bad[2][3] = value;
            assert_eq!(rigid(&bad), Err("non-finite placement"));
        }
        let mut scale = IDENTITY;
        scale[0][0] = 1.01;
        assert_eq!(rigid(&scale), Err("scaled placement"));
        let mut shear = IDENTITY;
        shear[0][1] = 1e-4;
        assert_eq!(rigid(&shear), Err("sheared placement"));
    }

    #[test]
    fn only_a_pure_reflection_has_a_mirror_plane() {
        assert_eq!(mirror_plane(&MIRROR_X), Some(([0.0; 3], [1.0, 0.0, 0.0])));
        // About the plane through (0, 3, 4) facing (0, 0.6, 0.8), 5 mm from the origin.
        let tilted = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.28, -0.96, 6.0],
            [0.0, -0.96, -0.28, 8.0],
        ];
        let (origin, normal) = mirror_plane(&tilted).unwrap();
        for (got, want) in origin.iter().zip([0.0, 3.0, 4.0]) {
            assert!((got - want).abs() < 1e-12, "{origin:?}");
        }
        for (got, want) in normal.iter().zip([0.0, 0.6, 0.8]) {
            assert!((got - want).abs() < 1e-12, "{normal:?}");
        }
        let mut slid = MIRROR_X;
        slid[1][3] = 2.0;
        let turn = [
            [0.0, -1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        // Turned about the mirror's own normal: improper, but no plane mirror.
        let about_normal = [
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
        ];
        let scaled = MIRROR_X.map(|row| row.map(|v| v * 2.0));
        let mut stretched = MIRROR_X;
        stretched[0][0] = -2.0;
        let mut infinite = MIRROR_X;
        infinite[0][3] = f64::INFINITY;
        for other in [
            IDENTITY,
            turn,
            slid,
            about_normal,
            scaled,
            stretched,
            infinite,
        ] {
            assert_eq!(mirror_plane(&other), None, "{other:?}");
        }
    }

    #[test]
    fn a_placement_and_its_inverse_compose_to_the_identity() {
        let turned = [
            [0.0, -1.0, 0.0, 30.0],
            [1.0, 0.0, 0.0, 5.0],
            [0.0, 0.0, 1.0, -2.0],
        ];
        let both = compose(&inverse(&turned), &turned);
        for (row, want) in both.iter().zip(IDENTITY) {
            for (got, want) in row.iter().zip(want) {
                assert!((got - want).abs() < 1e-12, "{both:?}");
            }
        }
        assert_eq!(column(&turned, 3), [30.0, 5.0, -2.0]);
    }

    #[test]
    fn nested_reflections_move_the_inner_origin_and_cancel_handedness() {
        // Outer: x -> 100 - x. Inner: x -> 20 - x, y -> y + 10.
        let outer = [
            [-1.0, 0.0, 0.0, 100.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        let inner = [
            [-1.0, 0.0, 0.0, 20.0],
            [0.0, 1.0, 0.0, 10.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        let world = compose(&outer, &inner);
        assert_eq!(
            world,
            [
                [1.0, 0.0, 0.0, 80.0],
                [0.0, 1.0, 0.0, 10.0],
                [0.0, 0.0, 1.0, 0.0],
            ]
        );
        assert_eq!(rigid(&world), Ok((world, false)));
        let (outer_turn, reflected) = rigid(&outer).unwrap();
        assert!(reflected);
        // This is the writer's recursion: reflect the child's placement on the left,
        // including its translation, before deciding whether its geometry needs mirroring.
        let child = compose(&MIRROR_X, &inner);
        assert!(!rigid(&child).unwrap().1);
        assert_eq!(compose(&outer_turn, &child), world);
        assert_eq!(
            compose(&outer, &MIRROR_X),
            [
                [1.0, 0.0, 0.0, 100.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ]
        );
        assert_eq!(compose(&inverse(&outer), &outer), IDENTITY);
    }
}
