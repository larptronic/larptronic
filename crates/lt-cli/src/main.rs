//! `lt`: headless workbench runner (CI, golden traces, future automation host).
//!
//!   lt build <sketch.ino> [-o out.wasm]
//!   lt run <project-dir> [--for 2s] [--stim file.json] [--json]

use app_core::{Project, Simulator, Stimulus};
use sim_core::PS_PER_MS;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::Instant;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("build") => build_cmd(&args[1..]),
        Some("run") => run_cmd(&args[1..]),
        _ => Err("usage:\n  lt build <sketch.ino> [-o out.wasm]\n  lt run <project-dir> [--for 2s] [--stim file.json] [--json]".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn toolchain_dir() -> PathBuf {
    std::env::var_os("LT_TOOLCHAIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../toolchain"))
}

/// Compiles a sketch to fast-mode wasm with the host clang (desktop sidecar path, ADR-014).
fn build_sketch(src: &Path, out: &Path) -> Result<(), String> {
    let tc = toolchain_dir();
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    // Write to a per-process temp file, then rename: concurrent runs never read a half-written module.
    let tmp = out.with_extension(format!("{}.tmp", std::process::id()));
    // shortcut: no Arduino prototype generation; functions must be declared before use.
    let status = Command::new(std::env::var("LT_CLANG").unwrap_or_else(|_| "clang++".into()))
        .args([
            "--target=wasm32",
            "-O2",
            "-std=c++17",
            "-ffreestanding",
            "-nostdlib",
            "-fno-exceptions",
            "-fno-rtti",
        ])
        .arg("-I")
        .arg(tc.join("include"))
        .args(["-include", "Arduino.h", "-x", "c++"])
        .arg(src)
        .args(["-x", "none"])
        .arg(tc.join("runtime/arduino.cpp"))
        .args([
            "-Wl,--no-entry",
            "-Wl,--export=setup",
            "-Wl,--export=loop",
            "-Wl,--export-if-defined=__wasm_call_ctors",
            "-Wl,--strip-all",
            "-o",
        ])
        .arg(&tmp)
        .status()
        .map_err(|e| format!("cannot start clang++ (set LT_CLANG): {e}"))?;
    if !status.success() {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("compiling {} failed", src.display()));
    }
    std::fs::rename(&tmp, out).map_err(|e| format!("{}: {e}", out.display()))
}

fn build_cmd(args: &[String]) -> Result<(), String> {
    let src = Path::new(args.first().ok_or("missing sketch path")?);
    let out = flag(args, "-o")
        .map(PathBuf::from)
        .unwrap_or_else(|| src.with_extension("wasm"));
    build_sketch(src, &out)?;
    println!("{}", out.display());
    Ok(())
}

fn parse_duration_ms(s: &str) -> Result<f64, String> {
    let (num, scale) = if let Some(v) = s.strip_suffix("ms") {
        (v, 1.0)
    } else if let Some(v) = s.strip_suffix('s') {
        (v, 1000.0)
    } else {
        (s, 1.0)
    };
    num.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|v| v * scale)
        .ok_or_else(|| format!("bad duration `{s}` (e.g. 2s, 500ms)"))
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn run_cmd(args: &[String]) -> Result<(), String> {
    let dir = Path::new(args.first().ok_or("missing project directory")?);
    let project = Project::from_json(&read(&dir.join("project.json"))?)?;
    let ms = parse_duration_ms(flag(args, "--for").unwrap_or("2s"))?;
    let stim_path = flag(args, "--stim")
        .map(PathBuf::from)
        .unwrap_or_else(|| dir.join("stimuli/default.json"));
    let stimuli: Vec<Stimulus> = if stim_path.exists() {
        serde_json::from_str(&read(&stim_path)?)
            .map_err(|e| format!("{}: {e}", stim_path.display()))?
    } else {
        vec![]
    };
    let mut firmware = BTreeMap::new();
    for part in &project.parts {
        let src = dir.join("firmware").join(&part.id).join("sketch.ino");
        if src.exists() {
            let out = dir.join(".build").join(format!("{}.wasm", part.id));
            build_sketch(&src, &out)?;
            firmware.insert(
                part.id.clone(),
                std::fs::read(&out).map_err(|e| e.to_string())?,
            );
        }
    }
    let mut sim = Simulator::new(project, &firmware, stimuli)?;
    let start = Instant::now();
    sim.run_until((ms * PS_PER_MS as f64) as u64);
    let wall = start.elapsed().as_secs_f64();
    let report = sim.report();
    if args.iter().any(|a| a == "--json") {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).expect("report serializes")
        );
        return Ok(());
    }
    for (board, text) in &report.serial {
        println!("--- serial {board} ---\n{}", text.trim_end());
    }
    println!("--- diagnostics ---");
    if report.diagnostics.is_empty() {
        println!("none");
    }
    for d in &report.diagnostics {
        println!(
            "{:?} {} [{}] @{:.1} ms: {}",
            d.severity, d.code, d.entity, d.t_ms, d.message
        );
    }
    for (led, ma) in &report.leds_ma {
        println!("led {led}: {ma} mA");
    }
    println!(
        "virtual {:.1} ms, wall {:.1} ms, RTF {:.1}x, {} events, trace {}",
        report.t_ms,
        wall * 1e3,
        report.t_ms / 1e3 / wall.max(1e-9),
        report.events,
        report.trace_hash
    );
    Ok(())
}
