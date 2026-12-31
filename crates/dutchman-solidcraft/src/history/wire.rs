//! The part of the neutral model's wire form that sketch mapping reads.
//!
//! Turning the whole neutral model into a JSON value costs several times the size of the
//! model on a large assembly, and the reference sketches read a handful of its arenas. The
//! value `ModelIr::sketch_rows` gives holds those arenas only, with the rows the full value
//! states for them, so a lookup finds exactly what it would find there.

/// Every arena the reference sketch path reads, and where. This is the whole list: a read of
/// any other arena from that path is a bug, and fails a debug build (see
/// `Context::reading_only`).
///
/// - `sketches`: `sketch::map` (the sketch row, its plane), `sketches_where` (which sketches
///   to map).
/// - `sketch_entities`: `sketch::map` (the entities of the sketch), reached again through
///   `follow_plane`.
/// - `sketch_constraints`: `sketch::map` (the ties to the origin) and `constraints::map` (the
///   constraints it turns into SolidCraft ones).
/// - `features`: `sketch::map`, through `crossing::region_lines`, `crossing::stray_curves` and
///   `crossing::trimmed_region_curves`, which look at the features that use the sketch.
/// - `parameters`: `Mapper::distance_value` and `Mapper::angle_value` in `constraints`
///   (`Context::row("parameters", ..)`) and `params::unsigned_dimensions`.
///
/// `params::map` and `params::needed` read the typed model and `Context::params` only, not
/// the wire value; `Context::row` goes through `Context::arena`, so the rows it finds are
/// those of an arena in this list as well.
pub(super) const SKETCH_ARENAS: &[&str] = dutchman_core::SKETCH_ARENAS;

/// Every arena the names and the looks of an imported body are read from. That path gets the
/// geometry and the model rows without the projected history, so a read of a history arena
/// there would find nothing, and fails a debug build as above.
///
/// - `bodies`, `regions`, `shells`, `faces`: `faces::import_names`, `faces::looks` and
///   `hidden_bodies`.
/// - `surfaces`, `loops`, `coedges`, `edges`, `vertices`, `points`, `curves`,
///   `pcurves`: a point inside a colored face.
/// - `appearances`, `appearance_bindings`: `faces::looks`.
pub(super) const IMPORT_ARENAS: &[&str] = &[
    "bodies",
    "regions",
    "shells",
    "faces",
    "loops",
    "coedges",
    "edges",
    "vertices",
    "points",
    "surfaces",
    "curves",
    "pcurves",
    "appearances",
    "appearance_bindings",
];
