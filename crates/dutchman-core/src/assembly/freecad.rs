//! Resolve CADIR external FreeCAD links through the shared project file finder.
use super::*;

pub(super) fn resolve(
    source: &Model,
    input: &Path,
    report: &mut Report,
    decode: &Decode,
    finder: &Finder,
    open: &mut Vec<PathBuf>,
) -> Result<Option<Assembly>, Error> {
    let mut model = source.clone();
    let document =
        crate::ir_wire::to_value(&model.ir).map_err(|err| Error::Decode(err.to_string()))?;
    // Of a linked document only the object the link selects is in the design.
    if open.len() <= 1 {
        unshown::record(&model.ir, &document, None, None, report);
    }
    let objects = document
        .pointer("/native/fcstd/objects")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let nodes = document
        .pointer("/native/fcstd/product_nodes")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    // Array elements are already represented by the array's occurrences. Their document
    // objects are bookkeeping, not another set of placed parts.
    let elements: BTreeSet<&str> = nodes
        .iter()
        .filter(|node| node.get("kind").and_then(Value::as_str) == Some("occurrence"))
        .filter_map(|node| node.get("element_objects").and_then(Value::as_array))
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let joints = document
        .pointer("/native/fcstd/joints")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let bookkeeping: BTreeSet<&str> = objects
        .iter()
        .filter(|object| {
            let id = object.get("id").and_then(Value::as_str);
            let kind = object.get("type_name").and_then(Value::as_str);
            kind == Some("Assembly::JointGroup")
                || (kind == Some("App::LinkElement") && id.is_some_and(|id| elements.contains(id)))
                || joints
                    .iter()
                    .any(|joint| joint.get("object").and_then(Value::as_str) == id)
        })
        .filter_map(|object| object.get("id").and_then(Value::as_str))
        .collect();
    model.ir.model.occurrences.retain(|row| {
        !row.native_ref
            .as_ref()
            .is_some_and(|id| bookkeeping.contains(id.as_str()))
    });
    let types: BTreeMap<&str, &str> = objects
        .iter()
        .filter_map(|object| {
            Some((
                object.get("id")?.as_str()?,
                object.get("type_name")?.as_str()?,
            ))
        })
        .collect();
    let once = place_linked_bodies_once(&mut model.ir.model, &types);
    if once > 0 {
        report.push(
            Severity::Info,
            "assembly",
            format!(
                "{once} Body(ies) the FreeCAD Assembly links are placed once, through their \
                 links, not again as the document's original Bodies"
            ),
        );
    }
    if model.ir.model.occurrences.len() > MAX_PLACEMENTS {
        return Err(Error::Assembly(format!(
            "the assembly places over {MAX_PLACEMENTS} components"
        )));
    }
    let folder = input_folder(input);
    let wire = products::occurrences(&model.ir.model).map_err(Error::Assembly)?;
    let rows = wire.as_array().map_or(&[][..], Vec::as_slice);
    let mut external = ExternalParts::new();
    let mut selected_parts = BTreeMap::new();
    let mut files: BTreeMap<PathBuf, Result<Model, (Stage, String)>> = BTreeMap::new();
    for row in rows.iter().filter(|row| scope(row) == Some("external")) {
        let id = row.get("id").and_then(Value::as_str).unwrap_or("");
        let stored = row
            .pointer("/prototype/document/path")
            .and_then(Value::as_str);
        let file = stored.map(file_name);
        let name = row.get("name").and_then(Value::as_str).map(str::to_owned);
        let result = (|| {
            if row
                .pointer("/link/members")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(|member| {
                    member.get("kind").and_then(Value::as_str) == Some("linked_subelement")
                })
            {
                return Err((
                    Stage::Map,
                    "external links to subelements are not supported yet".to_owned(),
                ));
            }
            let stored = stored.ok_or((
                Stage::Input,
                "the external link names no file path; document identifiers are not supported yet"
                    .to_owned(),
            ))?;
            if Format::from_path(Path::new(stored)) != Some(Format::FreeCadDocument) {
                return Err((Stage::Input, format!("{stored}: not a FreeCAD document")));
            }
            // Prefer a sibling even when the saved link came from another machine.
            let found = finder
                .sibling_first(stored, folder)
                .map_err(|err| (Stage::Input, format!("{stored}: {err}")))?;
            crate::names::saw_path(&found.path, report);
            if let Some((count, used)) = &found.ambiguous {
                crate::names::saw_stored(used, report);
                report.push_at(
                    Stage::Input,
                    Severity::Info,
                    file.unwrap_or(stored),
                    format!("{count} files in the project have this name; used \"{used}\""),
                );
            }
            let object = row
                .pointer("/prototype/object")
                .and_then(Value::as_str)
                .ok_or((
                    Stage::Map,
                    "the external link names no target object".to_owned(),
                ))?;
            let key = (
                found.path.clone(),
                object.to_owned(),
                row.get("linked_prototype").is_some(),
            );
            if let Some(known) = selected_parts.get(&key) {
                return Ok(Clone::clone(known));
            }
            let count = files.len();
            let loaded = match files.entry(found.path.clone()) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let loaded = if count >= MAX_PARTS {
                        Err((
                            Stage::Input,
                            format!("over Dutchman's limit of {MAX_PARTS} part files"),
                        ))
                    } else {
                        let mut part_report = Report::default();
                        let loaded = read(
                            Format::FreeCadDocument,
                            &found.path,
                            &mut part_report,
                            decode,
                            finder,
                            open,
                        )
                        .map_err(|err| (err.stage(), err.to_string()));
                        report.append_prefixed(part_report, file.unwrap_or(stored));
                        loaded
                    };
                    entry.insert(loaded)
                }
            }
            .as_ref()
            .map_err(Clone::clone)?;
            let (mut selected, placement) =
                select(loaded, object).map_err(|why| (Stage::Map, why))?;
            if unshown::possible(&loaded.ir) {
                let linked = crate::ir_wire::to_value(&loaded.ir)
                    .map_err(|err| (Stage::Map, err.to_string()))?;
                unshown::record(
                    &loaded.ir,
                    &linked,
                    Some(object),
                    Some(file.unwrap_or(stored)),
                    report,
                );
            }
            if row.get("linked_prototype").is_some() && placement != IDENTITY {
                let mut holder = only(
                    &selected,
                    &crate::ir_wire::to_value(&selected.ir)
                        .map_err(|err| (Stage::Map, err.to_string()))?,
                    &[],
                    HistoryOwner::Unknown,
                    selected.name.clone(),
                )
                .map_err(|why| (Stage::Map, why))?;
                holder.assembly = Some(Assembly {
                    own_part: None,
                    parts: vec![selected].into(),
                    placements: vec![Placement {
                        unproven: false,
                        hidden: false,
                        name: None,
                        part: 0,
                        transform: placement,
                    }],
                    joints: Vec::new(),
                    left_out: Vec::new(),
                    held: Vec::new(),
                    joint_notes: Vec::new(),
                    recorded_joints: Vec::new(),
                    stored_placements: Vec::new(),
                    identities: Vec::new(),
                    definitions: Vec::new(),
                });
                selected = holder;
            }
            let selected = (selected_parts.len(), std::rc::Rc::new(selected));
            selected_parts.insert(key, selected.clone());
            Ok(selected)
        })();
        let result = result.map_err(|(stage, reason)| {
            report.push_at(
                stage,
                Severity::Dropped,
                format!("occurrence \"{}\"", name.as_deref().unwrap_or("unnamed")),
                reason.clone(),
            );
            LeftOut {
                part_without_file: None,
                name,
                file: file.map(str::to_owned),
                reason,
                stage,
            }
        });
        external.insert(id.to_owned(), result);
    }
    let mut assembly = match local_components_with_threads(
        &model,
        &external,
        finder.threads,
        finder.part_positions,
        report,
    ) {
        Ok(assembly) => assembly.map(|(assembly, _)| assembly),
        // Preserve the geometry fallback for documents whose local product ownership
        // cannot be mapped. External-only documents have no such fallback.
        Err(_) if external.is_empty() => return Ok(None),
        Err(reason) => return Err(Error::Assembly(reason)),
    };
    if let Some(assembly) = &mut assembly {
        let design_joints: Vec<Value> = model
            .ir
            .design
            .features
            .iter()
            .filter_map(|feature| serde_json::to_value(feature).ok())
            .filter(|feature| {
                feature
                    .pointer("/definition/operation/kind")
                    .and_then(Value::as_str)
                    == Some("joint")
            })
            .collect();
        if joints.is_empty()
            && design_joints.is_empty()
            && objects.iter().any(|object| {
                object.get("type_name").and_then(Value::as_str) == Some("Assembly::JointGroup")
                    && object
                        .get("dependencies")
                        .and_then(Value::as_array)
                        .is_some_and(|rows| !rows.is_empty())
            })
        {
            assembly.joint_notes.push(JointNote {
                text: "FreeCAD Assembly joints not carried: neutral joints are not supported yet for these records; stored part placements are retained".to_owned(),
                family: None,
            });
            assembly.recorded_joints.push(recorded::unread(
                None,
                None,
                "the file has a group of joints that we can't read yet",
            ));
        }
        for joint in joints {
            let id = joint.get("id").and_then(Value::as_str);
            if !design_joints
                .iter()
                .any(|row| row.get("native_ref").and_then(Value::as_str) == id)
            {
                assembly.joint_notes.push(JointNote {
                    text: "FreeCAD Assembly joint not carried: its neutral operands and frames are not supported yet; stored part placements are retained".to_owned(),
                    family: joint.get("kind").and_then(Value::as_str).map(str::to_owned),
                });
                assembly.recorded_joints.push(recorded::unread(
                    id,
                    joint.get("kind").and_then(Value::as_str),
                    "what it joins and its frames can't be read yet",
                ));
            }
        }
    }
    Ok(assembly)
}

