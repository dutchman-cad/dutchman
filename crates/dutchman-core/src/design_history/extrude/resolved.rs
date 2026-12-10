//! Resolve only neutral operands in their authoring position.
use super::super::json::{vector, xyz};
use super::*;
use crate::input_edges::stored_bodies::{self, BodyRequest};

pub(super) struct Context<'a> {
    pub state: &'a State,
    pub normal: [f64; 3],
    pub side: f64,
    pub datums: &'a BTreeMap<&'a str, &'a super::super::datum::Datum>,
    pub positions: &'a BTreeMap<&'a str, usize>,
    pub consumer: usize,
    pub names: BTreeMap<String, Vec<Value>>,
    pub body_faces: BTreeMap<String, Vec<String>>,
}
impl<'a> Context<'a> {
    #[cfg(test)]
    pub fn test(state: &'a State) -> Self {
        static DATUMS: BTreeMap<&str, &super::super::datum::Datum> = BTreeMap::new();
        static POSITIONS: BTreeMap<&str, usize> = BTreeMap::new();
        Self {
            state,
            normal: [0., 0., 1.],
            side: 1.,
            datums: &DATUMS,
            positions: &POSITIONS,
            consumer: 0,
            names: BTreeMap::new(),
            body_faces: BTreeMap::new(),
        }
    }
    fn construction(&self, construction: &Value, element: &str) -> Result<Value, String> {
        if construction
            .get("resolved_in")
            .and_then(Value::as_object)
            .is_some_and(|v| !v.is_empty())
        {
            return Err("extrude construction configurations are not supported yet".into());
        }
        for input in construction
            .get("inputs")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let reference = input
                .get("reference")
                .ok_or("extrude construction reference is unresolved")?;
            if kind(reference) == Some("built") {
                // The enclosing feature was bounded to 64 JSON levels before
                // this walk, including nested construction inputs.
                let built = payload(reference);
                self.construction(
                    built,
                    kind(built).ok_or("nested construction kind is unresolved")?,
                )?;
                continue;
            }
            if kind(reference) != Some("picks") {
                return Err("extrude construction reference is unresolved".into());
            }
            for pick in named(payload(reference))? {
                let target = pick
                    .get("target")
                    .ok_or("construction target is unresolved")?;
                if matches!(kind(target), Some("feature" | "datum")) {
                    let id = if kind(target) == Some("datum") {
                        payload(target).get("feature")
                    } else {
                        Some(payload(target))
                    }
                    .and_then(Value::as_str)
                    .ok_or("datum identity is missing")?;
                    if !self
                        .positions
                        .get(id)
                        .is_some_and(|position| *position < self.consumer)
                    {
                        return Err("extrude datum is not available at its input position".into());
                    }
                    let datum = self.datums.get(id).ok_or("extrude datum is unresolved")?;
                    if datum.resolved.is_empty() {
                        return Err("extrude datum is unresolved".into());
                    }
                } else if matches!(kind(target), Some("entity" | "native")) {
                    selected(payload(reference), self.state, &self.names)?;
                } else {
                    return Err("extrude construction input is not supported yet".into());
                }
            }
        }
        if let Some(value) = construction.get("resolved").filter(|v| !v.is_null()) {
            return Ok(value.clone());
        }
        if construction
            .get("after")
            .and_then(Value::as_array)
            .is_some_and(|v| !v.is_empty())
        {
            return Err("extrude construction steps need a resolved value".into());
        }
        Err(format!("extrude {element} construction is unresolved; its constraints need a stored resolved value"))
    }
    fn opposite(&self) -> Self {
        Self {
            normal: self.normal.map(|v| -v),
            side: -self.side,
            state: self.state,
            datums: self.datums,
            positions: self.positions,
            consumer: self.consumer,
            names: self.names.clone(),
            body_faces: self.body_faces.clone(),
        }
    }
    fn plane(&self, construction: &Value) -> Result<Value, String> {
        let plane = self.construction(construction, "plane")?;
        Ok(
            json!({"origin":xyz(finite(plane.get("origin"))?),"normal":xyz(finite(plane.get("normal"))?),
            "u_axis":xyz(finite(plane.get("x_axis").or_else(||plane.get("u_axis")))?)}),
        )
    }
    fn face_ids(&self, selection: &Value) -> Result<Vec<String>, String> {
        let mut faces = std::collections::BTreeSet::new();
        for target in selected(selection, self.state, &self.names)?
            .as_array()
            .ok_or("extrude targets are missing")?
        {
            let id = payload(target)
                .as_str()
                .ok_or("extrude target has no identity")?;
            match kind(target) {
                Some("face") => {
                    faces.insert(id.to_owned());
                }
                Some("body") => {
                    let selected = self
                        .body_faces
                        .get(id)
                        .ok_or("extrude target body has no complete face set")?;
                    faces.extend(selected.iter().cloned());
                    if faces.len() > 64 {
                        return Err("extrude limit exceeds the face cap".into());
                    }
                }
                _ => return Err("extrude geometry limit requires faces or bodies".into()),
            }
        }
        if faces.is_empty() || faces.len() > 64 {
            return Err("extrude limit has no bounded face set".into());
        }
        Ok(faces.into_iter().collect())
    }
}
fn finite(value: Option<&Value>) -> Result<[f64; 3], String> {
    vector(value.ok_or("extrude construction vector is missing")?)
        .filter(|v| v.iter().all(|v| v.is_finite()))
        .ok_or_else(|| "extrude construction vector is unresolved".into())
}
pub(super) fn body_faces(state: &State) -> Result<BTreeMap<String, Vec<String>>, String> {
    let mut index: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for face in state
        .records
        .get("faces")
        .into_iter()
        .flat_map(|rows| rows.values())
    {
        let shell = record(
            state,
            "shells",
            text(face, "shell").ok_or("extrude face has no shell")?,
        )?;
        let region = record(
            state,
            "regions",
            text(shell, "region").ok_or("extrude shell has no region")?,
        )?;
        let body = record(
            state,
            "bodies",
            text(region, "body").ok_or("extrude region has no body")?,
        )?;
        if [face, shell, region, body]
            .iter()
            .any(|row| row.get("unstated").is_some())
        {
            return Err("extrude target topology is not completely stated".into());
        }
        index
            .entry(text(body, "id").ok_or("extrude body has no id")?.into())
            .or_default()
            .push(text(face, "id").ok_or("extrude face has no id")?.into());
    }
    Ok(index)
}
fn record<'a>(state: &'a State, arena: &str, id: &str) -> Result<&'a Value, String> {
    state
        .records
        .get(arena)
        .and_then(|rows| rows.get(id))
        .ok_or_else(|| format!("extrude input {arena} record {id} is missing"))
}
fn flag(value: Option<&Value>) -> Result<bool, String> {
    value
        .map(|v| {
            literal(v)
                .and_then(Value::as_bool)
                .ok_or_else(|| "extrude flag is unresolved".into())
        })
        .transpose()
        .map(|v| v.unwrap_or(false))
}
pub(super) fn termination(limit: &Value, context: &Context<'_>) -> Result<Value, String> {
    let value = payload(limit);
    match kind(limit) {
        Some("amount") => Ok(json!({"kind":"blind","length":number(value)?})),
        Some("through_all") => Ok(json!({"kind":"through_all"})),
        Some("next") => Ok(json!({"kind":"through_next"})),
        Some("last") => Ok(json!({"kind":"to_last"})),
        Some("to_plane") => Ok(
            json!({"kind":"to_plane","plane":context.plane(value)?,"native":"design plane","source":"work_plane"}),
        ),
        Some("to_point") => {
            let point = context.construction(value, "points")?;
            let mut vertex = false;
            for input in value
                .get("inputs")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(reference) = input
                    .get("reference")
                    .filter(|reference| kind(reference) == Some("picks"))
                else {
                    continue;
                };
                let selection = payload(reference);
                if named(selection)?.iter().all(|pick| {
                    matches!(pick.get("target").and_then(kind), Some("entity" | "native"))
                }) {
                    vertex |= selected(selection, context.state, &context.names)?
                        .as_array()
                        .is_some_and(|entities| {
                            entities.iter().any(|entity| kind(entity) == Some("vertex"))
                        });
                }
            }
            if vertex {
                // The legacy mapper has no resolved vertex-position operand.
                // Retain the selection in the source envelope and preserve its
                // existing to-vertex refusal instead of inventing a plane end.
                return Ok(json!({"kind":"to_vertex","vertex":{"kind":"unresolved"}}));
            }
            Ok(
                json!({"kind":"to_plane","plane":point_plane(finite(Some(&point))?,context.normal),"native":"design point","source":"work_point"}),
            )
        }
        Some("to_geometry") => {
            if flag(value.get("extend"))? || flag(value.get("far"))? {
                return Err("extended or far-side extrude geometry limits have no matching mapper operand yet".into());
            }
            let faces = context.face_ids(
                value
                    .get("target")
                    .ok_or("extrude limit target is unresolved")?,
            )?;
            let selection = json!({"kind":"faces","value":faces});
            if let Some(offset) = value.get("offset") {
                if faces.len() != 1 {
                    return Err("offset extrude limit needs exactly one face".into());
                }
                let distance = number(payload(offset))?;
                let offset = match kind(offset) {
                    Some("translated") => distance * context.side,
                    Some("distance") => {
                        let face = record(
                            context.state,
                            "faces",
                            faces.first().ok_or("extrude face is missing")?,
                        )?;
                        let surface = record(
                            context.state,
                            "surfaces",
                            text(face, "surface").ok_or("extrude limit surface is missing")?,
                        )?;
                        let normal = finite(surface.pointer("/geometry/value/normal"))?;
                        let dot: f64 = normal.iter().zip(context.normal).map(|(a, b)| a * b).sum();
                        if (dot.abs() - 1.).abs() > 1e-9 {
                            return Err(
                                "normal offset on a slanted extrude limit is not representable yet"
                                    .into(),
                            );
                        }
                        let sense = match text(face, "sense") {
                            Some("forward") => 1.,
                            Some("reversed") => -1.,
                            _ => return Err("extrude face normal sense is unresolved".into()),
                        };
                        distance * dot * sense
                    }
                    _ => return Err("angular extrude limit offsets are not supported yet".into()),
                };
                Ok(json!({"kind":"to_face","face":selection,"offset":offset}))
            } else {
                Ok(json!({"kind":"to_shape","target":selection}))
            }
        }
        Some(other) => Err(format!("an extrude {other} limit is not supported yet")),
        None => Err("extrude limit is unresolved".into()),
    }
}
fn point_plane(point: [f64; 3], normal: [f64; 3]) -> Value {
    let [x, y, z] = normal;
    let axis = if x.abs() < 0.9 {
        [1., 0., 0.]
    } else {
        [0., 1., 0.]
    };
    let [a, b, c] = axis;
    json!({"origin":xyz(point),"normal":xyz(normal),"u_axis":xyz([y*c-z*b,z*a-x*c,x*b-y*a])})
}
fn span(span: &Value, context: &Context<'_>) -> Result<(Value, bool), String> {
    if let Ok(extent) = super::super::extent::extrude(span) {
        return Ok(extent);
    }
    if kind(span) != Some("between") {
        return Err("extrude span is unresolved".into());
    }
    let start = span.get("start").ok_or("extrude start limit is missing")?;
    let end = span.get("end").ok_or("extrude end limit is missing")?;
    if kind(start) == Some("at_origin") {
        return Ok((
            json!({"kind":"one_sided","side":{"termination":termination(end,context)?}}),
            false,
        ));
    }
    if kind(end) == Some("at_origin") {
        return Ok((
            json!({"kind":"one_sided","side":{"termination":termination(start,&context.opposite())?}}),
            true,
        ));
    }
    Ok((
        json!({"kind":"two_sided","first":{"termination":termination(end,context)?},"second":{"termination":termination(start,&context.opposite())?}}),
        false,
    ))
}
pub(super) fn operands(
    operation: &Value,
    sketch: &str,
    context: &Context<'_>,
) -> Result<Value, String> {
    super::super::ops::refuse_stated(
        operation,
        &[
            "profile",
            "direction",
            "origin",
            "span",
            "output",
            "draft",
            "native_options",
            "source_settings",
        ],
        &[],
    )?;
    for key in ["native_options", "source_settings"] {
        if operation
            .get(key)
            .is_some_and(|v| !v.is_null() && v.as_object().is_none_or(|v| !v.is_empty()))
        {
            return Err(format!("extrude {key} is not supported yet"));
        }
    }
    let direction = operation
        .get("direction")
        .ok_or("extrude direction is unresolved")?;
    let mut reversed = false;
    let mut row = json!({"profile":{"kind":"planar","value":{"kind":"sketch","value":sketch}}});
    let fields = row.as_object_mut().ok_or("extrude row is missing")?;
    let explicit = match kind(direction) {
        Some("profile_normal") => {
            reversed = flag(direction.get("reversed"))?;
            None
        }
        Some("along") => {
            let resolved = context.construction(
                direction
                    .get("direction")
                    .ok_or("extrude direction is unresolved")?,
                "axis",
            )?;
            let vector = finite(resolved.get("direction").or(Some(&resolved)))?;
            if let Some(value) = direction.get("lengths_along_normal") {
                fields.insert(
                    "length_along_profile_normal".into(),
                    json!(flag(Some(value))?),
                );
            }
            Some(vector)
        }
        _ => return Err("extrude direction is unresolved".into()),
    };
    let sweep = explicit.unwrap_or_else(|| {
        if reversed {
            context.normal.map(|v| -v)
        } else {
            context.normal
        }
    });
    let projection: f64 = sweep.iter().zip(context.normal).map(|(a, b)| a * b).sum();
    let origin = operation
        .get("origin")
        .ok_or("extrude origin is unresolved")?;
    let start = match kind(origin) {
        Some("profile_plane") => json!({"kind":"profile_plane"}),
        Some("offset") => {
            json!({"kind":"offset_profile_plane","offset":number(payload(origin))? * projection})
        }
        Some("plane") => {
            json!({"kind":"from_plane","plane":context.plane(payload(origin))?,"native":"design plane","source":"work_plane"})
        }
        Some("point") => {
            json!({"kind":"from_plane","plane":point_plane(finite(Some(&context.construction(payload(origin),"points")?))?,context.normal),"native":"design point","source":"work_point"})
        }
        Some("faces") => {
            let faces = context.face_ids(
                origin
                    .pointer("/value/faces")
                    .ok_or("extrude start faces are missing")?,
            )?;
            if faces.len() != 1 {
                return Err("extrude start needs exactly one face".into());
            }
            let mut start = json!({"kind":"from_face","face":{"kind":"faces","value":faces}});
            if let Some(offset) = origin.pointer("/value/offset") {
                start
                    .as_object_mut()
                    .ok_or("extrude start is missing")?
                    .insert("offset".into(), json!(number(offset)?));
            }
            start
        }
        _ => return Err("extrude origin is unresolved".into()),
    };
    fields.insert("start".into(), start);
    let sweep_context = Context {
        normal: sweep,
        side: 1.,
        state: context.state,
        datums: context.datums,
        positions: context.positions,
        consumer: context.consumer,
        names: context.names.clone(),
        body_faces: context.body_faces.clone(),
    };
    let (mut extent, against) = span(
        operation.get("span").ok_or("extrude span is unresolved")?,
        &sweep_context,
    )?;
    reversed ^= against;
    let direction = if let Some(vector) = explicit {
        json!({"kind":"explicit","vector":xyz(if against {vector.map(|v|-v)} else {vector})})
    } else {
        json!({"kind":if reversed {"reversed_profile_normal"} else {"profile_normal"}})
    };
    fields.insert("direction".into(), direction);
    if let Some(draft) = operation.get("draft") {
        if draft
            .get("neutral")
            .is_some_and(|v| v.as_str() != Some("origin"))
        {
            return Err("extrude draft neutral plane is not supported yet".into());
        }
        if let Some(holes) = draft.get("holes") {
            let taper = match kind(holes) {
                Some("with_region") => "opposite",
                Some("with_outer") => "same_as_outer",
                _ => return Err("extrude hole draft is unresolved".into()),
            };
            fields.insert("inner_wire_taper".into(), json!(taper));
        }
        let symmetric = kind(&extent) == Some("symmetric");
        for (key, side) in [
            (
                "end",
                if kind(&extent) == Some("two_sided") {
                    "first"
                } else {
                    "side"
                },
            ),
            ("start", "second"),
        ] {
            if let Some(angle) = draft.get(key) {
                if symmetric && key == "start" {
                    return Err("symmetric extrude has a separate start draft".into());
                }
                extent
                    .get_mut(side)
                    .and_then(Value::as_object_mut)
                    .ok_or("extrude draft side is missing")?
                    .insert("draft".into(), json!(number(angle)?));
            }
        }
    }
    fields.insert("extent".into(), extent);
    let output = operation
        .get("output")
        .ok_or("extrude output is unresolved")?;
    let boolean = output
        .get("boolean")
        .ok_or("extrude boolean is unresolved")?;
    let op = match kind(boolean) {
        Some("new_body") => "new_body",
        Some("apply") => boolean
            .get("op")
            .and_then(kind)
            .filter(|op| matches!(*op, "join" | "cut" | "intersect"))
            .ok_or("extrude boolean is unresolved")?,
        _ => return Err("extrude boolean is unresolved".into()),
    };
    fields.insert("op".into(), json!(op));
    match output.get("body").and_then(kind) {
        Some("solid") => {
            fields.insert("solid".into(), json!(true));
        }
        Some("sheet") => {
            fields.insert("solid".into(), json!(false));
        }
        Some("thin") => {
            let body = output.get("body").ok_or("extrude body is missing")?;
            // The legacy mapper reads the typed wall from the retained feature's
            // design definition. Validate every thickness operand here as well.
            thickness(
                body.get("thickness")
                    .ok_or("extrude thickness is missing")?,
            )?;
            if body.get("ends").is_some() || body.get("corner_round").is_some() {
                return Err("thin-wall end and corner treatments are not supported yet".into());
            }
            fields.insert("solid".into(), json!(true));
        }
        _ => return Err("extrude body form is unresolved".into()),
    }
    Ok(json!({"kind":"extrude","value":row}))
}
fn thickness(thickness: &Value) -> Result<(), String> {
    let positive = |value: &Value, zero: bool| -> Result<(), String> {
        let v = number(value)?;
        if v < 0. || (!zero && v == 0.) {
            return Err("thin-wall thickness is not positive".into());
        }
        Ok(())
    };
    match kind(thickness) {
        Some("symmetric") => positive(payload(thickness), false),
        Some("one_side") => {
            if !matches!(
                thickness
                    .pointer("/value/side/kind")
                    .and_then(Value::as_str),
                Some("inside" | "outside")
            ) {
                return Err("directional left/right thin walls are not supported yet".into());
            }
            positive(
                thickness
                    .pointer("/value/value")
                    .ok_or("thin-wall thickness is unresolved")?,
                false,
            )
        }
        Some("offsets") => {
            positive(
                thickness
                    .pointer("/value/inside")
                    .ok_or("inside thickness is unresolved")?,
                true,
            )?;
            positive(
                thickness
                    .pointer("/value/outside")
                    .ok_or("outside thickness is unresolved")?,
                true,
            )
        }
        _ => Err("thin-wall thickness is unresolved".into()),
    }
}
pub(super) fn bodies(
    view: &ReadView,
    scope: &str,
    feature: &str,
    operation: &Value,
    context: &Context<'_>,
) -> Result<Vec<Value>, String> {
    let Some(selection) = operation.pointer("/output/boolean/targets") else {
        return Ok(vec![]);
    };
    if kind(selection) == Some("all") {
        return Ok(vec![]);
    }
    if kind(selection) != Some("selected") {
        return Err("extrude Boolean targets are unresolved".into());
    }
    let targets = selected(selection, context.state, &context.names)?;
    let ids = targets
        .as_array()
        .ok_or("extrude target bodies are missing")?
        .iter()
        .map(|target| {
            if kind(target) != Some("body") {
                return Err("extrude Boolean target is not a body".into());
            }
            payload(target)
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| "extrude target identity is missing".into())
        })
        .collect::<Result<Vec<_>, String>>()?;
    // Slice 9 validates the complete nest at the INPUT position, not the
    // operation's result or a current body with the same persistent ID.
    let read = stored_bodies::read(
        view,
        scope,
        None,
        &[BodyRequest {
            state: Request {
                feature: feature.into(),
                input: position(feature, "before"),
                result: position(feature, "before"),
            },
            bodies: ids,
            aliases: BTreeMap::new(),
        }],
        Vec::new,
    );
    if read.source != Source::Design {
        return Err(format!("extrude target bodies: {:?}", read.fallback));
    }
    Ok(read
        .rows
        .into_iter()
        .map(|row| json!({"id":row.state_of,"body":row.body,"topology":row.topology}))
        .collect())
}

