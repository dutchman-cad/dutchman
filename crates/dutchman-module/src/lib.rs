#![doc = include_str!("../README.md")]
#![warn(missing_docs)]

pub mod assembly;
pub mod contract;
mod error;
pub mod folder;
pub mod geometry;
pub mod history;
pub mod manifest;
pub mod package;
mod value;

pub use contract::{main, run, Info, Module, Report};
pub use error::Error;
pub use folder::Handover;
pub use value::{
    Axis, Count, Counted, Dimension, Field, Frame, Id, Source, Unit, Units, Unknown, Vec2, Vec3,
};
