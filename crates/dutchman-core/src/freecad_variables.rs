//! FreeCAD variable sets, and properties people add to an object, as design parameters.
//!
//! cadmpeg keeps every added property as a typed record (its owner, name, type, value, and
//! documentation) and leaves a path such as `VarSet.Width` as text in the expressions that use
//! it. This states each property as a user parameter of the design and turns the path into a
//! reference to it, from those records and never from the file. Every property of a variable
//! set becomes a parameter; a property added to another object does when an expression uses it.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{
    self, Expression, ExpressionDialect, ExpressionToken, Neutral, Node,
};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::spreadsheet::Spreadsheet;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::document::Design;
use cadmpeg_ir::ids::IdentityKey;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use crate::{Report, Severity};

const VARIABLE_SET: &str = "App::VarSet";
/// How the identity of a FreeCAD parameter starts.
const PARAMETER: &str = "fcstd:design:parameter#";
const MAX_RECORDS: usize = 100_000;
const MAX_TEXT: usize = 65_536;
/// The longest documentation kept as a parameter's comment, in characters.
const MAX_COMMENT: usize = 4_096;

/// An object of the document.
struct Object {
    id: String,
    name: String,
    set: bool,
}

/// A property someone added to an object.
struct Added {
    /// Its cadmpeg record.
    record: String,
    /// The kind and value, `None` when a parameter cannot hold the property.
    value: Option<(ValueKind, ParameterValue)>,
    /// The value as neutral expression text.
    literal: String,
    comment: Option<String>,
    order: u64,
}

/// An added property, by the position of its object and its name.
type Key = (usize, String);

/// Adds the parameters and links the expressions that name them. The result is the parameters
/// whose expressions now name every property they use, for [`answered`].
pub(crate) fn link(ir: &mut CadIr, report: &mut Report) -> BTreeSet<String> {
    let mut linked = BTreeSet::new();
    let Some(document) = Document::read(ir) else {
        return linked;
    };
    let wanted = document.wanted(ir);
    for (index, name) in &wanted {
        let (Some(object), Some(added)) = (
            document.objects.get(*index),
            document.added.get(&(*index, name.clone())),
        ) else {
            continue;
        };
        if object.set && added.value.is_none() {
            report.push_coded(
                Severity::Dropped,
                &object.name,
                "freecad/variable-set-property",
                format!(
                    "{}: the property {name} left out; a parameter of this type is not \
                     supported yet",
                    object.name
                ),
            );
        }
    }
    let usable: Vec<Key> = wanted
        .into_iter()
        .filter(|key| {
            document
                .added
                .get(key)
                .is_some_and(|added| added.value.is_some())
        })
        .collect();
    if usable.is_empty() {
        return linked;
    }
    let one_scope = match ir.design.scopes.as_slice() {
        [scope] => Some(scope.definition.clone()),
        _ => None,
    };
    let scope = match one_scope {
        Some(scope) if ir.design.parameters.len().saturating_add(usable.len()) <= MAX_RECORDS => {
            scope
        }
        _ => {
            report.push_coded(
                Severity::Dropped,
                "variable sets",
                "freecad/variable-set-property",
                "the variable sets left out; a document with no features, or with too many \
                 parameters, is not supported yet",
            );
            return linked;
        }
    };
    let names = document.names(&usable, &ir.design.parameters);
    let present: BTreeSet<String> = ir
        .design
        .parameters
        .iter()
        .map(|parameter| parameter.id.as_str().to_owned())
        .collect();
    let mut targets: BTreeMap<Key, Target> = BTreeMap::new();
    for key in &usable {
        let (Some(object), Some(kind), Some(name)) = (
            document.objects.get(key.0),
            document
                .added
                .get(key)
                .and_then(|added| added.value.as_ref())
                .map(|(kind, _)| kind.clone()),
            names.get(key),
        ) else {
            continue;
        };
        let id = parameter_id(&object.id, &key.1);
        // cadmpeg already states the ones it reads as a size of the object.
        if present.contains(&id) {
            continue;
        }
        if let Ok(id) = ParameterId::mint(id) {
            let name = name.clone();
            targets.insert(key.clone(), Target { id, kind, name });
        }
    }
    let linker = Linker {
        document: &document,
        targets: &targets,
        names: targets.values().map(|t| t.name.as_str()).collect(),
    };
    for parameter in &mut ir.design.parameters {
        let own = document.object_of(parameter.id.as_str());
        let kind = parameter.kind.clone();
        let ParameterDefinition::Expression(expression) = &mut parameter.definition else {
            continue;
        };
        let Some((new, complete)) = linker.relink(expression, own, kind.as_ref()) else {
            continue;
        };
        *expression = new;
        if complete {
            linked.insert(parameter.id.as_str().to_owned());
        }
    }
    let mut position = 0_u32;
    for key in &usable {
        let (Some(target), Some(added)) = (targets.get(key), document.added.get(key)) else {
            continue;
        };
        let Some((kind, value)) = added.value.clone() else {
            continue;
        };
        let Some(definition) = linker.definition(key, added, &kind, &value) else {
            continue;
        };
        let unit = match &kind {
            ValueKind::Quantity(quantity) if *quantity == Quantity::LENGTH => Some("mm"),
            ValueKind::Quantity(quantity) if *quantity == Quantity::ANGLE => Some("deg"),
            _ => None,
        }
        .and_then(|symbol| serde_json::from_value(json!([{"symbol": symbol, "power": 1}])).ok());
        ir.design.parameters.push(DesignParameter {
            id: target.id.clone(),
            scope: scope.clone(),
            owner: None,
            position: Some(position),
            name: NonBlankString::new(target.name.clone()),
            kind: Some(kind),
            unit,
            definition: ParameterDefinition::Expression(definition),
            value: Some(value),
            display: None,
            tolerance: None,
            decimals: None,
            comment: added.comment.clone(),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
            native_ref: native_record_id(added.record.clone()),
        });
        position = position.saturating_add(1);
    }
    ir.design.parameters.sort_by(|a, b| a.id.cmp(&b.id));
    linked
}

