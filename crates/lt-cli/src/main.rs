//! `lt`: headless workbench runner (CI, golden traces, future automation host).
//!
//!   lt build <sketch.ino> [-o out.wasm]
//!   lt run <project-dir> [--for 2s] [--stim file.json] [--json]
//!   lt pack validate <pack-dir>
//!   lt pack schema

use app_core::{Firmware, Project, Simulator, Stimulus};
use sim_core::PS_PER_MS;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("build") => build_cmd(&args[1..]),
        Some("run") => run_cmd(&args[1..]),
        Some("pack") => pack_cmd(&args[1..]),
        _ => Err("usage:\n  lt build <sketch.ino> [-o out.wasm]\n  lt run <project-dir> [--for 2s] [--stim file.json] [--json]\n  lt pack validate <pack-dir>\n  lt pack schema".into()),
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

fn pack_cmd(args: &[String]) -> Result<(), String> {
    match (args.first().map(String::as_str), args.get(1)) {
        (Some("validate"), Some(dir)) => {
            let pack = part_library::Pack::load_dir(Path::new(dir))
                .map_err(|e| format!("{} problem(s):\n  {}", e.len(), e.join("\n  ")))?;
            println!(
                "{} {}: {} parts ok",
                pack.meta.id,
                pack.meta.version,
                pack.parts.len()
            );
            Ok(())
        }
        // JSON Schema of one part file (an array of part definitions), for editors and authors.
        (Some("schema"), None) => {
            let schema = schemars::schema_for!(Vec<part_library::PartDef>);
            println!(
                "{}",
                serde_json::to_string_pretty(&schema).expect("schema serializes")
            );
            Ok(())
        }
        _ => Err("usage: lt pack validate <pack-dir> | lt pack schema".into()),
    }
}

fn build_cmd(args: &[String]) -> Result<(), String> {
    let src = Path::new(args.first().ok_or("missing sketch path")?);
    let out = flag(args, "-o")
        .map(PathBuf::from)
        .unwrap_or_else(|| src.with_extension("wasm"));
    lt_cli::build_sketch(&lt_cli::dev_toolchain_dir(), src, &out)?;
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
    let tc = lt_cli::dev_toolchain_dir();
    let mut firmware = BTreeMap::new();
    for part in &project.parts {
        let fw_dir = dir.join("firmware").join(&part.id);
        let (sketch, script) = (fw_dir.join("sketch.ino"), fw_dir.join("main.py"));
        let hex = fw_dir.join("firmware.hex");
        if hex.exists() {
            // Accurate mode: prebuilt Intel HEX (scripts/build-avr.sh), run instruction by instruction.
            firmware.insert(part.id.clone(), read(&hex)?.into_bytes().into());
        } else if script.exists() {
            let fw = Firmware {
                wasm: lt_cli::micropython(&tc)?,
                script: Some(read(&script)?),
            };
            firmware.insert(part.id.clone(), fw);
        } else if sketch.exists() {
            let out = dir.join(".build").join(format!("{}.wasm", part.id));
            lt_cli::build_sketch(&tc, &sketch, &out)?;
            let wasm = std::fs::read(&out).map_err(|e| e.to_string())?;
            firmware.insert(part.id.clone(), wasm.into());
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
    for (id, v) in &report.probes {
        println!("probe {id}: {v} V");
    }
    for s in &report.supplies {
        let life = s
            .life_h
            .map(|h| format!(", avg {} mA, life {h} h", s.avg_ma.unwrap_or(0.0)));
        println!(
            "supply {}: {} V, {} mA of {} mA{}",
            s.id,
            s.v,
            s.i_ma,
            s.i_max_ma,
            life.unwrap_or_default()
        );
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
