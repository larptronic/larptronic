//! Web build entry point (runs inside the core Web Worker). Mirrors what `src-tauri`
//! will expose natively; the UI only sees it through the `SimBackend` interface.

use app_core::{Command, Document, Firmware, Project, Stimulus, Timeline, sim::Action};
use sim_core::PS_PER_MS;
use std::collections::BTreeMap;
use wasm_bindgen::prelude::*;

fn js_err(e: impl std::fmt::Display) -> JsError {
    JsError::new(&e.to_string())
}

/// Editable project with undo/redo. Commands are JSON-encoded `app_core::Command`s.
#[wasm_bindgen]
pub struct Doc(Document);

#[wasm_bindgen]
impl Doc {
    #[wasm_bindgen(constructor)]
    pub fn new(project_json: &str) -> Result<Doc, JsError> {
        Ok(Doc(Document::new(
            Project::from_json(project_json).map_err(js_err)?,
        )))
    }

    pub fn execute(&mut self, command_json: &str) -> Result<(), JsError> {
        let cmd: Command = serde_json::from_str(command_json).map_err(js_err)?;
        self.0.execute(cmd).map_err(js_err)
    }

    pub fn undo(&mut self) -> bool {
        self.0.undo()
    }

    pub fn redo(&mut self) -> bool {
        self.0.redo()
    }

    #[wasm_bindgen(js_name = projectJson)]
    pub fn project_json(&self) -> String {
        self.0.project.to_json()
    }
}

/// Collisions of a 3D bench (JSON `Mech`), as a JSON `physics::collide::Check`.
#[wasm_bindgen(js_name = checkCollisions)]
pub fn check_collisions(mech_json: &str) -> Result<String, JsError> {
    let found = physics::collide::check(&serde_json::from_str(mech_json).map_err(js_err)?);
    serde_json::to_string(&found.map_err(js_err)?).map_err(js_err)
}

/// What a project's drone can do, as a JSON `physics::drone::Report`.
#[wasm_bindgen(js_name = checkDrone)]
pub fn check_drone(project_json: &str) -> Result<String, JsError> {
    let project = Project::from_json(project_json).map_err(js_err)?;
    let report = app_core::drone::report(&project).map_err(js_err)?;
    serde_json::to_string(&report).map_err(js_err)
}

/// A bench's robot as the JSON `physics::urdf_out::Export`: a URDF, its meshes and notes.
#[wasm_bindgen(js_name = exportUrdf)]
pub fn export_urdf(mech_json: &str, name: &str) -> Result<String, JsError> {
    let mech = serde_json::from_str(mech_json).map_err(js_err)?;
    let robot = physics::urdf_out::export(&mech, name).map_err(js_err)?;
    serde_json::to_string(&robot).map_err(js_err)
}

/// Files of a robot to import: its URDF and meshes.
#[wasm_bindgen]
#[derive(Default)]
pub struct Urdf(BTreeMap<String, Vec<u8>>);

#[wasm_bindgen]
impl Urdf {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Urdf {
        Urdf::default()
    }

    pub fn add(&mut self, path: String, bytes: Vec<u8>) {
        self.0.insert(path, bytes);
    }

    /// The JSON `physics::urdf::Import`: a 3D bench and notes.
    pub fn import(&self) -> Result<String, JsError> {
        let robot = physics::urdf::import_files(&self.0).map_err(js_err)?;
        serde_json::to_string(&robot).map_err(js_err)
    }
}

/// Project, stimuli and firmware collected before the simulation starts.
type Setup = (Project, Vec<Stimulus>, BTreeMap<String, Firmware>);

/// A simulation session. Add firmware, then call `runUntil` repeatedly.
#[wasm_bindgen]
pub struct Sim {
    pending: Option<Setup>,
    sim: Option<Timeline>,
}

#[wasm_bindgen]
impl Sim {
    #[wasm_bindgen(constructor)]
    pub fn new(project_json: &str, stimuli_json: &str) -> Result<Sim, JsError> {
        let project = Project::from_json(project_json).map_err(js_err)?;
        let stimuli: Vec<Stimulus> = if stimuli_json.trim().is_empty() {
            vec![]
        } else {
            serde_json::from_str(stimuli_json).map_err(js_err)?
        };
        Ok(Sim {
            pending: Some((project, stimuli, BTreeMap::new())),
            sim: None,
        })
    }

    /// `script` is the program for interpreter firmware (MicroPython `main.py`).
    #[wasm_bindgen(js_name = addFirmware)]
    pub fn add_firmware(
        &mut self,
        board: &str,
        wasm: &[u8],
        script: Option<String>,
    ) -> Result<(), JsError> {
        let (_, _, fw) = self
            .pending
            .as_mut()
            .ok_or_else(|| js_err("simulation already started"))?;
        let wasm = wasm.to_vec();
        fw.insert(board.to_string(), Firmware { wasm, script });
        Ok(())
    }

    fn started(&mut self) -> Result<&mut Timeline, JsError> {
        if let Some((project, stimuli, fw)) = self.pending.take() {
            self.sim = Some(Timeline::new(project, fw, stimuli).map_err(js_err)?);
        }
        Ok(self.sim.as_mut().expect("started"))
    }

    /// Applies a user interaction now; `action_json` is e.g. `{"action":"press"}`.
    pub fn inject(&mut self, part: &str, action_json: &str) -> Result<(), JsError> {
        let action: Action = serde_json::from_str(action_json).map_err(js_err)?;
        self.started()?.inject(part, action).map_err(js_err)
    }

    /// Advances to `t_ms` of virtual time and returns the JSON `RunReport`.
    #[wasm_bindgen(js_name = runUntil)]
    pub fn run_until(&mut self, t_ms: f64) -> Result<String, JsError> {
        let sim = self.started()?;
        sim.run_until((t_ms.max(0.0) * PS_PER_MS as f64) as u64);
        serde_json::to_string(&sim.report()).map_err(js_err)
    }

    /// Goes to `t_ms` (back by replaying the input log); the next `runUntil` continues from there.
    pub fn seek(&mut self, t_ms: f64) -> Result<(), JsError> {
        let t = (t_ms.max(0.0) * PS_PER_MS as f64) as u64;
        self.started()?.seek(t).map_err(js_err)
    }
}
