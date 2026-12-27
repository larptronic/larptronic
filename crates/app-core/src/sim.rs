//! Simulator: fast- and accurate-mode boards + DC circuit + rule checks, in deterministic
//! virtual time.
//!
//! Scheduling is conservative and exact: every board reports its next event time (an I/O
//! request or a wake-up), and the earliest one is serviced first; stimuli are applied when
//! no board event precedes them. Ties break by board order, so runs are reproducible.
//! Accurate-mode cores observe their inputs continuously, so they run in batches that stop
//! at the next event of anything else (§4.6); two accurate cores leapfrog in 10 µs quanta.

use crate::actuators::{Actuator, Edges, ServoMotion, ServoSpec, l298n_channel};
use crate::i2c::{self, Chip, Display};
use crate::parts::{self, BoardModel};
use crate::project::Project;
use crate::spi::{self, SpiChip};
use circuit_solver::{Circuit, Element, Node, Solution, VT};
use libm::{exp, log, pow};
use mcu_accurate::Avr;
use mcu_fast::{FastBoard, Request, Step};
use part_library::{ModelKind, PinKind};
use script_host::{AST, Dynamic, Hook, Io, ScriptHost};
use serde::{Deserialize, Serialize};
use sim_core::{PS_PER_MS, PS_PER_S, PS_PER_US, SimTime, Trace};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Drive {
    Input,
    Pullup,
    Out(bool),
    /// Pulse train: high for `high_ns` of every `period_ns` (0 < high < period).
    Pwm {
        high_ns: u32,
        period_ns: u32,
    },
}

impl Drive {
    /// Pulse train for a period and high time, or a steady level at the extremes.
    fn pulses(period_ns: u32, high_ns: u32) -> Drive {
        match high_ns {
            0 => Drive::Out(false),
            h if h >= period_ns => Drive::Out(true),
            h => Drive::Pwm {
                high_ns: h,
                period_ns,
            },
        }
    }
}

/// `analogWrite` frequency in fast mode (the UNO's 490 Hz timer PWM).
const ANALOG_WRITE_PERIOD_NS: u32 = 2_040_816;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stimulus {
    pub t_ms: f64,
    pub part: String,
    #[serde(flatten)]
    pub action: Action,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "lowercase")]
pub enum Action {
    Press,
    Release,
    Set {
        key: String,
        value: f64,
    },
    /// Text typed into a board's serial monitor, received on its UART 0.
    Serial {
        text: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub code: String,
    pub severity: Severity,
    pub entity: String,
    pub message: String,
    /// Virtual time when first observed.
    pub t_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunReport {
    pub t_ms: f64,
    pub trace_hash: String,
    pub events: u64,
    pub serial: BTreeMap<String, String>,
    pub diagnostics: Vec<Diagnostic>,
    /// Average LED current in mA at the end of the run (PWM-weighted).
    pub leds_ma: BTreeMap<String, f64>,
    /// Probe id → volts.
    pub probes: BTreeMap<String, f64>,
    /// Board rails and batteries.
    pub supplies: Vec<Supply>,
    pub op: OpPoint,
    /// Board id → ESP-NOW MAC, for boards with a radio.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub radios: BTreeMap<String, String>,
    /// Display part id → what it shows.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub displays: BTreeMap<String, Display>,
    /// Servo, motor and buzzer part id → what it is doing.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub actuators: BTreeMap<String, Actuator>,
    /// The 3D bench at the end of the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mech: Option<MechReport>,
    /// Furthest time of a rewindable run (`Timeline`): a seek can go anywhere up to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_ms: Option<f64>,
}

/// Body poses (position in m, rotation quaternion x y z w), hinge angles (°), slide travels
/// (mm) and the pairs of bodies touching.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MechReport {
    pub bodies: BTreeMap<String, BodyPose>,
    pub joints_deg: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub joints_mm: BTreeMap<String, f64>,
    /// Speed of each joint a motor or a gear mesh turns.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub joints_rpm: BTreeMap<String, f64>,
    /// Torque each gear mesh delivers to the joint it turns (N·m, positive along its speed's
    /// axis).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub joints_nm: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contacts: Vec<[String; 2]>,
    /// The drone's test flight.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flight: Option<physics::flight::Report>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BodyPose {
    pub pos: [f64; 3],
    pub quat: [f64; 4],
}

/// Operating point at the end of the run: what a multimeter would read (PWM-weighted).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OpPoint {
    pub nets: Vec<NetOp>,
    pub parts: Vec<PartOp>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetOp {
    /// Endpoints joined in this net, `part.pin`.
    pub pins: Vec<String>,
    pub v: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartOp {
    pub id: String,
    /// Main branch current: body, collector or drain.
    pub i_ma: f64,
    /// Power dissipated in the part.
    pub p_mw: f64,
    /// Junction temperature at 25 °C ambient, for parts with a thermal model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tj_c: Option<f64>,
}

/// A board rail (`uno.5V`) or a battery (part id).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Supply {
    pub id: String,
    /// Terminal voltage and current delivered now.
    pub v: f64,
    pub i_ma: f64,
    /// Continuous rating.
    pub i_max_ma: f64,
    /// Batteries: average over the run, charge and energy drawn, and the life they imply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_ma: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charge_mah: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub energy_mwh: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub life_h: Option<f64>,
}

/// Firmware for one board: a fast-mode module (compiled sketch, or an interpreter such as
/// MicroPython plus the script it runs), or Intel HEX text for accurate mode (AVR boards).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Firmware {
    /// Wasm module, or Intel HEX (recognised by its leading `:`).
    pub wasm: Vec<u8>,
    #[serde(default)]
    pub script: Option<String>,
}

impl From<Vec<u8>> for Firmware {
    fn from(wasm: Vec<u8>) -> Self {
        Self { wasm, script: None }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Body,
    /// Board rail `n` of the part's board model.
    Supply(usize),
    Pin(usize, usize),
    Rail,
    /// Driver output `n` (L298N OUT1–OUT4).
    Out(usize),
    /// One LED of a multi-LED part: its pin in [`led_pins`].
    Led(usize),
    /// Relay contact COM–NO / COM–NC.
    Contact,
}

/// A meter reading with 4 significant digits and an SI prefix: `"3.300 V"`, `"-12.50 mA"`.
fn meter_text(x: f64, unit: &str) -> String {
    // Round to the 4 digits shown first, so 9.99996 reads "10.00", not "10.000".
    let x = if x == 0.0 {
        0.0
    } else {
        let step = libm::pow(10.0, libm::floor(libm::log10(libm::fabs(x))) - 3.0);
        libm::round(x / step) * step
    };
    let a = libm::fabs(x);
    let (scale, prefix) = if !(1e-9..1.0).contains(&a) {
        (1.0, "")
    } else if a >= 1e-3 {
        (1e3, "m")
    } else if a >= 1e-6 {
        (1e6, "µ")
    } else {
        (1e9, "n")
    };
    let v = libm::fabs(x * scale);
    let decimals = if v >= 100.0 {
        1
    } else if v >= 10.0 {
        2
    } else {
        3
    };
    format!("{:.decimals$} {prefix}{unit}", x * scale)
}

/// The LED pins of a multi-LED part model (each an LED to or from COM).
fn led_pins(model: &str) -> &'static [&'static str] {
    match model {
        "seg7" => &["A", "B", "C", "D", "E", "F", "G", "DP"],
        "rgb_led" => &["R", "G", "B"],
        _ => &[],
    }
}

#[derive(Clone)]
struct Tagged {
    part: usize,
    role: Role,
}

enum Mcu {
    Fast(Box<FastBoard>),
    Avr(Box<Avr>),
}

impl Clone for Mcu {
    fn clone(&self) -> Self {
        match self {
            Mcu::Avr(avr) => Mcu::Avr(avr.clone()),
            // A fast board is paused inside a wasm call, which cannot be copied (§4.7).
            Mcu::Fast(_) => unreachable!("Simulator::keyframe skips projects with fast boards"),
        }
    }
}

/// Two accurate cores never run more than this apart (§4.6).
const QUANTUM: SimTime = 10 * PS_PER_US;

#[derive(Clone)]
struct Board {
    part: usize,
    model: &'static BoardModel,
    fw: Option<Mcu>,
    /// Circuit node of each firmware pin (accurate mode reads them all).
    nodes: Vec<Node>,
    /// Input levels last given to an accurate core (bit per pin; kept between VIL and VIH).
    levels: u32,
    drives: Vec<Drive>,
    next: Option<Step>,
    uarts: Vec<Uart>,
    radio: Option<Radio>,
    /// I2C chips (indices into `Simulator::chips`) addressed by the last START, until STOP.
    i2c: Vec<usize>,
    /// Pulses seen on each pin (servo signals and tones made by toggling a pin).
    edges: Vec<Edges>,
    /// Fast-mode `attachInterrupt` pins: (pin, mode, last level).
    watches: Vec<(u8, u8, bool)>,
    /// In a sleep mode: the board draws its `power.i_sleep`.
    asleep: bool,
    /// In deep sleep until then, when its firmware boots again.
    wake_at: Option<SimTime>,
}

/// 28BYJ-48 on a ULN2003 board: half-step index of the last valid coil pattern and position.
#[derive(Clone)]
struct Stepper {
    /// Index of the part in `bridges` (its IN1–IN4 levels).
    k: usize,
    phase: Option<u8>,
    half_steps: i64,
    /// Rate window: its start (first step) and the half-steps taken since.
    window: Option<(SimTime, i64)>,
}

/// Half-step coil patterns (bit 0 = IN1 … bit 3 = IN4), in rotation order.
const HALF_STEPS: [u8; 8] = [
    0b0001, 0b0011, 0b0010, 0b0110, 0b0100, 0b1100, 0b1000, 0b1001,
];

/// A servo and the firmware pins on its signal net.
#[derive(Clone)]
struct Servo {
    part: usize,
    sources: Vec<(usize, usize)>,
    motion: ServoMotion,
}

/// Logic-driven switches, the fixed point of their inputs: L298N output levels per OUT1–OUT4
/// (`None`: off); a relay module's contact in slot 0 (`Some(true)`: COM–NO closed).
type Bridge = [Option<bool>; 4];

/// The 3D bench: rigid bodies stepped every millisecond of virtual time (§6.5).
#[derive(Clone)]
struct MechSim {
    world: physics::World,
    /// The drone's battery part.
    drone: Option<usize>,
    /// Per joint: the index in `servos` of the servo driving it, and its zero angle (°).
    drives: Vec<Option<(usize, f64)>>,
    /// Time of the next physics step.
    next: SimTime,
    steps: u64,
    /// Per servo: its joints' torque as a fraction of the rated one, in `LOAD_STEPS` steps.
    load: Vec<u8>,
    /// Per servo: milliseconds it has pushed at full torque after its own slew ended.
    held_ms: Vec<u32>,
    /// Per joint: the DC motor part turning it, if any.
    motors: Vec<Option<usize>>,
    /// Per body: its surface reflectance, for reflective sensors.
    reflectance: Vec<f32>,
    /// Per joint: its motor's back-EMF in `EMF_STEP`s (0 without a motor).
    emf: Vec<i32>,
    /// Per joint: milliseconds its motor has been powered in the current window, and the
    /// joint angle when the window started.
    watch: Vec<(u32, f32)>,
    mounts: Vec<Mounted>,
}

/// A circuit sensor fed from the bench through its live params, every step.
#[derive(Clone)]
enum Mounted {
    /// An MPU6050 lying flat on a body, its x along the body's x: `ax…gz` in g and °/s.
    Imu { part: usize, body: usize },
    /// An encoder on a joint: `position` in detents, from the joint angle unwrapped (rad).
    Encoder {
        part: usize,
        joint: usize,
        turned: f64,
        last: f64,
    },
    /// A switch (lever microswitch, bumper) on a body: `on` while the body touches another.
    /// shortcut: no lever travel or actuation force, any touch closes it; model both with a
    /// spring-loaded prismatic plunger if bounce or force thresholds matter.
    Switch { part: usize, body: usize },
    /// A ranging sensor (a part with `distance_cm`, e.g. HC-SR04) on a body, looking along the
    /// body's x from its centre: `distance_cm` to the nearest other body echoing within its
    /// 15° cone, 500 when nothing is within 4.5 m (beyond the module's 4 m, so it times out).
    /// With `reflect` (the part also has `reflectance`, e.g. an IR obstacle module) it looks
    /// along one thin ray instead and also gets the hit body's `reflectance`, 0 with none.
    Ranger {
        part: usize,
        body: usize,
        reflect: bool,
    },
    /// A reflective sensor (a part with `reflectance`, e.g. TCRT5000) on a body, looking along
    /// the body's x: the mean `reflectance` over its spot (`SPOT_M`) of the first other body
    /// within `REFLECT_M`, 0 (no light back) where there is none.
    /// shortcut: a fixed 6 mm square spot of 16 equally weighted rays, whatever the height;
    /// widen and weight it with distance if sensor height matters.
    Reflector { part: usize, body: usize },
}

/// Half the width of a reflective sensor's spot (m): a TCRT5000 a few mm off a surface sees
/// ~6 mm across.
const SPOT_M: f32 = 0.003;
/// Rays across a reflective sensor's spot.
const SPOT_N: usize = 16;

/// How far a reflective sensor sees (m): a TCRT5000 reads up to ~15 mm.
const REFLECT_M: f32 = 0.02;

/// What a solved circuit depends on besides the project: pin drives, servo loads, back-EMFs.
type StateKey = (Vec<Drive>, Vec<u8>, Vec<i32>);

/// Current above a battery's continuous rating for this long (ms) is an overload.
const OVER_MS: u64 = 500;

/// Back-EMF resolution seen by the circuit (V); the bench computes the exact current itself.
/// shortcut: each step re-solves the circuit while a wheel speeds up; coarser if that is slow.
const EMF_STEP: f64 = 0.05;

/// Servo load resolution: each step re-solves the circuit once (cached by state).
/// shortcut: 1/8 of the stall current per step (~80 mA for an SG90); finer if a rail check needs it.
const LOAD_STEPS: u8 = 8;
/// Full torque this long after the servo's slew ended means the bench load holds it.
const STALL_MS: u32 = 200;

/// A user component instance running its Rhai behavior (§8.3).
#[derive(Clone)]
struct ScriptPart {
    part: usize,
    /// `None` when the script did not compile (the part is faulted from the start).
    ast: Option<AST>,
    state: Dynamic,
    /// Pins the script drives → volts (behind `r_out`, relative to ground).
    drives: BTreeMap<String, f64>,
    /// Last logic level seen on each input pin, for `on_pin_change`.
    levels: BTreeMap<String, bool>,
    timer: Option<SimTime>,
    faulted: bool,
    /// Last `show(text)`: the part's display rows.
    shown: Option<String>,
}

/// Script pin defaults when the component declares no `vih`/`vil`/`r_out` params (TTL-like
/// thresholds work for 3.3 V and 5 V logic).
const SCRIPT_VIH: f64 = 2.0;
const SCRIPT_VIL: f64 = 0.8;
const SCRIPT_R_OUT: f64 = 25.0;
/// Pin-change hooks may drive pins that trigger other hooks; this bounds one cascade.
const MAX_REACT_ROUNDS: usize = 16;

/// ESP-NOW endpoint of a board with a radio.
#[derive(Clone)]
struct Radio {
    mac: [u8; 6],
    on: bool,
    /// Received frames not yet read: arrival time, sender MAC, payload.
    inbox: VecDeque<(SimTime, [u8; 6], Vec<u8>)>,
    /// On the Wi-Fi network from then on (joining until then).
    wifi_up: Option<SimTime>,
    ip: [u8; 4],
    /// Open UDP sockets by local port: queued datagrams (arrival, sender IP, sender port, data).
    socks: BTreeMap<u16, VecDeque<Datagram>>,
}

/// A UDP datagram waiting in a socket: arrival time, sender IP, sender port, payload.
type Datagram = (SimTime, [u8; 4], u16, Vec<u8>);

impl Radio {
    fn wifi_ok(&self, t: SimTime) -> bool {
        self.wifi_up.is_some_and(|u| u <= t)
    }
}

/// ESP-NOW on 802.11b at 1 Mbps (§4.6): long preamble + PLCP header, then 8 µs per byte.
/// shortcut: one shared channel, no range, interference or loss model; frames are never
/// corrupted and CSMA is modelled as perfect serialisation of the medium.
const AIR_PREAMBLE: SimTime = 192 * PS_PER_US;
const AIR_BYTE: SimTime = 8 * PS_PER_US;
/// MAC header, ESP-NOW vendor action header and FCS around the payload (bytes).
const AIR_OVERHEAD_BYTES: u64 = 43;
/// SIFS + ACK frame at 1 Mbps: the channel stays busy after a unicast frame.
const AIR_ACK: SimTime = (10 + 304) * PS_PER_US;
/// Driver latency from the end of the frame to the receive queue (estimate).
const RADIO_RX_LATENCY: SimTime = 50 * PS_PER_US;
/// Receive buffer (MicroPython `rxbuf` default), each frame taking sender MAC + payload.
const RADIO_RX_BUFFER: usize = 526;
/// Wi-Fi (§4.6): one access point every radio board can join, 192.168.4.0/24, 802.11g at
/// 24 Mbps; a datagram crosses the air twice (station → AP → station).
/// shortcut: no association handshake, DHCP, ARP, TCP or DNS; joining takes a fixed time and
/// any SSID or password works. Model them when sketches depend on their failures.
const WIFI_JOIN: SimTime = 500 * PS_PER_MS;
const WIFI_PREAMBLE: SimTime = 20 * PS_PER_US;
const WIFI_BYTE: SimTime = PS_PER_US / 3;
/// 802.11 MAC header + FCS, LLC/SNAP, IPv4 and UDP headers (bytes).
const WIFI_OVERHEAD_BYTES: u64 = 64;
/// Stack latency from the last frame to the socket queue (estimate).
const WIFI_RX_LATENCY: SimTime = 100 * PS_PER_US;
/// Datagrams a socket holds unread (lwIP's receive mailbox); later ones are dropped.
const UDP_QUEUE: usize = 16;
const BROADCAST: [u8; 6] = [0xff; 6];

/// A hardware UART: byte-level, 10 bit-times per byte (8N1).
#[derive(Clone)]
struct Uart {
    port: u8,
    tx: usize,
    rx: usize,
    /// 0 until the firmware starts it (`Serial.begin`, `machine.UART`).
    baud: u32,
    /// When the transmitter finishes the bytes already queued.
    tx_free: SimTime,
    /// Received bytes not yet read, with their arrival time (stop bit end).
    inbox: VecDeque<(SimTime, u8)>,
}

/// Receive buffer size (AVR core: 64 bytes); bytes arriving into a full buffer are lost.
/// shortcut: one size for every board; the ESP32 driver defaults to 256.
const RX_BUFFER: usize = 64;
/// Baud rates further apart than this do not frame (8N1 tolerates roughly ±3–5%).
const BAUD_TOLERANCE: f64 = 0.03;

#[derive(Clone)]
struct Solved {
    circuit: Circuit,
    tags: Vec<Tagged>,
    on: Solution,
    /// Solution with every PWM pin low, when any pin is PWM (two-state solve, §5.3).
    off: Option<Solution>,
}

#[derive(Clone)]
pub struct Simulator {
    project: Project,
    pin_node: BTreeMap<String, Node>,
    nodes: usize,
    boards: Vec<Board>,
    /// Input log: every stimulus, applied (before `next_stim`) or queued; `true` = injected.
    pub(crate) stimuli: Vec<(SimTime, Stimulus, bool)>,
    pub(crate) next_stim: usize,
    closed: BTreeSet<usize>,
    overrides: BTreeMap<(usize, String), f64>,
    now: SimTime,
    trace: Trace,
    serial: BTreeMap<String, Vec<u8>>,
    solved: Option<Solved>,
    /// Solved circuits by pin-drive state: firmware toggling pins revisits a few states.
    cache: BTreeMap<StateKey, Solved>,
    /// Battery part index → (charge in A·s, energy in J) drawn so far.
    drawn: BTreeMap<usize, (f64, f64)>,
    /// Battery part index → since when it has delivered more than its continuous rating.
    over_since: BTreeMap<usize, SimTime>,
    diagnostics: Vec<Diagnostic>,
    seen: BTreeSet<(String, String)>,
    /// When the shared 2.4 GHz channel is next free.
    air_free: SimTime,
    /// Radio loss generator state (splitmix64).
    rng: u64,
    /// Rhai host, created only when the project has script parts.
    host: Option<Arc<ScriptHost>>,
    scripts: Vec<ScriptPart>,
    scripts_started: bool,
    /// I2C peripherals: part index and state.
    chips: Vec<(usize, Chip)>,
    /// SPI devices: part, state, CS level last seen.
    spi_chips: Vec<(usize, SpiChip, bool)>,
    servos: Vec<Servo>,
    steppers: Vec<Stepper>,
    /// Passive buzzers and the firmware pins on their `+` net.
    buzzers: Vec<(usize, Vec<(usize, usize)>)>,
    /// L298N part indices, in the order of the `Bridge` states given to `build`.
    bridges: Vec<usize>,
    mech: Option<MechSim>,
}

