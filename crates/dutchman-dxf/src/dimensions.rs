//! Dimensions: the text one shows, and the lines and arrows it is drawn with. Both come from
//! neutral measurements, reference points, and replacement text only.

use cadmpeg_ir::design::dimension::Dimension as Nominal;
use cadmpeg_ir::design::parameter::{LimitSide, Tolerance};
use cadmpeg_ir::pmi::display::NumberFormat;
use cadmpeg_ir::pmi::{
    DimensionDisplay, FitZone, LimitsAndFits, MeasuredAlong, PmiDimension, PmiDimensionKind,
};

use crate::entities::{Align, Dimension, Entity, Measure};
use crate::text::{lines, paragraph, room, stacked, LINE_SPACING};

/// The length of an arrow, in millimeters of the page.
pub(crate) const ARROW: f64 = 2.5;
/// The gap between a reference point and its extension line, and around the text.
pub(crate) const GAP: f64 = 0.625;
/// How far an extension line runs past the dimension line.
pub(crate) const EXTENSION_PAST: f64 = 1.25;
/// Two points closer than this, in millimeters, are one.
const SAME_POINT: f64 = 1e-9;
/// The sine of the angle at which two directions count as parallel.
const PARALLEL: f64 = 1e-6;

/// The dimensions DXF text and lines are written for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Distance,
    HorizontalDistance,
    VerticalDistance,
    Radius,
    Diameter,
    Angle,
}

pub(crate) fn kind(dimension: &PmiDimension) -> Option<Kind> {
    match (&dimension.dimension, &dimension.along) {
        (PmiDimensionKind::Linear | PmiDimensionKind::Extent, along) => Some(match along {
            Some(MeasuredAlong::SheetX) => Kind::HorizontalDistance,
            Some(MeasuredAlong::SheetY) => Kind::VerticalDistance,
            Some(MeasuredAlong::Direction(_)) | None => Kind::Distance,
        }),
        (PmiDimensionKind::Radius, _) => Some(Kind::Radius),
        (PmiDimensionKind::Diameter, _) => Some(Kind::Diameter),
        (
            PmiDimensionKind::Angular
            | PmiDimensionKind::AngularSize
            | PmiDimensionKind::AngularLocation,
            _,
        ) => Some(Kind::Angle),
        _ => None,
    }
}

/// The text a dimension shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Label {
    /// The replacement text, else the measurement with its prefix, unit, and suffix.
    pub main: String,
    /// The upper and lower deviation shown after the measurement, in the unit shown.
    pub deviations: Option<[f64; 2]>,
    /// Whether a frame around the text says that the value is theoretically exact.
    pub framed: bool,
}

impl Label {
    /// The text as DXF stores it, with unequal deviations one above the other.
    pub(crate) fn coded(&self) -> String {
        let mut text = paragraph(&self.main);
        if let Some([upper, lower]) = self.deviations {
            if upper == -lower {
                text.push_str(&paragraph(&format!(" ±{}", plain_number(upper.abs()))));
            } else {
                text.push(' ');
                text.push_str(&stacked(&signed(upper), &signed(lower)));
            }
        }
        text
    }

    /// The text without DXF's own coding: unequal deviations stand beside each other.
    fn plain(&self) -> String {
        let mut text = self.main.clone();
        if let Some([upper, lower]) = self.deviations {
            if upper == -lower {
                text.push_str(&format!(" ±{}", plain_number(upper.abs())));
            } else {
                text.push_str(&format!(" {}/{}", signed(upper), signed(lower)));
            }
        }
        text
    }

    /// The frame around a text at `center`, where it has one.
    pub(crate) fn frame(&self, center: [f64; 2], height: f64) -> Option<Entity> {
        let [x, y] = center;
        let [width, height] = room(&self.plain(), height).map(|side| side / 2.0 + GAP);
        self.framed.then(|| Entity::Polyline {
            points: vec![
                [x - width, y - height],
                [x + width, y - height],
                [x + width, y + height],
                [x - width, y + height],
            ],
            closed: true,
        })
    }

