//! The entities of a DXF R2000 file. Coordinates and text heights are millimeters.

use dutchman_core::Error;

use crate::tags::{number, point, point3, positive, tag, Handles};
use crate::text::escaped;

/// Where along its line a text is placed from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Geometry already placed in page coordinates. Splines use the DXF knot convention.
#[derive(Clone, Debug)]
pub enum Entity {
    Line {
        start: [f64; 2],
        end: [f64; 2],
    },
    Arc {
        center: [f64; 2],
        radius: f64,
        start_degrees: f64,
        end_degrees: f64,
    },
    Circle {
        center: [f64; 2],
        radius: f64,
    },
    /// An ellipse or a counterclockwise arc of one. `major` runs from the center to the end of
    /// the major axis, `ratio` is the minor radius over the major one, and `range` holds the
    /// parameters of the arc's ends, a turn apart for a complete ellipse.
    Ellipse {
        center: [f64; 2],
        major: [f64; 2],
        ratio: f64,
        range: [f64; 2],
    },
    Polyline {
        points: Vec<[f64; 2]>,
        closed: bool,
    },
    Spline {
        degree: u16,
        knots: Vec<f64>,
        control_points: Vec<[f64; 2]>,
        weights: Vec<f64>,
    },
    /// A filled triangle.
    Solid {
        corners: [[f64; 2]; 3],
    },
    /// One line of plain text on its baseline.
    Text {
        position: [f64; 2],
        height: f64,
        rotation: f64,
        align: Align,
        text: String,
    },
    /// Text of any number of lines, already in DXF's own coding.
    Paragraph {
        position: [f64; 2],
        height: f64,
        rotation: f64,
        /// The point of the text at `position`: 1 to 9, by rows from the top left.
        attachment: u8,
        text: String,
    },
    Dimension(Box<Dimension>),
}

/// A dimension, with the lines and text it is drawn with.
#[derive(Clone, Debug)]
pub struct Dimension {
    pub measure: Measure,
    /// The text shown, already in DXF's own coding.
    pub text: String,
    pub text_at: [f64; 2],
    pub text_height: f64,
    /// The measured value, in millimeters of the model.
    pub value: Option<f64>,
    /// Millimeters of the model in one millimeter of the page.
    pub model_per_page: f64,
    /// The upper and lower deviation.
    pub tolerance: Option<[f64; 2]>,
    /// Whether a frame around the text says that the value is theoretically exact.
    pub framed: bool,
    /// What the dimension's block holds.
    pub drawing: Vec<Entity>,
}

/// What a dimension measures, in page coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Measure {
    /// The distance of two points, along the line through them.
    Aligned {
        first: [f64; 2],
        second: [f64; 2],
        line_at: [f64; 2],
    },
    /// The distance of two points along a direction, in degrees. `oblique` is the angle from
    /// that direction to the extension lines where they do not stand square on it.
    Linear {
        first: [f64; 2],
        second: [f64; 2],
        line_at: [f64; 2],
        angle: f64,
        oblique: Option<f64>,
    },
    Radius {
        center: [f64; 2],
        on: [f64; 2],
        leader: f64,
    },
    /// `near` is the end the text is at.
    Diameter {
        near: [f64; 2],
        far: [f64; 2],
        leader: f64,
    },
}

/// The name of the one text style and the one dimension style of a file.
pub(crate) const STYLE: &str = "Standard";
/// The text height of the dimension style.
pub(crate) const DIMENSION_TEXT: f64 = 2.5;
/// The most points, knots or lines of one entity, and the most entities of a page.
pub(crate) const MAX_ITEMS: usize = 100_000;
/// The longest text a TEXT holds; a longer one is an MTEXT, in pieces of this length.
const TEXT_PIECE: usize = 250;

/// Where an entity goes in the file.
pub(crate) struct Place<'a> {
    pub layer: &'a str,
    /// The handle of the block that holds it.
    pub owner: &'a str,
    /// The name of a dimension's own block.
    pub block: Option<&'a str>,
}

impl Entity {
    /// Whether the file can hold this entity: its numbers are finite and in range, and its curve
    /// data fits together.
    pub(crate) fn fits(&self) -> bool {
        let place = Place {
            layer: "0",
            owner: "0",
            block: None,
        };
        self.write(&mut String::new(), &place, &mut Handles::new())
            .is_ok()
    }

