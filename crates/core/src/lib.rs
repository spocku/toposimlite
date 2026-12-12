//! Geometry, materials and problem definition. SI units throughout: m, N, Pa.
pub mod cad;
pub mod design;
mod grid;
pub mod material;
pub mod mesh;
mod problem;
mod units;
pub use design::Design;
pub use grid::Grid;
pub use material::{library, Material, Prop};
pub use problem::{Cell, LoadCase, Problem, ProblemError, Spin};
pub use units::{Quantity, Units};
