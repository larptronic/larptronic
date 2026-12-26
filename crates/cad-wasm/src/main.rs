//! The web CAD module: the same OCCT executor as the desktop app, built with
//! Emscripten for a worker. `lt_cad_regen` takes a timeline (JSON) and returns the
//! CAD view's result (JSON, see `occt_bridge::regen_view`); the caller frees it with
//! `lt_cad_release`. One executor lives across calls, so edits reuse its shape cache.

use std::cell::RefCell;
use std::ffi::{CStr, CString, c_char};
use std::path::Path;

thread_local! {
    static EXECUTOR: RefCell<occt_bridge::Executor> = RefCell::new(occt_bridge::Executor::new());
}

/// # Safety
/// `timeline` is a NUL-terminated UTF-8 string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lt_cad_regen(timeline: *const c_char) -> *mut c_char {
    let text = unsafe { CStr::from_ptr(timeline) }.to_string_lossy();
    // shortcut: no file system, so STEP imports fail with their path; mount files into
    // Emscripten's FS once the web app can open them for the CAD view.
    let out =
        EXECUTOR.with(|ex| occt_bridge::regen_view(&mut ex.borrow_mut(), &text, Path::new("")));
    let json = out.unwrap_or_else(|e| serde_json::json!({"bodies": [], "errors": [e]}));
    CString::new(json.to_string())
        .expect("JSON has no NUL")
        .into_raw()
}

/// # Safety
/// `s` came from `lt_cad_regen` and is released once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lt_cad_release(s: *mut c_char) {
    drop(unsafe { CString::from_raw(s) });
}

fn main() {}