/// Read a file that places nothing but loose PartDesign Bodies as a part.
///
/// cadmpeg states every Body as an occurrence, also one no container, link, or joint places,
/// and moves the Body's own position from its geometry to that occurrence. Such a file holds
/// no assembly, so each position goes back on its geometry and the occurrences are dropped.
pub(super) fn keep_loose_bodies_as_a_part(model: &mut Model) -> Result<(), Error> {
    if model.ir.model.occurrences.is_empty() {
        return Ok(());
    }
    let native = serde_json::to_value(&model.ir.native)
        .map_err(|err| Error::Decode(format!("cannot read the FreeCAD objects: {err}")))?;
    let wire = products::occurrences(&model.ir.model).map_err(Error::Assembly)?;
    let rows = |value: Option<&Value>| value.and_then(Value::as_array).cloned().unwrap_or_default();
    if !rows(native.pointer("/fcstd/joints")).is_empty()
        || !only_loose_bodies(&rows(Some(&wire)), &rows(native.pointer("/fcstd/objects")))
    {
        return Ok(());
    }
    let mut positions = BTreeMap::new();
    for occurrence in &model.ir.model.occurrences {
        // A position cadmpeg could not read is reported where the occurrence is resolved.
        let Some(position) = occurrence.transform else {
            return Ok(());
        };
        // Two positions for one Body are two placements of it.
        if positions
            .insert(occurrence.prototype.as_str().to_owned(), position)
            .is_some()
        {
            return Ok(());
        }
    }
    let mut body_positions = BTreeMap::new();
    for definition in &model.ir.model.product_definitions {
        if let Some(position) = positions.get(definition.id.as_str()) {
            for body in &definition.bodies {
                body_positions.insert(body.as_str().to_owned(), *position);
            }
        }
    }
    for body in &mut model.ir.geometry.bodies {
        if let Some(position) = body_positions.get(body.id.as_str()) {
            body.transform =
                (*position != cadmpeg_ir::transform::Transform::default()).then_some(*position);
        }
    }
    model.ir.model.occurrences.clear();
    for definition in &mut model.ir.model.product_definitions {
        definition.occurrences.clear();
    }
    Ok(())
}

