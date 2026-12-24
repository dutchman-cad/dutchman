//! Splines and conics as the exact Bézier spans SolidCraft draws them as, each written into the
//! sketch as one equation-driven curve. A span is a polynomial (or, with weights, a rational)
//! curve in `t`, so the macro draws the saved curve itself and no fit through points.
//!
//! The interpolation through fit points (natural, cyclic, and with tangent handles) follows
//! SolidCraft (MIT OR Apache-2.0) and its SolidCore kernel (Apache-2.0).
use serde_json::Value;

use crate::generate::{decimal, meters};
use crate::planes::{SketchPlane, Turns};

/// More points than this in one spline are refused, as SolidCraft does.
const MAX_POINTS: usize = 500;
/// The highest degree SolidCraft keeps exact.
const MAX_DEGREE: usize = 9;

/// A control point and its weight.
pub(crate) type Pole = (f64, f64, f64);
/// One Bézier span: its degree plus one control points.
pub(crate) type Span = Vec<Pole>;

fn refused(what: &str) -> String {
    format!("{what} are not supported yet in SolidWorks output")
}

fn flag(curve: &Value, key: &str) -> bool {
    curve.get(key).and_then(Value::as_bool) == Some(true)
}

fn indices(curve: &Value, key: &str) -> Option<Vec<usize>> {
    curve
        .get(key)
        .and_then(Value::as_array)?
        .iter()
        .map(|point| usize::try_from(point.as_u64()?).ok())
        .collect()
}

fn places(points: &[(f64, f64)], of: &[usize]) -> Result<Vec<(f64, f64)>, String> {
    of.iter()
        .map(|&index| {
            points.get(index).copied().ok_or_else(|| {
                "a sketch curve refers to a point the sketch does not have".to_owned()
            })
        })
        .collect()
}

/// The two points a spline or conic ends on, by index; `None` for one that closes on itself.
pub(crate) fn ends(curve: &Value) -> Option<(usize, usize)> {
    if curve.get("type").and_then(Value::as_str) == Some("conic") {
        let end = |key: &str| usize::try_from(curve.get(key)?.as_u64()?).ok();
        return Some((end("a")?, end("b")?));
    }
    if flag(curve, "periodic") {
        return None;
    }
    let through = indices(curve, "pts")?;
    Some((*through.first()?, *through.last()?))
}

/// The spans of a `spline` or `conic` curve over `points`, in the order it runs.
pub(crate) fn spans(curve: &Value, points: &[(f64, f64)]) -> Result<Vec<Span>, String> {
    let out = if curve.get("type").and_then(Value::as_str) == Some("conic") {
        vec![conic(curve, points)?]
    } else {
        spline(curve, points)?
    };
    let finite = out
        .iter()
        .flatten()
        .all(|&(x, y, w)| x.is_finite() && y.is_finite() && w.is_finite() && w > 0.0);
    if out.is_empty() || !finite {
        return Err(refused("splines that have no usable shape"));
    }
    Ok(out)
}

/// A conic is the rational quadratic with its apex weighted by `rho / (1 - rho)`.
fn conic(curve: &Value, points: &[(f64, f64)]) -> Result<Span, String> {
    let at = |key: &str| {
        curve
            .get(key)
            .and_then(Value::as_u64)
            .and_then(|index| usize::try_from(index).ok())
            .ok_or_else(|| refused("conics without their ends and apex"))
    };
    let rho = curve
        .get("rho")
        .and_then(Value::as_f64)
        .filter(|rho| *rho > 0.0 && *rho < 1.0)
        .ok_or_else(|| refused("conics without a shape value between 0 and 1"))?;
    let corners = places(points, &[at("a")?, at("apex")?, at("b")?])?;
    Ok(corners
        .into_iter()
        .zip([1.0, rho / (1.0 - rho), 1.0])
        .map(|((x, y), w)| (x, y, w))
        .collect())
}

