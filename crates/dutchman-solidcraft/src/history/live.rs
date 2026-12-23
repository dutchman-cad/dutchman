//! Feature values the design binds to a parameter, written as that parameter's name, so editing
//! the parameter changes the feature.
//!
//! The binding is the stored operation's own dimension. A value the design states as a number
//! stays a number, whatever parameter happens to hold the same one.
//!
//! Mapping always writes the number and only offers the name beside it, so every replay that
//! builds or checks the history runs on numbers. [`settle`] then writes a name where
//! SolidCraft rebuilds the same bodies with it. Without that comparison the number stays.

use std::f64::consts::TAU;

use serde_json::{json, Map, Value};

use super::{Context, History};
use crate::verify::Placed;

/// The mapped feature's private field holding the names offered for its numbers, by field.
/// No written design carries it.
pub(crate) const NAMES: &str = "_parameter_names";

/// Names tried one at a time, after the replay with all of them differs. The rest keep
/// their numbers.
const TRIALS: usize = 32;

/// The switch by source format: whose bound feature values may be written as the parameter's
/// name. Every other format keeps its numbers until its files are counted.
pub(super) fn writes_parameter_names(format: &str) -> bool {
    format == "creo"
}

/// Whether the source of the history under way is one whose values may take names.
pub(super) fn follows_parameters(ctx: &Context) -> bool {
    ctx.source
        .and_then(|model| model.ir.source.as_ref())
        .is_some_and(|source| writes_parameter_names(source.format()))
}

/// Offers `name` for the field `key` of a mapped feature, which holds its number.
pub(super) fn offer(fields: &mut Map<String, Value>, key: &str, name: String) {
    if let Some(names) = fields
        .entry(NAMES)
        .or_insert_with(|| json!({}))
        .as_object_mut()
    {
        names.insert(key.to_owned(), Value::String(name));
    }
}

/// Removes the offers from features that are written or handed out as they are.
pub(crate) fn drop_names(features: &mut [Value]) {
    for fields in features.iter_mut().filter_map(Value::as_object_mut) {
        fields.remove(NAMES);
    }
}

/// An offered name: the feature, its field, the name, and the number the field holds.
struct Offer {
    at: usize,
    key: String,
    name: Value,
    number: Value,
}

impl Offer {
    fn write(&self, history: &mut History, value: &Value) {
        if let Some(fields) = history
            .features
            .get_mut(self.at)
            .and_then(Value::as_object_mut)
        {
            fields.insert(self.key.clone(), value.clone());
        }
    }
}

fn offers(history: &History) -> Vec<Offer> {
    // A suppressed feature, or one past the rollback bar, is not rebuilt, so nothing there
    // can be compared.
    let built = history.marker.unwrap_or(history.features.len());
    let mut offers = Vec::new();
    for (at, feature) in history.features.iter().enumerate().take(built) {
        if feature.get("suppressed").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        for (key, name) in feature
            .get(NAMES)
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if let Some(number) = feature.get(key) {
                offers.push(Offer {
                    at,
                    key: key.clone(),
                    name: name.clone(),
                    number: number.clone(),
                });
            }
        }
    }
    offers
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6 * a.abs().max(1.0)
}

/// Whether two replays give the same bodies: center, box, volume and face count of each.
/// Nothing compares where a measure is missing or there is no body.
fn same_bodies(number: &[Placed], named: &[Placed]) -> bool {
    let point = |a: Option<[f64; 3]>, b: Option<[f64; 3]>| match (a, b) {
        (Some(a), Some(b)) => a.into_iter().zip(b).all(|(a, b)| close(a, b)),
        _ => false,
    };
    !number.is_empty()
        && number.len() == named.len()
        && number.iter().zip(named).all(|(a, b)| {
            point(a.center, b.center)
                && point(a.lengths, b.lengths)
                && matches!((a.volume, b.volume), (Some(a), Some(b)) if close(a, b))
                && a.faces == b.faces
        })
}

/// Writes each offered name that rebuilds as its number does. `rebuild` gives the bodies of
/// SolidCraft's replay of a history, or `None` when it cannot replay it without an error.
/// Returns how many offered values keep their number.
pub(crate) fn settle(
    history: &mut History,
    mut rebuild: impl FnMut(&History) -> Option<Vec<Placed>>,
) -> usize {
    let offers = offers(history);
    if offers.is_empty() {
        return 0;
    }
    let Some(number) = rebuild(history) else {
        return offers.len();
    };
    for offer in &offers {
        offer.write(history, &offer.name);
    }
    if rebuild(history).is_some_and(|named| same_bodies(&number, &named)) {
        return 0;
    }
    for offer in &offers {
        offer.write(history, &offer.number);
    }
    if offers.len() == 1 {
        return 1;
    }
    let mut kept = offers.len();
    for offer in offers.iter().take(TRIALS) {
        offer.write(history, &offer.name);
        if rebuild(history).is_some_and(|named| same_bodies(&number, &named)) {
            kept = kept.saturating_sub(1);
        } else {
            offer.write(history, &offer.number);
        }
    }
    kept
}