/// Whether a cadmpeg note only says that an expression in `linked` names a property that is no
/// parameter, which [`link`] has since made one.
pub(crate) fn answered(linked: &BTreeSet<String>, code: &str, message: &str) -> bool {
    code == "fcstd/parameter.dependency-dropped"
        && message
            .strip_prefix("FCStd parameter ")
            .and_then(|rest| rest.split_once(' '))
            .is_some_and(|(id, _)| linked.contains(id))
}

/// Gives one component its sketches' constraints, so that linked sizes drive the sketches of an
/// assembly too, within a part or across parts. Runs before the slice takes the parameters its
/// rows name, which then brings the variables and cells the component reads. Those nothing
/// reads go to the component with the document's first feature. A component without features
/// gets none of these, and a document without links or variables is left as it is.
pub(crate) fn keep(slice: &mut Design, source: &Design) {
    let freecad = |parameter: &DesignParameter| parameter.id.as_str().starts_with(PARAMETER);
    let stated = |parameter: &DesignParameter| parameter.owner.is_none() && freecad(parameter);
    if slice.features.is_empty() || !source.parameters.iter().any(freecad) {
        return;
    }
    // Without variables or sheets, only links between sizes need the constraints.
    if source.spreadsheets.is_empty()
        && !source.parameters.iter().any(stated)
        && source.parameters.iter().all(|p| read_by(p).is_empty())
    {
        return;
    }
    let sketches: BTreeSet<&str> = slice.sketches.iter().map(|s| s.id.as_str()).collect();
    slice.sketch_constraints = source
        .sketch_constraints
        .iter()
        .filter(|constraint| sketches.contains(constraint.sketch.as_str()))
        .cloned()
        .collect();
    let first = source.features.iter().find(|feature| !spreadsheet(feature));
    if !first.is_some_and(|first| slice.features.iter().any(|f| f.id == first.id)) {
        return;
    }
    // Nothing else says they are left out.
    let read: BTreeSet<String> = source.parameters.iter().flat_map(read_by).collect();
    let sheets: BTreeSet<&str> = source
        .features
        .iter()
        .filter(|feature| spreadsheet(feature))
        .map(|feature| feature.id.as_str())
        .collect();
    let cell = |parameter: &DesignParameter| {
        matches!(&parameter.owner, Some(ParameterOwner::Feature(owner))
            if sheets.contains(owner.as_str()))
    };
    let present: BTreeSet<String> = slice
        .parameters
        .iter()
        .map(|parameter| parameter.id.as_str().to_owned())
        .collect();
    slice.parameters.extend(
        source
            .parameters
            .iter()
            .filter(|parameter| {
                (stated(parameter) || cell(parameter))
                    && !read.contains(parameter.id.as_str())
                    && !present.contains(parameter.id.as_str())
            })
            .cloned(),
    );
}

/// The FreeCAD parameters the definition of `parameter` names.
fn read_by(parameter: &DesignParameter) -> Vec<String> {
    let definition = serde_json::to_value(&parameter.definition).unwrap_or_default();
    let mut named = Vec::new();
    crate::assembly::strings(&definition, &mut named);
    named
        .into_iter()
        .filter(|id| id.starts_with(PARAMETER))
        .map(str::to_owned)
        .collect()
}

