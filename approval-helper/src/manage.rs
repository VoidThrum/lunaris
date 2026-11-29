//! `pholink-helper --manage` (Windows): the window for an administrator. The
//! service runs as SYSTEM, so whoever sits at the screen does not manage it;
//! the window starts itself again with Windows' own question for an
//! administrator, and speaks to the service over the administrators' pipe.

/// Whether this process is that window.
pub fn managing() -> bool {
    cfg!(windows) && std::env::args().any(|a| a == "--manage")
}

/// Before Qt starts: it loads nothing the (unelevated) user can put somewhere,
/// neither by the environment nor as a cache in their folders. Through Qt
/// (qt_app.cpp): Rust's own removal does not reach the C runtime's copy, which
/// is the one Qt reads.
pub fn prepare() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::LibraryLoader::{SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_APPLICATION_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32};
        if SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_APPLICATION_DIR).is_err() {
            std::process::exit(1);
        }
    }
    crate::bridge::qobject::trust_only_the_program();
    crate::tray::lunaris_helper_show();
}

#[cfg(windows)]
pub async fn run(ready: impl FnOnce()) {
    let (tx, mut asked) = tokio::sync::mpsc::unbounded_channel();
    crate::pending::set_remote(Some(tx));
    crate::helper::CONNECTED.store(true, std::sync::atomic::Ordering::SeqCst);
    ready();
    while let Some(request) = asked.recv().await {
        let approval_channel::HelperRequest::Control(request) = request else { continue };
        let reply = approval_channel::ask_admin(&request).await;
        crate::pending::on_reply(reply.unwrap_or_else(|_| r#"{"error":"not running"}"#.into()));
    }
}

#[cfg(not(windows))]
pub async fn run(_ready: impl FnOnce()) {}

#[cfg(windows)]
pub fn open() {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::{w, PCWSTR};
    let Ok(exe) = std::env::current_exe() else { return };
    let exe: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
    let started = unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(None, w!("runas"), PCWSTR(exe.as_ptr()), w!("--manage"), PCWSTR::null(), windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL)
    };
    // (Declined: nothing happens, as everywhere in Windows.)
    tracing::info!("Asked for the administrator's window: {:?}", started);
}

#[cfg(not(windows))]
pub fn open() {}

#[cfg(test)]
mod tests {
    #[test]
    fn qt_takes_nothing_from_the_environment() {
        let names = ["QT_PLUGIN_PATH", "QT_QPA_PLATFORM_PLUGIN_PATH", "QML2_IMPORT_PATH", "QML_IMPORT_PATH", "QSG_RHI_BACKEND", "QTDIR"];
        for name in names {
            std::env::set_var(name, "/tmp/elsewhere");
        }
        std::env::set_var("PHOLINK_OTHER", "kept");
        crate::bridge::qobject::trust_only_the_program();
        for name in names {
            assert!(std::env::var_os(name).is_none(), "{name}");
        }
        assert_eq!(std::env::var("PHOLINK_OTHER").unwrap(), "kept");
        assert_eq!(std::env::var("QML_DISABLE_DISK_CACHE").unwrap(), "1");
    }
}
