//! Compiles the C++ executor against an installed OpenCascade (headers in
//! `OCCT_INCLUDE_DIR`, default /usr/include/opencascade; libraries in
//! `OCCT_LIB_DIR` or the system path). Without OCCT the crate builds a stub
//! whose every op fails with a message, unless `LT_REQUIRE_OCCT` is set (CI).
//! shortcut: uses a system OCCT (Ubuntu's libocct-*-dev 7.6); build OCCT from
//! source for macOS/Windows installers and Emscripten for the web.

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
    "TKPrim",
    "TKBO",
    "TKMesh",
    "TKXSBase",
    "TKSTEPBase",
    "TKSTEPAttr",
    "TKSTEP209",
    "TKSTEP",
];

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
    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .include(&inc)
        .include(&compat)
        .warnings(false)
        .file("cpp/executor.cpp")
        .compile("lt_occt");
    if let Ok(dir) = std::env::var("OCCT_LIB_DIR") {
        println!("cargo:rustc-link-search=native={dir}");
    }
    for l in LIBS {
        println!("cargo:rustc-link-lib=dylib={l}");
    }
    println!("cargo:rustc-cfg=occt");
}
