//! The JSON form of a value with its texts only.
//!
//! Following which rows of a document name which needs the names, not the numbers. A detailed
//! part's numbers take several times the room, so they are dropped as they are written instead
//! of being stored first.

use serde::ser::{self, Serialize};
use serde_json::{Error, Map, Value};

/// [`only_texts`] of `serde_json::to_value(value)`, without storing what it leaves out.
/// `None` when `value` holds no text.
///
/// # Errors
/// Returns an error if the value cannot be serialized.
pub(crate) fn to_texts<T: Serialize + ?Sized>(value: &T) -> Result<Option<Value>, Error> {
    value.serialize(Texts)
}

/// `value` without its numbers, truth values and nulls, and without the lists and objects that
/// hold nothing else.
pub(crate) fn only_texts(value: Value) -> Option<Value> {
    match value {
        Value::String(_) => Some(value),
        Value::Array(values) => list(values.into_iter().filter_map(only_texts).collect()),
        Value::Object(fields) => object(
            fields
                .into_iter()
                .filter_map(|(name, value)| Some((name, only_texts(value)?)))
                .collect(),
        ),
        Value::Null | Value::Bool(_) | Value::Number(_) => None,
    }
}

fn list(values: Vec<Value>) -> Option<Value> {
    (!values.is_empty()).then_some(Value::Array(values))
}

fn object(fields: Map<String, Value>) -> Option<Value> {
    (!fields.is_empty()).then_some(Value::Object(fields))
}

/// `value` as serde writes the content of an enum's variant.
fn tagged(variant: Option<&'static str>, value: Option<Value>) -> Option<Value> {
    match variant {
        Some(name) => object(Map::from_iter([(name.to_owned(), value?)])),
        None => value,
    }
}

struct Texts;

struct List {
    variant: Option<&'static str>,
    values: Vec<Value>,
}

struct Object {
    variant: Option<&'static str>,
    key: Option<String>,
    fields: Map<String, Value>,
}

impl List {
    fn of(variant: Option<&'static str>) -> Self {
        Self {
            variant,
            values: Vec::new(),
        }
    }

    fn push<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.values.extend(to_texts(value)?);
        Ok(())
    }

    fn finish(self) -> Option<Value> {
        tagged(self.variant, list(self.values))
    }
}

impl Object {
    fn of(variant: Option<&'static str>) -> Self {
        Self {
            variant,
            key: None,
            fields: Map::new(),
        }
    }

    fn insert<T: Serialize + ?Sized>(&mut self, key: &str, value: &T) -> Result<(), Error> {
        if let Some(value) = to_texts(value)? {
            self.fields.insert(key.to_owned(), value);
        }
        Ok(())
    }

    fn finish(self) -> Option<Value> {
        tagged(self.variant, object(self.fields))
    }
}

macro_rules! no_text {
    ($($method:ident: $ty:ty),* $(,)?) => {
        $(fn $method(self, _: $ty) -> Result<Self::Ok, Error> {
            Ok(None)
        })*
    };
}

impl ser::Serializer for Texts {
    type Ok = Option<Value>;
    type Error = Error;
    type SerializeSeq = List;
    type SerializeTuple = List;
    type SerializeTupleStruct = List;
    type SerializeTupleVariant = List;
    type SerializeMap = Object;
    type SerializeStruct = Object;
    type SerializeStructVariant = Object;

    no_text! {
        serialize_bool: bool,
        serialize_i8: i8,
        serialize_i16: i16,
        serialize_i32: i32,
        serialize_i64: i64,
        serialize_i128: i128,
        serialize_u8: u8,
        serialize_u16: u16,
        serialize_u32: u32,
        serialize_u64: u64,
        serialize_u128: u128,
        serialize_f32: f32,
        serialize_f64: f64,
        serialize_bytes: &[u8],
        serialize_unit_struct: &'static str,
    }

    fn serialize_char(self, value: char) -> Result<Self::Ok, Error> {
        Ok(Some(Value::String(value.to_string())))
    }

    fn serialize_str(self, value: &str) -> Result<Self::Ok, Error> {
        Ok(Some(Value::String(value.to_owned())))
    }

    fn serialize_none(self) -> Result<Self::Ok, Error> {
        Ok(None)
    }

    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<Self::Ok, Error> {
        value.serialize(self)
    }