fn spline(curve: &Value, points: &[(f64, f64)]) -> Result<Vec<Span>, String> {
    let chosen = indices(curve, "pts")
        .filter(|chosen| chosen.len() >= 2 && chosen.len() <= MAX_POINTS)
        .ok_or_else(|| refused("splines through this many points"))?;
    let at = places(points, &chosen)?;
    let periodic = flag(curve, "periodic");
    let handles = match curve.get("handles") {
        None | Some(Value::Null) => Vec::new(),
        Some(_) => indices(curve, "handles")
            .ok_or_else(|| refused("splines with these tangent handles"))?,
    };
    if flag(curve, "control") {
        let degree = curve
            .get("degree")
            .and_then(Value::as_u64)
            .and_then(|degree| usize::try_from(degree).ok())
            .unwrap_or(3);
        return control(curve.get("nurbs"), &at, degree, periodic);
    }
    let cubics = if !handles.is_empty() {
        handled(&at, &places(points, &handles)?, periodic)?
    } else if periodic {
        cyclic(&at)?
    } else {
        natural(&at)?
    };
    Ok(cubics
        .into_iter()
        .map(|cubic| cubic.iter().map(|&(x, y)| (x, y, 1.0)).collect())
        .collect())
}

/// A spline over control points: clamped and evenly spaced, closed, or with its own knots.
fn control(
    nurbs: Option<&Value>,
    at: &[(f64, f64)],
    degree: usize,
    periodic: bool,
) -> Result<Vec<Span>, String> {
    let high = || refused("control-point splines of this degree");
    let count = at.len();
    let homogeneous = |weights: &[f64]| -> Vec<[f64; 3]> {
        at.iter()
            .enumerate()
            .map(|(number, &(x, y))| {
                let w = weights.get(number).copied().unwrap_or(1.0);
                [x * w, y * w, w]
            })
            .collect()
    };
    let nurbs = nurbs.filter(|nurbs| !nurbs.is_null());
    let (degree, knots, poles) = if let Some(nurbs) = nurbs {
        let numbers = |key: &str| -> Option<Vec<f64>> {
            match nurbs.get(key) {
                None => Some(Vec::new()),
                Some(list) => list.as_array()?.iter().map(Value::as_f64).collect(),
            }
        };
        let bad = || refused("splines with these knots");
        let knots = numbers("knots").ok_or_else(bad)?;
        let weights = numbers("weights").ok_or_else(bad)?;
        let sorted = knots
            .windows(2)
            .all(|pair| matches!(pair, [a, b] if a <= b));
        let weighted = weights.is_empty()
            || weights.len() == count && weights.iter().all(|w| *w > 0.0 && w.is_finite());
        if periodic || degree == 0 || degree > MAX_DEGREE || count <= degree {
            return Err(high());
        }
        if knots.len() != count + degree + 1 || !sorted || !weighted {
            return Err(bad());
        }
        (degree, knots, homogeneous(&weights))
    } else if periodic {
        if degree == 0 || degree > MAX_DEGREE || count <= degree {
            return Err(high());
        }
        // The closed, evenly spaced spline takes its first points again after its last.
        let mut poles = homogeneous(&[]);
        let again: Vec<[f64; 3]> = poles.iter().take(degree).copied().collect();
        poles.extend(again);
        let knots = (0..=count + 2 * degree).map(|i| i as f64).collect();
        (degree, knots, poles)
    } else {
        let degree = degree.min(count.saturating_sub(1)).max(1);
        if degree > MAX_DEGREE {
            return Err(high());
        }
        let pieces = count - degree;
        let mut knots = vec![0.0; degree + 1];
        knots.extend((1..pieces).map(|i| i as f64 / pieces as f64));
        knots.extend(std::iter::repeat_n(1.0, degree + 1));
        (degree, knots, homogeneous(&[]))
    };
    bezier_spans(degree, knots, poles).ok_or_else(|| refused("splines with these knots"))
}

