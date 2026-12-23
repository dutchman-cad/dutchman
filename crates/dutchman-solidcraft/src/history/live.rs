//! Feature values the design binds to a parameter, written as that parameter's name, so editing
//! the parameter changes the feature.
//!
//! The binding is the stored operation's own dimension. A value the design states as a number
//! stays a number, whatever parameter happens to hold the same one.
//!
//! Mapping always writes the number and only offers the name beside it, so every replay that
//! builds or checks the history runs on numbers. [`settle`] then writes a name where
//! SolidCraft rebuilds the same bodies with it. Without that comparison the number stays.

use std::collections::VecDeque;
use std::f64::consts::TAU;

use serde_json::{json, Map, Value};

use super::{Context, History};
use crate::verify::Placed;
use dutchman_core::design_history::{parameter_row, unqualified_id};

/// The mapped feature's private field holding the names offered for its numbers, by field
/// (`radius`, or `extent/distance` inside the extent). No written design carries it.
pub(crate) const NAMES: &str = "_parameter_names";

/// Rebuilds with names one history may take, after the one with its numbers. Names no rebuild
/// is left for keep their numbers.
///
/// All names go in together first, so a design where they agree costs two rebuilds however
/// many values it has. After a difference the group is halved, and one bad name among `n`
/// takes about `log2(n)` rebuilds more.
pub(crate) const REBUILDS: usize = 24;

/// Rebuilds with names that may end without an answer (a time limit, an evaluator that
/// stopped) before the check ends. Each can take the whole time limit.
const UNANSWERED: usize = 2;

/// Where a written feature may hold a parameter's name.
pub(super) const NAMED: [&str; 8] = [
    "/extent/distance",
    "/extent/distance2",
    "/extent/start_offset",
    "/angle",
    "/radius",
    "/distance",
    "/thickness",
    "/height",
];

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
        if let Some(slot) = history
            .features
            .get_mut(self.at)
            .and_then(|feature| feature.pointer_mut(&format!("/{}", self.key)))
        {
            *slot = value.clone();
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
            if let Some(number) = feature.pointer(&format!("/{key}")) {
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

/// What SolidCraft's replay of a history gave.
#[derive(Debug)]
pub(crate) enum Rebuilt {
    Bodies(Vec<Placed>),
    /// It refused a feature.
    Refused,
    /// There is no evaluator, or it gave no answer.
    Unanswered,
}

/// What [`settle`] left as numbers.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Settled {
    /// The offered values that keep their number.
    pub(crate) kept: usize,
    /// Whether some of them keep it because the check used all its rebuilds.
    pub(crate) limited: bool,
}

/// The rebuilds with names, compared with the one with numbers.
struct Trials<'a, F> {
    number: &'a [Placed],
    rebuild: F,
    left: usize,
    unanswered: usize,
}

impl<F: FnMut(&History) -> Rebuilt> Trials<'_, F> {
    /// Writes the names of `group`, and takes them back where the rebuild differs. `None` when
    /// no rebuild is left.
    fn write(&mut self, history: &mut History, group: &[Offer]) -> Option<bool> {
        if self.unanswered == 0 {
            return None;
        }
        self.left = self.left.checked_sub(1)?;
        for offer in group {
            offer.write(history, &offer.name);
        }
        let same = match (self.rebuild)(history) {
            Rebuilt::Bodies(named) => same_bodies(self.number, &named),
            Rebuilt::Refused => false,
            Rebuilt::Unanswered => {
                self.unanswered = self.unanswered.saturating_sub(1);
                false
            }
        };
        if !same {
            for offer in group {
                offer.write(history, &offer.number);
            }
        }
        Some(same)
    }
}

/// Writes each offered name that rebuilds as its number does, in at most [`REBUILDS`] rebuilds
/// with names. The history it leaves is one whose rebuild was compared, or the one with every
/// number.
pub(crate) fn settle(
    history: &mut History,
    mut rebuild: impl FnMut(&History) -> Rebuilt,
) -> Settled {
    let offers = offers(history);
    let mut settled = Settled {
        kept: offers.len(),
        limited: false,
    };
    if offers.is_empty() {
        return settled;
    }
    let Rebuilt::Bodies(number) = rebuild(history) else {
        return settled;
    };
    // Bodies without a measure compare with nothing, not even themselves.
    if !same_bodies(&number, &number) {
        return settled;
    }
    let mut trials = Trials {
        number: &number,
        rebuild,
        left: REBUILDS,
        unanswered: UNANSWERED,
    };
    if trials.write(history, &offers) == Some(true) {
        settled.kept = 0;
        return settled;
    }
    // Groups whose names differ together, the largest first.
    let mut differing = VecDeque::from([offers.as_slice()]);
    while let Some(group) = differing.pop_front() {
        if group.len() < 2 {
            continue;
        }
        let (first, second) = group.split_at(group.len() / 2);
        let Some(same) = trials.write(history, first) else {
            settled.limited = trials.left == 0;
            break;
        };
        if same {
            settled.kept = settled.kept.saturating_sub(first.len());
            // With the first half written, the second half's names are the group's again,
            // which are known to differ.
            differing.push_back(second);
            continue;
        }
        differing.push_back(first);
        match trials.write(history, second) {
            Some(true) => settled.kept = settled.kept.saturating_sub(second.len()),
            Some(false) => differing.push_back(second),
            None => {
                settled.limited = trials.left == 0;
                break;
            }
        }
    }
    settled
}

