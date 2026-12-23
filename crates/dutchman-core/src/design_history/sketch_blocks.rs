//! Expand design block entities without interpreting native bytes.
use super::*;

const LIMIT: usize = 100_000;

pub(super) fn is_instance(entity: &Value) -> bool {
    entity
        .pointer("/definition/value/form/kind")
        .and_then(Value::as_str)
        == Some("block_instance")
}

fn number(design: &Value, dimension: Option<&Value>, label: &str) -> Result<f64, String> {
    let dimension = dimension.ok_or_else(|| {
        format!("the block's {label} is not stated; expansion is not supported yet")
    })?;
    let value = match kind(dimension) {
        Some("literal") => payload(dimension).as_f64(),
        Some("parameter" | "negated") => rows(design, "parameters")
            .find(|p| p.get("id") == Some(payload(dimension)))
            .and_then(|p| p.pointer("/value/value"))
            .and_then(Value::as_f64)
            .map(|v| {
                if kind(dimension) == Some("negated") {
                    -v
                } else {
                    v
                }
            }),
        _ => None,
    };
    value.filter(|v| v.is_finite()).ok_or_else(|| {
        format!("the block's {label} has no resolved number; expansion is not supported yet")
    })
}

pub(super) fn expand(
    sketches: &Sketches<'_>,
    design: &Value,
    instance: &Value,
    host: &str,
    depth: usize,
) -> Result<(Vec<Value>, Vec<Value>), String> {
    if depth >= 32 {
        return Err("block nesting exceeds 32 levels; expansion is not supported yet".into());
    }
    let id = text(instance, "id").ok_or("the block instance has no id")?;
    let form = instance
        .pointer("/definition/value/form/value")
        .ok_or("the block instance has no definition")?;
    let block = text(form, "block").ok_or("the block instance has no block definition")?;
    let record = sketches
        .sketches
        .get(block)
        .ok_or("the block definition is missing; expansion is not supported yet")?;
    if record.pointer("/plane/kind").and_then(Value::as_str) != Some("block") {
        return Err(
            "the block definition is not a block sketch; expansion is not supported yet".into(),
        );
    }
    let mut angle = number(design, form.get("angle"), "rotation")?;
    let mut scale = number(design, form.get("scale"), "uniform scale")?;
    if scale == 0.0 {
        return Err("a collapsed block is not supported yet".into());
    }
    if scale < 0.0 {
        scale = -scale;
        angle += std::f64::consts::PI;
    }
    let source = text(instance, "sketch").ok_or("the block instance has no host sketch")?;
    let mut insertions = sketches
        .entities
        .get(source)
        .into_iter()
        .flatten()
        .filter(|e| {
            rows(e, "roles").any(|r| {
                text(r, "of") == Some(id) && r.get("role").and_then(kind) == Some("insertion")
            })
        });
    let insertion = insertions
        .next()
        .ok_or("the block insertion point is not stated; expansion is not supported yet")?;
    if insertions.next().is_some() {
        return Err(
            "the block has more than one insertion point; expansion is not supported yet".into(),
        );
    }
    let insertion =
        entity_row(insertion, source)?.ok_or("the block insertion point has no solved position")?;
    let origin = insertion
        .pointer("/geometry/position")
        .ok_or("the block insertion is not a solved point")?;
    let tx = scalar(origin, "u")?;
    let ty = scalar(origin, "v")?;
    let mut entities = Vec::new();
    let mut constraints = super::constraints_base(design, &[json!({"id":block})]);
    for relation in rows(design, "sketch_constraints").filter(|r| text(r, "sketch") == Some(block))
    {
        if !constraints
            .iter()
            .any(|c| c.get("id") == relation.get("id"))
        {
            return Err("an internal block constraint has no complete projection; expansion is not supported yet".into());
        }
    }
    for entity in sketches.entities.get(block).into_iter().flatten() {
        if is_instance(entity) {
            let (nested, relations) = expand(sketches, design, entity, block, depth + 1)?;
            entities.extend(nested);
            constraints.extend(relations);
        } else if super::letters::is_text(entity) {
            // Only curves are moved: a copied text would stay where the definition has it.
            return Err(
                "the block definition holds a sketch text; expansion is not supported yet".into(),
            );
        } else {
            entities.push(
                entity_row(entity, block)?.ok_or(
                    "a block member has no solved geometry; expansion is not supported yet",
                )?,
            );
        }
        if entities.len() > LIMIT || constraints.len() > LIMIT {
            return Err("block expansion exceeds 100000 records".into());
        }
    }
    loci::bindings(
        sketches.entities.get(block).map_or(&[][..], Vec::as_slice),
        &mut entities,
    );
    if entities.is_empty() {
        return Err(
            "the block definition has no solved entities; expansion is not supported yet".into(),
        );
    }
    let placed: BTreeMap<&str, &Value> = sketches
        .entities
        .get(source)
        .into_iter()
        .flatten()
        .filter(|e| {
            e.pointer("/definition/value/form/kind")
                .and_then(Value::as_str)
                == Some("instanced")
                && e.pointer("/definition/value/form/value/instance")
                    .and_then(Value::as_str)
                    == Some(id)
        })
        .filter_map(|e| Some((e.pointer("/definition/value/form/value/of")?.as_str()?, *e)))
        .collect();
    let mut names = BTreeMap::new();
    for entity in &entities {
        let old = text(entity, "id").ok_or("a block member has no id")?;
        let new = placed
            .get(old)
            .and_then(|e| text(e, "id"))
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{id}/{}:{old}", old.len()));
        names.insert(old.to_owned(), new);
    }
    // Axis relations remain exact at quarter turns. Other rotations need an
    // explicit reference direction, which this projection does not yet emit.
    for constraint in &mut constraints {
        if let Some(definition) = constraint
            .get_mut("definition")
            .and_then(Value::as_object_mut)
        {
            let relation = definition
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            if matches!(
                relation.as_str(),
                "horizontal" | "vertical" | "horizontal_distance" | "vertical_distance"
            ) {
                let (sin, cos) = angle.sin_cos();
                if sin.abs() < 1e-12
                    && (cos > 0.0 || matches!(relation.as_str(), "horizontal" | "vertical"))
                {
                    // Preserve the source sketch axis.
                } else if cos.abs() < 1e-12
                    && matches!(relation.as_str(), "horizontal" | "vertical")
                {
                    definition.insert(
                        "kind".into(),
                        json!(if relation == "horizontal" {
                            "vertical"
                        } else {
                            "horizontal"
                        }),
                    );
                } else {
                    return Err("the block's rotated axis constraint is not supported yet".into());
                }
            }
        }
    }
    // Only relations independent of sketch axes and scale can be copied unchanged.
    // Refuse rather than silently dropping a dimension or rotating an axis constraint.
    for constraint in &constraints {
        let definition = constraint.get("definition").unwrap_or(&Value::Null);
        if !matches!(
            kind(definition),
            Some(
                "horizontal"
                    | "vertical"
                    | "coincident_loci"
                    | "parallel"
                    | "perpendicular"
                    | "concentric"
                    | "collinear"
                    | "tangent"
                    | "tangent_loci"
                    | "curvature"
                    | "equal"
                    | "angle"
                    | "fixed"
                    | "disabled"
            )
        ) {
            if scale == 1.0
                && matches!(
                    kind(definition),
                    Some(
                        "distance"
                            | "distance_loci"
                            | "horizontal_distance"
                            | "vertical_distance"
                            | "radius"
                            | "diameter"
                            | "angle"
                    )
                )
            {
                continue;
            }
            return Err(format!(
                "the block's {} constraint under placement is not supported yet",
                kind(definition).unwrap_or("unresolved")
            ));
        }
    }
    for entity in &mut entities {
        let cached = text(entity, "id").and_then(|old| placed.get(old)).copied();
        let geometry = entity
            .get_mut("geometry")
            .ok_or("a block member has no geometry")?;
        if let Some(cached) = cached {
            let row =
                entity_row(cached, source)?.ok_or("an instanced member has no solved geometry")?;
            *geometry = row
                .get("geometry")
                .ok_or("an instanced member has no geometry")?
                .clone();
        } else {
            transform(geometry, angle, scale, tx, ty)?;
        }
        rebind(entity, &names);
        if let Some(object) = entity.as_object_mut() {
            object.insert("sketch".into(), json!(host));
            if instance.get("construction").and_then(Value::as_bool) == Some(true) {
                object.insert("construction".into(), json!(true));
            }
        }
    }
    for constraint in &mut constraints {
        let cid = text(constraint, "id")
            .ok_or("a block constraint has no id")?
            .to_owned();
        rebind(constraint, &names);
        if let Some(object) = constraint.as_object_mut() {
            object.insert("id".into(), json!(format!("{id}/{}:{cid}", cid.len())));
            object.insert("sketch".into(), json!(host));
        }
    }
    Ok((entities, constraints))
}

