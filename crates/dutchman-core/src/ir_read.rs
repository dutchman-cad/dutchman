//! Read boundary for one decoded document, independent of the public CADIR wire.
//!
//! This is deliberately internal and unused by converters during the staged port.
//! Keep model records, stored geometry, and authoring design distinct. In particular,
//! model history and design history are alternative readings, never additive arenas.
//! Operation readers will supply scope ownership and completeness checks in later
//! slices; this boundary does not infer timeline order from arena order.

use cadmpeg_ir::CadIr;
use serde_json::Value;

/// An immutable snapshot including the legacy arenas omitted by CADIR serialization.
/// Taking the snapshot never projects design records back into the decoded model.
pub struct ReadView {
    document: Value,
}

/// One explicit layer of the document. Rows retain their wire shape and arena order.
#[derive(Clone, Copy)]
pub(crate) struct Layer<'a> {
    value: Option<&'a Value>,
}

impl<'a> Layer<'a> {
    /// An absent arena is empty; a scalar or map is not interpreted as an arena.
    pub(crate) fn rows(self, arena: &str) -> &'a [Value] {
        self.value
            .and_then(|value| value.get(arena))
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice)
    }

    pub(crate) fn arenas(self) -> impl Iterator<Item = &'a [Value]> {
        self.value
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|map| map.values())
            .filter_map(Value::as_array)
            .map(Vec::as_slice)
    }

    /// Preserve the distinction between omitted and unreadable model arenas.
    pub(crate) fn record_rows(self, arena: &str) -> Result<&'a [Value], ()> {
        match self.value.and_then(|value| value.get(arena)) {
            None => Ok(&[]),
            Some(Value::Array(rows)) => Ok(rows),
            Some(_) => Err(()),
        }
    }

    /// Match existing row readers: the first row wins when IDs are repeated.
    /// Do not build a map that silently makes the last row authoritative.
    pub(crate) fn find(self, arena: &str, id: &str) -> Option<&'a Value> {
        self.rows(arena)
            .iter()
            .find(|row| row.get("id").and_then(Value::as_str) == Some(id))
    }
}

/// Which complete reader supplied the scope. This is not a public report field.
#[derive(Debug, PartialEq, Eq)]
pub enum Source {
    Legacy,
    Design,
}

/// A scope is read atomically: no prefix from a failed design read survives.
#[derive(Debug, PartialEq, Eq)]
pub struct ScopeRead<T, E> {
    pub rows: Vec<T>,
    pub source: Source,
    pub fallback: Option<Fallback<E>>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Fallback<E> {
    MissingScope,
    AmbiguousScope,
    EmptyDesign,
    Incomplete(E),
}

/// Explicit input to a future scoped reader. Neither layer is merged or mutated.
#[derive(Clone, Copy)]
pub struct Scope<'a> {
    pub(crate) definition: &'a str,
    pub(crate) model: Layer<'a>,
    pub(crate) geometry: Layer<'a>,
    pub(crate) design: Layer<'a>,
}

impl ReadView {
    #[cfg(any(test, feature = "design-port-tests"))]
    pub fn from_test_document(document: Value) -> Self {
        Self { document }
    }

    /// A view of an already written document.
    pub(crate) fn from_document(document: Value) -> Self {
        Self { document }
    }

    pub(crate) fn new(ir: &CadIr) -> Result<Self, serde_json::Error> {
        Ok(Self {
            document: crate::ir_wire::to_value(ir)?,
        })
    }

    pub(crate) fn model(&self) -> Layer<'_> {
        self.layer("model")
    }

    pub(crate) fn geometry(&self) -> Layer<'_> {
        self.layer("geometry")
    }

    pub(crate) fn design(&self) -> Layer<'_> {
        self.layer("design")
    }

    pub(crate) fn has_native_namespace(&self, name: &str) -> bool {
        self.document
            .get("native")
            .and_then(|native| native.get(name))
            .is_some()
    }

    fn layer(&self, name: &str) -> Layer<'_> {
        Layer {
            value: self.document.get(name),
        }
    }

    fn scope<'a>(&'a self, definition: &'a str) -> Scope<'a> {
        Scope {
            definition,
            model: self.model(),
            geometry: self.geometry(),
            design: self.design(),
        }
    }

    /// Default reading has no dependency on the presence or readability of design.
    /// The reader owns legacy scope selection, including unowned root history.
    pub(crate) fn read<'a, T>(
        &'a self,
        definition: &'a str,
        legacy: impl FnOnce(Scope<'a>) -> Vec<T>,
    ) -> ScopeRead<T, std::convert::Infallible> {
        ScopeRead {
            rows: legacy(self.scope(definition)),
            source: Source::Legacy,
            fallback: None,
        }
    }

    /// Experimental complete-read transaction for exactly one definition.
    ///
    /// The design reader receives the unique scope record and must validate all
    /// membership, ordering, operands, ownership, configurations and bounds needed
    /// for its operation reader. It must return Err for any unsupported or missing
    /// fact, even after reading a valid prefix. Ok must mean a complete scope, not
    /// just the features the reader recognizes. An empty result always falls back.
    ///
    /// No timeline walker or operation projection lives here. Those readers must
    /// pass their parity gates before any converter can call this method.
    pub(crate) fn read_design_first<'a, T, E>(
        &'a self,
        definition: &'a str,
        legacy: impl FnOnce(Scope<'a>) -> Vec<T>,
        design: impl FnOnce(Scope<'a>, &'a Value) -> Result<Vec<T>, E>,
    ) -> ScopeRead<T, E> {
        let scope = self.scope(definition);
        let mut matching = scope
            .design
            .rows("scopes")
            .iter()
            .filter(|row| row.get("definition").and_then(Value::as_str) == Some(definition));
        let fallback = match (matching.next(), matching.next()) {
            (None, _) => Fallback::MissingScope,
            (Some(_), Some(_)) => Fallback::AmbiguousScope,
            (Some(record), None) => match design(scope, record) {
                Ok(rows) if !rows.is_empty() => {
                    return ScopeRead {
                        rows,
                        source: Source::Design,
                        fallback: None,
                    };
                }
                Ok(_) => Fallback::EmptyDesign,
                Err(reason) => Fallback::Incomplete(reason),
            },
        };
        ScopeRead {
            rows: legacy(scope),
            source: Source::Legacy,
            fallback: Some(fallback),
        }
    }
}

#[cfg(test)]
mod tests;
