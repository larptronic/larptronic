//! Simulator: fast-mode boards + DC circuit + rule checks, in deterministic virtual time.
//!
//! Scheduling is conservative and exact: every board reports its next event time (an I/O
//! request or a wake-up), and the earliest one is serviced first; stimuli are applied when
//! no board event precedes them. Ties break by board order, so runs are reproducible.

use crate::parts::{self, BoardModel};
use crate::project::Project;
use circuit_solver::{Circuit, Element, Node, Solution, VT};
use libm::{exp, log, pow};
use mcu_fast::{FastBoard, Request, Step};
use serde::{Deserialize, Serialize};
use sim_core::{PS_PER_MS, SimTime, Trace};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Drive {
    Input,
    Pullup,
    Out(bool),
    Pwm(u8),
}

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
    Set { key: String, value: f64 },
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
}

/// Fast-mode firmware for one board: a compiled sketch, or an interpreter (MicroPython)
/// plus the script it runs.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Firmware {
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
    Pin(usize, usize),
    Rail,
}

struct Tagged {
    part: usize,
    role: Role,
}

struct Board {
    part: usize,
    model: &'static BoardModel,
    fw: Option<FastBoard>,
    drives: Vec<Drive>,
    next: Option<Step>,
}

struct Solved {
    circuit: Circuit,
    tags: Vec<Tagged>,
    on: Solution,
    /// Solution with every PWM pin low, when any pin is PWM (two-state solve, §5.3).
    off: Option<Solution>,
}

pub struct Simulator {
    project: Project,
    pin_node: BTreeMap<String, Node>,
    nodes: usize,
    boards: Vec<Board>,
    stimuli: Vec<(SimTime, Stimulus)>,
    next_stim: usize,
    closed: BTreeSet<usize>,
    overrides: BTreeMap<(usize, String), f64>,
    now: SimTime,
    trace: Trace,
    serial: BTreeMap<String, Vec<u8>>,
    solved: Option<Solved>,
    /// Solved circuits by pin-drive state: firmware toggling pins revisits a few states.
    cache: BTreeMap<Vec<Drive>, Solved>,
    diagnostics: Vec<Diagnostic>,
    seen: BTreeSet<(String, String)>,
}

