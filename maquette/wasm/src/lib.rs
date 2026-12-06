//! Zero-import `wasm32-unknown-unknown` C-ABI surface for Maquette (`v0.9.0`).
//!
//! Compiles `Maq-Script` → Layer A lint observation, binary `.glb` with Toon
//! outline & UVs, or 4-view studio `.png` directly inside browsers, Cloudflare
//! Workers, Deno, or Node with zero WASI and zero JS runtime glue required.

use std::cell::RefCell;

use maquette::dsl;
use maquette::export::{self, OutlineConfig};
use maquette::lint::LintConfig;
use maquette::render::{self, RenderOptions, RenderView};

thread_local! {
    static RESULT_BUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Allocate `len` bytes inside linear memory for host→WASM script input.
#[unsafe(no_mangle)]
pub extern "C" fn maq_alloc(len: usize) -> *mut u8 {
    let mut buf = Vec::<u8>::with_capacity(len);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

/// Free a buffer previously allocated by [`maq_alloc`].
///
/// # Safety
/// `ptr` and `len` must match an allocation returned by `maq_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maq_dealloc(ptr: *mut u8, len: usize) {
    if !ptr.is_null() && len > 0 {
        unsafe {
            let _ = Vec::from_raw_parts(ptr, 0, len);
        }
    }
}

/// Pointer to the byte buffer written by the last `maq_eval_*` call.
#[unsafe(no_mangle)]
pub extern "C" fn maq_result_ptr() -> *const u8 {
    RESULT_BUF.with(|b| b.borrow().as_ptr())
}

/// Byte length of the buffer written by the last `maq_eval_*` call.
#[unsafe(no_mangle)]
pub extern "C" fn maq_result_len() -> usize {
    RESULT_BUF.with(|b| b.borrow().len())
}

/// Evaluate `Maq-Script` and store the compact Layer A lint observation UTF-8
/// string in the result buffer. Returns `0` on success, `1` on error.
///
/// # Safety
/// `(ptr, len)` must point to valid UTF-8 bytes in WASM linear memory.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maq_eval_lint(ptr: *const u8, len: usize, strict: u32) -> i32 {
    let script = unsafe { read_str(ptr, len) };
    match dsl::eval_script(script, strict != 0, &LintConfig::default()) {
        Ok(out) => {
            set_result(out.lint.compact.into_bytes());
            0
        }
        Err(e) => {
            set_result(e.to_string().into_bytes());
            1
        }
    }
}

/// Evaluate `Maq-Script` and store binary `.glb` bytes (with optional Toon
/// outline) in the result buffer. Returns `0` on success, `1` on error.
///
/// # Safety
/// `(ptr, len)` must point to valid UTF-8 bytes in WASM linear memory.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maq_eval_glb(ptr: *const u8, len: usize, strict: u32, outline: u32) -> i32 {
    let script = unsafe { read_str(ptr, len) };
    let out = match dsl::eval_script(script, strict != 0, &LintConfig::default()) {
        Ok(o) => o,
        Err(e) => {
            set_result(e.to_string().into_bytes());
            return 1;
        }
    };
    let outline_cfg = OutlineConfig {
        enabled: outline != 0,
        ..OutlineConfig::default()
    };
    match export::encode_glb_bytes(&out.grid, &out.palette, &outline_cfg) {
        Ok(bytes) => {
            set_result(bytes);
            0
        }
        Err(e) => {
            set_result(e.to_string().into_bytes());
            1
        }
    }
}

/// Evaluate `Maq-Script` and store a 4-view `quad` studio `.png` in the
/// result buffer. Returns `0` on success, `1` on error.
///
/// # Safety
/// `(ptr, len)` must point to valid UTF-8 bytes in WASM linear memory.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maq_eval_quad_png(ptr: *const u8, len: usize, size: u32) -> i32 {
    let script = unsafe { read_str(ptr, len) };
    let out = match dsl::eval_script(script, false, &LintConfig::default()) {
        Ok(o) => o,
        Err(e) => {
            set_result(e.to_string().into_bytes());
            return 1;
        }
    };
    let dim = size.clamp(64, 1024);
    let opts = RenderOptions {
        width: dim,
        height: dim,
        view: RenderView::Quad,
        outline: true,
        ..RenderOptions::default()
    };
    match render::render_to_rgba(&out.grid, &out.palette, &opts)
        .and_then(|rgba| render::encode_png_bytes(&rgba, dim, dim))
    {
        Ok(bytes) => {
            set_result(bytes);
            0
        }
        Err(e) => {
            set_result(e.to_string().into_bytes());
            1
        }
    }
}

unsafe fn read_str<'a>(ptr: *const u8, len: usize) -> &'a str {
    if ptr.is_null() || len == 0 {
        return "";
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
    std::str::from_utf8(slice).unwrap_or("")
}

fn set_result(bytes: Vec<u8>) {
    RESULT_BUF.with(|b| {
        *b.borrow_mut() = bytes;
    });
}
