use serde::{Deserialize, Serialize};
use std::fs;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentConfig {
    /// Port of the web page.
    #[serde(default = "default_port")]
    pub port: u16,
    /// Clipboard sharing with whoever is in control (both ways). Off until
    /// asked for.
    #[serde(default)]
    pub allow_clipboard: bool,
    /// Paired devices may have this computer wake others on its networks. Off
    /// until asked for.
    #[serde(default)]
    pub wake_others: bool,
    /// Screen capture on a Linux Wayland session: "auto" (the default: the
    /// capture service without a prompt when installed, else KMS, else the
    /// portal) or "portal" (always the XDG portal: the person here approves
    /// and the desktop shows the screen is shared; the service and KMS are
    /// never used). Anything else counts as "auto" (`wayland_capture_preference`).
    #[serde(default = "default_wayland_capture")]
    pub wayland_capture: String,
}

fn default_wayland_capture() -> String {
    "auto".to_string()
}

/// `wayland_capture` as lunaris-media takes it, and whether the value was
/// one it knows (an unknown one is `Auto`).
pub fn wayland_capture_preference(value: &str) -> (lunaris_media::capture::WaylandCapturePreference, bool) {
    match lunaris_media::capture::WaylandCapturePreference::parse(value) {
        Some(p) => (p, true),
        None => (lunaris_media::capture::WaylandCapturePreference::Auto, false),
    }
}

impl Default for AgentConfig {
    /// Every field at its serde default (no id, no password).
    fn default() -> Self {
        serde_json::from_str("{}").expect("every field has a default")
    }
}

pub fn default_port() -> u16 {
    6868
}

/// Bytes from the OS random source.
pub fn random_bytes(n: usize) -> Vec<u8> {
    use ring::rand::SecureRandom;
    let mut buf = vec![0u8; n];
    let rng = ring::rand::SystemRandom::new();
    // It does not fail on supported systems; retry rather than use weak bytes.
    for _ in 0..8 {
        if rng.fill(&mut buf).is_ok() {
            return buf;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // Last resort, still OS randomness (getrandom through uuid).
    buf.iter_mut()
        .zip(std::iter::repeat_with(|| *uuid::Uuid::new_v4().as_bytes()).flatten())
        .for_each(|(b, r)| *b = r);
    buf
}

pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

/// `count` characters from `alphabet`, uniformly: bytes at or above the
/// largest multiple of the alphabet size are thrown away (no modulo bias).
fn random_chars(alphabet: &[u8], count: usize) -> Vec<char> {
    let limit = 256 - 256 % alphabet.len();
    let mut out = Vec::with_capacity(count);
    while out.len() < count {
        for b in random_bytes(count * 2) {
            if (b as usize) < limit && out.len() < count {
                out.push(alphabet[b as usize % alphabet.len()] as char);
            }
        }
    }
    out
}

/// A new access password like "k7wq-3mzp-x9tr" (unambiguous lowercase letters
/// and digits, ~59 bits of entropy).
pub fn generate_password() -> String {
    const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let chars = random_chars(ALPHABET, 12);
    format!(
        "{}-{}-{}",
        chars[0..4].iter().collect::<String>(),
        chars[4..8].iter().collect::<String>(),
        chars[8..12].iter().collect::<String>()
    )
}

static CONFIG_PATH: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Sets the config file path for this process (from `--config`); call once at startup.
pub fn set_config_path(path: Option<String>) {
    let _ = CONFIG_PATH.set(path.unwrap_or_else(default_config_path));
}

/// Path of agent_config.json used by both the CLI and the GUI.
pub fn config_path() -> &'static str {
    CONFIG_PATH.get_or_init(default_config_path)
}

/// `agent_config.json` in the working directory when one exists there (dev
/// checkouts, older setups) and may be trusted (`working_dir_config_usable`);
/// otherwise the per-user config directory (`%APPDATA%\pholink`,
/// `~/.config/pholink`, ...), since the install location (e.g.
/// Program Files) is not writable. The services always pass `--config`.
fn default_config_path() -> String {
    const NAME: &str = "agent_config.json";
    let here = std::path::Path::new(NAME);
    if here.exists() {
        let per_user = dirs::config_dir().map(|d| d.join("pholink"));
        match working_dir_config_usable(here, per_user.as_deref()) {
            Ok(()) => return NAME.to_string(),
            // Before logging starts: on standard error. The file is left alone.
            Err(why) => eprintln!(
                "WARN: ignoring {} in the current folder ({}); pass --config {} to use it",
                NAME,
                why,
                std::env::current_dir().map(|d| d.join(NAME).display().to_string()).unwrap_or_else(|_| NAME.to_string())
            ),
        }
    }
    match dirs::config_dir() {
        Some(dir) => {
            let dir = dir.join("pholink");
            let _ = fs::create_dir_all(&dir);
            dir.join(NAME).to_string_lossy().into_owned()
        }
        None => NAME.to_string(),
    }
}

/// Whether `agent_config.json` found in the working directory may be used
/// without `--config`: someone else's file there would choose this agent's
/// settings, and where its devices and certificates are kept. Unix: a regular file (not a
/// link) owned by this user that nobody else may write. Windows: only in
/// the per-user folder itself (`per_user_dir`), whose permissions are the
/// user's; elsewhere `--config` names it.
fn working_dir_config_usable(path: &std::path::Path, per_user_dir: Option<&std::path::Path>) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let _ = per_user_dir;
        let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        if !meta.file_type().is_file() {
            return Err("not a regular file".into());
        }
        if meta.uid() != unsafe { libc::geteuid() } {
            return Err("owned by another user".into());
        }
        if meta.mode() & 0o022 != 0 {
            return Err("other users may write it".into());
        }
        Ok(())
    }
    #[cfg(windows)]
    {
        let folder = std::fs::canonicalize(path).ok().and_then(|p| p.parent().map(|d| d.to_path_buf()));
        let per_user = per_user_dir.and_then(|d| std::fs::canonicalize(d).ok());
        match (folder, per_user) {
            (Some(folder), Some(per_user)) if folder == per_user => Ok(()),
            _ => Err("not in this user's config folder".into()),
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (path, per_user_dir);
        Ok(())
    }
}

