// Desktop host (ADR-001): the same app-core as the web build, linked natively. Commands are
// Tauri `invoke`s; frames stream over a `Channel` from a Rust thread that paces virtual time.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use app_core::{Command, Document, Firmware, Project, Timeline, sim::Action};
use sim_core::PS_PER_MS;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::Manager;
use tauri::ipc::Channel;

const FRAME_MS: f64 = 16.0;

#[derive(Default)]
struct Core {
    doc: Option<Document>,
    firmware: BTreeMap<String, Firmware>,
    sim: Option<Timeline>,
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
        match Timeline::new(doc.project.clone(), fw, vec![]) {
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
    firmware: BTreeMap<String, Firmware>,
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
fn set_firmware(core: tauri::State<Shared>, board: String, firmware: Firmware) {
    let mut c = core.lock().unwrap();
    c.firmware.insert(board, firmware);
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

/// Goes to `t_ms` of virtual time (back by replaying the input log, §4.7).
#[tauri::command]
fn seek(core: tauri::State<Shared>, t_ms: f64) -> Result<(), String> {
    let mut c = core.lock().unwrap();
    let t_ms = Some(t_ms)
        .filter(|t| t.is_finite() && *t >= 0.0)
        .ok_or("bad time")?;
    c.sim
        .as_mut()
        .ok_or("no simulation")?
        .seek((t_ms * PS_PER_MS as f64) as u64)?;
    c.t_ms = t_ms;
    c.frame();
    Ok(())
}

/// Compiles a sketch with the host clang (sidecar) and returns fast-mode wasm (`defines`: the
/// board variant), or with avr-gcc into HEX for accurate mode.
#[tauri::command]
async fn compile(
    app: tauri::AppHandle,
    source: String,
    accurate: bool,
    defines: Vec<String>,
) -> Result<Vec<u8>, String> {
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
    let out = dir.join(if accurate {
        "sketch.hex"
    } else {
        "sketch.wasm"
    });
    std::fs::write(&src, source).map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        if accurate {
            lt_cli::build_avr_sketch(&toolchain, &src, &out)?;
        } else {
            lt_cli::build_sketch(&toolchain, &src, &out, &defines)?;
        }
        std::fs::read(&out).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn serial_ports() -> Vec<String> {
    flasher::ports()
}

/// Programs a real board: Intel HEX text into an Uno/Nano bootloader, or an ESP32 `.bin`.
#[tauri::command]
async fn flash_board(
    app: tauri::AppHandle,
    port: String,
    image: Vec<u8>,
    esp32: bool,
) -> Result<(), String> {
    let bin = app
        .path()
        .app_cache_dir()
        .map_err(|e| e.to_string())?
        .join("flash.bin");
    tauri::async_runtime::spawn_blocking(move || {
        if esp32 {
            std::fs::create_dir_all(bin.parent().expect("cache dir")).map_err(|e| e.to_string())?;
            std::fs::write(&bin, &image).map_err(|e| e.to_string())?;
            return flasher::flash_esp32(&port, &bin);
        }
        let hex = String::from_utf8(image).map_err(|_| "not an Intel HEX file".to_string())?;
        flasher::flash_avr(&port, 115_200, &flasher::image_from_hex(&hex)?, |_, _| {})
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Project tree files the app reads and writes (§8.1); everything else in the folder is left alone.
const PROJECT_DIRS: [&str; 2] = ["firmware", ".build"];

/// Accepts only `project.json` or a plain relative path under one of `PROJECT_DIRS`.
fn project_path(dir: &Path, rel: &str) -> Result<PathBuf, String> {
    let p = Path::new(rel);
    let mut parts = p.components();
    let ok = rel == "project.json"
        || (matches!(parts.next(), Some(Component::Normal(d)) if PROJECT_DIRS.iter().any(|x| d == *x))
            && parts.all(|c| matches!(c, Component::Normal(_))));
    let depth = p.components().count();
    if !ok || (rel != "project.json" && !(2..=4).contains(&depth)) {
        return Err(format!(
            "refusing to write `{rel}` outside the project tree"
        ));
    }
    Ok(dir.join(p))
}

/// The CAD executor, kept between regenerations so an edit reruns only from the changed op.
type Cad = Arc<Mutex<occt_bridge::Executor>>;

/// Regenerates a CAD timeline (JSON) with the OCCT executor: each body's volume
/// and mesh (mm), and one "feature: message" per failed feature. `None` in a build without
/// OpenCascade (the installers): the webview then runs the packaged Emscripten module.
#[tauri::command]
async fn cad_regen(
    cad: tauri::State<'_, Cad>,
    timeline: String,
) -> Result<Option<serde_json::Value>, String> {
    if !occt_bridge::available() {
        return Ok(None);
    }
    let cad = cad.inner().clone();
    // OCCT work is slow next to the UI: run it off the main thread.
    tauri::async_runtime::spawn_blocking(move || {
        let mut ex = cad.lock().map_err(|e| e.to_string())?;
        // shortcut: imports resolve against the working directory, as the webview gives
        // no file path; resolve against the project folder once timelines live in it.
        occt_bridge::regen_view(&mut ex, &timeline, Path::new("")).map(Some)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Which parts of a 3D bench overlap at the start or meet as a joint moves.
#[tauri::command]
async fn check_collisions(mech: physics::Mech) -> Result<physics::collide::Check, String> {
    physics::collide::check(&mech)
}

/// What a project's drone (its JSON) can do on its battery.
#[tauri::command]
async fn check_drone(project: String) -> Result<physics::drone::Report, String> {
    app_core::drone::report(&app_core::Project::from_json(&project)?)
}

/// A picked URDF and its meshes (path → bytes) as a 3D bench.
#[tauri::command]
async fn urdf_import(files: BTreeMap<String, Vec<u8>>) -> Result<physics::urdf::Import, String> {
    physics::urdf::import_files(&files)
}

/// A bench's robot as a URDF with its meshes.
#[tauri::command]
async fn urdf_export(
    mech: physics::Mech,
    name: String,
) -> Result<physics::urdf_out::Export, String> {
    physics::urdf_out::export(&mech, &name)
}

#[tauri::command]
fn write_project(dir: PathBuf, files: BTreeMap<String, Vec<u8>>) -> Result<(), String> {
    for (rel, bytes) in &files {
        let path = project_path(&dir, rel)?;
        std::fs::create_dir_all(path.parent().expect("joined path has a parent"))
            .map_err(|e| e.to_string())?;
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

#[tauri::command]
fn read_project(dir: PathBuf) -> Result<BTreeMap<String, Vec<u8>>, String> {
    fn walk(root: &Path, rel: &str, out: &mut BTreeMap<String, Vec<u8>>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(root.join(rel))? {
            let entry = entry?;
            let name = format!("{rel}/{}", entry.file_name().to_string_lossy());
            if entry.file_type()?.is_dir() {
                walk(root, &name, out)?;
            } else {
                out.insert(name, std::fs::read(entry.path())?);
            }
        }
        Ok(())
    }
    let main = std::fs::read(dir.join("project.json"))
        .map_err(|_| format!("{} has no project.json", dir.display()))?;
    let mut out = BTreeMap::from([("project.json".to_string(), main)]);
    for d in PROJECT_DIRS.into_iter().filter(|d| dir.join(d).is_dir()) {
        walk(&dir, d, &mut out).map_err(|e| e.to_string())?;
    }
    Ok(out)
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
        .plugin(tauri_plugin_dialog::init())
        .manage(core)
        .manage(Cad::default())
        .invoke_handler(tauri::generate_handler![
            subscribe,
            cad_regen,
            urdf_import,
            urdf_export,
            check_collisions,
            check_drone,
            load,
            execute,
            history,
            control,
            set_firmware,
            inject,
            seek,
            compile,
            write_project,
            read_project,
            serial_ports,
            flash_board
        ])
        .run(tauri::generate_context!())
        .expect("error while running the desktop app");
}

#[cfg(test)]
mod tests {
    use super::project_path;
    use std::path::Path;

    #[test]
    fn writes_stay_inside_the_project_tree() {
        let d = Path::new("/p");
        assert!(project_path(d, "project.json").is_ok());
        assert!(project_path(d, "firmware/uno/sketch.ino").is_ok());
        assert!(project_path(d, ".build/uno.wasm").is_ok());
        for bad in [
            "../x",
            "/etc/passwd",
            "firmware/../../x",
            "src/main.rs",
            "firmware",
            ".build/a/b/c/d",
        ] {
            assert!(project_path(d, bad).is_err(), "{bad}");
        }
    }
}
