//! Cuts SolidCraft refuses to keep in a folded sheet.
//!
//! Each candidate here changes how one such cut is built. None is proven: the caller keeps one
//! only when its replay matches the original.

use dutchman_core::{Model, Severity};
use serde_json::{json, Value};

use super::{History, BODY_FIELDS, BODY_LISTS};

/// What SolidCraft says when a cut can't stay in a sheet.
const REFUSALS: [&str; 3] = [
    "at a slant, on a roll or across a bend",
    "cut can't be kept in the sheet yet",
    "can't be followed round",
];

/// The side of the box that holds the whole body, far past any part that was measured with it.
const HOLDER: &str = "20000 mm";

/// How a refused cut is built instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    /// The sheet becomes a plain solid before the cut, for good.
    Solid,
    /// The sheet is unfolded for the cut and folded back after it.
    Flat,
}

impl Way {
    pub(crate) fn severity(self) -> Severity {
        match self {
            Self::Solid => Severity::Degraded,
            Self::Flat => Severity::Info,
        }
    }

    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Solid => "history/sheet-cut-solid",
            Self::Flat => "history/sheet-cut-flat",
        }
    }

    pub(crate) fn note(self) -> &'static str {
        match self {
            Self::Solid => {
                "SolidCraft can't keep this cut in the sheet, so it cuts a plain solid: the body \
                 is no sheet from this step on, and has no flat pattern"
            }
            Self::Flat => {
                "SolidCraft can't make this cut on the folded sheet, so the sheet is unfolded \
                 for it and folded back"
            }
        }
    }
}

/// A history that builds the cut `cut` another way.
pub(crate) struct Fallback {
    pub(crate) history: History,
    pub(crate) cut: String,
    pub(crate) way: Way,
}

/// The other ways to build the cut that `why` says SolidCraft refused to keep in its sheet,
/// the preferred one first. Empty for any other failure.
///
/// A plain solid cut is offered only when nothing later needs the sheet.
pub(crate) fn fallbacks(model: &Model, history: &History, why: &str) -> Vec<Fallback> {
    let flat_pattern = model.ir.design.features.iter().any(|feature| {
        serde_json::to_value(feature).is_ok_and(|feature| super::is_flat_pattern(&feature))
    });
    candidates(history, why, flat_pattern)
}

fn candidates(history: &History, why: &str, flat_pattern: bool) -> Vec<Fallback> {
    let Some((name, error)) = why
        .strip_prefix("feature \"")
        .and_then(|rest| rest.split_once("\" failed: "))
    else {
        return Vec::new();
    };
    if !REFUSALS.iter().any(|refusal| error.contains(refusal)) {
        return Vec::new();
    }
    let Some(body) = error.split('`').nth(1) else {
        return Vec::new();
    };
    let text = |feature: &Value, key: &str| feature.get(key).and_then(Value::as_str) == Some(name);
    let Some(at) = history.features.iter().position(|feature| {
        text(feature, "name")
            && feature.get("type").and_then(Value::as_str) == Some("extrude")
            && feature.get("operation").and_then(Value::as_str) == Some("cut")
    }) else {
        return Vec::new();
    };
    let sheet_later = flat_pattern
        || history.features.iter().skip(at + 1).any(|feature| {
            feature
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|kind| kind.starts_with("sheet_"))
        });
    let solid = (!sheet_later)
        .then(|| end_sheet(history, at, body))
        .flatten()
        .map(|history| (history, Way::Solid));
    let flat = unfolded(history, at, body).map(|history| (history, Way::Flat));
    solid
        .into_iter()
        .chain(flat)
        .map(|(history, way)| Fallback {
            history,
            cut: name.to_owned(),
            way,
        })
        .collect()
}

/// `history` with `body` turned into a plain solid before the cut at `at`: the sheet takes
/// another name, and its meet with a box around it takes the body's name.
fn end_sheet(history: &History, at: usize, body: &str) -> Option<History> {
    let seeds: Vec<usize> = history
        .features
        .iter()
        .take(at)
        .enumerate()
        .filter(|(_, feature)| {
            matches!(
                feature.get("type").and_then(Value::as_str),
                Some("sheet_base" | "sheet_contour")
            )
        })
        .map(|(seed, _)| seed)
        .collect();
    let [seed] = seeds[..] else {
        return None;
    };
    let named = history.features.get(seed)?.get("body_names");
    if named.is_some_and(|names| *names != json!([body])) {
        return None;
    }
    let sheet = format!("{body} sheet");
    let mut changed = history.clone();
    for feature in changed.features.iter_mut().take(at) {
        for key in std::iter::once("body_names").chain(BODY_LISTS) {
            if let Some(names) = feature.get_mut(key).and_then(Value::as_array_mut) {
                for name in names.iter_mut().filter(|name| name.as_str() == Some(body)) {
                    *name = json!(sheet);
                }
            }
        }
        for key in BODY_FIELDS {
            if let Some(name) = feature.get_mut(key) {
                if name.as_str() == Some(body) {
                    *name = json!(sheet);
                }
            }
        }
    }
    changed
        .features
        .get_mut(seed)?
        .as_object_mut()?
        .insert("body_names".to_owned(), json!([sheet]));
    let cut = history.features.get(at)?;
    let name = cut.get("name")?.as_str()?;
    let holder = json!({
        "type": "box", "name": format!("{name} (solid holder)"), "operation": "new_body",
        "body_names": [body], "centred": true, "corner": [0.0, 0.0, 0.0],
        "length": HOLDER, "width": HOLDER, "height": HOLDER, "suppressed": false,
    });
    let meet = json!({
        "type": "combine", "name": format!("{name} (end of sheet)"), "operation": "intersect",
        "target": body, "tools": [sheet], "keep_tools": false, "suppressed": false,
    });
    insert(&mut changed, at, cut, holder)?;
    insert(&mut changed, at + 1, cut, meet)?;
    Some(changed)
}