impl Simulator {
    /// `firmware` maps board part id → its firmware. Boards without firmware stay idle.
    pub fn new(
        project: Project,
        firmware: &BTreeMap<String, Firmware>,
        stimuli: Vec<Stimulus>,
    ) -> Result<Self, String> {
        let (pin_node, nodes) = build_nets(&project);
        let mut boards = vec![];
        for (i, part) in project.parts.iter().enumerate() {
            if let Some(model) = parts::board(&part.kind) {
                let fw = match firmware.get(&part.id) {
                    Some(f) => Some(
                        FastBoard::with_script(
                            &f.wasm,
                            mcu_fast::BoardProfile {
                                ps_per_fuel: model.ps_per_fuel,
                            },
                            f.script.as_deref().map(str::as_bytes),
                        )
                        .map_err(|e| format!("{}: {e}", part.id))?,
                    ),
                    None => None,
                };
                boards.push(Board {
                    part: i,
                    model,
                    fw,
                    drives: vec![Drive::Input; model.gpio.len()],
                    next: None,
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
        let mut stims = vec![];
        for s in stimuli {
            if project.part(&s.part).is_none() {
                return Err(format!("stimulus targets unknown part `{}`", s.part));
            }
            if !(s.t_ms.is_finite() && s.t_ms >= 0.0) {
                return Err(format!("stimulus time {} is invalid", s.t_ms));
            }
            stims.push(((s.t_ms * PS_PER_MS as f64) as SimTime, s));
        }
        stims.sort_by_key(|(t, _)| *t); // stable: equal times keep file order
        Ok(Self {
            project,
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
            diagnostics: vec![],
            seen: BTreeSet::new(),
        })
    }

    pub fn now(&self) -> SimTime {
        self.now
    }

    /// Applies a user interaction (button press, knob turn) at the current virtual time.
    pub fn inject(&mut self, part: &str, action: Action) -> Result<(), String> {
        if self.project.part(part).is_none() {
            return Err(format!("unknown part `{part}`"));
        }
        // Every queued stimulus before `next_stim` is ≤ now, every one after is > now: order is kept.
        let s = Stimulus {
            t_ms: self.now as f64 / PS_PER_MS as f64,
            part: part.into(),
            action,
        };
        self.stimuli.insert(self.next_stim, (self.now, s));
        self.apply_stimulus();
        Ok(())
    }

    /// Advances virtual time to `t_end` (or until nothing is left to happen).
    pub fn run_until(&mut self, t_end: SimTime) {
        self.ensure_solved();
        loop {
            for b in &mut self.boards {
                if let (None, Some(fw)) = (&b.next, &mut b.fw) {
                    b.next = Some(fw.run());
                }
            }
            let board_next = self
                .boards
                .iter()
                .enumerate()
                .filter_map(|(i, b)| match &b.next {
                    Some(Step::Request(t, _)) | Some(Step::Wait(t)) => Some((*t, i)),
                    _ => None,
                })
                .min();
            let stim_t = self.stimuli.get(self.next_stim).map(|(t, _)| *t);
            match (stim_t, board_next) {
                (Some(ts), bn) if ts <= t_end && bn.is_none_or(|(tb, _)| ts <= tb) => {
                    self.now = self.now.max(ts);
                    self.apply_stimulus();
                }
                (_, Some((tb, i))) if tb <= t_end => {
                    self.now = self.now.max(tb);
                    self.service(i);
                }
                _ => {
                    self.now = self.now.max(t_end);
                    break;
                }
            }
            self.report_halts();
        }
    }

    pub fn report(&mut self) -> RunReport {
        self.ensure_solved();
        let s = self.solved.as_ref().expect("solved");
        let mut leds_ma = BTreeMap::new();
        for (e, tag) in s.circuit.elements.iter().zip(&s.tags) {
            let part = &self.project.parts[tag.part];
            let model = parts::model(&part.kind);
            if let (Role::Body, Element::Diode { .. }, "led" | "mcu") = (tag.role, e, model) {
                let i_on = s.on.current(e);
                let i = match &s.off {
                    Some(off) => {
                        let duty = self.pwm_duty();
                        duty * i_on + (1.0 - duty) * off.current(e)
                    }
                    None => i_on,
                };
                let name = if model == "led" {
                    part.id.clone()
                } else {
                    format!("{}.L", part.id)
                };
                leds_ma.insert(name, libm::round(i * 1e4) / 10.0);
            }
        }
        let mut diagnostics = self.diagnostics.clone();
        diagnostics.sort_by(|a, b| b.severity.cmp(&a.severity).then(a.t_ms.total_cmp(&b.t_ms)));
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
        }
    }

    /// Duty cycle of the PWM pin.
    /// shortcut: assumes at most one PWM pin per circuit (the two-state solve needs 2^k states otherwise).
    fn pwm_duty(&self) -> f64 {
        self.boards
            .iter()
            .flat_map(|b| b.drives.iter())
            .find_map(|d| {
                if let Drive::Pwm(duty) = d {
                    Some(*duty as f64 / 255.0)
                } else {
                    None
                }
            })
            .unwrap_or(1.0)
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
        let (t, s) = self.stimuli[self.next_stim].clone();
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
        }
        self.trace.record(t, 7, s.part.as_bytes());
        self.solved = None;
        self.cache.clear(); // switch or knob changed: every cached state is stale
    }

    fn service(&mut self, i: usize) {
        let Some(step) = self.boards[i].next.take() else {
            return;
        };
        let Step::Request(t, req) = step else { return }; // Wait: just run again
        let id = self.project.parts[self.boards[i].part].id.clone();
        let model = self.boards[i].model;
        let pin_ok = |p: u8| model.gpio.get(p as usize).is_some_and(|n| !n.is_empty());
        let answer = match req {
            Request::PinMode { pin, mode } if pin_ok(pin) => {
                self.trace.record(t, 1, &[i as u8, pin, mode]);
                self.set_drive(
                    i,
                    pin,
                    match mode {
                        1 => Drive::Out(false),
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
                self.set_drive(
                    i,
                    pin,
                    match v {
                        0 => Drive::Out(false),
                        255 => Drive::Out(true),
                        d => Drive::Pwm(d),
                    },
                );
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
            Request::SerialWrite(bytes) => {
                self.trace.record(t, 6, &bytes);
                self.serial.entry(id).or_default().extend_from_slice(&bytes);
                None
            }
            Request::SerialAvailable => Some(0), // shortcut: no serial input yet (M1a: serial stimuli)
            Request::SerialRead => Some(-1),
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
        if let (Some(v), Some(fw)) = (answer, self.boards[i].fw.as_mut()) {
            fw.respond(v);
        }
    }

    fn set_drive(&mut self, board: usize, pin: u8, d: Drive) {
        if self.boards[board].drives[pin as usize] != d {
            const CACHE_MAX: usize = 64; // PWM duty changes can produce many states
            if let Some(solved) = self.solved.take() {
                if self.cache.len() >= CACHE_MAX {
                    self.cache.clear();
                }
                self.cache.insert(self.drive_key(), solved);
            }
            self.boards[board].drives[pin as usize] = d;
            self.solved = self.cache.remove(&self.drive_key());
            self.ensure_solved();
        }
    }

    fn drive_key(&self) -> Vec<Drive> {
        self.boards
            .iter()
            .flat_map(|b| b.drives.iter().copied())
            .collect()
    }

    fn pin_name(&self, board: usize, pin: usize) -> String {
        format!(
            "{}.{}",
            self.project.parts[self.boards[board].part].id, self.boards[board].model.gpio[pin]
        )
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
        let (circuit, tags) = self.build(true);
        let on = circuit.solve();
        let pwm = self
            .boards
            .iter()
            .any(|b| b.drives.iter().any(|d| matches!(d, Drive::Pwm(_))));
        let off = pwm.then(|| self.build(false).0.solve());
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

    /// Builds the circuit for the current pin drives; PWM pins are high when `pwm_on`.
    fn build(&self, pwm_on: bool) -> (Circuit, Vec<Tagged>) {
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
                "mcu" => {
                    let model = parts::board(&part.kind).expect("board");
                    for rail in &model.rails {
                        let el = Element::Source {
                            pos: node(id, &rail.pin),
                            neg: 0,
                            v: rail.v,
                            r: rail.r,
                        };
                        push(&mut c, el, idx, Role::Rail);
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
                            Drive::Pwm(_) => src(if pwm_on { model.vcc } else { 0.0 }, model.r_out),
                        };
                        push(&mut c, el, idx, Role::Pin(b, pin));
                    }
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
                        v: self.param(idx, "v"),
                        r: self.param(idx, "r_int").max(1e-3),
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
        (c, tags)
    }

    fn check(&mut self, c: &Circuit, tags: &[Tagged], s: &Solution) {
        // Dissipation summed per part: some parts are built from several elements.
        let mut power: BTreeMap<usize, f64> = BTreeMap::new();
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
                (Role::Body, Element::Source { .. }) if model == "battery" => {
                    let max = self.param(tag.part, "i_max");
                    if i.abs() > max {
                        self.diag(
                            "BATTERY_OVERCURRENT",
                            Severity::Warning,
                            &id,
                            format!(
                                "draws {:.0} mA, rated {:.0} mA continuous",
                                i.abs() * 1e3,
                                max * 1e3
                            ),
                        );
                    }
                }
                (Role::Body, Element::Diode { .. }) if parts::model(&part.kind) == "led" => {
                    let max = self.param(tag.part, "if_max");
                    if i > max {
                        self.diag(
                            "LED_OVERCURRENT",
                            Severity::Error,
                            &part.id.clone(),
                            format!(
                                "LED current {:.1} mA exceeds {:.1} mA; add a series resistor",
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
                (Role::Pin(b, pin), _) => {
                    let name = self.pin_name(b, pin);
                    let model = self.boards[b].model;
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
                (Role::Rail, Element::Source { .. })
                    if parts::board(&part.kind).is_some_and(|m| i.abs() > m.i_rail_short) =>
                {
                    self.diag(
                        "SHORT_CIRCUIT",
                        Severity::Error,
                        &part.id.clone(),
                        format!("supply rail delivers {:.1} A: short circuit", i.abs()),
                    );
                }
                _ => {}
            }
        }
        for (idx, p) in power {
            let part = &self.project.parts[idx];
            let has_rating =
                parts::def(&part.kind).is_some_and(|d| d.model.params.contains_key("p_max"));
            let max = self.param(idx, "p_max");
            if has_rating && p > max {
                self.diag(
                    "PART_OVERPOWER",
                    Severity::Error,
                    &part.id.clone(),
                    format!("dissipates {p:.2} W, rated {max:.2} W"),
                );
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

/// Shockley parameters reproducing `vf` at `if_ref`.
fn led_model(vf: f64, if_ref: f64, n: f64) -> (f64, f64) {
    (if_ref / exp(vf / (n * VT)), n)
}

/// Union-find over pins: wires join pins, every board GND pin is ground (node 0).
fn build_nets(project: &Project) -> (BTreeMap<String, Node>, usize) {
    let mut names = vec![];
    let mut index = BTreeMap::new();
    for part in &project.parts {
        for pin in parts::def(&part.kind).map_or(&[][..], |d| &d.pins) {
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
    let grounds: Vec<usize> = project
        .parts
        .iter()
        .filter(|p| parts::board(&p.kind).is_some())
        .map(|p| index[&format!("{}.GND", p.id)])
        .collect();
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
            Element::Resistor { a, b, .. } => (a, b),
            Element::Source { pos, neg, .. } => (pos, neg),
            Element::Diode { .. } | Element::Bjt { .. } | Element::Mosfet { .. } => continue,
        };
        let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
        parent[ra] = rb;
    }
    find(&mut parent, node) != find(&mut parent, 0)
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
        }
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
}
