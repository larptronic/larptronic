//! `lt`: headless workbench runner (CI, golden traces, future automation host).
//!
//!   lt build <sketch.ino> [-o out.wasm | -o out.hex (accurate mode, ATmega328P)] [--board mega]
//!   lt run <project-dir> [--for 2s] [--stim file.json] [--json]
//!   lt pack validate <pack-dir>
//!   lt pack schema
//!   lt flash <firmware.hex | app.bin> --port <port> [--baud 115200]   (no args: list ports)
//!   lt cad <timeline.json>   (regenerates the part on OpenCascade, prints each body's volume)
//!   lt check <project-dir | bench.json>   (parts of the 3D bench that collide; fails if any do)
//!   lt drone <project-dir>   (weight, thrust, hover and flight time of the bench's drone)
//!   lt urdf <robot.urdf> [--mech bench.json]   (a robot as a project's 3D bench section)
//!   lt urdf <project-dir> --out <dir>   (the bench's robot as a URDF with its meshes)

use app_core::{Stimulus, Timeline};
use sim_core::PS_PER_MS;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("build") => build_cmd(&args[1..]),
        Some("run") => run_cmd(&args[1..]),
        Some("pack") => pack_cmd(&args[1..]),
        Some("flash") => flash_cmd(&args[1..]),
        Some("cad") => cad_cmd(&args[1..]),
        Some("check") => check_cmd(&args[1..]),
        Some("drone") => drone_cmd(&args[1..]),
        Some("urdf") => urdf_cmd(&args[1..]),
        _ => Err("usage:\n  lt build <sketch.ino> [-o out.wasm] [--board mega]\n  lt run <project-dir> [--for 2s] [--stim file.json] [--json]\n  lt pack validate <pack-dir>\n  lt pack schema\n  lt flash <firmware.hex | app.bin> --port <port> [--baud 115200]\n  lt cad <timeline.json> [--step out.step] [--stl out.stl] [--dxf out.dxf]\n  lt cad <assembly.json> [--mech bench.json]\n  lt check <project-dir | bench.json>\n  lt drone <project-dir>\n  lt urdf <robot.urdf> [--mech bench.json]\n  lt urdf <project-dir> --out <dir>".into()),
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

/// Regenerates a CAD timeline from its first feature and reports the bodies.
fn cad_cmd(args: &[String]) -> Result<(), String> {
    let path = args
        .first()
        .ok_or("usage: lt cad <timeline.json> [--step out.step] [--stl out.stl] [--dxf out.dxf]")?;
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    // Imported files are named relative to the timeline's folder.
    let base = Path::new(path).parent().unwrap_or(Path::new(""));
    let doc: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
    if doc.get("parts").is_some() {
        return cad_assembly(doc, base, args);
    }
    // Sketches need no solids: written first, so this works without OpenCascade too.
    if let Some(out) = flag(args, "--dxf") {
        let t: cad_kernel::Timeline =
            serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
        let plan = t.regen_plan(0).map_err(|errs| {
            let lines: Vec<_> = errs
                .iter()
                .map(|e| format!("{}: {}", e.feature, e.message))
                .collect();
            lines.join("\n")
        })?;
        std::fs::write(out, cad_kernel::dxf::sketches(&plan)).map_err(|e| format!("{out}: {e}"))?;
        println!("wrote {out}");
    }
    let mut ex = occt_bridge::Executor::new();
    let errors = occt_bridge::regen(&mut ex, &text, base).map_err(|e| format!("{path}: {e}"))?;
    let mut meshes = Vec::new();
    for body in ex.bodies() {
        let tris = match ex.mesh(body, 0.1) {
            Some(Ok(m)) => {
                let t = format!("{} triangles", m.indices.len() / 3);
                meshes.push(m);
                t
            }
            Some(Err(e)) => format!("mesh failed: {e}"),
            None => String::new(),
        };
        println!("{body}: {:.3} mm³, {tris}", ex.volume(body).unwrap_or(0.0));
    }
    // A failed feature leaves the model incomplete: report it and export nothing.
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    let bodies: Vec<&str> = ex.bodies().collect();
    if let Some(out) = flag(args, "--step") {
        ex.write_step(&bodies, out)?;
        println!("wrote {out}");
    }
    if let Some(out) = flag(args, "--stl") {
        if meshes.len() != bodies.len() {
            return Err("cannot write STL: a body failed to mesh".into());
        }
        std::fs::write(out, occt_bridge::Mesh::stl(&meshes)).map_err(|e| format!("{out}: {e}"))?;
        println!("wrote {out}");
    }
    Ok(())
}

