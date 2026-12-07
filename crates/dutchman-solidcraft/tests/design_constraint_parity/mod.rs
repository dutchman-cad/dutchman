// Compile private readers only into this proof binary; no production visibility changes.
#[path = "../../../dutchman-core/src/design_history/json.rs"]
mod json;
#[path = "../../../dutchman-core/src/design_history/parameters.rs"]
mod parameters;
#[path = "../../../dutchman-core/src/design_history/sketch_constraints.rs"]
pub(crate) mod sketch_constraints;
#[path = "../../../dutchman-core/src/design_history/sketch_geometry.rs"]
pub(crate) mod sketch_geometry;
pub(crate) mod timeline;
