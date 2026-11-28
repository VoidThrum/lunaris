//! What the tray (qt_app.cpp, a QSystemTrayIcon with a QMenu) asks of the
//! helper: whether an agent is connected, its web page, and its restart.
//! Plain C functions: the tray is C++ that runs on the Qt thread.

use std::sync::atomic::Ordering;

/// Whether an agent lets this helper answer now (the tray shows itself).
#[no_mangle]
pub extern "C" fn lunaris_helper_connected() -> bool {
    crate::helper::CONNECTED.load(Ordering::SeqCst)
}

/// Writes the agent's web page (UTF-8, no terminating zero) into `buf`
/// when it fits in `len` bytes; returns its length (0: none).
///
/// # Safety
/// `buf` must point at `len` writable bytes (or `len` be 0).
#[no_mangle]
pub unsafe extern "C" fn lunaris_helper_web_url(buf: *mut u8, len: usize) -> usize {
    let Some(url) = crate::pending::web_url() else { return 0 };
    let bytes = url.as_bytes();
    if !buf.is_null() && bytes.len() <= len {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf, bytes.len());
    }
    bytes.len()
}

/// The tray's "Restart the agent".
#[no_mangle]
pub extern "C" fn lunaris_helper_restart() {
    tracing::info!("Asking the agent to restart");
    crate::pending::restart_agent();
}

/// Whether the chat can be written in now (the tray offers its window).
#[no_mangle]
pub extern "C" fn lunaris_helper_chat_available() -> bool {
    crate::pending::chat_available()
}

/// The chat lines that came since the last call: a JSON array (UTF-8,
/// zero-terminated) to give back to [`lunaris_helper_string_free`], or
/// null when there are none.
#[no_mangle]
pub extern "C" fn lunaris_helper_chat_take() -> *mut std::os::raw::c_char {
    crate::pending::take_chat_json()
        .and_then(|json| std::ffi::CString::new(json).ok())
        .map_or(std::ptr::null_mut(), std::ffi::CString::into_raw)
}

/// Frees a string of [`lunaris_helper_chat_take`].
///
/// # Safety
/// `s` must be null or a pointer that function returned, freed once.
#[no_mangle]
pub unsafe extern "C" fn lunaris_helper_string_free(s: *mut std::os::raw::c_char) {
    if !s.is_null() {
        drop(std::ffi::CString::from_raw(s));
    }
}

/// The person here wrote `text` in the chat, or offers the file at
/// `file_path` (either may be null or empty).
///
/// # Safety
/// `text` and `file_path` must each be null or a zero-terminated string.
#[no_mangle]
pub unsafe extern "C" fn lunaris_helper_chat_send(text: *const std::os::raw::c_char, file_path: *const std::os::raw::c_char) {
    let read = |p: *const std::os::raw::c_char| {
        if p.is_null() {
            String::new()
        } else {
            std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    };
    let (text, path) = (read(text), read(file_path));
    crate::pending::send_chat(text, Some(path).filter(|p| !p.is_empty()));
}
