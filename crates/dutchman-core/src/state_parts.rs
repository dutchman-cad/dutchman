//! Sampled state rows, each distinct part held once.
//!
//! A step's input and result topology rows list the sampled faces and edges of a whole state,
//! and one step changes few of them. The document holds each distinct entry of the large
//! lists once, in `model.input_topology_parts`, and a row's list names the entries it holds.
//! A reader of those lists takes the row whole with [`whole`], which builds one row at a time.

use std::borrow::Cow;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::Hasher;

use serde::Serialize as _;
use serde_json::{Map, Value};

/// The model arena that holds the entries the rows share.
pub const ARENA: &str = "input_topology_parts";

/// The lists of a row whose entries are shared. A reader of one of them takes the row whole.
const SHARED: [&str; 5] = [
    "edge_geometry",
    "entity_names",
    "face_geometry",
    "face_owners",
    "unsampled_faces",
];

/// The rows inside an input row that state the state after its step: a shell, or a fillet or
/// chamfer whose picks are read from it.
const NESTED: [&str; 2] = ["shell_result", "blend_result"];

/// The key of a list that names shared entries in place of holding them.
const HELD: &str = "parts";

/// The fields of a spline surface that hold its poles.
const POLES: [&str; 2] = ["control_points", "poles"];

/// Writes the poles of every spline in the sampled `surface` as one JSON text. As JSON values
/// each pole is an object of its own, many times the size of its numbers, and a state can hold
/// a large spline for every face. [`same_surface`] compares a surface in either form.
pub(crate) fn pack_poles(surface: &mut Value) {
    match surface {
        Value::Object(fields) => {
            for (key, value) in fields.iter_mut() {
                if POLES.contains(&key.as_str()) && !value.is_string() {
                    if let Some(text) = poles_text(value) {
                        *value = Value::String(text);
                    }
                } else {
                    pack_poles(value);
                }
            }
        }
        Value::Array(entries) => entries.iter_mut().for_each(pack_poles),
        _ => {}
    }
}

/// Whether two statements of a surface are equal, where each may hold its poles as values or
/// as the text a sample holds.
pub fn same_surface(first: &Value, second: &Value) -> bool {
    match (first, second) {
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter().all(|(key, x)| {
                    b.get(key).is_some_and(|y| match (x, y) {
                        (Value::String(text), poles) | (poles, Value::String(text))
                            if POLES.contains(&key.as_str()) && !poles.is_string() =>
                        {
                            poles_text(poles).as_ref() == Some(text)
                        }
                        _ => same_surface(x, y),
                    })
                })
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same_surface(x, y))
        }
        _ => first == second,
    }
}

/// `poles` as JSON text. Equal values have equal texts: both zeros are written alike.
fn poles_text(poles: &Value) -> Option<String> {
    use serde_json::ser::Formatter as _;
    struct Plain;
    impl serde_json::ser::Formatter for Plain {
        fn write_f64<W: ?Sized + std::io::Write>(
            &mut self,
            writer: &mut W,
            value: f64,
        ) -> std::io::Result<()> {
            let value = if value == 0.0 { 0.0 } else { value };
            serde_json::ser::CompactFormatter.write_f64(writer, value)
        }
    }
    let mut text = Vec::new();
    poles
        .serialize(&mut serde_json::Serializer::with_formatter(
            &mut text, Plain,
        ))
        .ok()?;
    String::from_utf8(text).ok()
}

/// The distinct entries of the rows built so far.
#[derive(Default)]
pub(crate) struct Parts {
    entries: Vec<Value>,
    places: HashMap<u64, Vec<usize>>,
}

impl Parts {
    /// The store a model holds, for reading its rows. No more rows are shared into it.
    pub(crate) fn from_entries(entries: Vec<Value>) -> Self {
        Self {
            entries,
            places: HashMap::new(),
        }
    }

    /// Moves the entries of the large lists of `row` into the store.
    pub(crate) fn share(&mut self, row: &mut Value) {
        let Some(fields) = row.as_object_mut() else {
            return;
        };
        for key in SHARED {
            let Some(Value::Array(list)) = fields.get_mut(key) else {
                continue;
            };
            if list.is_empty() {
                continue;
            }
            let held: Vec<Value> = std::mem::take(list)
                .into_iter()
                .map(|entry| Value::from(self.place(entry)))
                .collect();
            fields.insert(
                key.to_owned(),
                Value::Object(Map::from_iter([(HELD.to_owned(), Value::Array(held))])),
            );
        }
        for key in NESTED {
            if let Some(nested) = fields.get_mut(key) {
                self.share(nested);
            }
        }
    }

    fn place(&mut self, entry: Value) -> usize {
        let places = self.places.entry(hash(&entry)).or_default();
        if let Some(at) = places
            .iter()
            .copied()
            .find(|at| self.entries.get(*at) == Some(&entry))
        {
            return at;
        }
        let at = self.entries.len();
        places.push(at);
        self.entries.push(entry);
        at
    }

