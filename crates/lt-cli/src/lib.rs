//! Sketch compilation for fast mode with a host clang (desktop sidecar path, ADR-014).
//! Shared by the `lt` CLI and the Tauri desktop backend.

use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Deserialize)]
struct Flags {
    compile: Vec<String>,
    link: Vec<String>,
}

/// Default toolchain location for development checkouts; packaged apps pass their resource dir.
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
/// Returns clang's diagnostics on failure.
pub fn build_sketch(tc: &Path, src: &Path, out: &Path) -> Result<(), String> {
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
    // shortcut: no Arduino prototype generation; functions must be declared before use.
    let output = Command::new(std::env::var("LT_CLANG").unwrap_or_else(|_| "clang++".into()))
        .args(&flags.compile)
        .arg("-I")
        .arg(tc.join("include"))
        .args(["-x", "c++"])
        .arg(src)
        .args(["-x", "none"])
        .arg(tc.join("runtime/arduino.cpp"))
        .args(&flags.link)
        .arg("-o")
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