fn spreadsheet(feature: &Feature) -> bool {
    matches!(
        feature.definition.operation,
        FeatureOperation::Spreadsheet(_)
    )
}

/// Gives one component each spreadsheet it has cells of, holding those cells alone. Runs after
/// the slice has taken its parameters.
pub(crate) fn keep_sheets(slice: &mut Design, source: &Design) {
    if slice.features.is_empty() || source.spreadsheets.is_empty() {
        return;
    }
    let reached: BTreeSet<&str> = slice.parameters.iter().map(|p| p.id.as_str()).collect();
    let mut sheets = Vec::new();
    for sheet in &source.spreadsheets {
        let cells: Vec<_> = sheet
            .cells()
            .iter()
            .filter(|cell| reached.contains(cell.parameter.as_str()))
            .cloned()
            .collect();
        let held = slice.features.iter().any(|feature| {
            matches!(&feature.definition.operation,
                FeatureOperation::Spreadsheet(id) if *id == sheet.id)
        });
        if cells.is_empty() && !held {
            continue;
        }
        // The layout does not convert, and its merged ranges can start at a cell left out.
        if let Ok(kept) = Spreadsheet::new(
            sheet.id.clone(),
            cells,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            sheet.native_ref.clone(),
        ) {
            sheets.push(kept);
        }
    }
    for feature in &source.features {
        let FeatureOperation::Spreadsheet(id) = &feature.definition.operation else {
            continue;
        };
        if sheets.iter().any(|sheet| &sheet.id == id)
            && !slice.features.iter().any(|f| f.id == feature.id)
        {
            let mut feature = feature.clone();
            // It builds nothing, so no one component's.
            feature.component = None;
            slice.features.push(feature);
        }
    }
    slice.features.sort_by(|a, b| a.id.cmp(&b.id));
    slice.spreadsheets = sheets;
}

/// Makes a variable of each FreeCAD parameter the component reads from a feature it does not
/// hold, such as a dimension of another body's sketch. It keeps its identity, so the parts share
/// it with the one that owns it. Without this the component's parameters cannot be read at all.
pub(crate) fn detach(slice: &mut Design) {
    let features: BTreeSet<&str> = slice.features.iter().map(|f| f.id.as_str()).collect();
    for parameter in &mut slice.parameters {
        let foreign = matches!(&parameter.owner, Some(ParameterOwner::Feature(owner))
            if !features.contains(owner.as_str()));
        if !foreign || !parameter.id.as_str().starts_with(PARAMETER) {
            continue;
        }
        // Only a sketch dimension has no name, and takes its place in the sketch for one.
        if parameter.name.is_none() {
            let number = parameter.position.unwrap_or(0).saturating_add(1);
            parameter.name = NonBlankString::new(format!("Constraint{number}"));
        }
        parameter.owner = None;
        parameter.position = None;
    }
}

/// The identity of the parameter [`link`] states for `property` of the object `object`.
pub(crate) fn parameter_id(object: &str, property: &str) -> String {
    format!(
        "{PARAMETER}{}:{}",
        key_of(object),
        IdentityKey::encode_segment(property)
    )
}

/// The key of an identity: `Sketch` of `fcstd:document:object#Sketch`.
fn key_of(id: &str) -> &str {
    id.split_once('#').map_or(id, |(_, key)| key)
}

/// The objects of a document and the properties people added to them.
struct Document {
    objects: Vec<Object>,
    /// Each object by the key of its identity.
    keys: BTreeMap<String, usize>,
    names: BTreeMap<String, usize>,
    /// Each object by its label, `None` where two objects have it.
    labels: BTreeMap<String, Option<usize>>,
    added: BTreeMap<Key, Added>,
    /// The expressions of each object, by the path they set.
    expressions: BTreeMap<Key, String>,
}