/// Index the composed NameTable once per input position. Cached `resolved`
/// identities and structured names are alternative proofs of the same pick.
pub(super) fn name_index(state: &State) -> Result<BTreeMap<String, Vec<Value>>, String> {
    let mut index: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut budget = 1_000_000;
    for (entity, entry) in state
        .maps
        .get("names")
        .into_iter()
        .flat_map(|rows| rows.iter())
    {
        bounded(entry, 0, &mut budget)?;
        if let Some(name) = entry.get("name") {
            let key = serde_json::to_string(name).map_err(|e| e.to_string())?;
            let entity = serde_json::from_str(entity)
                .map_err(|e| format!("extrude state name has no readable entity: {e}"))?;
            index.entry(key).or_default().push(entity);
        }
    }
    Ok(index)
}
pub(super) fn selected(
    selection: &Value,
    state: &State,
    names: &BTreeMap<String, Vec<Value>>,
) -> Result<Value, String> {
    let mut rows = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for pick in named(selection)? {
        if !pick.as_object().is_some_and(|fields| {
            fields
                .keys()
                .all(|key| matches!(key.as_str(), "target" | "resolved" | "native" | "witness"))
        }) {
            return Err("qualified extrude target picks are not supported yet".into());
        }
        let target = pick.get("target").ok_or("extrude target is missing")?;
        if !matches!(kind(target), Some("entity" | "native")) {
            return Err("extrude target is not a geometric entity".into());
        }
        let key = serde_json::to_string(payload(target)).map_err(|e| e.to_string())?;
        let named = names.get(&key);
        let entities = pick
            .get("resolved")
            .and_then(Value::as_array)
            .or(named)
            .filter(|v| !v.is_empty() && v.len() <= 10_000)
            .ok_or("extrude structured target has no resolved input identity")?;
        if let Some(named) = named {
            if named != entities {
                return Err("extrude cached target disagrees with its input state name".into());
            }
        }
        for target in entities {
            let arena = match kind(target) {
                Some("body") => "bodies",
                Some("face") => "faces",
                Some("vertex") => "vertices",
                _ => return Err("this extrude target entity is not supported yet".into()),
            };
            let id = payload(target)
                .as_str()
                .ok_or("extrude target identity is unresolved")?;
            if !seen.insert((arena, id)) {
                return Err("an extrude target is repeated".into());
            }
            if !state
                .records
                .get(arena)
                .is_some_and(|records| records.contains_key(id))
            {
                return Err(format!(
                    "extrude limit target {id} is absent from its input evaluation"
                ));
            }
            if rows.len() >= 10_000 {
                return Err("extrude target identities exceed the count cap".into());
            }
            rows.push(target.clone());
        }
    }
    Ok(json!(rows))
}

/// Extrude constructions contain selections inside inputs inside limits; the
/// sketch curve's 16-level budget is too shallow for those valid operands.
/// Keep a separate depth cap and share the value budget over the entire scope.
pub(super) fn bounded(value: &Value, depth: usize, remaining: &mut usize) -> Result<(), String> {
    *remaining = remaining
        .checked_sub(1)
        .ok_or("extrude data has too many values")?;
    if depth > 64 {
        return Err("extrude data exceeds the depth cap".into());
    }
    match value {
        Value::Array(rows) => {
            for row in rows {
                bounded(row, depth + 1, remaining)?;
            }
        }
        Value::Object(rows) => {
            for row in rows.values() {
                bounded(row, depth + 1, remaining)?;
            }
        }
        _ => {}
    }
    Ok(())
}
