//! Where a rectangular pattern puts its copies, as SolidCraft places them. A pattern that is not
//! evenly spaced going one way is written as one pattern of two for each copy.
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::generate::{quantity, text, vector};
use crate::planes::{along, unit};

/// More copies than this from one pattern are refused.
const MAX_COPIES: usize = 200;

fn refused(what: &str) -> String {
    format!("{what} are not supported yet in SolidWorks output")
}

/// Where the copies along one direction are, in mm from the original.
struct Row {
    offsets: Vec<f64>,
    /// The gap between neighbors, when every copy is one gap on from the last, one way.
    step: Option<f64>,
}

/// How far out the copy in slot `index` is, in gaps: copies go ahead, behind, or in turn.
fn multiplier(alignment: &str, index: usize, reversed: bool) -> Option<f64> {
    let index = index as f64;
    let value = match alignment {
        "right" => index,
        "left" => -index,
        "center" if index % 2.0 == 0.0 => -index / 2.0,
        "center" => (index + 1.0) / 2.0,
        _ => return None,
    };
    Some(if reversed { -value } else { value })
}

fn row(
    pattern: &Value,
    number: char,
    parameters: &BTreeMap<String, String>,
) -> Result<Row, String> {
    let what = "patterns with these spacings";
    let key = |stem: &str| format!("{stem}{number}");
    let field = |stem: &str| pattern.get(key(stem).as_str()).filter(|v| !v.is_null());
    let size = |value: Option<&Value>| -> Result<f64, String> {
        match value {
            Some(Value::String(expression)) => quantity(expression, parameters, 0),
            Some(other) => other.as_f64().ok_or_else(|| refused(what)),
            None => Err(refused(what)),
        }
    };
    let positive = |value: Option<&Value>| -> Result<f64, String> {
        let value = size(value)?;
        if value > 0.0 {
            Ok(value)
        } else {
            Err(refused(what))
        }
    };
    let count = |value: f64| -> Result<usize, String> {
        if value.fract() == 0.0 && (1.0..=MAX_COPIES as f64).contains(&value) {
            Ok(value as usize)
        } else {
            Err(refused("patterns without a whole count"))
        }
    };
    let alignment_key = if number == '1' {
        "alignment"
    } else {
        "alignment2"
    };
    let alignment = text(pattern, alignment_key).unwrap_or("right");
    let reversed_key = if number == '1' {
        "reversed"
    } else {
        "reversed2"
    };
    let reversed = pattern.get(reversed_key).and_then(Value::as_bool) == Some(true);
    if field("copy_at_end").and_then(Value::as_bool) == Some(true) {
        return Err(refused("patterns with a copy at the end of their extent"));
    }
    let mut gaps = Vec::new();
    let (total, gap) = match field("distance").and_then(Value::as_str) {
        None | Some("count_spacing") => (count(size(field("count"))?)?, size(field("spacing"))?),
        Some("count_extent") => {
            let total = count(size(field("count"))?)?;
            let extent = positive(field("extent"))?;
            let parts = total.saturating_sub(1).max(1);
            (total, extent / parts as f64)
        }
        Some("spacing_extent") => {
            let step = positive(field("spacing"))?;
            let extent = positive(field("extent"))?;
            let (reach, sides) = if alignment == "center" {
                (extent / 2.0, 2.0)
            } else {
                (extent, 1.0)
            };
            let fit = ((reach + 1e-9 * extent.max(1.0)) / step).floor();
            if fit < 1.0 {
                return Err(refused(what));
            }
            (count(fit * sides + 1.0)?, step)
        }
        Some("count_list") => {
            let total = count(size(field("count"))?)?;
            let list = field("spacing_list")
                .and_then(Value::as_array)
                .filter(|list| !list.is_empty() && list.len() <= MAX_COPIES)
                .ok_or_else(|| refused(what))?;
            for gap in list {
                gaps.push(positive(Some(gap))?);
            }
            (total, 0.0)
        }
        Some(_) => return Err(refused(what)),
    };
    // With a list, each copy out from the original adds the next gap, from the start again.
    let mut reach = vec![0.0_f64];
    for gap in gaps.iter().cycle().take(total.saturating_sub(1)) {
        reach.push(reach.last().copied().unwrap_or(0.0) + gap);
    }
    let mut offsets = Vec::with_capacity(total);
    for index in 0..total {
        let out = multiplier(alignment, index, reversed).ok_or_else(|| refused(what))?;
        offsets.push(if gaps.is_empty() {
            gap * out
        } else {
            let far = reach.get(out.abs() as usize).copied().unwrap_or(0.0);
            far.copysign(out)
        });
    }
    let step = (gaps.is_empty() && alignment != "center")
        .then(|| multiplier(alignment, 1, reversed))
        .flatten()
        .map(|sign| gap * sign);
    Ok(Row { offsets, step })
}

/// How a rectangular pattern is written.
pub(crate) enum Written {
    /// One linear pattern, with these values for `count1`, `spacing1` in mm, and so on.
    Grid([Option<(usize, f64)>; 2]),
    /// One linear pattern of two for each copy: its direction and its spacing in mm.
    Copies(Vec<([f64; 3], f64)>),
}

