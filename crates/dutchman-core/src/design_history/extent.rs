//! Spans and limits of extrusions and revolutions as the extents the mappers read.

use serde_json::{json, Value};

use super::json::{kind, payload};
use super::parameters::Binder;

/// One end of a span.
#[derive(Debug, Clone, Copy, PartialEq)]
enum End {
    AtOrigin,
    Amount(f64),
    ThroughAll,
}

fn end(limit: &Value, binder: &Binder<'_>) -> Result<End, String> {
    match kind(limit) {
        Some("at_origin") => Ok(End::AtOrigin),
        Some("amount") => Ok(End::Amount(binder.number(payload(limit))?)),
        Some("through_all") => Ok(End::ThroughAll),
        Some(other) => Err(format!("a {other} limit is not projected yet")),
        None => Err("a limit is malformed".to_owned()),
    }
}

/// How much a symmetric amount spans in all, from what the source says it measures.
fn total(span: &Value, binder: &Binder<'_>) -> Result<f64, String> {
    let amount = binder.number(span.get("amount").ok_or("the span has no amount")?)?;
    if amount <= 0.0 {
        return Err("a symmetric amount is not positive".to_owned());
    }
    match span.get("measure").and_then(Value::as_str) {
        Some("total") => Ok(amount),
        Some("per_side") if (2.0 * amount).is_finite() => Ok(2.0 * amount),
        Some("per_side") => Err("the symmetric total is too large to project".to_owned()),
        _ => Err("the source does not state what a symmetric amount measures".to_owned()),
    }
}

fn blind(length: f64) -> Value {
    json!({"termination": {"kind": "blind", "length": length}})
}

fn through_all() -> Value {
    json!({"termination": {"kind": "through_all"}})
}

/// The extent of an extrusion, and whether it runs against the direction the design states.
pub(super) fn extrude(span: &Value, binder: &Binder<'_>) -> Result<(Value, bool), String> {
    if kind(span) == Some("symmetric") {
        return Ok((
            json!({"kind": "symmetric", "side": blind(total(span, binder)?)}),
            false,
        ));
    }
    if kind(span) != Some("between") {
        return Err("its span is malformed".to_owned());
    }
    let start = end(span.get("start").ok_or("the span has no start")?, binder)?;
    let stop = end(span.get("end").ok_or("the span has no end")?, binder)?;
    if matches!(start, End::Amount(a) if a == 0.0) || matches!(stop, End::Amount(a) if a == 0.0) {
        return Err("an extent of zero length is not projected".to_owned());
    }
    let one =
        |side: Value, against: bool| Ok((json!({"kind": "one_sided", "side": side}), against));
    match (start, stop) {
        (End::AtOrigin, End::Amount(length)) if length > 0.0 => one(blind(length), false),
        (End::AtOrigin, End::Amount(length)) if length < 0.0 => one(blind(-length), true),
        (End::Amount(length), End::AtOrigin) if length > 0.0 => one(blind(length), true),
        (End::Amount(length), End::AtOrigin) if length < 0.0 => one(blind(-length), false),
        (End::AtOrigin, End::ThroughAll) => one(through_all(), false),
        (End::ThroughAll, End::AtOrigin) => one(through_all(), true),
        // The first side runs along the direction and the second against it.
        (End::Amount(against), End::Amount(along)) if along > 0.0 => Ok((
            json!({"kind": "two_sided", "first": blind(along), "second": blind(against)}),
            false,
        )),
        (End::Amount(against), End::ThroughAll) => Ok((
            json!({"kind": "two_sided", "first": through_all(), "second": blind(against)}),
            false,
        )),
        (End::ThroughAll, End::Amount(along)) if along > 0.0 => Ok((
            json!({"kind": "two_sided", "first": blind(along), "second": through_all()}),
            false,
        )),
        (End::ThroughAll, End::ThroughAll) => Ok((
            json!({"kind": "two_sided", "first": through_all(), "second": through_all()}),
            false,
        )),
        _ => Err("this combination of span ends is not projected yet".to_owned()),
    }
}

/// The extent of a revolution. A positive angle turns right-handed about the axis; the mapper
/// proves which side that is, so a negative angle is not projected.
pub(super) fn revolve(span: &Value, binder: &Binder<'_>) -> Result<Value, String> {
    let angle = |amount: f64| -> Result<Value, String> {
        if amount > 0.0 {
            Ok(json!({"kind": "angle", "angle": amount}))
        } else {
            Err("an angle that is not positive is not projected".to_owned())
        }
    };
    if kind(span) == Some("symmetric") {
        return Ok(json!({"kind": "symmetric", "termination": angle(total(span, binder)?)?}));
    }
    if kind(span) != Some("between") {
        return Err("its span is malformed".to_owned());
    }
    let start = end(span.get("start").ok_or("the span has no start")?, binder)?;
    let stop = end(span.get("end").ok_or("the span has no end")?, binder)?;
    match (start, stop) {
        (End::AtOrigin, End::Amount(amount)) => {
            Ok(json!({"kind": "one_sided", "termination": angle(amount)?}))
        }
        // Each amount measures travel on its own side, just as for extrusions.
        // Keep both ends: the shared mapper decides whether SolidCraft can represent
        // their combination, rather than silently replacing it with a one-sided turn.
        (End::Amount(first), End::Amount(second)) => Ok(json!({
            "kind": "two_sided", "first": angle(second)?, "second": angle(first)?
        })),
        (End::AtOrigin, End::ThroughAll) => Ok(json!({
            "kind": "one_sided", "termination": {"kind": "through_all"}
        })),
        _ => Err("this span of a revolution is not projected yet".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symmetric_totals_must_remain_finite() {
        let span = json!({"kind": "symmetric", "measure": "per_side",
            "amount": {"kind": "literal", "value": f64::MAX}});
        let design = json!({});
        let binder = Binder::new(&design);
        assert!(extrude(&span, &binder).unwrap_err().contains("too large"));
        assert!(revolve(&span, &binder).unwrap_err().contains("too large"));
    }
}