/// A feature value that can follow a parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Slot {
    FilletRadius,
    ChamferDistance,
    ShellThickness,
    RevolveAngle,
}

fn tag(value: &Value) -> Option<&str> {
    value.get("kind").and_then(Value::as_str)
}

/// The stored dimensions of `slot` in `operation`. A feature can state several: one per edge
/// group, or one per side.
fn dimensions(operation: &Value, slot: Slot) -> Vec<&Value> {
    let Some(value) = operation.get("value") else {
        return Vec::new();
    };
    let expected = match slot {
        Slot::FilletRadius => "fillet",
        Slot::ChamferDistance => "chamfer",
        Slot::ShellThickness => "shell",
        Slot::RevolveAngle => "revolve",
    };
    if tag(operation) != Some(expected) {
        return Vec::new();
    }
    let sets = || {
        value
            .get("sets")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    match slot {
        Slot::FilletRadius => sets()
            .filter_map(|set| set.pointer("/section/size"))
            .filter(|size| tag(size) == Some("radius"))
            .filter_map(|size| size.get("value"))
            .collect(),
        Slot::ChamferDistance => sets()
            .filter_map(|set| set.get("size"))
            .filter(|size| tag(size) == Some("distance"))
            .filter_map(|size| size.get("value"))
            .collect(),
        Slot::ShellThickness => value
            .get("thickness")
            .and_then(|thickness| match tag(thickness) {
                Some("one_side") => thickness.pointer("/value/value"),
                Some("symmetric") => thickness.get("value"),
                _ => None,
            })
            .into_iter()
            .collect(),
        Slot::RevolveAngle => {
            let Some(span) = value.get("span") else {
                return Vec::new();
            };
            match tag(span) {
                Some("symmetric") => span.get("amount").into_iter().collect(),
                Some("between") => ["start", "end"]
                    .into_iter()
                    .filter_map(|side| span.get(side))
                    .filter(|limit| tag(limit) == Some("amount"))
                    .filter_map(|limit| limit.get("value"))
                    .collect(),
                _ => Vec::new(),
            }
        }
    }
}

/// A stored dimension: its value in design units (mm, radians), and the parameter it binds.
struct Stated<'a> {
    value: f64,
    bound: Option<(&'a Value, &'a str, bool)>,
}

fn stated<'a>(design: &'a Value, dimension: &'a Value) -> Option<Stated<'a>> {
    let payload = dimension.get("value")?;
    let negated = match dimension.get("kind")?.as_str()? {
        "literal" => {
            return Some(Stated {
                value: payload.as_f64()?,
                bound: None,
            })
        }
        "parameter" => false,
        "negated" => true,
        _ => return None,
    };
    let id = payload.as_str()?;
    let mut rows = design
        .get("parameters")?
        .as_array()?
        .iter()
        .filter(|row| row.get("id").and_then(Value::as_str) == Some(id));
    let (row, None) = (rows.next()?, rows.next()) else {
        return None;
    };
    let value = row.pointer("/value/value")?.as_f64()?;
    Some(Stated {
        value: if negated { -value } else { value },
        bound: Some((row, id, negated)),
    })
}

/// Whether the parameter `row` declares the quantity `slot` takes.
fn takes(row: &Value, slot: Slot) -> bool {
    let power = |name: &str| {
        row.pointer("/kind/value")
            .and_then(|quantity| quantity.get(name))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    };
    let (length, angle) = match slot {
        Slot::RevolveAngle => (0, 1),
        _ => (1, 0),
    };
    row.pointer("/kind/kind").and_then(Value::as_str) == Some("quantity")
        && (
            power("length"),
            power("angle"),
            power("mass"),
            power("time"),
        ) == (length, angle, 0, 0)
}