impl Simulator {
    /// `firmware` maps board part id → its firmware. Boards without firmware stay idle.
    pub fn new(
        project: Project,
        firmware: &BTreeMap<String, Firmware>,
        stimuli: Vec<Stimulus>,
    ) -> Result<Self, String> {
        if let Some(p) = project.radio_loss
            && !(0.0..=1.0).contains(&p)
        {
            return Err(format!("radio_loss must be between 0 and 1 (got {p})"));
        }
        let (pin_node, nodes) = build_nets(&project);
        let mut boards = vec![];
        for (i, part) in project.parts.iter().enumerate() {
            if let Some(model) = parts::board(&part.kind) {
                let fw = match firmware.get(&part.id) {
                    Some(f) if f.wasm.first() == Some(&b':') => {
                        if model.mcu != "ATmega328P" {
                            return Err(format!(
                                "{}: accurate mode (HEX firmware) supports ATmega328P boards only",
                                part.id
                            ));
                        }
                        let hex = std::str::from_utf8(&f.wasm).map_err(|e| e.to_string());
                        let avr = hex
                            .and_then(mcu_accurate::parse_hex)
                            .and_then(|img| Avr::new(&img))
                            .map_err(|e| format!("{}: {e}", part.id))?;
                        Some(Mcu::Avr(Box::new(avr)))
                    }
                    Some(f) => Some(Mcu::Fast(Box::new(
                        FastBoard::with_script(
                            &f.wasm,
                            mcu_fast::BoardProfile {
                                ps_per_fuel: match &f.script {
                                    None => model.sketch_ps_per_fuel.unwrap_or(model.ps_per_fuel),
                                    Some(_) => model.ps_per_fuel,
                                },
                            },
                            f.script.as_deref().map(str::as_bytes),
                        )
                        .map_err(|e| format!("{}: {e}", part.id))?,
                    ))),
                    None => None,
                };
                let nodes = (model.gpio.iter())
                    .map(|g| match g.as_str() {
                        "" => 0,
                        g => pin_node[&format!("{}.{g}", part.id)],
                    })
                    .collect();
                boards.push(Board {
                    part: i,
                    model,
                    fw,
                    nodes,
                    levels: 0,
                    drives: vec![Drive::Input; model.gpio.len()],
                    next: None,
                    uarts: model
                        .uarts
                        .iter()
                        .map(|u| Uart {
                            port: u.port,
                            tx: u.tx as usize,
                            rx: u.rx as usize,
                            baud: 0,
                            tx_free: 0,
                            inbox: VecDeque::new(),
                        })
                        .collect(),
                    radio: model.radio.then(|| Radio {
                        mac: mac_of(&part.id),
                        on: false,
                        inbox: VecDeque::new(),
                        wifi_up: None,
                        ip: [192, 168, 4, 2 + boards.len() as u8],
                        socks: BTreeMap::new(),
                    }),
                    i2c: vec![],
                    edges: vec![Edges::default(); model.gpio.len()],
                    watches: vec![],
                    asleep: false,
                    wake_at: None,
                });
            }
        }
        if let Some(id) = firmware
            .keys()
            .find(|id| !boards.iter().any(|b| project.parts[b.part].id == **id))
        {
            return Err(format!(
                "firmware given for `{id}`, which is not a board in the project"
            ));
        }
        let script_parts: Vec<usize> = (0..project.parts.len())
            .filter(|&i| {
                project
                    .def(&project.parts[i].kind)
                    .is_some_and(|d| d.model.kind == ModelKind::Script)
            })
            .collect();
        let host = (!script_parts.is_empty()).then(|| Arc::new(ScriptHost::new()));
        let scripts = script_parts
            .into_iter()
            .map(|part| {
                let def = project.def(&project.parts[part].kind).expect("script part");
                let src = def.model.source.as_deref().unwrap_or("");
                ScriptPart {
                    part,
                    ast: host.as_ref().and_then(|h| h.compile(src).ok()),
                    state: ScriptHost::new_state(),
                    drives: BTreeMap::new(),
                    levels: BTreeMap::new(),
                    timer: None,
                    faulted: false,
                    shown: None,
                }
            })
            .collect();
        let mut stims = vec![];
        for s in stimuli {
            check_target(&project, &s.part, &s.action)?;
            if !(s.t_ms.is_finite() && s.t_ms >= 0.0) {
                return Err(format!("stimulus time {} is invalid", s.t_ms));
            }
            stims.push(((s.t_ms * PS_PER_MS as f64) as SimTime, s, false));
        }
        stims.sort_by_key(|(t, ..)| *t); // stable: equal times keep file order
        // Firmware pins wired to a part's pin (servo signal, buzzer input).
        let sources = |part: &str, pin: &str| -> Vec<(usize, usize)> {
            let net = pin_node[&format!("{part}.{pin}")];
            (boards.iter().enumerate())
                .flat_map(|(b, bd)| {
                    (bd.nodes.iter().enumerate())
                        .filter(move |(_, n)| **n == net)
                        .map(move |(pin, _)| (b, pin))
                })
                .collect()
        };
        let parts_list = &project.parts;
        let of_model = |m: &'static str| {
            (0..parts_list.len()).filter(move |&i| parts::model(&parts_list[i].kind) == m)
        };
        let servos: Vec<Servo> = of_model("servo")
            .map(|part| Servo {
                part,
                sources: sources(&project.parts[part].id, "SIG"),
                motion: ServoMotion {
                    from: 0.0,
                    t0: 0,
                    target: 0.0,
                },
            })
            .collect();
        let buzzers = of_model("buzzer")
            .map(|part| (part, sources(&project.parts[part].id, "+")))
            .collect();
        let bridges: Vec<usize> = (of_model("l298n").chain(of_model("relay")))
            .chain(of_model("stepper"))
            .collect();
        let steppers = (bridges.iter().enumerate())
            .filter(|(_, p)| parts::model(&project.parts[**p].kind) == "stepper")
            .map(|(k, _)| Stepper {
                k,
                phase: None,
                half_steps: 0,
                window: None,
            })
            .collect();
        let mech = match &project.mech {
            None => None,
            Some(m) => {
                let world = physics::World::new(m).map_err(|e| format!("mech: {e}"))?;
                let drone = match m.drone.as_ref().and_then(|d| d.battery.as_ref()) {
                    Some(id) => {
                        let part = crate::drone::battery(&project, id)?;
                        project.parts.iter().position(|p| p.id == part.id)
                    }
                    None => None,
                };
                let drives = (m.joints.iter())
                    .map(|j| match &j.servo {
                        None => Ok(None),
                        Some(id) => (servos.iter())
                            .position(|s| project.parts[s.part].id == *id)
                            .map(|k| Some((k, f64::from(j.zero_deg))))
                            .ok_or_else(|| format!("mech joint `{}`: `{id}` is not a servo", j.id)),
                    })
                    .collect::<Result<_, String>>()?;
                let motors = (m.joints.iter())
                    .map(|j| match (&j.motor, &j.servo) {
                        (None, _) => Ok(None),
                        (Some(_), Some(_)) => Err(format!(
                            "mech joint `{}`: driven by a servo or a motor, not both",
                            j.id
                        )),
                        (Some(id), None) => (0..project.parts.len())
                            .find(|&i| {
                                project.parts[i].id == *id
                                    && parts::model(&project.parts[i].kind) == "dc_motor"
                            })
                            .map(Some)
                            .ok_or_else(|| {
                                format!("mech joint `{}`: `{id}` is not a DC motor", j.id)
                            }),
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                let mounts = (m.mounts.iter())
                    .map(|mt| {
                        let part = (project.parts.iter())
                            .position(|p| p.id == mt.part)
                            .ok_or_else(|| format!("mech mount: unknown part `{}`", mt.part))?;
                        let kind = &project.parts[part].kind;
                        let index = |ids: Vec<&String>, id: &str| {
                            ids.iter()
                                .position(|x| *x == id)
                                .ok_or_else(|| format!("mech mount `{}`: unknown `{id}`", mt.part))
                        };
                        match (&mt.body, &mt.joint) {
                            (Some(b), None) if parts::model(kind) == "mpu6050" => {
                                Ok(Mounted::Imu {
                                    part,
                                    body: index(m.bodies.iter().map(|b| &b.id).collect(), b)?,
                                })
                            }
                            (Some(b), None) if matches!(parts::model(kind), "switch" | "spdt") => {
                                Ok(Mounted::Switch {
                                    part,
                                    body: index(m.bodies.iter().map(|b| &b.id).collect(), b)?,
                                })
                            }
                            (Some(b), None)
                                if project.def(kind).is_some_and(|d| {
                                    d.model.params.contains_key("distance_cm")
                                }) =>
                            {
                                Ok(Mounted::Ranger {
                                    part,
                                    body: index(m.bodies.iter().map(|b| &b.id).collect(), b)?,
                                    reflect: project.def(kind).is_some_and(|d| {
                                        d.model.params.contains_key("reflectance")
                                    }),
                                })
                            }
                            (Some(b), None)
                                if project.def(kind).is_some_and(|d| {
                                    d.model.params.contains_key("reflectance")
                                }) =>
                            {
                                Ok(Mounted::Reflector {
                                    part,
                                    body: index(m.bodies.iter().map(|b| &b.id).collect(), b)?,
                                })
                            }
                            (None, Some(j))
                                if project.def(kind).is_some_and(|d| {
                                    d.model.params.contains_key("detents_per_rev")
                                }) =>
                            {
                                Ok(Mounted::Encoder {
                                    part,
                                    joint: index(m.joints.iter().map(|j| &j.id).collect(), j)?,
                                    turned: 0.0,
                                    last: 0.0,
                                })
                            }
                            _ => Err(format!(
                                "mech mount `{}`: an MPU6050, a switch, a ranger or a line sensor rides a body, an encoder a joint",
                                mt.part
                            )),
                        }
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                Some(MechSim {
                    drone,
                    reflectance: m.bodies.iter().map(|b| b.reflectance).collect(),
                    mounts,
                    emf: vec![0; motors.len()],
                    watch: vec![(0, 0.0); motors.len()],
                    motors,
                    world,
                    drives,
                    next: 0,
                    steps: 0,
                    load: vec![0; servos.len()],
                    held_ms: vec![0; servos.len()],
                })
            }
        };
        Ok(Self {
            mech,
            servos,
            steppers,
            buzzers,
            bridges,
            pin_node,
            nodes,
            boards,
            stimuli: stims,
            next_stim: 0,
            closed: BTreeSet::new(),
            overrides: BTreeMap::new(),
            now: 0,
            trace: Trace::default(),
            serial: BTreeMap::new(),
            solved: None,
            cache: BTreeMap::new(),
            drawn: BTreeMap::new(),
            over_since: BTreeMap::new(),
            diagnostics: vec![],
            seen: BTreeSet::new(),
            air_free: 0,
            rng: project.seed.unwrap_or(1),
            host,
            scripts,
            scripts_started: false,
            chips: (project.parts.iter().enumerate())
                .filter_map(|(i, p)| Some((i, Chip::new(parts::model(&p.kind))?)))
                .collect(),
            spi_chips: (project.parts.iter().enumerate())
                .filter(|(_, p)| spi::MODELS.contains(&parts::model(&p.kind)))
                .map(|(i, p)| (i, SpiChip::new(parts::model(&p.kind)), true))
                .collect(),
            project,
        })
    }

    pub fn now(&self) -> SimTime {
        self.now
    }

    /// A copy to resume from later, or `None` when a fast board makes that impossible.
    pub fn keyframe(&self) -> Option<Self> {
        let fast = |b: &Board| matches!(b.fw, Some(Mcu::Fast(_)));
        (!self.boards.iter().any(fast)).then(|| self.clone())
    }

    /// Applies a user interaction (button press, knob turn) at the current virtual time.
    pub fn inject(&mut self, part: &str, action: Action) -> Result<(), String> {
        check_target(&self.project, part, &action)?;
        // Every queued stimulus before `next_stim` is ≤ now, every one after is > now: order is kept.
        let s = Stimulus {
            t_ms: self.now as f64 / PS_PER_MS as f64,
            part: part.into(),
            action,
        };
        self.stimuli.insert(self.next_stim, (self.now, s, true));
        self.apply_stimulus();
        Ok(())
    }

    /// Advances virtual time to `t_end` (or until nothing is left to happen).
    pub fn run_until(&mut self, t_end: SimTime) {
        self.ensure_solved();
        self.start_scripts();
        self.react(); // a stimulus injected since the last run may have moved a script input
        self.watch_interrupts();
        loop {
            for b in &mut self.boards {
                if let (None, Some(Mcu::Fast(fw))) = (&b.next, &mut b.fw) {
                    b.next = Some(fw.run());
                }
            }
            let stim = self.stimuli.get(self.next_stim).map(|(t, ..)| (*t, 0, 0));
            let script = (self.scripts.iter().enumerate())
                .filter_map(|(k, s)| s.timer.map(|t| (t, 2, k)))
                .min();
            // A bench switch can flip a pin at any bench step: accurate cores stop there to see it.
            let bench = (self.mech.as_ref())
                .filter(|m| (m.mounts.iter()).any(|mt| matches!(mt, Mounted::Switch { .. })))
                .map(|m| m.next);
            for i in 0..self.boards.len() {
                if self.boards[i].next.is_none() && matches!(self.boards[i].fw, Some(Mcu::Avr(_))) {
                    let limit = [stim, script]
                        .into_iter()
                        .flatten()
                        .map(|e| e.0)
                        .chain(bench)
                        .chain(self.other_boards_horizon(i))
                        .fold(t_end, SimTime::min);
                    self.run_avr(i, limit);
                }
            }
            // Equal times: stimuli, then boards (by index), then script timers (by part order),
            // then accurate cores that only reached their batch limit (class 3).
            let board = (self.boards.iter().enumerate())
                .filter_map(|(i, b)| match (&b.next, &b.fw) {
                    (Some(Step::Wait(t)), Some(Mcu::Avr(_))) => Some((*t, 3, i)),
                    (Some(Step::Request(t, _)) | Some(Step::Wait(t)), _) => Some((*t, 1, i)),
                    _ => None,
                })
                .min();
            match [stim, board, script].into_iter().flatten().min() {
                // An accurate core waiting at `t_end` has nothing left to do before it.
                Some((t, class, i)) if t <= t_end && !(class == 3 && t >= t_end) => {
                    self.advance(t);
                    match class {
                        0 => self.apply_stimulus(),
                        1 | 3 => self.service(i),
                        _ => {
                            self.scripts[i].timer = None;
                            self.run_hook(i, Hook::Timer);
                        }
                    }
                }
                _ => {
                    self.advance(t_end);
                    break;
                }
            }
            self.react();
            self.watch_interrupts();
            self.watch_spi_cs();
            self.update_steppers();
            self.report_halts();
        }
        // A board that halted with nothing else scheduled left the loop above at `break`.
        self.report_halts();
    }

    pub fn report(&mut self) -> RunReport {
        self.ensure_solved();
        let s = self.solved.as_ref().expect("solved");
        let mut leds_ma = BTreeMap::new();
        for (e, tag) in s.circuit.elements.iter().zip(&s.tags) {
            let part = &self.project.parts[tag.part];
            let model = parts::model(&part.kind);
            let name = match (tag.role, e, model) {
                (Role::Body, Element::Diode { .. }, "led") => part.id.clone(),
                (Role::Body, Element::Diode { .. }, "mcu") => format!("{}.L", part.id),
                (Role::Led(k), ..) => format!("{}.{}", part.id, led_pins(model)[k]),
                _ => continue,
            };
            let i_on = s.on.current(e);
            let i = match &s.off {
                Some(off) => {
                    let duty = self.pwm_duty();
                    duty * i_on + (1.0 - duty) * off.current(e)
                }
                None => i_on,
            };
            leds_ma.insert(name, libm::round(i * 1e4) / 10.0);
        }
        let mut diagnostics = self.diagnostics.clone();
        diagnostics.sort_by(|a, b| b.severity.cmp(&a.severity).then(a.t_ms.total_cmp(&b.t_ms)));
        let meters = self.meters();
        RunReport {
            t_ms: self.now as f64 / PS_PER_MS as f64,
            trace_hash: format!("{:016x}", self.trace.hash()),
            events: self.trace.events,
            serial: self
                .serial
                .iter()
                .map(|(k, v)| (k.clone(), String::from_utf8_lossy(v).into_owned()))
                .collect(),
            diagnostics,
            leds_ma,
            probes: self.probes(),
            supplies: self.supplies(),
            op: self.operating_point(),
            radios: self
                .boards
                .iter()
                .filter_map(|b| {
                    Some((
                        self.project.parts[b.part].id.clone(),
                        mac_text(&b.radio.as_ref()?.mac),
                    ))
                })
                .collect(),
            displays: self
                .chips
                .iter()
                .filter_map(|(part, chip)| {
                    let powered = self.powered(*part);
                    Some((self.project.parts[*part].id.clone(), chip.display(powered)?))
                })
                .chain(self.spi_chips.iter().filter_map(|(part, chip, _)| {
                    let powered = self.powered(*part);
                    Some((self.project.parts[*part].id.clone(), chip.display(powered)?))
                }))
                .chain(meters)
                .chain(self.scripts.iter().filter_map(|sp| {
                    // The script decides what an unpowered display shows.
                    let rows = sp.shown.as_ref()?.split('\n').map(String::from).collect();
                    Some((
                        self.project.parts[sp.part].id.clone(),
                        Display::Text {
                            rows,
                            on: true,
                            backlight: false,
                        },
                    ))
                }))
                .collect(),
            actuators: self.actuators(),
            mech: self.mech_report(),
            end_ms: None,
        }
    }

    /// Servo supply and stall, motor stall, H-bridge output current.
    fn check_actuators(&mut self, c: &Circuit, tags: &[Tagged], s: &Solution) {
        for k in 0..self.servos.len() {
            let part = self.servos[k].part;
            let id = self.project.parts[part].id.clone();
            let v = self.supply_v(part, s);
            let max = self.param(part, "v_max");
            if v > max {
                self.diag(
                    "SUPPLY_OVERVOLTAGE",
                    Severity::Error,
                    &id,
                    format!("{v:.1} V supply, max {max:.1} V"),
                );
            }
            if self.servo_stalled(part) && v >= self.param(part, "v_min") {
                let r = self.param(part, "r_stall").max(1e-3);
                self.diag(
                    "SERVO_STALLED",
                    Severity::Warning,
                    &id,
                    format!(
                        "load {:.3} N·m ≥ stall torque {:.3} N·m: the servo cannot move and draws {:.0} mA",
                        self.param(part, "load_nm"),
                        self.param(part, "torque_nm"),
                        v / r * 1e3
                    ),
                );
            }
        }
        for (e, tag) in c.elements.iter().zip(tags) {
            let id = self.project.parts[tag.part].id.clone();
            match (tag.role, e) {
                (Role::Body, &Element::Motor { a, b, .. }) => {
                    let v = s.v[a] - s.v[b];
                    if v.abs() > 0.1 && s.speed(e) == 0.0 {
                        self.diag(
                            "MOTOR_STALLED",
                            Severity::Warning,
                            &id,
                            format!(
                                "{v:.1} V cannot turn the load ({:.4} N·m): stall current {:.0} mA",
                                self.param(tag.part, "load_nm"),
                                s.current(e).abs() * 1e3
                            ),
                        );
                    }
                }
                (Role::Out(n), Element::Resistor { .. }) => {
                    let (i, max) = (s.current(e).abs(), self.param(tag.part, "i_max"));
                    if i > max {
                        self.diag(
                            "DRIVER_OVERCURRENT",
                            Severity::Error,
                            &id,
                            format!(
                                "OUT{} carries {:.2} A, max {:.1} A per channel",
                                n + 1,
                                i,
                                max
                            ),
                        );
                    }
                }
                (Role::Contact, Element::Resistor { .. }) => {
                    let (i, max) = (s.current(e).abs(), self.param(tag.part, "i_contact_max"));
                    if i > max {
                        self.diag(
                            "CONTACT_OVERCURRENT",
                            Severity::Error,
                            &id,
                            format!("contact carries {i:.2} A, max {max} A"),
                        );
                    }
                }
                _ => {}
            }
        }
    }

    /// VCC − GND of a part with those pins.
    fn supply_v(&self, part: usize, s: &Solution) -> f64 {
        let id = &self.project.parts[part].id;
        s.v[self.pin_node[&format!("{id}.VCC")]] - s.v[self.pin_node[&format!("{id}.GND")]]
    }

    /// Actuator states at the current time: servo angles, motor speeds, buzzer pitch.
    fn actuators(&self) -> BTreeMap<String, Actuator> {
        let mut out = BTreeMap::new();
        let id = |part: usize| self.project.parts[part].id.clone();
        for sv in &self.servos {
            let a = sv.motion.angle(self.now, self.param(sv.part, "deg_per_s"));
            out.insert(
                id(sv.part),
                Actuator::Servo {
                    angle_deg: round_to(a, 1),
                },
            );
        }
        let solved = self.solved.as_ref().expect("solved");
        for (e, tag) in solved.circuit.elements.iter().zip(&solved.tags) {
            if let (Role::Body, Element::Motor { .. }) = (tag.role, e) {
                let gear = self.param(tag.part, "gear").max(1e-6);
                let rpm = self.avg(|s| s.speed(e)) * 60.0 / core::f64::consts::TAU / gear;
                out.insert(
                    id(tag.part),
                    Actuator::Motor {
                        rpm: round_to(rpm, 0),
                    },
                );
            }
        }
        if let Some(m) = &self.mech {
            for (j, p) in m.motors.iter().enumerate() {
                if let Some(p) = *p {
                    let rpm = f64::from(m.world.speed(j)) * 60.0 / core::f64::consts::TAU;
                    out.insert(
                        id(p),
                        Actuator::Motor {
                            rpm: round_to(rpm, 0),
                        },
                    );
                }
            }
        }
        for st in &self.steppers {
            let part = self.bridges[st.k];
            let deg = st.half_steps as f64 * 180.0 / self.param(part, "steps_per_rev").max(1.0);
            out.insert(
                id(part),
                Actuator::Stepper {
                    angle_deg: round_to(deg, 1),
                    steps: st.half_steps,
                },
            );
        }
        for (part, sources) in &self.buzzers {
            let hz = match self.pulses_on(sources) {
                Some((_, Some(period))) => PS_PER_S as f64 / period as f64,
                _ => 0.0,
            };
            out.insert(
                id(*part),
                Actuator::Tone {
                    hz: round_to(hz, 1),
                },
            );
        }
        // Active buzzers sound at their own pitch whenever the supply across them is enough.
        let s = &self.solved.as_ref().expect("solved").on;
        for (part, p) in self.project.parts.iter().enumerate() {
            if parts::model(&p.kind) == "buzzer_active" {
                let v = s.v[self.pin_node[&format!("{}.+", p.id)]]
                    - s.v[self.pin_node[&format!("{}.-", p.id)]];
                let on = v >= self.param(part, "v_min");
                let hz = if on { self.param(part, "hz") } else { 0.0 };
                out.insert(
                    id(part),
                    Actuator::Tone {
                        hz: round_to(hz, 1),
                    },
                );
            }
        }
        out
    }

    /// An I2C chip's supply (VCC − GND) is at least its `v_min`.
    fn powered(&self, part: usize) -> bool {
        let s = &self.solved.as_ref().expect("solved").on;
        self.supply_v(part, s) >= self.param(part, "v_min")
    }

    /// Moves virtual time to `t`, integrating battery charge and energy over the elapsed
    /// interval: currents are constant between solves, so this is exact for our event model.
    fn advance(&mut self, t: SimTime) {
        // The bench changes servo currents every millisecond: integrate between its steps.
        while let Some(next) = (self.mech.as_ref()).map(|m| m.next).filter(|&n| n <= t) {
            self.integrate_batteries(next);
            self.step_mech();
        }
        self.integrate_batteries(t);
    }

    /// Moves virtual time to `t`, integrating battery charge and energy at the present currents.
    fn integrate_batteries(&mut self, t: SimTime) {
        let batteries: Vec<usize> = (0..self.project.parts.len())
            .filter(|&i| parts::model(&self.project.parts[i].kind) == "battery")
            .collect();
        if t > self.now && !batteries.is_empty() {
            self.ensure_solved();
            let dt = (t - self.now) as f64 / (PS_PER_MS as f64 * 1e3);
            let mut over = vec![];
            for idx in batteries {
                let (i, p) = self.battery_now(idx);
                let e = self.drawn.entry(idx).or_default();
                e.0 += i * dt;
                e.1 += p * dt;
                // A continuous rating: start-up and stall peaks shorter than OVER_MS are fine.
                let max = self.param(idx, "i_max");
                if i.abs() > max {
                    let since = *self.over_since.entry(idx).or_insert(self.now);
                    if t - since >= OVER_MS * PS_PER_MS {
                        over.push((idx, i.abs(), max));
                    }
                } else {
                    self.over_since.remove(&idx);
                }
            }
            self.now = self.now.max(t);
            for (idx, i, max) in over {
                let id = self.project.parts[idx].id.clone();
                self.diag(
                    "BATTERY_OVERCURRENT",
                    Severity::Warning,
                    &id,
                    format!(
                        "draws {:.0} mA for over {OVER_MS} ms, rated {:.0} mA continuous",
                        i * 1e3,
                        max * 1e3
                    ),
                );
            }
        }
        self.now = self.now.max(t);
    }

    /// One millisecond step of the 3D bench, at `self.now`: each joint's servo drives it
    /// towards the servo's (slewing) angle with its rated torque while powered and receiving
    /// pulses, limp otherwise. The torque each joint needs comes back as servo current (through
    /// the circuit, so a sagging rail weakens the servo) and, held at full torque, as a stall.
    /// Poses go to the trace every 10 ms, so native and wasm runs are compared on them.
    fn step_mech(&mut self) {
        let us = |ps: SimTime| ps as f64 / PS_PER_US as f64;
        self.ensure_solved();
        let s = &self.solved.as_ref().expect("solved").on;
        let servos: Vec<(f64, f64)> = (self.servos.iter())
            .map(|sv| {
                let powered = self.supply_v(sv.part, s) >= self.param(sv.part, "v_min");
                // Without a valid pulse train (not attached yet, detached) a servo is limp.
                let signal = (self.pulses_on(&sv.sources)).is_some_and(|(high, period)| {
                    (self.servo_spec(sv.part).target(us(high), period.map(us))).is_some()
                });
                let torque = if powered && signal {
                    self.param(sv.part, "torque_nm")
                } else {
                    0.0
                };
                (torque, self.param(sv.part, "deg_per_s"))
            })
            .collect();
        // Each wheel's torque from its terminal voltage (PWM-averaged) and its speed now.
        let m = self.mech.as_ref().expect("mech");
        let mut powered = vec![];
        let wheels: Vec<(usize, f64, f64)> = (m.motors.iter().enumerate())
            .filter_map(|(j, p)| {
                let p = (*p)?;
                let Some((Element::Source { pos, neg, .. }, _)) =
                    self.elements_of(p).into_iter().next()
                else {
                    return None;
                };
                let v = self.avg(|s| s.v[pos] - s.v[neg]);
                let (r, k) = (self.param(p, "r").max(1e-3), self.param(p, "k"));
                let gear = self.param(p, "gear").max(1e-6);
                let w = gear * f64::from(m.world.speed(j));
                let i = (v - k * w) / r;
                if v.abs() > 0.5 {
                    powered.push((j, p, v, i, k * gear));
                }
                Some((j, gear * (k * i - self.param(p, "friction") * w), k * gear))
            })
            .collect();
        // Stalled: over a window of STALL_MS powered, the joint turned less than a tenth of
        // what the voltage would spin it freely (robust to a jammed joint rocking on a limit).
        // The window opens once the joint no longer turns against the voltage.
        let held: Vec<_> = {
            let m = self.mech.as_mut().expect("mech");
            let mut held = vec![];
            for (j, w) in m.watch.iter_mut().enumerate() {
                let Some(&(_, p, v, i, ke)) = powered.iter().find(|s| s.0 == j) else {
                    w.0 = 0;
                    continue;
                };
                // Still turning back against the drive faster than the stall bound (a reversal
                // braking): the window opens once it slows, or it would net forward and back to
                // nothing. A jammed joint rocking on a limit stays under the bound.
                let back = -f64::from(m.world.speed(j)) * (v * ke).signum();
                if back > 0.1 * v.abs() / ke.abs() {
                    w.0 = 0;
                    continue;
                }
                let a = m.world.angle(j);
                if w.0 == 0 {
                    w.1 = a;
                }
                w.0 += 1;
                if w.0 == STALL_MS {
                    let d = f64::from(a - w.1);
                    let moved =
                        (d - core::f64::consts::TAU * (d / core::f64::consts::TAU).round()).abs();
                    if moved < 0.1 * v.abs() / ke * f64::from(STALL_MS) / 1e3 {
                        held.push((p, v, i));
                    }
                    w.0 = 0;
                }
            }
            held
        };
        for (p, v, i) in held {
            let id = self.project.parts[p].id.clone();
            self.diag(
                "MOTOR_STALLED",
                Severity::Warning,
                &id,
                format!(
                    "{v:.1} V cannot turn the bench load: held for {STALL_MS} ms at {:.0} mA",
                    i.abs() * 1e3
                ),
            );
        }
        // shortcut: the drone's battery at its `soc`, apart from the circuit; drain it and join
        // the two once brushless motors are parts of the circuit.
        if let Some(b) = self.mech.as_ref().and_then(|m| m.drone) {
            let ocv = self.param(b, "v") * ocv_frac(self.param(b, "chem"), self.param(b, "soc"));
            let r = self.param(b, "r_int").max(1e-3);
            self.mech.as_mut().expect("mech").world.supply(ocv, r);
        }
        let (m, trace, ov) = (
            self.mech.as_mut().expect("mech"),
            &mut self.trace,
            &mut self.overrides,
        );
        let now = m.next;
        for &(j, tau, _) in &wheels {
            m.world.drive_torque(j, tau as f32);
        }
        for (j, d) in m.drives.iter().enumerate() {
            if let Some((k, zero)) = *d {
                let a = self.servos[k].motion.angle(now, servos[k].1);
                m.world
                    .drive(j, (a - zero).to_radians() as f32, servos[k].0 as f32);
            }
        }
        m.world.step();
        m.steps += 1;
        let mut flipped = false;
        let touching = if (m.mounts.iter()).any(|mt| matches!(mt, Mounted::Switch { .. })) {
            m.world.contacts()
        } else {
            vec![]
        };
        for mt in &mut m.mounts {
            match mt {
                Mounted::Switch { part, body } => {
                    let on = f64::from(touching.iter().any(|&(a, b)| a == *body || b == *body));
                    let old = ov.insert((*part, "on".into()), on);
                    flipped |= old != Some(on);
                }
                Mounted::Ranger {
                    part,
                    body,
                    reflect,
                } => {
                    // An IR beam is a thin ray; a sonar hears its 15° cone (HC-SR04 sheet).
                    let hit = if *reflect {
                        m.world.range(*body, [0.0; 3], 4.5)
                    } else {
                        m.world.echo(*body, 7.5_f32.to_radians(), 4.5)
                    };
                    let cm = hit.map_or(500.0, |(_, r)| f64::from(r) * 100.0);
                    ov.insert((*part, "distance_cm".into()), cm);
                    if *reflect {
                        let r = hit.map_or(0.0, |(b, _)| m.reflectance[b]);
                        ov.insert((*part, "reflectance".into()), f64::from(r));
                    }
                }
                Mounted::Reflector { part, body } => {
                    // The mean over SPOT_N rays spread across the spot, each at its own y and its
                    // own z (a golden-ratio lattice), so AO grades over an edge at any angle in
                    // steps of 1/SPOT_N, with far fewer rays than a square grid as fine.
                    let mut sum = 0.0;
                    for i in 0..SPOT_N {
                        let u = (i as f32 + 0.5) / SPOT_N as f32;
                        let v = (0.5 + i as f32 * 0.618_034).fract();
                        let at = |t: f32| SPOT_M * (2.0 * t - 1.0);
                        sum += (m.world.range(*body, [0.0, at(u), at(v)], REFLECT_M))
                            .map_or(0.0, |(b, _)| m.reflectance[b]);
                    }
                    let r = sum / SPOT_N as f32;
                    ov.insert((*part, "reflectance".into()), f64::from(r));
                }
                Mounted::Imu { part, body } => {
                    let (f, w) = m.world.imu(*body);
                    let g = |x: f32| f64::from(x) / 9.80665;
                    let deg = |x: f32| f64::from(x).to_degrees();
                    // Chip z up the body's y, so its y is the body's −z.
                    let vals = [
                        ("ax", g(f[0])),
                        ("ay", g(-f[2])),
                        ("az", g(f[1])),
                        ("gx", deg(w[0])),
                        ("gy", deg(-w[2])),
                        ("gz", deg(w[1])),
                    ];
                    for (k, v) in vals {
                        ov.insert((*part, k.into()), v);
                    }
                }
                Mounted::Encoder {
                    part,
                    joint,
                    turned,
                    last,
                } => {
                    let a = f64::from(m.world.angle(*joint));
                    let d = a - *last;
                    *turned += d - core::f64::consts::TAU * (d / core::f64::consts::TAU).round();
                    *last = a;
                    let per_rev = self
                        .project
                        .param(&self.project.parts[*part], "detents_per_rev");
                    ov.insert(
                        (*part, "position".into()),
                        *turned / core::f64::consts::TAU * per_rev,
                    );
                }
            }
        }
        if m.steps % 10 == 0 {
            let mut rec = vec![];
            for b in 0..m.world.len() {
                let p = m.world.pose(b);
                for x in p.pos.into_iter().chain(p.quat) {
                    rec.extend_from_slice(&x.to_le_bytes());
                }
            }
            trace.record(now, 24, &rec);
        }
        m.next += PS_PER_MS;
        let mut load = vec![0u8; self.servos.len()];
        for (j, d) in m.drives.iter().enumerate() {
            if let Some((k, _)) = *d
                && servos[k].0 > 0.0
            {
                let f = (f64::from(m.world.torque(j)) / servos[k].0).min(1.0);
                load[k] = load[k].max((f * f64::from(LOAD_STEPS)).round() as u8);
            }
        }
        let mut stalled = vec![];
        for (k, sv) in self.servos.iter().enumerate() {
            let slewing = sv.motion.angle(now, servos[k].1) != sv.motion.target;
            let held = &mut m.held_ms[k];
            *held = if load[k] == LOAD_STEPS && !slewing {
                *held + 1
            } else {
                0
            };
            if *held == STALL_MS {
                let j = m.drives.iter().position(|d| d.is_some_and(|(s, _)| s == k));
                let at = j.map_or(0.0, |j| {
                    f64::from(m.world.angle(j)).to_degrees() + m.drives[j].expect("drive").1
                });
                stalled.push((k, at, sv.motion.target));
            }
        }
        for (k, at, target) in stalled {
            let part = self.servos[k].part;
            let id = self.project.parts[part].id.clone();
            let v = self.supply_v(part, &self.solved.as_ref().expect("solved").on);
            self.diag(
                "SERVO_STALLED",
                Severity::Warning,
                &id,
                format!(
                    "the bench load needs more than its {:.3} N·m: held at {at:.0}° instead of {target:.0}°, drawing {:.0} mA",
                    self.param(part, "torque_nm"),
                    v / self.param(part, "r_stall").max(1e-3) * 1e3
                ),
            );
        }
        let m = self.mech.as_ref().expect("mech");
        let mut emf = m.emf.clone();
        for &(j, _, ke) in &wheels {
            emf[j] = (ke * f64::from(m.world.speed(j)) / EMF_STEP).round() as i32;
        }
        if m.load != load || m.emf != emf {
            self.stash_solved();
            let m = self.mech.as_mut().expect("mech");
            (m.load, m.emf) = (load, emf);
            self.solved = self.cache.remove(&self.drive_key());
        }
        if flipped {
            self.solved = None;
            self.cache.clear(); // a bench switch moved: every cached state is stale
        }
    }

    fn mech_report(&self) -> Option<MechReport> {
        let (m, def) = (self.mech.as_ref()?, self.project.mech.as_ref()?);
        Some(MechReport {
            bodies: (def.bodies.iter().enumerate())
                .map(|(b, d)| {
                    let p = m.world.pose(b);
                    let r = |x: f32, n| round_to(f64::from(x), n);
                    let pose = BodyPose {
                        pos: p.pos.map(|x| r(x, 4)),
                        quat: p.quat.map(|x| r(x, 4)),
                    };
                    (d.id.clone(), pose)
                })
                .collect(),
            joints_deg: (def.joints.iter().enumerate())
                .filter(|&(j, _)| m.world.kind(j) == physics::JointKind::Revolute)
                .map(|(j, d)| {
                    (
                        d.id.clone(),
                        round_to(f64::from(m.world.angle(j)).to_degrees(), 1),
                    )
                })
                .collect(),
            joints_mm: (def.joints.iter().enumerate())
                .filter(|&(j, _)| m.world.kind(j) == physics::JointKind::Prismatic)
                .map(|(j, d)| (d.id.clone(), round_to(f64::from(m.world.angle(j)) * 1e3, 1)))
                .collect(),
            joints_rpm: (def.joints.iter().enumerate())
                .filter(|(j, d)| d.motor.is_some() || m.world.mesh_torque(*j).is_some())
                .map(|(j, d)| {
                    let rpm = f64::from(m.world.speed(j)) * 60.0 / core::f64::consts::TAU;
                    (d.id.clone(), round_to(rpm, 1))
                })
                .collect(),
            joints_nm: (def.joints.iter().enumerate())
                .filter_map(|(j, d)| {
                    let t = m.world.mesh_torque(j)?;
                    Some((d.id.clone(), round_to(f64::from(t), 3)))
                })
                .collect(),
            contacts: (m.world.contacts().into_iter())
                .map(|(a, b)| [def.bodies[a].id.clone(), def.bodies[b].id.clone()])
                .collect(),
            flight: m.world.flight(),
        })
    }

    /// PWM-weighted value of `f` over the current solution.
    fn avg(&self, f: impl Fn(&Solution) -> f64) -> f64 {
        let s = self.solved.as_ref().expect("solved");
        match &s.off {
            Some(off) => {
                let d = self.pwm_duty();
                d * f(&s.on) + (1.0 - d) * f(off)
            }
            None => f(&s.on),
        }
    }

    /// Elements of part `idx` with their roles.
    fn elements_of(&self, idx: usize) -> Vec<(Element, Role)> {
        let s = self.solved.as_ref().expect("solved");
        s.circuit
            .elements
            .iter()
            .zip(&s.tags)
            .filter(|(_, t)| t.part == idx)
            .map(|(e, t)| (e.clone(), t.role))
            .collect()
    }

    /// Battery current (A, out of `+`) and power delivered at its terminals (W).
    fn battery_now(&self, idx: usize) -> (f64, f64) {
        let Some((e @ Element::Source { pos, neg, .. }, _)) =
            self.elements_of(idx).into_iter().next()
        else {
            return (0.0, 0.0);
        };
        let i = self.avg(|s| s.current(&e));
        let p = self.avg(|s| s.current(&e) * (s.v[pos] - s.v[neg]));
        (i, p)
    }

    fn net_v(&self, ep: &str) -> f64 {
        self.pin_node.get(ep).map_or(0.0, |&n| self.avg(|s| s.v[n]))
    }

    /// Multimeter screens: V–COM in volts (`mode` 0) or the A→COM shunt current in amps (1).
    /// Bench supply screens: output voltage and the current out of `+`, one row each.
    fn meters(&mut self) -> Vec<(String, Display)> {
        self.ensure_solved();
        let mut out = vec![];
        for idx in 0..self.project.parts.len() {
            let id = self.project.parts[idx].id.clone();
            let rows = match parts::model(&self.project.parts[idx].kind) {
                "multimeter" => {
                    let com = self.net_v(&format!("{id}.COM"));
                    vec![if self.param(idx, "mode") >= 0.5 {
                        let r = self.param(idx, "r_shunt").max(1e-3);
                        meter_text((self.net_v(&format!("{id}.A")) - com) / r, "A")
                    } else {
                        meter_text(self.net_v(&format!("{id}.V")) - com, "V")
                    }]
                }
                "psu" => {
                    let v = self.net_v(&format!("{id}.+")) - self.net_v(&format!("{id}.-"));
                    let i = match self.elements_of(idx).into_iter().next() {
                        Some((e, _)) => self.avg(|s| s.current(&e)),
                        None => 0.0,
                    };
                    vec![meter_text(v, "V"), meter_text(i, "A")]
                }
                _ => continue,
            };
            out.push((
                id,
                Display::Text {
                    rows,
                    on: true,
                    backlight: true,
                },
            ));
        }
        out
    }

    fn probes(&mut self) -> BTreeMap<String, f64> {
        self.ensure_solved();
        let probes = self.project.probes.clone();
        probes
            .iter()
            .map(|p| {
                let b = p.b.as_deref().map_or(0.0, |b| self.net_v(b));
                (p.id.clone(), round_to(self.net_v(&p.a) - b, 4))
            })
            .collect()
    }

    fn supplies(&mut self) -> Vec<Supply> {
        self.ensure_solved();
        let mut out = vec![];
        let hours = self.now as f64 / (PS_PER_MS as f64 * 3.6e6);
        for (idx, part) in self.project.parts.iter().enumerate() {
            let rails = parts::board(&part.kind).map_or(&[][..], |m| &m.rails);
            for (e, role) in self.elements_of(idx) {
                if let (Role::Supply(n), Element::Source { pos, .. }) = (role, &e) {
                    out.push(Supply {
                        id: format!("{}.{}", part.id, rails[n].pin),
                        v: round_to(self.avg(|s| s.v[*pos]), 4),
                        i_ma: round_to(self.avg(|s| s.current(&e)) * 1e3, 3),
                        i_max_ma: rails[n].i_max * 1e3,
                        avg_ma: None,
                        charge_mah: None,
                        energy_mwh: None,
                        life_h: None,
                    });
                }
            }
            if parts::model(&part.kind) == "battery" {
                let (i, p) = self.battery_now(idx);
                let (q, w) = self.drawn.get(&idx).copied().unwrap_or_default();
                let charge_mah = q / 3.6;
                let avg_ma = if hours > 0.0 {
                    charge_mah / hours
                } else {
                    i * 1e3
                };
                let capacity = self.param(idx, "capacity_mah");
                out.push(Supply {
                    id: part.id.clone(),
                    v: round_to(
                        if i.abs() > 0.0 {
                            p / i
                        } else {
                            self.param(idx, "v")
                        },
                        4,
                    ),
                    i_ma: round_to(i * 1e3, 3),
                    i_max_ma: self.param(idx, "i_max") * 1e3,
                    avg_ma: Some(round_to(avg_ma, 3)),
                    charge_mah: Some(round_to(charge_mah, 6)),
                    energy_mwh: Some(round_to(w / 3.6, 6)),
                    // shortcut: OCV follows the `soc` param, not the charge drawn in the run
                    // (seconds of a run barely move it); integrate SoC for long runs.
                    life_h: (avg_ma >= MIN_LIFE_MA).then(|| {
                        let (chem, soc) = (self.param(idx, "chem"), self.param(idx, "soc"));
                        round_to(battery_life_h(chem, capacity, soc, avg_ma), 2)
                    }),
                });
            }
        }
        out
    }

    fn ambient(&self) -> f64 {
        self.project.ambient_c.unwrap_or(AMBIENT_C)
    }

    fn operating_point(&mut self) -> OpPoint {
        self.ensure_solved();
        let mut by_node: BTreeMap<Node, Vec<String>> = BTreeMap::new();
        for (pin, &n) in &self.pin_node {
            by_node.entry(n).or_default().push(pin.clone());
        }
        let nets = by_node
            .into_iter()
            .filter(|(_, pins)| pins.len() > 1) // a lone pin is unconnected: nothing to measure
            .map(|(n, pins)| NetOp {
                pins,
                v: round_to(self.avg(|s| s.v[n]), 4),
            })
            .collect();
        let mut parts_op = vec![];
        for (idx, part) in self.project.parts.iter().enumerate() {
            if parts::board(&part.kind).is_some() {
                continue; // boards are reported as supplies
            }
            let els = self.elements_of(idx);
            let main = els.iter().find(|(_, r)| *r == Role::Body);
            let i = main.map_or(0.0, |(e, _)| self.avg(|s| s.current(e)));
            let p: f64 = els.iter().map(|(e, _)| self.avg(|s| s.power(e))).sum();
            let tj = parts::def(&part.kind)
                .and_then(|d| d.thermal.as_ref())
                .map(|t| round_to(self.ambient() + p * t.rth_ja, 1));
            parts_op.push(PartOp {
                id: part.id.clone(),
                i_ma: round_to(i.abs() * 1e3, 3),
                p_mw: round_to(p * 1e3, 3),
                tj_c: tj,
            });
        }
        OpPoint {
            nets,
            parts: parts_op,
        }
    }

    /// The PWM pin the two-state solve switches (board, pin, duty): the first one that is not a
    /// servo or buzzer signal, else the first one.
    /// shortcut: other PWM pins sit at their nearer level (the solve needs 2^k states otherwise);
    /// fine for signal pins into high-impedance inputs, off for a second power PWM.
    fn pwm_pin(&self) -> Option<(usize, usize, f64)> {
        let signal = |at: &(usize, usize)| {
            self.servos.iter().any(|s| s.sources.contains(at))
                || self.buzzers.iter().any(|(_, src)| src.contains(at))
        };
        let pwm: Vec<(usize, usize, f64)> = self
            .boards
            .iter()
            .enumerate()
            .flat_map(|(b, board)| {
                board
                    .drives
                    .iter()
                    .enumerate()
                    .filter_map(move |(p, d)| match *d {
                        Drive::Pwm { high_ns, period_ns } => {
                            Some((b, p, high_ns as f64 / period_ns as f64))
                        }
                        _ => None,
                    })
            })
            .collect();
        pwm.iter()
            .find(|&&(b, p, _)| !signal(&(b, p)))
            .or(pwm.first())
            .copied()
    }

    /// Duty cycle of the PWM pin the two-state solve switches.
    fn pwm_duty(&self) -> f64 {
        self.pwm_pin().map_or(1.0, |p| p.2)
    }

    fn report_halts(&mut self) {
        for i in 0..self.boards.len() {
            if let Some(Step::Halted(msg)) = &self.boards[i].next {
                let (id, msg) = (
                    self.project.parts[self.boards[i].part].id.clone(),
                    msg.clone(),
                );
                self.diag(
                    "FIRMWARE_HALTED",
                    Severity::Error,
                    &id,
                    format!("firmware stopped: {msg}"),
                );
            }
        }
    }

    fn apply_stimulus(&mut self) {
        let (t, s, _) = self.stimuli[self.next_stim].clone();
        self.next_stim += 1;
        let idx = self
            .project
            .parts
            .iter()
            .position(|p| p.id == s.part)
            .expect("validated");
        match &s.action {
            Action::Press => {
                self.closed.insert(idx);
            }
            Action::Release => {
                self.closed.remove(&idx);
            }
            Action::Set { key, value } => {
                self.overrides.insert((idx, key.clone()), *value);
            }
            Action::Serial { text } => {
                self.trace.record(t, 7, s.part.as_bytes());
                let b = self
                    .boards
                    .iter()
                    .position(|b| b.part == idx)
                    .expect("validated");
                if let Some(u) = self.boards[b].uarts.iter_mut().find(|u| u.port == 0) {
                    // shortcut: the monitor sends at the board's rate (115200 before begin), no line ending added.
                    let bit = PS_PER_S / u64::from(if u.baud > 0 { u.baud } else { 115_200 });
                    let mut at = u.inbox.back().map_or(t, |&(a, _)| a.max(t));
                    for &byte in text.as_bytes() {
                        at += 10 * bit;
                        u.inbox.push_back((at, byte));
                    }
                }
                return; // no electrical change
            }
        }
        self.trace.record(t, 7, s.part.as_bytes());
        self.solved = None;
        self.cache.clear(); // switch or knob changed: every cached state is stale
    }

    /// Bytes on board `b`'s UART `k` that have arrived by `t`. Bytes that arrived while the
    /// buffer was full are dropped here: between two reads the buffer can only fill.
    /// Runs every script's `init` once, then samples input levels so only later changes fire.
    fn start_scripts(&mut self) {
        if std::mem::replace(&mut self.scripts_started, true) {
            return;
        }
        for k in 0..self.scripts.len() {
            if self.scripts[k].ast.is_none() {
                let part = &self.project.parts[self.scripts[k].part];
                let src = self
                    .project
                    .def(&part.kind)
                    .and_then(|d| d.model.source.clone());
                let err = self
                    .host
                    .as_ref()
                    .expect("host")
                    .compile(src.as_deref().unwrap_or(""))
                    .err();
                self.fault(
                    k,
                    format!("script does not compile: {}", err.unwrap_or_default()),
                );
            } else {
                self.run_hook(k, Hook::Init);
            }
        }
        for (k, pin, high) in self.level_changes() {
            self.scripts[k].levels.insert(pin, high);
        }
    }

    /// Inputs of running scripts whose logic level changed (with hysteresis between VIL and VIH).
    fn level_changes(&mut self) -> Vec<(usize, String, bool)> {
        self.ensure_solved();
        let mut out = vec![];
        for (k, sp) in self.scripts.iter().enumerate().filter(|(_, s)| !s.faulted) {
            let part = &self.project.parts[sp.part];
            let def = self.project.def(&part.kind).expect("script part");
            let (vih, vil) = (
                self.script_param(sp.part, "vih", SCRIPT_VIH),
                self.script_param(sp.part, "vil", SCRIPT_VIL),
            );
            for pin in def
                .pins
                .iter()
                .filter(|p| matches!(p.electrical.kind, PinKind::Io | PinKind::Passive))
            {
                if sp.drives.contains_key(&pin.id) {
                    continue;
                }
                let v = self.solved.as_ref().expect("solved").on.v
                    [self.pin_node[&format!("{}.{}", part.id, pin.id)]];
                let was = sp.levels.get(&pin.id).copied();
                let now = if v >= vih {
                    true
                } else if v <= vil {
                    false
                } else {
                    was.unwrap_or(false)
                };
                if was != Some(now) {
                    out.push((k, pin.id.clone(), now));
                }
            }
        }
        out
    }

    /// Fires `on_pin_change` for every script input that changed, until the circuit settles.
    fn react(&mut self) {
        if !self.scripts_started || self.scripts.is_empty() {
            return;
        }
        for _ in 0..MAX_REACT_ROUNDS {
            let changes = self.level_changes();
            if changes.is_empty() {
                return;
            }
            for (k, pin, high) in changes {
                self.scripts[k].levels.insert(pin.clone(), high);
                self.run_hook(k, Hook::PinChange(&pin, high));
            }
        }
        let id = self.project.parts[self.scripts[0].part].id.clone();
        self.diag(
            "SCRIPT_OSCILLATION",
            Severity::Warning,
            &id,
            format!("script pins kept changing after {MAX_REACT_ROUNDS} rounds at one instant"),
        );
    }

    fn script_param(&self, idx: usize, key: &str, default: f64) -> f64 {
        let has = self
            .project
            .def(&self.project.parts[idx].kind)
            .is_some_and(|d| d.model.params.contains_key(key));
        if has { self.param(idx, key) } else { default }
    }

    /// Runs one hook of script `k` and applies what it asked for.
    fn run_hook(&mut self, k: usize, hook: Hook) {
        if self.scripts[k].faulted {
            return;
        }
        self.ensure_solved();
        let idx = self.scripts[k].part;
        let part = &self.project.parts[idx];
        let def = self.project.def(&part.kind).expect("script part");
        let s = self.solved.as_ref().expect("solved");
        let io = Io {
            now_ms: self.now as f64 / PS_PER_MS as f64,
            volts: def
                .pins
                .iter()
                .map(|p| {
                    (
                        p.id.clone(),
                        s.on.v[self.pin_node[&format!("{}.{}", part.id, p.id)]],
                    )
                })
                .collect(),
            vih: self.script_param(idx, "vih", SCRIPT_VIH),
            params: def
                .model
                .params
                .keys()
                .map(|key| (key.clone(), self.param(idx, key)))
                .collect(),
            ..Io::default()
        };
        let id = part.id.clone();
        let mut state = std::mem::take(&mut self.scripts[k].state);
        let sp = &self.scripts[k];
        let result = self.host.as_ref().expect("host").call(
            sp.ast.as_ref().expect("compiled"),
            &mut state,
            hook,
            io,
        );
        self.scripts[k].state = state;
        let out = match result {
            Ok(out) => out,
            Err(msg) => return self.fault(k, msg),
        };
        if !out.printed.is_empty() {
            self.trace.record(self.now, 15, out.printed.as_bytes());
            self.serial
                .entry(id.clone())
                .or_default()
                .extend_from_slice(out.printed.as_bytes());
        }
        if out.shown.is_some() {
            self.scripts[k].shown = out.shown;
        }
        if let Some(ms) = out.timer_ms {
            // At least 1 µs ahead: a zero-delay timer that re-arms itself must still let time pass.
            self.scripts[k].timer =
                Some(self.now + ((ms * PS_PER_MS as f64) as SimTime).max(PS_PER_US));
        }
        let mut changed = false;
        for (pin, v) in out.drives {
            let drives = &mut self.scripts[k].drives;
            changed |= match v {
                Some(v) => drives.insert(pin.clone(), v) != Some(v),
                None => drives.remove(&pin).is_some(),
            };
            if v.is_none() {
                self.scripts[k].levels.remove(&pin); // re-sampled as an input from now on
            }
        }
        if changed {
            let mut rec = id.into_bytes();
            for (pin, v) in &self.scripts[k].drives {
                rec.extend_from_slice(pin.as_bytes());
                rec.extend_from_slice(&v.to_le_bytes());
            }
            self.trace.record(self.now, 14, &rec);
            self.solved = None;
            self.cache.clear(); // cached solutions were built with the old script drives
        }
    }

    /// Stops a script after an error: its pins are released and its hooks no longer run.
    fn fault(&mut self, k: usize, msg: String) {
        let sp = &mut self.scripts[k];
        sp.faulted = true;
        sp.timer = None;
        if !std::mem::take(&mut sp.drives).is_empty() {
            self.solved = None;
            self.cache.clear();
        }
        let id = self.project.parts[sp.part].id.clone();
        self.diag(
            "SCRIPT_FAULT",
            Severity::Error,
            &id,
            format!("{msg}; the component stopped"),
        );
    }

    /// Frames on board `b`'s radio that have arrived by `t`, after dropping those that found
    /// the receive buffer full (between two reads the buffer can only fill).
    fn radio_ready(&mut self, b: usize, t: SimTime) -> usize {
        let r = self.boards[b].radio.as_mut().expect("radio");
        let arrived = r.inbox.iter().take_while(|f| f.0 <= t).count();
        let (mut used, mut kept, mut lost) = (0, VecDeque::new(), 0);
        for f in r.inbox.drain(..arrived) {
            if used + 6 + f.2.len() <= RADIO_RX_BUFFER {
                used += 6 + f.2.len();
                kept.push_back(f);
            } else {
                lost += 1;
            }
        }
        let ready = kept.len();
        kept.append(&mut r.inbox);
        r.inbox = kept;
        if lost > 0 {
            let id = self.project.parts[self.boards[b].part].id.clone();
            self.diag(
                "ESPNOW_RX_OVERFLOW",
                Severity::Warning,
                &id,
                format!(
                    "{lost} ESP-NOW frames lost: the {RADIO_RX_BUFFER}-byte receive buffer was full"
                ),
            );
        }
        ready
    }

    /// Whether the next radio frame misses its receiver ([`Project::radio_loss`]).
    fn frame_lost(&mut self) -> bool {
        let p = self.project.radio_loss.unwrap_or(0.0);
        if p <= 0.0 {
            return false;
        }
        // splitmix64: one draw per frame and receiver, in a fixed order.
        self.rng = self.rng.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.rng;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64 <= p
    }

    /// Puts a frame from board `b` on the air at `t`; answers 1 if broadcast or acknowledged.
    fn radio_send(&mut self, b: usize, t: SimTime, peer: [u8; 6], data: &[u8]) -> i32 {
        let Some(src) = self.boards[b]
            .radio
            .as_ref()
            .filter(|r| r.on)
            .map(|r| r.mac)
        else {
            return 0; // the firmware checks this first; a raw HAL call just fails
        };
        self.trace
            .record(t, 13, &[&[b as u8][..], &peer, data].concat());
        let unicast = peer != BROADCAST;
        let end = self.air_free.max(t)
            + AIR_PREAMBLE
            + (data.len() as u64 + AIR_OVERHEAD_BYTES) * AIR_BYTE;
        self.air_free = end + if unicast { AIR_ACK } else { 0 };
        let (mut acked, mut known) = (false, false);
        let mut off = vec![];
        for j in 0..self.boards.len() {
            let Some(r) = self.boards[j].radio.as_mut().filter(|_| j != b) else {
                continue;
            };
            if peer == BROADCAST || peer == r.mac {
                known = true;
                if r.on {
                    if self.frame_lost() {
                        continue;
                    }
                    let r = self.boards[j].radio.as_mut().expect("radio");
                    r.inbox
                        .push_back((end + RADIO_RX_LATENCY, src, data.to_vec()));
                    acked = true;
                } else if unicast {
                    off.push(self.project.parts[self.boards[j].part].id.clone());
                }
            }
        }
        let id = self.project.parts[self.boards[b].part].id.clone();
        if unicast && !known {
            self.diag(
                "ESPNOW_NOT_DELIVERED",
                Severity::Warning,
                &id,
                format!("no board has MAC {}", mac_text(&peer)),
            );
        }
        for to in off {
            self.diag(
                "ESPNOW_NOT_DELIVERED",
                Severity::Warning,
                &id,
                format!("{to} has ESP-NOW off: frames to it are lost"),
            );
        }
        i32::from(!unicast || acked)
    }

    /// Sends a UDP datagram from board `b` at `t` through the access point; answers 1 if it
    /// left the board (connected), as UDP does whether or not anyone receives it.
    fn udp_send(
        &mut self,
        b: usize,
        t: SimTime,
        ip: [u8; 4],
        port: u16,
        from: u16,
        data: &[u8],
    ) -> i32 {
        let Some(src) = (self.boards[b].radio.as_ref())
            .filter(|r| r.wifi_ok(t))
            .map(|r| r.ip)
        else {
            return 0;
        };
        self.trace.record(
            t,
            27,
            &[&[b as u8][..], &ip, &port.to_be_bytes(), data].concat(),
        );
        let hop = WIFI_PREAMBLE + (data.len() as u64 + WIFI_OVERHEAD_BYTES) * WIFI_BYTE;
        let end = self.air_free.max(t) + 2 * hop;
        self.air_free = end;
        let broadcast = ip == [192, 168, 4, 255] || ip == [255; 4];
        for j in 0..self.boards.len() {
            let Some(r) = self.boards[j].radio.as_ref().filter(|_| j != b) else {
                continue;
            };
            if !(r.wifi_ok(end) && (broadcast || r.ip == ip) && r.socks.contains_key(&port)) {
                continue;
            }
            if self.frame_lost() {
                continue;
            }
            let r = self.boards[j].radio.as_mut().expect("radio");
            let q = r.socks.get_mut(&port).expect("open");
            if q.len() < UDP_QUEUE {
                q.push_back((end + WIFI_RX_LATENCY, src, from, data.to_vec()));
            } else {
                let id = self.project.parts[self.boards[j].part].id.clone();
                let msg =
                    format!("UDP port {port}: {UDP_QUEUE} datagrams unread, later ones are lost");
                self.diag("UDP_RX_OVERFLOW", Severity::Warning, &id, msg);
            }
        }
        1
    }

    fn uart_ready(&mut self, b: usize, k: usize, t: SimTime) -> usize {
        let u = &mut self.boards[b].uarts[k];
        let arrived = u.inbox.iter().take_while(|&&(a, _)| a <= t).count();
        if arrived > RX_BUFFER {
            u.inbox.drain(RX_BUFFER..arrived);
            let port = u.port;
            let name = format!("{}.uart{port}", self.project.parts[self.boards[b].part].id);
            self.diag(
                "UART_RX_OVERFLOW",
                Severity::Warning,
                &name,
                format!(
                    "{} received bytes lost: the {RX_BUFFER}-byte buffer was full",
                    arrived - RX_BUFFER
                ),
            );
        }
        arrived.min(RX_BUFFER)
    }

    /// Sends `bytes` from board `b`'s UART `k` at `t` to every UART whose RX pin shares the TX net.
    fn transmit(&mut self, b: usize, k: usize, t: SimTime, bytes: &[u8]) {
        let (baud, tx) = (self.boards[b].uarts[k].baud, self.boards[b].uarts[k].tx);
        let tx_name = self.pin_name(b, tx);
        let net = self.pin_node[&tx_name];
        let bit = PS_PER_S / u64::from(baud);
        let u = &mut self.boards[b].uarts[k];
        let mut ends = vec![];
        for _ in bytes {
            u.tx_free = u.tx_free.max(t) + 10 * bit;
            ends.push(u.tx_free);
        }
        // A receiver is on the line when its RX follows TX: solve with TX high (idle) and low.
        // Dividers, series resistors and transistor level shifters all work this way.
        let was = self.boards[b].drives[tx];
        self.set_drive(b, tx as u8, Drive::Out(true));
        let high = self.rx_voltages();
        self.set_drive(b, tx as u8, Drive::Out(false));
        let low = self.rx_voltages();
        self.set_drive(b, tx as u8, was);
        for j in 0..self.boards.len() {
            for m in 0..self.boards[j].uarts.len() {
                let (rx, other_tx, rb) = {
                    let u = &self.boards[j].uarts[m];
                    (u.rx, u.tx, u.baud)
                };
                if (j, m) != (b, k) && rb > 0 && self.pin_node[&self.pin_name(j, other_tx)] == net {
                    self.diag(
                        "UART_TX_TO_TX",
                        Severity::Warning,
                        &tx_name,
                        format!(
                            "TX is wired to {}, another TX: wire TX to RX",
                            self.pin_name(j, other_tx)
                        ),
                    );
                }
                let (vh, vl) = (high[j][m], low[j][m]);
                if vh - vl < 0.1 {
                    continue; // this RX does not see this TX
                }
                let rx_name = self.pin_name(j, rx);
                let (vil, vih) = (self.boards[j].model.vil, self.boards[j].model.vih);
                let problem = if rb == 0 {
                    Some((
                        "UART_RX_NOT_STARTED",
                        Severity::Warning,
                        "receives data but its UART is not started (Serial.begin / machine.UART)"
                            .to_string(),
                    ))
                } else if (f64::from(rb) / f64::from(baud) - 1.0).abs() > BAUD_TOLERANCE {
                    Some((
                        "UART_BAUD_MISMATCH",
                        Severity::Error,
                        format!(
                            "receives at {rb} baud from {tx_name} sending at {baud}: bytes are garbled"
                        ),
                    ))
                } else if vh < vih || vl > vil {
                    Some((
                        "UART_LEVEL",
                        Severity::Error,
                        format!(
                            "line from {tx_name} swings {vl:.2}–{vh:.2} V, needs ≤ {vil:.2} V and ≥ {vih:.2} V: bytes are lost"
                        ),
                    ))
                } else {
                    None
                };
                match problem {
                    // shortcut: bytes that would be garbled are dropped, not corrupted.
                    Some((code, sev, msg)) => self.diag(code, sev, &rx_name, msg),
                    None => self.boards[j].uarts[m]
                        .inbox
                        .extend(ends.iter().copied().zip(bytes.iter().copied())),
                }
            }
        }
    }

    /// Voltage at every UART RX pin, `[board][uart]`, in the current solution.
    fn rx_voltages(&mut self) -> Vec<Vec<f64>> {
        self.ensure_solved();
        let s = self.solved.as_ref().expect("solved");
        (0..self.boards.len())
            .map(|j| {
                self.boards[j]
                    .uarts
                    .iter()
                    .map(|u| s.on.v[self.pin_node[&self.pin_name(j, u.rx)]])
                    .collect()
            })
            .collect()
    }

    fn service(&mut self, i: usize) {
        // Back from deep sleep: the fresh firmware runs from here.
        if self.boards[i].wake_at.is_some_and(|w| w <= self.now) {
            self.boards[i].wake_at = None;
            self.set_asleep(i, false, false);
        }
        let Some(step) = self.boards[i].next.take() else {
            return;
        };
        let Step::Request(t, req) = step else { return }; // Wait: just run again
        let id = self.project.parts[self.boards[i].part].id.clone();
        let model = self.boards[i].model;
        let pin_ok = |p: u8| model.gpio.get(p as usize).is_some_and(|n| !n.is_empty());
        let ports: Vec<u8> = self.boards[i].uarts.iter().map(|u| u.port).collect();
        let uart = |port: u8| ports.iter().position(|&p| p == port);
        let answer = match req {
            Request::PinMode { pin, mode } if pin_ok(pin) => {
                self.trace.record(t, 1, &[i as u8, pin, mode]);
                // On AVR the pull-up bit is the output latch: an output made from INPUT_PULLUP
                // starts high.
                let pulled = self.boards[i].drives[pin as usize] == Drive::Pullup;
                self.set_drive(
                    i,
                    pin,
                    match mode {
                        1 => Drive::Out(model.write_sets_pullup && pulled),
                        2 => Drive::Pullup,
                        _ => Drive::Input,
                    },
                );
                None
            }
            Request::DigitalWrite { pin, high } if pin_ok(pin) => {
                self.trace.record(t, 2, &[i as u8, pin, high as u8]);
                // On AVR, writing to an input toggles its pull-up; elsewhere inputs stay inputs.
                let d = match (self.boards[i].drives[pin as usize], high) {
                    (d @ (Drive::Input | Drive::Pullup), _) if !model.write_sets_pullup => d,
                    (Drive::Input | Drive::Pullup, true) => Drive::Pullup,
                    (Drive::Input | Drive::Pullup, false) => Drive::Input,
                    (_, h) => Drive::Out(h),
                };
                self.set_drive(i, pin, d);
                None
            }
            Request::AnalogWrite { pin, value } if pin_ok(pin) => {
                let v = value.clamp(0, 255) as u8;
                self.trace.record(t, 5, &[i as u8, pin, v]);
                let high = (ANALOG_WRITE_PERIOD_NS as u64 * v as u64 / 255) as u32;
                self.set_drive(i, pin, Drive::pulses(ANALOG_WRITE_PERIOD_NS, high));
                None
            }
            Request::PwmWrite {
                pin,
                period_ns,
                high_ns,
            } if pin_ok(pin) => {
                let mut rec = vec![i as u8, pin];
                rec.extend(period_ns.to_le_bytes());
                rec.extend(high_ns.to_le_bytes());
                self.trace.record(t, 20, &rec);
                self.set_drive(i, pin, Drive::pulses(period_ns, high_ns));
                None
            }
            Request::DigitalRead { pin } if pin_ok(pin) => {
                let v = self.read_pin(i, pin as usize);
                let level = if v >= model.vih {
                    1
                } else if v <= model.vil {
                    0
                } else {
                    let name = format!("{id}.{}", model.gpio[pin as usize]);
                    self.diag(
                        "UNDEFINED_LOGIC_LEVEL",
                        Severity::Warning,
                        &name,
                        format!("{v:.2} V is between VIL and VIH; read as LOW"),
                    );
                    0
                };
                self.trace.record(t, 3, &[i as u8, pin, level as u8]);
                Some(level)
            }
            Request::AnalogRead { pin } => {
                let [aliases, first] = model.analog_alias;
                let pin = if pin < aliases { pin + first } else { pin };
                if model.adc_pins.contains(&pin) {
                    let v = self.read_pin(i, pin as usize);
                    let max = model.adc_max as f64;
                    let code = libm::round(v / model.vcc * max).clamp(0.0, max) as i32;
                    self.trace
                        .record(t, 4, &[i as u8, pin, code as u8, (code >> 8) as u8]);
                    Some(code)
                } else {
                    self.diag(
                        "BAD_PIN",
                        Severity::Error,
                        &id,
                        format!("analogRead on non-analog pin {pin}"),
                    );
                    Some(0)
                }
            }
            Request::UartBegin { port, baud } if uart(port).is_some() => {
                let k = uart(port).expect("checked");
                self.trace
                    .record(t, 8, &[&[i as u8, port][..], &baud.to_le_bytes()].concat());
                self.boards[i].uarts[k].baud = baud;
                let tx = self.boards[i].uarts[k].tx;
                if baud > 0 {
                    self.set_drive(i, tx as u8, Drive::Out(true)); // TX idles high
                }
                None
            }
            Request::UartWrite { port, bytes } if port == 0 || uart(port).is_some() => {
                if port == 0 {
                    // Port 0 is the serial monitor (USB bridge) whether or not the UART was started.
                    self.trace.record(t, 6, &bytes);
                    self.serial.entry(id).or_default().extend_from_slice(&bytes);
                } else {
                    self.trace
                        .record(t, 9, &[&[i as u8, port][..], &bytes].concat());
                }
                if let Some(k) = uart(port).filter(|&k| self.boards[i].uarts[k].baud > 0) {
                    self.transmit(i, k, t, &bytes);
                }
                None
            }
            Request::UartAvailable { port } => {
                Some(uart(port).map_or(0, |k| self.uart_ready(i, k, t) as i32))
            }
            Request::UartRead { port } => Some(match uart(port) {
                Some(k) if self.uart_ready(i, k, t) > 0 => {
                    let (_, byte) = self.boards[i].uarts[k].inbox.pop_front().expect("ready");
                    self.trace.record(t, 10, &[i as u8, port, byte]);
                    i32::from(byte)
                }
                _ => -1,
            }),
            Request::RadioMac { ptr } if self.boards[i].radio.is_some() => {
                let mac = self.boards[i].radio.as_ref().expect("radio").mac;
                self.write_firmware(i, ptr, &mac);
                None
            }
            Request::RadioActive { on } if self.boards[i].radio.is_some() => {
                self.trace.record(t, 11, &[i as u8, on as u8]);
                self.boards[i].radio.as_mut().expect("radio").on = on;
                None
            }
            Request::RadioSend { peer, data } if self.boards[i].radio.is_some() => {
                Some(self.radio_send(i, t, peer, &data))
            }
            Request::RadioAvailable if self.boards[i].radio.is_some() => {
                Some(if self.radio_ready(i, t) > 0 {
                    self.boards[i].radio.as_ref().expect("radio").inbox[0]
                        .2
                        .len() as i32
                } else {
                    -1
                })
            }
            Request::RadioRecv { ptr, cap } if self.boards[i].radio.is_some() => {
                Some(if self.radio_ready(i, t) > 0 {
                    let (_, src, data) = self.boards[i]
                        .radio
                        .as_mut()
                        .expect("radio")
                        .inbox
                        .pop_front()
                        .expect("ready");
                    let frame = [&src[..], &data].concat();
                    let n = frame.len().min(cap as usize);
                    self.trace
                        .record(t, 12, &[&[i as u8][..], &frame[..n]].concat());
                    self.write_firmware(i, ptr, &frame[..n]);
                    n.saturating_sub(6) as i32
                } else {
                    -1
                })
            }
            Request::I2cStart {
                sda,
                scl,
                addr,
                read,
            } if pin_ok(sda) && pin_ok(scl) => {
                let bus = (
                    self.boards[i].nodes[sda as usize],
                    self.boards[i].nodes[scl as usize],
                );
                Some(self.i2c_start(i, t, bus, addr, read) as i32)
            }
            Request::I2cWrite { byte } => {
                let mut ack = false;
                for k in self.boards[i].i2c.clone() {
                    let (part, ov, project) = (self.chips[k].0, &self.overrides, &self.project);
                    let live = |key: &str| chip_live(ov, project, part, key, t);
                    ack |= self.chips[k].1.write(byte, &live);
                }
                self.trace.record(t, 17, &[i as u8, byte, ack as u8]);
                Some(ack as i32)
            }
            Request::I2cRead { ack } => {
                // Open-drain bus: devices sending at once give the AND of their bytes.
                let mut byte = 0xff;
                for k in self.boards[i].i2c.clone() {
                    let (part, ov, project) = (self.chips[k].0, &self.overrides, &self.project);
                    let live = |key: &str| chip_live(ov, project, part, key, t);
                    byte &= self.chips[k].1.read(&live);
                }
                self.trace.record(t, 18, &[i as u8, byte, ack as u8]);
                Some(i32::from(byte))
            }
            Request::I2cStop => {
                self.boards[i].i2c.clear();
                self.trace.record(t, 19, &[i as u8]);
                None
            }
            Request::SpiTransfer {
                sck,
                mosi,
                miso,
                byte,
            } if pin_ok(sck) && pin_ok(mosi) => {
                self.trace.record(t, 22, &[i as u8, sck, mosi, byte]);
                self.watch_spi_cs(); // a CS change at this instant comes first
                let node = |p: u8| self.boards[i].nodes[p as usize];
                let (clk, din) = (node(sck), node(mosi));
                let miso = pin_ok(miso).then(|| node(miso));
                self.ensure_solved();
                let s = self.solved.as_ref().expect("solved").on.clone();
                // Open-drain-like bus: what no device drives reads 1.
                // shortcut: DOUT is not an element of the circuit; the board reads it directly.
                let mut answer = 0xff;
                for k in 0..self.spi_chips.len() {
                    let part = self.spi_chips[k].0;
                    let id = self.project.parts[part].id.clone();
                    let pin = |p: &str| self.pin_node.get(&format!("{id}.{p}")).copied();
                    let wired = pin("CLK") == Some(clk) && pin("DIN") == Some(din);
                    if wired && !self.spi_chips[k].2 && self.powered(part) {
                        let gnd = s.v[pin("GND").expect("GND")];
                        let volts = |p: &str| pin(p).map_or(0.0, |n| s.v[n] - gnd);
                        let out = self.spi_chips[k].1.transfer(byte, volts);
                        if miso.is_some() && pin("DOUT") == miso {
                            answer &= out;
                        }
                    }
                }
                Some(i32::from(answer))
            }
            Request::WifiConnect { on } if self.boards[i].radio.is_some() => {
                self.trace.record(t, 28, &[i as u8, on as u8]);
                let r = self.boards[i].radio.as_mut().expect("radio");
                r.wifi_up = on.then(|| r.wifi_up.unwrap_or(t + WIFI_JOIN));
                None
            }
            Request::WifiStatus if self.boards[i].radio.is_some() => {
                let up = self.boards[i].radio.as_ref().expect("radio").wifi_ok(t);
                Some(if up { 3 } else { 6 })
            }
            Request::WifiIp if self.boards[i].radio.is_some() => {
                let r = self.boards[i].radio.as_ref().expect("radio");
                Some(if r.wifi_ok(t) {
                    i32::from_le_bytes(r.ip)
                } else {
                    0
                })
            }
            Request::UdpBind { port, on } if self.boards[i].radio.is_some() => {
                let socks = &mut self.boards[i].radio.as_mut().expect("radio").socks;
                if on {
                    socks.entry(port).or_default();
                } else {
                    socks.remove(&port);
                }
                None
            }
            Request::UdpSend {
                ip,
                port,
                from,
                data,
            } if self.boards[i].radio.is_some() => Some(self.udp_send(i, t, ip, port, from, &data)),
            Request::UdpAvailable { port } if self.boards[i].radio.is_some() => {
                let r = self.boards[i].radio.as_ref().expect("radio");
                let next = r
                    .socks
                    .get(&port)
                    .and_then(|q| q.front())
                    .filter(|d| d.0 <= t);
                Some(next.map_or(-1, |d| d.3.len() as i32))
            }
            Request::UdpRecv { port, ptr, cap } if self.boards[i].radio.is_some() => {
                let r = self.boards[i].radio.as_mut().expect("radio");
                let q = r.socks.get_mut(&port);
                match q.filter(|q| q.front().is_some_and(|d| d.0 <= t)) {
                    Some(q) => {
                        let (_, ip, from, data) = q.pop_front().expect("ready");
                        let packet = [&ip[..], &from.to_be_bytes(), &data].concat();
                        let n = packet.len().min(cap as usize);
                        self.trace
                            .record(t, 29, &[&[i as u8][..], &packet[..n]].concat());
                        self.write_firmware(i, ptr, &packet[..n]);
                        Some(n.saturating_sub(6) as i32)
                    }
                    None => Some(-1),
                }
            }
            Request::Sleep { on } => {
                self.trace.record(t, 25, &[i as u8, on as u8]);
                self.set_asleep(i, on, false);
                None
            }
            Request::DeepSleep { us } => {
                self.trace.record(t, 26, &[i as u8]);
                let wake = t + us * PS_PER_US;
                // Off: pins float, handlers and the radio are gone until the fresh boot.
                self.set_asleep(i, true, true);
                let b = &mut self.boards[i];
                b.watches.clear();
                if let Some(r) = &mut b.radio {
                    r.on = false;
                    r.inbox.clear();
                    r.wifi_up = None;
                    r.socks.clear();
                }
                b.wake_at = Some(wake);
                b.next = Some(match b.fw.as_mut() {
                    Some(Mcu::Fast(fw)) => match fw.reboot(wake) {
                        Ok(()) => Step::Wait(wake),
                        Err(e) => Step::Halted(e),
                    },
                    _ => Step::Wait(wake),
                });
                return;
            }
            Request::AttachInterrupt { pin, mode } if pin_ok(pin) => {
                self.trace.record(t, 21, &[i as u8, pin, mode]);
                let level = self.level(i, pin as usize, false);
                let w = &mut self.boards[i].watches;
                w.retain(|x| x.0 != pin);
                if mode != sim_core::DETACH {
                    w.push((pin, mode, level));
                }
                None
            }
            r @ (Request::RadioMac { .. }
            | Request::RadioActive { .. }
            | Request::RadioSend { .. }
            | Request::RadioAvailable
            | Request::RadioRecv { .. }
            | Request::WifiConnect { .. }
            | Request::WifiStatus
            | Request::WifiIp
            | Request::UdpBind { .. }
            | Request::UdpSend { .. }
            | Request::UdpAvailable { .. }
            | Request::UdpRecv { .. }) => {
                self.diag(
                    "NO_RADIO",
                    Severity::Error,
                    &id,
                    "firmware uses the radio (ESP-NOW or Wi-Fi), but this board has none".into(),
                );
                r.returns_value().then_some(-1)
            }
            other => {
                let value = other.returns_value().then_some(0);
                self.diag(
                    "BAD_PIN",
                    Severity::Error,
                    &id,
                    format!("invalid pin in {other:?}"),
                );
                value
            }
        };
        match (answer, self.boards[i].fw.as_mut()) {
            (Some(v), Some(Mcu::Fast(fw))) => fw.respond(v),
            (Some(v), Some(Mcu::Avr(avr))) => avr.respond(v),
            _ => {}
        }
    }

    /// START with `addr` on board `i`'s bus (SDA, SCL nodes): selects the powered chips at that
    /// address wired to the bus, and answers whether any acknowledged.
    fn i2c_start(&mut self, i: usize, t: SimTime, bus: (Node, Node), addr: u8, read: bool) -> bool {
        self.ensure_solved();
        let mut selected = vec![];
        for k in 0..self.chips.len() {
            let part = self.chips[k].0;
            let id = self.project.parts[part].id.clone();
            let lines = (
                self.pin_node[&format!("{id}.SDA")],
                self.pin_node[&format!("{id}.SCL")],
            );
            if lines == (bus.1, bus.0) && bus.0 != bus.1 {
                self.diag(
                    "I2C_SDA_SCL_SWAPPED",
                    Severity::Error,
                    &id,
                    "SDA and SCL are swapped: the device never sees its address".into(),
                );
            }
            if lines != bus || self.param(part, "addr") as u8 != addr {
                continue;
            }
            if !self.powered(part) {
                self.diag(
                    "I2C_DEVICE_UNPOWERED",
                    Severity::Warning,
                    &id,
                    format!(
                        "addressed at 0x{addr:02x} but VCC−GND is below {:.1} V",
                        self.param(part, "v_min")
                    ),
                );
                continue;
            }
            self.chips[k].1.start(read);
            selected.push(k);
        }
        let ack = !selected.is_empty();
        self.trace
            .record(t, 16, &[i as u8, addr, read as u8, ack as u8]);
        self.boards[i].i2c = selected;
        ack
    }

    /// Times board `i`'s accurate core must not run past: the other boards' next events, and
    /// one quantum past where other accurate cores have got to.
    fn other_boards_horizon(&self, i: usize) -> Vec<SimTime> {
        (self.boards.iter().enumerate())
            .filter(|&(j, _)| j != i)
            .filter_map(|(_, b)| match (&b.next, &b.fw) {
                (Some(Step::Request(t, _)), _) => Some(*t),
                (Some(Step::Wait(t)), Some(Mcu::Avr(_))) => Some(t + QUANTUM),
                (None, Some(Mcu::Avr(avr))) => Some(avr.time() + QUANTUM),
                (Some(Step::Wait(t)), _) => Some(*t),
                _ => None,
            })
            .collect()
    }

    /// Gives board `i`'s accurate core its pin levels and received bytes, then runs it.
    fn run_avr(&mut self, i: usize, limit: SimTime) {
        self.ensure_solved();
        let v = &self.solved.as_ref().expect("solved").on.v;
        let b = &self.boards[i];
        let mut levels = 0u32;
        for (p, &node) in b.nodes.iter().enumerate().take(mcu_accurate::PINS) {
            let (volts, was) = (v[node], b.levels >> p & 1);
            let high = if volts >= b.model.vih {
                1
            } else if volts <= b.model.vil {
                0
            } else {
                was // Schmitt-trigger input: no change between the thresholds
            };
            levels |= high << p;
        }
        let b = &mut self.boards[i];
        b.levels = levels;
        let Some(Mcu::Avr(avr)) = b.fw.as_mut() else {
            return;
        };
        avr.set_inputs(levels);
        for u in &mut b.uarts {
            for (at, byte) in u.inbox.drain(..) {
                avr.rx(u.port, at, byte);
            }
        }
        b.next = Some(avr.run(limit));
        // shortcut: the sleep state is sampled at the end of each batch, so a sleep shorter
        // than a batch is not seen; stop batches at SLEEP if short naps matter.
        let asleep = avr.sleeping();
        self.set_asleep(i, asleep, false);
    }

    /// Copies host data into board `b`'s firmware memory (radio frames, MAC).
    fn write_firmware(&mut self, b: usize, ptr: u32, bytes: &[u8]) {
        let id = self.project.parts[self.boards[b].part].id.clone();
        if let Some(Mcu::Fast(fw)) = self.boards[b].fw.as_mut()
            && let Err(e) = fw.write_memory(ptr, bytes)
        {
            self.diag(
                "FIRMWARE_HALTED",
                Severity::Error,
                &id,
                format!("bad HAL buffer: {e}"),
            );
        }
    }

    fn set_drive(&mut self, board: usize, pin: u8, d: Drive) {
        let old = self.boards[board].drives[pin as usize];
        if old != d {
            let now = self.now;
            match d {
                Drive::Out(true) => self.boards[board].edges[pin as usize].record(now, true),
                Drive::Out(false) if old == Drive::Out(true) => {
                    self.boards[board].edges[pin as usize].record(now, false)
                }
                _ => {}
            }
            self.stash_solved();
            self.boards[board].drives[pin as usize] = d;
            self.solved = self.cache.remove(&self.drive_key());
            self.ensure_solved();
            if !self.servos.is_empty() {
                self.update_servos();
            }
        }
    }

    /// Pulse train on firmware pin `pin` of `board` (high time, period; picoseconds).
    fn pulses(&self, board: usize, pin: usize) -> Option<(SimTime, Option<SimTime>)> {
        let ps = |ns: u32| ns as SimTime * (PS_PER_US / 1000);
        match self.boards[board].drives[pin] {
            Drive::Pwm { high_ns, period_ns } => Some((ps(high_ns), Some(ps(period_ns)))),
            Drive::Out(_) => self.boards[board].edges[pin].signal(self.now),
            _ => None,
        }
    }

    /// First pulse train among `sources`.
    fn pulses_on(&self, sources: &[(usize, usize)]) -> Option<(SimTime, Option<SimTime>)> {
        sources.iter().find_map(|&(b, pin)| self.pulses(b, pin))
    }

    fn servo_spec(&self, part: usize) -> ServoSpec {
        ServoSpec {
            us_min: self.param(part, "us_min"),
            us_max: self.param(part, "us_max"),
            range_deg: self.param(part, "range_deg"),
            deg_per_s: self.param(part, "deg_per_s"),
        }
    }

    /// A load at or above the servo's stall torque holds it where it is.
    fn servo_stalled(&self, part: usize) -> bool {
        self.param(part, "load_nm") >= self.param(part, "torque_nm")
    }

    /// Advances each stepper by the half-steps between its last coil pattern and the present
    /// one (±1 or ±2; an opposite or unknown pattern moves nothing), and warns when the
    /// average rate exceeds `max_rpm`.
    fn update_steppers(&mut self) {
        if self.steppers.is_empty() {
            return;
        }
        self.ensure_solved();
        let states = self.bridge_outputs(&self.solved.as_ref().expect("solved").on);
        for i in 0..self.steppers.len() {
            let (k, was) = (self.steppers[i].k, self.steppers[i].phase);
            let part = self.bridges[k];
            let bits = (states[k].iter().enumerate())
                .fold(0u8, |b, (n, on)| b | (u8::from(*on == Some(true)) << n));
            let Some(now) = HALF_STEPS.iter().position(|&p| p == bits).map(|p| p as u8) else {
                continue;
            };
            self.steppers[i].phase = Some(now);
            let Some(was) = was.filter(|&w| w != now) else {
                continue;
            };
            let d = (i64::from(now) - i64::from(was)).rem_euclid(8);
            let d = if d > 4 { d - 8 } else { d };
            if d.abs() > 2 {
                continue;
            }
            self.steppers[i].half_steps += d;
            // Average rate over ≥ 20 ms windows: the coil writes of one step are µs apart.
            let (t0, n) = self.steppers[i].window.unwrap_or((self.now, -d.abs()));
            let n = n + d.abs();
            let dt = (self.now - t0) as f64 / PS_PER_S as f64;
            if dt < 0.02 {
                self.steppers[i].window = Some((t0, n));
                continue;
            }
            self.steppers[i].window = Some((self.now, 0));
            let rpm = n as f64 / dt * 60.0 / (2.0 * self.param(part, "steps_per_rev"));
            let max = self.param(part, "max_rpm");
            if rpm > max * 1.1 {
                let id = self.project.parts[part].id.clone();
                self.diag(
                    "STEPPER_SKIPPING",
                    Severity::Warning,
                    &id,
                    format!(
                        "stepped at {rpm:.0} rpm, above {max:.0} rpm: a real rotor misses steps"
                    ),
                );
            }
        }
    }

    /// Starts each powered, free servo toward the angle its signal now commands.
    fn update_servos(&mut self) {
        let us = |ps: SimTime| ps as f64 / PS_PER_US as f64;
        for k in 0..self.servos.len() {
            let part = self.servos[k].part;
            let Some((high, period)) = self.pulses_on(&self.servos[k].sources) else {
                continue;
            };
            let spec = self.servo_spec(part);
            let Some(target) = spec.target(us(high), period.map(us)) else {
                continue;
            };
            let m = self.servos[k].motion;
            if target != m.target && self.powered(part) && !self.servo_stalled(part) {
                // A servo on the bench starts from where its joint is, not where it was told.
                let from = self.mech.as_ref().and_then(|ms| {
                    let j = ms
                        .drives
                        .iter()
                        .position(|d| d.is_some_and(|(s, _)| s == k))?;
                    let zero = ms.drives[j].expect("drive").1;
                    Some(f64::from(ms.world.angle(j)).to_degrees() + zero)
                });
                self.servos[k].motion = ServoMotion {
                    from: from.unwrap_or_else(|| m.angle(self.now, spec.deg_per_s)),
                    t0: self.now,
                    target,
                };
            }
        }
    }

    /// Keeps the present solution for when the pin drives and servo loads come back.
    /// Board `i` enters or leaves a sleep mode (`release`: its pins also let go, as in deep
    /// sleep); the circuit is solved again for its new supply current.
    fn set_asleep(&mut self, i: usize, on: bool, release: bool) {
        let b = &self.boards[i];
        if b.asleep == on && (!release || b.drives.iter().all(|&d| d == Drive::Input)) {
            return;
        }
        self.stash_solved();
        let b = &mut self.boards[i];
        b.asleep = on;
        if release {
            b.drives.fill(Drive::Input);
        }
        self.solved = self.cache.remove(&self.drive_key());
        self.ensure_solved();
    }

    fn stash_solved(&mut self) {
        const CACHE_MAX: usize = 64; // PWM duty changes can produce many states
        if let Some(solved) = self.solved.take() {
            if self.cache.len() >= CACHE_MAX {
                self.cache.clear();
            }
            self.cache.insert(self.drive_key(), solved);
        }
    }

    fn drive_key(&self) -> StateKey {
        // A board's sleep state rides along as one more pseudo-pin.
        let drives = (self.boards.iter())
            .flat_map(|b| b.drives.iter().copied().chain([Drive::Out(b.asleep)]))
            .collect();
        match &self.mech {
            Some(m) => (drives, m.load.clone(), m.emf.clone()),
            None => (drives, vec![], vec![]),
        }
    }

    fn pin_name(&self, board: usize, pin: usize) -> String {
        format!(
            "{}.{}",
            self.project.parts[self.boards[board].part].id, self.boards[board].model.gpio[pin]
        )
    }

    /// Logic level of a board pin in the current solution, with the input's hysteresis:
    /// between VIL and VIH it stays `was`.
    fn level(&mut self, board: usize, pin: usize, was: bool) -> bool {
        self.ensure_solved();
        let v = self.solved.as_ref().expect("solved").on.v[self.boards[board].nodes[pin]];
        let m = self.boards[board].model;
        if v >= m.vih {
            true
        } else if v <= m.vil {
            false
        } else {
            was
        }
    }

    /// SPI chip selects: a falling CS starts a frame, a rising one latches what was shifted in.
    fn watch_spi_cs(&mut self) {
        if self.spi_chips.is_empty() {
            return;
        }
        self.ensure_solved();
        for k in 0..self.spi_chips.len() {
            let (part, _, was) = self.spi_chips[k];
            let id = &self.project.parts[part].id;
            let s = &self.solved.as_ref().expect("solved").on;
            let v =
                s.v[self.pin_node[&format!("{id}.CS")]] - s.v[self.pin_node[&format!("{id}.GND")]];
            let high = if v >= self.param(part, "vih") {
                true
            } else if v <= self.param(part, "vil") {
                false
            } else {
                was
            };
            if high != was {
                self.spi_chips[k].2 = high;
                if !high {
                    self.spi_chips[k].1.select();
                } else if self.powered(part) {
                    self.spi_chips[k].1.latch();
                }
            }
        }
    }

    /// Fast-mode interrupts: hands each watched pin's matching edge to its board, which runs
    /// the handler at once (inside `delay()`) or when it next stops.
    fn watch_interrupts(&mut self) {
        for i in 0..self.boards.len() {
            for k in 0..self.boards[i].watches.len() {
                let (pin, mode, was) = self.boards[i].watches[k];
                let high = self.level(i, pin as usize, was);
                if high == was {
                    continue;
                }
                self.boards[i].watches[k].2 = high;
                let fire = match mode {
                    1 => true,
                    2 => !high,
                    _ => high,
                };
                let now = self.now;
                let b = &mut self.boards[i];
                if let (true, Some(Mcu::Fast(fw))) = (fire, b.fw.as_mut())
                    && fw.interrupt(now, pin)
                {
                    self.trace.record(now, 23, &[i as u8, pin, high as u8]);
                    // A board waiting (delay, slice end) runs now; one stopped at a
                    // request takes the interrupt after it.
                    if matches!(b.next, Some(Step::Wait(_))) {
                        b.next = None;
                    }
                }
            }
        }
    }

    fn read_pin(&mut self, board: usize, pin: usize) -> f64 {
        self.ensure_solved();
        let name = self.pin_name(board, pin);
        let node = self.pin_node[&name];
        let s = self.solved.as_ref().expect("solved");
        if node != 0 && is_floating(&s.circuit, node) {
            self.diag(
                "FLOATING_INPUT",
                Severity::Warning,
                &name,
                "input is read but not driven; add a pull-up/down or use INPUT_PULLUP".into(),
            );
        }
        self.solved.as_ref().expect("solved").on.v[node]
    }

    fn param(&self, idx: usize, key: &str) -> f64 {
        self.overrides
            .get(&(idx, key.to_string()))
            .copied()
            .unwrap_or_else(|| self.project.param(&self.project.parts[idx], key))
    }

    fn ensure_solved(&mut self) {
        if self.solved.is_some() {
            return;
        }
        let (circuit, tags, on) = self.solve_state(true);
        let off = self.pwm_pin().is_some().then(|| self.solve_state(false).2);
        if !on.converged {
            self.diag(
                "SOLVER_NO_CONVERGENCE",
                Severity::Error,
                &self.project.name.clone(),
                "DC operating point did not converge".into(),
            );
        }
        self.check(&circuit, &tags, &on);
        self.solved = Some(Solved {
            circuit,
            tags,
            on,
            off,
        });
    }

    /// Solves the circuit with PWM pins high (`pwm_on`) or low. H-bridge outputs follow their
    /// logic inputs, which may depend on the solution: iterate to the fixed point.
    fn solve_state(&self, pwm_on: bool) -> (Circuit, Vec<Tagged>, Solution) {
        let mut bridges: Vec<Bridge> = vec![[None; 4]; self.bridges.len()];
        let mut feed = vec![0.0; self.boards.len()];
        let mut round = 0;
        loop {
            let (c, tags) = self.build(pwm_on, &bridges, &feed);
            let s = c.solve();
            let next = self.bridge_outputs(&s);
            let next_feed = self.rail_feed(&c, &tags, &s);
            round += 1;
            let fed = (feed.iter().zip(&next_feed)).all(|(a, b)| (a - b).abs() < 1e-6);
            // shortcut: an input fed back from its own outputs could oscillate; keep the last state.
            if (next == bridges && fed) || round == 8 {
                return (c, tags, s);
            }
            (bridges, feed) = (next, next_feed);
        }
    }

    /// Per board: what its regulated rails and GPIO outputs deliver (A), drawn through its
    /// power input when it runs off that input instead of USB.
    fn rail_feed(&self, c: &Circuit, tags: &[Tagged], s: &Solution) -> Vec<f64> {
        let mut feed = vec![0.0; self.boards.len()];
        for (e, t) in c.elements.iter().zip(tags) {
            // Rails and GPIO outputs both source their current from the board's supply.
            let b = match t.role {
                Role::Supply(_) => self.boards.iter().position(|b| b.part == t.part),
                Role::Pin(b, _) => Some(b),
                _ => None,
            };
            if let Some(b) = b {
                feed[b] += s.current(e).max(0.0);
            }
        }
        feed
    }

    /// The board's supply input when it is not on USB.
    fn own_power(&self, b: usize) -> Option<&'static parts::Power> {
        let board = &self.boards[b];
        (self.param(board.part, "usb") < 0.5)
            .then_some(board.model.power.as_ref())
            .flatten()
    }

    /// L298N output levels implied by the input voltages in `s`.
    fn bridge_outputs(&self, s: &Solution) -> Vec<Bridge> {
        self.bridges
            .iter()
            .map(|&idx| {
                let id = &self.project.parts[idx].id;
                let vih = self.param(idx, "vih");
                let gnd = s.v[self.pin_node[&format!("{id}.GND")]];
                let v = |pin: &str| s.v[self.pin_node[&format!("{id}.{pin}")]] - gnd;
                if parts::model(&self.project.parts[idx].kind) == "relay" {
                    // Active low: the input LED conducts once IN is pulled below VCC − vih.
                    let on = if self.param(idx, "active_low") >= 0.5 {
                        v("VCC") - v("IN") >= vih
                    } else {
                        v("IN") >= vih
                    };
                    let on = on && v("VCC") >= self.param(idx, "v_min");
                    return [Some(on), None, None, None];
                }
                let high = |pin: &str| v(pin) >= vih;
                if parts::model(&self.project.parts[idx].kind) == "stepper" {
                    let on = v("VCC") >= self.param(idx, "v_min");
                    return ["IN1", "IN2", "IN3", "IN4"].map(|p| Some(on && high(p)));
                }
                let [a, b] = l298n_channel(high("ENA"), high("IN1"), high("IN2"));
                let [c, d] = l298n_channel(high("ENB"), high("IN3"), high("IN4"));
                [a, b, c, d]
            })
            .collect()
    }

    /// Builds the circuit for the current pin drives; PWM pins are high when `pwm_on`.
    fn build(&self, pwm_on: bool, bridges: &[Bridge], feed: &[f64]) -> (Circuit, Vec<Tagged>) {
        let mut c = Circuit {
            nodes: self.nodes,
            elements: vec![],
        };
        let mut tags = vec![];
        let node = |part: &str, pin: &str| self.pin_node[&format!("{part}.{pin}")];
        let mut push = |c: &mut Circuit, el: Element, part: usize, role: Role| {
            c.elements.push(el);
            tags.push(Tagged { part, role });
        };
        for (idx, part) in self.project.parts.iter().enumerate() {
            let id = part.id.as_str();
            match parts::model(&part.kind) {
                "servo" => {
                    // Electronics and motor as one load: idle current plus a share of the stall
                    // current proportional to the torque (static `load_nm` or the 3D bench).
                    let f = if self.servo_stalled(idx) {
                        1.0
                    } else {
                        let k = self.servos.iter().position(|s| s.part == idx);
                        let q = (k.zip(self.mech.as_ref())).map_or(0, |(k, m)| m.load[k]);
                        f64::from(q) / f64::from(LOAD_STEPS)
                    };
                    let g = |key| 1.0 / self.param(idx, key).max(1e-3);
                    let el = Element::Resistor {
                        a: node(id, "VCC"),
                        b: node(id, "GND"),
                        r: 1.0 / (g("r_load") + f * (g("r_stall") - g("r_load"))),
                    };
                    push(&mut c, el, idx, Role::Body);
                }
                "dc_motor" => {
                    let r = self.param(idx, "r").max(1e-3);
                    let bench = (self.mech.as_ref()).and_then(|m| {
                        let j = m.motors.iter().position(|&p| p == Some(idx))?;
                        Some(m.emf[j])
                    });
                    // On the bench the shaft turns at the joint's speed: its back-EMF in series
                    // with the armature (the current 1 → 2 is minus the source's).
                    let el = match bench {
                        Some(q) => Element::Source {
                            pos: node(id, "1"),
                            neg: node(id, "2"),
                            v: f64::from(q) * EMF_STEP,
                            r,
                        },
                        None => Element::Motor {
                            a: node(id, "1"),
                            b: node(id, "2"),
                            r,
                            k: self.param(idx, "k").max(1e-9),
                            friction: self.param(idx, "friction").max(0.0),
                            tau: self.param(idx, "load_nm").max(0.0)
                                / self.param(idx, "gear").max(1e-6),
                        },
                    };
                    push(&mut c, el, idx, Role::Body);
                }
                "buzzer" | "buzzer_active" => {
                    let el = Element::Resistor {
                        a: node(id, "+"),
                        b: node(id, "-"),
                        r: self.param(idx, "r_load").max(1e-3),
                    };
                    push(&mut c, el, idx, Role::Body);
                }
                "stepper" => {
                    let k = self
                        .bridges
                        .iter()
                        .position(|&b| b == idx)
                        .expect("stepper");
                    let gnd = node(id, "GND");
                    let r_in = self.param(idx, "r_in").max(1.0);
                    for (n, pin) in ["IN1", "IN2", "IN3", "IN4"].into_iter().enumerate() {
                        let el = Element::Resistor {
                            a: node(id, pin),
                            b: gnd,
                            r: r_in,
                        };
                        push(&mut c, el, idx, Role::Rail);
                        if bridges[k][n] == Some(true) {
                            let el = Element::Resistor {
                                a: node(id, "VCC"),
                                b: gnd,
                                r: self.param(idx, "r_coil").max(1e-3),
                            };
                            push(&mut c, el, idx, Role::Body);
                        }
                    }
                }
                "relay" => {
                    let k = self.bridges.iter().position(|&b| b == idx).expect("relay");
                    let on = bridges[k][0] == Some(true);
                    let gnd = node(id, "GND");
                    // Input: through the module's LED + resistor to VCC (active low) or to GND.
                    let (a, b) = if self.param(idx, "active_low") >= 0.5 {
                        (node(id, "VCC"), node(id, "IN"))
                    } else {
                        (node(id, "IN"), gnd)
                    };
                    let r_in = self.param(idx, "r_in").max(1.0);
                    push(&mut c, Element::Resistor { a, b, r: r_in }, idx, Role::Rail);
                    // Open contacts and an idle coil are left out, like an open switch.
                    if on {
                        let el = Element::Resistor {
                            a: node(id, "VCC"),
                            b: gnd,
                            r: self.param(idx, "r_coil").max(1e-3),
                        };
                        push(&mut c, el, idx, Role::Body);
                    }
                    let pin = if on { "NO" } else { "NC" };
                    let el = Element::Resistor {
                        a: node(id, "COM"),
                        b: node(id, pin),
                        r: self.param(idx, "r_contact").max(1e-4),
                    };
                    push(&mut c, el, idx, Role::Contact);
                }
                "l298n" => {
                    let gnd = node(id, "GND");
                    let r_in = self.param(idx, "r_in").max(1.0);
                    for pin in ["IN1", "IN2", "IN3", "IN4"] {
                        let el = Element::Resistor {
                            a: node(id, pin),
                            b: gnd,
                            r: r_in,
                        };
                        push(&mut c, el, idx, Role::Rail);
                    }
                    // ENA/ENB jumpers: enabled unless the firmware pulls the pin low.
                    for pin in ["ENA", "ENB"] {
                        let el = Element::Source {
                            pos: node(id, pin),
                            neg: gnd,
                            v: 5.0,
                            r: self.param(idx, "r_en").max(1.0),
                        };
                        push(&mut c, el, idx, Role::Rail);
                    }
                    // Each output: a transistor (junction + r_on when saturated) to VS and one to
                    // GND, conducting one way. Both always exist, open ones as 1 GΩ, so the PWM
                    // on/off circuits have the same elements.
                    let (is, n) = led_model(self.param(idx, "vsat"), 1.0, 2.0);
                    let r_on = self.param(idx, "r_on").max(1e-3);
                    let k = self.bridges.iter().position(|&b| b == idx).expect("bridge");
                    for (out, level) in bridges[k].iter().enumerate() {
                        let pin = node(id, &format!("OUT{}", out + 1));
                        for high in [true, false] {
                            let mid = c.add_node();
                            let (top, bottom) = if high {
                                (node(id, "VS"), pin)
                            } else {
                                (pin, gnd)
                            };
                            let r = if *level == Some(high) { r_on } else { 1e9 };
                            push(
                                &mut c,
                                Element::Diode {
                                    a: top,
                                    k: mid,
                                    is,
                                    n,
                                },
                                idx,
                                Role::Out(out),
                            );
                            push(
                                &mut c,
                                Element::Resistor {
                                    a: mid,
                                    b: bottom,
                                    r,
                                },
                                idx,
                                Role::Out(out),
                            );
                        }
                        // The module's flyback diodes, OUT → VS and GND → OUT: a turning motor's
                        // current always has a path, so braking (both low) brakes and reversing
                        // returns current to the supply.
                        let (is, n) = led_model(self.param(idx, "vf_flyback"), 1.0, 2.0);
                        for (a, k) in [(pin, node(id, "VS")), (gnd, pin)] {
                            push(&mut c, Element::Diode { a, k, is, n }, idx, Role::Out(out));
                        }
                    }
                }
                m if i2c::MODELS.contains(&m) || spi::MODELS.contains(&m) => {
                    // Module supply current (controller, backlight, OLED pixels) as a fixed load.
                    let el = Element::Resistor {
                        a: node(id, "VCC"),
                        b: node(id, "GND"),
                        r: self.param(idx, "r_load").max(1e-3),
                    };
                    push(&mut c, el, idx, Role::Body);
                }
                "mcu" => {
                    let model = parts::board(&part.kind).expect("board");
                    let b = self
                        .boards
                        .iter()
                        .position(|b| b.part == idx)
                        .expect("board");
                    let own = self.own_power(b);
                    if let Some(p) = own {
                        // Off USB: the input pin draws the board's own current plus what its
                        // regulated rails deliver (ideal regulators, no dropout).
                        let i = if self.boards[b].asleep {
                            p.i_sleep
                        } else {
                            p.i_active
                        };
                        let el = Element::Load {
                            a: node(id, &p.pin),
                            b: 0,
                            i: i + feed[b],
                        };
                        push(&mut c, el, idx, Role::Body);
                    }
                    for (n, rail) in model.rails.iter().enumerate() {
                        if own.is_some_and(|p| p.pin == rail.pin) {
                            continue;
                        }
                        let el = Element::Source {
                            pos: node(id, &rail.pin),
                            neg: 0,
                            v: rail.v,
                            r: rail.r,
                        };
                        push(&mut c, el, idx, Role::Supply(n));
                    }
                    if let Some(led_pin) = &model.led {
                        // On-board LED through 1 kΩ.
                        let mid = c.add_node();
                        let (is, n) = led_model(2.0, 0.02, 2.0);
                        let r = Element::Resistor {
                            a: node(id, led_pin),
                            b: mid,
                            r: 1000.0,
                        };
                        push(&mut c, r, idx, Role::Rail);
                        let d = Element::Diode {
                            a: mid,
                            k: 0,
                            is,
                            n,
                        };
                        push(&mut c, d, idx, Role::Body);
                    }
                    let b = self
                        .boards
                        .iter()
                        .position(|b| b.part == idx)
                        .expect("board");
                    let switched = self.pwm_pin().map(|p| (p.0, p.1));
                    for (pin, d) in self.boards[b].drives.iter().enumerate() {
                        if matches!(d, Drive::Input) {
                            continue;
                        }
                        let pos = node(id, &model.gpio[pin]);
                        let src = |v: f64, r: f64| Element::Source { pos, neg: 0, v, r };
                        let el = match *d {
                            Drive::Input => unreachable!(),
                            Drive::Pullup => src(model.vcc, model.r_pullup),
                            Drive::Out(h) => src(if h { model.vcc } else { 0.0 }, model.r_out),
                            Drive::Pwm { high_ns, period_ns } => {
                                let high = if switched == Some((b, pin)) {
                                    pwm_on
                                } else {
                                    2 * high_ns >= period_ns
                                };
                                src(if high { model.vcc } else { 0.0 }, model.r_out)
                            }
                        };
                        push(&mut c, el, idx, Role::Pin(b, pin));
                    }
                }
                "multimeter" => {
                    let (com, r_in) = (node(id, "COM"), self.param(idx, "r_in").max(1.0));
                    let r_shunt = self.param(idx, "r_shunt").max(1e-3);
                    let shunt = Element::Resistor {
                        a: node(id, "A"),
                        b: com,
                        r: r_shunt,
                    };
                    push(&mut c, shunt, idx, Role::Body);
                    let input = Element::Resistor {
                        a: node(id, "V"),
                        b: com,
                        r: r_in,
                    };
                    push(&mut c, input, idx, Role::Rail);
                }
                "resistor" => push(
                    &mut c,
                    Element::Resistor {
                        a: node(id, "1"),
                        b: node(id, "2"),
                        r: self.param(idx, "ohms").max(1e-3),
                    },
                    idx,
                    Role::Body,
                ),
                m @ ("seg7" | "rgb_led") => {
                    let anode = self.param(idx, "common_anode") >= 0.5;
                    for (k, pin) in led_pins(m).iter().enumerate() {
                        let vf = match m {
                            "rgb_led" => self.param(idx, &format!("vf_{}", pin.to_lowercase())),
                            _ => self.param(idx, "vf"),
                        };
                        let (is, n) =
                            led_model(vf, self.param(idx, "if_ref"), self.param(idx, "n"));
                        let (a, k_node) = if anode {
                            (node(id, "COM"), node(id, pin))
                        } else {
                            (node(id, pin), node(id, "COM"))
                        };
                        let mid = c.add_node();
                        let r = self.param(idx, "rs").max(1e-3);
                        push(&mut c, Element::Resistor { a, b: mid, r }, idx, Role::Rail);
                        let el = Element::Diode {
                            a: mid,
                            k: k_node,
                            is,
                            n,
                        };
                        push(&mut c, el, idx, Role::Led(k));
                    }
                }
                "led" | "diode" => {
                    let mid = c.add_node();
                    let (is, n) = led_model(
                        self.param(idx, "vf"),
                        self.param(idx, "if_ref"),
                        self.param(idx, "n"),
                    );
                    push(
                        &mut c,
                        Element::Resistor {
                            a: node(id, "A"),
                            b: mid,
                            r: self.param(idx, "rs").max(1e-3),
                        },
                        idx,
                        Role::Rail,
                    );
                    push(
                        &mut c,
                        Element::Diode {
                            a: mid,
                            k: node(id, "K"),
                            is,
                            n,
                        },
                        idx,
                        Role::Body,
                    );
                }
                "zener" => {
                    // Forward: a silicon junction. Reverse: a second junction in series with
                    // a source and `rz`, sized so V(K→A) = vz at iz_ref.
                    let (is, n) = led_model(0.7, 0.01, 1.0);
                    let (vz, iz, rz) = (
                        self.param(idx, "vz"),
                        self.param(idx, "iz_ref"),
                        self.param(idx, "rz").max(1e-3),
                    );
                    let (a, k) = (node(id, "A"), node(id, "K"));
                    push(&mut c, Element::Diode { a, k, is, n }, idx, Role::Body);
                    let mid = c.add_node();
                    push(
                        &mut c,
                        Element::Diode {
                            a: k,
                            k: mid,
                            is,
                            n,
                        },
                        idx,
                        Role::Body,
                    );
                    let v = vz - n * VT * log(iz / is) - iz * rz;
                    let el = Element::Source {
                        pos: mid,
                        neg: a,
                        v,
                        r: rz,
                    };
                    push(&mut c, el, idx, Role::Body);
                }
                "switch" | "spdt" => {
                    let on = self.param(idx, "on") > 0.5;
                    let (a, b) = match (parts::model(&part.kind), on) {
                        ("switch", false) => continue,
                        ("switch", true) => ("1", "2"),
                        (_, false) => ("C", "1"),
                        (_, true) => ("C", "2"),
                    };
                    let el = Element::Resistor {
                        a: node(id, a),
                        b: node(id, b),
                        r: 0.05,
                    };
                    push(&mut c, el, idx, Role::Body);
                }
                "battery" => {
                    let el = Element::Source {
                        pos: node(id, "+"),
                        neg: node(id, "-"),
                        v: self.param(idx, "v")
                            * ocv_frac(self.param(idx, "chem"), self.param(idx, "soc")),
                        r: self.param(idx, "r_int").max(1e-3),
                    };
                    push(&mut c, el, idx, Role::Body);
                }
                "psu" => {
                    let el = Element::Supply {
                        pos: node(id, "+"),
                        neg: node(id, "-"),
                        v: self.param(idx, "v").clamp(0.0, self.param(idx, "v_max")),
                        r: self.param(idx, "r_out").max(1e-4),
                        i_max: self
                            .param(idx, "i_lim")
                            .clamp(0.0, self.param(idx, "i_max")),
                    };
                    push(&mut c, el, idx, Role::Body);
                }
                "ldr" | "ntc" => {
                    let r = if parts::model(&part.kind) == "ldr" {
                        // Power law R = r10·(lux/10)^−γ, capped at the dark resistance.
                        let lux = self.param(idx, "lux").max(1e-3);
                        let r = self.param(idx, "r10") * pow(lux / 10.0, -self.param(idx, "gamma"));
                        r.min(self.param(idx, "r_dark"))
                    } else {
                        // Beta equation around 25 °C.
                        let t = self.param(idx, "temp_c") + 273.15;
                        let beta = self.param(idx, "beta");
                        self.param(idx, "r25") * exp(beta * (1.0 / t - 1.0 / 298.15))
                    };
                    let el = Element::Resistor {
                        a: node(id, "1"),
                        b: node(id, "2"),
                        r: r.max(1e-3),
                    };
                    push(&mut c, el, idx, Role::Body);
                }
                m @ ("npn" | "pnp") => {
                    let (is, _) = led_model(self.param(idx, "vbe"), self.param(idx, "ic_ref"), 1.0);
                    let el = Element::Bjt {
                        c: node(id, "C"),
                        b: node(id, "B"),
                        e: node(id, "E"),
                        pnp: m == "pnp",
                        is,
                        bf: self.param(idx, "bf").max(1.0),
                        br: self.param(idx, "br").max(0.01),
                    };
                    push(&mut c, el, idx, Role::Body);
                }
                m @ ("nmos" | "pmos") => {
                    let el = Element::Mosfet {
                        d: node(id, "D"),
                        g: node(id, "G"),
                        s: node(id, "S"),
                        pmos: m == "pmos",
                        vth: self.param(idx, "vth").abs(),
                        k: self.param(idx, "k").max(1e-9),
                        lambda: self.param(idx, "lambda").max(0.0),
                    };
                    push(&mut c, el, idx, Role::Body);
                }
                "keypad" => {
                    // key 1–16, row-major: R1·C1 … R4·C4; 0 = none pressed.
                    let k = self.param(idx, "key").round() as i64;
                    if (1..=16).contains(&k) {
                        let (r, col) = ((k - 1) / 4 + 1, (k - 1) % 4 + 1);
                        let el = Element::Resistor {
                            a: node(id, &format!("R{r}")),
                            b: node(id, &format!("C{col}")),
                            r: self.param(idx, "r_on").max(1e-3),
                        };
                        push(&mut c, el, idx, Role::Body);
                    }
                }
                "button" => {
                    if self.closed.contains(&idx) {
                        push(
                            &mut c,
                            Element::Resistor {
                                a: node(id, "1"),
                                b: node(id, "2"),
                                r: 0.05,
                            },
                            idx,
                            Role::Body,
                        );
                    }
                }
                "pot" => {
                    let (r, pos) = (
                        self.param(idx, "ohms").max(1e-3),
                        self.param(idx, "pos").clamp(0.0, 1.0),
                    );
                    push(
                        &mut c,
                        Element::Resistor {
                            a: node(id, "1"),
                            b: node(id, "W"),
                            r: (r * pos).max(1e-3),
                        },
                        idx,
                        Role::Body,
                    );
                    push(
                        &mut c,
                        Element::Resistor {
                            a: node(id, "W"),
                            b: node(id, "2"),
                            r: (r * (1.0 - pos)).max(1e-3),
                        },
                        idx,
                        Role::Body,
                    );
                }
                _ => {}
            }
        }
        for sp in &self.scripts {
            let id = self.project.parts[sp.part].id.as_str();
            let r = self.script_param(sp.part, "r_out", SCRIPT_R_OUT);
            for (pin, &v) in &sp.drives {
                let el = Element::Source {
                    pos: node(id, pin),
                    neg: 0,
                    v,
                    r,
                };
                push(&mut c, el, sp.part, Role::Body);
            }
        }
        (c, tags)
    }

    fn check(&mut self, c: &Circuit, tags: &[Tagged], s: &Solution) {
        // Dissipation summed per part: some parts are built from several elements.
        let mut power: BTreeMap<usize, f64> = BTreeMap::new();
        // GPIO current per board through its VCC (sourced) and GND (sunk) pins.
        let mut mcu = vec![(0.0, 0.0); self.boards.len()];
        for (e, tag) in c.elements.iter().zip(tags) {
            let part = &self.project.parts[tag.part];
            let i = s.current(e);
            if tag.role == Role::Body {
                *power.entry(tag.part).or_default() += s.power(e);
            }
            let model = parts::model(&part.kind);
            let id = part.id.clone();
            match (tag.role, e) {
                (Role::Body, &Element::Diode { a, k, .. }) if model == "diode" => {
                    let (max, vr) = (
                        self.param(tag.part, "if_max"),
                        self.param(tag.part, "vr_max"),
                    );
                    if i > max {
                        self.diag(
                            "DIODE_OVERCURRENT",
                            Severity::Error,
                            &id,
                            format!(
                                "forward current {:.0} mA exceeds {:.0} mA",
                                i * 1e3,
                                max * 1e3
                            ),
                        );
                    }
                    if s.v[k] - s.v[a] > vr {
                        self.diag(
                            "DIODE_REVERSE_VOLTAGE",
                            Severity::Error,
                            &id,
                            format!("reverse voltage {:.1} V exceeds {vr:.0} V", s.v[k] - s.v[a]),
                        );
                    }
                }
                (Role::Body, Element::Bjt { .. } | Element::Mosfet { .. }) => {
                    let key = if model.ends_with("mos") {
                        "id_max"
                    } else {
                        "ic_max"
                    };
                    let max = self.param(tag.part, key);
                    if i.abs() > max {
                        self.diag(
                            "TRANSISTOR_OVERCURRENT",
                            Severity::Error,
                            &id,
                            format!(
                                "{} current {:.0} mA exceeds {:.0} mA",
                                if key == "id_max" {
                                    "drain"
                                } else {
                                    "collector"
                                },
                                i.abs() * 1e3,
                                max * 1e3
                            ),
                        );
                    }
                    if let &Element::Mosfet { g, s: src, .. } = e {
                        let (vgs, max) = (s.v[g] - s.v[src], self.param(tag.part, "vgs_max"));
                        if vgs.abs() > max {
                            self.diag(
                                "MOSFET_VGS_EXCEEDED",
                                Severity::Error,
                                &id,
                                format!("|Vgs| {:.1} V exceeds {max:.0} V", vgs.abs()),
                            );
                        }
                    }
                }
                (Role::Body, Element::Diode { .. }) | (Role::Led(_), _)
                    if matches!(tag.role, Role::Led(_)) || parts::model(&part.kind) == "led" =>
                {
                    let max = self.param(tag.part, "if_max");
                    if i > max {
                        let which = match tag.role {
                            Role::Led(k) => format!("{} ", led_pins(parts::model(&part.kind))[k]),
                            _ => String::new(),
                        };
                        self.diag(
                            "LED_OVERCURRENT",
                            Severity::Error,
                            &part.id.clone(),
                            format!(
                                "LED {which}current {:.1} mA exceeds {:.1} mA; add a series resistor",
                                i * 1e3,
                                max * 1e3
                            ),
                        );
                    }
                }
                (Role::Body, Element::Resistor { r, .. })
                    if parts::model(&part.kind) == "resistor" =>
                {
                    let (p, max) = (i * i * r, self.param(tag.part, "watts"));
                    if p > max {
                        self.diag(
                            "RESISTOR_OVERPOWER",
                            Severity::Error,
                            &part.id.clone(),
                            format!("dissipates {p:.3} W, rated {max:.3} W"),
                        );
                    }
                }
                (Role::Body, &Element::Supply { i_max, .. })
                    if i_max > 0.0 && i >= i_max * 0.999 =>
                {
                    self.diag(
                        "PSU_CURRENT_LIMIT",
                        Severity::Info,
                        &id,
                        format!("constant-current mode: output limited to {i_max:.3} A"),
                    );
                }
                (Role::Body, &Element::Source { pos, neg, .. }) if model == "battery" => {
                    let cut =
                        self.param(tag.part, "v") * ocv_frac(self.param(tag.part, "chem"), 0.0);
                    let v = s.v[pos] - s.v[neg];
                    if i > 0.0 && v < cut {
                        self.diag(
                            "BATTERY_LOW",
                            Severity::Warning,
                            &id,
                            format!(
                                "{v:.2} V at its terminals under {:.0} mA, below its {cut:.2} V \
                                 cutoff: expect brown-outs",
                                i * 1e3
                            ),
                        );
                    }
                }
                (Role::Pin(b, pin), _) => {
                    let name = self.pin_name(b, pin);
                    let model = self.boards[b].model;
                    mcu[b].0 += i.max(0.0);
                    mcu[b].1 += (-i).max(0.0);
                    if i.abs() > model.i_pin_max {
                        self.diag(
                            "PIN_OVERCURRENT",
                            Severity::Error,
                            &name,
                            format!(
                                "pin current {:.1} mA exceeds absolute max {:.0} mA",
                                i.abs() * 1e3,
                                model.i_pin_max * 1e3
                            ),
                        );
                    } else if i.abs() > model.i_pin_warn {
                        self.diag(
                            "PIN_CURRENT_HIGH",
                            Severity::Warning,
                            &name,
                            format!(
                                "pin current {:.1} mA above recommended {:.0} mA",
                                i.abs() * 1e3,
                                model.i_pin_warn * 1e3
                            ),
                        );
                    }
                }
                (Role::Supply(n), _) => {
                    let m = parts::board(&part.kind).expect("board");
                    let rail = &m.rails[n];
                    if i.abs() > m.i_rail_short {
                        self.diag(
                            "SHORT_CIRCUIT",
                            Severity::Error,
                            &id,
                            format!("supply rail delivers {:.1} A: short circuit", i.abs()),
                        );
                    } else if i.abs() > rail.i_max {
                        self.diag(
                            "RAIL_OVERLOAD",
                            Severity::Warning,
                            &format!("{id}.{}", rail.pin),
                            format!(
                                "{} rail supplies {:.0} mA, rated {:.0} mA",
                                rail.pin,
                                i.abs() * 1e3,
                                rail.i_max * 1e3
                            ),
                        );
                    }
                }
                _ => {}
            }
        }
        for (b, (src, sink)) in mcu.into_iter().enumerate() {
            let Some(max) = self.boards[b].model.i_vcc_max else {
                continue;
            };
            if src.max(sink) > max {
                let id = self.project.parts[self.boards[b].part].id.clone();
                let what = if src > sink { "sources" } else { "sinks" };
                self.diag(
                    "MCU_OVERCURRENT",
                    Severity::Error,
                    &id,
                    format!(
                        "GPIO pins together {what} {:.0} mA, MCU max {:.0} mA",
                        src.max(sink) * 1e3,
                        max * 1e3
                    ),
                );
            }
        }
        self.check_actuators(c, tags, s);
        self.check_topology(c, tags, s);
        for &(part, ..) in &self.spi_chips.clone() {
            let (v, max) = (self.supply_v(part, s), self.param(part, "v_max"));
            if v > max {
                let id = self.project.parts[part].id.clone();
                let msg = format!("{v:.1} V supply, max {max:.1} V");
                self.diag("SUPPLY_OVERVOLTAGE", Severity::Error, &id, msg);
            }
        }
        for (n, &(part, _)) in self.chips.clone().iter().enumerate() {
            let id = self.project.parts[part].id.clone();
            let node = |pin: &str| self.pin_node[&format!("{id}.{pin}")];
            let v = s.v[node("VCC")] - s.v[node("GND")];
            let bus = (node("SDA"), node("SCL"));
            let max = self.param(part, "v_max");
            if v > max {
                self.diag(
                    "SUPPLY_OVERVOLTAGE",
                    Severity::Error,
                    &id,
                    format!("{v:.1} V supply, max {max:.1} V"),
                );
            }
            let addr = self.param(part, "addr");
            if self.chips[..n].iter().any(|&(other, _)| {
                let oid = &self.project.parts[other].id;
                let line = |pin: &str| self.pin_node[&format!("{oid}.{pin}")];
                (line("SDA"), line("SCL")) == bus && self.param(other, "addr") == addr
            }) {
                self.diag(
                    "I2C_ADDRESS_CONFLICT",
                    Severity::Error,
                    &id,
                    format!(
                        "another device on this bus also answers at 0x{:02x}",
                        addr as u8
                    ),
                );
            }
        }
        for (idx, p) in power {
            let part = self.project.parts[idx].clone();
            let has_rating =
                parts::def(&part.kind).is_some_and(|d| d.model.params.contains_key("p_max"));
            let max = self.param(idx, "p_max");
            if has_rating && p > max {
                self.diag(
                    "PART_OVERPOWER",
                    Severity::Error,
                    &part.id,
                    format!("dissipates {p:.2} W, rated {max:.2} W"),
                );
            }
            if let Some(t) = parts::def(&part.kind).and_then(|d| d.thermal.as_ref()) {
                let ta = self.ambient();
                let tj = ta + p * t.rth_ja;
                if tj > 0.8 * t.tj_max {
                    self.diag(
                        "TEMPERATURE_HIGH",
                        Severity::Warning,
                        &part.id,
                        format!(
                            "junction at {tj:.0} °C, max {:.0} °C ({ta:.0} °C ambient, free air)",
                            t.tj_max
                        ),
                    );
                }
            }
        }
        for b in 0..self.boards.len() {
            let Some(p) = self.own_power(b) else { continue };
            let id = self.project.parts[self.boards[b].part].id.clone();
            let v = s.v[self.pin_node[&format!("{id}.{}", p.pin)]];
            let pin = format!("{id}.{}", p.pin);
            if v < p.v_min {
                let msg = format!(
                    "{v:.2} V on {}, below the {:.1} V the board needs: it browns out",
                    p.pin, p.v_min
                );
                self.diag("BOARD_BROWNOUT", Severity::Error, &pin, msg);
            } else if v > p.v_max {
                let msg = format!("{v:.2} V on {}, max {:.1} V", p.pin, p.v_max);
                self.diag("SUPPLY_OVERVOLTAGE", Severity::Error, &pin, msg);
            }
        }
        // Inputs have no clamp diodes in the model, so a too-high level must be flagged here.
        for b in 0..self.boards.len() {
            let model = self.boards[b].model;
            for pin in 0..model.gpio.len() {
                let driven = matches!(
                    self.boards[b].drives[pin],
                    Drive::Out(_) | Drive::Pwm { .. }
                );
                if model.gpio[pin].is_empty() || driven {
                    continue;
                }
                let name = self.pin_name(b, pin);
                let v = s.v[self.pin_node[&name]];
                if v > model.vcc + 0.3 {
                    self.diag(
                        "PIN_OVERVOLTAGE",
                        Severity::Error,
                        &name,
                        format!(
                            "{v:.2} V on a {:.1} V input (max {:.1} V): add a divider or level shifter",
                            model.vcc,
                            model.vcc + 0.3
                        ),
                    );
                }
            }
        }
    }

    /// §5.4 rules that read how parts are wired: GPIO outputs fighting on one net, a DC motor
    /// switched by a transistor with no flyback diode, a transistor a GPIO drives as a switch
    /// left in its linear region.
    fn check_topology(&mut self, c: &Circuit, tags: &[Tagged], s: &Solution) {
        // GPIO pins driven steady high or low, by node.
        let mut outs: Vec<(Node, bool, String)> = Vec::new();
        for b in 0..self.boards.len() {
            for pin in 0..self.boards[b].model.gpio.len() {
                if let Drive::Out(level) = self.boards[b].drives[pin]
                    && !self.boards[b].model.gpio[pin].is_empty()
                {
                    let name = self.pin_name(b, pin);
                    outs.push((self.pin_node[&name], level, name));
                }
            }
        }
        for (n, (node, level, name)) in outs.iter().enumerate() {
            if let Some((_, _, other)) = outs[..n].iter().find(|(o, l, _)| o == node && l != level)
            {
                let msg = format!("{other} and {name} drive this net to opposite levels");
                self.diag("OUTPUT_CONTENTION", Severity::Error, name, msg);
            }
        }
        // A switch's load side and control node, and the level that turns it on.
        let switches: Vec<(usize, [Node; 2], Node, bool, f64, f64)> = (c.elements.iter())
            .zip(tags)
            .filter(|(_, t)| t.role == Role::Body)
            .filter_map(|(e, t)| match *e {
                Element::Bjt {
                    c: col,
                    b,
                    e: em,
                    pnp,
                    ..
                } => Some((t.part, [col, em], b, !pnp, s.v[col] - s.v[em], s.current(e))),
                Element::Mosfet {
                    d, g, s: src, pmos, ..
                } => Some((t.part, [d, src], g, !pmos, s.v[d] - s.v[src], s.current(e))),
                _ => None,
            })
            .collect();
        // Diode parts by their pins (the element sits behind a series resistance).
        let diodes: Vec<[Node; 2]> = (self.project.parts.iter())
            .filter(|p| matches!(parts::model(&p.kind), "diode" | "zener"))
            .map(|p| ["A", "K"].map(|pin| self.pin_node[&format!("{}.{pin}", p.id)]))
            .collect();
        for (e, t) in c.elements.iter().zip(tags) {
            let ends = match *e {
                Element::Motor { a, b, .. } => [a, b],
                Element::Source { pos, neg, .. } if t.role == Role::Body => [pos, neg],
                _ => continue,
            };
            if parts::model(&self.project.parts[t.part].kind) != "dc_motor" {
                continue;
            }
            let switched = switches
                .iter()
                .any(|(_, load, ..)| load.iter().any(|n| ends.contains(n)));
            let clamped = diodes
                .iter()
                .any(|d| d.contains(&ends[0]) && d.contains(&ends[1]));
            if switched && !clamped {
                let id = self.project.parts[t.part].id.clone();
                let msg = "switched by a transistor with no flyback diode across it: the \
                           turn-off spike can kill the transistor; add a diode, cathode to +"
                    .to_string();
                self.diag("MISSING_FLYBACK", Severity::Warning, &id, msg);
            }
        }
        for (part, _, ctrl, npn, v, i) in switches {
            // Driven as a switch: its base or gate on a GPIO held at the on level, directly
            // or through one resistor.
            let fed = |n: Node| {
                n == ctrl
                    || c.elements.iter().any(|e| {
                        matches!(*e, Element::Resistor { a, b, .. }
                            if (a == ctrl && b == n) || (b == ctrl && a == n))
                    })
            };
            let driven = outs.iter().any(|&(n, level, _)| level == npn && fed(n));
            if driven && i.abs() > 1e-3 && v.abs() > 0.5 {
                let id = self.project.parts[part].id.clone();
                let what = if parts::model(&self.project.parts[part].kind).ends_with("mos") {
                    "raise the gate drive or use a logic-level MOSFET"
                } else {
                    "lower the base resistor"
                };
                let msg = format!(
                    "switch only half on: {:.2} V across it at {:.0} mA ({:.2} W); {what}",
                    v.abs(),
                    i.abs() * 1e3,
                    (v * i).abs()
                );
                self.diag("TRANSISTOR_NOT_SATURATED", Severity::Warning, &id, msg);
            }
        }
    }

    fn diag(&mut self, code: &str, severity: Severity, entity: &str, message: String) {
        if self.seen.insert((code.to_string(), entity.to_string())) {
            self.diagnostics.push(Diagnostic {
                code: code.into(),
                severity,
                entity: entity.into(),
                message,
                t_ms: self.now as f64 / PS_PER_MS as f64,
            });
        }
    }
}

/// A stable MAC per board: Espressif OUI + FNV-1a of the part id.
/// shortcut: two ids could hash alike (1 in 16M); ids are short and few per project.
fn mac_of(id: &str) -> [u8; 6] {
    let h = id.bytes().fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    let [_, a, b, c] = h.to_be_bytes();
    [0x24, 0x0a, 0xc4, a, b, c]
}

fn mac_text(mac: &[u8; 6]) -> String {
    mac.iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// Stimuli must name a part, and serial input a board with a UART 0.
fn check_target(project: &Project, part: &str, action: &Action) -> Result<(), String> {
    let p = project
        .part(part)
        .ok_or_else(|| format!("unknown part `{part}`"))?;
    if let Action::Serial { .. } = action
        && !parts::board(&p.kind).is_some_and(|m| m.uarts.iter().any(|u| u.port == 0))
    {
        return Err(format!("`{part}` has no serial port"));
    }
    Ok(())
}

/// Below 1 µA the average is solver leakage (GMIN), not a load: no life estimate.
const MIN_LIFE_MA: f64 = 1e-3;

/// Battery chemistry (`chem` param): open-circuit voltage as a fraction of the nominal `v` at
/// state of charge 0, 0.1, 0.3, 0.6, 0.9 and 1 (the first point is the cutoff), the Peukert
/// exponent and the hours of discharge the rated capacity is quoted at.
/// Alkaline (1.5 V cell, cut at 0.9 V), Li-ion/LiPo (3.7 V, 3.0–4.2 V), lithium coin (3.0 V,
/// flat until a cliff to 2.0 V).
/// shortcut: one generic curve per chemistry, no temperature or ageing; per-part curves when a
/// cell's datasheet differs enough to matter.
const CHEMS: [([f64; 6], f64, f64); 3] = [
    ([0.6, 0.75, 0.82, 0.88, 0.95, 1.0], 1.3, 20.0),
    ([0.811, 0.92, 0.97, 1.0, 1.08, 1.135], 1.05, 5.0),
    ([0.667, 0.9, 0.95, 0.97, 0.99, 1.0], 1.2, 1000.0),
];
const SOC_POINTS: [f64; 6] = [0.0, 0.1, 0.3, 0.6, 0.9, 1.0];

fn chem(code: f64) -> &'static ([f64; 6], f64, f64) {
    &CHEMS[(code.max(0.0) as usize).min(CHEMS.len() - 1)]
}

/// Open-circuit voltage as a fraction of nominal at state of charge `soc` (clamped to 0..1).
pub(crate) fn ocv_frac(code: f64, soc: f64) -> f64 {
    let (curve, ..) = chem(code);
    let soc = soc.clamp(0.0, 1.0);
    let k = SOC_POINTS
        .iter()
        .rposition(|&p| p <= soc)
        .unwrap_or(0)
        .min(4);
    let t = (soc - SOC_POINTS[k]) / (SOC_POINTS[k + 1] - SOC_POINTS[k]);
    curve[k] + t * (curve[k + 1] - curve[k])
}

/// Hours a battery lasts at `ma` from state of charge `soc` down to its cutoff: the rated
/// capacity, cut by Peukert's law above the current it is rated at (none below: the law
/// would promise more than the cell holds).
pub(crate) fn battery_life_h(code: f64, capacity_mah: f64, soc: f64, ma: f64) -> f64 {
    let (_, k, hours) = *chem(code);
    let rated_ma = capacity_mah / hours;
    let usable = capacity_mah * soc.clamp(0.0, 1.0) * pow(rated_ma / ma, k - 1.0).min(1.0);
    usable / ma
}

/// Ambient temperature when the project sets none (°C).
const AMBIENT_C: f64 = 25.0;

/// `x` rounded to `decimals` places (dividing by an exact power of ten keeps 3.3 as 3.3).
fn round_to(x: f64, decimals: i32) -> f64 {
    let k = libm::pow(10.0, decimals as f64);
    libm::round(x * k) / k
}

/// Shockley parameters reproducing `vf` at `if_ref`.
fn led_model(vf: f64, if_ref: f64, n: f64) -> (f64, f64) {
    (if_ref / exp(vf / (n * VT)), n)
}

/// Union-find over pins: wires and part buses join pins, every board GND pin (else a battery `-`) is ground (node 0).
fn build_nets(project: &Project) -> (BTreeMap<String, Node>, usize) {
    let mut names = vec![];
    let mut index = BTreeMap::new();
    for part in &project.parts {
        for pin in project.def(&part.kind).map_or(&[][..], |d| &d.pins) {
            let pin = &pin.id;
            let name = format!("{}.{pin}", part.id);
            index.insert(name.clone(), names.len());
            names.push(name);
        }
    }
    let mut parent: Vec<usize> = (0..names.len()).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    let union = |p: &mut Vec<usize>, a: usize, b: usize| {
        let (ra, rb) = (find(p, a), find(p, b));
        if ra != rb {
            p[ra.max(rb)] = ra.min(rb);
        }
    };
    for w in &project.wires {
        union(&mut parent, index[&w.a], index[&w.b]);
    }
    for part in &project.parts {
        for bus in project.def(&part.kind).map_or(&[][..], |d| &d.buses) {
            for pair in bus.windows(2) {
                let pin = |p: &String| index[&format!("{}.{p}", part.id)];
                union(&mut parent, pin(&pair[0]), pin(&pair[1]));
            }
        }
    }
    let mut grounds: Vec<usize> = project
        .parts
        .iter()
        .filter(|p| parts::board(&p.kind).is_some())
        .map(|p| index[&format!("{}.GND", p.id)])
        .collect();
    // A user component's ground pins are its reference: script drives are relative to ground.
    for p in &project.parts {
        if let Some(d) = project
            .def(&p.kind)
            .filter(|d| d.model.kind == ModelKind::Script)
        {
            for pin in d
                .pins
                .iter()
                .filter(|q| q.electrical.kind == PinKind::Ground)
            {
                grounds.push(index[&format!("{}.{}", p.id, pin.id)]);
            }
        }
    }
    // Without a board the first battery's negative terminal is the reference: a circuit held
    // only by GMIN is too ill-conditioned for Newton to converge.
    if let (true, Some(bat)) = (
        grounds.is_empty(),
        project
            .parts
            .iter()
            .find(|p| parts::model(&p.kind) == "battery"),
    ) {
        grounds.push(index[&format!("{}.-", bat.id)]);
    }
    for g in grounds.windows(2) {
        union(&mut parent, g[0], g[1]);
    }
    let ground_root = grounds.first().map(|&g| find(&mut parent, g));
    let mut root_node = BTreeMap::new();
    let mut next = 1;
    let mut out = BTreeMap::new();
    for (i, name) in names.iter().enumerate() {
        let r = find(&mut parent, i);
        let n = if Some(r) == ground_root {
            0
        } else {
            *root_node.entry(r).or_insert_with(|| {
                next += 1;
                next - 1
            })
        };
        out.insert(name.clone(), n);
    }
    (out, next)
}

/// True if no resistive/source path connects `node` to ground (junctions and gates count as open).
fn is_floating(c: &Circuit, node: Node) -> bool {
    let mut parent: Vec<usize> = (0..c.nodes.max(1)).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    for e in &c.elements {
        let (a, b) = match *e {
            Element::Resistor { a, b, .. }
            | Element::Motor { a, b, .. }
            | Element::Load { a, b, .. } => (a, b),
            Element::Source { pos, neg, .. } | Element::Supply { pos, neg, .. } => (pos, neg),
            Element::Diode { .. } | Element::Bjt { .. } | Element::Mosfet { .. } => continue,
        };
        let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
        parent[ra] = rb;
    }
    find(&mut parent, node) != find(&mut parent, 0)
}

/// What an I2C chip sees as its live params: overrides, else project params, plus the
/// virtual time in seconds as `now_s`.
fn chip_live(
    ov: &BTreeMap<(usize, String), f64>,
    project: &Project,
    part: usize,
    key: &str,
    t: SimTime,
) -> f64 {
    if key == "now_s" {
        return t as f64 / (PS_PER_MS as f64 * 1000.0);
    }
    ov.get(&(part, key.to_string()))
        .copied()
        .unwrap_or_else(|| project.param(&project.parts[part], key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inject_closes_switch_at_current_time() {
        let project = Project::from_json(r#"{"format":1,"name":"t","parts":[
            {"id":"uno","kind":"uno"},{"id":"b","kind":"button"},{"id":"l","kind":"led"},{"id":"r","kind":"resistor"}],
            "wires":[{"id":"1","a":"uno.5V","b":"b.1"},{"id":"2","a":"b.2","b":"r.1"},
                     {"id":"3","a":"r.2","b":"l.A"},{"id":"4","a":"l.K","b":"uno.GND"}]}"#).unwrap();
        let mut sim = Simulator::new(project, &BTreeMap::new(), vec![]).unwrap();
        sim.run_until(10 * PS_PER_MS);
        assert_eq!(sim.report().leds_ma["l"], 0.0);
        sim.inject("b", Action::Press).unwrap();
        let ma = sim.report().leds_ma["l"];
        assert!((10.0..15.0).contains(&ma), "{ma}");
        assert_eq!(sim.report().leds_ma["uno.L"], 0.0);
        assert!(sim.inject("nope", Action::Press).is_err());
    }

    #[test]
    fn led_color_comes_from_part_data() {
        let ma = |led: &str| {
            let project = Project::from_json(&format!(
                r#"{{"format":1,"name":"t","parts":[{{"id":"esp","kind":"core/esp32-devkit-30"}},
                {{"id":"r","kind":"core/resistor-0w25"}},{{"id":"l","kind":"{led}"}}],
                "wires":[{{"id":"1","a":"esp.VIN","b":"r.1"}},{{"id":"2","a":"r.2","b":"l.A"}},
                         {{"id":"3","a":"l.K","b":"esp.GND"}}]}}"#
            ))
            .unwrap();
            let mut sim = Simulator::new(project, &BTreeMap::new(), vec![]).unwrap();
            sim.report().leds_ma["l"]
        };
        // Same 220 Ω from 5 V: the InGaN blue LED (Vf 3.1 V) draws less than the red one (2.0 V).
        let (red, blue) = (ma("led"), ma("core/led-5mm-blue"));
        assert!(red > 12.0 && blue < 9.0, "red {red} blue {blue}");
    }