/// The settings of a rectangular pattern this module reads.
fn known(key: &str) -> bool {
    matches!(
        key,
        "type"
            | "dir1"
            | "count1"
            | "spacing1"
            | "dir2"
            | "count2"
            | "spacing2"
            | "skip"
            | "alignment"
            | "alignment2"
            | "reversed"
            | "reversed2"
            | "distance1"
            | "distance2"
            | "extent1"
            | "extent2"
            | "copy_at_end1"
            | "copy_at_end2"
            | "spacing_list1"
            | "spacing_list2"
    )
}

/// Whether `pattern` says anything a plain pattern of counts and spacings does not.
pub(crate) fn unusual(pattern: &Value) -> bool {
    pattern.as_object().is_some_and(|pattern| {
        pattern.iter().any(|(key, value)| {
            let unset = value.is_null()
                || value.as_bool() == Some(false)
                || value.as_array().is_some_and(Vec::is_empty);
            !unset
                && !matches!(
                    key.as_str(),
                    "type" | "dir1" | "count1" | "spacing1" | "dir2" | "count2" | "spacing2"
                )
        })
    })
}

/// How an unusual rectangular pattern is written.
pub(crate) fn placed(
    pattern: &Value,
    parameters: &BTreeMap<String, String>,
) -> Result<Written, String> {
    let what = "patterns with these settings";
    let object = pattern.as_object().ok_or_else(|| refused(what))?;
    if let Some((key, _)) = object.iter().find(|(key, value)| {
        !value.is_null() && value.as_array().is_none_or(|l| !l.is_empty()) && !known(key)
    }) {
        return Err(refused(&format!("patterns with the setting {key}")));
    }
    let direction = |key: &str| -> Result<[f64; 3], String> {
        vector(pattern.get(key))
            .and_then(unit)
            .ok_or_else(|| refused(what))
    };
    let first = direction("dir1")?;
    let one = row(pattern, '1', parameters)?;
    // A second direction without its values is left out, as SolidCraft leaves it.
    let given = |key: &str| {
        pattern.get(key).is_some_and(|value| {
            !value.is_null() && value.as_array().is_none_or(|list| !list.is_empty())
        })
    };
    let complete = match text(pattern, "distance2") {
        None | Some("count_spacing") => given("count2") && given("spacing2"),
        Some("count_extent") => given("count2") && given("extent2"),
        Some("spacing_extent") => given("spacing2") && given("extent2"),
        Some("count_list") => given("count2") && given("spacing_list2"),
        Some(_) => return Err(refused(what)),
    };
    let two = if given("dir2") && complete {
        Some((direction("dir2")?, row(pattern, '2', parameters)?))
    } else {
        None
    };
    let columns = two.as_ref().map_or(1, |(_, row)| row.offsets.len());
    if one.offsets.len().saturating_mul(columns) > MAX_COPIES {
        return Err(refused("patterns of this many copies"));
    }
    // Each entry names one copy as [source, first index, second index].
    let mut skipped = BTreeSet::new();
    for address in pattern
        .get("skip")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let places: Option<[u64; 3]> = match address.as_array().map(Vec::as_slice) {
            Some([step]) => match step.as_array().map(Vec::as_slice) {
                Some([source, i, j]) => source
                    .as_u64()
                    .zip(i.as_u64())
                    .zip(j.as_u64())
                    .map(|((source, i), j)| [source, i, j]),
                _ => None,
            },
            _ => None,
        };
        match places {
            Some([0, i, j]) => skipped.insert((i, j)),
            _ => return Err(refused("patterns that skip copies with these settings")),
        };
    }
    if skipped.is_empty() {
        let plain = |row: &Row| row.step.map(|step| (row.offsets.len(), step));
        match (plain(&one), two.as_ref().map(|(_, row)| plain(row))) {
            (Some(one), None) => return Ok(Written::Grid([Some(one), None])),
            (Some(one), Some(Some(two))) => return Ok(Written::Grid([Some(one), Some(two)])),
            _ => {}
        }
    }
    let mut copies = Vec::new();
    for (i, &a) in one.offsets.iter().enumerate() {
        for j in 0..columns {
            if i == 0 && j == 0 || skipped.contains(&(i as u64, j as u64)) {
                continue;
            }
            let (b, second) = two.as_ref().map_or((0.0, [0.0; 3]), |(direction, row)| {
                (row.offsets.get(j).copied().unwrap_or(0.0), *direction)
            });
            // Along the first direction alone, the direction stays as the design gives it.
            let copy = if b == 0.0 {
                (first, a)
            } else {
                let way = along(first.map(|v| v * a), second, b);
                let length = way.iter().map(|v| v * v).sum::<f64>().sqrt();
                (unit(way).ok_or_else(|| refused(what))?, length)
            };
            if copy.1.abs() <= 1e-9 {
                return Err(refused("patterns that put a copy on its original"));
            }
            copies.push(copy);
        }
    }
    if copies.is_empty() {
        return Err(refused("patterns that skip every copy"));
    }
    Ok(Written::Copies(copies))
}
