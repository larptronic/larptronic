//! Part kinds resolved through the data-driven part library (`packs/core`).

pub use part_library::{Board as BoardModel, PartDef, Power};

/// Part definition for a project `kind` (part id or legacy alias such as `led`).
pub fn def(kind: &str) -> Option<&'static PartDef> {
    part_library::core().get(kind)
}

/// Board model of `kind`, if it is a board.
pub fn board(kind: &str) -> Option<&'static BoardModel> {
    def(kind).and_then(|d| d.board.as_ref())
}

/// Builtin device id driving `kind` (`mcu`, `resistor`, `led`, ...).
pub fn model(kind: &str) -> &'static str {
    def(kind).map_or("", |d| d.model.id.as_str())
}
