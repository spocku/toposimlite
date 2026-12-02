//! The final shape on tetrahedra that follow its surface.
// Index loops read more clearly than iterator chains in this much linear algebra.
#![allow(clippy::needless_range_loop, clippy::type_complexity)]
pub mod buckle;
pub mod explicit;
pub mod explicit_gpu;
pub mod fem;
pub mod mesh;
pub mod plastic;
pub mod shape;
pub mod sparse;