/// The Bézier spans of a B-spline over homogeneous points: every knot of its domain is inserted
/// until it repeats `degree` times (Boehm).
fn bezier_spans(degree: usize, mut knots: Vec<f64>, mut poles: Vec<[f64; 3]>) -> Option<Vec<Span>> {
    let low = *knots.get(degree)?;
    let high = *knots.get(poles.len())?;
    let mut domain: Vec<f64> = knots
        .iter()
        .copied()
        .filter(|knot| *knot >= low && *knot <= high)
        .collect();
    domain.dedup();
    for knot in domain {
        let present = knots.iter().filter(|k| **k == knot).count();
        for _ in present..degree {
            let span = knots.iter().rposition(|k| *k <= knot)?;
            let mut next = Vec::with_capacity(poles.len() + 1);
            for i in 0..=poles.len() {
                let pole = if i + degree <= span {
                    *poles.get(i)?
                } else if i > span {
                    *poles.get(i - 1)?
                } else {
                    let (from, to) = (*knots.get(i)?, *knots.get(i + degree)?);
                    let share = if to > from {
                        (knot - from) / (to - from)
                    } else {
                        0.0
                    };
                    let before = *poles.get(i.checked_sub(1)?)?;
                    if share == 0.0 {
                        before
                    } else {
                        let after = *poles.get(i)?;
                        std::array::from_fn(|axis| {
                            let part = |pole: [f64; 3]| pole.get(axis).copied().unwrap_or(0.0);
                            part(before) * (1.0 - share) + part(after) * share
                        })
                    }
                };
                next.push(pole);
            }
            knots.insert(span + 1, knot);
            poles = next;
        }
    }
    let mut out = Vec::new();
    for i in degree..poles.len() {
        let (from, to) = (*knots.get(i)?, *knots.get(i + 1)?);
        if from < to && from >= low && to <= high {
            out.push(
                poles
                    .get(i - degree..=i)?
                    .iter()
                    .map(|&[x, y, w]| (x / w, y / w, w))
                    .collect(),
            );
        }
    }
    (out.len() <= MAX_POINTS).then_some(out)
}

type Spot = (f64, f64);

fn add(a: Spot, b: Spot, scale: f64) -> Spot {
    (a.0 + b.0 * scale, a.1 + b.1 * scale)
}

fn chords(p: &[Spot]) -> Vec<f64> {
    p.windows(2)
        .map(|pair| match pair {
            [a, b] => (b.0 - a.0).hypot(b.1 - a.1).max(1e-9),
            _ => 1e-9,
        })
        .collect()
}

/// Solves a tridiagonal system with `low` and `up` beside `diagonal`, row by row.
fn tridiagonal(low: &[f64], diagonal: &[f64], up: &[f64], mut rhs: Vec<Spot>) -> Option<Vec<Spot>> {
    let mut diagonal = diagonal.to_vec();
    for i in 1..diagonal.len() {
        let pivot = *diagonal.get(i - 1)?;
        let factor = low.get(i)? / pivot;
        *diagonal.get_mut(i)? -= factor * up.get(i - 1)?;
        let above = *rhs.get(i - 1)?;
        let row = rhs.get_mut(i)?;
        *row = add(*row, above, -factor);
    }
    let mut next = (0.0, 0.0);
    for i in (0..diagonal.len()).rev() {
        let row = rhs.get_mut(i)?;
        let pivot = *diagonal.get(i)?;
        if pivot.abs() < 1e-12 || !pivot.is_finite() {
            return None;
        }
        let whole = add(*row, next, -*up.get(i)?);
        next = (whole.0 / pivot, whole.1 / pivot);
        *row = next;
    }
    Some(rhs)
}

/// The cubics of spans whose second derivatives at the points are `second`.
fn from_second(p: &[Spot], h: &[f64], second: &[Spot]) -> Option<Vec<[Spot; 4]>> {
    (0..h.len())
        .map(|i| {
            let (a, b) = (*p.get(i)?, *p.get(i + 1)?);
            let (m0, m1) = (*second.get(i)?, *second.get((i + 1) % second.len())?);
            let length = *h.get(i)?;
            let chord = add(b, a, -1.0);
            let square = length * length / 6.0;
            let start = add(add(chord, m0, -2.0 * square), m1, -square);
            let end = add(add(chord, m0, square), m1, 2.0 * square);
            Some([a, add(a, start, 1.0 / 3.0), add(b, end, -1.0 / 3.0), b])
        })
        .collect()
}

/// The natural cubic spline through `p`, parameterized by chord length.
fn natural(p: &[Spot]) -> Result<Vec<[Spot; 4]>, String> {
    let bad = || refused("splines through these points");
    let h = chords(p);
    let mut second = vec![(0.0, 0.0); p.len()];
    if p.len() > 2 {
        let (mut low, mut diagonal, mut up, mut rhs) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for (i, pair) in h.windows(2).enumerate() {
            let &[h0, h1] = pair else {
                return Err(bad());
            };
            let (Some(&a), Some(&b), Some(&c)) = (p.get(i), p.get(i + 1), p.get(i + 2)) else {
                return Err(bad());
            };
            low.push(h0);
            diagonal.push(2.0 * (h0 + h1));
            up.push(h1);
            rhs.push((
                ((c.0 - b.0) / h1 - (b.0 - a.0) / h0) * 6.0,
                ((c.1 - b.1) / h1 - (b.1 - a.1) / h0) * 6.0,
            ));
        }
        let inner = tridiagonal(&low, &diagonal, &up, rhs).ok_or_else(bad)?;
        for (into, value) in second.iter_mut().skip(1).zip(inner) {
            *into = value;
        }
    }
    from_second(p, &h, &second).ok_or_else(bad)
}