    /// The text as single lines around `center`, which every reader of DXF shows.
    pub(crate) fn drawn(&self, center: [f64; 2], height: f64) -> Vec<Entity> {
        let text = self.plain();
        let [x, y] = center;
        let count = lines(&text).count() as f64;
        let first = y + (count - 1.0) / 2.0 * LINE_SPACING * height - height / 2.0;
        lines(&text)
            .enumerate()
            .filter(|(_, line)| !line.is_empty())
            .map(|(index, line)| Entity::Text {
                position: [x, first - index as f64 * LINE_SPACING * height],
                height,
                rotation: 0.0,
                align: Align::Center,
                text: line.to_owned(),
            })
            .collect()
    }
}

/// The text a dimension shows: the replacement text, else its measurement in the source's
/// number format, with the kind's prefix or unit where the format states none, and its
/// tolerance.
pub(crate) fn label(
    text_override: Option<&str>,
    dimension: Option<&PmiDimension>,
    display: Option<&DimensionDisplay>,
) -> Option<Label> {
    let framed = dimension.is_some_and(|stated| stated.tolerance == Some(Tolerance::Basic));
    if let Some(text) = text_override {
        return Some(Label {
            main: text.to_owned(),
            deviations: None,
            framed,
        });
    }
    let dimension = dimension?;
    let kind = kind(dimension)?;
    let display_value = |value: f64| match kind {
        Kind::Angle => value.to_degrees(),
        _ => value,
    };
    let Some(Nominal::Literal(nominal)) = &dimension.nominal else {
        return None;
    };
    let mut value = display_value(nominal.value.get());
    if display.and_then(|display| display.negated) == Some(true) {
        value = -value;
    }
    let format = display.and_then(|display| display.number_format.as_ref());
    let prefix = format
        .and_then(|format| format.prefix.as_deref())
        .unwrap_or(match kind {
            Kind::Radius => "R",
            Kind::Diameter => "⌀",
            _ => "",
        });
    let suffix = format
        .and_then(|format| format.suffix.as_deref())
        .unwrap_or("");
    let unit = match kind {
        Kind::Angle if suffix.contains('°') => "",
        Kind::Angle => "°",
        _ if format.and_then(|format| format.unit_shown) == Some(true) => " mm",
        _ => "",
    };
    let mut main = format!("{prefix}{}{unit}{suffix}", formatted(value, format));
    let mut deviations = None;
    match &dimension.tolerance {
        Some(Tolerance::Deviations(stated)) => {
            deviations = Some([
                display_value(stated.upper.get()),
                display_value(stated.lower.get()),
            ]);
        }
        Some(Tolerance::Fit { fit, .. }) => {
            main.push(' ');
            main.push_str(&designation(fit));
        }
        Some(Tolerance::SingleLimit(LimitSide::Minimum)) => main.push_str(" MIN"),
        Some(Tolerance::SingleLimit(LimitSide::Maximum)) => main.push_str(" MAX"),
        Some(Tolerance::General | Tolerance::Basic) | None => {}
    }
    Some(Label {
        main,
        deviations,
        framed,
    })
}

/// A fit as drawings write it: a capital letter for a hole, a small one for a shaft.
fn designation(fit: &LimitsAndFits) -> String {
    let letter = fit.form_variance.as_str();
    let letter = match fit.zone {
        FitZone::Hole => letter.to_owned(),
        FitZone::Shaft => letter.to_lowercase(),
    };
    format!("{letter}{}", fit.grade.as_str())
}

/// A number in the source's format, or with ten places at most where the source states none.
fn formatted(value: f64, format: Option<&NumberFormat>) -> String {
    let Some(format) = format else {
        return without_empty_sign(plain_number(value));
    };
    let step = format.round_to.map(|step| step.get()).filter(|s| *s > 0.0);
    let value = step.map_or(value, |step| (value / step).round() * step);
    let text = match format.decimals {
        Some(places) => {
            let text = format!("{value:.*}", usize::from(places.min(15)));
            if format.trim_zeros == Some(true) {
                trimmed(&text)
            } else {
                text
            }
        }
        None => plain_number(value),
    };
    without_empty_sign(text)
}

/// The number without its sign where a small negative one was rounded to zero.
fn without_empty_sign(text: String) -> String {
    match text.strip_prefix('-') {
        Some(digits) if digits.chars().all(|c| matches!(c, '0' | '.')) => digits.to_owned(),
        _ => text,
    }
}