/// Whether every placed row is a PartDesign Body at the top of the document, shown by itself.
fn only_loose_bodies(rows: &[Value], objects: &[Value]) -> bool {
    let bodies: BTreeSet<&str> = objects
        .iter()
        .filter(|object| {
            object.get("type_name").and_then(Value::as_str) == Some("PartDesign::Body")
        })
        .filter_map(|object| object.get("id").and_then(Value::as_str))
        .collect();
    !rows.is_empty()
        && rows.iter().all(|row| {
            scope(row) == Some("local")
                && row.pointer("/parent/kind").and_then(Value::as_str) == Some("root")
                && row.get("link").is_none()
                && row
                    .get("native_ref")
                    .and_then(Value::as_str)
                    .is_some_and(|id| bodies.contains(id))
        })
}

/// Select the linked definition, never the other objects in the same document. Definition
/// geometry is already in its own frame; LinkTransform decides whether to carry its pose.
fn select(model: &Model, object: &str) -> Result<(Model, Placement3x4), String> {
    let mut document = crate::ir_wire::to_value(&model.ir).map_err(|err| err.to_string())?;
    if let Some(model) = document.get_mut("model") {
        products::project(model)?;
    }
    let definitions = document
        .pointer("/model/product_definitions")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let definition = definitions.iter().find(|row| {
        row.get("source_name").and_then(Value::as_str) == Some(object)
            || row.get("native_ref").and_then(Value::as_str) == Some(object)
    });
    let Some(definition) = definition else {
        return select_shape(model, &document, object);
    };
    let id = definition.get("id").and_then(Value::as_str);
    let occurrences: Vec<&Value> = document
        .pointer("/model/occurrences")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|row| row.pointer("/prototype/definition").and_then(Value::as_str) == id)
        .collect();
    // A local link can place the same definition elsewhere. The target object's own
    // occurrence supplies its pose, rather than the first link that happens to use it.
    let native = definition.get("native_ref").and_then(Value::as_str);
    let occurrence = occurrences
        .iter()
        .copied()
        .find(|row| native.is_some() && row.get("native_ref").and_then(Value::as_str) == native)
        .or_else(|| occurrences.first().copied());
    let placement = occurrence.map(transform).transpose()?.unwrap_or(IDENTITY);
    let bodies: Vec<&str> = definition
        .get("bodies")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !bodies.is_empty() {
        return Ok((
            only(
                model,
                &document,
                &bodies,
                id.map_or(HistoryOwner::Unknown, HistoryOwner::Definition),
                name_of(definition).unwrap_or(object).to_owned(),
            )?,
            placement,
        ));
    }
    if let Some(name) = occurrence
        .and_then(|row| row.get("name"))
        .and_then(Value::as_str)
    {
        if let Some(part) = find_component(model, name, 0) {
            return Ok((part.clone(), placement));
        }
    }
    Err(format!(
        "linked object \"{object}\" has no readable geometry or components"
    ))
}

