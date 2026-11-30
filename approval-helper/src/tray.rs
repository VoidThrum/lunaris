//! What the tray (qt_app.cpp, a QSystemTrayIcon with a QMenu) asks of the
//! helper: whether an agent is connected, the window, disconnecting, restarting.
//! Plain C functions: the tray is C++ that runs on the Qt thread.

use std::sync::atomic::Ordering;

/// Whether an agent lets this helper answer now (the tray shows itself).
#[no_mangle]
pub extern "C" fn lunaris_helper_connected() -> bool {
    crate::helper::CONNECTED.load(Ordering::SeqCst)
}

/// Whether somebody is in control (the tray's icon blinks), and who: into
/// `text`, UTF-8 with an end, at most `room` bytes.
///
/// # Safety
/// `text` points to `room` bytes.
#[no_mangle]
pub unsafe extern "C" fn lunaris_helper_controller(text: *mut u8, room: usize) -> bool {
    put(&crate::pending::controller(), text, room)
}

/// Whether a terminal is open, and whose: the same way.
///
/// # Safety
/// `text` points to `room` bytes.
#[no_mangle]
pub unsafe extern "C" fn lunaris_helper_terminal(text: *mut u8, room: usize) -> bool {
    put(&crate::pending::terminal(), text, room)
}

/// # Safety
/// `text` points to `room` bytes.
unsafe fn put(who: &str, text: *mut u8, room: usize) -> bool {
    if room > 0 {
        let mut n = who.len().min(room - 1);
        while !who.is_char_boundary(n) {
            n -= 1;
        }
        std::ptr::copy_nonoverlapping(who.as_ptr(), text, n);
        *text.add(n) = 0;
    }
    !who.is_empty()
}

/// The tray's "Restart the agent".
#[no_mangle]
pub extern "C" fn lunaris_helper_restart() {
    tracing::info!("Asking the agent to restart");
    crate::pending::restart_agent();
}

/// And this program itself (renew.rs; Linux).
#[no_mangle]
pub extern "C" fn lunaris_helper_renew() {
    crate::renew::start_again(false);
}

/// The tray's "Disconnect": whoever controls this computer now.
#[no_mangle]
pub extern "C" fn lunaris_helper_disconnect() {
    crate::pending::control(r#"{"cmd":"disconnect"}"#);
}

/// The window is asked for (the tray, or the program started again).
pub static SHOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[no_mangle]
pub extern "C" fn lunaris_helper_show() {
    SHOW.store(true, Ordering::SeqCst);
}

/// The note a second start leaves for the one that runs, in a folder of this
/// user only.
fn note() -> Option<std::path::PathBuf> {
    let dir = std::env::var_os(if cfg!(windows) { "LOCALAPPDATA" } else { "XDG_RUNTIME_DIR" })?;
    Some(std::path::PathBuf::from(dir).join("pholink-show"))
}

/// Asks the helper that runs (this one, when none does) for its window.
pub fn leave_note() {
    if let Some(note) = note() {
        let _ = std::fs::write(note, b"");
    }
}

pub fn show_wanted() -> bool {
    if crate::manage::managing() {
        return SHOW.swap(false, Ordering::SeqCst);
    }
    if note().is_some_and(|n| std::fs::remove_file(n).is_ok()) {
        SHOW.store(true, Ordering::SeqCst);
    }
    SHOW.swap(false, Ordering::SeqCst)
}