    /// Builds a simulator from `id=kind` parts and `a-b` wires.
    fn bench(parts: &[(&str, &str)], wires: &[(&str, &str)]) -> Simulator {
        let parts: Vec<_> = parts
            .iter()
            .map(|(id, kind)| serde_json::json!({"id": id, "kind": kind}))
            .collect();
        let wires: Vec<_> = wires
            .iter()
            .enumerate()
            .map(|(i, (a, b))| serde_json::json!({"id": i.to_string(), "a": a, "b": b}))
            .collect();
        let json = serde_json::json!({"format": 1, "name": "t", "parts": parts, "wires": wires});
        Simulator::new(
            Project::from_json(&json.to_string()).unwrap(),
            &BTreeMap::new(),
            vec![],
        )
        .unwrap()
    }

    fn volts(sim: &mut Simulator, pin: &str) -> f64 {
        sim.ensure_solved();
        sim.solved.as_ref().unwrap().on.v[sim.pin_node[pin]]
    }

    fn codes(sim: &mut Simulator) -> Vec<String> {
        sim.report()
            .diagnostics
            .into_iter()
            .map(|d| d.code)
            .collect()
    }

    #[test]
    fn meter_text_keeps_four_digits_across_a_decade() {
        assert_eq!(meter_text(9.99996, "V"), "10.00 V");
        assert_eq!(meter_text(0.99999, "A"), "1.000 A");
        assert_eq!(meter_text(0.0012345, "A"), "1.235 mA");
        assert_eq!(meter_text(0.0, "V"), "0.000 V");
    }