/// The closed cubic spline through `p`, whose last point repeats its first, smooth where it
/// closes too.
fn cyclic(p: &[Spot]) -> Result<Vec<[Spot; 4]>, String> {
    let bad = || refused("closed splines through these points");
    let apart = p
        .windows(2)
        .all(|pair| matches!(pair, [a, b] if (b.0 - a.0).hypot(b.1 - a.1) > 1e-9));
    if p.len() < 4 || p.first() != p.last() || !apart {
        return Err(bad());
    }
    let h = chords(p);
    let n = h.len();
    let (mut low, mut diagonal, mut up, mut rhs) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for i in 0..n {
        let before = (i + n - 1) % n;
        let (Some(&h0), Some(&h1)) = (h.get(before), h.get(i)) else {
            return Err(bad());
        };
        let (Some(&a), Some(&b), Some(&c)) = (p.get(before), p.get(i), p.get(i + 1)) else {
            return Err(bad());
        };
        low.push(h0);
        diagonal.push(2.0 * (h0 + h1));
        up.push(h1);
        rhs.push((
            ((c.0 - b.0) / h1 - (b.0 - a.0) / h0) * 6.0,
            ((c.1 - b.1) / h1 - (b.1 - a.1) / h0) * 6.0,
        ));
    }
    // The two corners of the cyclic matrix come off as a correction of rank one.
    let corner = *h.get(n - 1).ok_or_else(bad)?;
    let gamma = -*diagonal.first().ok_or_else(bad)?;
    *diagonal.first_mut().ok_or_else(bad)? -= gamma;
    *diagonal.get_mut(n - 1).ok_or_else(bad)? -= corner * corner / gamma;
    let mut column = vec![(0.0, 0.0); n];
    column.first_mut().ok_or_else(bad)?.0 = gamma;
    column.get_mut(n - 1).ok_or_else(bad)?.0 = corner;
    let mut second = tridiagonal(&low, &diagonal, &up, rhs).ok_or_else(bad)?;
    let correction = tridiagonal(&low, &diagonal, &up, column).ok_or_else(bad)?;
    let weigh = |list: &[Spot]| -> Option<Spot> {
        Some(add(*list.first()?, *list.get(n - 1)?, corner / gamma))
    };
    let denominator = 1.0 + weigh(&correction).ok_or_else(bad)?.0;
    if !denominator.is_finite() || denominator.abs() <= 1e-12 {
        return Err(bad());
    }
    let top = weigh(&second).ok_or_else(bad)?;
    for (value, step) in second.iter_mut().zip(&correction) {
        *value = add(*value, top, -step.0 / denominator);
    }
    from_second(p, &h, &second).ok_or_else(bad)
}

/// The spline through `p` whose tangent at each point runs to that point's handle.
fn handled(p: &[Spot], handles: &[Spot], periodic: bool) -> Result<Vec<[Spot; 4]>, String> {
    let bad = || refused("splines with these tangent handles");
    let count = if periodic {
        p.len().saturating_sub(1)
    } else {
        p.len()
    };
    if handles.len() != count || count < 2 || periodic && p.first() != p.last() {
        return Err(bad());
    }
    let chord = |a: usize, b: usize| -> Option<f64> {
        let (a, b) = (p.get(a)?, p.get(b)?);
        Some((b.0 - a.0).hypot(b.1 - a.1))
    };
    let mut derivatives = Vec::with_capacity(count);
    for (i, &handle) in handles.iter().enumerate() {
        let before = if i > 0 {
            chord(i - 1, i)
        } else if periodic {
            chord(count - 1, count)
        } else {
            None
        };
        let after = chord(i, i + 1);
        // What a handle's arm is measured against: a third of the chords beside it.
        let unit = match (before, after) {
            (Some(a), Some(b)) => (a + b) / 2.0,
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => 1.0,
        } / 3.0;
        let unit = unit.max(1e-9);
        let &point = p.get(i).ok_or_else(bad)?;
        let toward = if periodic || i + 1 < p.len() {
            add(handle, point, -1.0)
        } else {
            add(point, handle, -1.0)
        };
        derivatives.push((toward.0 / unit, toward.1 / unit));
    }
    let spans = if periodic { count } else { count - 1 };
    (0..spans)
        .map(|i| {
            let (a, b) = (*p.get(i).ok_or_else(bad)?, *p.get(i + 1).ok_or_else(bad)?);
            let d0 = *derivatives.get(i).ok_or_else(bad)?;
            let d1 = *derivatives.get((i + 1) % count).ok_or_else(bad)?;
            let third = chord(i, i + 1).ok_or_else(bad)?.max(1e-9) / 3.0;
            Ok([a, add(a, d0, third), add(b, d1, -third), b])
        })
        .collect()
}

