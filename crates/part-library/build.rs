// Embeds the core pack (packs/core) so native and WASM builds share the same part data.
use std::{env, fs, path::Path};

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packs/core");
    println!("cargo:rerun-if-changed={}", dir.display());
    println!("cargo:rerun-if-changed={}", dir.join("parts").display());
    let mut files: Vec<_> = fs::read_dir(dir.join("parts"))
        .expect("packs/core/parts")
        .map(|e| e.expect("dir entry").path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    let mut out = format!(
        "pub const META: &str = include_str!({:?});\npub const FILES: &[(&str, &str)] = &[\n",
        dir.join("pack.json").canonicalize().expect("pack.json")
    );
    for f in files {
        println!("cargo:rerun-if-changed={}", f.display());
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        out += &format!(
            "    ({name:?}, include_str!({:?})),\n",
            f.canonicalize().unwrap()
        );
    }
    out += "];\n";
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("core_pack.rs"),
        out,
    )
    .unwrap();
}
