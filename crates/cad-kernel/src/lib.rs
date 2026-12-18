//! CAD kernel (§6): parameters with units and the 2D sketch constraint solver.
//! Pure Rust and deterministic (libm, no threads, no clock), so native and wasm32
//! give the same results. The feature timeline and the OCCT op IR come next.

pub mod params;
pub mod sketch;

pub use params::{ParamError, ParamTable, Value};
pub use sketch::{Constraint, Curve, Sketch, SolveResult, Status};