/// A feature value that can follow a parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Slot {
    FilletRadius,
    ChamferDistance,
    ShellThickness,
    RevolveAngle,
    /// The one distance of an extrude that runs to one side.
    ExtrudeSide,
    /// The distance along the stated direction of an extrude with two sides.
    ExtrudeEnd,
    /// The distance against the stated direction.
    ExtrudeStart,
    /// The distance of a symmetric extrude, where the design states the total.
    ExtrudeTotal,
    FlangeHeight,
    FlangeAngle,
    FlangeRadius,
}

fn tag(value: &Value) -> Option<&str> {
    value.get("kind").and_then(Value::as_str)
}

/// The stored dimensions of `slot` in `operation`. A feature can state several: one per edge
/// group, or one per side. Each side of an extrude has its own slot, since both can hold the
/// same number.
fn dimensions(operation: &Value, slot: Slot) -> Vec<&Value> {
    let Some(value) = operation.get("value") else {
        return Vec::new();
    };
    let expected = match slot {
        Slot::FilletRadius => "fillet",
        Slot::ChamferDistance => "chamfer",
        Slot::ShellThickness => "shell",
        Slot::RevolveAngle => "revolve",
        Slot::ExtrudeSide | Slot::ExtrudeEnd | Slot::ExtrudeStart | Slot::ExtrudeTotal => "extrude",
        Slot::FlangeHeight | Slot::FlangeAngle | Slot::FlangeRadius => {
            let path = match slot {
                Slot::FlangeHeight => "/kind/value/height/value",
                Slot::FlangeAngle => "/kind/value/angle",
                _ => "/kind/value/bend/radius",
            };
            return value
                .get("kind")
                .filter(|kind| tag(kind) == Some("flange"))
                .and_then(|_| value.pointer(path))
                .into_iter()
                .collect();
        }
    };
    if tag(operation) != Some(expected) {
        return Vec::new();
    }
    let limits = |sides: &[&str]| -> Vec<&Value> {
        value
            .get("span")
            .filter(|span| tag(span) == Some("between"))
            .into_iter()
            .flat_map(|span| sides.iter().filter_map(move |side| span.get(*side)))
            .filter(|limit| tag(limit) == Some("amount"))
            .filter_map(|limit| limit.get("value"))
            .collect()
    };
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
                _ => limits(&["start", "end"]),
            }
        }
        Slot::ExtrudeSide => limits(&["start", "end"]),
        Slot::ExtrudeEnd => limits(&["end"]),
        Slot::ExtrudeStart => limits(&["start"]),
        // No parameter holds the total of an amount measured per side.
        Slot::ExtrudeTotal => value
            .get("span")
            .filter(|span| tag(span) == Some("symmetric"))
            .filter(|span| {
                matches!(
                    span.get("measure").and_then(Value::as_str),
                    Some("total" | "whole")
                )
            })
            .and_then(|span| span.get("amount"))
            .into_iter()
            .collect(),
        Slot::FlangeHeight | Slot::FlangeAngle | Slot::FlangeRadius => Vec::new(),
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
    let row = parameter_row(design, payload.as_str()?)?;
    let id = row.get("id")?.as_str()?;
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
        Slot::RevolveAngle | Slot::FlangeAngle => (0, 1),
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

/// Whether the parameter `row` is a dimension of a feature other than `feature`. A user
/// parameter and a spreadsheet cell are no feature's dimension.
fn of_another_feature(design: &Value, row: &Value, feature: &str) -> bool {
    let Some(owner) = row
        .get("owner")
        .filter(|owner| tag(owner) == Some("feature"))
        .and_then(|owner| owner.get("value"))
        .and_then(Value::as_str)
    else {
        return false;
    };
    unqualified_id(owner) != unqualified_id(feature)
        && !design
            .get("spreadsheets")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|sheet| sheet.get("cells")?.as_array())
            .flatten()
            .any(|cell| cell.get("parameter") == row.get("id"))
}