impl Document {
    /// `None` when the document adds no property to any object.
    fn read(ir: &CadIr) -> Option<Self> {
        let native = ir.native.namespace("fcstd")?;
        let records = native.arenas().get("objects")?;
        let properties = native.arenas().get("properties")?;
        let mut document = Self {
            objects: Vec::new(),
            keys: BTreeMap::new(),
            names: BTreeMap::new(),
            labels: BTreeMap::new(),
            added: BTreeMap::new(),
            expressions: BTreeMap::new(),
        };
        let mut ids = BTreeMap::new();
        for record in records.iter().take(MAX_RECORDS) {
            let Some(Value::String(name)) = record.field("name") else {
                continue;
            };
            let id = record.id().to_owned();
            let index = document.objects.len();
            ids.insert(id.clone(), index);
            document.keys.insert(key_of(&id).to_owned(), index);
            document.names.insert(name.clone(), index);
            let set =
                record.field("type_name").as_ref().and_then(Value::as_str) == Some(VARIABLE_SET);
            document.objects.push(Object { id, name, set });
        }
        for record in properties {
            let Some(Value::String(owner)) = record.field("owner") else {
                continue;
            };
            let (Some(index), Some(Value::String(name))) =
                (ids.get(&owner).copied(), record.field("name"))
            else {
                continue;
            };
            let values = record.field("values").unwrap_or(Value::Null);
            let values = values.as_array().map_or(&[][..], Vec::as_slice);
            match name.as_str() {
                "Label" => {
                    if let Some(label) = attribute(values, "String", "value") {
                        document
                            .labels
                            .entry(label.to_owned())
                            .and_modify(|found| *found = None)
                            .or_insert(Some(index));
                    }
                }
                "ExpressionEngine" => {
                    for value in values {
                        let text = |name: &str| {
                            value
                                .pointer(&format!("/attributes/{name}"))
                                .and_then(Value::as_str)
                        };
                        let (Some(path), Some(expression)) = (text("path"), text("expression"))
                        else {
                            continue;
                        };
                        document.expressions.insert(
                            (index, path.trim_start_matches('.').to_owned()),
                            expression.to_owned(),
                        );
                    }
                }
                _ => {
                    let dynamic = record.field("dynamic").unwrap_or(Value::Null);
                    if !dynamic.is_object() {
                        continue;
                    }
                    let type_name = record.field("type_name").unwrap_or(Value::Null);
                    let read = type_name.as_str().and_then(|name| amount(name, values));
                    let (value, literal) = read.unzip();
                    let comment = dynamic
                        .get("documentation")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                        .map(|text| text.chars().take(MAX_COMMENT).collect());
                    let added = Added {
                        record: record.id().to_owned(),
                        value,
                        literal: literal.unwrap_or_default(),
                        comment,
                        order: record
                            .field("order")
                            .as_ref()
                            .and_then(Value::as_u64)
                            .unwrap_or(u64::MAX),
                    };
                    document.added.insert((index, name), added);
                }
            }
        }
        (!document.added.is_empty()).then_some(document)
    }

    /// The object that a design parameter of the document belongs to.
    fn object_of(&self, parameter: &str) -> Option<usize> {
        let key = key_of(parameter);
        let key = key.split_once(':').map_or(key, |(object, _)| object);
        self.keys.get(key).copied()
    }

    /// The property a path names, seen from `own`: a path of one part names a property of `own`,
    /// a longer one a property of the object its first part names, by name and then by label.
    fn resolve(&self, own: Option<usize>, word: &Word<'_>) -> Option<Key> {
        let (object, property) = match word.object {
            Named::Own => (own?, word.path),
            Named::Label(label) => ((*self.labels.get(label)?)?, word.path),
            Named::First => match word.path.split_once('.') {
                None => (own?, word.path),
                Some((first, rest)) => (
                    self.names
                        .get(first)
                        .copied()
                        .or_else(|| self.labels.get(first).copied().flatten())?,
                    rest,
                ),
            },
        };
        let key = (object, property.to_owned());
        self.added.contains_key(&key).then_some(key)
    }

    /// The properties to state: those of every variable set, then those an expression uses.
    fn wanted(&self, ir: &CadIr) -> Vec<Key> {
        let mut out: Vec<Key> = self
            .added
            .keys()
            .filter(|(index, _)| self.objects.get(*index).is_some_and(|object| object.set))
            .cloned()
            .collect();
        out.sort_by_key(|key| (key.0, self.added.get(key).map_or(u64::MAX, |a| a.order)));
        let mut seen: BTreeSet<Key> = out.iter().cloned().collect();
        let mut use_in = |own: Option<usize>, text: &str, out: &mut Vec<Key>| {
            for word in words(text) {
                if let Some(key) = self.resolve(own, &word) {
                    if seen.insert(key.clone()) {
                        out.push(key);
                    }
                }
            }
        };
        for parameter in &ir.design.parameters {
            if let ParameterDefinition::Expression(Expression::Source {
                dialect: ExpressionDialect::FreeCad,
                tokens,
                ..
            }) = &parameter.definition
            {
                let own = self.object_of(parameter.id.as_str());
                for token in tokens {
                    if let ExpressionToken::Text(text) = token {
                        use_in(own, text, &mut out);
                    }
                }
            }
        }
        // The expressions of the properties found name more of them.
        let mut next = 0;
        while let Some(key) = out.get(next).cloned() {
            next += 1;
            if let Some(text) = self.expressions.get(&key) {
                use_in(Some(key.0), text, &mut out);
            }
        }
        out
    }

