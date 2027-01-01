//! Compares the bodies of a shortened history with the finished bodies of the original, one by
//! one. A source that stores no body states has nothing else to hold a kept step against.
use super::*;

/// The most bodies to compare; a design with more is unknown.
const MAX_BODIES: usize = 256;

/// How far two readings of one unchanged body may be apart, relative to their size. SolidCraft
/// rebuilds an untouched body the same way each time, so this only absorbs rounding.
const UNCHANGED: f64 = 1e-9;

/// One body as SolidCraft holds it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Body {
    pub(crate) name: String,
    measured: Measured,
    centroid: Option<[f64; 3]>,
}

impl Body {
    /// Whether nothing SolidCraft measures tells this body from `other`.
    pub(crate) fn unchanged(&self, other: &Self) -> bool {
        let near =
            |a: f64, b: f64| within((a - b).abs(), UNCHANGED * a.abs().max(b.abs()).max(1.0));
        let number = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (Some(a), Some(b)) => near(a, b),
            (None, None) => true,
            _ => false,
        };
        let point = |a: Option<[f64; 3]>, b: Option<[f64; 3]>| match (a, b) {
            (Some(a), Some(b)) => a.iter().zip(b).all(|(a, b)| near(*a, b)),
            (None, None) => true,
            _ => false,
        };
        let (a, b) = (&self.measured, &other.measured);
        near(a.volume, b.volume)
            && a.unmeasured == b.unmeasured
            && a.closed == b.closed
            && a.faces == b.faces
            && number(a.area, b.area)
            && number(a.size, b.size)
            && point(a.center, b.center)
            && point(a.bounds.map(|at| at.0), b.bounds.map(|at| at.0))
            && point(a.bounds.map(|at| at.1), b.bounds.map(|at| at.1))
            && point(self.centroid, other.centroid)
    }

    /// Why this rebuilt body isn't the finished body `original`. It holds a body to the measures
    /// the check of a whole history uses, and also to the face count and the center of mass:
    /// that check already found a difference, and neither may hide it here.
    fn differs(&self, original: &Self) -> Option<String> {
        match match_complete_bodies(
            std::slice::from_ref(&self.measured),
            std::slice::from_ref(&original.measured),
        ) {
            Outcome::Matches => {}
            Outcome::Differs(why) | Outcome::Unverified(why) => return Some(why),
        }
        if let (Some(got), Some(want)) = (self.measured.faces, original.measured.faces) {
            if got != want {
                return Some(format!("a body has {got} faces, the original's {want}"));
            }
        }
        if let (Some(at), Some(to)) = (self.centroid, original.centroid) {
            let (minimum, share) = POSITION_BOX_ALLOWANCE;
            let size = self.measured.size.unwrap_or(0.0);
            let off = center_distance(&at, &to);
            if !within(off, (share * size).max(minimum)) {
                return Some(format!(
                    "a body's center of mass is {off:.3} mm off the original's"
                ));
            }
        }
        None
    }
}

