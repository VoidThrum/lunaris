//! What the tray (qt_app.cpp, a QSystemTrayIcon with a QMenu) asks of the
//! helper: whether an agent is connected, the window, disconnecting, restarting.
//! Plain C functions: the tray is C++ that runs on the Qt thread.

use std::sync::atomic::Ordering;

/// Whether an agent lets this helper answer now (the tray shows itself).
#[no_mangle]
pub extern "C" fn lunaris_helper_connected() -> bool {
    crate::helper::CONNECTED.load(Ordering::SeqCst)
}

/// The tray's "Restart the agent".
#[no_mangle]
pub extern "C" fn lunaris_helper_restart() {
    tracing::info!("Asking the agent to restart");
    crate::pending::restart_agent();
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