    #[test]
    fn bench_psu_regulates_voltage_then_limits_current_live() {
        // 5 V / 1 A default into 10 Ω: CV, 0.5 A.
        let mut sim = bench(
            &[("ps", "core/psu-bench-30v10a"), ("r", "resistor")],
            &[("ps.+", "r.1"), ("r.2", "ps.-")],
        );
        sim.inject(
            "r",
            Action::Set {
                key: "ohms".into(),
                value: 10.0,
            },
        )
        .unwrap();
        sim.inject(
            "r",
            Action::Set {
                key: "watts".into(),
                value: 1e3,
            },
        )
        .unwrap();
        assert!((volts(&mut sim, "ps.+") - volts(&mut sim, "ps.-") - 5.0).abs() < 1e-3);
        assert!(!codes(&mut sim).contains(&"PSU_CURRENT_LIMIT".to_string()));
        // The panel shows the output, not the set-points.
        let shown = sim.report().displays.get("ps").cloned();
        assert!(
            matches!(&shown, Some(Display::Text { rows, .. }) if rows[0] == "5.000 V" && rows[1] == "500.0 mA"),
            "{shown:?}"
        );
        // 24 V would push 2.4 A: limited to 1 A, so 10 V across the load.
        sim.inject(
            "ps",
            Action::Set {
                key: "v".into(),
                value: 24.0,
            },
        )
        .unwrap();
        assert!((volts(&mut sim, "ps.+") - volts(&mut sim, "ps.-") - 10.0).abs() < 1e-3);
        assert!(codes(&mut sim).contains(&"PSU_CURRENT_LIMIT".to_string()));
        let shown = sim.report().displays.get("ps").cloned();
        assert!(
            matches!(&shown, Some(Display::Text { rows, .. }) if rows[0] == "10.00 V" && rows[1] == "1.000 A"),
            "{shown:?}"
        );
        // Set-points above the rating are capped: 99 V → 30 V, 50 A → 10 A, so CV at 3 A.
        sim.inject(
            "ps",
            Action::Set {
                key: "v".into(),
                value: 99.0,
            },
        )
        .unwrap();
        sim.inject(
            "ps",
            Action::Set {
                key: "i_lim".into(),
                value: 50.0,
            },
        )
        .unwrap();
        assert!((volts(&mut sim, "ps.+") - volts(&mut sim, "ps.-") - 30.0).abs() < 1e-2);
    }