fn find_component<'a>(model: &'a Model, name: &str, depth: usize) -> Option<&'a Model> {
    if depth >= MAX_DEPTH {
        return None;
    }
    let assembly = model.assembly.as_ref()?;
    for placement in &assembly.placements {
        let part = assembly.parts.get(placement.part)?;
        if placement.name.as_deref() == Some(name) {
            return Some(part);
        }
        if let Some(found) = find_component(part, name, depth + 1) {
            return Some(found);
        }
    }
    None
}

/// Standalone PartDesign Bodies need not have product definitions. Follow neutral geometry
/// provenance to their saved object, rather than taking every body in the part document.
fn select_shape(
    model: &Model,
    document: &Value,
    object: &str,
) -> Result<(Model, Placement3x4), String> {
    let owner = document
        .pointer("/native/fcstd/objects")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|row| {
            row.get("name").and_then(Value::as_str) == Some(object)
                || row.get("id").and_then(Value::as_str) == Some(object)
        })
        .and_then(|row| row.get("id"))
        .and_then(Value::as_str)
        .ok_or_else(|| {
            format!("linked object \"{object}\" was not found in the referenced document")
        })?;
    let geometry = document
        .get("geometry")
        .and_then(Value::as_object)
        .ok_or("the geometry is malformed")?;
    let wire = document
        .get("model")
        .and_then(Value::as_object)
        .ok_or("the model is malformed")?;
    let rows: BTreeMap<&str, &Value> = geometry
        .iter()
        .chain(wire)
        .filter(|(arena, _)| !NOT_GEOMETRY.contains(&arena.as_str()) || arena.as_str() == "bodies")
        .flat_map(|(_, rows)| rows.as_array().into_iter().flatten())
        .filter_map(|row| Some((row.get("id")?.as_str()?, row)))
        .collect();
    let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (arena, parent) in [("regions", "body"), ("faces", "shell")] {
        for row in geometry
            .get(arena)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let (Some(parent), Some(id)) = (
                row.get(parent).and_then(Value::as_str),
                row.get("id").and_then(Value::as_str),
            ) {
                children.entry(parent).or_default().push(id);
            }
        }
    }
    let mut bodies = Vec::new();
    for body in &model.ir.geometry.bodies {
        let mut seen = BTreeSet::new();
        let mut pending = vec![body.id.as_str()];
        let mut owners = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if !seen.insert(id) {
                continue;
            }
            let Some(row) = rows.get(id) else {
                continue;
            };
            if let Some(owner) = row
                .pointer("/source_object/object_id")
                .and_then(Value::as_str)
            {
                owners.insert(owner);
            }
            let mut references = Vec::new();
            strings(row, &mut references);
            pending.extend(references.into_iter().filter(|id| rows.contains_key(id)));
            pending.extend(children.get(id).into_iter().flatten().copied());
        }
        if owners.len() == 1 && owners.contains(owner) {
            bodies.push(body.id.as_str());
        }
    }
    if bodies.is_empty() {
        return Err(format!(
            "linked object \"{object}\" has no readable geometry or components"
        ));
    }
    let mut selected = only(
        model,
        document,
        &bodies,
        HistoryOwner::Unknown,
        object.to_owned(),
    )?;
    if selected
        .ir
        .geometry
        .bodies
        .iter()
        .filter_map(|body| body.transform)
        .any(|transform| !transform.is_proper_rigid())
    {
        return Err("scaled linked object placements are not supported yet".to_owned());
    }
    let placement = selected
        .ir
        .geometry
        .bodies
        .first()
        .and_then(|body| body.transform)
        .map(|transform| transform.affine_rows())
        .unwrap_or(IDENTITY);
    for body in &mut selected.ir.geometry.bodies {
        let at = body
            .transform
            .map(|transform| transform.affine_rows())
            .unwrap_or(IDENTITY);
        let local = compose(&inverse(&placement), &at);
        body.transform = Some(
            cadmpeg_ir::transform::Transform::affine(local)
                .ok_or("the linked object placement is not finite")?,
        );
    }
    Ok((selected, placement))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_standalone_shape_follows_v11_parents_to_point_provenance() {
        let mut model = crate::read(
            Format::InventorPart,
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/synthetic_cube.ipt"),
            &mut Report::default(),
        )
        .unwrap();
        for point in &mut model.ir.geometry.points {
            point.source_object = Some(
                serde_json::from_value(json!({
                    "format": "fcstd", "object_id": "test:source:object#body", "instance_path": []
                }))
                .unwrap(),
            );
        }
        model.ir.model.product_definitions.clear();
        model.ir.model.occurrences.clear();
        let mut wire = crate::ir_wire::to_value(&model.ir).unwrap();
        wire["native"]["fcstd"] = json!({"objects": [{
            "id": "test:source:object#body", "name": "Standalone"
        }]});
        *model.ir = crate::test_products::read(&wire);
        let (selected, _) = select(&model, "Standalone").unwrap();
        assert_eq!(selected.ir.geometry.bodies.len(), 1);
        assert_eq!(
            selected.ir.geometry.faces.len(),
            model.ir.geometry.faces.len()
        );
        assert_eq!(
            selected.ir.geometry.points.len(),
            model.ir.geometry.points.len()
        );
    }

    #[test]
    fn selecting_a_part_keeps_its_children_and_excludes_other_document_objects() {
        let mut model = crate::read(
            Format::InventorPart,
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/synthetic_cube.ipt"),
            &mut Report::default(),
        )
        .unwrap();
        let body = model.ir.geometry.bodies[0].id.as_str();
        let mut wire = crate::ir_wire::to_value(&model.ir).unwrap();
        wire["model"]["product_definitions"] = json!([
            {"id": "test:assembly:product_definition#part", "kind": "part", "source_name": "TargetPart", "bom_properties": {}, "bodies": []},
            {"id": "test:assembly:product_definition#body", "kind": "object", "source_name": "Body", "bodies": [body], "bom_properties": {}},
        ]);
        let occurrence = |id: &str, definition: &str, parent: Value, x: f64| {
            json!({
                "id": id, "prototype": {"kind": "local", "definition": definition},
                "parent": parent, "name": id, "ordinal": 0,
                "transform": [[1.0,0.0,0.0,x],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0]],
                "scale": [1.0,1.0,1.0]
            })
        };
        wire["model"]["occurrences"] = json!([
            occurrence(
                "test:assembly:occurrence#part",
                "test:assembly:product_definition#part",
                json!({"kind":"root"}),
                10.0
            ),
            occurrence(
                "test:assembly:occurrence#inside",
                "test:assembly:product_definition#body",
                json!({"kind":"occurrence", "occurrence":"test:assembly:occurrence#part"}),
                2.0
            ),
            occurrence(
                "test:assembly:occurrence#other",
                "test:assembly:product_definition#body",
                json!({"kind":"root"}),
                100.0
            ),
        ]);
        *model.ir = crate::test_products::read(&wire);
        model.assembly = local_assembly(&model).unwrap();
        let (selected, placement) = select(&model, "TargetPart").unwrap();
        assert_eq!(placement[0][3], 10.0);
        let selected = selected.assembly.unwrap();
        assert_eq!(selected.parts.len(), 1);
        assert_eq!(selected.placements.len(), 1);
        assert_eq!(selected.placements[0].transform[0][3], 2.0);
        assert_eq!(selected.parts[0].ir.geometry.bodies.len(), 1);
    }
}

