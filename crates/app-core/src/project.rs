//! Project document and the command log. Every mutation is a [`Command`]; applying one
//! returns its inverse, which is what undo replays.

use crate::parts::{self, PartDef};
use crate::sim::Simulator;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const FORMAT: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub format: u32,
    pub name: String,
    #[serde(default)]
    pub parts: Vec<Part>,
    #[serde(default)]
    pub wires: Vec<Wire>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub probes: Vec<Probe>,
    /// The project's own components (`user/<name>`, Rhai behavior), so the file is self-contained.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<PartDef>,
    /// Ambient temperature for the thermal rules (°C); 25 °C when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ambient_c: Option<f64>,
    /// The 3D bench: rigid bodies and joints, some driven by the circuit's servos.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mech: Option<physics::Mech>,
    /// Chance (0–1) that a radio frame (ESP-NOW or Wi-Fi) misses each receiver, drawn from
    /// a generator seeded with `seed` (default 1), so lossy runs still replay exactly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radio_loss: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub id: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, f64>,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    /// Clockwise quarter turns on the canvas, in degrees (0, 90, 180, 270); drawing only.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rot: u16,
    /// Mirrored left–right before `rot` is applied; drawing only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip: bool,
}

fn is_zero(v: &u16) -> bool {
    *v == 0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wire {
    pub id: String,
    /// Endpoints as `"<part id>.<pin>"`.
    pub a: String,
    pub b: String,
    /// Bend points on the canvas between `a` and `b` (drawing only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<[f64; 2]>,
    /// `points` are the whole drawn route, joined by straight (possibly slanted) segments;
    /// otherwise the canvas joins them with automatic right-angle elbows.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub free: bool,
    /// CSS colour chosen by the user; otherwise the canvas colours by net.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// A pin seated in a breadboard hole: placed by the canvas from geometry, never drawn.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub contact: bool,
}

/// Voltmeter: voltage of endpoint `a` relative to `b` (ground when absent).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Probe {
    pub id: String,
    pub a: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub b: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "camelCase")]
pub enum Command {
    AddPart {
        part: Part,
    },
    RemovePart {
        id: String,
    },
    AddWire {
        wire: Wire,
    },
    RemoveWire {
        id: String,
    },
    /// Replaces the wire with the same id: endpoints, bend points or colour.
    UpdateWire {
        wire: Wire,
    },
    AddProbe {
        probe: Probe,
    },
    RemoveProbe {
        id: String,
    },
    SetParam {
        part: String,
        key: String,
        value: Option<f64>,
    },
    /// Moves a part; `rot` / `flip` also turn or mirror it when given.
    MovePart {
        id: String,
        x: f64,
        y: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rot: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        flip: Option<bool>,
    },
    /// Adds or replaces a project component.
    DefineComponent {
        def: Box<PartDef>,
    },
    RemoveComponent {
        kind: String,
    },
    /// Ambient temperature (°C); `None` restores the 25 °C default.
    SetAmbient {
        value: Option<f64>,
    },
    /// Replaces the 3D bench; `None` removes it.
    SetMech {
        mech: Option<physics::Mech>,
    },
    Batch {
        cmds: Vec<Command>,
    },
}

impl Project {
    pub fn new(name: &str) -> Self {
        Self {
            format: FORMAT,
            name: name.into(),
            parts: vec![],
            wires: vec![],
            probes: vec![],
            components: vec![],
            ambient_c: None,
            mech: None,
            radio_loss: None,
            seed: None,
        }
    }

    /// Definition of `kind`: a project component (`user/...`) or a library part.
    pub fn def(&self, kind: &str) -> Option<&PartDef> {
        if kind.starts_with("user/") {
            self.components.iter().find(|d| d.id == kind)
        } else {
            parts::def(kind)
        }
    }

    pub fn from_json(json: &str) -> Result<Self, String> {
        let p: Project = serde_json::from_str(json).map_err(|e| format!("invalid project: {e}"))?;
        if p.format > FORMAT {
            return Err(format!(
                "project format {} is newer than supported {FORMAT}",
                p.format
            ));
        }
        p.validate()?;
        Ok(p)
    }