    fn serialize_unit(self) -> Result<Self::Ok, Error> {
        Ok(None)
    }

    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
    ) -> Result<Self::Ok, Error> {
        self.serialize_str(variant)
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        value: &T,
    ) -> Result<Self::Ok, Error> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<Self::Ok, Error> {
        Ok(tagged(Some(variant), value.serialize(self)?))
    }

    fn serialize_seq(self, _: Option<usize>) -> Result<List, Error> {
        Ok(List::of(None))
    }

    fn serialize_tuple(self, _: usize) -> Result<List, Error> {
        Ok(List::of(None))
    }

    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> Result<List, Error> {
        Ok(List::of(None))
    }

    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<List, Error> {
        Ok(List::of(Some(variant)))
    }

    fn serialize_map(self, _: Option<usize>) -> Result<Object, Error> {
        Ok(Object::of(None))
    }

    fn serialize_struct(self, _: &'static str, _: usize) -> Result<Object, Error> {
        Ok(Object::of(None))
    }

    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<Object, Error> {
        Ok(Object::of(Some(variant)))
    }
}

macro_rules! lists {
    ($($kind:ident: $method:ident),* $(,)?) => {
        $(impl ser::$kind for List {
            type Ok = Option<Value>;
            type Error = Error;

            fn $method<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
                self.push(value)
            }

            fn end(self) -> Result<Self::Ok, Error> {
                Ok(self.finish())
            }
        })*
    };
}

lists! {
    SerializeSeq: serialize_element,
    SerializeTuple: serialize_element,
    SerializeTupleStruct: serialize_field,
    SerializeTupleVariant: serialize_field,
}

macro_rules! objects {
    ($($kind:ident),* $(,)?) => {
        $(impl ser::$kind for Object {
            type Ok = Option<Value>;
            type Error = Error;

            fn serialize_field<T: Serialize + ?Sized>(
                &mut self,
                key: &'static str,
                value: &T,
            ) -> Result<(), Error> {
                self.insert(key, value)
            }

            fn end(self) -> Result<Self::Ok, Error> {
                Ok(self.finish())
            }
        })*
    };
}

objects!(SerializeStruct, SerializeStructVariant);

impl ser::SerializeMap for Object {
    type Ok = Option<Value>;
    type Error = Error;

    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), Error> {
        // As JSON writes a key: a text as it is, a number or truth value as its text.
        self.key = Some(match serde_json::to_value(key)? {
            Value::String(key) => key,
            other => other.to_string(),
        });
        Ok(())
    }

    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        let key = self
            .key
            .take()
            .ok_or_else(|| <Error as ser::Error>::custom("a map value has no key"))?;
        self.insert(&key, value)
    }

    fn end(self) -> Result<Self::Ok, Error> {
        Ok(self.finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(serde::Serialize)]
    enum Kind {
        Unit,
        Named(&'static str),
        Counted(u8),
        Pair(&'static str, f64),
        Fields { name: char, size: f64 },
    }

    #[derive(serde::Serialize)]
    struct Row {
        id: &'static str,
        kinds: Vec<Kind>,
        #[serde(flatten)]
        more: BTreeMap<String, Option<&'static str>>,
        numbered: BTreeMap<u8, &'static str>,
        point: [f64; 3],
        nothing: Option<()>,
    }

    #[test]
    fn texts_are_those_of_the_full_json() {
        let row = Row {
            id: "row#1",
            kinds: vec![
                Kind::Unit,
                Kind::Named("a"),
                Kind::Counted(3),
                Kind::Pair("b", 1.5),
                Kind::Fields {
                    name: 'c',
                    size: 2.0,
                },
            ],
            more: BTreeMap::from([("next".into(), Some("row#2")), ("last".into(), None)]),
            numbered: BTreeMap::from([(7, "seven")]),
            point: [0.0, 1.0, 2.0],
            nothing: None,
        };
        let texts = to_texts(&row).unwrap();
        assert_eq!(texts, only_texts(serde_json::to_value(&row).unwrap()));
        assert_eq!(
            texts.unwrap(),
            serde_json::json!({
                "id": "row#1",
                "kinds": ["Unit", {"Named": "a"}, {"Pair": ["b"]}, {"Fields": {"name": "c"}}],
                "next": "row#2",
                "numbered": {"7": "seven"},
            })
        );
        assert_eq!(to_texts(&[1.0, 2.0]).unwrap(), None);
    }
}
