//! CAD kernel (§6): parameters with units, the 2D sketch constraint solver and the
//! feature timeline that plans regeneration as an op IR for the geometry executor.
//! Pure Rust and deterministic (libm, no threads, no clock), so native and wasm32
//! give the same results.

pub mod assembly;
pub mod dxf;
pub mod params;
pub mod sketch;
pub mod timeline;

pub use assembly::{Assembly, Instance};
pub use params::{ParamError, ParamTable, Value};
pub use sketch::{Constraint, Curve, Sketch, SolveResult, Status};
pub use timeline::{Feature, FeatureKind, Op, OpProgram, Timeline, TopoRef};
