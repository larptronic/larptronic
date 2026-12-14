//! Sketch compilation for fast mode with a host clang (desktop sidecar path, ADR-014).
//! Shared by the `lt` CLI and the Tauri desktop backend.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

/// Default toolchain location for development checkouts; packaged apps pass their resource dir.
pub fn dev_toolchain_dir() -> PathBuf {
    std::env::var_os("LT_TOOLCHAIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../toolchain"))
}

/// Compiles `src` (an .ino/.cpp sketch) against the HAL in `toolchain` into fast-mode wasm at `out`.
/// Returns clang's diagnostics on failure.
pub fn build_sketch(tc: &Path, src: &Path, out: &Path) -> Result<(), String> {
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
    // shortcut: no Arduino prototype generation; functions must be declared before use.
    let output = Command::new(std::env::var("LT_CLANG").unwrap_or_else(|_| "clang++".into()))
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
        .output()
        .map_err(|e| format!("cannot start clang++ (install clang + lld, or set LT_CLANG): {e}"))?;
    if !output.status.success() {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!(
            "compiling {} failed:\n{}",
            src.display(),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    std::fs::rename(&tmp, out).map_err(|e| format!("{}: {e}", out.display()))
}
