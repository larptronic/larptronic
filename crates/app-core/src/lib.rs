//! The document authority (ADR-002): project model, commands with undo/redo, and the
//! simulator that ties boards, circuit and checks together.

pub mod actuators;
pub mod drone;
pub mod i2c;
pub mod parts;
pub mod project;
pub mod sim;
pub mod spi;
pub mod timeline;

pub use project::{Command, Document, Part, Project, Wire};
pub use sim::{Diagnostic, Firmware, RunReport, Severity, Simulator, Stimulus};
pub use timeline::Timeline;
