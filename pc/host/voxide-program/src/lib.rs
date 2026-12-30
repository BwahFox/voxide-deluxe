//! A game as a library (`voxide_host::switch`).
#![cfg(target_os = "linux")]

use std::ffi::{c_char, c_void, CStr};

/// # Safety
/// Called once per loaded copy, by `voxide_host::switch::enter`.
#[no_mangle]
pub unsafe extern "C" fn voxide_program(n: usize, args: *const *const c_char, window: *mut c_void, depth: u32) -> ! {
    let args: Vec<String> =
        (0..n).map(|i| CStr::from_ptr(*args.add(i)).to_string_lossy().into_owned()).collect();
    voxide_host::switch::loaded(window, depth);
    voxide_native::run_cli(&args, "voxide-pc");
    std::process::exit(0)
}