/// A number without the noise of binary fractions.
fn plain_number(value: f64) -> String {
    trimmed(&format!("{value:.10}"))
}

fn trimmed(text: &str) -> String {
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text.to_owned()
    }
}

fn signed(value: f64) -> String {
    let text = plain_number(value.abs());
    if text == "0" {
        text
    } else if value > 0.0 {
        format!("+{text}")
    } else {
        format!("-{text}")
    }
}

/// Where a dimension's parts are on the page.
pub(crate) struct Layout<'a> {
    pub kind: Option<Kind>,
    /// The two points it measures between, or the center of a circle and a point on it, or two
    /// opposite points of a circle.
    pub anchors: &'a [[f64; 2]],
    /// The center of the text.
    pub text_at: [f64; 2],
    /// A point the dimension line passes, where the source states one; else the text's.
    pub line_at: Option<[f64; 2]>,
    /// The directions of the dimension line and the extension lines, in radians, where the
    /// source states them.
    pub directions: Option<[f64; 2]>,
    /// Millimeters of the model in one millimeter of the page.
    pub model_per_page: f64,
}

/// A dimension with its lines, arrows, and text, or `None` where the source's reference points
/// do not place them.
pub(crate) fn drawn(
    layout: &Layout<'_>,
    label: &Label,
    value: Option<f64>,
    height: f64,
) -> Option<Dimension> {
    let [a, b] = layout.anchors else {
        return None;
    };
    let mut pen = Pen {
        text_at: layout.text_at,
        half: room(&label.plain(), height).map(|side| side / 2.0),
        drawing: Vec::new(),
    };
    let measure = match layout.kind? {
        Kind::Distance | Kind::HorizontalDistance | Kind::VerticalDistance => {
            linear(&mut pen, layout, *a, *b)?
        }
        Kind::Radius => radius(&mut pen, *a, *b)?,
        Kind::Diameter => diameter(&mut pen, *a, *b)?,
        Kind::Angle => return None,
    };
    let text = label.coded();
    pen.drawing.extend(label.drawn(layout.text_at, height));
    pen.drawing.extend(label.frame(layout.text_at, height));
    Some(Dimension {
        measure,
        text,
        text_at: layout.text_at,
        text_height: height,
        value,
        model_per_page: layout.model_per_page,
        tolerance: label.deviations,
        framed: label.framed,
        drawing: pen.drawing,
    })
}

pub(crate) fn sub([ax, ay]: [f64; 2], [bx, by]: [f64; 2]) -> [f64; 2] {
    [ax - bx, ay - by]
}

/// The point `t` along `direction` from `from`.
pub(crate) fn along([x, y]: [f64; 2], [dx, dy]: [f64; 2], t: f64) -> [f64; 2] {
    [x + dx * t, y + dy * t]
}

fn dot([ax, ay]: [f64; 2], [bx, by]: [f64; 2]) -> f64 {
    ax * bx + ay * by
}

fn cross([ax, ay]: [f64; 2], [bx, by]: [f64; 2]) -> f64 {
    ax * by - ay * bx
}

/// The direction and length of a vector, or `None` where it has no direction.
pub(crate) fn direction([x, y]: [f64; 2]) -> Option<([f64; 2], f64)> {
    let length = x.hypot(y);
    (length.is_finite() && length > SAME_POINT).then_some(([x / length, y / length], length))
}

/// The lines of one dimension, broken where its text stands.
struct Pen {
    text_at: [f64; 2],
    /// Half the text's width and height.
    half: [f64; 2],
    drawing: Vec<Entity>,
}

impl Pen {
    fn line(&mut self, start: [f64; 2], end: [f64; 2]) {
        self.drawing.push(Entity::Line { start, end });
    }

    /// A filled arrow with its tip at `tip`; its body lies toward `body`.
    fn arrow(&mut self, tip: [f64; 2], body: [f64; 2], size: f64) {
        self.drawing.push(arrow(tip, body, size));
    }

    /// An extension line from a reference point past the dimension line.
    fn extension(&mut self, from: [f64; 2], to: [f64; 2]) {
        if let Some((toward, length)) = direction(sub(to, from)) {
            let start = if length > GAP {
                along(from, toward, GAP)
            } else {
                from
            };
            self.line(start, along(to, toward, EXTENSION_PAST));
        }
    }

