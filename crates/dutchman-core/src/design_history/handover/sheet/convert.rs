//! A solid turned into a sheet. The projection has no row for it, so it is read from the design.

use serde_json::{json, Value};

use super::super::super::json::{kind, payload, text};
use super::super::super::ops;
use super::super::{bodies, faces, Source};
use super::{again, given, with_rule};

/// A solid that already is a set of walls of one thickness, taken for a sheet.
pub(super) fn convert(source: &Source<'_>, id: &str, raw: &Value) -> Result<Value, String> {
    ops::refuse_stated(
        payload(raw),
        &["kind", "native_options", "source_settings"],
        &[],
    )?;
    let given = given(raw);
    match given.get("from").and_then(kind) {
        Some("thin_solid") => {}
        Some("faces") => {
            return Err(
                "it builds a sheet on the faces of a solid, and the file doesn't say in a form we \
                can read which side of the faces the sheet lies on, which edges it bends, or \
                where it is cut open"
                    .to_owned(),
            )
        }
        _ => return Err("how it turns the solid into a sheet is not known".to_owned()),
    }
    let later = again::corner_defaults(source, raw)?;
    ops::refuse_stated(
        given,
        &[
            "body",
            "fixed",
            "thickness",
            "from",
            "bend",
            "keep_solid",
            "rule",
        ],
        &[("rips", "cuts that open the solid")],
    )?;
    let fixed = faces::picked(
        source,
        id,
        given.get("fixed"),
        "the faces that stay in place",
    )?;
    let [fixed] = <[Value; 1]>::try_from(fixed)
        .map_err(|_| "it names more than one face that stays in place")?;
    let thickness = source
        .stated(given.get("thickness").filter(|v| !v.is_null()), "mm")
        .map_err(|why| format!("its thickness: {why}"))?;
    let bend = given.get("bend").unwrap_or(&Value::Null);
    ops::refuse_stated(bend, &["radius", "radius_side", "relief"], &[])?;
    let radius = match bend.get("radius").filter(|radius| !radius.is_null()) {
        None => Value::Null,
        Some(_) if text(bend, "radius_side") != Some("inside") => {
            return Err(
                "which side of the sheet its bend radius is measured on is not known".into(),
            )
        }
        Some(radius) => source
            .stated(Some(radius), "mm")
            .map_err(|why| format!("its bend radius: {why}"))?,
    };
    let relief = bend
        .get("relief")
        .filter(|relief| ops::stated(relief))
        .map(|relief| again::own_relief(source, relief));
    let mut out = json!({"kind": "sheet_from_solid",
        "body": bodies::bodies(source, id, given.get("body")), "fixed_face": fixed,
        "thickness": thickness, "bend_radius": radius, "relief": relief,
        "keeps_solid": given.get("keep_solid").and_then(Value::as_bool)});
    if let Some(fields) = out.as_object_mut().filter(|_| !later.is_empty()) {
        fields.insert("source_options".into(), json!(later));
    }
    Ok(with_rule(out, given))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::super::super::super::tests::feature_id;
    use super::super::again::tests::{described, named, step};
    use super::super::tests::lit;
    use super::*;

    const RULE: &str = "test:design:sheet-metal-rule#1";

    /// A selection of results of the step before, resolved to `ids`.
    fn result_of(kind: &str, ids: &[&str]) -> Value {
        let target = json!({"kind": "feature_result", "value": feature_id(1)});
        let mut selection = named(vec![target; ids.len()]);
        for (n, id) in ids.iter().enumerate() {
            selection["picks"]["value"][n]["resolved"] = json!([{"kind": kind, "value": id}]);
        }
        selection
    }

    /// Two walls of one body before the step.
    fn before() -> Value {
        let at = |x: f64, y: f64, z: f64| json!({"x": x, "y": y, "z": z});
        let face = |id: &str, normal: Value| {
            json!({"face": id, "reversed": false, "surface":
                {"kind": "plane", "origin": at(0.0, 0.0, 0.0), "normal": normal}})
        };
        json!({"id": "before", "input_of": feature_id(2), "bodies": ["body"], "edges": [],
            "faces": ["floor", "side"], "edge_geometry": [],
            "face_geometry": [face("floor", at(0.0, 0.0, 1.0)), face("side", at(1.0, 0.0, 0.0))],
            "face_owners": [{"face": "floor", "body": "body"}, {"face": "side", "body": "body"}]})
    }

    fn thin() -> Value {
        step(
            "convert",
            json!({"body": result_of("body", &["body"]), "fixed": result_of("face", &["floor"]),
                "thickness": lit(1.5), "from": {"kind": "thin_solid"}, "rips": [],
                "bend": {"radius": lit(2.0), "radius_side": "inside",
                    "relief": {"shape": {"kind": "obround"}}},
                "rule": RULE}),
        )
    }

    fn run(step: &Value) -> Result<Value, String> {
        described(step, vec![before()], |_| {})
    }

    #[test]
    fn a_thin_solid_turned_into_a_sheet_states_its_face_thickness_and_bend() {
        let out = run(&thin()).unwrap();
        assert_eq!(out["kind"], "sheet_from_solid");
        assert_eq!(out["fixed_face"]["known"], "stored");
        assert_eq!(out["fixed_face"]["id"], "floor");
        assert_eq!(out["thickness"], json!({"value": 1.5, "unit": "mm"}));
        assert_eq!(out["bend_radius"], json!({"value": 2.0, "unit": "mm"}));
        assert_eq!(out["relief"]["shape"], "obround");
        assert_eq!(out["relief"]["width"], Value::Null);
        assert_eq!(out["keeps_solid"], Value::Null);
        assert_eq!(out["rule"], RULE);
        assert!(out.get("source_options").is_none());
        let mut open = thin();
        open["kind"]["value"]["bend"] = json!({});
        open["kind"]["value"]["keep_solid"] = json!(false);
        open["native_options"] = json!({"onshape:defaultCornerStyle": {"kind": "text"}});
        let out = run(&open).unwrap();
        assert_eq!(out["bend_radius"], Value::Null);
        assert_eq!(out["relief"], Value::Null);
        assert_eq!(out["keeps_solid"], false);
        assert_eq!(out["source_options"], json!(["onshape:defaultCornerStyle"]));
    }

    #[test]
    fn a_solid_turned_into_a_sheet_that_is_not_settled_is_refused() {
        for (field, value, reason) in [
            (
                "from",
                json!({"kind": "faces", "bends": []}),
                "which side of the faces",
            ),
            ("from", json!({"kind": "other"}), "is not known"),
            ("thickness", Value::Null, "its thickness"),
            (
                "fixed",
                result_of("face", &["floor", "side"]),
                "more than one face",
            ),
            ("fixed", result_of("face", &["gone"]), "stay in place"),
            (
                "bend",
                json!({"radius": lit(2.0)}),
                "which side of the sheet",
            ),
            (
                "rips",
                json!([{"path": {"kind": "edges"}}]),
                "cuts that open the solid",
            ),
        ] {
            let mut step = thin();
            step["kind"]["value"][field] = value;
            let why = run(&step).unwrap_err();
            assert!(why.contains(reason), "{why}");
        }
        let mut with = thin();
        with["native_options"] = json!({"onshape:bends": {"kind": "text"}});
        assert!(run(&with).unwrap_err().contains("options"));
    }
}