    /// Canonical, diffable JSON (fixed field order, sorted params, one item per line).
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("project serializes") + "\n"
    }

    pub fn part(&self, id: &str) -> Option<&Part> {
        self.parts.iter().find(|p| p.id == id)
    }

    /// Parameter value or the kind's default.
    pub fn param(&self, part: &Part, key: &str) -> f64 {
        part.params.get(key).copied().unwrap_or_else(|| {
            self.def(&part.kind)
                .and_then(|d| d.model.params.get(key).copied())
                .unwrap_or(0.0)
        })
    }

    fn check_endpoint(&self, ep: &str) -> Result<(), String> {
        let (id, pin) = ep
            .split_once('.')
            .ok_or_else(|| format!("bad endpoint `{ep}` (want part.pin)"))?;
        let part = self
            .part(id)
            .ok_or_else(|| format!("unknown part `{id}`"))?;
        if !self.def(&part.kind).expect("validated kind").has_pin(pin) {
            return Err(format!("part `{id}` ({}) has no pin `{pin}`", part.kind));
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), String> {
        let mut scratch = Project::new(&self.name);
        // Structure only: a component whose script does not compile still loads (so it can be
        // fixed in the editor); the simulator faults it with the compile error.
        for def in &self.components {
            part_library::validate_component(def).map_err(|e| e.join("; "))?;
            if scratch.def(&def.id).is_some() {
                return Err(format!("component `{}` is defined twice", def.id));
            }
            scratch.components.push(def.clone());
        }
        for part in &self.parts {
            scratch.apply(Command::AddPart { part: part.clone() })?;
        }
        for wire in &self.wires {
            scratch.apply(Command::AddWire { wire: wire.clone() })?;
        }
        for probe in &self.probes {
            scratch.apply(Command::AddProbe {
                probe: probe.clone(),
            })?;
        }
        scratch.apply(Command::SetAmbient {
            value: self.ambient_c,
        })?;
        Ok(())
    }

    /// Applies `cmd` atomically and returns its inverse.
    pub fn apply(&mut self, cmd: Command) -> Result<Command, String> {
        Ok(match cmd {
            Command::AddPart { part } => {
                if self.part(&part.id).is_some() {
                    return Err(format!("part id `{}` already exists", part.id));
                }
                if part.id.is_empty() || part.id.contains('.') {
                    return Err(format!("invalid part id `{}`", part.id));
                }
                if part.rot % 90 != 0 || part.rot >= 360 {
                    return Err(format!("{}: rot must be 0, 90, 180 or 270", part.id));
                }
                let def = self
                    .def(&part.kind)
                    .ok_or_else(|| format!("unknown part kind `{}`", part.kind))?;
                if let Some(k) = part
                    .params
                    .keys()
                    .find(|k| !def.model.params.contains_key(*k))
                {
                    return Err(format!("part kind `{}` has no parameter `{k}`", part.kind));
                }
                let id = part.id.clone();
                self.parts.push(part);
                Command::RemovePart { id }
            }
            Command::RemovePart { id } => {
                let idx = self
                    .parts
                    .iter()
                    .position(|p| p.id == id)
                    .ok_or_else(|| format!("unknown part `{id}`"))?;
                let part = self.parts.remove(idx);
                let prefix = format!("{id}.");
                let (gone, kept): (Vec<Wire>, Vec<Wire>) = self
                    .wires
                    .drain(..)
                    .partition(|w| w.a.starts_with(&prefix) || w.b.starts_with(&prefix));
                self.wires = kept;
                let touches = |ep: &str| ep.starts_with(&prefix);
                let (lost, kept): (Vec<Probe>, Vec<Probe>) = self
                    .probes
                    .drain(..)
                    .partition(|p| touches(&p.a) || p.b.as_deref().is_some_and(touches));
                self.probes = kept;
                let mut cmds = vec![Command::AddPart { part }];
                cmds.extend(gone.into_iter().map(|wire| Command::AddWire { wire }));
                cmds.extend(lost.into_iter().map(|probe| Command::AddProbe { probe }));
                // The bench lets go of it too, as wires do: its joints lose their servo or motor
                // and its mounts go. Undo puts the old bench back.
                if let Some(m) = &mut self.mech {
                    let old = m.clone();
                    let named = |x: &Option<String>| x.as_deref() == Some(id.as_str());
                    for j in &mut m.joints {
                        if named(&j.servo) {
                            j.servo = None;
                        }
                        if named(&j.motor) {
                            j.motor = None;
                        }
                    }
                    m.mounts.retain(|mt| mt.part != id);
                    if let Some(d) = m.drone.as_mut().filter(|d| named(&d.battery)) {
                        d.battery = None;
                    }
                    if *m != old {
                        cmds.push(Command::SetMech { mech: Some(old) });
                    }
                }
                Command::Batch { cmds }
            }
            Command::AddWire { wire } => {
                if self.wires.iter().any(|w| w.id == wire.id) {
                    return Err(format!("wire id `{}` already exists", wire.id));
                }
                self.check_endpoint(&wire.a)?;
                self.check_endpoint(&wire.b)?;
                let id = wire.id.clone();
                self.wires.push(wire);
                Command::RemoveWire { id }
            }
            Command::RemoveWire { id } => {
                let idx = self
                    .wires
                    .iter()
                    .position(|w| w.id == id)
                    .ok_or_else(|| format!("unknown wire `{id}`"))?;
                Command::AddWire {
                    wire: self.wires.remove(idx),
                }
            }
            Command::UpdateWire { wire } => {
                self.check_endpoint(&wire.a)?;
                self.check_endpoint(&wire.b)?;
                if wire.a == wire.b {
                    return Err("a wire needs two different pins".into());
                }
                let w = self
                    .wires
                    .iter_mut()
                    .find(|w| w.id == wire.id)
                    .ok_or_else(|| format!("unknown wire `{}`", wire.id))?;
                Command::UpdateWire {
                    wire: std::mem::replace(w, wire),
                }
            }
            Command::AddProbe { probe } => {
                if probe.id.is_empty() || self.probes.iter().any(|p| p.id == probe.id) {
                    return Err(format!(
                        "probe id `{}` is empty or already exists",
                        probe.id
                    ));
                }
                self.check_endpoint(&probe.a)?;
                if let Some(b) = &probe.b {
                    self.check_endpoint(b)?;
                }
                let id = probe.id.clone();
                self.probes.push(probe);
                Command::RemoveProbe { id }
            }
            Command::RemoveProbe { id } => {
                let idx = self
                    .probes
                    .iter()
                    .position(|p| p.id == id)
                    .ok_or_else(|| format!("unknown probe `{id}`"))?;
                Command::AddProbe {
                    probe: self.probes.remove(idx),
                }
            }
            Command::SetParam { part, key, value } => {
                let kind = self
                    .part(&part)
                    .ok_or_else(|| format!("unknown part `{part}`"))?
                    .kind
                    .clone();
                if !self
                    .def(&kind)
                    .expect("validated kind")
                    .model
                    .params
                    .contains_key(&key)
                {
                    return Err(format!("part kind `{kind}` has no parameter `{key}`"));
                }
                let p = self.parts.iter_mut().find(|p| p.id == part).expect("found");
                if value.is_some_and(|v| !v.is_finite()) {
                    return Err("parameter must be finite".into());
                }
                let old = match value {
                    Some(v) => p.params.insert(key.clone(), v),
                    None => p.params.remove(&key),
                };
                Command::SetParam {
                    part,
                    key,
                    value: old,
                }
            }
            Command::MovePart {
                id,
                x,
                y,
                rot,
                flip,
            } => {
                if rot.is_some_and(|r| r % 90 != 0 || r >= 360) {
                    return Err("rot must be 0, 90, 180 or 270".into());
                }
                let p = self
                    .parts
                    .iter_mut()
                    .find(|p| p.id == id)
                    .ok_or_else(|| format!("unknown part `{id}`"))?;
                let inv = Command::MovePart {
                    id,
                    x: p.x,
                    y: p.y,
                    rot: rot.map(|_| p.rot),
                    flip: flip.map(|_| p.flip),
                };
                (p.x, p.y) = (x, y);
                p.rot = rot.unwrap_or(p.rot);
                p.flip = flip.unwrap_or(p.flip);
                inv
            }
            Command::DefineComponent { def } => {
                part_library::validate_component(&def).map_err(|e| e.join("; "))?;
                script_host::ScriptHost::check(def.model.source.as_deref().unwrap_or(""))
                    .map_err(|e| format!("{}: script: {e}", def.id))?;
                // Instances keep working: every pin they are wired by and param they set must remain.
                for p in self.parts.iter().filter(|p| p.kind == def.id) {
                    if let Some(k) = p.params.keys().find(|k| !def.model.params.contains_key(*k)) {
                        return Err(format!(
                            "`{}` sets param `{k}`, which {} no longer has",
                            p.id, def.id
                        ));
                    }
                    let prefix = format!("{}.", p.id);
                    let used = self.wires.iter().flat_map(|w| [&w.a, &w.b]).chain(
                        self.probes
                            .iter()
                            .flat_map(|q| std::iter::once(&q.a).chain(&q.b)),
                    );
                    for ep in used {
                        if let Some(pin) = ep.strip_prefix(&prefix).filter(|pin| !def.has_pin(pin))
                        {
                            return Err(format!(
                                "pin `{pin}` of `{}` is wired, but {} no longer has it",
                                p.id, def.id
                            ));
                        }
                    }
                }
                match self.components.iter_mut().find(|d| d.id == def.id) {
                    Some(old) => Command::DefineComponent {
                        def: Box::new(std::mem::replace(old, *def)),
                    },
                    None => {
                        let kind = def.id.clone();
                        self.components.push(*def);
                        Command::RemoveComponent { kind }
                    }
                }
            }
            Command::RemoveComponent { kind } => {
                if let Some(p) = self.parts.iter().find(|p| p.kind == kind) {
                    return Err(format!("`{}` still uses {kind}", p.id));
                }
                let idx = self
                    .components
                    .iter()
                    .position(|d| d.id == kind)
                    .ok_or_else(|| format!("unknown component `{kind}`"))?;
                Command::DefineComponent {
                    def: Box::new(self.components.remove(idx)),
                }
            }
            Command::SetAmbient { value } => {
                if value.is_some_and(|v| !(-55.0..=150.0).contains(&v)) {
                    return Err("ambient temperature must be within -55..150 °C".into());
                }
                Command::SetAmbient {
                    value: std::mem::replace(&mut self.ambient_c, value),
                }
            }
            Command::SetMech { mech } => Command::SetMech {
                mech: std::mem::replace(&mut self.mech, mech),
            },
            Command::Batch { cmds } => {
                let mut inverses = Vec::with_capacity(cmds.len());
                for c in cmds {
                    match self.apply(c) {
                        Ok(inv) => inverses.push(inv),
                        Err(e) => {
                            for inv in inverses.into_iter().rev() {
                                self.apply(inv)
                                    .expect("inverse of an applied command applies");
                            }
                            return Err(e);
                        }
                    }
                }
                inverses.reverse();
                Command::Batch { cmds: inverses }
            }
        })
    }
}