    /// Where the text lies on the line through `from` along `toward`, and half the gap it needs
    /// there. `None` when the text stands beside the line.
    fn gap(&self, from: [f64; 2], toward: [f64; 2]) -> Option<(f64, f64)> {
        let [half_width, half_height] = self.half;
        let [ux, uy] = toward.map(f64::abs);
        let text = sub(self.text_at, from);
        if cross(toward, text).abs() >= half_width * uy + half_height * ux {
            return None;
        }
        let reach = |half: f64, share: f64| {
            if share > PARALLEL {
                half / share
            } else {
                f64::INFINITY
            }
        };
        let half = reach(half_width, ux).min(reach(half_height, uy));
        Some((dot(text, toward), half + GAP))
    }

    /// The line from `from` over `length`, broken at the text, or running on to it where the
    /// text stands outside.
    fn dimension_line(&mut self, from: [f64; 2], toward: [f64; 2], length: f64) {
        let mut pieces = Vec::new();
        match self.gap(from, toward) {
            None => pieces.push((0.0, length)),
            Some((text, half)) => {
                let (before, after) = (text - half, text + half);
                if before >= length {
                    pieces.push((0.0, before));
                } else if after <= 0.0 {
                    pieces.push((after, length));
                } else {
                    if before > 0.0 {
                        pieces.push((0.0, before));
                    }
                    if after < length {
                        pieces.push((after, length));
                    }
                }
            }
        }
        for (start, end) in pieces {
            self.line(along(from, toward, start), along(from, toward, end));
        }
    }
}

/// A filled arrow with its tip at `tip`; its body lies toward `body`.
pub(crate) fn arrow(tip: [f64; 2], body: [f64; 2], size: f64) -> Entity {
    let [dx, dy] = body;
    let base = along(tip, body, size);
    let across = [-dy, dx];
    Entity::Solid {
        corners: [
            tip,
            along(base, across, size / 6.0),
            along(base, across, -size / 6.0),
        ],
    }
}

/// An arrow that leaves room for its partner on a short line.
pub(crate) fn arrow_size(length: f64) -> f64 {
    (length / 4.0).min(ARROW)
}

fn linear(pen: &mut Pen, layout: &Layout<'_>, a: [f64; 2], b: [f64; 2]) -> Option<Measure> {
    let turned = |angle: f64| [angle.cos(), angle.sin()];
    let line = match (layout.directions, layout.kind) {
        (Some([line, _]), _) => turned(line),
        (None, Some(Kind::HorizontalDistance)) => [1.0, 0.0],
        (None, Some(Kind::VerticalDistance)) => [0.0, 1.0],
        _ => direction(sub(b, a))?.0,
    };
    let [ux, uy] = line;
    let extension = layout
        .directions
        .map_or([-uy, ux], |[_, extension]| turned(extension));
    let turn = cross(extension, line);
    if turn.abs() < PARALLEL {
        return None;
    }
    // Each extension line runs from its reference point to the dimension line.
    let line_at = layout.line_at.unwrap_or(layout.text_at);
    let foot = |from| along(from, extension, -cross(sub(from, line_at), line) / turn);
    let (start, end) = (foot(a), foot(b));
    let (toward, length) = direction(sub(end, start))?;
    pen.extension(a, start);
    pen.extension(b, end);
    pen.dimension_line(start, toward, length);
    let size = arrow_size(length);
    pen.arrow(start, toward, size);
    pen.arrow(end, toward.map(|part| -part), size);
    Some(match (layout.directions, layout.kind) {
        (None, Some(Kind::Distance)) => Measure::Aligned {
            first: a,
            second: b,
            line_at: end,
        },
        (directions, _) => Measure::Linear {
            first: a,
            second: b,
            line_at: end,
            angle: uy.atan2(ux).to_degrees(),
            oblique: directions
                .map(|_| turn_between(line, extension))
                .filter(|turn| (turn - 90.0).abs() > PARALLEL),
        },
    })
}

/// The angle from the direction `line` to the direction `extension`, both of lines without a
/// front, so from 0 to 180 degrees.
fn turn_between(line: [f64; 2], extension: [f64; 2]) -> f64 {
    cross(line, extension)
        .atan2(dot(line, extension))
        .to_degrees()
        .rem_euclid(180.0)
}