/// Takes the document's own copy of each Body out of the root when a link in a FreeCAD Assembly
/// places that Body, so it is placed once. Returns how many it took out.
///
/// The original stays when its link, or an assembly around the link, is suppressed, hidden or
/// can't be placed, and when the Body holds placed children of its own.
fn place_linked_bodies_once(
    model: &mut cadmpeg_ir::document::Model,
    types: &BTreeMap<&str, &str>,
) -> usize {
    use cadmpeg_ir::ids::ProductDefinitionId;
    use cadmpeg_ir::products::Storage;

    let is = |object: Option<&str>, kind: &str| {
        object.and_then(|object| types.get(object)).copied() == Some(kind)
    };
    let bodies: BTreeMap<&ProductDefinitionId, &str> = model
        .product_definitions
        .iter()
        .filter(|definition| definition.occurrences.is_empty())
        .filter_map(|definition| Some((&definition.id, definition.native_ref.as_ref()?.as_str())))
        .filter(|(_, object)| is(Some(object), "PartDesign::Body"))
        .collect();
    let rows: BTreeMap<_, _> = model.occurrences.iter().map(|row| (&row.id, row)).collect();
    let definitions: BTreeMap<_, _> = model
        .product_definitions
        .iter()
        .map(|definition| (&definition.id, definition))
        .collect();
    let shows = |row: &cadmpeg_ir::products::Occurrence| {
        row.suppressed != Some(true)
            && row.visible != Some(false)
            // An override can hide what the row holds, so its links prove nothing.
            && row.overrides.is_empty()
            && row
                .transform
                .is_some_and(|at| crate::placement::rigid(&at.affine_rows()).is_ok())
    };
    // The definitions a person sees: placed from the root through rows that are all shown.
    let mut shown: BTreeSet<&ProductDefinitionId> = BTreeSet::new();
    let mut open: Vec<_> = model
        .product_definitions
        .iter()
        .filter(|definition| matches!(definition.storage, Storage::File { .. }))
        .collect();
    while let Some(definition) = open.pop() {
        if shown.insert(&definition.id) {
            open.extend(
                definition
                    .occurrences
                    .iter()
                    .filter_map(|id| rows.get(id))
                    .filter(|row| shows(row))
                    .filter_map(|row| definitions.get(&row.prototype)),
            );
        }
    }
    let placed: BTreeSet<&ProductDefinitionId> = model
        .product_definitions
        .iter()
        .filter(|definition| {
            shown.contains(&definition.id)
                && is(
                    definition.native_ref.as_ref().map(|object| object.as_str()),
                    "Assembly::AssemblyObject",
                )
        })
        .flat_map(|definition| &definition.occurrences)
        .filter_map(|id| rows.get(id))
        .filter(|row| {
            is(
                row.native_ref.as_ref().map(|object| object.as_str()),
                "App::Link",
            ) && shows(row)
        })
        .map(|row| &row.prototype)
        .filter(|prototype| bodies.contains_key(prototype))
        .collect();
    let originals: BTreeSet<_> = model
        .product_definitions
        .iter()
        .filter(|definition| matches!(definition.storage, Storage::File { .. }))
        .flat_map(|definition| &definition.occurrences)
        .filter(|id| {
            rows.get(id).is_some_and(|row| {
                placed.contains(&row.prototype)
                    && row.native_ref.as_ref().map(|object| object.as_str())
                        == bodies.get(&row.prototype).copied()
            })
        })
        .cloned()
        .collect();
    if originals.is_empty() {
        return 0;
    }
    for definition in &mut model.product_definitions {
        definition.occurrences.retain(|id| !originals.contains(id));
    }
    model.occurrences.retain(|row| !originals.contains(&row.id));
    originals.len()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod loose_bodies {
    use serde_json::json;

    use super::*;

    fn objects() -> Vec<Value> {
        vec![
            json!({"id": "o#Body", "type_name": "PartDesign::Body"}),
            json!({"id": "o#Body001", "type_name": "PartDesign::Body"}),
            json!({"id": "o#Part", "type_name": "App::Part"}),
            json!({"id": "o#Link", "type_name": "App::Link"}),
        ]
    }

    fn row(id: &str, native: &str, parent: Value) -> Value {
        json!({
            "id": id, "native_ref": native, "ordinal": 0, "scale": [1, 1, 1],
            "transform": [[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0]],
            "prototype": {"kind": "local", "definition": format!("d#{native}")},
            "parent": parent})
    }

    fn root() -> Value {
        json!({"kind": "root"})
    }

    #[test]
    fn a_file_with_one_body_is_a_part() {
        assert!(only_loose_bodies(
            &[row("c#Body", "o#Body", root())],
            &objects()
        ));
    }

    #[test]
    fn several_loose_bodies_are_a_part() {
        let rows = [
            row("c#Body", "o#Body", root()),
            row("c#Body001", "o#Body001", root()),
        ];
        assert!(only_loose_bodies(&rows, &objects()));
    }

    #[test]
    fn a_body_inside_an_app_part_is_an_assembly() {
        let rows = [
            row("c#Part", "o#Part", root()),
            row(
                "c#Body",
                "o#Body",
                json!({"kind": "occurrence", "occurrence": "c#Part"}),
            ),
        ];
        assert!(!only_loose_bodies(&rows, &objects()));
    }

    #[test]
    fn a_link_to_a_body_is_an_assembly() {
        let mut link = row("c#Link", "o#Link", root());
        link["link"] = json!({"members": []});
        assert!(!only_loose_bodies(&[link], &objects()));
        let mut body = row("c#Body", "o#Body", root());
        body["link"] = json!({"members": []});
        assert!(!only_loose_bodies(&[body], &objects()));
    }

    #[test]
    fn a_moved_loose_body_keeps_its_position_on_its_geometry() {
        let mut model = crate::read(
            Format::InventorPart,
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/synthetic_cube.ipt"),
            &mut Report::default(),
        )
        .unwrap();
        let body = model.ir.geometry.bodies[0].id.as_str().to_owned();
        let mut wire = crate::ir_wire::to_value(&model.ir).unwrap();
        wire["model"]["product_definitions"] = json!([
            {"id": "test:assembly:product_definition#body", "kind": "object",
             "source_name": "Body", "bodies": [body], "bom_properties": {}},
        ]);
        wire["model"]["occurrences"] = json!([
            {"id": "test:assembly:occurrence#body", "name": "Body", "ordinal": 0,
             "prototype": {"kind": "local",
                           "definition": "test:assembly:product_definition#body"},
             "parent": {"kind": "root"}, "native_ref": "test:model:object#Body",
             "transform": [[1.0, 0.0, 0.0, 5.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]],
             "scale": [1.0, 1.0, 1.0]},
        ]);
        wire["native"]["fcstd"] = json!({"objects": [
            {"id": "test:model:object#Body", "type_name": "PartDesign::Body"},
        ]});
        *model.ir = crate::test_products::read(&wire);
        assert_eq!(model.ir.model.occurrences.len(), 1);
        keep_loose_bodies_as_a_part(&mut model).unwrap();
        assert!(model.ir.model.occurrences.is_empty());
        let moved = serde_json::to_value(model.ir.geometry.bodies[0].transform).unwrap();
        assert_eq!(moved[0][3].as_f64(), Some(5.0), "{moved}");
    }

    #[test]
    fn nothing_placed_is_not_a_lone_body() {
        assert!(!only_loose_bodies(&[], &objects()));
    }
}
