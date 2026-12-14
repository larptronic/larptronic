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

/// ESP32 DevKit (30-pin, DOIT-style silkscreen names) header pins.
pub const ESP32_PINS: &[&str] = &[
    "VP", "VN", "D34", "D35", "D32", "D33", "D25", "D26", "D27", "D14", "D12", "D13", "D15", "D2",
    "D4", "RX2", "TX2", "D5", "D18", "D19", "D21", "RX0", "TX0", "D22", "D23", "VIN", "3V3", "GND",
];

pub const SPECS: &[PartSpec] = &[
    PartSpec {
        kind: "uno",
        pins: UNO_PINS,
        params: &[],
        is_board: true,
    },
    PartSpec {
        kind: "esp32",
        pins: ESP32_PINS,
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

/// What the simulator needs to know about a board: pin numbering seen by firmware, I/O
/// electrical model, rails, on-board LED and ADC.
pub struct BoardModel {
    pub kind: &'static str,
    pub profile: mcu_fast::BoardProfile,
    /// Firmware pin number → header pin name ("" where the GPIO is not on the header).
    pub gpio: &'static [&'static str],
    /// Logic supply: output high level and pull-up target.
    pub vcc: f64,
    /// Output driver resistance (approximation of the datasheet VOH/VOL curves).
    pub r_out: f64,
    pub r_pullup: f64,
    pub vil: f64,
    pub vih: f64,
    pub i_pin_warn: f64,
    pub i_pin_max: f64,
    pub i_rail_short: f64,
    /// Header pin, voltage, source resistance.
    pub rails: &'static [(&'static str, f64, f64)],
    /// Pin of the on-board LED (through 1 kΩ), reported as `<board>.L`.
    pub led: Option<&'static str>,
    pub adc_max: i32,
    /// Firmware pins accepted by analogRead after `analog_alias` mapping.
    pub adc_pins: &'static [u8],
    /// Arduino-style A0..: analogRead(n) with n below this count means pin `analog_alias.1 + n`.
    pub analog_alias: (u8, u8),
    /// digitalWrite on an input toggles its pull-up (AVR); other chips just latch the value.
    pub write_sets_pullup: bool,
}

const fn gpio40() -> [&'static str; 40] {
    let mut g = [""; 40];
    let (pins, nums): (&[&str], &[usize]) = (
        &[
            "VP", "VN", "D34", "D35", "D32", "D33", "D25", "D26", "D27", "D14", "D12", "D13",
            "D15", "D2", "D4", "RX2", "TX2", "D5", "D18", "D19", "D21", "RX0", "TX0", "D22", "D23",
        ],
        &[
            36, 39, 34, 35, 32, 33, 25, 26, 27, 14, 12, 13, 15, 2, 4, 16, 17, 5, 18, 19, 21, 3, 1,
            22, 23,
        ],
    );
    let mut i = 0;
    while i < pins.len() {
        g[nums[i]] = pins[i];
        i += 1;
    }
    g
}
static ESP32_GPIO: [&str; 40] = gpio40();

pub const BOARDS: &[BoardModel] = &[
    // ATmega328P at 5 V.
    BoardModel {
        kind: "uno",
        profile: mcu_fast::UNO,
        gpio: UNO_PINS.split_at(20).0,
        vcc: 5.0,
        r_out: 25.0,
        r_pullup: 35_000.0,
        vil: 0.3 * 5.0,
        vih: 0.6 * 5.0,
        i_pin_warn: 0.020,
        i_pin_max: 0.040,
        i_rail_short: 1.0,
        rails: &[("5V", 5.0, 0.05), ("3V3", 3.3, 0.5)],
        led: Some("D13"),
        adc_max: 1023,
        adc_pins: &[14, 15, 16, 17, 18, 19],
        analog_alias: (6, 14),
        write_sets_pullup: true,
    },
    // ESP32-WROOM at 3.3 V; LED on GPIO2 as on DOIT DevKit boards.
    // shortcut: ADC is linear over 0..3.3 V (real ESP32 ADC is non-linear and attenuation-dependent).
    BoardModel {
        kind: "esp32",
        profile: mcu_fast::ESP32,
        gpio: &ESP32_GPIO,
        vcc: 3.3,
        r_out: 30.0,
        r_pullup: 45_000.0,
        vil: 0.25 * 3.3,
        vih: 0.75 * 3.3,
        i_pin_warn: 0.020,
        i_pin_max: 0.040,
        i_rail_short: 1.0,
        rails: &[("VIN", 5.0, 0.05), ("3V3", 3.3, 0.1)],
        led: Some("D2"),
        adc_max: 4095,
        adc_pins: &[32, 33, 34, 35, 36, 39, 25, 26, 27, 12, 13, 14, 15, 2, 4],
        analog_alias: (0, 0),
        write_sets_pullup: false,
    },
];

pub fn board(kind: &str) -> Option<&'static BoardModel> {
    BOARDS.iter().find(|b| b.kind == kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn board_pins_exist_on_the_header() {
        for b in BOARDS {
            let pins = spec(b.kind).expect("board has a part spec").pins;
            let gpio = b.gpio.iter().filter(|n| !n.is_empty());
            let rails = b.rails.iter().map(|r| &r.0);
            for name in gpio.chain(rails).chain(&b.led) {
                assert!(pins.contains(name), "{}: {name}", b.kind);
            }
            assert!(pins.contains(&"GND"), "{}", b.kind);
        }
    }
}
