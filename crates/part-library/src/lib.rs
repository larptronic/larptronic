//! Part definition schema v1 (ARCHITECTURE.md §8.2), pack loading and validation.
//!
//! A pack is a directory: `pack.json` (metadata) plus `parts/*.json`, each an array of
//! part definitions. The core pack is embedded at build time; [`core`] returns it.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::OnceLock;

#[cfg(feature = "schema")]
use schemars::JsonSchema;

pub const SCHEMA: u32 = 1;

/// Licenses accepted in packs (SPDX ids). The core pack itself is CC-BY-4.0 (ADR-013).
pub const LICENSES: &[&str] = &["CC0-1.0", "CC-BY-4.0", "CC-BY-SA-4.0", "MIT", "Apache-2.0"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PackMeta {
    pub schema: u32,
    /// Lowercase `[a-z0-9-]+`; prefix of every part id in the pack.
    pub id: String,
    pub name: String,
    /// `MAJOR.MINOR.PATCH`.
    pub version: String,
    /// SPDX id, default for the pack's parts.
    pub license: String,
    pub authors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PartDef {
    pub schema: u32,
    /// `pack/name`, e.g. `core/led-5mm-red`.
    pub id: String,
    pub name: String,
    pub version: String,
    /// SPDX id; defaults to the pack license.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<String>,
    /// Broad to narrow, e.g. `["output", "led"]`.
    pub category: Vec<String>,
    /// Other `kind` strings that resolve to this part (kept for older projects).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    pub pins: Vec<Pin>,
    /// Groups of pins joined inside the part (a breadboard's strips and rails).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buses: Vec<Vec<String>>,
    pub model: Model,
    pub visual: Visual,
    /// Junction-to-ambient thermal model, for parts that can overheat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thermal: Option<Thermal>,
    /// Present on boards only (`model.id == "mcu"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<Board>,
    /// Manufacturer part numbers, reserved for BOM export.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mpn: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub electrical: Electrical,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Electrical {
    pub kind: PinKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum PinKind {
    Passive,
    Io,
    Power,
    Ground,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Model {
    pub kind: ModelKind,
    /// Builtin device id, see [`BUILTINS`]; `script` for script models.
    pub id: String,
    /// Every parameter of the builtin, with its default value; any parameters for a script.
    pub params: BTreeMap<String, f64>,
    /// Rhai behavior of a `script` model (hooks `init`, `on_pin_change`, `on_timer`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// shortcut: no `subcircuit` yet (§8.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ModelKind {
    Builtin,
    /// Behavior in Rhai, run by the simulator's script host.
    Script,
}

/// shortcut: names a Canvas2D layout in the web app; breadboard SVG + glTF come with the asset pipeline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Visual {
    /// Built-in Canvas2D layout: the fallback, and the drawing for parts without `svg`.
    pub layout: String,
    /// Artwork `svg/<name>.svg` in the pack, drawn instead of `layout`: colour tokens such as
    /// `{ink}` follow the theme, and elements `pin-<id>` and `led…` place pins and glows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub svg: Option<String>,
    /// CSS color, e.g. an LED's emitted color.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Project components only: the SVG artwork itself (same rules as `svg`), kept inside the project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub art: Option<String>,
}

/// `T_j = T_a + P·rth_ja`, free air (no heatsink).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Thermal {
    /// Junction-to-ambient thermal resistance (°C/W).
    pub rth_ja: f64,
    /// Maximum junction temperature (°C).
    pub tj_max: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FirmwareKind {
    /// Arduino-style sketch compiled to the fast-mode HAL.
    Arduino,
    /// MicroPython interpreter + `main.py`.
    Micropython,
}

/// Board electrical model: what firmware sees and how its pins drive the circuit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Board {
    pub mcu: String,
    pub firmware: FirmwareKind,
    /// Virtual picoseconds per unit of interpreter fuel (fast-mode speed calibration).
    pub ps_per_fuel: u64,
    /// The same for a compiled sketch on a board whose default firmware is an interpreter
    /// (fewer, cheaper instructions per unit of work); `ps_per_fuel` when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sketch_ps_per_fuel: Option<u64>,
    /// Firmware pin number → header pin id (`""` where the GPIO is not broken out).
    pub gpio: Vec<String>,
    /// Logic supply: output high level and pull-up target (V).
    pub vcc: f64,
    /// Output driver resistance (Ω), approximating the VOH/VOL curves.
    pub r_out: f64,
    pub r_pullup: f64,
    /// Input thresholds (V).
    pub vil: f64,
    pub vih: f64,
    /// Pin current: recommended and absolute max (A).
    pub i_pin_warn: f64,
    pub i_pin_max: f64,
    /// Total GPIO current through the MCU's supply or ground pins (A), sourced or sunk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub i_vcc_max: Option<f64>,
    /// Rail current treated as a short circuit (A).
    pub i_rail_short: f64,
    pub rails: Vec<Rail>,
    /// Header pin driving the on-board LED (through 1 kΩ), reported as `<board>.L`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub led: Option<String>,
    pub adc_max: i32,
    /// Firmware pins accepted by analogRead after `analog_alias` mapping.
    pub adc_pins: Vec<u8>,
    /// `[count, first]`: analogRead(n) with n < count means pin `first + n` (Arduino A0..).
    pub analog_alias: [u8; 2],
    /// digitalWrite on an input toggles its pull-up (AVR quirk).
    pub write_sets_pullup: bool,
    /// Hardware UARTs broken out to header pins; port 0 is also the serial monitor.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uarts: Vec<Uart>,
    /// 2.4 GHz radio for ESP-NOW.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub radio: bool,
    /// Preprocessor symbols for sketch builds: the board variant (pin numbers, extra UARTs).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub defines: Vec<String>,
    /// How the board runs off its own supply input when not on USB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power: Option<Power>,
}

/// A board powered through one of its rail pins (`VIN`, `5V`) instead of USB: that pin is
/// then an input drawing the board's own current plus what its other rails deliver.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Power {
    /// The rail pin it is fed through.
    pub pin: String,
    /// Input range (V): below `v_min` it browns out, above `v_max` it is damaged.
    pub v_min: f64,
    pub v_max: f64,
    /// Board current (A) running and asleep: MCU, regulator, USB bridge and power LED.
    pub i_active: f64,
    pub i_sleep: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Uart {
    /// Firmware UART number (`Serial` = 0, `machine.UART(2)` = 2).
    pub port: u8,
    /// Firmware pin numbers (indices into `gpio`).
    pub tx: u8,
    pub rx: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Rail {
    pub pin: String,
    /// Open-circuit voltage (V) and source resistance (Ω).
    pub v: f64,
    pub r: f64,
    /// Continuous current the supply can deliver (A): USB fuse, regulator rating.
    pub i_max: f64,
}

/// Contract between part data and the simulator's builtin devices.
pub struct Builtin {
    pub id: &'static str,
    /// Exact pin ids; `None` = declared by the part (boards).
    pub pins: Option<&'static [&'static str]>,
    pub params: &'static [&'static str],
}

pub const BUILTINS: &[Builtin] = &[
    Builtin {
        id: "mcu",
        pins: None,
        // accurate: 1 = run the sketch in accurate mode (ATmega328P boards only).
        // sketch: 1 = an Arduino C++ sketch instead of the board's interpreter (ESP32).
        // usb: 1 = powered from USB (rails are ideal sources); 0 = from its `power` pin.
        params: &["accurate", "sketch", "usb"],
    },
    Builtin {
        id: "resistor",
        pins: Some(&["1", "2"]),
        params: &["ohms", "watts"],
    },
    Builtin {
        id: "led",
        pins: Some(&["A", "K"]),
        params: &["vf", "if_ref", "n", "rs", "if_max"],
    },
    // 7-segment display: segments A–G and DP are LEDs to (common cathode) or from (common
    // anode, `common_anode` = 1) COM.
    Builtin {
        id: "seg7",
        pins: Some(&["A", "B", "C", "D", "E", "F", "G", "DP", "COM"]),
        params: &["vf", "if_ref", "n", "rs", "if_max", "common_anode"],
    },
    // RGB LED: three LEDs (forward voltages `vf_r`, `vf_g`, `vf_b`) sharing COM.
    Builtin {
        id: "rgb_led",
        pins: Some(&["R", "G", "B", "COM"]),
        params: &[
            "vf_r",
            "vf_g",
            "vf_b",
            "if_ref",
            "n",
            "rs",
            "if_max",
            "common_anode",
        ],
    },
    // Relay module (driver + coil + changeover contact): IN switches COM to NO (else NC).
    // `active_low` = 1: on when IN is `vih` below VCC (input LED to VCC through `r_in`).
    // 28BYJ-48 on a ULN2003 board: IN1–IN4 above `vih` energise coils (`r_coil` each, VCC–GND).
    Builtin {
        id: "stepper",
        pins: Some(&["IN1", "IN2", "IN3", "IN4", "VCC", "GND"]),
        params: &["vih", "r_in", "r_coil", "v_min", "steps_per_rev", "max_rpm"],
    },
    Builtin {
        id: "relay",
        pins: Some(&["VCC", "GND", "IN", "COM", "NO", "NC"]),
        params: &[
            "active_low",
            "vih",
            "r_in",
            "r_coil",
            "r_contact",
            "i_contact_max",
            "v_min",
        ],
    },
    Builtin {
        id: "button",
        pins: Some(&["1", "2"]),
        params: &[],
    },
    // 4×4 matrix keypad: live `key` (1–16 row-major, 0 = none) joins its row and column.
    Builtin {
        id: "keypad",
        pins: Some(&["R1", "R2", "R3", "R4", "C1", "C2", "C3", "C4"]),
        params: &["key", "r_on"],
    },
    Builtin {
        id: "pot",
        pins: Some(&["1", "W", "2"]),
        params: &["ohms", "pos"],
    },
    Builtin {
        id: "diode",
        pins: Some(&["A", "K"]),
        params: &["vf", "if_ref", "n", "rs", "if_max", "vr_max"],
    },
    Builtin {
        id: "zener",
        pins: Some(&["A", "K"]),
        params: &["vz", "iz_ref", "rz", "p_max"],
    },
    Builtin {
        id: "switch",
        pins: Some(&["1", "2"]),
        params: &["on"],
    },
    Builtin {
        id: "spdt",
        pins: Some(&["C", "1", "2"]),
        params: &["on"],
    },
    Builtin {
        id: "battery",
        pins: Some(&["+", "-"]),
        params: &["v", "r_int", "i_max", "capacity_mah", "chem", "soc"],
    },
    // Bench supply, CV/CC: live set-points `v` (V) and `i_lim` (A), capped at `v_max`/`i_max`.
    Builtin {
        id: "psu",
        pins: Some(&["+", "-"]),
        params: &["v", "i_lim", "r_out", "v_max", "i_max"],
    },
    Builtin {
        id: "ldr",
        pins: Some(&["1", "2"]),
        params: &["r10", "gamma", "r_dark", "lux"],
    },
    Builtin {
        id: "ntc",
        pins: Some(&["1", "2"]),
        params: &["r25", "beta", "temp_c"],
    },
    Builtin {
        id: "npn",
        pins: Some(&["C", "B", "E"]),
        params: &["bf", "br", "vbe", "ic_ref", "ic_max", "p_max"],
    },
    Builtin {
        id: "pnp",
        pins: Some(&["C", "B", "E"]),
        params: &["bf", "br", "vbe", "ic_ref", "ic_max", "p_max"],
    },
    Builtin {
        id: "nmos",
        pins: Some(&["D", "G", "S"]),
        params: &["vth", "k", "lambda", "vgs_max", "id_max", "p_max"],
    },
    Builtin {
        id: "pmos",
        pins: Some(&["D", "G", "S"]),
        params: &["vth", "k", "lambda", "vgs_max", "id_max", "p_max"],
    },
    // I2C modules: 7-bit `addr`; supply drawn through `r_load`; answers only with VCC ≥ `v_min`.
    Builtin {
        id: "ssd1306",
        pins: Some(&["GND", "VCC", "SCL", "SDA"]),
        params: &["addr", "r_load", "v_min", "v_max"],
    },
    Builtin {
        id: "lcd1602_i2c",
        pins: Some(&["GND", "VCC", "SDA", "SCL"]),
        params: &["addr", "r_load", "v_min", "v_max"],
    },
    // MAX7219 LED matrix driver (SPI, write only): CS logic thresholds `vih`/`vil`.
    Builtin {
        id: "max7219",
        pins: Some(&["VCC", "GND", "DIN", "CS", "CLK"]),
        params: &["vih", "vil", "r_load", "v_min", "v_max"],
    },
    // MCP3008 10-bit ADC (SPI): CHn (or pair) against VREF, result on DOUT.
    Builtin {
        id: "mcp3008",
        pins: Some(&[
            "VCC", "VREF", "GND", "AGND", "CLK", "DOUT", "DIN", "CS", "CH0", "CH1", "CH2", "CH3",
            "CH4", "CH5", "CH6", "CH7",
        ]),
        params: &["vih", "vil", "r_load", "v_min", "v_max"],
    },
    Builtin {
        id: "lm75",
        pins: Some(&["VCC", "GND", "SDA", "SCL"]),
        params: &["addr", "temp_c", "r_load", "v_min", "v_max"],
    },
    Builtin {
        id: "bmp280",
        pins: Some(&["VCC", "GND", "SCL", "SDA"]),
        params: &["addr", "temp_c", "pressure_hpa", "r_load", "v_min", "v_max"],
    },
    // DS3231 RTC: the clock starts at `start_unix` (UTC seconds) at t = 0.
    Builtin {
        id: "ds3231",
        pins: Some(&["VCC", "GND", "SCL", "SDA"]),
        params: &["addr", "start_unix", "temp_c", "r_load", "v_min", "v_max"],
    },
    Builtin {
        id: "mpu6050",
        pins: Some(&["VCC", "GND", "SCL", "SDA"]),
        params: &[
            "addr", "ax", "ay", "az", "gx", "gy", "gz", "temp_c", "r_load", "v_min", "v_max",
        ],
    },
    // Hobby servo: pulse width `us_min`–`us_max` → 0–`range_deg`, slewing at `deg_per_s`;
    // `load_nm` (live) at or above `torque_nm` stalls it (supply through `r_stall`, else `r_load`).
    Builtin {
        id: "servo",
        pins: Some(&["GND", "VCC", "SIG"]),
        params: &[
            "us_min",
            "us_max",
            "range_deg",
            "deg_per_s",
            "torque_nm",
            "load_nm",
            "r_load",
            "r_stall",
            "v_min",
            "v_max",
        ],
    },
    // Brushed DC motor at steady state: armature `r`, constant `k`, viscous `friction` at the
    // motor shaft; gearbox ratio `gear`; `load_nm` (live) at the output shaft.
    Builtin {
        id: "dc_motor",
        pins: Some(&["1", "2"]),
        params: &["r", "k", "friction", "gear", "load_nm"],
    },
    // Passive buzzer: sounds at the frequency of the pulses on `+`; draws through `r_load`.
    Builtin {
        id: "buzzer",
        pins: Some(&["+", "-"]),
        params: &["r_load"],
    },
    // Active buzzer: its own oscillator sounds at `hz` while + − is at least `v_min`.
    Builtin {
        id: "buzzer_active",
        pins: Some(&["+", "-"]),
        params: &["r_load", "hz", "v_min"],
    },
    // L298N dual H-bridge module: logic threshold `vih`, inputs `r_in` to GND, ENA/ENB jumpers
    // as 5 V through `r_en`; each output switch is a `vsat` junction (at 1 A) plus `r_on`.
    Builtin {
        id: "l298n",
        pins: Some(&[
            "IN1", "IN2", "IN3", "IN4", "ENA", "ENB", "OUT1", "OUT2", "OUT3", "OUT4", "VS", "GND",
        ]),
        params: &["vih", "r_in", "r_en", "vsat", "r_on", "i_max", "vf_flyback"],
    },
    // Bench multimeter: V–COM is the `r_in` voltmeter input, A–COM the `r_shunt` current
    // shunt (always in circuit, like a real meter's A jack); `mode` 0 shows volts, 1 amps.
    // Solderless breadboard: no elements, only `buses` joining its holes.
    Builtin {
        id: "breadboard",
        pins: None,
        params: &[],
    },
    Builtin {
        id: "multimeter",
        pins: Some(&["COM", "V", "A"]),
        params: &["mode", "r_in", "r_shunt"],
    },
];

#[derive(Debug, Clone)]
pub struct Pack {
    pub meta: PackMeta,
    pub parts: Vec<PartDef>,
    /// Part id and aliases → index in `parts`.
    index: BTreeMap<String, usize>,
}

impl PartDef {
    pub fn has_pin(&self, id: &str) -> bool {
        self.pins.iter().any(|p| p.id == id)
    }
}

impl Pack {
    /// Parses and validates a pack from `pack.json` and `(file name, contents)` of its part files.
    /// Returns every problem found, each prefixed with where it is.
    pub fn from_sources(meta: &str, files: &[(&str, &str)]) -> Result<Pack, Vec<String>> {
        let mut errs = vec![];
        let meta: PackMeta =
            serde_json::from_str(meta).map_err(|e| vec![format!("pack.json: {e}")])?;
        let mut parts = vec![];
        for (name, src) in files {
            match serde_json::from_str::<Vec<PartDef>>(src) {
                Ok(p) => parts.extend(p),
                Err(e) => errs.push(format!("parts/{name}: {e}")),
            }
        }
        validate_meta(&meta, &mut errs);
        let mut index = BTreeMap::new();
        for (i, def) in parts.iter().enumerate() {
            validate_part(&meta.id, def, &mut errs);
            for key in std::iter::once(&def.id).chain(&def.aliases) {
                if index.insert(key.clone(), i).is_some() {
                    errs.push(format!("{}: id or alias `{key}` is already used", def.id));
                }
            }
        }
        if errs.is_empty() {
            Ok(Pack { meta, parts, index })
        } else {
            Err(errs)
        }
    }

    /// Loads a pack directory (`pack.json` + `parts/*.json`).
    pub fn load_dir(dir: &std::path::Path) -> Result<Pack, Vec<String>> {
        let read = |p: &std::path::Path| {
            std::fs::read_to_string(p).map_err(|e| vec![format!("{}: {e}", p.display())])
        };
        let meta = read(&dir.join("pack.json"))?;
        let mut names = vec![];
        let entries = std::fs::read_dir(dir.join("parts"))
            .map_err(|e| vec![format!("{}: {e}", dir.join("parts").display())])?;
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "json") {
                names.push(p);
            }
        }
        names.sort();
        let mut files = vec![];
        for p in &names {
            files.push((
                p.file_name().unwrap().to_string_lossy().into_owned(),
                read(p)?,
            ));
        }
        let files: Vec<(&str, &str)> = files
            .iter()
            .map(|(n, s)| (n.as_str(), s.as_str()))
            .collect();
        let pack = Pack::from_sources(&meta, &files)?;
        let mut errs = vec![];
        for d in &pack.parts {
            let Some(name) = &d.visual.svg else { continue };
            match std::fs::read_to_string(dir.join("svg").join(name)) {
                Ok(src) => errs.extend(
                    d.pins
                        .iter()
                        .filter(|p| !src.contains(&format!("id=\"pin-{}\"", p.id)))
                        .map(|p| {
                            format!("{}: svg/{name} has no element id=\"pin-{}\"", d.id, p.id)
                        }),
                ),
                Err(e) => errs.push(format!("{}: svg/{name}: {e}", d.id)),
            }
        }
        if errs.is_empty() { Ok(pack) } else { Err(errs) }
    }

    /// Resolves a project `kind`: a part id or one of its aliases.
    pub fn get(&self, kind: &str) -> Option<&PartDef> {
        self.index.get(kind).map(|&i| &self.parts[i])
    }
}

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/core_pack.rs"));
}

