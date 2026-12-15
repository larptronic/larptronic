//! Project document and the command log. Every mutation is a [`Command`]; applying one
//! returns its inverse, which is what undo replays.

use crate::parts;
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
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wire {
    pub id: String,
    /// Endpoints as `"<part id>.<pin>"`.
    pub a: String,
    pub b: String,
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
    MovePart {
        id: String,
        x: f64,
        y: f64,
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
            parts::def(&part.kind)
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
        if !parts::def(&part.kind).expect("validated kind").has_pin(pin) {
            return Err(format!("part `{id}` ({}) has no pin `{pin}`", part.kind));
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), String> {
        let mut scratch = Project::new(&self.name);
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
                let def = parts::def(&part.kind)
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
                let p = self
                    .parts
                    .iter_mut()
                    .find(|p| p.id == part)
                    .ok_or_else(|| format!("unknown part `{part}`"))?;
                if !parts::def(&p.kind)
                    .expect("validated kind")
                    .model
                    .params
                    .contains_key(&key)
                {
                    return Err(format!("part kind `{}` has no parameter `{key}`", p.kind));
                }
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
            Command::MovePart { id, x, y } => {
                let p = self
                    .parts
                    .iter_mut()
                    .find(|p| p.id == id)
                    .ok_or_else(|| format!("unknown part `{id}`"))?;
                let inv = Command::MovePart { id, x: p.x, y: p.y };
                (p.x, p.y) = (x, y);
                inv
            }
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
        let inv = self.project.apply(cmd)?;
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
        }
    }
    fn wire(id: &str, a: &str, b: &str) -> Wire {
        Wire {
            id: id.into(),
            a: a.into(),
            b: b.into(),
        }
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
        let full = d.project.clone();
        d.execute(Command::RemovePart { id: "r1".into() }).unwrap();
        assert!(d.project.wires.is_empty() && d.project.probes.is_empty());
        assert!(d.undo());
        assert_eq!(d.project, full);
        for _ in 0..5 {
            assert!(d.undo());
        }
        assert!(!d.undo());
        assert_eq!(d.project, Project::new("t"));
        for _ in 0..6 {
            assert!(d.redo());
        }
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
}