    /// The name of each parameter: the property's own, with its object's in front where two
    /// objects have a property of that name.
    fn names(&self, keys: &[Key], stated: &[DesignParameter]) -> BTreeMap<Key, String> {
        let mut uses: BTreeMap<&str, usize> = BTreeMap::new();
        for (_, name) in keys {
            let count = uses.entry(name).or_default();
            *count = count.saturating_add(1);
        }
        let mut taken: BTreeSet<String> = stated
            .iter()
            .filter(|parameter| parameter.owner.is_none())
            .filter_map(|parameter| Some(parameter.name.as_ref()?.as_str().to_owned()))
            .collect();
        // A name kept as it is comes before one put together from two.
        let shared = |name: &str| uses.get(name).is_some_and(|count| *count > 1);
        let mut out = BTreeMap::new();
        for qualified in [false, true] {
            for key in keys.iter().filter(|(_, name)| shared(name) == qualified) {
                let object = self.objects.get(key.0).map_or("", |o| o.name.as_str());
                let base = if qualified || taken.contains(&key.1) {
                    format!("{object}_{}", key.1)
                } else {
                    key.1.clone()
                };
                let mut name = base.clone();
                let mut number = 2_u32;
                while !taken.insert(name.clone()) {
                    name = format!("{base}_{number}");
                    number = number.saturating_add(1);
                }
                out.insert(key.clone(), name);
            }
        }
        out
    }
}

/// The attribute of the one value a property holds, when that value has the tag.
fn attribute<'a>(values: &'a [Value], tag: &str, name: &str) -> Option<&'a str> {
    let [value] = values else { return None };
    if value.get("tag").and_then(Value::as_str) != Some(tag) {
        return None;
    }
    value.get("attributes")?.get(name)?.as_str()
}

/// The value of a property a parameter can hold, and that value as neutral expression text.
/// FreeCAD stores lengths in millimeters and angles in degrees.
fn amount(type_name: &str, values: &[Value]) -> Option<((ValueKind, ParameterValue), String)> {
    let number = || {
        attribute(values, "Float", "value")?
            .parse::<f64>()
            .ok()
            .filter(|number| number.is_finite())
    };
    let quantity = |quantity, number: f64| {
        Some((
            ValueKind::Quantity(quantity),
            ParameterValue::Number(FiniteReal::new(number)?),
        ))
    };
    Some(match type_name.strip_prefix("App::Property")? {
        "Length" | "Distance" => {
            let number = number()?;
            (quantity(Quantity::LENGTH, number)?, format!("{number}[mm]"))
        }
        "Angle" => {
            let number = number()?;
            (
                quantity(Quantity::ANGLE, number.to_radians())?,
                format!("{number}[deg]"),
            )
        }
        "Float" | "FloatConstraint" | "Precision" => {
            let number = number()?;
            (quantity(Quantity::REAL, number)?, format!("{number}"))
        }
        "Integer" | "IntegerConstraint" | "Percent" => {
            let number = attribute(values, "Integer", "value")?.parse::<i64>().ok()?;
            (
                (ValueKind::Integer, ParameterValue::Integer(number)),
                number.to_string(),
            )
        }
        "Bool" => {
            let flag = match attribute(values, "Bool", "value")? {
                "true" | "1" => true,
                "false" | "0" => false,
                _ => return None,
            };
            (
                (ValueKind::Boolean, ParameterValue::Boolean(flag)),
                flag.to_string(),
            )
        }
        _ => return None,
    })
}

/// A parameter this module states.
struct Target {
    id: ParameterId,
    kind: ValueKind,
    name: String,
}

struct Linker<'a> {
    document: &'a Document,
    targets: &'a BTreeMap<Key, Target>,
    /// The names of the parameters stated here.
    names: BTreeSet<&'a str>,
}

