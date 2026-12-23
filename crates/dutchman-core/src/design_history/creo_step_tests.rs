//! A Creo loft between two sections, a sweep along three curves and a mirrored feature, in the
//! shapes the reader states them.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::Value;

use super::tests::design_only;
use crate::Report;

/// Projects the synthetic design `text` and returns its rows in timeline order with the codes
/// of the report's notes. No step may be left unprojected.
fn projected(text: &str) -> (Vec<Value>, Vec<String>) {
    let fixture: Value = serde_json::from_str(text).unwrap();
    let rows = |key: &str| fixture[key].as_array().unwrap().clone();
    let entities = rows("sketch_entities");
    let sketches = rows("sketches")
        .into_iter()
        .map(|sketch| {
            let own = entities
                .iter()
                .filter(|entity| entity["sketch"] == sketch["id"])
                .cloned()
                .collect();
            (sketch, own)
        })
        .collect();
    let ir = design_only(rows("features"), sketches, None);
    let mut report = Report::default();
    let (_, written) = super::project(&ir, &mut report).unwrap();
    assert_eq!(written.unprojected, 0, "{report:?}");
    let mut model = crate::ir_wire::to_value(&ir).unwrap()["model"]["features"]
        .as_array()
        .unwrap()
        .clone();
    model.sort_by_key(|row| row["ordinal"].as_u64().unwrap());
    let codes = report
        .losses()
        .iter()
        .filter_map(|loss| loss.code.clone())
        .collect();
    (model, codes)
}

fn kinds(rows: &[Value]) -> Vec<&str> {
    rows.iter()
        .map(|row| row["definition"]["kind"].as_str().unwrap())
        .collect()
}

#[test]
fn a_creo_loft_between_its_own_two_sections_projects_and_says_who_joined_them() {
    let (rows, codes) = projected(include_str!("../../tests/fixtures/creo_steps/loft.json"));
    assert_eq!(kinds(&rows), ["sketch", "sketch", "loft"]);
    let loft = &rows[2]["definition"]["value"];
    assert_eq!(loft["sections"].as_array().unwrap().len(), 2);
    assert_eq!(loft["solid"], true);
    assert_eq!(loft["op"], "new_body");
    assert!(codes
        .iter()
        .any(|code| code == super::CODE_LOFT_CORRESPONDENCE));
}

#[test]
fn a_creo_sweep_along_three_curves_of_an_earlier_sketch_projects() {
    let (rows, _) = projected(include_str!("../../tests/fixtures/creo_steps/sweep.json"));
    assert_eq!(kinds(&rows), ["sketch", "sketch", "sweep"]);
    let path = &rows[2]["definition"]["value"]["path"];
    assert_eq!(path["kind"], "sketch_curves");
    assert_eq!(path["value"]["curves"].as_array().unwrap().len(), 3);
}

#[test]
fn a_creo_mirrored_boss_projects_with_the_datum_plane_it_names() {
    let (rows, _) = projected(include_str!("../../tests/fixtures/creo_steps/mirror.json"));
    let pattern = rows.last().unwrap();
    assert_eq!(pattern["definition"]["kind"], "pattern");
    let value = &pattern["definition"]["value"];
    assert_eq!(value["seeds"][0]["value"], "creo:model:feature#2");
    assert_eq!(value["pattern"]["kind"], "mirror");
    assert_eq!(value["pattern"]["plane_normal"]["z"], 1.0);
}
