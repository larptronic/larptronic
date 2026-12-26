//! Emscripten link settings for the web CAD module (`scripts/build-cad-wasm.sh`).
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("emscripten") {
        return;
    }
    for arg in [
        "-fwasm-exceptions",
        // emcc links as C; the executor and OCCT need the C++ runtime.
        "-lc++",
        "-lc++abi",
        "-sMODULARIZE=1",
        "-sEXPORT_ES6=1",
        "-sEXPORT_NAME=createCad",
        "-sENVIRONMENT=web,worker,node",
        "-sALLOW_MEMORY_GROWTH=1",
        // OCCT keeps large objects on the stack in its intersectors; Emscripten's 64 KB
        // default overflows into the heap silently.
        "-sSTACK_SIZE=8MB",
        "-sEXPORTED_FUNCTIONS=_lt_cad_regen,_lt_cad_release,_malloc,_free",
        "-sEXPORTED_RUNTIME_METHODS=UTF8ToString,stringToNewUTF8",
    ] {
        println!("cargo:rustc-link-arg={arg}");
    }
}