pub fn load_config(path: &str) -> Result<AgentConfig, anyhow::Error> {
    let content = fs::read_to_string(path)?;
    let config: AgentConfig = serde_json::from_str(&content)?;
    Ok(config)
}

/// Saves the config: on unix created owner-only (0600) from the start,
/// written to a new file next to it and renamed over the old one; on Windows
/// it gets the folder's permissions (win_service.rs locks the service's).
pub fn save_config(config: &AgentConfig, path: &str) -> Result<(), anyhow::Error> {
    let content = serde_json::to_string_pretty(config)?;
    write_private(std::path::Path::new(path), content.as_bytes())?;
    Ok(())
}

/// Writes `data` to `path` owner-only (unix 0600), through a new file
/// renamed over the old one. Run as root on a file of another user (the
/// system service's config, `--system`) the file keeps that owner, or gets
/// the folder's owner when it is new, so the agent running as that user can
/// still read it.
pub(crate) fn write_private(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let dir = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => std::path::Path::new("."),
    };
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "no file name"))?;
    let tmp = dir.join(format!(".{}.{}.tmp", name.to_string_lossy(), to_hex(&random_bytes(6))));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = (|| {
        let mut file = options.open(&tmp)?;
        #[cfg(unix)]
        keep_owner(&file, path, dir)?;
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// See [`write_private`]: only root can give a file away.
#[cfg(unix)]
fn keep_owner(file: &fs::File, path: &std::path::Path, dir: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::io::AsRawFd;
    if unsafe { libc::geteuid() } != 0 {
        return Ok(());
    }
    // Never through a link: one planted by the folder's owner would hand
    // the file to whoever owns the link's target.
    let own = match fs::symlink_metadata(path) {
        Ok(m) if !m.file_type().is_symlink() => Ok(m),
        _ => fs::symlink_metadata(dir),
    };
    let Ok(meta) = own else {
        return Ok(());
    };
    if meta.uid() == 0 {
        return Ok(());
    }
    if unsafe { libc::fchown(file.as_raw_fd(), meta.uid(), meta.gid()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod identity_tests {
    /// Installed beside the original Lunaris, nothing is shared with it.
    #[test]
    fn nothing_is_shared_with_the_original() {
        let path = super::default_config_path();
        assert!(path.contains("pholink") && !path.contains(concat!("lunaris", "-agent")), "{path}");
        assert_eq!(super::default_port(), 6868);
        #[cfg(target_os = "linux")]
        assert_eq!(crate::SYSTEM_DATA_DIR, "/var/lib/pholink");
        assert!(approval_channel::PIPE_NAME.contains("pholink"));
        #[cfg(target_os = "linux")]
        assert_eq!(crate::capture_service::SOCKET_PATH, "/run/pholink/capture.sock");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_use_the_alphabet_and_differ() {
        let a = generate_password();
        let b = generate_password();
        assert_ne!(a, b);
        assert_eq!(a.len(), 14);
        let parts: Vec<&str> = a.split('-').collect();
        assert_eq!(parts.len(), 3);
        assert!(parts.iter().all(|p| p.len() == 4));
        assert!(a.bytes().filter(|&c| c != b'-').all(|c| b"abcdefghjkmnpqrstuvwxyz23456789".contains(&c)));
    }

    #[cfg(unix)]
    #[test]
    fn a_config_in_the_working_folder_is_used_only_when_it_is_ours_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("lunaris-cwd-config-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("agent_config.json");
        fs::write(&path, "{}").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(working_dir_config_usable(&path, None).is_ok());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(working_dir_config_usable(&path, None).is_ok(), "readable by others is the user's choice");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
        assert!(working_dir_config_usable(&path, None).is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o620)).unwrap();
        assert!(working_dir_config_usable(&path, None).is_err());
        // A link is not followed, wherever it leads.
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let link = dir.join("linked.json");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(working_dir_config_usable(&link, None).is_err());
        // Owned by someone else (root's file, when not running as root).
        if unsafe { libc::geteuid() } != 0 && std::path::Path::new("/etc/hostname").exists() {
            assert!(working_dir_config_usable(std::path::Path::new("/etc/hostname"), None).is_err());
        }
        // The file itself is never touched.
        assert_eq!(fs::read_to_string(&path).unwrap(), "{}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn wayland_capture_round_trips() {
        let mut c = AgentConfig::default();
        c.wayland_capture = "portal".into();
        let back: AgentConfig = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back.wayland_capture, "portal");
        use lunaris_media::capture::WaylandCapturePreference as P;
        assert_eq!(wayland_capture_preference(&back.wayland_capture), (P::Portal, true));
        assert_eq!(wayland_capture_preference("auto"), (P::Auto, true));
    }

    #[test]
    fn unknown_wayland_capture_is_auto() {
        use lunaris_media::capture::WaylandCapturePreference as P;
        let c: AgentConfig = serde_json::from_str(r#"{"wayland_capture":"service"}"#).unwrap();
        // Kept in the file as written, used as auto.
        assert_eq!(c.wayland_capture, "service");
        assert_eq!(wayland_capture_preference(&c.wayland_capture), (P::Auto, false));
        assert_eq!(wayland_capture_preference(""), (P::Auto, false));
    }

    #[cfg(unix)]
    #[test]
    fn config_is_saved_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("lunaris-pairing-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("agent_config.json");
        fs::write(&path, "{}").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let mut c = AgentConfig::default();
        c.port = 7000;
        save_config(&c, path.to_str().unwrap()).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(load_config(path.to_str().unwrap()).unwrap().port, 7000);
        // No temporary file left behind.
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        let _ = fs::remove_dir_all(&dir);
    }
}