/// The expression for `feature`'s `slot`, whose number is `magnitude` (mm or radians), where
/// the design binds that number to a parameter the history writes: the parameter's written
/// name, inside `abs()` when the parameter is signed, since the feature states its direction
/// separately. `None` keeps the number: a source [`writes_parameter_names`] leaves out, a full
/// turn (a later edit of it would take a side nothing has proven), no binding, a parameter left
/// out or holding another value, or a second dimension of the feature with this number and
/// another source.
pub(super) fn expression(
    ctx: &Context,
    feature: &Value,
    slot: Slot,
    magnitude: f64,
) -> Option<String> {
    let full_turn = slot == Slot::RevolveAngle && TAU - magnitude <= super::revolve::FULL_TURN;
    if full_turn || !follows_parameters(ctx) {
        return None;
    }
    let id = feature.get("id")?.as_str()?;
    let mut records = ctx
        .design
        .get("features")?
        .as_array()?
        .iter()
        .filter(|record| record.get("id").and_then(Value::as_str) == Some(id));
    let (record, None) = (records.next()?, records.next()) else {
        return None;
    };
    let operation = record.pointer("/definition/operation")?;
    let mut found = None;
    for dimension in dimensions(operation, slot) {
        // A dimension that cannot be read could be the one this number came from.
        let stated = stated(ctx.design, dimension)?;
        if (stated.value.abs() - magnitude).abs() > 1e-9 * magnitude.max(1.0) {
            continue;
        }
        let (row, parameter, negated) = stated.bound?;
        if !takes(row, slot) {
            return None;
        }
        // The parameter's own sign, whichever way the dimension reads it.
        let signed = stated.value.is_sign_negative() != negated;
        if found.is_some_and(|other| other != (parameter, negated, signed)) {
            return None;
        }
        found = Some((parameter, negated, signed));
    }
    let (parameter, _, signed) = found?;
    let name = ctx.params.get(parameter)?;
    Some(if signed {
        format!("abs({name})")
    } else {
        name.clone()
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::f64::consts::TAU;

    use serde_json::{json, Value};

    use super::{expression, settle, Slot, NAMES};
    use crate::history::{Context, History};
    use crate::verify::Placed;

    const SLOTS: [Slot; 4] = [
        Slot::FilletRadius,
        Slot::ChamferDistance,
        Slot::ShellThickness,
        Slot::RevolveAngle,
    ];

    fn bound(id: &str) -> Value {
        json!({"kind": "parameter", "value": id})
    }

    fn literal(value: f64) -> Value {
        json!({"kind": "literal", "value": value})
    }

    fn operation(slot: Slot, dimension: &Value) -> Value {
        match slot {
            Slot::FilletRadius => json!({"kind": "fillet", "value": {"sets": [
                {"kind": "edges", "section": {"size": {"kind": "radius", "value": dimension}}}]}}),
            Slot::ChamferDistance => json!({"kind": "chamfer", "value": {"sets": [
                {"size": {"kind": "distance", "value": dimension}}]}}),
            Slot::ShellThickness => json!({"kind": "shell", "value": {"thickness":
                {"kind": "one_side", "value": {"value": dimension}}}}),
            Slot::RevolveAngle => json!({"kind": "revolve", "value": {"span": {"kind": "between",
                "start": {"kind": "at_origin"},
                "end": {"kind": "amount", "value": dimension}}}}),
        }
    }

    fn parameter(id: &str, slot: Slot, value: f64) -> Value {
        let (length, angle) = match slot {
            Slot::RevolveAngle => (0, 1),
            _ => (1, 0),
        };
        json!({"id": id, "kind": {"kind": "quantity",
                "value": {"length": length, "mass": 0, "angle": angle, "time": 0}},
            "value": {"kind": "number", "value": value}})
    }

    /// The expression of `slot` for a feature whose operation is `operation`, in a history
    /// that wrote the parameters `written` under the names given.
    fn written(
        slot: Slot,
        operation: &Value,
        parameters: Vec<Value>,
        written: &[(&str, &str)],
        magnitude: f64,
    ) -> Option<String> {
        let design = json!({"features": [{"id": "f", "definition": {"operation": operation}}],
            "parameters": parameters});
        let wire = json!({});
        let creo = crate::testing::from_format("creo");
        let mut ctx = Context::new(&wire);
        ctx.source = Some(&creo);
        ctx.design = &design;
        ctx.params = written
            .iter()
            .map(|(id, name)| ((*id).to_owned(), (*name).to_owned()))
            .collect::<BTreeMap<_, _>>();
        expression(&ctx, &json!({"id": "f"}), slot, magnitude)
    }

    #[test]
    fn each_feature_value_is_written_as_its_parameter() {
        for slot in SLOTS {
            let found = written(
                slot,
                &operation(slot, &bound("p")),
                vec![parameter("p", slot, 2.0)],
                &[("p", "d5")],
                2.0,
            );
            assert_eq!(found.as_deref(), Some("d5"), "{slot:?}");
        }
    }

    #[test]
    fn a_renamed_parameter_is_written_by_its_new_name() {
        let slot = Slot::FilletRadius;
        let found = written(
            slot,
            &operation(slot, &bound("p")),
            vec![parameter("p", slot, 2.0)],
            &[("p", "p_mm")],
            2.0,
        );
        assert_eq!(found.as_deref(), Some("p_mm"));
    }

    #[test]
    fn a_signed_parameter_gives_its_magnitude() {
        let slot = Slot::RevolveAngle;
        let found = written(
            slot,
            &operation(slot, &bound("p")),
            vec![parameter("p", slot, -1.0)],
            &[("p", "turn")],
            1.0,
        );
        assert_eq!(found.as_deref(), Some("abs(turn)"));
    }

    #[test]
    fn a_number_stays_a_number() {
        for slot in SLOTS {
            let held = vec![parameter("p", slot, 2.0)];
            let names = [("p", "d5")];
            let stated = operation(slot, &literal(2.0));
            assert_eq!(written(slot, &stated, held.clone(), &names, 2.0), None);
            let follows = operation(slot, &bound("p"));
            // The parameter was left out of the history.
            assert_eq!(written(slot, &follows, held.clone(), &[], 2.0), None);
            // The feature's number is not the parameter's.
            assert_eq!(written(slot, &follows, held, &names, 3.0), None);
        }
    }

    #[test]
    fn a_second_dimension_with_the_same_number_keeps_the_number() {
        let slot = Slot::FilletRadius;
        let mut stated = operation(slot, &bound("p"));
        let other = json!({"kind": "edges",
            "section": {"size": {"kind": "radius", "value": literal(2.0)}}});
        stated["value"]["sets"].as_array_mut().unwrap().push(other);
        let held = vec![parameter("p", slot, 2.0)];
        assert_eq!(written(slot, &stated, held, &[("p", "d5")], 2.0), None);
    }

    #[test]
    fn a_parameter_of_another_quantity_keeps_the_number() {
        let slot = Slot::ShellThickness;
        let held = vec![parameter("p", Slot::RevolveAngle, 2.0)];
        let stated = operation(slot, &bound("p"));
        assert_eq!(written(slot, &stated, held, &[("p", "d5")], 2.0), None);
    }

    #[test]
    fn a_full_turn_keeps_the_number() {
        let slot = Slot::RevolveAngle;
        let held = vec![parameter("p", slot, TAU)];
        let stated = operation(slot, &bound("p"));
        assert_eq!(written(slot, &stated, held, &[("p", "turn")], TAU), None);
    }

    /// Two fillets whose radii are offered the names `a` and `b`.
    fn offered() -> History {
        History {
            features: [(1, "a"), (2, "b")]
                .map(|(id, name)| json!({"id": id, "radius": "2 mm", NAMES: {"radius": name}}))
                .to_vec(),
            ..History::default()
        }
    }

    /// A replay whose volume is the radii's sum, where `a` is `value` mm and `b` is 2 mm,
    /// and which refuses the history when `a` has no value.
    fn replay(history: &History, value: Option<f64>) -> Option<Vec<Placed>> {
        let mut volume = 0.0;
        for feature in &history.features {
            volume += match feature["radius"].as_str()? {
                "a" => value?,
                _ => 2.0,
            };
        }
        Some(vec![Placed {
            lengths: Some([1.0; 3]),
            center: Some([0.0; 3]),
            size: None,
            volume: Some(volume),
            faces: Some(6),
        }])
    }

    fn radii(history: &History) -> Vec<&str> {
        history
            .features
            .iter()
            .filter_map(|feature| feature["radius"].as_str())
            .collect()
    }

    #[test]
    fn a_name_is_written_where_it_rebuilds_as_its_number_does() {
        let mut history = offered();
        assert_eq!(settle(&mut history, |h| replay(h, Some(2.0))), 0);
        assert_eq!(radii(&history), ["a", "b"]);
    }

    #[test]
    fn a_refused_or_differing_name_keeps_its_number_alone() {
        for value in [None, Some(3.0)] {
            let mut history = offered();
            assert_eq!(settle(&mut history, |h| replay(h, value)), 1);
            assert_eq!(radii(&history), ["2 mm", "b"]);
        }
    }

    #[test]
    fn nothing_that_is_not_compared_takes_a_name() {
        let mut history = offered();
        assert_eq!(settle(&mut history, |_| None), 2);
        assert_eq!(radii(&history), ["2 mm", "2 mm"]);

        history.marker = Some(1);
        assert_eq!(settle(&mut history, |h| replay(h, Some(2.0))), 0);
        assert_eq!(radii(&history), ["a", "2 mm"]);
    }
}
