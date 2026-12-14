//! Built-in part kinds.
//! shortcut: hard-coded specs; replaced by the data-driven part library (JSON packs) in M1a.

pub struct PartSpec {
    pub kind: &'static str,
    pub pins: &'static [&'static str],
    pub params: &'static [(&'static str, f64)],
    pub is_board: bool,
}

pub const UNO_PINS: &[&str] = &[
    "D0", "D1", "D2", "D3", "D4", "D5", "D6", "D7", "D8", "D9", "D10", "D11", "D12", "D13", "A0",
    "A1", "A2", "A3", "A4", "A5", "5V", "3V3", "GND",
];

pub const SPECS: &[PartSpec] = &[
    PartSpec {
        kind: "uno",
        pins: UNO_PINS,
        params: &[],
        is_board: true,
    },
    PartSpec {
        kind: "resistor",
        pins: &["1", "2"],
        params: &[("ohms", 220.0), ("watts", 0.25)],
        is_board: false,
    },
    PartSpec {
        kind: "led",
        pins: &["A", "K"],
        // Forward voltage at reference current, ideality, series R, absolute max current.
        params: &[
            ("vf", 2.0),
            ("if_ref", 0.02),
            ("n", 2.0),
            ("rs", 5.0),
            ("if_max", 0.03),
        ],
        is_board: false,
    },
    PartSpec {
        kind: "button",
        pins: &["1", "2"],
        params: &[],
        is_board: false,
    },
    PartSpec {
        kind: "pot",
        pins: &["1", "W", "2"],
        params: &[("ohms", 10_000.0), ("pos", 0.5)],
        is_board: false,
    },
];

pub fn spec(kind: &str) -> Option<&'static PartSpec> {
    SPECS.iter().find(|s| s.kind == kind)
}

/// ATmega328P electrical limits used by the board model and checks.
pub mod uno {
    pub const VCC: f64 = 5.0;
    /// Output driver resistance (approximation of the datasheet VOH/VOL curves).
    pub const R_OUT: f64 = 25.0;
    pub const R_PULLUP: f64 = 35_000.0;
    pub const VIL: f64 = 0.3 * VCC;
    pub const VIH: f64 = 0.6 * VCC;
    pub const I_PIN_WARN: f64 = 0.020;
    pub const I_PIN_MAX: f64 = 0.040;
    pub const I_RAIL_SHORT: f64 = 1.0;
}