    fn kind(&self) -> &'static str {
        match self {
            Self::Line { .. } => "LINE",
            Self::Arc { .. } => "ARC",
            Self::Circle { .. } => "CIRCLE",
            Self::Ellipse { .. } => "ELLIPSE",
            Self::Polyline { .. } => "LWPOLYLINE",
            Self::Spline { .. } => "SPLINE",
            Self::Solid { .. } => "SOLID",
            Self::Text { .. } => "TEXT",
            Self::Paragraph { .. } => "MTEXT",
            Self::Dimension(_) => "DIMENSION",
        }
    }

    pub(crate) fn write(
        &self,
        out: &mut String,
        place: &Place<'_>,
        handles: &mut Handles,
    ) -> Result<(), Error> {
        if let Self::Text {
            position,
            height,
            rotation,
            align,
            text,
        } = self
        {
            if text.chars().take(4097).count() > 4096 || text.contains(['\n', '\r']) {
                return Err(Error::Encode(
                    "DXF text needs a single line of at most 4096 characters".into(),
                ));
            }
            let coded = escaped(text);
            if coded.len() > TEXT_PIECE {
                return Self::Paragraph {
                    position: *position,
                    height: *height,
                    rotation: *rotation,
                    attachment: match align {
                        Align::Left => 7,
                        Align::Center => 8,
                        Align::Right => 9,
                    },
                    text: coded,
                }
                .write(out, place, handles);
            }
        }
        tag(out, 0, self.kind());
        tag(out, 5, handles.fresh());
        tag(out, 330, place.owner);
        tag(out, 100, "AcDbEntity");
        tag(out, 8, place.layer);
        match self {
            Self::Line { start, end } => {
                tag(out, 100, "AcDbLine");
                point(out, 10, *start)?;
                point(out, 11, *end)?;
            }
            Self::Circle { center, radius } | Self::Arc { center, radius, .. } => {
                positive(*radius)?;
                tag(out, 100, "AcDbCircle");
                point(out, 10, *center)?;
                number(out, 40, *radius)?;
                if let Self::Arc {
                    start_degrees,
                    end_degrees,
                    ..
                } = self
                {
                    tag(out, 100, "AcDbArc");
                    number(out, 50, start_degrees.rem_euclid(360.0))?;
                    number(out, 51, end_degrees.rem_euclid(360.0))?;
                }
            }
            Self::Ellipse {
                center,
                major,
                ratio,
                range: [start, end],
            } => {
                let [x, y] = *major;
                positive(x.hypot(y))?;
                positive(*ratio)?;
                let sweep = end - start;
                if *ratio > 1.0 || !(sweep > 0.0 && sweep <= std::f64::consts::TAU * (1.0 + 1e-9)) {
                    return Err(Error::Encode(
                        "DXF ellipse has an unsupported ratio or range".into(),
                    ));
                }
                tag(out, 100, "AcDbEllipse");
                point3(out, 10, *center)?;
                point3(out, 11, *major)?;
                number(out, 40, *ratio)?;
                number(out, 41, *start)?;
                number(out, 42, *end)?;
            }
            Self::Polyline { points, closed } => {
                if points.len() < 2 || points.len() > MAX_ITEMS {
                    return Err(Error::Encode("DXF polyline needs 2–100,000 points".into()));
                }
                tag(out, 100, "AcDbPolyline");
                tag(out, 90, points.len());
                tag(out, 70, u8::from(*closed));
                for p in points {
                    point(out, 10, *p)?;
                }
            }
            Self::Spline {
                degree,
                knots,
                control_points,
                weights,
            } => {
                if *degree == 0
                    || *degree > 10
                    || control_points.len() <= usize::from(*degree)
                    || control_points.len() > 32_000
                    || knots.len() != control_points.len() + usize::from(*degree) + 1
                    || (!weights.is_empty() && weights.len() != control_points.len())
                    || knots.windows(2).any(|pair| matches!(pair, [a, b] if a > b))
                    || !knots
                        .get(usize::from(*degree))
                        .zip(knots.get(control_points.len()))
                        .is_some_and(|(start, end)| start < end)
                {
                    return Err(Error::Encode(
                        "DXF spline has unsupported degree, knots, or weights".into(),
                    ));
                }
                tag(out, 100, "AcDbSpline");
                tag(out, 70, if weights.is_empty() { 8 } else { 12 });
                tag(out, 71, degree);
                tag(out, 72, knots.len());
                tag(out, 73, control_points.len());
                tag(out, 74, 0);
                for knot in knots {
                    number(out, 40, *knot)?;
                }
                for weight in weights {
                    positive(*weight)?;
                    number(out, 41, *weight)?;
                }
                for p in control_points {
                    point(out, 10, *p)?;
                }
            }
            Self::Solid { corners: [a, b, c] } => {
                tag(out, 100, "AcDbTrace");
                point3(out, 10, *a)?;
                point3(out, 11, *b)?;
                point3(out, 12, *c)?;
                // A triangle repeats its last corner.
                point3(out, 13, *c)?;
            }
            Self::Text {
                position,
                height,
                rotation,
                align,
                text,
            } => {
                positive(*height)?;
                tag(out, 100, "AcDbText");
                point(out, 10, *position)?;
                number(out, 40, *height)?;
                tag(out, 1, escaped(text));
                number(out, 50, *rotation)?;
                tag(out, 7, STYLE);
                if *align != Align::Left {
                    tag(out, 72, if *align == Align::Center { 1 } else { 2 });
                    point(out, 11, *position)?;
                }
                tag(out, 100, "AcDbText");
            }
            Self::Paragraph {
                position,
                height,
                rotation,
                attachment,
                text,
            } => {
                positive(*height)?;
                if !rotation.is_finite() || !(1..=9).contains(attachment) || !text.is_ascii() {
                    return Err(Error::Encode(
                        "DXF text has an unsupported rotation, anchor, or character".into(),
                    ));
                }
                tag(out, 100, "AcDbMText");
                point3(out, 10, *position)?;
                number(out, 40, *height)?;
                // No width: a line ends only where the source ends it.
                tag(out, 41, 0);
                tag(out, 71, attachment);
                tag(out, 72, 1);
                let mut pieces = text.as_bytes().chunks(TEXT_PIECE).peekable();
                if pieces.peek().is_none() {
                    tag(out, 1, "");
                }
                while let Some(piece) = pieces.next() {
                    let value =
                        std::str::from_utf8(piece).map_err(|err| Error::Encode(err.to_string()))?;
                    tag(out, if pieces.peek().is_some() { 3 } else { 1 }, value);
                }
                tag(out, 7, STYLE);
                let turn = rotation.to_radians();
                point3(out, 11, [turn.cos(), turn.sin()])?;
            }
            Self::Dimension(dimension) => dimension.write(out, place.block)?,
        }
        Ok(())
    }
}