/// The direction from a circle's center to its dimension's text, or to the stated point where
/// the text stands on the center.
fn toward_text(pen: &Pen, center: [f64; 2], on: [f64; 2]) -> Option<([f64; 2], f64)> {
    let stated = direction(sub(on, center))?;
    Some((
        direction(sub(pen.text_at, center)).map_or(stated.0, |(toward, _)| toward),
        stated.1,
    ))
}

/// How far a leader runs from the circle to its text.
fn leader(pen: &Pen, on: [f64; 2], toward: [f64; 2]) -> f64 {
    pen.gap(on, toward)
        .map_or(0.0, |(text, half)| (text - half).max(0.0))
}

fn radius(pen: &mut Pen, center: [f64; 2], stated: [f64; 2]) -> Option<Measure> {
    let (toward, radius) = toward_text(pen, center, stated)?;
    let on = along(center, toward, radius);
    let leader = leader(pen, on, toward);
    if leader > 0.0 {
        // The text stands outside: the line comes to the circle from it.
        pen.line(on, along(on, toward, leader));
        pen.arrow(on, toward, arrow_size(leader));
    } else {
        pen.dimension_line(center, toward, radius);
        pen.arrow(on, toward.map(|part| -part), arrow_size(radius));
    }
    Some(Measure::Radius { center, on, leader })
}