/// The built-in core pack (`packs/core`).
pub fn core() -> &'static Pack {
    static CORE: OnceLock<Pack> = OnceLock::new();
    CORE.get_or_init(|| {
        Pack::from_sources(embedded::META, embedded::FILES)
            .unwrap_or_else(|e| panic!("core pack invalid:\n{}", e.join("\n")))
    })
}

fn is_slug(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn is_semver(s: &str) -> bool {
    let parts: Vec<_> = s.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

fn validate_meta(m: &PackMeta, errs: &mut Vec<String>) {
    let mut err = |msg: String| errs.push(format!("pack.json: {msg}"));
    if m.schema != SCHEMA {
        err(format!("schema {} (supported: {SCHEMA})", m.schema));
    }
    if !is_slug(&m.id) {
        err(format!("id `{}` must be lowercase [a-z0-9-]", m.id));
    }
    if !is_semver(&m.version) {
        err(format!("version `{}` is not MAJOR.MINOR.PATCH", m.version));
    }
    if !LICENSES.contains(&m.license.as_str()) {
        err(format!("license `{}` not in {LICENSES:?}", m.license));
    }
    if m.authors.is_empty() {
        err("authors is empty".into());
    }
}

/// Checks a project's own component (`user/<name>`, script model); errors are collected.
pub fn validate_component(d: &PartDef) -> Result<(), Vec<String>> {
    let mut errs = vec![];
    validate_part(USER_PACK, d, &mut errs);
    if d.model.kind != ModelKind::Script {
        errs.push(format!(
            "{}: project components must have a script model",
            d.id
        ));
    }
    if errs.is_empty() { Ok(()) } else { Err(errs) }
}

/// Pack id of components defined inside a project.
pub const USER_PACK: &str = "user";

fn validate_part(pack: &str, d: &PartDef, errs: &mut Vec<String>) {
    let mut err = |msg: String| errs.push(format!("{}: {msg}", d.id));
    if d.schema != SCHEMA {
        err(format!("schema {} (supported: {SCHEMA})", d.schema));
    }
    match d.id.split_once('/') {
        Some((p, name)) if p == pack && is_slug(name) => {}
        _ => err(format!("id must be `{pack}/<lowercase [a-z0-9-]>`")),
    }
    if !is_semver(&d.version) {
        err(format!("version `{}` is not MAJOR.MINOR.PATCH", d.version));
    }
    if let Some(l) = &d.license
        && !LICENSES.contains(&l.as_str())
    {
        err(format!("license `{l}` not in {LICENSES:?}"));
    }
    if d.name.trim().is_empty() || d.category.is_empty() || d.visual.layout.is_empty() {
        err("name, category and visual.layout are required".into());
    }
    if let Some(svg) = &d.visual.svg
        && !svg.strip_suffix(".svg").is_some_and(is_slug)
    {
        err(format!(
            "visual.svg `{svg}` must be `<lowercase [a-z0-9-]>.svg`"
        ));
    }
    if let Some(art) = &d.visual.art {
        if pack != USER_PACK {
            err("visual.art is for project components; pack parts name a file in `svg`".into());
        } else if art.len() > 256 * 1024 {
            err("visual.art is over 256 KiB".into());
        } else {
            for p in d
                .pins
                .iter()
                .filter(|p| !art.contains(&format!("id=\"pin-{}\"", p.id)))
            {
                err(format!("visual.art has no element id=\"pin-{}\"", p.id));
            }
        }
    }
    if let Some(a) = d.aliases.iter().find(|a| !is_slug(a)) {
        err(format!("alias `{a}` must be lowercase [a-z0-9-]"));
    }
    let mut ids = std::collections::BTreeSet::new();
    for p in &d.pins {
        if p.id.is_empty() || p.id.contains('.') || !ids.insert(&p.id) {
            err(format!(
                "pin id `{}` is empty, contains `.` or is repeated",
                p.id
            ));
        }
    }
    let mut bused = std::collections::BTreeSet::new();
    for pin in d.buses.iter().flatten() {
        if !ids.contains(pin) || !bused.insert(pin) {
            err(format!("bus pin `{pin}` is not a pin or is in two buses"));
        }
    }
    if d.model.kind == ModelKind::Script {
        if d.model.id != "script"
            || d.model
                .source
                .as_deref()
                .is_none_or(|s| s.trim().is_empty())
        {
            err("a script model has id `script` and a non-empty `source`".into());
        }
        if d.board.is_some() {
            err("a script model takes no `board` section".into());
        }
        if let Some((k, _)) = d.model.params.iter().find(|(_, v)| !v.is_finite()) {
            err(format!("param `{k}` is not finite"));
        }
        return;
    }
    if d.model.source.is_some() {
        err("only script models take a `source`".into());
    }
    let Some(b) = BUILTINS.iter().find(|b| b.id == d.model.id) else {
        let known: Vec<_> = BUILTINS.iter().map(|b| b.id).collect();
        return err(format!(
            "unknown builtin model `{}` (known: {known:?})",
            d.model.id
        ));
    };
    if let Some(pins) = b.pins {
        let mut want: Vec<_> = pins.to_vec();
        // A pin the model does not name may stand only where a bus joins it (a button's second pair of legs).
        let bused: std::collections::BTreeSet<_> =
            d.buses.iter().flatten().map(String::as_str).collect();
        let mut have: Vec<_> = d
            .pins
            .iter()
            .map(|p| p.id.as_str())
            .filter(|p| pins.contains(p) || !bused.contains(p))
            .collect();
        want.sort();
        have.sort();
        if want != have {
            err(format!("model `{}` needs pins {pins:?}", b.id));
        }
    }
    let mut want: Vec<_> = b.params.to_vec();
    want.sort();
    if d.model
        .params
        .keys()
        .map(String::as_str)
        .ne(want.iter().copied())
    {
        err(format!(
            "model `{}` needs exactly the params {want:?}",
            b.id
        ));
    }
    if let Some(t) = &d.thermal
        && !(t.rth_ja > 0.0 && t.tj_max > 25.0)
    {
        err("thermal needs rth_ja > 0 and tj_max > 25 °C".into());
    }
    if let Some((k, _)) = d.model.params.iter().find(|(_, v)| !v.is_finite()) {
        err(format!("param `{k}` is not finite"));
    }
    if let Some(&a) = d.model.params.get("addr")
        && !(a.fract() == 0.0 && (8.0..=119.0).contains(&a))
    {
        err("addr must be a 7-bit I2C address, 0x08..0x77".into());
    }
    match (&d.board, b.id == "mcu") {
        (Some(board), true) => validate_board(d, board, &mut err),
        (None, true) => err("model `mcu` needs a `board` section".into()),
        (Some(_), false) => err("only model `mcu` takes a `board` section".into()),
        (None, false) => {}
    }
}

fn validate_board(d: &PartDef, b: &Board, err: &mut impl FnMut(String)) {
    let named = b.gpio.iter().filter(|g| !g.is_empty());
    let rails = b.rails.iter().map(|r| &r.pin);
    for pin in named
        .chain(rails)
        .chain(&b.led)
        .chain(std::iter::once(&"GND".to_string()))
    {
        if !d.has_pin(pin) {
            err(format!("board pin `{pin}` is not in pins"));
        }
    }
    if let Some(&p) = b.adc_pins.iter().find(|&&p| p as usize >= b.gpio.len()) {
        err(format!("adc pin {p} is beyond gpio"));
    }
    for u in &b.uarts {
        if [u.tx, u.rx]
            .iter()
            .any(|&p| b.gpio.get(p as usize).is_none_or(String::is_empty))
        {
            err(format!("uart {} pins must be named gpio", u.port));
        }
        if b.uarts.iter().filter(|v| v.port == u.port).count() > 1 {
            err(format!("uart {} is declared twice", u.port));
        }
    }
    if b.rails.iter().any(|r| !(r.i_max > 0.0 && r.r > 0.0)) {
        err("rails need r > 0 and i_max > 0".into());
    }
    let positive = [
        b.vcc,
        b.r_out,
        b.r_pullup,
        b.i_pin_warn,
        b.i_pin_max,
        b.i_rail_short,
    ];
    if b.ps_per_fuel == 0
        || b.sketch_ps_per_fuel == Some(0)
        || b.adc_max <= 0
        || positive.iter().any(|v| !(*v > 0.0 && v.is_finite()))
    {
        err("ps_per_fuel, adc_max, vcc, resistances and current limits must be > 0".into());
    }
    if !(0.0 < b.vil && b.vil < b.vih && b.vih <= b.vcc) {
        err("thresholds must satisfy 0 < vil < vih <= vcc".into());
    }
    if b.i_pin_warn > b.i_pin_max {
        err("i_pin_warn exceeds i_pin_max".into());
    }
    if b.i_vcc_max.is_some_and(|v| !(v > 0.0 && v.is_finite())) {
        err("i_vcc_max must be > 0".into());
    }
    if let Some(p) = &b.power {
        if !b.rails.iter().any(|r| r.pin == p.pin) {
            err(format!("power pin `{}` is not a rail", p.pin));
        }
        if !(0.0 < p.v_min && p.v_min < p.v_max && p.i_sleep >= 0.0 && p.i_active > 0.0) {
            err("power needs 0 < v_min < v_max, i_active > 0 and i_sleep >= 0".into());
        }
    }
    // Each define becomes one `-D` compiler argument: plain C identifiers only.
    let ident = |s: &str| {
        s.chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    if let Some(d) = b.defines.iter().find(|d| !ident(d)) {
        err(format!("define `{d}` is not a C identifier"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const META: &str =
        r#"{"schema":1,"id":"t","name":"T","version":"1.0.0","license":"CC0-1.0","authors":["x"]}"#;

    fn res(id: &str, extra: &str) -> String {
        format!(
            r#"[{{"schema":1,"id":"{id}","name":"R","version":"1.0.0","category":["passive"],{extra}
            "pins":[{{"id":"1","electrical":{{"kind":"passive"}}}},{{"id":"2","electrical":{{"kind":"passive"}}}}],
            "model":{{"kind":"builtin","id":"resistor","params":{{"ohms":220,"watts":0.25}}}},
            "visual":{{"layout":"resistor"}}}}]"#
        )
    }

    #[test]
    fn core_pack_artwork_names_every_pin() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packs/core");
        let pack = Pack::load_dir(&dir).unwrap_or_else(|e| panic!("{}", e.join("\n")));
        assert!(pack.parts.iter().any(|d| d.visual.svg.is_some()));
        // A pack whose artwork lacks pin 2 is refused, naming the part, file and pin.
        let tmp = std::env::temp_dir().join(format!("lt-svg-check-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("parts")).unwrap();
        std::fs::create_dir_all(tmp.join("svg")).unwrap();
        std::fs::write(tmp.join("pack.json"), META).unwrap();
        let part = res("t/r", "").replace(
            r#""layout":"resistor""#,
            r#""layout":"resistor","svg":"r.svg""#,
        );
        std::fs::write(tmp.join("parts/r.json"), part).unwrap();
        std::fs::write(tmp.join("svg/r.svg"), r#"<svg><circle id="pin-1"/></svg>"#).unwrap();
        let errs = Pack::load_dir(&tmp).unwrap_err();
        std::fs::remove_dir_all(&tmp).unwrap();
        assert_eq!(errs, ["t/r: svg/r.svg has no element id=\"pin-2\""]);
    }

    #[test]
    fn component_art_names_every_pin_and_stays_in_projects() {
        let def = |art: &str| -> PartDef {
            serde_json::from_str(&format!(
                r#"{{"schema":1,"id":"user/x","version":"1.0.0","name":"X","category":["user"],
                "pins":[{{"id":"IN","electrical":{{"kind":"io"}}}},{{"id":"GND","electrical":{{"kind":"ground"}}}}],
                "model":{{"kind":"script","id":"script","params":{{}},"source":"fn init() {{}}"}},
                "visual":{{"layout":"user","art":{art:?}}}}}"#
            ))
            .unwrap()
        };
        let both = r#"<svg><circle id="pin-IN"/><circle id="pin-GND"/></svg>"#;
        assert_eq!(validate_component(&def(both)), Ok(()));
        let errs = validate_component(&def(r#"<svg><circle id="pin-IN"/></svg>"#)).unwrap_err();
        assert_eq!(errs, ["user/x: visual.art has no element id=\"pin-GND\""]);
        let in_pack = res("t/r", "").replace(
            r#""layout":"resistor""#,
            r#""layout":"resistor","art":"<svg/>""#,
        );
        let errs = Pack::from_sources(META, &[("a.json", &in_pack)]).unwrap_err();
        assert!(
            errs[0].contains("visual.art is for project components"),
            "{errs:?}"
        );
    }

    #[test]
    fn core_pack_loads_and_resolves_aliases() {
        let core = core();
        for kind in ["uno", "esp32", "resistor", "led", "button", "pot"] {
            assert!(core.get(kind).is_some(), "{kind}");
        }
        assert_eq!(core.get("led").unwrap().id, "core/led-5mm-red");
        // M1a exit criterion: part library v1 has at least 150 in-house parts.
        assert!(core.parts.len() >= 150, "{}", core.parts.len());
    }

    #[test]
    fn valid_pack_passes() {
        let p =
            Pack::from_sources(META, &[("r.json", &res("t/r", r#""aliases":["r"],"#))]).unwrap();
        assert_eq!(p.get("r").unwrap().id, "t/r");
    }

    #[test]
    fn errors_are_collected() {
        let bad =
            res("other/R", r#""license":"GPL-3.0","#).replace("\"watts\":0.25", "\"wats\":0.25");
        let dup = res("t/r", r#""aliases":["t-r"],"#) + "";
        let dup2 = res("t/x", r#""aliases":["t-r"],"#);
        let errs = Pack::from_sources(
            META,
            &[("a.json", &bad), ("b.json", &dup), ("c.json", &dup2)],
        )
        .unwrap_err();
        let all = errs.join("\n");
        for want in [
            "id must be",
            "license `GPL-3.0`",
            "exactly the params",
            "`t-r` is already used",
        ] {
            assert!(all.contains(want), "{want} missing in:\n{all}");
        }
        let bus = res("t/r", r#""buses":[["1","3"]],"#);
        let errs = Pack::from_sources(META, &[("a.json", &bus)]).unwrap_err();
        assert!(errs[0].contains("bus pin `3`"), "{errs:?}");
        let leg = r#"{"id":"1b","electrical":{"kind":"passive"}}],"#;
        let extra = res("t/r", "").replacen("}],", &format!("}},{leg}"), 1);
        assert!(
            Pack::from_sources(META, &[("a.json", &extra)]).unwrap_err()[0].contains("needs pins")
        );
        let joined =
            res("t/r", r#""buses":[["1","1b"]],"#).replacen("}],", &format!("}},{leg}"), 1);
        assert!(Pack::from_sources(META, &[("a.json", &joined)]).is_ok());
        let typo = res("t/r", r#""colour":"red","#);
        let errs = Pack::from_sources(META, &[("a.json", &typo)]).unwrap_err();
        assert!(errs[0].contains("unknown field `colour`"), "{errs:?}");
    }
}
