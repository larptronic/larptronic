//! Sketch compilation for fast mode with a host clang (desktop sidecar path, ADR-014).
//! Shared by the `lt` CLI and the Tauri desktop backend.

use app_core::{Firmware, Project};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Deserialize)]
struct Flags {
    compile: Vec<String>,
    link: Vec<String>,
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// A project directory and its boards' firmware (`firmware/<board>/`), sketches built as needed.
pub fn load_project(dir: &Path) -> Result<(Project, BTreeMap<String, Firmware>), String> {
    let project = Project::from_json(&read(&dir.join("project.json"))?)?;
    let tc = dev_toolchain_dir();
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
                wasm: micropython(&tc)?,
                script: Some(read(&script)?),
            };
            firmware.insert(part.id.clone(), fw);
        } else if sketch.exists() {
            // A board's `accurate` parameter builds the sketch for the ATmega328P instead of wasm.
            let accurate = project.param(part, "accurate") >= 0.5;
            let ext = if accurate { "hex" } else { "wasm" };
            let out = dir.join(".build").join(format!("{}.{ext}", part.id));
            let board = project.def(&part.kind).and_then(|d| d.board.as_ref());
            if accurate && board.is_some_and(|b| b.mcu != "ATmega328P") {
                // Checked before building: the 328P core would fail on the board's own pins first.
                return Err(format!(
                    "{}: accurate mode supports ATmega328P boards only",
                    part.id
                ));
            }
            if accurate {
                build_avr_sketch(&tc, &sketch, &out)?;
            } else {
                build_sketch(&tc, &sketch, &out, board.map_or(&[], |b| &b.defines))?;
            }
            let fw = std::fs::read(&out).map_err(|e| e.to_string())?;
            firmware.insert(part.id.clone(), fw.into());
        }
    }
    Ok((project, firmware))
}

/// Default toolchain location for development checkouts; packaged apps pass their resource dir.
/// Regenerates a CAD timeline (JSON) on the executor. Import paths are resolved
/// against `base`. Returns the executor with every body that came out, and one
/// "feature: message" per failed feature; a timeline that does not parse or plan
/// is an error.
pub fn cad_regen(text: &str, base: &Path) -> Result<(occt_bridge::Executor, Vec<String>), String> {
    let report = |errs: Vec<cad_kernel::timeline::FeatureError>| {
        errs.iter()
            .map(|e| format!("{}: {}", e.feature, e.message))
            .collect::<Vec<_>>()
    };
    let timeline: cad_kernel::Timeline = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut program = timeline.regen_plan(0).map_err(|e| report(e).join("\n"))?;
    for op in &mut program.ops {
        if let cad_kernel::Op::ImportStep { path: p, .. } = op {
            *p = base.join(&*p).to_string_lossy().into_owned();
        }
    }
    let mut ex = occt_bridge::Executor::new();
    let errors = ex.run(&program).err().map(report).unwrap_or_default();
    Ok((ex, errors))
}

pub fn dev_toolchain_dir() -> PathBuf {
    std::env::var_os("LT_TOOLCHAIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../toolchain"))
}

/// The MicroPython interpreter firmware built by `scripts/build-micropython.sh`.
pub fn micropython(tc: &Path) -> Result<Vec<u8>, String> {
    let path = tc.join("micropython/micropython.wasm");
    std::fs::read(&path)
        .map_err(|e| format!("{}: {e} (run scripts/build-micropython.sh)", path.display()))
}