/// The point and derivative of a span at `t`.
fn evaluate(span: &[Pole], t: f64) -> (Spot, Spot) {
    let mut poles: Vec<[f64; 3]> = span.iter().map(|&(x, y, w)| [x * w, y * w, w]).collect();
    let degree = poles.len().saturating_sub(1);
    let mix = |a: [f64; 3], b: [f64; 3]| -> [f64; 3] {
        let ([ax, ay, aw], [bx, by, bw]) = (a, b);
        [ax + (bx - ax) * t, ay + (by - ay) * t, aw + (bw - aw) * t]
    };
    // De Casteljau down to the last two points, whose difference gives the derivative.
    while poles.len() > 2 {
        poles = poles
            .windows(2)
            .filter_map(|pair| match pair {
                [a, b] => Some(mix(*a, *b)),
                _ => None,
            })
            .collect();
    }
    let (first, last) = match (poles.first(), poles.last()) {
        (Some(first), Some(last)) => (*first, *last),
        _ => return ((0.0, 0.0), (0.0, 0.0)),
    };
    let [x, y, w] = mix(first, last);
    let [dx, dy, dw] = {
        let ([ax, ay, aw], [bx, by, bw]) = (first, last);
        let n = degree as f64;
        [(bx - ax) * n, (by - ay) * n, (bw - aw) * n]
    };
    (
        (x / w, y / w),
        ((dx * w - x * dw) / (w * w), (dy * w - y * dw) / (w * w)),
    )
}

/// The length of a span, by Gauss's eight-point rule on 32 parts of it.
pub(crate) fn length(span: &[Pole]) -> f64 {
    const RULE: [(f64, f64); 4] = [
        (0.183_434_642_495_649_8, 0.362_683_783_378_362),
        (0.525_532_409_916_329, 0.313_706_645_877_887_3),
        (0.796_666_477_413_626_7, 0.222_381_034_453_374_5),
        (0.960_289_856_497_536_2, 0.101_228_536_290_376_3),
    ];
    const PARTS: u32 = 32;
    let half = 0.5 / f64::from(PARTS);
    let speed = |t: f64| {
        let (_, (dx, dy)) = evaluate(span, t);
        dx.hypot(dy)
    };
    (0..PARTS)
        .map(|part| {
            let middle = (2.0 * f64::from(part) + 1.0) * half;
            RULE.iter()
                .map(|(at, weight)| {
                    weight * (speed(middle - at * half) + speed(middle + at * half))
                })
                .sum::<f64>()
                * half
        })
        .sum()
}

/// Points along the spans, for telling which side of a line or loop a curve runs.
pub(crate) fn outline(spans: &[Span], steps: u32) -> Vec<Spot> {
    let mut out = Vec::new();
    for (number, span) in spans.iter().enumerate() {
        for step in u32::from(number > 0)..=steps {
            out.push(evaluate(span, f64::from(step) / f64::from(steps)).0);
        }
    }
    out
}

/// The statements that draw one span: its poles, then the curve. With `keep`, the segment is
/// kept under that name.
pub(crate) fn draw_lines(
    plane: SketchPlane,
    span: &[Pole],
    turns: Option<Turns>,
    construction: &str,
) -> Result<String, String> {
    let degree = span.len().saturating_sub(1);
    let mut out = format!("    StartPoles {degree}\n");
    let suffix = plane.suffix();
    for (number, &(x, y, w)) in span.iter().enumerate() {
        out.push_str(&format!(
            "    Pole{suffix} {number}, {}, {}\n",
            plane.turned_arguments((x, y), turns)?,
            decimal(w)
        ));
    }
    let long = meters(length(span))?;
    out.push_str(&format!("    AddBezier {construction}, {long}\n"));
    Ok(out)
}

