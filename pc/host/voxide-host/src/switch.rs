//! One window for both games. The one-player and the splitscreen game are two
//! builds of the same source, each also a library beside the program
//! (`voxide-one.so`, `voxide-split.so`; `host/voxide-program`). Changing over
//! loads the other one into this process and hands it the window.
//!
//! A game's statics must start out fresh every time, and a library that is
//! already loaded is not loaded again. So each time a copy of the file, in
//! memory only, is loaded. The game left behind stays where it stopped, below on
//! the stack; its host is dropped, what is left of it is its statics.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::os::fd::AsRawFd;
use std::path::Path;

/// The library's entry: arguments, the window, and how many games lie below.
pub type Entry = unsafe extern "C" fn(usize, *const *const c_char, *mut c_void, u32) -> !;
/// Its name in the library.
pub const ENTRY: &CStr = c"voxide_program";
/// Games left behind before the program is started anew instead, for the sake of
/// the stack and the memory.
const MOST: u32 = 100;

static mut DEPTH: u32 = 0;

extern "C" {
    fn dlopen(path: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(lib: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
    fn memfd_create(name: *const c_char, flags: u32) -> c_int;
}
const RTLD_NOW: c_int = 2; // and local: the two games share names

/// This game was loaded by another, which leaves it `window`.
///
/// # Safety
/// `window` is an SDL window nobody else uses, or null.
pub unsafe fn loaded(window: *mut c_void, depth: u32) {
    DEPTH = depth;
    crate::sdl::hand_over(window);
}

/// Load the game in `file`; None if it cannot be.
pub fn load(file: &Path) -> Option<Entry> {
    if unsafe { DEPTH } >= MOST {
        return None;
    }
    let mut from = std::fs::File::open(file).ok()?;
    let lib = unsafe {
        let fd = memfd_create(c"voxide".as_ptr(), 1); // closed on exec
        if fd < 0 {
            return None;
        }
        let mut copy = <std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(fd);
        std::io::copy(&mut from, &mut copy).ok()?;
        let path = CString::new(format!("/proc/self/fd/{}", copy.as_raw_fd())).ok()?;
        dlopen(path.as_ptr(), RTLD_NOW)
    };
    let entry = if lib.is_null() { lib } else { unsafe { dlsym(lib, ENTRY.as_ptr()) } };
    if entry.is_null() {
        eprintln!("{}: {}", file.display(), unsafe { CStr::from_ptr(dlerror()) }.to_string_lossy());
        return None;
    }
    // SAFETY: the symbol is ours, of this type.
    Some(unsafe { std::mem::transmute::<*mut c_void, Entry>(entry) })
}

/// Play it. The caller has dropped its host.
pub fn enter(entry: Entry, args: &[String], window: *mut c_void) -> ! {
    let args: Vec<CString> = args.iter().filter_map(|a| CString::new(a.as_str()).ok()).collect();
    let list: Vec<*const c_char> = args.iter().map(|a| a.as_ptr()).collect();
    unsafe { entry(list.len(), list.as_ptr(), window, DEPTH + 1) }
}