impl Dimension {
    fn write(&self, out: &mut String, block: Option<&str>) -> Result<(), Error> {
        if !self.text.is_ascii() || self.text.len() > TEXT_PIECE {
            return Err(Error::Encode(
                "DXF dimension text is longer than 250 characters".into(),
            ));
        }
        positive(self.text_height)?;
        positive(self.model_per_page)?;
        let (kind, definition) = match self.measure {
            Measure::Linear { line_at, .. } => (0, line_at),
            Measure::Aligned { line_at, .. } => (1, line_at),
            Measure::Diameter { far, .. } => (3, far),
            Measure::Radius { center, .. } => (4, center),
        };
        tag(out, 100, "AcDbDimension");
        if let Some(block) = block {
            tag(out, 2, block);
        }
        point3(out, 10, definition)?;
        point3(out, 11, self.text_at)?;
        // The block is this dimension's alone (32), and its text stands where the source puts
        // it (128).
        tag(out, 70, kind + 32 + 128);
        tag(out, 71, 5);
        if let Some(value) = self.value {
            number(out, 42, value)?;
        }
        tag(out, 1, &self.text);
        tag(out, 3, STYLE);
        match self.measure {
            Measure::Aligned { first, second, .. } => {
                tag(out, 100, "AcDbAlignedDimension");
                point3(out, 13, first)?;
                point3(out, 14, second)?;
            }
            Measure::Linear {
                first,
                second,
                angle,
                oblique,
                ..
            } => {
                tag(out, 100, "AcDbAlignedDimension");
                point3(out, 13, first)?;
                point3(out, 14, second)?;
                number(out, 50, angle)?;
                if let Some(oblique) = oblique {
                    number(out, 52, oblique)?;
                }
                tag(out, 100, "AcDbRotatedDimension");
            }
            Measure::Radius { on, leader, .. } => {
                tag(out, 100, "AcDbRadialDimension");
                point3(out, 15, on)?;
                number(out, 40, leader)?;
            }
            Measure::Diameter { near, leader, .. } => {
                tag(out, 100, "AcDbDiametricDimension");
                point3(out, 15, near)?;
                number(out, 40, leader)?;
            }
        }
        self.write_overrides(out)
    }