/// An assembly: timelines named by file (relative to the assembly) are read in, then the
/// placed bodies are reported; `--mech` writes the assembly as a project's 3D bench section.
fn cad_assembly(mut doc: serde_json::Value, base: &Path, args: &[String]) -> Result<(), String> {
    // shortcut: no export of assemblies, add it with a placed-shape op in the executor.
    if ["--step", "--stl", "--dxf"]
        .iter()
        .any(|f| flag(args, f).is_some())
    {
        return Err("--step, --stl and --dxf export single timelines, not assemblies".into());
    }
    for p in doc["parts"].as_array_mut().into_iter().flatten() {
        if let Some(file) = p
            .get("timeline")
            .and_then(|t| t.as_str())
            .map(str::to_owned)
        {
            let f = base.join(&file);
            let t = std::fs::read_to_string(&f).map_err(|e| format!("{}: {e}", f.display()))?;
            p["timeline"] = serde_json::from_str(&t).map_err(|e| format!("{file}: {e}"))?;
        }
    }
    let mut ex = occt_bridge::Executor::new();
    let view = occt_bridge::regen_view(&mut ex, &doc.to_string(), base)?;
    for b in view["bodies"].as_array().into_iter().flatten() {
        let tris = b["indices"].as_array().map_or(0, Vec::len) / 3;
        println!(
            "{}: {:.3} mm³, {tris} triangles",
            b["name"].as_str().unwrap_or(""),
            b["volume"].as_f64().unwrap_or(0.0)
        );
    }
    let errors: Vec<&str> = view["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| e.as_str())
        .collect();
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    if let Some(out) = flag(args, "--mech") {
        std::fs::write(out, view["mech"].to_string()).map_err(|e| format!("{out}: {e}"))?;
        println!("wrote {out}");
    }
    Ok(())
}

/// Reports the parts of a 3D bench that overlap at the start or meet as a joint moves.
fn check_cmd(args: &[String]) -> Result<(), String> {
    let path = Path::new((args.first()).ok_or("usage: lt check <project-dir | bench.json>")?);
    let shown = path.display();
    let mech = if path.is_dir() {
        app_core::Project::from_json(&read(&path.join("project.json"))?)
            .map_err(|e| format!("{shown}: {e}"))?
            .mech
            .ok_or_else(|| format!("{shown}: the project has no 3D bench"))?
    } else {
        serde_json::from_str(&read(path)?).map_err(|e| format!("{shown}: {e}"))?
    };
    let found = physics::collide::check(&mech)?;
    for o in &found.overlaps {
        println!("{} and {} overlap by {:.1} mm", o.a, o.b, o.depth_mm);
    }
    for h in &found.hits {
        let unit = if h.slide { " mm" } else { "°" };
        println!("{} at {:.1}{unit}: {} meets {}", h.joint, h.at, h.a, h.b);
    }
    for s in &found.skipped {
        println!("not checked: {s}");
    }
    match found.overlaps.len() + found.hits.len() {
        0 => println!("no collisions"),
        n => return Err(format!("{n} collision(s)")),
    }
    Ok(())
}

/// Reports what the project's drone can do; warnings are advice, not failures.
fn drone_cmd(args: &[String]) -> Result<(), String> {
    let dir = Path::new((args.first()).ok_or("usage: lt drone <project-dir>")?);
    let project = app_core::Project::from_json(&read(&dir.join("project.json"))?)?;
    let r = app_core::drone::report(&project)?;
    println!("mass {:.0} g", r.mass_kg * 1e3);
    println!(
        "full throttle: {:.1} N, {:.2} times the weight, {:.1} A",
        r.thrust_n, r.tw, r.full_a
    );
    if let Some(h) = &r.hover {
        println!(
            "hover: {:.0}% throttle, {:.0} rpm, {:.1} A at {:.1} V ({:.0} W), {:.1} min",
            h.throttle * 100.0,
            h.rpm,
            h.current_a,
            h.battery_v,
            h.power_w,
            h.flight_min
        );
    }
    println!("centre of mass off by {:.1} mm", r.cg_offset_mm);
    if let Some(c) = r.clearance_mm {
        println!("propeller clearance {c:.1} mm");
    }
    for w in &r.warnings {
        println!("warning: {w}");
    }
    Ok(())
}

/// Imports a robot. `package://name/…` is looked for in the folders above the URDF: in the
/// package's own (`name`) and next to it.
fn urdf_cmd(args: &[String]) -> Result<(), String> {
    let path = (args.first())
        .ok_or("usage: lt urdf <robot.urdf> [--mech bench.json] | <project-dir> --out <dir>")?;
    if Path::new(path).is_dir() {
        return urdf_export(
            Path::new(path),
            flag(args, "--out").ok_or("--out <dir> is missing")?,
        );
    }
    let text = read(Path::new(path))?;
    let full = std::fs::canonicalize(path).map_err(|e| format!("{path}: {e}"))?;
    let base = full.parent().unwrap_or(Path::new("/"));
    let robot = physics::urdf::import(&text, &mut |uri| {
        let Some(at) = uri.strip_prefix("package://") else {
            return std::fs::read(base.join(uri.strip_prefix("file://").unwrap_or(uri))).ok();
        };
        let (package, rest) = at.split_once('/')?;
        base.ancestors().find_map(|dir| {
            let own = dir.file_name().is_some_and(|n| n == package);
            let own = own.then(|| std::fs::read(dir.join(rest)).ok()).flatten();
            own.or_else(|| std::fs::read(dir.join(at)).ok())
        })
    })
    .map_err(|e| format!("{path}: {e}"))?;
    for b in &robot.mech.bodies {
        let held = if b.fixed { ", fixed" } else { "" };
        println!("body {}: {} kg{held}", b.id, b.mass_kg);
    }
    for j in &robot.mech.joints {
        println!("joint {}: {:?}, {} → {}", j.id, j.kind, j.a, j.b);
    }
    for n in &robot.notes {
        println!("note: {n}");
    }
    if let Some(out) = flag(args, "--mech") {
        let json = serde_json::to_string(&robot.mech).map_err(|e| e.to_string())?;
        std::fs::write(out, json).map_err(|e| format!("{out}: {e}"))?;
        println!("wrote {out}");
    }
    Ok(())
}

/// Writes the project's robot as a URDF and its meshes into `out`.
fn urdf_export(dir: &Path, out: &str) -> Result<(), String> {
    let project = app_core::Project::from_json(&read(&dir.join("project.json"))?)?;
    let mech = project.mech.ok_or("the project has no 3D bench")?;
    let robot = physics::urdf_out::export(&mech, &project.name)?;
    for (file, text) in &robot.files {
        let to = Path::new(out).join(file);
        let up = to.parent().expect("a file in a folder");
        std::fs::create_dir_all(up).map_err(|e| format!("{}: {e}", up.display()))?;
        std::fs::write(&to, text).map_err(|e| format!("{}: {e}", to.display()))?;
        println!("wrote {}", to.display());
    }
    for n in &robot.notes {
        println!("note: {n}");
    }
    Ok(())
}

/// Programs a real board: an Intel HEX into an Uno/Nano bootloader, a `.bin` into an ESP32.
fn flash_cmd(args: &[String]) -> Result<(), String> {
    let Some(file) = args.first().filter(|a| !a.starts_with("--")) else {
        let ports = flasher::ports();
        println!(
            "{}",
            if ports.is_empty() {
                "no serial ports".into()
            } else {
                ports.join("\n")
            }
        );
        return Ok(());
    };
    let port = flag(args, "--port").ok_or("missing --port (run `lt flash` to list ports)")?;
    let path = Path::new(file);
    if path.extension().is_some_and(|e| e == "bin") {
        flasher::flash_esp32(port, path)?;
    } else {
        let hex = std::fs::read_to_string(path).map_err(|e| format!("{file}: {e}"))?;
        let image = flasher::image_from_hex(&hex)?;
        let baud = flag(args, "--baud")
            .map_or(Ok(115_200), str::parse)
            .map_err(|e| format!("--baud: {e}"))?;
        flasher::flash_avr(port, baud, &image, |done, total| {
            eprint!(
                "\r{} {done}/{total} pages",
                if done * 2 <= total {
                    "writing"
                } else {
                    "verifying"
                }
            );
        })?;
        eprintln!();
    }
    println!("flashed {file} to {port}");
    Ok(())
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
    let tc = lt_cli::dev_toolchain_dir();
    if out.extension().is_some_and(|e| e == "hex") {
        lt_cli::build_avr_sketch(&tc, src, &out)?;
    } else {
        // The board variant (pin numbers, extra UARTs); UNO when not given.
        let defines = match flag(args, "--board") {
            Some(kind) => (app_core::parts::board(kind)
                .ok_or(format!("unknown board `{kind}`"))?)
            .defines
            .clone(),
            None => vec![],
        };
        lt_cli::build_sketch(&tc, src, &out, &defines)?;
    }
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
    let (project, firmware) = lt_cli::load_project(dir)?;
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
    let mech = project.mech.clone();
    let mut sim = Timeline::new(project, firmware, stimuli)?;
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
    if let (Some(m), Some(r)) = (&mech, &report.mech) {
        println!("--- bench ---");
        // What turns each joint, so a joint left free (its servo removed) is easy to see.
        for j in &m.joints {
            let gear = (m.gears.iter()).find(|g| g.b == j.id);
            let by = match (&j.servo, &j.motor, gear) {
                (Some(s), ..) => format!("servo {s}"),
                (_, Some(mt), _) => format!("motor {mt}"),
                (.., Some(g)) => format!("gear ×{} from {}", g.ratio, g.a),
                _ if j.kind == physics::JointKind::Fixed => "rigid".into(),
                _ => "free".into(),
            };
            let mut at = (r.joints_deg.get(&j.id).map(|d| format!(" at {d:.1}°")))
                .or_else(|| r.joints_mm.get(&j.id).map(|d| format!(" at {d:.1} mm")))
                .unwrap_or_default();
            if let Some(rpm) = r.joints_rpm.get(&j.id) {
                at += &format!(", {rpm:.1} rpm");
            }
            if let Some(nm) = r.joints_nm.get(&j.id) {
                at += &format!(", {nm:.3} N·m");
            }
            let kind = serde_json::to_value(j.kind).expect("kind serializes");
            println!(
                "joint {} ({}): {by}{at}",
                j.id,
                kind.as_str().unwrap_or("?")
            );
        }
        for mt in &m.mounts {
            let on = mt.body.as_ref().or(mt.joint.as_ref()).map_or("", |s| s);
            println!("mount {} on {on}", mt.part);
        }
        if let Some(f) = &r.flight {
            println!(
                "drone at {:.2?} m, {:.0}% throttle, {:.1} A at {:.1} V, {:.0} mAh used",
                f.offset,
                f.throttle * 100.0,
                f.current_a,
                f.battery_v,
                f.used_mah
            );
            for s in &f.steps {
                let time = |t: Option<f64>| t.map_or("never".into(), |t| format!("{t:.2} s"));
                println!(
                    "step to {:.2?} m: 90% {}, overshoot {:.0}%, settled {}, error {:.0} mm",
                    s.to,
                    time(s.rise_s),
                    s.overshoot_pct,
                    time(s.settled_s),
                    s.error_m * 1e3
                );
            }
        }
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