impl Linker<'_> {
    /// The definition of an added property: the expression that sets it, or its value.
    fn definition(
        &self,
        key: &Key,
        added: &Added,
        kind: &ValueKind,
        value: &ParameterValue,
    ) -> Option<Expression> {
        if let Some(text) = self.document.expressions.get(key) {
            if !text.trim().is_empty() && text.len() <= MAX_TEXT {
                let source = Expression::Source {
                    dialect: ExpressionDialect::FreeCad,
                    tokens: vec![ExpressionToken::Text(text.clone())],
                    unplaced: Vec::new(),
                };
                return Some(
                    self.relink(&source, Some(key.0), Some(kind))
                        .map_or(source, |(linked, _)| linked),
                );
            }
        }
        let node = match value {
            ParameterValue::Boolean(flag) => Node::Boolean(*flag),
            _ => expr::parse(&added.literal, &[], &[]).ok()?,
        };
        Some(Expression::Neutral(Neutral(node)))
    }

    /// The expression with each path to a parameter stated here as a reference, and whether no
    /// other path is left in it. `None` when there is nothing to change.
    fn relink(
        &self,
        expression: &Expression,
        own: Option<usize>,
        kind: Option<&ValueKind>,
    ) -> Option<(Expression, bool)> {
        let Expression::Source {
            dialect: ExpressionDialect::FreeCad,
            tokens,
            unplaced,
        } = expression
        else {
            return None;
        };
        let mut out: Vec<ExpressionToken<ParameterRef>> = Vec::new();
        let mut changed = false;
        let mut complete = true;
        for token in tokens {
            let ExpressionToken::Text(text) = token else {
                out.push(token.clone());
                continue;
            };
            // A path into another document is none of `words`.
            complete &= !text.contains('#');
            let mut plain = String::new();
            let mut at = 0;
            for word in words(text) {
                plain.push_str(text.get(at..word.span.start).unwrap_or_default());
                at = word.span.end;
                let target = self
                    .document
                    .resolve(own, &word)
                    .and_then(|key| self.targets.get(&key));
                if let Some(target) = target {
                    if !plain.is_empty() {
                        out.push(ExpressionToken::Text(std::mem::take(&mut plain)));
                    }
                    out.push(ExpressionToken::Reference(ParameterRef {
                        target: RefTarget::Parameter(target.id.clone()),
                        through: None,
                    }));
                    changed = true;
                    continue;
                }
                let bare = matches!(word.object, Named::First) && !word.path.contains('.');
                if !bare {
                    complete = false;
                }
                // A property of the object itself that is no parameter must not be taken for a
                // parameter of the same name.
                if let (true, Some(object)) = (
                    bare && self.names.contains(word.path),
                    own.and_then(|own| self.document.objects.get(own)),
                ) {
                    plain.push_str(&object.name);
                    plain.push('.');
                    changed = true;
                    complete = false;
                }
                plain.push_str(text.get(word.span.clone()).unwrap_or_default());
            }
            plain.push_str(text.get(at..).unwrap_or_default());
            if !plain.is_empty() {
                out.push(ExpressionToken::Text(plain));
            }
        }
        if !changed {
            return None;
        }
        // Source text holds at least one text token, so a path alone is stated as a tree.
        let mut alone = out.iter().filter(
            |token| !matches!(token, ExpressionToken::Text(text) if text.trim().is_empty()),
        );
        if let (Some(ExpressionToken::Reference(reference)), None) = (alone.next(), alone.next()) {
            let text = kind.and_then(|kind| self.alone(reference, kind))?;
            let node = expr::parse(text, std::slice::from_ref(reference), &[]).ok()?;
            return Some((Expression::Neutral(Neutral(node)), true));
        }
        Some((
            Expression::Source {
                dialect: ExpressionDialect::FreeCad,
                tokens: out,
                unplaced: unplaced.clone(),
            },
            complete,
        ))
    }

    /// A parameter of `kind` set to one parameter alone. FreeCAD reads a plain number in
    /// millimeters or degrees; `None` where the two do not go together.
    fn alone(&self, reference: &ParameterRef, kind: &ValueKind) -> Option<&'static str> {
        let RefTarget::Parameter(id) = &reference.target else {
            return None;
        };
        let from = self
            .targets
            .values()
            .find(|target| target.id == *id)
            .map(|target| &target.kind)?;
        let plain = matches!(from, ValueKind::Integer)
            || matches!(from, ValueKind::Quantity(quantity) if *quantity == Quantity::REAL);
        match kind {
            _ if kind == from => Some("$0"),
            ValueKind::Quantity(quantity) if plain => {
                if *quantity == Quantity::LENGTH {
                    Some("$0 * 1[mm]")
                } else if *quantity == Quantity::ANGLE {
                    Some("$0 * 1[deg]")
                } else if *quantity == Quantity::REAL {
                    Some("$0")
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

/// What the start of a path names.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Named<'a> {
    /// The object that holds the expression: `.Width`.
    Own,
    /// The object with a label: `<<Plate sizes>>.Width`.
    Label(&'a str),
    /// The first part of the path decides: `Width`, `Plate.Width`.
    First,
}

/// A path in FreeCAD expression text.
#[derive(Debug, PartialEq)]
struct Word<'a> {
    span: Range<usize>,
    object: Named<'a>,
    path: &'a str,
}

/// The paths in FreeCAD expression text that can name a property of this document. Numbers with
/// their units, functions, text, indexed paths, and paths into another document are none.
fn words(text: &str) -> Vec<Word<'_>> {
    let first = |c: char| c.is_alphabetic() || c == '_';
    let inner = |c: char| c.is_alphanumeric() || c == '_' || c == '.';
    let rest = |at: usize| text.get(at..).unwrap_or_default();
    // Where the run of path characters that starts at `at` ends.
    let end = |at: usize| {
        rest(at)
            .find(|c: char| !inner(c))
            .map_or(text.len(), |length| at + length)
    };
    let mut out = Vec::new();
    let mut at = 0;
    // A word after a number or a closed group is its unit.
    let mut after_amount = false;
    // A path after `#` is in another document.
    let mut outside = false;
    while let Some(c) = rest(at).chars().next() {
        let start = at;
        let dotted = |at: usize| {
            let mut next = rest(at).chars();
            next.next() == Some('.') && next.next().is_some_and(first)
        };
        let (object, from) = if c.is_whitespace() {
            at += c.len_utf8();
            continue;
        } else if c.is_ascii_digit()
            || c == '.' && rest(at + 1).starts_with(|c: char| c.is_ascii_digit())
        {
            at = number_end(text, at);
            after_amount = true;
            outside = false;
            continue;
        } else if rest(at).starts_with("<<") {
            let Some(length) = rest(at + 2).find(">>") else {
                break;
            };
            let label = rest(at + 2).get(..length).unwrap_or_default();
            at += length + 4;
            if !dotted(at) || label.contains('\\') {
                // Text, a document's label, or a label with an escape: no path here.
                if dotted(at) {
                    at = end(at);
                }
                after_amount = false;
                outside = false;
                continue;
            }
            (Named::Label(label), at + 1)
        } else if first(c) {
            (Named::First, at)
        } else if dotted(at) {
            (Named::Own, at + 1)
        } else {
            after_amount = c == ')';
            outside = c == '#';
            at += c.len_utf8();
            continue;
        };
        at = end(from);
        let path = text.get(from..at).unwrap_or_default();
        let unit = after_amount && object == Named::First && !path.contains('.');
        let next = rest(at).trim_start();
        let skip = unit
            || outside
            || next.starts_with('(')
            || next.starts_with('#')
            || rest(at).starts_with('[');
        after_amount = false;
        outside = false;
        if !skip {
            out.push(Word {
                span: start..at,
                object,
                path,
            });
        }
    }
    out
}

/// Where the number that starts at `at` ends, its exponent included.
fn number_end(text: &str, at: usize) -> usize {
    let digits = |at: usize| {
        text.get(at..)
            .unwrap_or_default()
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .map_or(text.len(), |length| at + length)
    };
    let end = digits(at);
    let tail = text.get(end..).unwrap_or_default();
    let Some(exponent) = tail.strip_prefix(['e', 'E']) else {
        return end;
    };
    let unsigned = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
    if unsigned.starts_with(|c: char| c.is_ascii_digit()) {
        digits(end + 1 + (exponent.len() - unsigned.len()))
    } else {
        end
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    fn paths(text: &str) -> Vec<(Named<'_>, &str)> {
        words(text)
            .into_iter()
            .map(|word| (word.object, word.path))
            .collect()
    }

    #[test]
    fn paths_are_told_from_units_functions_and_text() {
        assert_eq!(
            paths("max(Plate.Width; 2.5e1 mm) / 2 + (3) mm - .Depth * pi"),
            [
                (Named::First, "Plate.Width"),
                (Named::Own, "Depth"),
                (Named::First, "pi"),
            ]
        );
        assert_eq!(
            paths("<<Plate sizes>>.Width + <<text>>"),
            [(Named::Label("Plate sizes"), "Width")]
        );
        assert!(paths("Sketch.Constraints[2] + 4mm").is_empty());
        assert!(paths("Other#Plate.Width + <<Other>>#Plate.Width").is_empty());
        assert!(paths("<<open").is_empty());
    }

    #[test]
    fn spans_cover_the_whole_path() {
        let text = "2 * <<Größe>>.Höhe + Plate.Width";
        let found: Vec<&str> = words(text)
            .into_iter()
            .map(|word| &text[word.span])
            .collect();
        assert_eq!(found, ["<<Größe>>.Höhe", "Plate.Width"]);
    }

    #[test]
    fn values_keep_their_kind_and_unit() {
        let value =
            |tag: &str, text: &str| vec![json!({"tag": tag, "attributes": {"value": text}})];
        let (_, length) = amount(
            "App::PropertyLength",
            &value("Float", "12.6999999999999993"),
        )
        .unwrap();
        assert_eq!(length, "12.7[mm]");
        let ((kind, angle), text) = amount("App::PropertyAngle", &value("Float", "90.0")).unwrap();
        assert_eq!(kind, ValueKind::Quantity(Quantity::ANGLE));
        assert_eq!(text, "90[deg]");
        assert!(matches!(angle, ParameterValue::Number(n)
            if (n.get() - std::f64::consts::FRAC_PI_2).abs() < 1e-12));
        let ((kind, _), text) = amount("App::PropertyInteger", &value("Integer", "3")).unwrap();
        assert_eq!((kind, text.as_str()), (ValueKind::Integer, "3"));
        let ((_, flag), _) = amount("App::PropertyBool", &value("Bool", "true")).unwrap();
        assert_eq!(flag, ParameterValue::Boolean(true));
        assert!(amount("App::PropertyArea", &value("Float", "3.0")).is_none());
        assert!(amount("App::PropertyLength", &value("Float", "nan")).is_none());
    }

    #[test]
    fn an_objects_own_property_is_not_taken_for_a_variable_of_that_name() {
        let object = |name: &str| Object {
            id: format!("fcstd:document:object#{name}"),
            name: name.to_owned(),
            set: true,
        };
        let document = Document {
            objects: vec![object("A"), object("B")],
            keys: BTreeMap::new(),
            names: BTreeMap::from([("A".to_owned(), 0), ("B".to_owned(), 1)]),
            labels: BTreeMap::from([("Twice".to_owned(), None)]),
            added: [0, 1]
                .map(|index| {
                    let added = Added {
                        record: String::new(),
                        value: None,
                        literal: String::new(),
                        comment: None,
                        order: 0,
                    };
                    ((index, "Size".to_owned()), added)
                })
                .into_iter()
                .collect(),
            expressions: BTreeMap::new(),
        };
        let id = ParameterId::mint("fcstd:design:parameter#A:Size").unwrap();
        let target = Target {
            id: id.clone(),
            kind: ValueKind::Quantity(Quantity::LENGTH),
            name: "Size".to_owned(),
        };
        let targets = BTreeMap::from([((0, "Size".to_owned()), target)]);
        let linker = Linker {
            document: &document,
            targets: &targets,
            names: BTreeSet::from(["Size"]),
        };
        let relink = |own, text: &str| {
            let source = Expression::Source {
                dialect: ExpressionDialect::FreeCad,
                tokens: vec![ExpressionToken::Text(text.to_owned())],
                unplaced: Vec::new(),
            };
            linker.relink(&source, Some(own), None)
        };
        let reference = || {
            ExpressionToken::Reference(ParameterRef {
                target: RefTarget::Parameter(id.clone()),
                through: None,
            })
        };
        let source = |tokens| Expression::Source {
            dialect: ExpressionDialect::FreeCad,
            tokens,
            unplaced: Vec::new(),
        };
        let text = |text: &str| ExpressionToken::Text(text.to_owned());
        // B's Size is no parameter, so its name is written out and left unresolved.
        assert_eq!(
            relink(1, "Size + A.Size"),
            Some((source(vec![text("B.Size + "), reference()]), false))
        );
        assert_eq!(
            relink(0, "2 * Size"),
            Some((source(vec![text("2 * "), reference()]), true))
        );
        // Two objects have this label.
        assert_eq!(relink(0, "2 * <<Twice>>.Size"), None);
    }

    #[test]
    fn only_the_note_about_a_linked_expression_is_answered() {
        let linked = BTreeSet::from(["fcstd:design:parameter#Pad:Length".to_owned()]);
        let code = "fcstd/parameter.dependency-dropped";
        let note = |id: &str| {
            format!("FCStd parameter {id} has dependencies in A.B without source reference tokens")
        };
        assert!(answered(
            &linked,
            code,
            &note("fcstd:design:parameter#Pad:Length")
        ));
        assert!(!answered(
            &linked,
            code,
            &note("fcstd:design:parameter#Pad:Length2")
        ));
        assert!(!answered(
            &linked,
            "fcstd/other",
            &note("fcstd:design:parameter#Pad:Length")
        ));
    }
}
