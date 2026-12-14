//! Parametric CAD for TopoSimLite: sketch solving, 2D profiles, the feature tree as a signed
//! distance field, and its surface by dual contouring.
pub mod build;
pub mod examples;
pub mod features;
pub mod field;
pub mod mesh;
pub mod profile;
pub mod sketch;

pub use build::{apply, edge_near, rebuild, rebuild_upto, Built};
pub use examples::{example, examples};
pub use profile::{path, profile, Profile};
pub use sketch::{
    drag, mirror, offset, pattern_circular, pattern_linear, sketch_fillet, solve, trim, Status,
};
