//! The texts a record writes as JSON values, without building the JSON.

use serde::ser::{self, Serialize, Serializer};
use serde_json::Error;

/// Calls `read` with every text `value` has as a value in its JSON, at any depth. The names of
/// fields and the keys of maps are no values.
pub(crate) fn each_text<T: Serialize + ?Sized>(
    value: &T,
    read: &mut dyn FnMut(&str),
) -> Result<(), Error> {
    value.serialize(&mut Texts { read })
}

struct Texts<'r> {
    read: &'r mut dyn FnMut(&str),
}

/// Values that hold no text.
macro_rules! no_text {
    ($($name:ident: $ty:ty),* $(,)?) => {
        $(fn $name(self, _: $ty) -> Result<(), Error> { Ok(()) })*
    };
}

impl Serializer for &mut Texts<'_> {
    type Ok = ();
    type Error = Error;
    type SerializeSeq = Self;
    type SerializeTuple = Self;
    type SerializeTupleStruct = Self;
    type SerializeTupleVariant = Self;
    type SerializeMap = Self;
    type SerializeStruct = Self;
    type SerializeStructVariant = Self;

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

    fn serialize_char(self, value: char) -> Result<(), Error> {
        self.serialize_str(value.encode_utf8(&mut [0; 4]))
    }

    fn serialize_str(self, value: &str) -> Result<(), Error> {
        (self.read)(value);
        Ok(())
    }

    fn serialize_none(self) -> Result<(), Error> {
        Ok(())
    }

    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<(), Error> {
        value.serialize(self)
    }

    fn serialize_unit(self) -> Result<(), Error> {
        Ok(())
    }

    /// JSON writes a variant without data as its name.
    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
    ) -> Result<(), Error> {
        self.serialize_str(variant)
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        value.serialize(self)
    }

    fn serialize_seq(self, _: Option<usize>) -> Result<Self, Error> {
        Ok(self)
    }

    fn serialize_tuple(self, _: usize) -> Result<Self, Error> {
        Ok(self)
    }

    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> Result<Self, Error> {
        Ok(self)
    }

    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self, Error> {
        Ok(self)
    }

    fn serialize_map(self, _: Option<usize>) -> Result<Self, Error> {
        Ok(self)
    }

    fn serialize_struct(self, _: &'static str, _: usize) -> Result<Self, Error> {
        Ok(self)
    }

    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self, Error> {
        Ok(self)
    }
}

/// The parts of a list, however serde calls them.
macro_rules! items {
    ($($kind:ident::$name:ident),* $(,)?) => {
        $(impl ser::$kind for &mut Texts<'_> {
            type Ok = ();
            type Error = Error;

            fn $name<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
                value.serialize(&mut **self)
            }

            fn end(self) -> Result<(), Error> {
                Ok(())
            }
        })*
    };
}

items! {
    SerializeSeq::serialize_element,
    SerializeTuple::serialize_element,
    SerializeTupleStruct::serialize_field,
    SerializeTupleVariant::serialize_field,
}

/// The fields of a record.
macro_rules! fields {
    ($($kind:ident),* $(,)?) => {
        $(impl ser::$kind for &mut Texts<'_> {
            type Ok = ();
            type Error = Error;

            fn serialize_field<T: Serialize + ?Sized>(
                &mut self,
                _: &'static str,
                value: &T,
            ) -> Result<(), Error> {
                value.serialize(&mut **self)
            }

            fn end(self) -> Result<(), Error> {
                Ok(())
            }
        })*
    };
}

fields!(SerializeStruct, SerializeStructVariant);

impl ser::SerializeMap for &mut Texts<'_> {
    type Ok = ();
    type Error = Error;

    fn serialize_key<T: Serialize + ?Sized>(&mut self, _: &T) -> Result<(), Error> {
        Ok(())
    }

    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        value.serialize(&mut **self)
    }

    fn end(self) -> Result<(), Error> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::collections::BTreeMap;

    use serde::Serialize;
    use serde_json::Value;

    use super::each_text;

    #[derive(Serialize)]
    enum Kind {
        Plain,
        One(String),
        Two(char, u8),
        #[serde(rename_all = "camelCase")]
        Named {
            some_field: &'static str,
        },
    }

    #[derive(Serialize)]
    #[serde(tag = "kind", content = "value", rename_all = "snake_case")]
    enum Tagged {
        NoValue,
        Id(String),
    }

    #[derive(Serialize)]
    struct Row {
        id: String,
        kinds: Vec<Kind>,
        tagged: (Tagged, Tagged),
        by_key: BTreeMap<String, Option<String>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        absent: Option<String>,
        size: f64,
        value: Value,
    }

    fn texts_of(value: &Value, found: &mut Vec<String>) {
        match value {
            Value::String(text) => found.push(text.clone()),
            Value::Array(values) => values.iter().for_each(|value| texts_of(value, found)),
            Value::Object(values) => values.values().for_each(|value| texts_of(value, found)),
            _ => {}
        }
    }

    #[test]
    fn the_texts_are_those_of_the_json() {
        let row = Row {
            id: "row".to_owned(),
            kinds: vec![
                Kind::Plain,
                Kind::One("one".to_owned()),
                Kind::Two('c', 2),
                Kind::Named {
                    some_field: "field",
                },
            ],
            tagged: (Tagged::NoValue, Tagged::Id("id".to_owned())),
            by_key: BTreeMap::from([
                ("a key".to_owned(), Some("under a key".to_owned())),
                ("empty".to_owned(), None),
            ]),
            absent: None,
            size: 1.5,
            value: serde_json::json!({"inner key": ["inner", null, 4, true]}),
        };
        let mut found = Vec::new();
        each_text(&row, &mut |text| found.push(text.to_owned())).unwrap();
        let mut expected = Vec::new();
        texts_of(&serde_json::to_value(&row).unwrap(), &mut expected);
        found.sort();
        expected.sort();
        assert_eq!(found, expected);
        assert!(found.iter().any(|text| text == "Plain"));
        assert!(!found.iter().any(|text| text == "a key"));
    }
}
