//! Linux with ufw on: other devices do not get in until PhoLink's ports are
//! opened, which the person here is offered as a button (the system asks for
//! their password). What ufw allows cannot be read without it: once done is
//! remembered.

#[cfg(target_os = "linux")]
mod imp {
    use std::path::PathBuf;

    const PKEXEC: &str = "/usr/bin/pkexec";
    const UFW: &str = "/usr/sbin/ufw";

    fn done() -> Option<PathBuf> {
        let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
        Some(state.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state")))?.join("pholink-firewall-open"))
    }

    pub(super) fn is_on(conf: &str) -> bool {
        conf.lines().any(|l| l.trim().eq_ignore_ascii_case("ENABLED=yes"))
    }

    pub fn wanted() -> bool {
        std::fs::read_to_string("/etc/ufw/ufw.conf").is_ok_and(|c| is_on(&c))
            && std::path::Path::new("/etc/ufw/applications.d/pholink").exists()
            && std::path::Path::new(PKEXEC).exists()
            && !done().is_some_and(|d| d.exists())
    }

    pub fn open() {
        std::thread::spawn(|| match std::process::Command::new(PKEXEC).args([UFW, "allow", "pholink"]).status() {
            Ok(s) if s.success() => {
                if let Some(done) = done() {
                    let _ = done.parent().map(std::fs::create_dir_all);
                    let _ = std::fs::write(done, b"");
                }
            }
            other => tracing::warn!("The firewall was not opened: {:?}", other),
        });
    }
}

#[cfg(target_os = "linux")]
pub use imp::{open, wanted};

#[cfg(not(target_os = "linux"))]
pub fn wanted() -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
pub fn open() {}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    #[test]
    fn ufw_says_whether_it_is_on() {
        assert!(super::imp::is_on("# /etc/ufw/ufw.conf\nENABLED=yes\nLOGLEVEL=low\n"));
        assert!(!super::imp::is_on("ENABLED=no\n#ENABLED=yes\n"));
    }
}