fn diameter(pen: &mut Pen, first: [f64; 2], second: [f64; 2]) -> Option<Measure> {
    let [ax, ay] = first;
    let [bx, by] = second;
    let center = [(ax + bx) / 2.0, (ay + by) / 2.0];
    let (toward, radius) = toward_text(pen, center, second)?;
    let near = along(center, toward, radius);
    let far = along(center, toward, -radius);
    let leader = leader(pen, near, toward);
    pen.dimension_line(far, toward, 2.0 * radius);
    let size = arrow_size(2.0 * radius);
    pen.arrow(far, toward, size);
    pen.arrow(near, toward.map(|part| -part), size);
    Some(Measure::Diameter { near, far, leader })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::parameter::Deviations;
    use cadmpeg_ir::pmi::{PmiQuantity, PmiValue};
    use cadmpeg_ir::scalar::FiniteReal;

    fn dimension(kind: PmiDimensionKind, value: f64, quantity: PmiQuantity) -> PmiDimension {
        let mut dimension = PmiDimension::new(kind);
        dimension.nominal = PmiValue::new(value, quantity).map(Nominal::Literal);
        dimension
    }

    fn display(number_format: NumberFormat) -> DimensionDisplay {
        DimensionDisplay {
            number_format: Some(number_format),
            negated: None,
            line_directions: None,
            anchors: Vec::new(),
            line_at: None,
        }
    }

    fn number_format() -> NumberFormat {
        NumberFormat {
            prefix: None,
            suffix: None,
            decimals: None,
            trim_zeros: None,
            round_to: None,
            unit_shown: None,
        }
    }

    fn shown(text: &str) -> Label {
        Label {
            main: text.into(),
            ..Label::default()
        }
    }

    fn layout(kind: Kind, anchors: &[[f64; 2]], text_at: [f64; 2]) -> Layout<'_> {
        Layout {
            kind: Some(kind),
            anchors,
            text_at,
            line_at: None,
            directions: None,
            model_per_page: 1.0,
        }
    }

    fn lines(dimension: &Dimension) -> Vec<[[f64; 2]; 2]> {
        dimension
            .drawing
            .iter()
            .filter_map(|entity| match entity {
                Entity::Line { start, end } => Some([*start, *end]),
                _ => None,
            })
            .collect()
    }

    fn arrow_tips(dimension: &Dimension) -> Vec<[f64; 2]> {
        dimension
            .drawing
            .iter()
            .filter_map(|entity| match entity {
                Entity::Solid { corners } => Some(corners[0]),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn angular_labels_keep_degrees_and_signed_tolerances() {
        for kind in [PmiDimensionKind::Angular, PmiDimensionKind::AngularSize] {
            let mut angle = dimension(kind, std::f64::consts::FRAC_PI_2, PmiQuantity::Angle);
            angle.tolerance = Some(Tolerance::Deviations(
                Deviations::from_limits(0.0, -0.5_f64.to_radians(), 1.0_f64.to_radians()).unwrap(),
            ));
            let label = label(None, Some(&angle), None).unwrap();
            assert_eq!(label.main, "90°");
            assert_eq!(label.coded(), "90\\U+00B0 {\\H0.7x;\\S+1^ -0.5;}");
        }
    }

    #[test]
    fn labels_require_measurements_and_keep_replacements_and_tolerances() {
        let mut diameter = PmiDimension::new(PmiDimensionKind::Diameter);
        assert_eq!(label(None, Some(&diameter), None), None);
        diameter = dimension(PmiDimensionKind::Diameter, 30.0, PmiQuantity::Length);
        diameter.tolerance = Some(Tolerance::Deviations(
            Deviations::from_limits(0.0, -0.1, 0.2).unwrap(),
        ));
        assert_eq!(
            label(None, Some(&diameter), None),
            Some(Label {
                main: "⌀30".into(),
                deviations: Some([0.2, -0.1]),
                framed: false,
            })
        );
        diameter.tolerance = Some(Tolerance::Deviations(
            Deviations::from_limits(0.0, -0.1, 0.1).unwrap(),
        ));
        assert_eq!(
            label(None, Some(&diameter), None).unwrap().coded(),
            "%%c30 \\U+00B10.1"
        );
        assert_eq!(
            label(Some("TYP"), Some(&diameter), None),
            Some(shown("TYP"))
        );
        assert_eq!(label(Some("TYP"), None, None), Some(shown("TYP")));
        let area = dimension(
            PmiDimensionKind::Area {
                holes_excluded: None,
            },
            9.0,
            PmiQuantity::Area,
        );
        assert_eq!(label(None, Some(&area), None), None);
    }

    #[test]
    fn an_exact_value_stands_in_a_frame() {
        let mut exact = dimension(PmiDimensionKind::Linear, 30.0, PmiQuantity::Length);
        assert_eq!(label(None, Some(&exact), None), Some(shown("30")));
        exact.tolerance = Some(Tolerance::Basic);
        let label = label(None, Some(&exact), None).unwrap();
        assert_eq!((label.coded().as_str(), label.framed), ("30", true));
        let drawn = drawn(
            &layout(
                Kind::HorizontalDistance,
                &[[0.0, 0.0], [30.0, 0.0]],
                [15.0, 10.0],
            ),
            &label,
            Some(30.0),
            2.5,
        )
        .unwrap();
        assert!(drawn.framed);
        // The text takes 4 by 2.5 mm, with 0.625 mm free on each side.
        let Some(Entity::Polyline { points, closed }) = drawn.drawing.last() else {
            panic!("a frame was expected: {drawn:?}")
        };
        assert!(*closed);
        assert_eq!(
            points.as_slice(),
            [
                [12.375, 8.125],
                [17.625, 8.125],
                [17.625, 11.875],
                [12.375, 11.875]
            ]
        );
    }

    #[test]
    fn an_extent_is_a_distance_along_its_axis() {
        let mut extent = PmiDimension::new(PmiDimensionKind::Extent);
        assert_eq!(kind(&extent), Some(Kind::Distance));
        extent.along = Some(MeasuredAlong::SheetX);
        assert_eq!(kind(&extent), Some(Kind::HorizontalDistance));
        extent.along = Some(MeasuredAlong::SheetY);
        assert_eq!(kind(&extent), Some(Kind::VerticalDistance));
    }

    #[test]
    fn labels_follow_the_source_number_format() {
        let radius = dimension(PmiDimensionKind::Radius, 7.126, PmiQuantity::Length);
        let text = |format| {
            label(None, Some(&radius), Some(&display(format)))
                .unwrap()
                .main
        };
        assert_eq!(
            text(NumberFormat {
                prefix: Some("2x R".into()),
                suffix: Some(" TYP".into()),
                decimals: Some(2),
                ..number_format()
            }),
            "2x R7.13 TYP"
        );
        assert_eq!(
            text(NumberFormat {
                decimals: Some(1),
                unit_shown: Some(true),
                ..number_format()
            }),
            "R7.1 mm"
        );
        assert_eq!(
            text(NumberFormat {
                round_to: FiniteReal::new(0.05),
                ..number_format()
            }),
            "R7.15"
        );
        let trimmed = NumberFormat {
            decimals: Some(2),
            trim_zeros: Some(true),
            ..number_format()
        };
        assert_eq!(formatted(30.0, Some(&trimmed)), "30");
        // Degrees worked out from radians keep no noise, with a format and without one.
        let sixty = std::f64::consts::FRAC_PI_3.to_degrees();
        assert_eq!(formatted(sixty, None), "60");
        assert_eq!(formatted(sixty, Some(&number_format())), "60");
        assert_eq!(formatted(-1e-14, None), "0");
        assert_eq!(formatted(12.345, None), "12.345");
        assert_eq!(formatted(30.5, Some(&trimmed)), "30.5");
        assert_eq!(formatted(-0.001, Some(&trimmed)), "0");
    }

    #[test]
    fn a_horizontal_distance_has_extension_lines_a_broken_line_and_two_arrows() {
        let anchors = [[35.0, 180.0], [95.0, 180.0]];
        let drawn = drawn(
            &layout(Kind::HorizontalDistance, &anchors, [65.0, 160.0]),
            &shown("30"),
            Some(30.0),
            2.5,
        )
        .unwrap();
        assert_eq!(
            drawn.measure,
            Measure::Linear {
                first: [35.0, 180.0],
                second: [95.0, 180.0],
                line_at: [95.0, 160.0],
                angle: 0.0,
                oblique: None,
            }
        );
        // The text is 4 mm wide, with 0.625 mm free on each side.
        assert_eq!(
            lines(&drawn),
            [
                [[35.0, 179.375], [35.0, 158.75]],
                [[95.0, 179.375], [95.0, 158.75]],
                [[35.0, 160.0], [62.375, 160.0]],
                [[67.625, 160.0], [95.0, 160.0]],
            ]
        );
        assert_eq!(arrow_tips(&drawn), [[35.0, 160.0], [95.0, 160.0]]);
    }

    #[test]
    fn the_text_of_the_drawing_is_plain_single_lines_around_its_place() {
        let texts = |label: &Label| {
            let drawn: Vec<_> = label
                .drawn([10.0, 20.0], 3.0)
                .into_iter()
                .map(|entity| match entity {
                    Entity::Text {
                        position,
                        align: Align::Center,
                        text,
                        ..
                    } => (position, text),
                    other => panic!("a centered line was expected: {other:?}"),
                })
                .collect();
            drawn
        };
        let with = |deviations| Label {
            main: "⌀30".into(),
            deviations: Some(deviations),
            framed: false,
        };
        // Its middle is at 20, so a line 3 mm high stands on 18.5.
        assert_eq!(
            texts(&with([0.2, -0.1])),
            [([10.0, 18.5], "⌀30 +0.2/-0.1".to_owned())]
        );
        assert_eq!(
            texts(&with([0.1, -0.1])),
            [([10.0, 18.5], "⌀30 ±0.1".to_owned())]
        );
        assert_eq!(
            texts(&shown("a\n\nb")),
            [
                ([10.0, 23.5], "a".to_owned()),
                ([10.0, 13.5], "b".to_owned())
            ]
        );
    }

    #[test]
    fn a_line_runs_on_to_a_text_outside_and_stays_whole_beside_one() {
        let anchors = [[0.0, 0.0], [10.0, 0.0]];
        let outside = drawn(
            &layout(Kind::HorizontalDistance, &anchors, [30.0, 20.0]),
            &shown("10"),
            None,
            2.5,
        )
        .unwrap();
        assert_eq!(lines(&outside)[2], [[0.0, 20.0], [27.375, 20.0]]);
        let mut beside = layout(Kind::HorizontalDistance, &anchors, [5.0, 25.0]);
        beside.line_at = Some([5.0, 20.0]);
        let beside = drawn(&beside, &shown("10"), None, 2.5).unwrap();
        assert_eq!(lines(&beside)[2], [[0.0, 20.0], [10.0, 20.0]]);
    }

    #[test]
    fn aligned_and_turned_distances_keep_their_directions() {
        let anchors = [[0.0, 0.0], [30.0, 40.0]];
        let aligned = drawn(
            &layout(Kind::Distance, &anchors, [-8.0, 6.0]),
            &shown("50"),
            None,
            2.5,
        )
        .unwrap();
        let Measure::Aligned { line_at, .. } = aligned.measure else {
            panic!("an aligned dimension was expected")
        };
        assert!((line_at[0] - 22.0).abs() < 1e-9 && (line_at[1] - 46.0).abs() < 1e-9);
        let mut turned = layout(Kind::Distance, &anchors, [15.0, 60.0]);
        turned.directions = Some([0.0, std::f64::consts::FRAC_PI_3]);
        let turned = drawn(&turned, &shown("30"), None, 2.5).unwrap();
        let Measure::Linear { angle, oblique, .. } = turned.measure else {
            panic!("a turned dimension was expected")
        };
        assert_eq!(angle, 0.0);
        assert!((oblique.unwrap() - 60.0).abs() < 1e-9);
        // The slant of the extension lines is measured from the dimension line, not the page.
        let slanted = |directions| {
            let mut layout = layout(Kind::Distance, &anchors, [15.0, 60.0]);
            layout.directions = Some(directions);
            match drawn(&layout, &shown("30"), None, 2.5).unwrap().measure {
                Measure::Linear { angle, oblique, .. } => (angle, oblique),
                other => panic!("a turned dimension was expected: {other:?}"),
            }
        };
        let (sixth, half) = (std::f64::consts::FRAC_PI_6, std::f64::consts::FRAC_PI_2);
        let (angle, oblique) = slanted([sixth, half]);
        assert!((angle - 30.0).abs() < 1e-9 && (oblique.unwrap() - 60.0).abs() < 1e-9);
        assert_eq!(slanted([sixth, sixth + half]).1, None);
        let mut parallel = layout(Kind::Distance, &anchors, [15.0, 60.0]);
        parallel.directions = Some([0.5, 0.5]);
        assert!(drawn(&parallel, &shown("30"), None, 2.5).is_none());
    }

    #[test]
    fn radii_and_diameters_point_at_their_text() {
        let circle = [[0.0, 0.0], [7.0, 0.0]];
        let outside = drawn(
            &layout(Kind::Radius, &circle, [0.0, 20.0]),
            &shown("R7"),
            None,
            2.5,
        )
        .unwrap();
        // The text is 2.5 mm high: the leader ends 1.25 + 0.625 mm below its center.
        assert_eq!(
            outside.measure,
            Measure::Radius {
                center: [0.0, 0.0],
                on: [0.0, 7.0],
                leader: 11.125,
            }
        );
        assert_eq!(lines(&outside), [[[0.0, 7.0], [0.0, 18.125]]]);
        let inside = drawn(
            &layout(Kind::Radius, &circle, [0.0, 0.0]),
            &shown("R7"),
            None,
            0.5,
        )
        .unwrap();
        assert_eq!(arrow_tips(&inside), [[7.0, 0.0]]);
        let across = [[-7.0, 0.0], [7.0, 0.0]];
        let diameter = drawn(
            &layout(Kind::Diameter, &across, [20.0, 0.0]),
            &shown("⌀14"),
            None,
            2.5,
        )
        .unwrap();
        assert_eq!(
            diameter.measure,
            Measure::Diameter {
                near: [7.0, 0.0],
                far: [-7.0, 0.0],
                leader: 9.375,
            }
        );
        assert_eq!(lines(&diameter), [[[-7.0, 0.0], [16.375, 0.0]]]);
        assert_eq!(arrow_tips(&diameter), [[-7.0, 0.0], [7.0, 0.0]]);
    }

    #[test]
    fn angles_and_incomplete_reference_points_have_no_lines() {
        let anchors = [[35.0, 180.0], [95.0, 180.0]];
        for (kind, anchors) in [
            (Kind::Angle, &anchors[..]),
            (Kind::Radius, &anchors[..1]),
            (Kind::Distance, &[[1.0, 1.0], [1.0, 1.0]][..]),
        ] {
            assert!(drawn(
                &layout(kind, anchors, [65.0, 160.0]),
                &shown("30"),
                None,
                2.5
            )
            .is_none());
        }
    }
}
