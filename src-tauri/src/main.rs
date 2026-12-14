// Desktop host (ADR-001): the same app-core as the web build, linked natively. Commands are
// Tauri `invoke`s; frames stream over a `Channel` from a Rust thread that paces virtual time.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use app_core::{Command, Document, Project, Simulator, sim::Action};
use sim_core::PS_PER_MS;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::Manager;
use tauri::ipc::Channel;

const FRAME_MS: f64 = 16.0;

#[derive(Default)]
struct Core {
    doc: Option<Document>,
    firmware: BTreeMap<String, Vec<u8>>,
    sim: Option<Simulator>,
    t_ms: f64,
    running: bool,
    speed: f64,
    frames: Option<Channel<String>>,
}

type Shared = Arc<Mutex<Core>>;

impl Core {
    fn doc(&mut self) -> Result<&mut Document, String> {
        self.doc
            .as_mut()
            .ok_or_else(|| "no project loaded".to_string())
    }

    fn project_json(&self) -> String {
        self.doc
            .as_ref()
            .map(|d| d.project.to_json())
            .unwrap_or_default()
    }

    fn reset(&mut self) {
        self.t_ms = 0.0;
        self.sim = None;
        let Some(doc) = &self.doc else { return };
        let fw = self
            .firmware
            .iter()
            .filter(|(id, _)| doc.project.part(id).is_some())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        match Simulator::new(doc.project.clone(), &fw, vec![]) {
            Ok(sim) => self.sim = Some(sim),
            Err(e) => self.send(&serde_json::json!({ "error": e }).to_string()),
        }
        self.frame();
    }

    fn frame(&mut self) {
        let Some(sim) = self.sim.as_mut() else { return };
        sim.run_until((self.t_ms * PS_PER_MS as f64) as u64);
        let report = serde_json::to_string(&sim.report()).expect("report serializes");
        self.send(&report);
    }

    fn send(&self, msg: &str) {
        if let Some(ch) = &self.frames {
            let _ = ch.send(msg.to_string());
        }
    }
}

#[tauri::command]
fn subscribe(core: tauri::State<Shared>, frames: Channel<String>) {
    core.lock().unwrap().frames = Some(frames);
}

#[tauri::command]
fn load(
    core: tauri::State<Shared>,
    project: String,
    firmware: BTreeMap<String, Vec<u8>>,
) -> Result<String, String> {
    let mut c = core.lock().unwrap();
    c.doc = Some(Document::new(Project::from_json(&project)?));
    c.firmware = firmware;
    c.reset();
    Ok(c.project_json())
}

#[tauri::command]
fn execute(core: tauri::State<Shared>, cmd: Command) -> Result<String, String> {
    let mut c = core.lock().unwrap();
    c.doc()?.execute(cmd)?;
    c.reset();
    Ok(c.project_json())
}

#[tauri::command]
fn history(core: tauri::State<Shared>, redo: bool) -> Result<String, String> {
    let mut c = core.lock().unwrap();
    let doc = c.doc()?;
    if if redo { doc.redo() } else { doc.undo() } {
        c.reset();
    }
    Ok(c.project_json())
}

#[tauri::command]
fn control(core: tauri::State<Shared>, op: String, value: Option<f64>) -> Result<(), String> {
    let mut c = core.lock().unwrap();
    match op.as_str() {
        "play" => c.running = true,
        "pause" => c.running = false,
        "reset" => c.reset(),
        "speed" => {
            c.speed = value
                .filter(|v| v.is_finite() && *v > 0.0)
                .ok_or("bad speed")?
        }
        other => return Err(format!("unknown control `{other}`")),
    }
    Ok(())
}

#[tauri::command]
fn set_firmware(core: tauri::State<Shared>, board: String, wasm: Vec<u8>) {
    let mut c = core.lock().unwrap();
    c.firmware.insert(board, wasm);
    c.reset();
}

#[tauri::command]
fn inject(core: tauri::State<Shared>, part: String, action: Action) -> Result<(), String> {
    let mut c = core.lock().unwrap();
    c.sim
        .as_mut()
        .ok_or("no simulation")?
        .inject(&part, action)?;
    c.frame();
    Ok(())
}

/// Compiles a sketch with the host clang (sidecar) and returns fast-mode wasm.
#[tauri::command]
async fn compile(app: tauri::AppHandle, source: String) -> Result<Vec<u8>, String> {
    let toolchain = app
        .path()
        .resource_dir()
        .map(|d| d.join("toolchain"))
        .ok()
        .filter(|d| d.exists())
        .unwrap_or_else(lt_cli::dev_toolchain_dir);
    let dir = app
        .path()
        .app_cache_dir()
        .map_err(|e| e.to_string())?
        .join("build");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let src: PathBuf = dir.join("sketch.ino");
    let out = dir.join("sketch.wasm");
    std::fs::write(&src, source).map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        lt_cli::build_sketch(&toolchain, &src, &out)?;
        std::fs::read(&out).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn main() {
    let core: Shared = Arc::new(Mutex::new(Core {
        speed: 1.0,
        ..Default::default()
    }));
    let ticker = core.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(FRAME_MS as u64));
            let mut c = ticker.lock().unwrap();
            if c.running {
                c.t_ms += FRAME_MS * c.speed;
                c.frame();
            }
        }
    });
    tauri::Builder::default()
        .manage(core)
        .invoke_handler(tauri::generate_handler![
            subscribe,
            load,
            execute,
            history,
            control,
            set_firmware,
            inject,
            compile
        ])
        .run(tauri::generate_context!())
        .expect("error while running the desktop app");
}