/// The bodies `design` holds. `Err` when SolidCraft can't replay it or, where the bodies are to be
/// told apart by name (`by_name`), when one has none or two share it.
pub(crate) fn bodies(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    timeout: Duration,
    label: &str,
    design: &[u8],
    by_name: bool,
) -> Result<Vec<Body>, String> {
    let eval = match evaluate(cli, timeout, label, design)? {
        Evaluation::Done(eval) => eval,
        Evaluation::Failed(why) => return Err(why),
    };
    if let Some(why) = eval.errors.first() {
        return Err(why.clone());
    }
    if eval.bodies.len() > MAX_BODIES {
        return Err(format!("it holds more than {MAX_BODIES} bodies"));
    }
    let rows = eval.raw.get("bodies").and_then(Value::as_array);
    let mut names = std::collections::BTreeSet::new();
    eval.bodies
        .iter()
        .enumerate()
        .map(|(index, measured)| {
            let row = rows.and_then(|rows| rows.get(index));
            let name = row
                .and_then(|row| row.get("name"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            if by_name && name.is_empty() {
                return Err("SolidCraft does not name every body".to_owned());
            }
            if by_name && !names.insert(name) {
                return Err("two bodies have the same name".to_owned());
            }
            Ok(Body {
                name: name.to_owned(),
                measured: measured.clone(),
                centroid: row.and_then(|row| evidence::vector(row.get("center_of_mass"))),
            })
        })
        .collect()
}

/// Whether each of `rebuilt` is a finished body of the `original`, no two of them the same one.
/// `Err` names the first that is none, and how it differs from the nearest.
pub(crate) fn all_match<'a>(
    rebuilt: impl IntoIterator<Item = &'a Body>,
    original: &[Body],
) -> Result<(), String> {
    let mut free: Vec<&Body> = original.iter().collect();
    for body in rebuilt {
        let distance = |other: &Body| {
            body.measured
                .center
                .zip(other.measured.center)
                .map_or(f64::INFINITY, |(a, b)| center_distance(&a, &b))
        };
        // The nearest of those that match, else the nearest of all, to say how it differs.
        let best = free
            .iter()
            .enumerate()
            .map(|(slot, &other)| (slot, body.differs(other), distance(other)))
            .min_by(|a, b| (a.1.is_some().cmp(&b.1.is_some())).then(a.2.total_cmp(&b.2)));
        match best {
            Some((slot, None, _)) => {
                free.remove(slot);
            }
            Some((_, Some(why), _)) => return Err(format!("\"{}\": {why}", body.name)),
            None => {
                return Err(format!(
                    "\"{}\": the original has no body left to match it",
                    body.name
                ))
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(name: &str, x: f64) -> Body {
        Body {
            name: name.to_owned(),
            measured: Measured {
                volume: 1000.0,
                unmeasured: false,
                closed: Some(true),
                faces: Some(6),
                kernel_faces: None,
                flat: None,
                area: Some(600.0),
                size: Some(300.0_f64.sqrt()),
                center: Some([x + 5.0, 5.0, 5.0]),
                bounds: Some(([x, 0.0, 0.0], [x + 10.0, 10.0, 10.0])),
                exact_centroid: None,
            },
            centroid: Some([x + 5.0, 5.0, 5.0]),
        }
    }

    #[test]
    fn each_rebuilt_body_needs_a_finished_body_of_its_own() {
        let original = [cube("Import 1", 0.0), cube("Import 2", 50.0)];
        assert_eq!(all_match(&[cube("B", 50.0)], &original), Ok(()));
        assert!(all_match(&[cube("B", 50.0), cube("C", 50.0)], &original).is_err());
        assert!(all_match(&[cube("B", 51.0)], &original).is_err());
        assert!(all_match(&[cube("B", 0.0)], &[]).is_err());
    }

    #[test]
    fn a_face_count_or_a_center_of_mass_tells_bodies_with_one_box_apart() {
        let original = [cube("Import", 0.0)];
        let mut faces = cube("B", 0.0);
        faces.measured.faces = Some(7);
        assert!(all_match(&[faces], &original)
            .unwrap_err()
            .contains("faces"));
        let mut hole = cube("B", 0.0);
        hole.centroid = Some([5.5, 5.0, 5.0]);
        assert!(all_match(&[hole], &original)
            .unwrap_err()
            .contains("center of mass"));
        let mut unknown = cube("B", 0.0);
        unknown.measured.bounds = None;
        assert!(all_match(&[unknown], &original).is_err());
    }

    #[test]
    fn a_body_is_unchanged_only_when_every_measure_is() {
        assert!(cube("B", 0.0).unchanged(&cube("B", 0.0)));
        assert!(!cube("B", 0.0).unchanged(&cube("B", 0.001)));
        let mut split = cube("B", 0.0);
        split.measured.faces = Some(7);
        assert!(!cube("B", 0.0).unchanged(&split));
    }
}
