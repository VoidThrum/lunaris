//! `pholink-helper --manage` (Windows): the window for an administrator. The
//! service runs as SYSTEM, so whoever sits at the screen does not manage it;
//! the window starts itself again with Windows' own question for an
//! administrator, and speaks to the service over the administrators' pipe.

/// Whether this process is that window.
pub fn managing() -> bool {
    cfg!(windows) && std::env::args().any(|a| a == "--manage")
}

/// Qt loads nothing from where the (unelevated) user's environment says.
pub fn prepare() {
    let of_qt: Vec<_> = std::env::vars_os().map(|(name, _)| name).filter(|n| of_qt(&n.to_string_lossy())).collect();
    for name in of_qt {
        std::env::remove_var(name);
    }
    crate::tray::lunaris_helper_show();
}

fn of_qt(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    name.starts_with("QT") || name.starts_with("QML") || name.starts_with("QSG")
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
    fn what_tells_qt_where_to_load_from_goes() {
        for name in ["QT_PLUGIN_PATH", "QT_QPA_PLATFORM_PLUGIN_PATH", "QML2_IMPORT_PATH", "QML_IMPORT_PATH", "qt_plugin_path", "QSG_RHI_BACKEND", "QTDIR"] {
            assert!(super::of_qt(name), "{name}");
        }
        for name in ["PATH", "LOCALAPPDATA", "SystemRoot"] {
            assert!(!super::of_qt(name), "{name}");
        }
    }
}
