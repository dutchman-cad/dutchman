//! Local anonymous diagnostics; never serializes source strings or coordinates.
use serde_json::{json, Value};

pub(super) fn failure<E>(label: &'static str, error: E, code: &std::cell::Cell<&'static str>) -> E {
    code.set(label);
    error
}

pub(super) fn kind(value: &Value) -> &'static str {
    match value
        .get("kind")
        .or_else(|| value.get("type"))
        .and_then(Value::as_str)
    {
        Some("face") => "face",
        Some("datum" | "datum_plane" | "datum_entity" | "plane") => "datum",
        Some("generated" | "generated_face" | "generated_geometry") => "generated",
        Some("native") => "native",
        Some("line") => "line",
        Some("arc") => "arc",
        Some("circle") => "circle",
        Some("spline" | "bspline") => "spline",
        Some("extrude") => "extrude",
        Some("block") => "block",
        Some("hole") => "hole",
        Some("one_sided") => "one_sided",
        Some("two_sided") => "two_sided",
        Some("symmetric") => "symmetric",
        Some("blind") => "blind",
        Some("through_all") => "through_all",
        Some("all" | "all_input") => "all",
        Some("selected" | "named") => "selected",
        Some("sketch") => "sketch",
        Some("sketch_regions") => "sketch_regions",
        Some("loops") => "loops",
        Some("profile_plane") => "profile_plane",
        Some("from_face") => "from_face",
        Some("from_plane") => "from_plane",
        Some(_) => "other",
        None => "none",
    }
}

// Keep only schema keys. Never copy arbitrary object keys or string values.
pub(super) fn shape(value: &Value) -> Value {
    fn visit(value: &Value, depth: usize) -> Value {
        if depth == 0 {
            return json!({"capped":true});
        }
        if let Some(rows) = value.as_array() {
            return json!({"count":rows.len(),"items":rows.iter().take(256).map(|v|visit(v,depth-1)).collect::<Vec<_>>()});
        }
        let mut out = serde_json::Map::new();
        out.insert("kind".into(), json!(kind(value)));
        for key in [
            "value",
            "profile",
            "profiles",
            "loops",
            "regions",
            "edges",
            "targets",
            "bodies",
            "start",
            "extent",
            "side",
            "first",
            "second",
            "termination",
            "picks",
            "target",
            "definition",
            "boolean",
            "operation",
            "op",
        ] {
            if let Some(v) = value.get(key) {
                out.insert(key.into(), visit(v, depth - 1));
            }
        }
        for key in ["native", "bounds", "plane", "resolved", "normal"] {
            out.insert(
                format!("has_{key}"),
                json!(value.get(key).is_some_and(|v| !v.is_null())),
            );
        }
        Value::Object(out)
    }
    visit(value, 9)
}

pub(super) fn append(event: &mut Value) {
    use std::io::Write;
    let Some(path) = std::env::var_os("DUTCHMAN_CUT_PROBE") else {
        return;
    };
    if let Ok(mut bytes) = serde_json::to_vec(event) {
        bytes.push(b'\n');
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = file.write_all(&bytes);
        }
    }
}