/// Unverified: `ISketchManager::CreateEquationSpline2`, that its equations are read in the
/// part's length unit (`IModelDoc2::GetUnits`), and `ISketchSegment::GetLength`. The length
/// check stops the macro where the curve is not the one asked for.
pub(crate) const BEZIER_PRELUDE: &str = r#"
Private Sub StartPoles(ByVal Degree As Long)
    ReDim PoleX(0 To Degree)
    ReDim PoleY(0 To Degree)
    ReDim PoleW(0 To Degree)
End Sub

Private Sub Pole(ByVal Index As Long, ByVal X As Double, ByVal Y As Double, ByVal W As Double)
    PoleX(Index) = X
    PoleY(Index) = Y
    PoleW(Index) = W
End Sub

' How many of the part's length units make a meter; equations are read in that unit.
Private Function UnitsPerMeter() As Double
    Dim Units As Variant
    Units = Part.GetUnits()
    Select Case Units(0)
        Case 0: UnitsPerMeter = 1000
        Case 1: UnitsPerMeter = 100
        Case 2: UnitsPerMeter = 1
        Case 3: UnitsPerMeter = 1 / 0.0254
        Case 4: UnitsPerMeter = 1 / 0.3048
        Case Else: Fail "the part template's length unit cannot be written in an equation"
    End Select
End Function

' A number as an equation takes it, whatever the decimal separator of the computer.
Private Function EquationNumber(ByVal Value As Double) As String
    EquationNumber = "(" & Replace(Format$(Value, "0.000000000000000"), ",", ".") & ")"
End Function

' One Bezier span as an equation-driven curve, t from 0 to 1. Weights that differ make it a
' ratio of two polynomials.
Private Sub AddBezier(ByVal Construction As Boolean, ByVal Expected As Double)
    Set LastBezier = BezierSeg(Construction, Expected)
End Sub

Private Function BezierSeg(ByVal Construction As Boolean, ByVal Expected As Double) As Object
    Dim Degree As Long
    Degree = UBound(PoleX)
    Dim Rational As Boolean
    Dim I As Long
    For I = 1 To Degree
        If PoleW(I) <> PoleW(0) Then Rational = True
    Next I
    Dim Scaled As Double
    Scaled = UnitsPerMeter()
    Dim X As String
    Dim Y As String
    Dim Below As String
    Dim Term As String
    Dim Ways As Double
    Dim Weight As Double
    Ways = 1
    For I = 0 To Degree
        Term = EquationNumber(Ways)
        If I < Degree Then Term = Term & "*(1-t)^" & CStr(Degree - I)
        If I > 0 Then Term = Term & "*t^" & CStr(I)
        If I > 0 Then
            X = X & "+"
            Y = Y & "+"
            Below = Below & "+"
        End If
        Weight = 1
        If Rational Then Weight = PoleW(I)
        X = X & EquationNumber(Weight * PoleX(I) * Scaled) & "*" & Term
        Y = Y & EquationNumber(Weight * PoleY(I) * Scaled) & "*" & Term
        Below = Below & EquationNumber(Weight) & "*" & Term
        Ways = Ways * (Degree - I) / (I + 1)
    Next I
    If Rational Then
        X = "(" & X & ")/(" & Below & ")"
        Y = "(" & Y & ")/(" & Below & ")"
    End If
    Dim Seg As Object
    Set Seg = Part.SketchManager.CreateEquationSpline2(X, Y, "", "0", "1", False, 0, 0, 0, True, True)
    Placed Seg, Construction
    If Abs(Seg.GetLength() - Expected) > 0.0000001 Then Fail "a spline or conic was not drawn as the design has it"
    Set BezierSeg = Seg
End Function
"#;

pub(crate) const BEZIER_AT_PRELUDE: &str = r#"
Private Sub PoleAt(ByVal Index As Long, ByVal X As Double, ByVal Y As Double, ByVal Z As Double, ByVal W As Double)
    Dim SX As Double
    Dim SY As Double
    ToSketch X, Y, Z, SX, SY
    Pole Index, SX, SY, W
End Sub
"#;