    #[test]
    fn npn_switches_an_led() {
        let mut sim = bench(
            &[
                ("uno", "uno"),
                ("rb", "resistor"),
                ("rc", "resistor"),
                ("l", "led"),
                ("q", "core/npn-2n3904"),
            ],
            &[
                ("uno.5V", "rb.1"),
                ("rb.2", "q.B"),
                ("uno.5V", "rc.1"),
                ("rc.2", "l.A"),
                ("l.K", "q.C"),
                ("q.E", "uno.GND"),
            ],
        );
        let ma = sim.report().leds_ma["l"];
        assert!((11.0..14.0).contains(&ma), "{ma}");
        assert!(volts(&mut sim, "q.C") < 0.2, "saturated");
        sim.inject(
            "rb",
            Action::Set {
                key: "ohms".into(),
                value: 1e9,
            },
        )
        .unwrap();
        assert!(sim.report().leds_ma["l"] < 0.01, "base open: off");
    }

    #[test]
    fn outputs_fighting_a_bare_motor_switch_and_a_half_on_transistor_are_flagged() {
        let has = |sim: &mut Simulator, code: &str| codes(sim).iter().any(|c| c == code);
        // Two GPIOs tied together: fine while they agree, contention once they differ.
        let mut sim = bench(&[("uno", "uno")], &[("uno.D2", "uno.D3")]);
        sim.set_drive(0, 2, Drive::Out(true));
        sim.set_drive(0, 3, Drive::Out(true));
        assert!(!has(&mut sim, "OUTPUT_CONTENTION"));
        sim.set_drive(0, 3, Drive::Out(false));
        assert!(has(&mut sim, "OUTPUT_CONTENTION"));

        // A motor switched low-side by an NPN from D9: a flyback diode across it is wanted.
        for diode in [false, true] {
            let mut parts = vec![
                ("uno", "uno"),
                ("rb", "resistor"),
                ("q", "core/npn-bd139"),
                ("m", "core/dc-gear-motor-tt"),
            ];
            let mut wires = vec![
                ("uno.D9", "rb.1"),
                ("rb.2", "q.B"),
                ("uno.5V", "m.1"),
                ("m.2", "q.C"),
                ("q.E", "uno.GND"),
            ];
            if diode {
                parts.push(("d", "core/diode-1n4007"));
                wires.extend([("d.A", "m.2"), ("d.K", "m.1")]);
            }
            let mut sim = bench(&parts, &wires);
            assert_eq!(has(&mut sim, "MISSING_FLYBACK"), !diode, "diode {diode}");
        }

        // An LED switched by an NPN from D9: 220 Ω of base drive saturates it, 100 kΩ does not.
        for (ohms, half) in [(220.0, false), (100e3, true)] {
            let mut sim = bench(
                &[
                    ("uno", "uno"),
                    ("rb", "resistor"),
                    ("rc", "resistor"),
                    ("l", "led"),
                    ("q", "core/npn-2n3904"),
                ],
                &[
                    ("uno.D9", "rb.1"),
                    ("rb.2", "q.B"),
                    ("uno.5V", "rc.1"),
                    ("rc.2", "l.A"),
                    ("l.K", "q.C"),
                    ("q.E", "uno.GND"),
                ],
            );
            let set = Action::Set {
                key: "ohms".into(),
                value: ohms,
            };
            sim.inject("rb", set).unwrap();
            sim.set_drive(0, 9, Drive::Out(true));
            assert_eq!(has(&mut sim, "TRANSISTOR_NOT_SATURATED"), half, "{ohms} Ω");
        }
    }