    /// The settings in which this dimension differs from the file's dimension style.
    fn write_overrides(&self, out: &mut String) -> Result<(), Error> {
        let mut settings = String::new();
        if self.text_height != DIMENSION_TEXT {
            tag(&mut settings, 1070, 140);
            number(&mut settings, 1040, self.text_height)?;
        }
        if self.model_per_page != 1.0 {
            tag(&mut settings, 1070, 144);
            number(&mut settings, 1040, self.model_per_page)?;
        }
        if let Some([upper, lower]) = self.tolerance {
            tag(&mut settings, 1070, 71);
            tag(&mut settings, 1070, 1);
            tag(&mut settings, 1070, 47);
            number(&mut settings, 1040, upper)?;
            // The lower deviation is stored as the amount below the value.
            tag(&mut settings, 1070, 48);
            number(&mut settings, 1040, 0.0 - lower)?;
        }
        if self.framed {
            // A gap below zero is one with a frame at its end.
            tag(&mut settings, 1070, 147);
            number(&mut settings, 1040, -crate::dimensions::GAP)?;
        }
        if !settings.is_empty() {
            tag(out, 1001, "ACAD");
            tag(out, 1000, "DSTYLE");
            tag(out, 1002, "{");
            out.push_str(&settings);
            tag(out, 1002, "}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;
    use crate::roles::Role;

    #[test]
    fn writes_entities_and_refuses_unbounded_or_nonfinite_input() {
        let mut document = Document::default();
        document.layers.insert("VIEW_1".into(), Role::Visible);
        document.entities = vec![
            (
                "VIEW_1".into(),
                Entity::Line {
                    start: [10.0, 20.0],
                    end: [40.0, 30.0],
                },
            ),
            (
                "VIEW_1".into(),
                Entity::Arc {
                    center: [20.0, 25.0],
                    radius: 5.0,
                    start_degrees: 0.0,
                    end_degrees: 90.0,
                },
            ),
            (
                "VIEW_1".into(),
                Entity::Circle {
                    center: [20.0, 25.0],
                    radius: 2.0,
                },
            ),
            (
                "VIEW_1".into(),
                Entity::Polyline {
                    points: vec![[10.0, 20.0], [40.0, 30.0]],
                    closed: false,
                },
            ),
            (
                "VIEW_1".into(),
                Entity::Spline {
                    degree: 2,
                    knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    control_points: vec![[10.0, 20.0], [20.0, 30.0], [40.0, 20.0]],
                    weights: vec![1.0, 0.5, 1.0],
                },
            ),
            (
                "VIEW_1".into(),
                Entity::Text {
                    position: [10.0, 20.0],
                    height: 2.5,
                    rotation: 0.0,
                    align: Align::Left,
                    text: "Café \\ %%d".into(),
                },
            ),
        ];
        document.entities.push((
            "VIEW_1".into(),
            Entity::Text {
                position: [10.0, 20.0],
                height: 2.5,
                rotation: 0.0,
                align: Align::Left,
                text: "Long text ".repeat(30),
            },
        ));
        let text = String::from_utf8(document.encode().unwrap()).unwrap();
        // An optional artifact lets development checks open these exact encoder bytes.
        if let Some(path) = std::env::var_os("DUTCHMAN_DXF_CHECK_OUTPUT") {
            if let Some(parent) = std::path::Path::new(&path).parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(path, &text).unwrap();
            println!("DXF_ARTIFACT_BEGIN\n{text}DXF_ARTIFACT_END");
        }
        let lines: Vec<_> = text.lines().collect();
        let (records, remainder) = lines.as_chunks::<2>();
        assert!(remainder.is_empty());
        let tags: Vec<_> = records
            .iter()
            .map(|[code, value]| (*code, *value))
            .collect();
        for kind in [
            "LINE",
            "ARC",
            "CIRCLE",
            "LWPOLYLINE",
            "SPLINE",
            "TEXT",
            "MTEXT",
        ] {
            assert_eq!(tags.iter().filter(|p| **p == ("0", kind)).count(), 1);
        }
        assert_eq!(tags.iter().filter(|p| **p == ("8", "VIEW_1")).count(), 7);
        assert!(text.contains("$INSUNITS\n70\n4\n"));
        let entities = tags
            .iter()
            .position(|pair| *pair == ("2", "ENTITIES"))
            .unwrap();
        let xs: Vec<f64> = tags[entities..]
            .iter()
            .filter(|(c, _)| *c == "10")
            .map(|(_, v)| v.parse().unwrap())
            .collect();
        assert_eq!(xs.iter().copied().fold(f64::INFINITY, f64::min), 10.0);
        assert_eq!(xs.iter().copied().fold(f64::NEG_INFINITY, f64::max), 40.0);
        assert!(text.contains("Caf\\U+00E9"));
        let spline = document.entities.get(4).cloned().unwrap();
        if let Some((_, Entity::Spline { knots, .. })) = document.entities.get_mut(4) {
            *knots = vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0];
        }
        assert!(document.encode().is_err());
        *document.entities.get_mut(4).unwrap() = spline;
        if let Some((_, Entity::Line { start, .. })) = document.entities.first_mut() {
            *start = [f64::NAN, 0.0];
        }
        assert!(document.encode().is_err());
    }
}