    /// Numbers the entries in the order `rows`, which hold all that is in use, name them.
    pub(crate) fn follow<'r>(&mut self, rows: impl Iterator<Item = &'r mut Value>) {
        let mut old: Vec<Option<Value>> = std::mem::take(&mut self.entries)
            .into_iter()
            .map(Some)
            .collect();
        let mut numbers: Vec<Option<usize>> = vec![None; old.len()];
        for row in rows {
            self.follow_row(row, &mut old, &mut numbers);
        }
        for places in self.places.values_mut() {
            *places = places
                .iter()
                .filter_map(|at| numbers.get(*at).copied().flatten())
                .collect();
        }
        self.places.retain(|_, places| !places.is_empty());
    }

    fn follow_row(
        &mut self,
        row: &mut Value,
        old: &mut [Option<Value>],
        numbers: &mut [Option<usize>],
    ) {
        let Some(fields) = row.as_object_mut() else {
            return;
        };
        for key in SHARED {
            let places = fields
                .get_mut(key)
                .and_then(|list| list.get_mut(HELD))
                .and_then(Value::as_array_mut);
            for place in places.into_iter().flatten() {
                let at = place.as_u64().and_then(|at| usize::try_from(at).ok());
                let Some(number) = at.and_then(|at| numbers.get_mut(at)) else {
                    continue;
                };
                if number.is_none() {
                    let entry = at.and_then(|at| old.get_mut(at)).and_then(Option::take);
                    *number = entry.map(|entry| {
                        self.entries.push(entry);
                        self.entries.len().saturating_sub(1)
                    });
                }
                if let Some(number) = *number {
                    *place = Value::from(number);
                }
            }
        }
        for key in NESTED {
            if let Some(nested) = fields.get_mut(key) {
                self.follow_row(nested, old, numbers);
            }
        }
    }

    /// [`whole`], while the store is still being built.
    pub(crate) fn whole<'a>(&self, row: &'a Value) -> Cow<'a, Value> {
        unpacked(&self.entries, row)
    }

    /// The number of entries held.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    /// The store, as the model holds it.
    pub(crate) fn into_entries(self) -> Vec<Value> {
        self.entries
    }
}

/// A hash of an entry's JSON text, without writing the text out.
fn hash(value: &Value) -> u64 {
    struct Sink(DefaultHasher);
    impl std::io::Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.write(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut sink = Sink(DefaultHasher::new());
    // The sink does not fail, and a `Value` always serializes.
    let _ = serde_json::to_writer(&mut sink, value);
    sink.0.finish()
}

/// `row` of `model`'s input or result topologies with every list in place. A row that holds
/// its own lists is returned as it is.
pub fn whole<'a>(model: &Value, row: &'a Value) -> Cow<'a, Value> {
    let entries = model
        .get(ARENA)
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    unpacked(entries, row)
}

/// The entries of the list `key` of `row`, borrowed from the row or from `model`'s store.
pub fn list<'a>(model: &'a Value, row: &'a Value, key: &str) -> Option<Vec<&'a Value>> {
    let list = row.get(key)?;
    if let Some(list) = list.as_array() {
        return Some(list.iter().collect());
    }
    let entries = model.get(ARENA)?.as_array()?;
    Some(
        held(list)?
            .iter()
            .filter_map(|at| entries.get(usize::try_from(at.as_u64()?).ok()?))
            .collect(),
    )
}

/// The entry numbers of a list that names shared entries.
fn held(list: &Value) -> Option<&Vec<Value>> {
    list.get(HELD).and_then(Value::as_array)
}

fn shares(row: &Value) -> bool {
    SHARED
        .iter()
        .any(|key| row.get(key).and_then(held).is_some())
        || NESTED.iter().any(|key| row.get(key).is_some_and(shares))
}

fn unpacked<'a>(entries: &[Value], row: &'a Value) -> Cow<'a, Value> {
    let Some(fields) = row.as_object().filter(|_| shares(row)) else {
        return Cow::Borrowed(row);
    };
    let out = fields.iter().map(|(key, value)| {
        let list = SHARED
            .contains(&key.as_str())
            .then(|| held(value))
            .flatten();
        let value = if let Some(places) = list {
            Value::Array(
                places
                    .iter()
                    .filter_map(|at| entries.get(usize::try_from(at.as_u64()?).ok()?))
                    .cloned()
                    .collect(),
            )
        } else if NESTED.contains(&key.as_str()) {
            unpacked(entries, value).into_owned()
        } else {
            value.clone()
        };
        (key.clone(), value)
    });
    Cow::Owned(Value::Object(out.collect()))
}

/// Puts every list of the topology rows of `document` back in place and drops the store, for
/// a caller that edits the rows.
pub fn unshare(document: &mut Value) {
    let Some(model) = document.get_mut("model").and_then(Value::as_object_mut) else {
        return;
    };
    let Some(Value::Array(entries)) = model.remove(ARENA) else {
        return;
    };
    for arena in ["feature_input_topologies", "feature_result_topologies"] {
        for row in model
            .get_mut(arena)
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Cow::Owned(full) = unpacked(&entries, row) {
                *row = full;
            }
        }
    }
}

#[cfg(test)]
mod tests;