    #[test]
    fn standard_mosfet_on_a_logic_gate_overheats_logic_level_does_not() {
        for (kind, hot) in [("core/nmos-irf520", true), ("core/nmos-irlz44n", false)] {
            let mut sim = bench(
                &[
                    ("uno", "uno"),
                    ("bat", "core/battery-9v"),
                    ("load", "core/resistor-1w"),
                    ("m", kind),
                ],
                &[
                    ("bat.+", "load.1"),
                    ("load.2", "m.D"),
                    ("m.S", "uno.GND"),
                    ("bat.-", "uno.GND"),
                    ("uno.5V", "m.G"),
                ],
            );
            sim.inject(
                "load",
                Action::Set {
                    key: "ohms".into(),
                    value: 4.7,
                },
            )
            .unwrap();
            let c = codes(&mut sim);
            assert_eq!(
                c.contains(&"PART_OVERPOWER".to_string()),
                hot,
                "{kind}: {c:?}"
            );
            assert_eq!(
                c.contains(&"TEMPERATURE_HIGH".to_string()),
                hot,
                "{kind}: {c:?}"
            );
            let tj = sim
                .report()
                .op
                .parts
                .iter()
                .find(|p| p.id == "m")
                .unwrap()
                .tj_c
                .unwrap();
            assert_eq!(tj > 140.0, hot, "{kind}: Tj {tj}");
        }
    }

