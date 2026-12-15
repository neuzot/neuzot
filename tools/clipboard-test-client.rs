//! Synthetic clipboard peer used only inside test-clipboard-boundaries.sh.
use std::{
    ffi::{CStr, CString, c_char, c_void},
    path::Path,
    time::{Duration, Instant},
};
type Ptr = *mut c_void;
#[link(name = "libX11.so.6", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn XOpenDisplay(name: *const c_char) -> Ptr;
    fn XDefaultRootWindow(display: Ptr) -> usize;
    fn XCreateSimpleWindow(
        display: Ptr,
        parent: usize,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        border_width: u32,
        border: usize,
        background: usize,
    ) -> usize;
    fn XInternAtom(display: Ptr, name: *const c_char, only_if_exists: i32) -> usize;
    fn XSetSelectionOwner(display: Ptr, selection: usize, owner: usize, time: usize) -> i32;
    fn XGetSelectionOwner(display: Ptr, selection: usize) -> usize;
}

fn claim_without_reply() {
    // Be a real owner but do not process TARGETS or transfer events.
    unsafe {
        let display = XOpenDisplay(std::ptr::null());
        assert!(!display.is_null());
        let window = XCreateSimpleWindow(display, XDefaultRootWindow(display), 0, 0, 1, 1, 0, 0, 0);
        let selection = XInternAtom(display, c"CLIPBOARD".as_ptr(), 0);
        XSetSelectionOwner(display, selection, window, 0);
        assert_eq!(XGetSelectionOwner(display, selection), window);
    }
    std::fs::write("/tmp/claimed", []).unwrap();
    std::thread::sleep(Duration::from_secs(6));
}
#[repr(C)]
struct Entry {
    target: *const c_char,
    flags: u32,
    info: u32,
}

#[link(name = "libgtk-3.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn gtk_init_check(argc: *mut i32, argv: *mut *mut *mut c_char) -> i32;
    fn gtk_clipboard_get(atom: Ptr) -> Ptr;
    fn gtk_clipboard_set_text(cb: Ptr, text: *const c_char, len: i32);
    fn gtk_clipboard_wait_for_text(cb: Ptr) -> *const c_char;
    fn gtk_clipboard_set_with_data(
        cb: Ptr,
        targets: *const Entry,
        count: u32,
        get: unsafe extern "C" fn(Ptr, Ptr, u32, Ptr),
        clear: unsafe extern "C" fn(Ptr, Ptr),
        user_data: Ptr,
    ) -> i32;
    fn gtk_selection_data_set_text(data: Ptr, text: *const c_char, len: i32) -> i32;
    fn gtk_main();
}
#[link(name = "libgdk-3.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn gdk_atom_intern_static_string(s: *const c_char) -> Ptr;
}

unsafe extern "C" fn slow(_: Ptr, data: Ptr, _: u32, _: Ptr) {
    let _ = std::fs::write("/tmp/reading", []);
    let until = Instant::now() + Duration::from_secs(6);
    while !Path::new("/tmp/release").exists() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    unsafe {
        gtk_selection_data_set_text(data, c"late-B".as_ptr(), -1);
    }
    let _ = std::fs::write("/tmp/finished", []);
}

unsafe extern "C" fn clear(_: Ptr, _: Ptr) {}

fn main() {
    assert_eq!(
        std::env::var("XDG_RUNTIME_DIR").as_deref(),
        Ok("/tmp/runtime")
    );
    assert_eq!(std::env::var("HOME").as_deref(), Ok("/home/agent"));
    if std::env::args().nth(1).as_deref() == Some("--no-targets") {
        return claim_without_reply();
    }
    unsafe {
        assert_ne!(
            gtk_init_check(std::ptr::null_mut(), std::ptr::null_mut()),
            0
        );
        let cb = gtk_clipboard_get(gdk_atom_intern_static_string(c"CLIPBOARD".as_ptr()));
        match std::env::args().nth(1).as_deref() {
            Some("--slow") => {
                let target = Entry {
                    target: c"UTF8_STRING".as_ptr(),
                    flags: 0,
                    info: 0,
                };
                assert_ne!(
                    gtk_clipboard_set_with_data(cb, &target, 1, slow, clear, std::ptr::null_mut()),
                    0
                );
                gtk_main();
            }
            Some(text) => {
                let s = CString::new(text).unwrap();
                gtk_clipboard_set_text(cb, s.as_ptr(), -1);
                gtk_main();
            }
            None => {
                let text = gtk_clipboard_wait_for_text(cb);
                if text.is_null() {
                    std::process::exit(2);
                }
                print!("{}", CStr::from_ptr(text).to_str().unwrap());
            }
        }
    }
}