fn rebind(value: &mut Value, names: &BTreeMap<String, String>) {
    match value {
        Value::String(s) => {
            if let Some(new) = names.get(s) {
                *s = new.clone();
            }
        }
        Value::Array(a) => {
            for v in a {
                rebind(v, names);
            }
        }
        Value::Object(o) => {
            for v in o.values_mut() {
                rebind(v, names);
            }
        }
        _ => {}
    }
}

fn transform(geometry: &mut Value, angle: f64, scale: f64, tx: f64, ty: f64) -> Result<(), String> {
    let shape = kind(geometry).unwrap_or("").to_owned();
    if shape == "nurbs" {
        let rational = geometry
            .pointer("/curve/poles/kind")
            .and_then(Value::as_str)
            == Some("rational");
        let points = geometry
            .pointer_mut("/curve/poles/points")
            .and_then(Value::as_array_mut)
            .ok_or("the block spline has no poles")?;
        if points.len() > LIMIT {
            return Err("block spline exceeds 100000 poles".into());
        }
        for pole in points {
            let position = if rational {
                pole.get_mut("point")
                    .ok_or("a rational block pole has no position")?
            } else {
                pole
            };
            let mut point = json!({"kind":"point","position":position.clone()});
            transform(&mut point, angle, scale, tx, ty)?;
            *position = point
                .get("position")
                .ok_or("a transformed block pole has no position")?
                .clone();
        }
        return Ok(());
    }
    let points: &[&str] = match shape.as_str() {
        "point" => &["position"],
        "line" => &["start", "end"],
        "circle" | "arc" | "ellipse" | "hyperbola" => &["center"],
        "parabola" => &["vertex"],
        "reference_line" => &["origin"],
        _ => {
            return Err(format!(
                "the block's {shape} curve under placement is not supported yet"
            ))
        }
    };
    let object = geometry
        .as_object_mut()
        .ok_or("a block curve has no fields")?;
    let (sin, cos) = angle.sin_cos();
    for key in points {
        let p = object.get(*key).ok_or("a block curve has no point")?;
        let (u, v) = (scalar(p, "u")?, scalar(p, "v")?);
        let (u, v) = (
            scale * (cos * u - sin * v) + tx,
            scale * (sin * u + cos * v) + ty,
        );
        if !u.is_finite() || !v.is_finite() {
            return Err("block placement exceeds finite coordinates".into());
        }
        object.insert((*key).into(), json!({"u":u,"v":v}));
    }
    for key in ["radius", "major_radius", "minor_radius", "focal_length"] {
        if let Some(v) = object.get(key).and_then(Value::as_f64) {
            let value = v * scale;
            if !value.is_finite() {
                return Err("block placement exceeds finite curve size".into());
            }
            object.insert(key.into(), json!(value));
        }
    }
    for key in ["start_angle", "end_angle", "major_angle", "axis_angle"] {
        if let Some(v) = object.get(key).and_then(Value::as_f64) {
            let value = v + angle;
            if !value.is_finite() {
                return Err("block placement exceeds finite angles".into());
            }
            object.insert(key.into(), json!(value));
        }
    }
    if let Some(p) = object.get("direction") {
        let (u, v) = (scalar(p, "u")?, scalar(p, "v")?);
        object.insert("direction".into(), json!({"u":cos*u-sin*v,"v":sin*u+cos*v}));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn design() -> Value {
        json!({"sketches":[{"id":"host"},{"id":"block","plane":{"kind":"block"}}],
            "sketch_entities":[
                {"id":"instance","sketch":"host","construction":false,"definition":{"kind":"defined","value":{
                    "form":{"kind":"block_instance","value":{"block":"block","angle":{"kind":"literal","value":std::f64::consts::FRAC_PI_2},"scale":{"kind":"literal","value":2.0}}}}}},
                {"id":"insertion","sketch":"host","construction":true,"roles":[{"of":"instance","role":{"kind":"insertion"}}],
                    "definition":{"kind":"free","value":{"kind":"point","value":{"u":10.0,"v":20.0}}}},
                {"id":"a","sketch":"block","construction":false,"definition":{"kind":"free","value":{"kind":"circle","value":{"center":{"u":1.0,"v":0.0},"radius":3.0}}}},
                {"id":"b","sketch":"block","construction":true,"definition":{"kind":"free","value":{"kind":"circle","value":{"center":{"u":1.0,"v":0.0},"radius":1.0}}}}
            ],"sketch_constraints":[{"id":"relation","sketch":"block","relation":{"kind":"concentric","value":{
                "a":{"kind":"entity","value":"a"},"b":{"kind":"entity","value":"b"}}}}]})
    }

    #[test]
    fn rotated_scaled_block_keeps_geometry_and_internal_constraint() {
        let design = design();
        let sketches = Sketches::new(&design);
        let (sketch, entities, _) = sketches.build("host").unwrap();
        assert_eq!(entities.len(), 3);
        assert_eq!(
            entities[0]["geometry"]["center"],
            json!({"u":10.0,"v":22.0})
        );
        assert_eq!(entities[0]["geometry"]["radius"], 6.0);
        assert_eq!(entities[1]["construction"], true);
        assert!(sketch["block_expansion_note"]
            .as_str()
            .unwrap()
            .contains("expanded"));
        let constraints = super::super::constraints(&design, &[sketch]);
        assert_eq!(constraints.len(), 1);
        assert_eq!(constraints[0]["definition"]["first"], entities[0]["id"]);
        assert_eq!(constraints[0]["definition"]["second"], entities[1]["id"]);
    }

    #[test]
    fn a_block_that_holds_a_text_is_refused_instead_of_leaving_the_text_unmoved() {
        let mut design = design();
        design["sketch_entities"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"words","sketch":"block","construction":false,
                "definition":{"kind":"defined","value":{"form":{"kind":"text","value":{}}}}}));
        assert!(Sketches::new(&design)
            .build("host")
            .unwrap_err()
            .contains("holds a sketch text"));
    }

    #[test]
    fn missing_definition_and_unread_placement_name_the_gap() {
        let mut design = design();
        design["sketch_entities"][0]["definition"]["value"]["form"]["value"]["block"] =
            json!("missing");
        assert!(Sketches::new(&design)
            .build("host")
            .unwrap_err()
            .contains("definition is missing"));
        design["sketch_entities"][0]["definition"]["value"]["form"]["value"]["block"] =
            json!("block");
        design["sketch_entities"][0]["definition"]["value"]["form"]["value"]
            .as_object_mut()
            .unwrap()
            .remove("angle");
        assert!(Sketches::new(&design)
            .build("host")
            .unwrap_err()
            .contains("rotation is not stated"));
    }

    #[test]
    fn placed_members_keep_their_existing_ids_without_duplicate_geometry() {
        let mut design = design();
        design["sketch_entities"].as_array_mut().unwrap().push(json!({"id":"placed-a","sketch":"host","construction":false,
            "definition":{"kind":"defined","value":{"form":{"kind":"instanced","value":{"instance":"instance","of":"a"}},
            "solved":{"kind":"circle","value":{"center":{"u":10.0,"v":22.0},"radius":6.0}}}}}));
        let (_, entities, _) = Sketches::new(&design).build("host").unwrap();
        assert_eq!(entities.len(), 3);
        assert_eq!(entities[0]["id"], "placed-a");
        let constraints = super::super::constraints(&design, &[json!({"id":"host"})]);
        assert_eq!(constraints[0]["definition"]["first"], "placed-a");
    }

    #[test]
    fn arc_placement_preserves_angular_travel() {
        let mut arc = json!({"kind":"arc","center":{"u":1.0,"v":2.0},"radius":4.0,"start_angle":0.2,"end_angle":-0.3});
        transform(&mut arc, 0.5, 2.0, 3.0, 4.0).unwrap();
        assert_eq!(arc["radius"], 8.0);
        assert!(
            (arc["end_angle"].as_f64().unwrap() - arc["start_angle"].as_f64().unwrap() + 0.5).abs()
                < 1e-12
        );
    }

    #[test]
    fn schema_retains_block_placement_fields() {
        use cadmpeg_ir::design::ops::sketch::BlockInstance;
        let value = json!({"block":"test:design:sketch#1","angle":{"kind":"literal","value":0.4},"scale":{"kind":"literal","value":2.0}});
        let typed: BlockInstance = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(typed).unwrap(), value);
    }
}

#[cfg(test)]
mod nesting_tests {
    use super::*;

    #[test]
    fn nesting_limit_refuses_without_recursing_further() {
        let design = json!({});
        let sketches = Sketches::new(&design);
        assert!(expand(&sketches, &design, &json!({}), "host", 32)
            .unwrap_err()
            .contains("32 levels"));
    }

    #[test]
    fn spline_weights_and_knots_survive_uniform_placement() {
        let mut curve = json!({"kind":"nurbs","curve":{"knots":[0.0,1.0],"poles":{"kind":"rational","points":[
            {"point":{"u":1.0,"v":2.0},"weight":0.5}]}}});
        transform(&mut curve, 0.0, 2.0, 10.0, 20.0).unwrap();
        assert_eq!(
            curve["curve"]["poles"]["points"][0]["point"],
            json!({"u":12.0,"v":24.0})
        );
        assert_eq!(curve["curve"]["poles"]["points"][0]["weight"], 0.5);
        assert_eq!(curve["curve"]["knots"], json!([0.0, 1.0]));
    }
}