    #[test]
    fn open_battery_loop_isolated_from_board_ground_converges() {
        // An open relay contact: bat.+ dangles, bat.- is not tied to the board's GND.
        let mut sim = bench(
            &[
                ("uno", "uno"),
                ("bat", "core/battery-9v"),
                ("rl", "resistor"),
                ("lamp", "core/led-5mm-white"),
            ],
            &[("rl.2", "lamp.A"), ("lamp.K", "bat.-")],
        );
        sim.inject(
            "rl",
            Action::Set {
                key: "ohms".into(),
                value: 330.0,
            },
        )
        .unwrap();
        assert_eq!(codes(&mut sim), Vec::<String>::new());
        assert_eq!(sim.report().leds_ma["lamp"], 0.0);
    }

    #[test]
    fn zener_regulates_and_battery_needs_no_board() {
        let mut sim = bench(
            &[
                ("bat", "core/battery-9v"),
                ("r", "resistor"),
                ("z", "core/zener-5v1-0w5"),
            ],
            &[("bat.+", "r.1"), ("r.2", "z.K"), ("z.A", "bat.-")],
        );
        sim.inject(
            "r",
            Action::Set {
                key: "ohms".into(),
                value: 470.0,
            },
        )
        .unwrap();
        let v = volts(&mut sim, "z.K") - volts(&mut sim, "z.A");
        assert!((5.0..5.35).contains(&v), "{v}");
        assert!(codes(&mut sim).is_empty());
        // A 1N4148 straight across 9 V conducts far beyond its rating.
        let mut sim = bench(
            &[("bat", "core/battery-9v"), ("d", "core/diode-1n4148")],
            &[("bat.+", "d.A"), ("d.K", "bat.-")],
        );
        assert!(codes(&mut sim).contains(&"DIODE_OVERCURRENT".to_string()));
        let mut sim = bench(
            &[("bat", "core/battery-cr2032"), ("l", "led")],
            &[("bat.+", "l.A"), ("l.K", "bat.-")],
        );
        sim.run_until(400 * PS_PER_MS);
        assert!(!codes(&mut sim).contains(&"BATTERY_OVERCURRENT".to_string()));
        sim.run_until(600 * PS_PER_MS);
        assert!(codes(&mut sim).contains(&"BATTERY_OVERCURRENT".to_string()));
    }