/// A project plus its undo/redo log.
#[derive(Debug, Clone)]
pub struct Document {
    pub project: Project,
    undo: Vec<Command>,
    redo: Vec<Command>,
}

impl Document {
    pub fn new(project: Project) -> Self {
        Self {
            project,
            undo: vec![],
            redo: vec![],
        }
    }

    pub fn execute(&mut self, cmd: Command) -> Result<(), String> {
        let bench = matches!(cmd, Command::SetMech { .. });
        let inv = self.project.apply(cmd)?;
        // A bench is only checked whole (bodies, joints, the parts it names) when the simulator
        // builds it, so a new one is built here. Undo and redo skip this: a loaded project's
        // bench may not build, and going back to it must still work.
        if bench && let Err(e) = Simulator::new(self.project.clone(), &BTreeMap::new(), vec![]) {
            self.project.apply(inv).expect("the inverse applies");
            return Err(e);
        }
        self.undo.push(inv);
        self.redo.clear();
        Ok(())
    }

    pub fn undo(&mut self) -> bool {
        let Some(inv) = self.undo.pop() else {
            return false;
        };
        let redo = self.project.apply(inv).expect("undo entries always apply");
        self.redo.push(redo);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(cmd) = self.redo.pop() else {
            return false;
        };
        let inv = self.project.apply(cmd).expect("redo entries always apply");
        self.undo.push(inv);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(id: &str, kind: &str) -> Part {
        Part {
            id: id.into(),
            kind: kind.into(),
            params: Default::default(),
            x: 0.0,
            y: 0.0,
            rot: 0,
            flip: false,
        }
    }
    fn wire(id: &str, a: &str, b: &str) -> Wire {
        Wire {
            id: id.into(),
            a: a.into(),
            b: b.into(),
            points: vec![],
            free: false,
            color: None,
            contact: false,
        }
    }

    #[test]
    fn parts_turn_and_mirror_undoably() {
        let mut d = Document::new(Project::new("t"));
        d.execute(Command::AddPart {
            part: part("r", "resistor"),
        })
        .unwrap();
        let turn = |rot| Command::MovePart {
            id: "r".into(),
            x: 5.0,
            y: 6.0,
            rot: Some(rot),
            flip: Some(true),
        };
        assert!(d.execute(turn(45)).is_err());
        d.execute(turn(270)).unwrap();
        let p = &d.project.parts[0];
        assert_eq!((p.x, p.y, p.rot, p.flip), (5.0, 6.0, 270, true));
        assert!(d.undo());
        assert_eq!(d.project.parts[0], part("r", "resistor"));
    }

    #[test]
    fn wires_are_rerouted_recoloured_and_reconnected_undoably() {
        let mut d = Document::new(Project::new("t"));
        for (id, kind) in [("u", "uno"), ("l", "led"), ("r", "resistor")] {
            d.execute(Command::AddPart {
                part: part(id, kind),
            })
            .unwrap();
        }
        d.execute(Command::AddWire {
            wire: wire("w1", "u.D13", "l.A"),
        })
        .unwrap();
        let before = d.project.clone();
        let mut w = wire("w1", "r.1", "l.A");
        w.points = vec![[10.0, 20.0], [10.0, 40.0]];
        w.color = Some("#ff0000".into());
        w.free = true;
        d.execute(Command::UpdateWire { wire: w.clone() }).unwrap();
        assert_eq!(d.project.wires, vec![w]);
        let json = d.project.to_json();
        assert_eq!(
            Project::from_json(&json).unwrap(),
            d.project,
            "points and colour round-trip"
        );
        assert!(d.undo());
        assert_eq!(d.project, before);
        assert!(
            !before.to_json().contains("points") && !before.to_json().contains("free"),
            "plain wires stay as they were saved"
        );
        let bad = d.execute(Command::UpdateWire {
            wire: wire("w1", "u.NOPE", "l.A"),
        });
        assert!(bad.is_err());
        let same = d.execute(Command::UpdateWire {
            wire: wire("w1", "l.A", "l.A"),
        });
        assert!(same.unwrap_err().contains("two different pins"));
        assert!(
            d.execute(Command::UpdateWire {
                wire: wire("w9", "u.D13", "l.A")
            })
            .is_err()
        );
    }

    fn component(pins: &[&str], src: &str) -> Box<PartDef> {
        let pins: Vec<_> = pins
            .iter()
            .map(|p| serde_json::json!({ "id": p, "electrical": { "kind": "io" } }))
            .collect();
        Box::new(
            serde_json::from_value(serde_json::json!({
                "schema": 1, "id": "user/gate", "name": "Gate", "version": "1.0.0",
                "category": ["user"], "pins": pins,
                "model": { "kind": "script", "id": "script", "params": { "k": 1.0 }, "source": src },
                "visual": { "layout": "user" }
            }))
            .unwrap(),
        )
    }

    #[test]
    fn components_are_undoable_and_keep_instances_valid() {
        let mut d = Document::new(Project::new("t"));
        let err = d.execute(Command::DefineComponent {
            def: component(&["A"], "fn init( {"),
        });
        assert!(
            err.unwrap_err().contains("script"),
            "syntax errors are refused when editing"
        );
        d.execute(Command::DefineComponent {
            def: component(&["A", "Y"], "fn init() {}"),
        })
        .unwrap();
        d.execute(Command::AddPart {
            part: part("g1", "user/gate"),
        })
        .unwrap();
        d.execute(Command::AddPart {
            part: part("g2", "user/gate"),
        })
        .unwrap();
        d.execute(Command::AddWire {
            wire: wire("w1", "g1.Y", "g2.A"),
        })
        .unwrap();
        d.execute(Command::SetParam {
            part: "g1".into(),
            key: "k".into(),
            value: Some(2.0),
        })
        .unwrap();
        // A redefinition must keep wired pins; a new script is fine.
        let gone = d.execute(Command::DefineComponent {
            def: component(&["A"], "fn init() {}"),
        });
        assert!(gone.unwrap_err().contains("pin `Y`"));
        let before = d.project.clone();
        d.execute(Command::DefineComponent {
            def: component(&["A", "Y", "B"], "fn on_timer() {}"),
        })
        .unwrap();
        assert!(d.project.def("user/gate").unwrap().has_pin("B"));
        assert!(d.undo());
        assert_eq!(d.project, before);
        let used = d.execute(Command::RemoveComponent {
            kind: "user/gate".into(),
        });
        assert!(used.unwrap_err().contains("still uses"));
        let json = d.project.to_json();
        assert_eq!(
            Project::from_json(&json).unwrap(),
            d.project,
            "components round-trip"
        );
    }

    #[test]
    fn undo_redo_round_trip() {
        let mut d = Document::new(Project::new("t"));
        d.execute(Command::AddPart {
            part: part("uno", "uno"),
        })
        .unwrap();
        d.execute(Command::AddPart {
            part: part("r1", "resistor"),
        })
        .unwrap();
        d.execute(Command::AddWire {
            wire: wire("w1", "uno.D9", "r1.1"),
        })
        .unwrap();
        d.execute(Command::SetParam {
            part: "r1".into(),
            key: "ohms".into(),
            value: Some(1000.0),
        })
        .unwrap();
        d.execute(Command::AddProbe {
            probe: Probe {
                id: "p1".into(),
                a: "r1.2".into(),
                b: None,
            },
        })
        .unwrap();
        assert!(
            d.execute(Command::SetAmbient { value: Some(300.0) })
                .is_err()
        );
        d.execute(Command::SetAmbient { value: Some(40.0) })
            .unwrap();
        let full = d.project.clone();
        d.execute(Command::RemovePart { id: "r1".into() }).unwrap();
        assert!(d.project.wires.is_empty() && d.project.probes.is_empty());
        assert!(d.undo());
        assert_eq!(d.project, full);
        for _ in 0..6 {
            assert!(d.undo());
        }
        assert!(!d.undo());
        assert_eq!(d.project, Project::new("t"));
        for _ in 0..7 {
            assert!(d.redo());
        }
        assert_eq!(d.project.ambient_c, Some(40.0));
        assert!(d.project.wires.is_empty() && d.project.parts.len() == 1);
        assert!(d.project.probes.is_empty());
    }

    #[test]
    fn invalid_commands_are_rejected_and_batches_are_atomic() {
        let mut d = Document::new(Project::new("t"));
        d.execute(Command::AddPart {
            part: part("uno", "uno"),
        })
        .unwrap();
        assert!(
            d.execute(Command::AddWire {
                wire: wire("w", "uno.D99", "uno.GND")
            })
            .is_err()
        );
        assert!(
            d.execute(Command::AddPart {
                part: part("x", "flux-capacitor")
            })
            .is_err()
        );
        let before = d.project.clone();
        let bad = Command::Batch {
            cmds: vec![
                Command::AddPart {
                    part: part("r1", "resistor"),
                },
                Command::AddPart {
                    part: part("r1", "resistor"),
                },
            ],
        };
        assert!(d.execute(bad).is_err());
        assert_eq!(d.project, before);
    }

    #[test]
    fn json_round_trip_is_stable() {
        let mut p = Project::new("t");
        p.apply(Command::AddPart {
            part: part("uno", "uno"),
        })
        .unwrap();
        let json = p.to_json();
        let q = Project::from_json(&json).unwrap();
        assert_eq!(p, q);
        assert_eq!(json, q.to_json());
        assert!(Project::from_json(&json.replace("\"format\": 1", "\"format\": 99")).is_err());
    }

    #[test]
    fn a_bench_is_built_before_it_is_set_and_undoes() {
        let mech = |joint_servo: &str| -> Option<physics::Mech> {
            serde_json::from_value(serde_json::json!({
                "bodies": [
                    { "id": "base", "shape": { "box": [0.1, 0.1, 0.1] }, "pos": [0, 0, 0], "fixed": true },
                    { "id": "arm", "shape": { "box": [0.1, 0.02, 0.02] }, "pos": [0.1, 0, 0] }
                ],
                "joints": [{ "id": "j", "a": "base", "b": "arm", "anchor": [0.05, 0, 0], "axis": [0, 0, 1], "servo": joint_servo }]
            }))
            .ok()
        };
        let mut p = Project::new("t");
        p.apply(Command::AddPart {
            part: part("s1", "core/servo-sg90"),
        })
        .unwrap();
        let mut d = Document::new(p);
        let err = d
            .execute(Command::SetMech { mech: mech("nope") })
            .unwrap_err();
        assert!(err.contains("`nope` is not a servo"), "{err}");
        assert_eq!(
            d.project.mech, None,
            "a refused bench leaves the project as it was"
        );
        d.execute(Command::SetMech { mech: mech("s1") }).unwrap();
        assert_eq!(d.project.mech, mech("s1"));
        assert!(d.undo());
        assert_eq!(d.project.mech, None);
        assert!(d.redo());
        assert_eq!(d.project.mech, mech("s1"));
    }

    #[test]
    fn removing_a_part_lets_the_bench_go_of_it_and_undoes() {
        let mut p = Project::new("t");
        p.apply(Command::AddPart {
            part: part("s1", "core/servo-sg90"),
        })
        .unwrap();
        p.apply(Command::AddPart {
            part: part("imu", "core/mpu6050-gy521"),
        })
        .unwrap();
        p.mech = serde_json::from_value(serde_json::json!({
            "bodies": [
                { "id": "base", "shape": { "box": [0.1, 0.1, 0.1] }, "pos": [0, 0, 0], "fixed": true },
                { "id": "arm", "shape": { "box": [0.1, 0.02, 0.02] }, "pos": [0.1, 0, 0] }
            ],
            "joints": [{ "id": "j", "a": "base", "b": "arm", "anchor": [0.05, 0, 0], "axis": [0, 0, 1], "servo": "s1" }],
            "mounts": [{ "part": "imu", "body": "arm" }]
        }))
        .unwrap();
        let before = p.mech.clone();
        let mut d = Document::new(p);
        d.execute(Command::RemovePart { id: "s1".into() }).unwrap();
        d.execute(Command::RemovePart { id: "imu".into() }).unwrap();
        let m = d.project.mech.as_ref().unwrap();
        assert_eq!(m.joints[0].servo, None);
        assert!(m.mounts.is_empty());
        // What is left still builds.
        Simulator::new(d.project.clone(), &BTreeMap::new(), vec![]).unwrap();
        assert!(d.undo() && d.undo());
        assert_eq!(d.project.mech, before);
    }
}
