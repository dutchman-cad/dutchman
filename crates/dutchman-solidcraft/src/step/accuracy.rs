//! The accuracy that STEP text states for its geometry.
//!
//! cadmpeg's writer states the model's linear tolerance, and also decides by it, so we state
//! another accuracy in the finished text and leave the model as it is. The text has one accuracy
//! for all its bodies, since they share one representation context.

use std::ops::Range;

/// How the writer states the accuracy, up to the value.
const STATED: &str = " = UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(";

/// The text with `accuracy`, in millimeters, in place of a finer one. Without one, the text is
/// unchanged.
pub(super) fn state(mut text: String, accuracy: Option<f64>) -> String {
    let Some(accuracy) = accuracy else {
        return text;
    };
    let places: Vec<Range<usize>> = text
        .match_indices(STATED)
        .filter_map(|(at, found)| finer(&text, at, at.checked_add(found.len())?, accuracy))
        .collect();
    let value = format!("{accuracy:.2E}");
    for range in places.into_iter().rev() {
        text.replace_range(range, &value);
    }
    text
}

/// Where the value from `start` on is, if it is finer than `accuracy`. `at` is where the number of
/// the record ends: the same words inside a name are no record.
fn finer(text: &str, at: usize, start: usize, accuracy: f64) -> Option<Range<usize>> {
    let number = text.get(..at)?;
    let line = number
        .trim_end_matches(|c: char| c.is_ascii_digit())
        .strip_suffix('#')?;
    if !line.is_empty() && !line.ends_with('\n') {
        return None;
    }
    let (value, _) = text.get(start..)?.split_once(')')?;
    let stated: f64 = value.parse().ok()?;
    let end = start.checked_add(value.len())?;
    (stated < accuracy).then_some(start..end)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::units::FinitePoint3;
    use dutchman_core::{Model, Report};

    use super::super::restate;
    use super::*;

    const LINE: &str =
        "#7 = UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.000001),#4,'accuracy','');\n";

    #[test]
    fn a_finer_accuracy_is_replaced_and_nothing_else() {
        let text = format!("#1 = PRODUCT('a','a','',());\n{LINE}#8 = DIRECTION('',(0.,0.,1.));\n");
        assert_eq!(state(text.clone(), None), text);
        assert_eq!(
            state(text.clone(), Some(0.0041)),
            text.replace("0.000001", "4.10E-3")
        );
        assert_eq!(
            state(text.clone(), Some(0.0254)),
            text.replace("0.000001", "2.54E-2")
        );
        // What is stated already is never made finer.
        let coarse = text.replace("0.000001", "0.01");
        assert_eq!(state(coarse.clone(), Some(0.0041)), coarse);
    }

    #[test]
    fn a_name_that_reads_like_the_record_is_left_alone() {
        let text = format!("#1 = PRODUCT('{}','a','',());\n", LINE.trim_end());
        assert_eq!(state(text.clone(), Some(0.0041)), text);
    }

    /// The synthetic cube with the ids of `format`, one corner moved by `off` along each axis.
    fn cube(format: &str, off: f64) -> Model {
        let mut model = crate::testing::cube();
        let wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
        let wire = wire.to_string().replace("\"f3d:", &format!("\"{format}:"));
        model.ir = dutchman_core::ir_wire::from_str(&wire).unwrap().into();
        // It names the records by their old ids.
        model.fidelity = None;
        let point = &mut model.ir.geometry.points[0];
        let Point3 { x, y, z } = point.position().get();
        let moved = Point3::new(x + off, y + off, z + off);
        point.set_position(FinitePoint3::new(moved).unwrap());
        model
    }

    /// The accuracy a restatement states.
    fn stated(model: &Model) -> f64 {
        let text = restate(model, &mut Report::default()).unwrap();
        let mut values = text.split(STATED).skip(1);
        let value = values.next().unwrap().split_once(')').unwrap().0;
        assert_eq!(values.count(), 0);
        value.parse().unwrap()
    }

    #[test]
    fn only_a_sketchup_shape_with_a_corner_off_states_more() {
        let usual = cube("skp", 0.0).ir.tolerances.linear.get();
        assert_eq!(stated(&cube("skp", 0.0)), usual);
        assert_eq!(stated(&cube("f3d", 0.004)), usual);
        let found = stated(&cube("skp", 0.000_4));
        assert!((0.008 - 1e-9..0.0254).contains(&found), "{found}");
    }
}