    #[test]
    fn spdt_and_sensors_follow_live_values() {
        let mut sim = bench(
            &[
                ("uno", "uno"),
                ("sw", "core/switch-slide-spdt"),
                ("r1", "resistor"),
                ("r2", "resistor"),
                ("l1", "led"),
                ("l2", "led"),
                ("ldr", "core/ldr-5528"),
                ("rd", "resistor"),
            ],
            &[
                ("uno.5V", "sw.C"),
                ("sw.1", "r1.1"),
                ("r1.2", "l1.A"),
                ("sw.2", "r2.1"),
                ("r2.2", "l2.A"),
                ("l1.K", "uno.GND"),
                ("l2.K", "uno.GND"),
                ("uno.5V", "ldr.1"),
                ("ldr.2", "rd.1"),
                ("rd.2", "uno.GND"),
            ],
        );
        let leds = |sim: &mut Simulator| {
            let r = sim.report().leds_ma;
            (r["l1"] > 5.0, r["l2"] > 5.0)
        };
        assert_eq!(leds(&mut sim), (true, false));
        sim.inject(
            "sw",
            Action::Set {
                key: "on".into(),
                value: 1.0,
            },
        )
        .unwrap();
        assert_eq!(leds(&mut sim), (false, true));
        sim.inject(
            "rd",
            Action::Set {
                key: "ohms".into(),
                value: 10_000.0,
            },
        )
        .unwrap();
        let bright = volts(&mut sim, "rd.1");
        sim.inject(
            "ldr",
            Action::Set {
                key: "lux".into(),
                value: 1.0,
            },
        )
        .unwrap();
        let dark = volts(&mut sim, "rd.1");
        assert!(bright > 2.5 && dark < 1.0, "bright {bright} dark {dark}");
    }

    fn set(sim: &mut Simulator, part: &str, key: &str, value: f64) {
        sim.inject(
            part,
            Action::Set {
                key: key.into(),
                value,
            },
        )
        .unwrap();
    }

    fn supply(sim: &mut Simulator, id: &str) -> Supply {
        sim.report()
            .supplies
            .into_iter()
            .find(|s| s.id == id)
            .unwrap()
    }

    #[test]
    fn battery_life_matches_hand_calculation() {
        let within = |got: f64, hand: f64| (got / hand - 1.0).abs() < 0.10;
        // 9 V (r_int 1.7 Ω) into 1 kΩ: 8.985 mA → 550 mAh / 8.985 mA = 61.2 h.
        let mut sim = bench(
            &[("bat", "core/battery-9v"), ("r", "resistor")],
            &[("bat.+", "r.1"), ("r.2", "bat.-")],
        );
        set(&mut sim, "r", "ohms", 1000.0);
        sim.run_until(1000 * PS_PER_MS);
        let b = supply(&mut sim, "bat");
        assert!(
            within(b.life_h.unwrap(), 550.0 / (9.0 / 1001.7 * 1e3)),
            "{b:?}"
        );
        assert!(within(b.charge_mah.unwrap(), 8.985 / 3600.0), "{b:?}");
        // 2×AA, 100 Ω and a red LED at its nominal 2.0 V: (3 − 2) / 105.3 Ω = 9.50 mA → 263 h.
        let mut sim = bench(
            &[
                ("bat", "core/battery-2xaa"),
                ("r", "resistor"),
                ("l", "led"),
            ],
            &[("bat.+", "r.1"), ("r.2", "l.A"), ("l.K", "bat.-")],
        );
        set(&mut sim, "r", "ohms", 100.0);
        sim.run_until(1000 * PS_PER_MS);
        let life = supply(&mut sim, "bat").life_h.unwrap();
        assert!(within(life, 2500.0 / 9.497), "{life} h");
        // 4×AA into 1 kΩ through a switch closed for half the time: average 3.0 mA → 834 h.
        let mut sim = bench(
            &[
                ("bat", "core/battery-4xaa"),
                ("r", "resistor"),
                ("sw", "core/switch-toggle-spst"),
            ],
            &[("bat.+", "sw.1"), ("sw.2", "r.1"), ("r.2", "bat.-")],
        );
        set(&mut sim, "r", "ohms", 1000.0);
        set(&mut sim, "sw", "on", 1.0);
        sim.run_until(1000 * PS_PER_MS);
        set(&mut sim, "sw", "on", 0.0);
        sim.run_until(2000 * PS_PER_MS);
        let b = supply(&mut sim, "bat");
        assert_eq!(b.i_ma, 0.0);
        assert!(within(b.avg_ma.unwrap(), 6.0 / 1000.6 * 1e3 / 2.0), "{b:?}");
        assert!(within(b.life_h.unwrap(), 2500.0 / 2.998), "{b:?}");
        // No load: only solver leakage flows, so there is no life to estimate.
        let mut sim = bench(&[("bat", "core/battery-aa")], &[]);
        sim.run_until(1000 * PS_PER_MS);
        assert_eq!(supply(&mut sim, "bat").life_h, None);
    }

    #[test]
    fn battery_voltage_follows_charge_and_heavy_loads_cost_capacity() {
        let within = |got: f64, hand: f64| (got / hand - 1.0).abs() < 0.10;
        // An 18650 (Li-ion, 3.7 V nominal) reads 4.2 V full, 3.7 V at 60 %, 3.0 V empty.
        assert!((3.7 * ocv_frac(1.0, 1.0) - 4.2).abs() < 0.01);
        assert!((3.7 * ocv_frac(1.0, 0.6) - 3.7).abs() < 1e-9);
        assert!((3.7 * ocv_frac(1.0, 0.0) - 3.0).abs() < 0.01);
        // AA into 3 Ω: ~455 mA, past the 125 mA (C/20) it is rated at, so Peukert (k 1.3)
        // leaves 2500·(125/455)^0.3 = 1696 mAh → 3.7 h, not the naive 5.5 h.
        let mut sim = bench(
            &[("bat", "core/battery-aa"), ("r", "resistor")],
            &[("bat.+", "r.1"), ("r.2", "bat.-")],
        );
        set(&mut sim, "r", "ohms", 3.0);
        sim.run_until(1000 * PS_PER_MS);
        let b = supply(&mut sim, "bat");
        let ma = b.avg_ma.unwrap();
        let hand = 2500.0 * (125.0 / ma).powf(0.3) / ma;
        assert!(within(b.life_h.unwrap(), hand) && hand < 4.0, "{b:?}");
        // Half charged: half the life, and the terminal voltage sags with the curve.
        set(&mut sim, "bat", "soc", 0.5);
        sim.run_until(2000 * PS_PER_MS);
        let half = supply(&mut sim, "bat");
        assert!(half.v < b.v, "{half:?} vs {b:?}");
        assert!(!codes(&mut sim).contains(&"BATTERY_LOW".to_string()));
        // Nearly flat under the same load: below the 0.9 V cutoff at its terminals.
        set(&mut sim, "bat", "soc", 0.02);
        assert!(codes(&mut sim).contains(&"BATTERY_LOW".to_string()));
    }

    #[test]
    fn a_board_off_usb_draws_its_own_and_its_rails_current_from_its_input() {
        let bat_ma = |sim: &mut Simulator| supply(sim, "bat").i_ma;
        // An Uno on 3×AA through its 5 V pin draws its 46 mA from the battery.
        let mut sim = bench(
            &[("uno", "uno"), ("bat", "core/battery-3xaa")],
            &[("bat.+", "uno.5V"), ("bat.-", "uno.GND")],
        );
        set(&mut sim, "uno", "usb", 0.0);
        let ma = bat_ma(&mut sim);
        assert!((45.0..47.0).contains(&ma), "{ma}");
        assert!(codes(&mut sim).is_empty(), "{:?}", codes(&mut sim));
        // 4×AA is too much for the 5 V pin.
        let mut sim = bench(
            &[("uno", "uno"), ("bat", "core/battery-4xaa")],
            &[("bat.+", "uno.5V"), ("bat.-", "uno.GND")],
        );
        set(&mut sim, "uno", "usb", 0.0);
        assert_eq!(codes(&mut sim), ["SUPPLY_OVERVOLTAGE"]);
        // An ESP32 on a 2S LiPo through VIN: 50 mA, plus an LED its 3V3 rail lights.
        let mut sim = bench(
            &[
                ("esp", "core/esp32-devkit-30"),
                ("bat", "core/battery-lipo-2s"),
                ("r", "resistor"),
                ("l", "led"),
            ],
            &[
                ("bat.+", "esp.VIN"),
                ("bat.-", "esp.GND"),
                ("esp.3V3", "r.1"),
                ("r.2", "l.A"),
                ("l.K", "esp.GND"),
            ],
        );
        set(&mut sim, "esp", "usb", 0.0);
        let led = sim.report().leds_ma["l"];
        let ma = bat_ma(&mut sim);
        assert!(led > 4.0 && (ma - 50.0 - led).abs() < 0.1, "{ma} {led}");
        // Flat (6.0 V) a 2S pack is past its cutoff but still clears the regulator; one cell
        // (≤ 4.2 V) never does.
        set(&mut sim, "bat", "soc", 0.0);
        assert_eq!(codes(&mut sim), ["BATTERY_LOW"]);
        let mut sim = bench(
            &[
                ("esp", "core/esp32-devkit-30"),
                ("bat", "core/battery-lipo-1s"),
            ],
            &[("bat.+", "esp.VIN"), ("bat.-", "esp.GND")],
        );
        set(&mut sim, "esp", "usb", 0.0);
        assert_eq!(codes(&mut sim), ["BOARD_BROWNOUT"]);
    }

    #[test]
    fn gpio_currents_add_up_against_the_mcu_limit() {
        // 5 V through 25 Ω + 220 Ω: ~20 mA per pin; twelve pins exceed the 200 mA VCC pin.
        for (n, over) in [(6, false), (12, true)] {
            let ids: Vec<String> = (0..n).map(|k| format!("r{k}")).collect();
            let pins: Vec<String> = (0..n).map(|k| format!("uno.D{}", k + 2)).collect();
            let ends: Vec<String> = ids.iter().map(|r| format!("{r}.1")).collect();
            let gnds: Vec<String> = ids.iter().map(|r| format!("{r}.2")).collect();
            let parts: Vec<(&str, &str)> = std::iter::once(("uno", "uno"))
                .chain(ids.iter().map(|r| (r.as_str(), "resistor")))
                .collect();
            let wires: Vec<(&str, &str)> = (0..n)
                .flat_map(|k| {
                    [
                        (pins[k].as_str(), ends[k].as_str()),
                        (gnds[k].as_str(), "uno.GND"),
                    ]
                })
                .collect();
            let mut sim = bench(&parts, &wires);
            for k in 0..n {
                sim.set_drive(0, k as u8 + 2, Drive::Out(true));
            }
            let c = codes(&mut sim);
            assert_eq!(
                c.contains(&"MCU_OVERCURRENT".to_string()),
                over,
                "{n}: {c:?}"
            );
            assert!(!c.contains(&"PIN_OVERCURRENT".to_string()), "{c:?}");
        }
    }

    #[test]
    fn actuators_follow_their_signals_and_stall() {
        let mut sim = bench(
            &[
                ("uno", "uno"),
                ("drv", "core/l298n-module"),
                ("m", "core/dc-gear-motor-tt"),
                ("bat", "core/battery-4xaa"),
                ("s", "core/servo-sg90"),
                ("bz", "core/buzzer-passive"),
            ],
            &[
                ("bat.+", "drv.VS"),
                ("bat.-", "drv.GND"),
                ("drv.GND", "uno.GND"),
                ("uno.D7", "drv.IN1"),
                ("uno.D8", "drv.IN2"),
                ("drv.OUT1", "m.1"),
                ("drv.OUT2", "m.2"),
                ("s.VCC", "uno.5V"),
                ("s.GND", "uno.GND"),
                ("s.SIG", "uno.D9"),
                ("bz.+", "uno.D3"),
                ("bz.-", "uno.GND"),
            ],
        );
        let act = |sim: &mut Simulator, id: &str| sim.report().actuators[id].clone();
        // Inputs low: the bridge brakes (both outputs to GND), the motor stands.
        assert_eq!(act(&mut sim, "m"), Actuator::Motor { rpm: 0.0 });
        sim.set_drive(0, 7, Drive::Out(true));
        sim.set_drive(0, 8, Drive::Out(false));
        let Actuator::Motor { rpm } = act(&mut sim, "m") else {
            panic!()
        };
        assert!(
            (100.0..200.0).contains(&rpm),
            "{rpm} rpm at the 1:48 output"
        );
        sim.set_drive(0, 7, Drive::Out(false));
        sim.set_drive(0, 8, Drive::Out(true));
        let Actuator::Motor { rpm: back } = act(&mut sim, "m") else {
            panic!()
        };
        assert!((back + rpm).abs() < 1.0, "reverse: {back} rpm");
        // Half-duty PWM on IN2 halves the average speed (two-state solve).
        sim.set_drive(
            0,
            8,
            Drive::Pwm {
                high_ns: 1_000_000,
                period_ns: 2_000_000,
            },
        );
        let Actuator::Motor { rpm: half } = act(&mut sim, "m") else {
            panic!()
        };
        assert!((half - back / 2.0).abs() < 1.0, "{half} vs {back}");

        // Servo: 1472 µs every 20 ms → 90°, reached after 150 ms at 600 °/s.
        sim.set_drive(
            0,
            9,
            Drive::Pwm {
                high_ns: 1_472_000,
                period_ns: 20_000_000,
            },
        );
        sim.now = 100 * PS_PER_MS;
        assert_eq!(act(&mut sim, "s"), Actuator::Servo { angle_deg: 60.0 });
        sim.now = 300 * PS_PER_MS;
        assert_eq!(act(&mut sim, "s"), Actuator::Servo { angle_deg: 90.0 });
        // Pulses made by toggling the pin (accurate-mode Servo library) work the same way.
        for k in 0..3 {
            sim.now = (300 + 20 * k) * PS_PER_MS;
            sim.set_drive(0, 9, Drive::Out(true));
            sim.now += 544 * PS_PER_US;
            sim.set_drive(0, 9, Drive::Out(false));
        }
        sim.now = 600 * PS_PER_MS;
        assert_eq!(act(&mut sim, "s"), Actuator::Servo { angle_deg: 0.0 });

        // Buzzer: 440 Hz square wave, then silence.
        sim.set_drive(
            0,
            3,
            Drive::Pwm {
                high_ns: 1_136_364,
                period_ns: 2_272_727,
            },
        );
        assert_eq!(act(&mut sim, "bz"), Actuator::Tone { hz: 440.0 });
        sim.set_drive(0, 3, Drive::Out(false));
        assert_eq!(act(&mut sim, "bz"), Actuator::Tone { hz: 0.0 });
        assert!(codes(&mut sim).is_empty(), "{:?}", codes(&mut sim));

        let set = |sim: &mut Simulator, part: &str, key: &str, value: f64| {
            sim.inject(
                part,
                Action::Set {
                    key: key.into(),
                    value,
                },
            )
            .unwrap();
        };
        set(&mut sim, "m", "load_nm", 1.0);
        set(&mut sim, "s", "load_nm", 0.5);
        set(&mut sim, "drv", "i_max", 0.5);
        sim.set_drive(0, 8, Drive::Out(true));
        let c = codes(&mut sim);
        for code in ["MOTOR_STALLED", "SERVO_STALLED", "DRIVER_OVERCURRENT"] {
            assert!(c.contains(&code.to_string()), "{code} in {c:?}");
        }
    }

    #[test]
    fn i2c_bus_wiring_mistakes_are_diagnosed() {
        let mut sim = bench(
            &[
                ("uno", "uno"),
                ("lcd", "core/lcd1602-i2c"),
                ("oled", "core/oled-ssd1306-128x64-i2c"),
                ("t1", "core/lm75a-i2c"),
                ("t2", "core/lm75a-i2c"),
            ],
            &[
                ("lcd.VCC", "uno.5V"),
                ("lcd.GND", "uno.GND"),
                ("lcd.SDA", "uno.A4"),
                ("lcd.SCL", "uno.A5"),
                ("oled.VCC", "uno.5V"),
                ("oled.GND", "uno.GND"),
                ("oled.SDA", "uno.A5"),
                ("oled.SCL", "uno.A4"),
                ("t1.GND", "uno.GND"),
                ("t1.SDA", "uno.A4"),
                ("t1.SCL", "uno.A5"),
                ("t2.VCC", "uno.5V"),
                ("t2.GND", "uno.GND"),
                ("t2.SDA", "uno.A4"),
                ("t2.SCL", "uno.A5"),
            ],
        );
        let bus = (sim.boards[0].nodes[18], sim.boards[0].nodes[19]);
        assert!(sim.i2c_start(0, 0, bus, 0x27, false), "LCD on A4/A5");
        assert!(
            !sim.i2c_start(0, 0, bus, 0x3c, false),
            "OLED on swapped lines"
        );
        assert!(
            sim.i2c_start(0, 0, bus, 0x48, false),
            "t2 answers; t1 is unpowered"
        );
        assert_eq!(sim.boards[0].i2c.len(), 1);
        let c = codes(&mut sim);
        for code in [
            "I2C_SDA_SCL_SWAPPED",
            "I2C_DEVICE_UNPOWERED",
            "I2C_ADDRESS_CONFLICT",
        ] {
            assert!(c.contains(&code.to_string()), "{code}: {c:?}");
        }
        let mut sim = bench(
            &[
                ("bat", "core/battery-9v"),
                ("oled", "core/oled-ssd1306-128x64-i2c"),
            ],
            &[("bat.+", "oled.VCC"), ("bat.-", "oled.GND")],
        );
        assert_eq!(codes(&mut sim), ["SUPPLY_OVERVOLTAGE"]);
    }

    #[test]
    fn junction_temperature_follows_the_project_ambient() {
        let tj = |ambient: Option<f64>| {
            let mut p = bench(
                &[
                    ("uno", "uno"),
                    ("r", "resistor"),
                    ("d", "core/diode-1n5819"),
                ],
                &[("uno.5V", "r.1"), ("r.2", "d.A"), ("d.K", "uno.GND")],
            )
            .project;
            p.ambient_c = ambient;
            let mut sim = Simulator::new(p, &BTreeMap::new(), vec![]).unwrap();
            let r = sim.report();
            let tj =
                r.op.parts
                    .iter()
                    .find(|p| p.id == "d")
                    .unwrap()
                    .tj_c
                    .unwrap();
            let hot = r.diagnostics.iter().find(|d| d.code == "TEMPERATURE_HIGH");
            (tj, hot.map(|d| d.message.clone()))
        };
        let (cool, none) = tj(None);
        let (hot, warn) = tj(Some(105.0));
        assert!(
            (hot - cool - 80.0).abs() < 0.11 && none.is_none(),
            "{cool} {hot}"
        );
        assert!(warn.unwrap().contains("105 °C ambient"));
    }

    #[test]
    fn multimeter_reads_volts_across_and_amps_in_series() {
        // 5 V → r1 → meter m1 A→COM (in series) → r2 → GND; m2 V–COM across r2.
        let project = Project::from_json(
            r#"{"format":1,"name":"t","parts":[{"id":"uno","kind":"uno"},
            {"id":"r1","kind":"resistor","params":{"ohms":1000}},{"id":"r2","kind":"resistor","params":{"ohms":1000}},
            {"id":"m1","kind":"core/multimeter","params":{"mode":1}},{"id":"m2","kind":"core/multimeter"}],
            "wires":[{"id":"1","a":"uno.5V","b":"r1.1"},{"id":"2","a":"r1.2","b":"m1.A"},{"id":"3","a":"m1.COM","b":"r2.1"},
                     {"id":"4","a":"r2.2","b":"uno.GND"},{"id":"5","a":"m2.V","b":"r2.1"},{"id":"6","a":"m2.COM","b":"uno.GND"}]}"#,
        )
        .unwrap();
        let mut sim = Simulator::new(project, &BTreeMap::new(), vec![]).unwrap();
        let text = |sim: &mut Simulator, id: &str| match &sim.report().displays[id] {
            Display::Text { rows, .. } => rows[0].clone(),
            d => panic!("{d:?}"),
        };
        // 5 V over 2000.1 Ω (the shunt adds 0.1 Ω); the 10 MΩ input barely loads r2.
        assert_eq!(text(&mut sim, "m1"), "2.500 mA");
        assert_eq!(text(&mut sim, "m2"), "2.500 V");
        let set = Action::Set {
            key: "mode".into(),
            value: 1.0,
        };
        sim.inject("m2", set).unwrap();
        assert_eq!(text(&mut sim, "m2"), "0.000 A", "nothing on its A jack");
        assert_eq!(meter_text(-0.01234, "A"), "-12.34 mA");
        assert_eq!(meter_text(123.45, "V"), "123.5 V");
        assert_eq!(meter_text(4.2e-6, "A"), "4.200 µA");
    }

    #[test]
    fn breadboard_strips_and_rails_join_seated_pins() {
        // 5 V → top + rail → r1 (a1 … a5) → LED (e5 → e6) → column 6 → GND: only buses join them.
        let project = Project::from_json(
            r#"{"format":1,"name":"t","parts":[{"id":"uno","kind":"uno"},{"id":"bb","kind":"core/breadboard-half"},
            {"id":"r1","kind":"resistor","params":{"ohms":220}},{"id":"l1","kind":"led"}],
            "wires":[{"id":"1","a":"uno.5V","b":"bb.tp1"},{"id":"2","a":"bb.tp3","b":"bb.b1","color":"red"},
                     {"id":"c1","a":"r1.1","b":"bb.a1","contact":true},{"id":"c2","a":"r1.2","b":"bb.a5","contact":true},
                     {"id":"c3","a":"l1.A","b":"bb.e5","contact":true},{"id":"c4","a":"l1.K","b":"bb.e6","contact":true},
                     {"id":"3","a":"bb.c6","b":"uno.GND"}]}"#,
        )
        .unwrap();
        let mut sim = Simulator::new(project, &BTreeMap::new(), vec![]).unwrap();
        let r = sim.report();
        assert!(
            r.leds_ma["l1"] > 10.0,
            "LED lit through the breadboard: {r:?}"
        );
        assert!(
            r.diagnostics.iter().all(|d| !d.entity.starts_with("bb")),
            "{:?}",
            r.diagnostics
        );
    }

    #[test]
    fn operating_point_probes_and_rail_budget() {
        let project = Project::from_json(
            r#"{"format":1,"name":"t","parts":[{"id":"uno","kind":"uno"},
            {"id":"r1","kind":"resistor","params":{"ohms":1000}},{"id":"r2","kind":"resistor","params":{"ohms":1000}},
            {"id":"load","kind":"core/resistor-1w","params":{"ohms":10}}],
            "wires":[{"id":"1","a":"uno.5V","b":"r1.1"},{"id":"2","a":"r1.2","b":"r2.1"},{"id":"3","a":"r2.2","b":"uno.GND"},
                     {"id":"4","a":"uno.3V3","b":"load.1"},{"id":"5","a":"load.2","b":"uno.GND"}],
            "probes":[{"id":"mid","a":"r1.2"},{"id":"across","a":"r1.1","b":"r1.2"}]}"#,
        )
        .unwrap();
        let mut sim = Simulator::new(project, &BTreeMap::new(), vec![]).unwrap();
        let r = sim.report();
        assert!(
            (r.probes["mid"] - 2.5).abs() < 0.01 && (r.probes["across"] - 2.5).abs() < 0.01,
            "{:?}",
            r.probes
        );
        let mid =
            r.op.nets
                .iter()
                .find(|n| n.pins.contains(&"r2.1".to_string()))
                .unwrap();
        assert!(mid.pins.contains(&"r1.2".to_string()) && (mid.v - 2.5).abs() < 0.01);
        let r1 = r.op.parts.iter().find(|p| p.id == "r1").unwrap();
        assert!(
            (r1.i_ma - 2.5).abs() < 0.01 && (r1.p_mw - 6.25).abs() < 0.05,
            "{r1:?}"
        );
        // 3.3 V into 10 Ω through the regulator's 0.5 Ω: ~314 mA on a 150 mA rail.
        let rail = r.supplies.iter().find(|s| s.id == "uno.3V3").unwrap();
        assert!(rail.i_ma > 300.0 && rail.i_max_ma == 150.0, "{rail:?}");
        let overload = r
            .diagnostics
            .iter()
            .find(|d| d.code == "RAIL_OVERLOAD")
            .unwrap();
        assert_eq!(overload.entity, "uno.3V3");
    }
}