/// The expression for `feature`'s `slot`, whose number is `magnitude` (mm or radians), where
/// the design binds that number to a parameter the history writes: the parameter's written
/// name, inside `abs()` when the parameter is signed, since the feature states its direction
/// separately. `None` keeps the number: a full turn (a later edit of it would take a side
/// nothing has proven), no binding, another feature's dimension, a parameter left out or
/// holding another value, or a second dimension of the feature with this number and another
/// source.
pub(super) fn expression(
    ctx: &Context,
    feature: &Value,
    slot: Slot,
    magnitude: f64,
) -> Option<String> {
    let full_turn = slot == Slot::RevolveAngle && TAU - magnitude <= super::revolve::FULL_TURN;
    if full_turn {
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
        if !takes(row, slot) || of_another_feature(ctx.design, row, id) {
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

    use super::{expression, settle, Rebuilt, Settled, Slot, NAMES, REBUILDS};
    use crate::history::{Context, History};
    use crate::verify::Placed;

    const SLOTS: [Slot; 11] = [
        Slot::FilletRadius,
        Slot::ChamferDistance,
        Slot::ShellThickness,
        Slot::RevolveAngle,
        Slot::ExtrudeSide,
        Slot::ExtrudeEnd,
        Slot::ExtrudeStart,
        Slot::ExtrudeTotal,
        Slot::FlangeHeight,
        Slot::FlangeAngle,
        Slot::FlangeRadius,
    ];

    fn bound(id: &str) -> Value {
        json!({"kind": "parameter", "value": id})
    }

    fn literal(value: f64) -> Value {
        json!({"kind": "literal", "value": value})
    }

    fn flange(value: Value) -> Value {
        json!({"kind": "sheet_metal", "value": {"kind": {"kind": "flange", "value": value}}})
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
            Slot::ExtrudeSide | Slot::ExtrudeEnd => json!({"kind": "extrude", "value": {"span":
                {"kind": "between", "start": {"kind": "at_origin"},
                    "end": {"kind": "amount", "value": dimension}}}}),
            Slot::ExtrudeStart => json!({"kind": "extrude", "value": {"span":
                {"kind": "between", "start": {"kind": "amount", "value": dimension},
                    "end": {"kind": "at_origin"}}}}),
            Slot::ExtrudeTotal => json!({"kind": "extrude", "value": {"span":
                {"kind": "symmetric", "amount": dimension, "measure": "total"}}}),
            Slot::FlangeHeight => flange(json!({"height":
                {"kind": "distance", "value": dimension}})),
            Slot::FlangeAngle => flange(json!({"angle": dimension})),
            Slot::FlangeRadius => flange(json!({"bend": {"radius": dimension}})),
        }
    }

    fn parameter(id: &str, slot: Slot, value: f64) -> Value {
        let (length, angle) = match slot {
            Slot::RevolveAngle | Slot::FlangeAngle => (0, 1),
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
        let mut ctx = Context::new(&wire);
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
    fn replay(history: &History, value: Option<f64>) -> Rebuilt {
        let mut volume = 0.0;
        for feature in &history.features {
            volume += match (feature["radius"].as_str(), value) {
                (Some("a"), None) => return Rebuilt::Refused,
                (Some("a"), Some(value)) => value,
                _ => 2.0,
            };
        }
        body(Some(volume))
    }

    fn body(volume: Option<f64>) -> Rebuilt {
        Rebuilt::Bodies(vec![Placed {
            lengths: Some([1.0; 3]),
            center: Some([0.0; 3]),
            size: None,
            volume,
            faces: Some(6),
        }])
    }

    fn kept(kept: usize) -> Settled {
        Settled {
            kept,
            limited: false,
        }
    }

    /// `count` fillets, each offered the name `p<index>`, and the rebuilds a check of them
    /// takes where the names in `bad` give another radius.
    fn many(count: usize, bad: &[usize]) -> (History, Settled, usize) {
        let mut history = History {
            features: (0..count)
                .map(|at| json!({"id": at, "radius": "2 mm", NAMES: {"radius": format!("p{at}")}}))
                .collect(),
            ..History::default()
        };
        let mut rebuilds = 0;
        let settled = settle(&mut history, |trial| {
            rebuilds += 1;
            let wrong = bad
                .iter()
                .filter(|at| trial.features[**at]["radius"] != "2 mm")
                .count();
            body(Some(1000.0 + wrong as f64))
        });
        (history, settled, rebuilds)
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
        assert_eq!(settle(&mut history, |h| replay(h, Some(2.0))), kept(0));
        assert_eq!(radii(&history), ["a", "b"]);
    }

    #[test]
    fn a_refused_or_differing_name_keeps_its_number_alone() {
        for value in [None, Some(3.0)] {
            let mut history = offered();
            assert_eq!(settle(&mut history, |h| replay(h, value)), kept(1));
            assert_eq!(radii(&history), ["2 mm", "b"]);
        }
    }

    #[test]
    fn nothing_that_is_not_compared_takes_a_name() {
        let mut history = offered();
        assert_eq!(settle(&mut history, |_| Rebuilt::Unanswered), kept(2));
        assert_eq!(radii(&history), ["2 mm", "2 mm"]);

        history.marker = Some(1);
        assert_eq!(settle(&mut history, |h| replay(h, Some(2.0))), kept(0));
        assert_eq!(radii(&history), ["a", "2 mm"]);
    }
    #[test]
    fn hundreds_of_agreeing_names_cost_two_rebuilds() {
        let (history, settled, rebuilds) = many(300, &[]);
        assert_eq!((settled, rebuilds), (kept(0), 2));
        assert_eq!(history.features[299]["radius"], "p299");
    }

    #[test]
    fn one_differing_name_among_hundreds_keeps_its_number_alone() {
        for bad in [0, 149, 299] {
            let (history, settled, rebuilds) = many(300, &[bad]);
            assert_eq!(settled, kept(1), "{bad}");
            assert!(rebuilds <= 2 + 2 * 9, "{bad}: {rebuilds}");
            for (at, feature) in history.features.iter().enumerate() {
                let named = feature["radius"] != "2 mm";
                assert_eq!(named, at != bad, "{bad}: {feature}");
            }
        }
    }

    #[test]
    fn the_check_stops_at_its_limit_with_numbers_for_the_rest() {
        let bad: Vec<usize> = (0..300).step_by(3).collect();
        let (history, settled, rebuilds) = many(300, &bad);
        assert_eq!(rebuilds, REBUILDS + 1);
        assert!(settled.limited);
        assert!(bad
            .iter()
            .all(|at| history.features[*at]["radius"] == "2 mm"));
        let numbers = history
            .features
            .iter()
            .filter(|feature| feature["radius"] == "2 mm")
            .count();
        assert_eq!(settled.kept, numbers);
    }

    #[test]
    fn a_silent_evaluator_ends_the_check_early() {
        let mut history = offered();
        let mut rebuilds = 0;
        let settled = settle(&mut history, |trial| {
            rebuilds += 1;
            if radii(trial) == ["2 mm", "2 mm"] {
                body(Some(4.0))
            } else {
                Rebuilt::Unanswered
            }
        });
        assert_eq!((settled, rebuilds), (kept(2), 3));
        assert_eq!(radii(&history), ["2 mm", "2 mm"]);
    }

    #[test]
    fn bodies_without_a_measure_confirm_no_name() {
        let mut history = offered();
        let mut rebuilds = 0;
        let settled = settle(&mut history, |_| {
            rebuilds += 1;
            body(None)
        });
        assert_eq!((settled, rebuilds), (kept(2), 1));
        assert_eq!(radii(&history), ["2 mm", "2 mm"]);
    }

    #[test]
    fn another_features_dimension_keeps_the_number() {
        let slot = Slot::ExtrudeSide;
        let stated = operation(slot, &bound("p"));
        let names = [("p", "d5")];
        for (owner, expected) in [
            (json!({"kind": "feature", "value": "f"}), Some("d5")),
            (json!({"kind": "feature", "value": "g"}), None),
            // A property of a container is no feature's dimension.
            (json!({"kind": "container", "value": "g"}), Some("d5")),
        ] {
            let mut row = parameter("p", slot, 2.0);
            row["owner"] = owner.clone();
            let found = written(slot, &stated, vec![row], &names, 2.0);
            assert_eq!(found.as_deref(), expected, "{owner}");
        }
    }

    #[test]
    fn a_side_takes_only_its_own_dimension() {
        let mut stated = operation(Slot::ExtrudeEnd, &bound("p"));
        stated["value"]["span"]["start"] = json!({"kind": "amount", "value": bound("q")});
        // Both sides hold the same number.
        let held = || {
            ["p", "q"]
                .map(|id| parameter(id, Slot::ExtrudeEnd, 2.0))
                .to_vec()
        };
        let names = [("p", "along"), ("q", "against")];
        for (slot, name) in [(Slot::ExtrudeEnd, "along"), (Slot::ExtrudeStart, "against")] {
            let found = written(slot, &stated, held(), &names, 2.0);
            assert_eq!(found.as_deref(), Some(name));
        }
    }

    #[test]
    fn an_amount_measured_per_side_names_no_total() {
        let slot = Slot::ExtrudeTotal;
        let mut stated = operation(slot, &bound("p"));
        stated["value"]["span"]["measure"] = json!("per_side");
        let held = vec![parameter("p", slot, 2.0)];
        assert_eq!(written(slot, &stated, held, &[("p", "d5")], 2.0), None);
    }
}