/// Compiles `src` (an .ino/.cpp sketch) against the HAL in `toolchain` into fast-mode wasm at `out`.
/// `defines` are the board variant's symbols (`Board::defines`). Returns clang's diagnostics on failure.
pub fn build_sketch(tc: &Path, src: &Path, out: &Path, defines: &[String]) -> Result<(), String> {
    let flags_path = tc.join("flags.json");
    let flags: Flags = serde_json::from_str(
        &std::fs::read_to_string(&flags_path)
            .map_err(|e| format!("{}: {e}", flags_path.display()))?,
    )
    .map_err(|e| format!("{}: {e}", flags_path.display()))?;
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    // Write to a unique temp file, then rename: concurrent runs never read a half-written module.
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let tmp = out.with_extension(format!(
        "{}-{}.tmp",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let clang = std::env::var("LT_CLANG").unwrap_or_else(|_| "clang++".into());
    let run = |cmd: &mut Command, what: &str| -> Result<(), String> {
        let output = cmd.output().map_err(|e| {
            format!("cannot start {clang} (install clang + lld, or set LT_CLANG): {e}")
        })?;
        if output.status.success() {
            return Ok(());
        }
        let _ = std::fs::remove_file(&tmp);
        Err(format!(
            "{what} failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ))
    };
    // Compile and link separately: with -O on the link line, clang's wasm driver runs any
    // wasm-opt it finds in PATH, so the same sketch would build differently per machine.
    let (sketch_o, runtime_o) = (tmp.with_extension("sketch.o"), tmp.with_extension("rt.o"));
    // shortcut: no Arduino prototype generation; functions must be declared before use.
    let compile = |src: &Path, obj: &Path| {
        let mut cmd = Command::new(&clang);
        cmd.args(&flags.compile)
            .arg("-I")
            .arg(tc.join("include"))
            .arg("-I")
            .arg(tc.join("libraries"))
            .args(defines.iter().map(|d| format!("-D{d}")))
            .args(["-x", "c++", "-c"])
            .arg(src)
            .arg("-o")
            .arg(obj);
        cmd
    };
    let result = run(
        &mut compile(src, &sketch_o),
        &format!("compiling {}", src.display()),
    )
    .and_then(|()| {
        run(
            &mut compile(&tc.join("runtime/arduino.cpp"), &runtime_o),
            "compiling the runtime",
        )
    })
    .and_then(|()| {
        let mut link = Command::new(&clang);
        link.args(["--target=wasm32", "-nostdlib"])
            .arg(&sketch_o)
            .arg(&runtime_o)
            .args(&flags.link)
            .arg("-o")
            .arg(&tmp);
        run(&mut link, "linking")
    });
    let _ = std::fs::remove_file(&sketch_o);
    let _ = std::fs::remove_file(&runtime_o);
    result?;
    std::fs::rename(&tmp, out).map_err(|e| format!("{}: {e}", out.display()))
}

/// Builds a sketch for accurate mode: against the clean-room core in `toolchain/avr`, or, when
/// that fails (a library only the real Arduino ecosystem has, say) and an `arduino-cli` is
/// installed, with arduino-cli and its own AVR core and libraries.
pub fn build_avr_sketch(tc: &Path, src: &Path, out: &Path) -> Result<(), String> {
    let err = match build_avr_clean_room(tc, src, out) {
        Ok(()) => return Ok(()),
        Err(e) => e,
    };
    match arduino_cli() {
        Some(cli) => build_with_arduino_cli(&cli, src, out)
            .map_err(|e| format!("{err}\n\nretried with {cli}: {e}")),
        None => Err(format!(
            "{err}\n(install arduino-cli, or set LT_ARDUINO_CLI, to build with Arduino libraries)"
        )),
    }
}

/// `LT_ARDUINO_CLI`, else `arduino-cli` if it runs.
fn arduino_cli() -> Option<String> {
    if let Some(cli) = std::env::var_os("LT_ARDUINO_CLI") {
        return Some(cli.to_string_lossy().into_owned());
    }
    let ok = Command::new("arduino-cli").arg("version").output();
    ok.is_ok_and(|o| o.status.success())
        .then(|| "arduino-cli".into())
}

/// `arduino-cli compile` in a scratch sketch folder next to `out`; copies the `.ino.hex` out.
/// shortcut: always the Uno FQBN (accurate mode runs ATmega328P boards only, and a Nano's
/// application image is the same); pass the board's FQBN when other MCUs get accurate mode.
fn build_with_arduino_cli(cli: &str, src: &Path, out: &Path) -> Result<(), String> {
    let work = out.with_extension(format!("arduino-cli.{}", std::process::id()));
    let sketch = work.join("sketch");
    std::fs::create_dir_all(&sketch).map_err(|e| format!("{}: {e}", sketch.display()))?;
    let result = std::fs::copy(src, sketch.join("sketch.ino"))
        .map_err(|e| format!("{}: {e}", src.display()))
        .and_then(|_| {
            let o = Command::new(cli)
                .args(["compile", "--fqbn", "arduino:avr:uno", "--output-dir"])
                .arg(work.join("out"))
                .arg(&sketch)
                .output()
                .map_err(|e| format!("cannot start {cli}: {e}"))?;
            if !o.status.success() {
                return Err(format!(
                    "{}{}",
                    String::from_utf8_lossy(&o.stdout),
                    String::from_utf8_lossy(&o.stderr)
                ));
            }
            std::fs::copy(work.join("out/sketch.ino.hex"), out)
                .map(|_| ())
                .map_err(|e| format!("arduino-cli left no sketch.ino.hex: {e}"))
        });
    let _ = std::fs::remove_dir_all(&work);
    result
}

/// Compiles `src` against the AVR Arduino core in `toolchain/avr` into Intel HEX at `out`, for
/// accurate mode (ATmega328P, 16 MHz). Needs avr-gcc + avr-libc (`LT_AVR_GCC` overrides).
fn build_avr_clean_room(tc: &Path, src: &Path, out: &Path) -> Result<(), String> {
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let gcc = std::env::var("LT_AVR_GCC").unwrap_or_else(|_| "avr-g++".into());
    let elf = out.with_extension(format!("{}.elf", std::process::id()));
    let tmp = elf.with_extension("hex.tmp");
    let run = |cmd: &mut Command, what: &str| -> Result<(), String> {
        let output = cmd
            .output()
            .map_err(|e| format!("cannot start {what} (install gcc-avr + avr-libc): {e}"))?;
        if output.status.success() {
            return Ok(());
        }
        Err(format!(
            "{what} failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ))
    };
    let avr = tc.join("avr");
    // shortcut: no Arduino prototype generation, as in fast mode.
    let result = run(
        Command::new(&gcc)
            .args([
                "-mmcu=atmega328p",
                "-DF_CPU=16000000UL",
                "-Os",
                "-std=gnu++17",
            ])
            .args(["-fno-exceptions", "-fno-rtti", "-fno-threadsafe-statics"])
            .args([
                "-ffunction-sections",
                "-fdata-sections",
                "-Wl,--gc-sections",
            ])
            .arg("-I")
            .arg(&avr)
            .arg("-I")
            .arg(tc.join("libraries"))
            .args(["-include", "Arduino.h", "-x", "c++"])
            .arg(src)
            .arg(avr.join("core.cpp"))
            .arg("-o")
            .arg(&elf),
        &format!("compiling {}", src.display()),
    )
    .and_then(|()| {
        run(
            Command::new(gcc.replace("g++", "objcopy"))
                .args(["-O", "ihex", "-R", ".eeprom"])
                .arg(&elf)
                .arg(&tmp),
            "avr-objcopy",
        )
    });
    let _ = std::fs::remove_file(&elf);
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, out).map_err(|e| format!("{}: {e}", out.display()))
}
