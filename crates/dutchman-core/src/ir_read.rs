//! Read boundary for one decoded document, independent of the public CADIR wire.
//!
//! The design layer is the only source of history: a reader either reads one scope completely
//! or declines it with a reason, and never returns a prefix.

use cadmpeg_ir::CadIr;
use serde_json::Value;

/// An immutable snapshot of the document as the wire shows it. One made by [`ReadView::new`]
/// has the design rows only.
pub struct ReadView {
    document: Value,
    whole: bool,
}

/// One explicit layer of the document. Rows retain their wire shape and arena order.
#[derive(Clone, Copy)]
pub(crate) struct Layer<'a> {
    value: Option<&'a Value>,
    left_out: LeftOut,
}

/// What a layer lacks because its view was made without it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LeftOut {
    Nothing,
    /// The records that the evaluations store: their rows say only what they evaluate.
    StoredStates,
    Everything,
}

impl LeftOut {
    /// A debug build panics here, so that a test shows a reader that takes rows which were left
    /// out for rows the document doesn't have.
    fn assert_has(self, arena: Option<&str>) {
        let asked_for_it = match self {
            Self::Nothing => false,
            Self::StoredStates => arena.is_none_or(|arena| arena == "evaluations"),
            Self::Everything => true,
        };
        debug_assert!(
            !asked_for_it,
            "ReadView::new leaves this out: {}",
            arena.unwrap_or("every arena of a layer")
        );
    }
}

impl<'a> Layer<'a> {
    pub(crate) fn arenas(self) -> impl Iterator<Item = &'a [Value]> {
        self.left_out.assert_has(None);
        self.value
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|map| map.values())
            .filter_map(Value::as_array)
            .map(Vec::as_slice)
    }

    /// An absent arena is empty; a scalar or map is not interpreted as an arena.
    pub(crate) fn rows(self, arena: &str) -> &'a [Value] {
        self.left_out.assert_has(Some(arena));
        self.value
            .and_then(|value| value.get(arena))
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice)
    }
}

/// Which complete reader supplied the scope. This is not a public report field.
#[derive(Debug, PartialEq, Eq)]
pub enum Source {
    /// The design layer could not be read completely; no rows, and the fallback says why.
    Declined,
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

/// What a scope reader sees: the definition and the design layer, unmerged.
#[derive(Clone, Copy)]
pub struct Scope<'a> {
    pub(crate) definition: &'a str,
    pub(crate) model: Layer<'a>,
    pub(crate) design: Layer<'a>,
    pub(crate) geometry: Layer<'a>,
}

impl ReadView {
    #[cfg(test)]
    pub fn from_test_document(document: Value) -> Self {
        Self {
            document,
            whole: true,
        }
    }

    /// A view of an already written document.
    pub(crate) fn from_document(document: Value) -> Self {
        Self {
            document,
            whole: true,
        }
    }

    /// The document this view reads.
    pub(crate) fn document(&self) -> &Value {
        debug_assert!(self.whole, "ReadView::new has the design rows only");
        &self.document
    }

    /// The document, handed back.
    pub(crate) fn into_document(self) -> Value {
        debug_assert!(self.whole, "ReadView::new has the design rows only");
        self.document
    }

    /// A view of the design rows of `ir`, for the readers of its steps and parameters. They use
    /// neither the model nor the geometry of the stored states, and as JSON those can take more
    /// memory than all the rest of a conversion.
    pub(crate) fn new(ir: &CadIr) -> Result<Self, serde_json::Error> {
        let design = crate::design_history::history_design(ir)?;
        Ok(Self {
            document: serde_json::json!({ "design": design }),
            whole: false,
        })
    }

    pub(crate) fn model(&self) -> Layer<'_> {
        self.layer("model")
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

    /// The rows of one arena of a format's native namespace.
    pub(crate) fn native_rows(&self, format: &str, arena: &str) -> &[Value] {
        self.document
            .get("native")
            .and_then(|native| native.get(format))
            .and_then(|namespace| namespace.get(arena))
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice)
    }

    fn layer(&self, name: &str) -> Layer<'_> {
        Layer {
            value: self.document.get(name),
            left_out: match name {
                _ if self.whole => LeftOut::Nothing,
                "design" => LeftOut::StoredStates,
                _ => LeftOut::Everything,
            },
        }
    }

    fn scope<'a>(&'a self, definition: &'a str) -> Scope<'a> {
        Scope {
            definition,
            model: self.model(),
            design: self.design(),
            geometry: self.layer("geometry"),
        }
    }

    /// A complete-read transaction for exactly one definition.
    ///
    /// The design reader receives the unique scope record and must validate all
    /// membership, ordering, operands, ownership, configurations and bounds needed
    /// for its operation reader. It must return Err for any unsupported or missing
    /// fact, even after reading a valid prefix. Ok must mean a complete scope, not
    /// just the features the reader recognizes. An empty result is declined.
    pub(crate) fn read_design_first<'a, T, E>(
        &'a self,
        definition: &'a str,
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
            rows: Vec::new(),
            source: Source::Declined,
            fallback: Some(fallback),
        }
    }
}

#[cfg(test)]
mod tests;
