//! Compiles the C++ executor against an installed OpenCascade (headers in
//! `OCCT_INCLUDE_DIR`, default /usr/include/opencascade; libraries in
//! `OCCT_LIB_DIR` or the system path). Without OCCT the crate builds a stub
//! whose every op fails with a message, unless `LT_REQUIRE_OCCT` is set (CI).
//! For the web (target wasm32-unknown-emscripten) it links the static OCCT that
//! `scripts/build-occt-wasm.sh` builds, with wasm exceptions.
//! shortcut: uses a system OCCT (Ubuntu's libocct-*-dev 7.6); build OCCT from
//! source for macOS/Windows installers.

use std::path::PathBuf;

const LIBS: &[&str] = &[
    "TKernel",
    "TKMath",
    "TKG2d",
    "TKG3d",
    "TKGeomBase",
    "TKBRep",
    "TKGeomAlgo",
    "TKTopAlgo",
    "TKFillet",
    "TKPrim",
    "TKBO",
    "TKMesh",
    "TKXSBase",
];
/// STEP translator libraries: OCCT 7.8 merged the four `TKSTEP*` into `TKDESTEP`.
const STEP_LIBS_76: &[&str] = &["TKSTEPBase", "TKSTEPAttr", "TKSTEP209", "TKSTEP"];
const STEP_LIBS_78: &[&str] = &["TKDE", "TKDESTEP"];

/// (major, minor) from `Standard_Version.hxx`.
fn occt_version(inc: &std::path::Path) -> Option<(u32, u32)> {
    let text = std::fs::read_to_string(inc.join("Standard_Version.hxx")).ok()?;
    let get = |name: &str| {
        text.lines().find_map(|l| {
            let mut w = l.split_whitespace();
            (w.next() == Some("#define") && w.next() == Some(name))
                .then(|| w.next()?.parse().ok())
                .flatten()
        })
    };
    Some((get("OCC_VERSION_MAJOR")?, get("OCC_VERSION_MINOR")?))
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(occt)");
    println!("cargo:rerun-if-changed=cpp/executor.cpp");
    println!("cargo:rerun-if-changed=../../target/occt-compat");
    for v in ["OCCT_INCLUDE_DIR", "OCCT_LIB_DIR", "LT_REQUIRE_OCCT"] {
        println!("cargo:rerun-if-env-changed={v}");
    }
    let inc = PathBuf::from(
        std::env::var("OCCT_INCLUDE_DIR").unwrap_or_else(|_| "/usr/include/opencascade".into()),
    );
    // Ubuntu's 7.6.3 packages miss this header; scripts/occt-dev.sh fetches it here.
    let compat = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/occt-compat");
    let aliased = "NCollection_AliasedArray.hxx";
    let missing = if !inc.join("Standard.hxx").exists() {
        Some(format!(
            "OpenCascade headers not found in {}",
            inc.display()
        ))
    } else if !inc.join("STEPControl_Writer.hxx").exists() {
        Some("OpenCascade data exchange headers not found (libocct-data-exchange-dev)".into())
    } else if !inc.join(aliased).exists() && !compat.join(aliased).exists() {
        Some(format!("{aliased} is missing (run scripts/occt-dev.sh)"))
    } else {
        None
    };
    if let Some(why) = missing {
        if std::env::var_os("LT_REQUIRE_OCCT").is_some() {
            panic!("{why}");
        }
        println!("cargo:warning={why}: the CAD executor is a stub");
        return;
    }
    let web = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("emscripten");
    let mut cpp = cc::Build::new();
    cpp.cpp(true)
        .std("c++17")
        .include(&inc)
        .include(&compat)
        .warnings(false)
        .file("cpp/executor.cpp");
    if web {
        // OCCT reports failures as C++ exceptions; the whole module must agree on how.
        cpp.flag("-fwasm-exceptions");
    }
    cpp.compile("lt_occt");
    if let Ok(dir) = std::env::var("OCCT_LIB_DIR") {
        println!("cargo:rustc-link-search=native={dir}");
    }
    let version = occt_version(&inc).unwrap_or_else(|| {
        panic!(
            "cannot read the OCCT version from {}/Standard_Version.hxx",
            inc.display()
        )
    });
    let step = if version >= (7, 8) {
        STEP_LIBS_78
    } else {
        STEP_LIBS_76
    };
    // Static toolkits need the ones they use after them, and TKFillet uses TKBool and
    // TKShHealing, which the shared libraries bring along.
    let extra: &[&str] = if web { &["TKBool", "TKShHealing"] } else { &[] };
    for l in LIBS.iter().chain(step).chain(extra) {
        println!(
            "cargo:rustc-link-lib={}={l}",
            if web { "static" } else { "dylib" }
        );
    }
    println!("cargo:rustc-cfg=occt");
}