/// `history` with `body` unfolded before the cut at `at` and folded back after it. `None` when
/// the cut already is.
fn unfolded(history: &History, at: usize, body: &str) -> Option<History> {
    let before = at
        .checked_sub(1)
        .and_then(|before| history.features.get(before));
    if before
        .is_some_and(|feature| feature.get("type").and_then(Value::as_str) == Some("sheet_unfold"))
    {
        return None;
    }
    let cut = history.features.get(at)?;
    let name = cut.get("name")?.as_str()?;
    let unfold = json!({
        "type": "sheet_unfold", "name": format!("{name} (unfold)"), "body": body,
        "suppressed": false,
    });
    let refold = json!({
        "type": "sheet_unfold", "name": format!("{name} (refold)"), "body": body,
        "refold": true, "suppressed": false,
    });
    let mut changed = history.clone();
    insert(&mut changed, at, cut, unfold)?;
    insert(&mut changed, at + 2, cut, refold)?;
    Some(changed)
}

/// Puts `feature` at `at` under a new id, as part of the source row and component of `cut`.
fn insert(history: &mut History, at: usize, cut: &Value, mut feature: Value) -> Option<()> {
    let row = history.sources.get(&cut.get("id")?.as_u64()?).copied();
    let id = history.next_id;
    history.next_id = id.checked_add(1)?;
    let fields = feature.as_object_mut()?;
    fields.insert("id".to_owned(), json!(id));
    if let Some(component) = cut.get("component") {
        fields.insert("component".to_owned(), component.clone());
    }
    if let Some(row) = row {
        history.sources.insert(id, row);
    }
    // What a step before the source's rollback bar needs lies before the bar with it.
    if let Some(marker) = history.marker {
        let own = history
            .features
            .iter()
            .position(|step| step.get("id") == cut.get("id"))?;
        if own < marker {
            history.marker = marker.checked_add(1);
        }
    }
    history.features.insert(at, feature);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHY: &str = "feature \"Cut\" failed: `Body1`: what Cut cut can't be kept in the \
        sheet yet: it reaches a bend or a seam";

    fn history(after: &[Value]) -> History {
        let mut features = vec![
            json!({"id": 1, "name": "Outline", "type": "sketch"}),
            json!({"id": 2, "name": "Base", "type": "sheet_base", "sketch": 1}),
            json!({"id": 3, "name": "Cut", "type": "extrude", "operation": "cut"}),
        ];
        features.extend_from_slice(after);
        History {
            features,
            sources: [(2, 0), (3, 1)].into(),
            next_id: 10,
            ..History::default()
        }
    }

    fn kinds(history: &History) -> Vec<&str> {
        history
            .features
            .iter()
            .filter_map(|feature| feature.get("type")?.as_str())
            .collect()
    }

    #[test]
    fn a_cut_with_no_later_sheet_step_may_end_the_sheet() {
        let found = candidates(&history(&[]), WHY, false);
        let [solid, flat] = &found[..] else {
            panic!("two ways");
        };
        assert_eq!((solid.way, flat.way), (Way::Solid, Way::Flat));
        assert_eq!(
            kinds(&solid.history),
            ["sketch", "sheet_base", "box", "combine", "extrude"]
        );
        assert_eq!(
            solid.history.features[1]["body_names"],
            json!(["Body1 sheet"])
        );
        assert_eq!(solid.history.features[2]["body_names"], json!(["Body1"]));
        assert_eq!(solid.history.features[3]["tools"], json!(["Body1 sheet"]));
        assert_eq!(solid.history.sources.get(&10), Some(&1));
        assert_eq!(solid.history.sources.get(&11), Some(&1));
        assert_eq!(solid.history.next_id, 12);
        assert_eq!(
            kinds(&flat.history),
            [
                "sketch",
                "sheet_base",
                "sheet_unfold",
                "extrude",
                "sheet_unfold"
            ]
        );
        assert_eq!(flat.history.features[4]["refold"], json!(true));
    }

    #[test]
    fn steps_put_around_a_cut_stay_on_its_side_of_the_end() {
        let later = json!({"id": 4, "name": "Later", "type": "fillet"});
        // The cut is step 2: the last one before the end, then the first one past it.
        for (marker, live) in [(3, 5), (2, 2)] {
            let mut history = history(std::slice::from_ref(&later));
            history.marker = Some(marker);
            for fallback in candidates(&history, WHY, false) {
                let history = fallback.history;
                assert_eq!(history.features.len(), 6);
                assert_eq!(history.marker, Some(live));
                assert_eq!(history.features[5]["name"], "Later");
            }
        }
    }

    #[test]
    fn a_later_sheet_step_or_flat_pattern_keeps_the_sheet() {
        let flange = json!({"id": 4, "name": "Flange", "type": "sheet_flange"});
        for found in [
            candidates(&history(&[flange]), WHY, false),
            candidates(&history(&[]), WHY, true),
        ] {
            let ways: Vec<Way> = found.iter().map(|fallback| fallback.way).collect();
            assert_eq!(ways, [Way::Flat]);
        }
    }

    #[test]
    fn another_failure_or_an_unfolded_cut_has_no_other_way() {
        let other = "feature \"Cut\" failed: `Body1`: profile not closed";
        assert!(candidates(&history(&[]), other, false).is_empty());
        let flat = unfolded(&history(&[]), 2, "Body1").expect("unfolds");
        assert!(candidates(&flat, WHY, true).is_empty());
    }
}
