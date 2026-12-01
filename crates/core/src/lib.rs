//! Geometry and problem definition. SI units throughout: m, N, Pa.
mod grid;
mod problem;
pub use grid::Grid;
pub use problem::{Problem, ProblemError};
