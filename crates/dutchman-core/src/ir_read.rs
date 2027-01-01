//! Read boundary for one decoded document, independent of the public CADIR wire.
//!
//! The design layer is the only source of history: a reader either reads one scope completely
//! or declines it with a reason, and never returns a prefix.

use cadmpeg_ir::CadIr;
use serde_json::Value;

/// An immutable snapshot of the document as the wire shows it. One made by [`ReadView::new`]
/// has the design rows only, and one made by [`ReadView::of_parameters`] only some of those.
pub struct ReadView {
    document: Value,
    holds: Holds,
}

/// What a view was made with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Holds {
    Document,
    DesignRows,
    ParameterRows,
}

/// The design arenas that the parameters and the order of their owners are read from.
const PARAMETER_ARENAS: &[&str] = &[
    "scopes",
    "containers",
    "features",
    "sketches",
    "parameters",
    "spreadsheets",
    "configurations",
];

/// One explicit layer of the document. Rows retain their wire shape and arena order.
#[derive(Clone, Copy)]
pub(crate) struct Layer<'a> {
    value: Option<&'a Value>,
    left_out: LeftOut,
    name: &'static str,
}

/// What a layer lacks because its view was made without it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LeftOut {
    Nothing,
    /// The records that the evaluations store: their rows say only what they evaluate.
    StoredStates,
    /// Every arena but the ones the parameters are read from.
    OtherThanParameters,
    Everything,
}

impl LeftOut {
    fn require(self, layer: &str, arena: Option<&str>) -> Result<(), String> {
        let missing = match self {
            Self::Nothing => false,
            Self::StoredStates => arena.is_none_or(|arena| arena == "evaluations"),
            Self::OtherThanParameters => {
                arena.is_none_or(|arena| !PARAMETER_ARENAS.contains(&arena))
            }
            Self::Everything => true,
        };
        if missing {
            let what = arena.map_or_else(|| layer.to_owned(), |arena| format!("{layer}.{arena}"));
            Err(format!(
                "cannot read {what}: this view left out its records; use the full document"
            ))
        } else {
            Ok(())
        }
    }
}

impl<'a> Layer<'a> {
    pub(crate) fn arenas(self) -> Result<impl Iterator<Item = &'a [Value]>, String> {
        self.left_out.require(self.name, None)?;
        Ok(self
            .value
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|map| map.values())
            .filter_map(Value::as_array)
            .map(Vec::as_slice))
    }

    /// An absent arena is empty; a scalar or map is not interpreted as an arena.
    pub(crate) fn rows(self, arena: &str) -> Result<&'a [Value], String> {
        self.left_out.require(self.name, Some(arena))?;
        Ok(self
            .value
            .and_then(|value| value.get(arena))
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice))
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

/// A document of the design rows alone. `json!` would copy them.
fn design_only(design: Value) -> Value {
    Value::Object(serde_json::Map::from_iter([("design".to_owned(), design)]))
}

impl ReadView {
    #[cfg(test)]
    pub fn from_test_document(document: Value) -> Self {
        Self {
            document,
            holds: Holds::Document,
        }
    }

    /// A view of an already written document.
    pub(crate) fn from_document(document: Value) -> Self {
        Self {
            document,
            holds: Holds::Document,
        }
    }

    /// The document this view reads.
    pub(crate) fn document(&self) -> Result<&Value, String> {
        self.require_whole("the full document")?;
        Ok(&self.document)
    }

    /// The document, handed back.
    pub(crate) fn into_document(self) -> Result<Value, String> {
        self.require_whole("the full document")?;
        Ok(self.document)
    }

    /// A view of the design rows of `ir`, for the readers of its steps and parameters. They use
    /// neither the model nor the geometry of the stored states, and as JSON those can take more
    /// memory than all the rest of a conversion.
    pub(crate) fn new(ir: &CadIr) -> Result<Self, serde_json::Error> {
        let design = crate::design_history::history_design(ir)?;
        Ok(Self {
            document: design_only(design),
            holds: Holds::DesignRows,
        })
    }

    /// A view of the design rows of `ir` that its parameters are read from. The drawn curves,
    /// their constraints, and the names of faces and edges are most of a design layer, and no
    /// parameter needs them.
    pub(crate) fn of_parameters(ir: &CadIr) -> Result<Self, serde_json::Error> {
        let source = &ir.design;
        let design = cadmpeg_ir::document::Design {
            scopes: source.scopes.clone(),
            containers: source.containers.clone(),
            features: source.features.clone(),
            sketches: source.sketches.clone(),
            parameters: source.parameters.clone(),
            spreadsheets: source.spreadsheets.clone(),
            configurations: source.configurations.clone(),
            ..Default::default()
        };
        Ok(Self {
            document: design_only(serde_json::to_value(design)?),
            holds: Holds::ParameterRows,
        })
    }

    pub(crate) fn model(&self) -> Layer<'_> {
        self.layer("model")
    }

    pub(crate) fn design(&self) -> Layer<'_> {
        self.layer("design")
    }

    pub(crate) fn has_native_namespace(&self, name: &str) -> Result<bool, String> {
        self.require_whole(&format!("native.{name}"))?;
        Ok(self
            .document
            .get("native")
            .and_then(|native| native.get(name))
            .is_some())
    }

    /// The rows of one arena of a format's native namespace.
    pub(crate) fn native_rows(&self, format: &str, arena: &str) -> Result<&[Value], String> {
        self.require_whole(&format!("native.{format}.{arena}"))?;
        Ok(self
            .document
            .get("native")
            .and_then(|native| native.get(format))
            .and_then(|namespace| namespace.get(arena))
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice))
    }

    fn layer(&self, name: &'static str) -> Layer<'_> {
        Layer {
            name,
            value: self.document.get(name),
            left_out: match (self.holds, name) {
                (Holds::Document, _) => LeftOut::Nothing,
                (Holds::DesignRows, "design") => LeftOut::StoredStates,
                (Holds::ParameterRows, "design") => LeftOut::OtherThanParameters,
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

    fn require_whole(&self, what: &str) -> Result<(), String> {
        if self.holds == Holds::Document {
            Ok(())
        } else {
            Err(format!("cannot read {what}: this view left out model, geometry, native records, and stored states; use the full document"))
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
        // Every constructor includes scopes, even the design-only view. No omitted arena
        // is read through this private access.
        let mut matching = self
            .document
            .pointer("/design/scopes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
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
