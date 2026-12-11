//! Recover physical faces when topology disambiguation includes construction witnesses.
//! Only non-construction curves enter the embedded graph or the emitted boundaries.
use super::*;

const REFUSED: &str = "the sketch-region topology does not identify one closed non-construction region; this selection is not supported yet";

pub(super) fn needed(
    faces: &[(&Value, Value)],
    model: &History,
    budget: &mut Budget,
) -> Mapping<bool> {
    for (_, face) in faces {
        let native = operation(face, ".imprint")?;
        for data in rows(face, "disambiguationData")? {
            for boundary in rows(data, "entities")? {
                let edge = boundary.as_array().and_then(|a| a.first()).ok_or(REFUSED)?;
                let source = edge.get("derivedFrom").ok_or(REFUSED)?;
                let key = id(
                    "entity",
                    &format!("{native}/{}", text(source, "sketchEntityId")?),
                );
                budget.work(model.sketch_entities.len())?;
                if model.sketch_entities.iter().any(|e| {
                    e.id().as_str() == key
                        && e.get("construction").and_then(Value::as_bool) == Some(true)
                }) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

pub(super) fn profile(
    faces: &[(&Value, Value)],
    model: &History,
    inputs: &topology::Inputs<'_>,
    recovery: &mut Recovery,
) -> Mapping<Value> {
    let (_, first) = faces.first().ok_or(REFUSED)?;
    let native = operation(first, ".imprint")?;
    let sketch = id("sketch", native);
    recovery.budget.work(model.sketches.len())?;
    if !model.sketches.iter().any(|s| s.id().as_str() == sketch) {
        return Err("the selected sketch has no resolved geometry and plane".into());
    }
    let loops = physical_faces(&sketch, model, &mut recovery.budget)?;
    let mut picks = BTreeMap::new();
    let mut selected = BTreeSet::new();
    for (pick, face) in faces {
        recovery.budget.work(1)?;
        let pick = pick.as_str().filter(|s| !s.is_empty()).ok_or(REFUSED)?;
        kind(face, "FACE", "IMPRINT")?;
        if operation(face, ".imprint")? != native {
            return Err("regions from multiple sketches are not supported yet".into());
        }
        let witnesses = witnesses(face, native, model, inputs, &mut recovery.budget)?;
        if witnesses.is_empty() {
            return Err("a sketch-region boundary selects construction geometry without a physical boundary witness; a bounded non-construction region cannot be identified".into());
        }
        let mut candidates = Vec::new();
        for (index, rings) in loops.iter().enumerate() {
            let mut matches = true;
            for witness in &witnesses {
                let found = match witness {
                    Witness::Point(point) => contains_point(rings, *point, &mut recovery.budget)?,
                    Witness::Curve(witness) => {
                        let mut found = false;
                        for (edge, reversed) in rings.iter().flat_map(|ring| &ring.edges) {
                            recovery.budget.work(1)?;
                            if edge.id == witness.id
                                && witness.side == if *reversed { -1 } else { 1 }
                                && intervals_overlap(edge, witness)
                            {
                                found = true;
                                break;
                            }
                        }
                        found
                    }
                };
                matches &= found;
            }
            if matches {
                candidates.push(index);
            }
        }
        let index = match candidates.as_slice() {
            [index] => *index,
            [] => return Err("a sketch-region boundary selects construction geometry without a matching closed physical face; this selection is not supported yet".into()),
            _ => return Err(REFUSED.into()),
        };
        query::new_selection(
            picks.get(pick),
            &index,
            "the sketch-region selection repeats a deterministic id with different resolved boundaries",
        )?;
        picks.insert(pick, index);
        selected.insert(index);
    }
    let mut regions = Vec::new();
    for index in selected {
        let rings = loops.get(index).ok_or(REFUSED)?;
        let mut edges = Vec::new();
        for (edge, reverse) in rings.iter().flat_map(|ring| &ring.edges) {
            let mut edge = edge.clone();
            edge.side = if *reverse { -1 } else { 1 };
            recovery.budget.boundary(&edge)?;
            edges.push(edge);
        }
        recovery
            .budget
            .work(edges.len().checked_mul(edges.len()).ok_or(BUDGET_LOSS)?)?;
        regions.push(region(edges)?);
    }
    if regions.is_empty() {
        return Err(REFUSED.into());
    }
    Ok(json!({"kind":"sketch_regions","value":{"sketch":sketch,"regions":regions}}))
}

enum Witness {
    Curve(Edge),
    Point([f64; 2]),
}

fn contains_point(rings: &[Ring], point: [f64; 2], budget: &mut Budget) -> Mapping<bool> {
    let Some(outer) = rings.first() else {
        return Err(REFUSED.into());
    };
    for ring in rings {
        budget.work(ring.edges.len())?;
        for (edge, _) in &ring.edges {
            let tolerance = contact_tolerance(edge, edge)?;
            let on_boundary = if let Some(conic) = edge.conic()? {
                let normalized =
                    conic.normalize([point[0] - conic.center[0], point[1] - conic.center[1]]);
                (dot(normalized, normalized).sqrt() - 1.0).abs()
                    * conic.radii[0].min(conic.radii[1])
                    <= tolerance
                    && on_curve(edge, point)?
            } else {
                let delta = [edge.b[0] - edge.a[0], edge.b[1] - edge.a[1]];
                let length = dot(delta, delta);
                if length == 0.0 {
                    return Err(REFUSED.into());
                }
                let t = (dot([point[0] - edge.a[0], point[1] - edge.a[1]], delta) / length)
                    .clamp(0.0, 1.0);
                distance(point, [edge.a[0] + t * delta[0], edge.a[1] + t * delta[1]]) <= tolerance
            };
            if on_boundary {
                return Ok(false);
            }
        }
    }
    if !outer.contains(point)? {
        return Ok(false);
    }
    for hole in rings.iter().skip(1) {
        if hole.contains(point)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn intervals_overlap(a: &Edge, b: &Edge) -> bool {
    let tolerance = 64.0 * f64::EPSILON;
    if a.geometry.get("kind").and_then(Value::as_str) == Some("line") {
        return a.range[1].min(b.range[1]) - a.range[0].max(b.range[0]) > tolerance;
    }
    let tau = std::f64::consts::TAU;
    [-tau, 0.0, tau].iter().any(|shift| {
        a.range[1].min(b.range[1] + shift) - a.range[0].max(b.range[0] + shift) > tolerance * tau
    })
}

fn witnesses(
    face: &Value,
    native: &str,
    model: &History,
    inputs: &topology::Inputs<'_>,
    budget: &mut Budget,
) -> Mapping<Vec<Witness>> {
    let [data] = rows(face, "disambiguationData")? else {
        return Err(REFUSED.into());
    };
    if text(data, "disambiguationType")? != "TOPOLOGY" {
        return Err(REFUSED.into());
    }
    let mut result = Vec::new();
    for entry in rows(data, "entities")? {
        let [query, side] = entry.as_array().map(Vec::as_slice).ok_or(REFUSED)? else {
            return Err(REFUSED.into());
        };
        kind(query, "EDGE", "IMPRINT")?;
        if operation(query, ".imprint")? != native {
            return Err(REFUSED.into());
        }
        let source = query.get("derivedFrom").ok_or(REFUSED)?;
        kind(source, "EDGE", "SKETCH_ENTITY")?;
        if operation(source, ".wireOp")? != native {
            return Err(REFUSED.into());
        }
        let name = text(source, "sketchEntityId")?;
        let key = id("entity", &format!("{native}/{name}"));
        budget.work(model.sketch_entities.len())?;
        let entity = model
            .sketch_entities
            .iter()
            .find(|e| e.id().as_str() == key)
            .ok_or(REFUSED)?;
        if entity.get("construction").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        if entity.pointer("/geometry/kind").and_then(Value::as_str) == Some("circle")
            && entity.pointer("/geometry/radius").and_then(Value::as_f64) == Some(0.0)
        {
            if side.as_i64() != Some(-1) || query.get("disambiguationData").is_some() {
                return Err("a zero-radius sketch circle has no material interior; this region is not supported yet".into());
            }
            let center = entity.pointer("/geometry/center").ok_or(REFUSED)?;
            result.push(Witness::Point([
                super::super::number(center, "u")?,
                super::super::number(center, "v")?,
            ]));
            continue;
        }
        let mut entity = entity.clone();
        let mut edge = Edge::new(key.clone(), &entity)?;
        if query.get("disambiguationData").is_some() {
            match text(&edge.geometry, "kind")? {
                "line" => edge.trim_line(line_interval(query, native, name, &edge, model)?),
                "circle" => {
                    let range = circle_interval(query, native, name, model, inputs, budget)?;
                    let geometry = entity
                        .get_mut("geometry")
                        .and_then(Value::as_object_mut)
                        .ok_or(REFUSED)?;
                    geometry.insert("kind".into(), json!("arc"));
                    geometry.insert("start_angle".into(), json!(range[0]));
                    geometry.insert("end_angle".into(), json!(range[1]));
                    edge = Edge::new(key, &entity)?;
                }
                "ellipse" => {
                    let range = ellipse_interval(query, native, name, inputs)?;
                    entity
                        .get_mut("geometry")
                        .and_then(Value::as_object_mut)
                        .ok_or(REFUSED)?
                        .insert("bounds".into(), json!(range));
                    edge = Edge::new(key, &entity)?;
                }
                _ => return Err(REFUSED.into()),
            }
        }
        let clockwise = super::super::boolean_field(
            inputs
                .sketch_entity(native, name)?
                .get("geometry")
                .unwrap_or(&Value::Null),
            "clockwise",
        )?;
        edge.side = match side.as_i64() {
            Some(s @ (-1 | 1)) => s * if clockwise { -1 } else { 1 },
            _ => return Err(REFUSED.into()),
        };
        result.push(Witness::Curve(edge));
    }
    Ok(result)
}

fn point_at(edge: &Edge, parameter: f64) -> Mapping<[f64; 2]> {
    if let Some(conic) = edge.conic()? {
        let (c, s) = conic.vectors();
        Ok([
            conic.center[0] + c[0] * parameter.cos() + s[0] * parameter.sin(),
            conic.center[1] + c[1] * parameter.cos() + s[1] * parameter.sin(),
        ])
    } else {
        Ok([
            edge.a[0] + parameter * (edge.b[0] - edge.a[0]),
            edge.a[1] + parameter * (edge.b[1] - edge.a[1]),
        ])
    }
}
fn parameter_at(edge: &Edge, point: [f64; 2]) -> Mapping<f64> {
    if let Some(conic) = edge.conic()? {
        let [u, v] = conic.normalize([point[0] - conic.center[0], point[1] - conic.center[1]]);
        let value = edge.range[0] + (v.atan2(u) - edge.range[0]).rem_euclid(std::f64::consts::TAU);
        Ok(if (value - edge.range[1]).abs() < 1e-9 {
            edge.range[1]
        } else {
            value
        })
    } else {
        let d = [edge.b[0] - edge.a[0], edge.b[1] - edge.a[1]];
        let length = dot(d, d);
        if length == 0.0 {
            return Err(REFUSED.into());
        }
        Ok((dot([point[0] - edge.a[0], point[1] - edge.a[1]], d) / length).clamp(0.0, 1.0))
    }
}
fn ray(edge: &Edge, reversed: bool) -> Mapping<(u64, f64)> {
    let (direction, curvature) = if let Some(conic) = edge.conic()? {
        let angle = if reversed {
            edge.range[1]
        } else {
            edge.range[0]
        };
        let (c, s) = conic.vectors();
        let d = [
            -c[0] * angle.sin() + s[0] * angle.cos(),
            -c[1] * angle.sin() + s[1] * angle.cos(),
        ];
        let speed = d[0].hypot(d[1]);
        if speed == 0.0 {
            return Err(REFUSED.into());
        }
        (d, conic.radii[0] * conic.radii[1] / speed.powi(3))
    } else {
        ([edge.b[0] - edge.a[0], edge.b[1] - edge.a[1]], 0.0)
    };
    if !curvature.is_finite() || direction.iter().any(|n| !n.is_finite()) {
        return Err(REFUSED.into());
    }
    let sign = if reversed { -1.0 } else { 1.0 };
    let tau = std::f64::consts::TAU;
    let angle = (sign * direction[1])
        .atan2(sign * direction[0])
        .rem_euclid(tau);
    let bucket = if angle > tau - 1e-9 {
        0
    } else {
        (angle / 1e-9).round() as u64
    };
    Ok((bucket, sign * curvature))
}

fn physical_faces(sketch: &str, model: &History, budget: &mut Budget) -> Mapping<Vec<Vec<Ring>>> {
    let mut sources = Vec::new();
    budget.work(model.sketch_entities.len())?;
    for entity in &model.sketch_entities {
        if entity.get("sketch").and_then(Value::as_str) != Some(sketch)
            || entity.get("construction").and_then(Value::as_bool) == Some(true)
            || entity.pointer("/geometry/kind").and_then(Value::as_str) == Some("point")
        {
            continue;
        }
        if entity.pointer("/geometry/kind").and_then(Value::as_str) == Some("circle")
            && entity.pointer("/geometry/radius").and_then(Value::as_f64) == Some(0.0)
        {
            continue;
        }
        sources.push(Edge::new(entity.id().as_str().to_owned(), entity)?);
    }
    if sources.is_empty() {
        return Err(
            "a sketch-region boundary selects construction geometry without any physical curves"
                .into(),
        );
    }
    attach_tangencies(&mut sources, model, budget)?;
    let mut parameters: Vec<Vec<f64>> = sources.iter().map(|e| e.range.to_vec()).collect();
    for (i, a) in sources.iter().enumerate() {
        for (j, b) in sources.iter().enumerate().take(i) {
            budget.work(1)?;
            for point in intersections(a, b)? {
                parameters
                    .get_mut(i)
                    .ok_or(REFUSED)?
                    .push(parameter_at(a, point)?);
                parameters
                    .get_mut(j)
                    .ok_or(REFUSED)?
                    .push(parameter_at(b, point)?);
            }
        }
    }
    let mut fragments = Vec::new();
    for (source, mut parameters) in sources.iter().zip(parameters) {
        parameters.sort_by(f64::total_cmp);
        parameters.dedup_by(|a, b| (*a - *b).abs() <= 1e-9);
        for pair in parameters.windows(2) {
            let [from, to] = pair else {
                return Err(REFUSED.into());
            };
            if *from < source.range[0] - 1e-9 || *to > source.range[1] + 1e-9 {
                return Err(REFUSED.into());
            }
            // Charge ids and interval output before cloning a source into fragments.
            budget.boundary(source)?;
            let mut edge = source.clone();
            edge.range = [*from, *to];
            edge.a = point_at(source, *from)?;
            edge.b = point_at(source, *to)?;
            if edge.a.iter().chain(&edge.b).any(|n| !n.is_finite()) {
                return Err(REFUSED.into());
            }
            edge.closed = source.closed && edge.range == source.range;
            fragments.push(edge);
        }
    }
    let tolerance = fragments
        .iter()
        .map(|e| contact_tolerance(e, e))
        .collect::<Mapping<Vec<_>>>()?
        .into_iter()
        .fold(1e-6_f64, f64::max);
    if !tolerance.is_finite() {
        return Err(REFUSED.into());
    }
    let mut nodes: Vec<[f64; 2]> = Vec::new();
    let mut ends = Vec::new();
    let mut outgoing: Vec<Vec<(usize, u64, f64)>> = Vec::new();
    for (index, edge) in fragments.iter().enumerate() {
        let mut pair = Vec::new();
        for point in [edge.a, edge.b] {
            budget.work(nodes.len())?;
            let node = if let Some(i) = nodes.iter().position(|p| distance(*p, point) <= tolerance)
            {
                i
            } else {
                nodes.push(point);
                outgoing.push(Vec::new());
                nodes.len().checked_sub(1).ok_or(REFUSED)?
            };
            pair.push(node);
        }
        let [a, b] = pair.as_slice() else {
            return Err(REFUSED.into());
        };
        ends.push([*a, *b]);
        for (reversed, node) in [(false, *a), (true, *b)] {
            let key = ray(edge, reversed)?;
            let half = index
                .checked_mul(2)
                .and_then(|i| i.checked_add(usize::from(reversed)))
                .ok_or(BUDGET_LOSS)?;
            outgoing
                .get_mut(node)
                .ok_or(REFUSED)?
                .push((half, key.0, key.1));
        }
    }
    for choices in &mut outgoing {
        if choices.len() < 2 {
            return Err("the non-construction sketch curves have an open endpoint; physical region recovery is not supported yet".into());
        }
        choices.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.2.total_cmp(&b.2)));
        if choices
            .windows(2)
            .any(|p| matches!(p,[a,b] if a.1==b.1 && a.2==b.2))
        {
            return Err("the non-construction sketch curves have tied tangent branches; physical region recovery is not supported yet".into());
        }
    }
    let count = fragments.len().checked_mul(2).ok_or(BUDGET_LOSS)?;
    let mut visited = vec![false; count];
    let mut positive = Vec::new();
    let mut negative = Vec::new();
    for start in 0..count {
        if *visited.get(start).ok_or(REFUSED)? {
            continue;
        }
        let mut cursor = start;
        let mut edges = Vec::new();
        loop {
            budget.work(1)?;
            let seen = visited.get_mut(cursor).ok_or(REFUSED)?;
            if *seen {
                if cursor != start {
                    return Err(REFUSED.into());
                }
                break;
            }
            *seen = true;
            let index = cursor / 2;
            let reversed = cursor % 2 == 1;
            edges.push((fragments.get(index).ok_or(REFUSED)?.clone(), reversed));
            let pair = ends.get(index).ok_or(REFUSED)?;
            let node = if reversed { pair.first() } else { pair.get(1) }.ok_or(REFUSED)?;
            let choices = outgoing.get(*node).ok_or(REFUSED)?;
            let back = cursor ^ 1;
            let position = choices.iter().position(|c| c.0 == back).ok_or(REFUSED)?;
            let previous = position
                .checked_sub(1)
                .unwrap_or(choices.len().checked_sub(1).ok_or(REFUSED)?);
            cursor = choices.get(previous).ok_or(REFUSED)?.0;
        }
        let ring = Ring { edges };
        budget.work(
            ring.edges
                .len()
                .checked_mul(ring.edges.len())
                .ok_or(BUDGET_LOSS)?,
        )?;
        admit_ring(&ring, tolerance)?;
        if ring.positive()? {
            positive.push(ring);
        } else {
            negative.push(ring);
        }
    }
    let mut result: Vec<Vec<Ring>> = positive.into_iter().map(|r| vec![r]).collect();
    for hole in negative {
        let point = hole.edges.first().ok_or(REFUSED)?.0.a;
        let mut containers = Vec::new();
        for (index, rings) in result.iter().enumerate() {
            let outer = rings.first().ok_or(REFUSED)?;
            budget.work(
                outer
                    .edges
                    .len()
                    .checked_mul(hole.edges.len())
                    .ok_or(BUDGET_LOSS)?,
            )?;
            let shared = outer.edges.iter().any(|(a, _)| {
                hole.edges
                    .iter()
                    .any(|(b, _)| a.id == b.id && a.range == b.range)
            });
            if !shared && outer.contains(point)? {
                containers.push(index);
            }
        }
        let mut nearest = Vec::new();
        for index in &containers {
            let outer = result.get(*index).and_then(|v| v.first()).ok_or(REFUSED)?;
            let mut encloses_other = false;
            for other in &containers {
                if index == other {
                    continue;
                }
                budget.work(outer.edges.len())?;
                let point = result
                    .get(*other)
                    .and_then(|v| v.first())
                    .and_then(|r| r.edges.first())
                    .ok_or(REFUSED)?
                    .0
                    .a;
                encloses_other |= outer.contains(point)?;
            }
            if !encloses_other {
                nearest.push(*index);
            }
        }
        match nearest.as_slice() {
            [] => {}
            [index] => result.get_mut(*index).ok_or(REFUSED)?.push(hole),
            _ => return Err(REFUSED.into()),
        }
    }
    Ok(result)
}

pub(super) fn filtered_profile(
    sketch: &str,
    model: &History,
    budget: &mut Budget,
) -> Mapping<Value> {
    let faces = physical_faces(sketch, model, budget)?;
    let mut regions = Vec::new();
    for (index, rings) in faces.iter().enumerate() {
        let outer = rings.first().ok_or(REFUSED)?;
        let point = outer.edges.first().ok_or(REFUSED)?.0.a;
        let mut nested = false;
        for (other_index, other) in faces.iter().enumerate() {
            if index == other_index {
                continue;
            }
            let container = other.first().ok_or(REFUSED)?;
            budget.work(
                outer
                    .edges
                    .len()
                    .checked_mul(container.edges.len())
                    .ok_or(BUDGET_LOSS)?,
            )?;
            // Adjacent faces share boundary fragments, but neither encloses the other.
            if outer.edges.iter().any(|(a, _)| {
                container
                    .edges
                    .iter()
                    .any(|(b, _)| a.id == b.id && a.range == b.range)
            }) {
                continue;
            }
            admit_separate_rings(outer, container)?;
            nested |= container.contains(point)?;
        }
        if nested {
            continue;
        }
        let mut edges = Vec::new();
        for (edge, reverse) in rings.iter().flat_map(|r| &r.edges) {
            budget.boundary(edge)?;
            let mut edge = edge.clone();
            edge.side = if *reverse { -1 } else { 1 };
            edges.push(edge);
        }
        budget.work(edges.len().checked_mul(edges.len()).ok_or(BUDGET_LOSS)?)?;
        regions.push(region(edges)?);
    }
    if regions.is_empty() {
        return Err(REFUSED.into());
    }
    Ok(json!({"kind":"sketch_regions","value":{"sketch":sketch,"regions":regions}}))
}
