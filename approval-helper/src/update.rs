//! Checks GitHub Releases for a newer PhoLink version and downloads the
//! platform installer/package into Downloads after verifying SHA-256 (and
//! Ed25519 signature when a release signing key is configured). Nothing is
//! executed automatically without user action.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use http_body_util::{BodyExt, Empty, Limited};
use hyper::body::Bytes;
use hyper_util::rt::TokioIo;
use tokio::sync::mpsc;
use tracing::{debug, info};

const API_HOST: &str = "api.github.com";
const API_PATH: &str = "/repos/VoidThrum/pholink/releases/latest";
const REPO_URL_PREFIX: &str = "https://github.com/VoidThrum/pholink/";
const ALLOWED_DOWNLOAD_HOSTS: &[&str] = &[
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];
const TIMEOUT: Duration = Duration::from_secs(15);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
const INITIAL_DELAY: Duration = Duration::from_secs(5);
const PERIOD: Duration = Duration::from_secs(12 * 60 * 60);
const MAX_BODY_BYTES: usize = 256 * 1024;
const MAX_ASSET_BYTES: usize = 128 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;

enum Command {
    Check,
    Download,
    Install,
}

#[derive(Clone, Debug, Default)]
struct State {
    checking: bool,
    checked: bool,
    available: bool,
    version: String,
    notes: String,
    url: String,
    error: String,
    asset_name: String,
    asset_url: String,
    asset_size: u64,
    sums_url: String,
    sig_url: String,
    downloading: bool,
    progress: u8,
    downloaded_path: String,
    downloaded_dir: String,
    downloaded_sha256: Option<[u8; 32]>,
    signature_verified: bool,
    download_error: String,
    installing: bool,
    install_error: String,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static TRIGGER: OnceLock<mpsc::UnboundedSender<Command>> = OnceLock::new();

fn state() -> &'static Mutex<State> {
    STATE.get_or_init(|| Mutex::new(State::default()))
}

/// Current build version (workspace version from root Cargo.toml).
pub fn current_version() -> &'static str {
    updater::CURRENT_VERSION
}

/// Starts the background update checker on the current Tokio runtime.
pub fn start_background() {
    let (tx, mut rx) = mpsc::unbounded_channel::<Command>();
    if TRIGGER.set(tx).is_err() {
        return;
    }
    let auto_disabled = std::env::var_os("PHOLINK_NO_UPDATE_CHECK").is_some();
    tokio::spawn(async move {
        if !auto_disabled {
            tokio::select! {
                _ = tokio::time::sleep(INITIAL_DELAY) => { run_check().await; }
                msg = rx.recv() => match msg {
                    None => return,
                    Some(cmd) => handle_cmd(cmd).await,
                }
            }
        }
        loop {
            let cmd = if auto_disabled {
                match rx.recv().await {
                    Some(c) => c,
                    None => return,
                }
            } else {
                tokio::select! {
                    _ = tokio::time::sleep(PERIOD) => Command::Check,
                    msg = rx.recv() => match msg {
                        Some(c) => c,
                        None => return,
                    }
                }
            };
            handle_cmd(cmd).await;
        }
    });
}

async fn handle_cmd(cmd: Command) {
    match cmd {
        Command::Check => run_check().await,
        Command::Download => run_download().await,
        Command::Install => run_install().await,
    }
}

/// Requests an immediate check from the UI thread (no-op if already checking).
pub fn check_now() {
    {
        let mut s = state().lock().unwrap_or_else(|p| p.into_inner());
        if s.checking || s.downloading || s.installing {
            return;
        }
        s.checking = true;
        s.error.clear();
    }
    if let Some(tx) = TRIGGER.get() {
        let _ = tx.send(Command::Check);
    } else {
        let mut s = state().lock().unwrap_or_else(|p| p.into_inner());
        s.checking = false;
    }
}

/// Starts downloading the platform package for the latest available release.
pub fn download_now() {
    {
        let mut s = state().lock().unwrap_or_else(|p| p.into_inner());
        if s.downloading || s.installing || !s.available || s.asset_url.is_empty() {
            return;
        }
        s.downloading = true;
        s.progress = 0;
        s.download_error.clear();
        s.install_error.clear();
        s.downloaded_path.clear();
        s.downloaded_dir.clear();
        s.downloaded_sha256 = None;
        s.signature_verified = false;
    }
    if let Some(tx) = TRIGGER.get() {
        let _ = tx.send(Command::Download);
    } else {
        let mut s = state().lock().unwrap_or_else(|p| p.into_inner());
        s.downloading = false;
    }
}

/// Launches the OS installer for a downloaded, Ed25519-verified update package.
pub fn install_now() {
    {
        let mut s = state().lock().unwrap_or_else(|p| p.into_inner());
        if s.installing || s.downloading || !s.signature_verified || s.downloaded_path.is_empty() {
            return;
        }
        s.installing = true;
        s.install_error.clear();
    }
    if let Some(tx) = TRIGGER.get() {
        let _ = tx.send(Command::Install);
    } else {
        let mut s = state().lock().unwrap_or_else(|p| p.into_inner());
        s.installing = false;
    }
}

/// Snapshot of update state for QML (`Main.qml`).
pub fn status_json() -> String {
    let s = state().lock().unwrap_or_else(|p| p.into_inner()).clone();
    serde_json::json!({
        "current": current_version(),
        "checking": s.checking,
        "checked": s.checked,
        "available": s.available,
        "version": s.version,
        "notes": s.notes,
        "url": s.url,
        "error": s.error,
        "can_download": !s.asset_url.is_empty(),
        "asset_name": s.asset_name,
        "downloading": s.downloading,
        "progress": s.progress,
        "downloaded_path": s.downloaded_path,
        "downloaded_dir": s.downloaded_dir,
        "can_install": s.signature_verified && !s.downloaded_path.is_empty(),
        "installing": s.installing,
        "download_error": s.download_error,
        "install_error": s.install_error,
    })
    .to_string()
}

fn apply_response(body: &[u8], current: &str) -> Result<Option<updater::release::Release>, &'static str> {
    let release = updater::release::parse_latest(body).map_err(|_| "invalid")?;
    if updater::version::is_newer(current, &release.version) {
        Ok(Some(release))
    } else {
        Ok(None)
    }
}

fn safe_release_url(url: &str) -> String {
    if url.starts_with(REPO_URL_PREFIX) {
        url.to_string()
    } else {
        updater::RELEASES_PAGE.to_string()
    }
}

/// Picks the release asset for this OS and architecture.
fn pick_platform_asset<'a>(
    release: &'a updater::release::Release,
    os: &str,
    arch: &str,
) -> Option<&'a updater::release::Asset> {
    match os {
        "linux" => {
            let deb_arch = match arch {
                "x86_64" => "amd64",
                "aarch64" => "arm64",
                other => other,
            };
            let suffix = format!("_{deb_arch}.deb");
            release
                .assets
                .iter()
                .find(|a| a.name.starts_with("pholink_") && a.name.ends_with(&suffix))
        }
        "windows" => release
            .assets
            .iter()
            .find(|a| a.name.starts_with("pholink_") && a.name.ends_with("_setup.exe")),
        _ => None,
    }
}

fn parse_https_url(url: &str) -> Result<(&str, &str), &'static str> {
    let rest = url.strip_prefix("https://").ok_or("bad_url")?;
    let (host_port, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let host = host_port.split(':').next().unwrap_or("");
    if host.is_empty() || host_port.contains('@') {
        return Err("bad_url");
    }
    Ok((host, path))
}

fn is_allowed_download_host(host: &str) -> bool {
    ALLOWED_DOWNLOAD_HOSTS.iter().any(|allowed| host.eq_ignore_ascii_case(allowed))
}

fn downloads_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from)?;
    #[cfg(not(target_os = "windows"))]
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    Some(home.join("Downloads"))
}

fn unique_path(dir: &Path, file_name: &str) -> PathBuf {
    let candidate = dir.join(file_name);
    if !candidate.exists() {
        return candidate;
    }
    let (stem, ext) = match file_name.rsplit_once('.') {
        Some((s, e)) => (s, format!(".{e}")),
        None => (file_name, String::new()),
    };
    for i in 1..=99 {
        let alt = dir.join(format!("{stem} ({i}){ext}"));
        if !alt.exists() {
            return alt;
        }
    }
    candidate
}

async fn run_check() {
    {
        let mut s = state().lock().unwrap_or_else(|p| p.into_inner());
        s.checking = true;
        s.error.clear();
    }
    let result = tokio::time::timeout(
        TIMEOUT,
        https_get_bytes(API_HOST, API_PATH, "application/vnd.github+json", MAX_BODY_BYTES, None),
    )
    .await;
    let mut s = state().lock().unwrap_or_else(|p| p.into_inner());
    s.checking = false;
    s.checked = true;
    match result {
        Ok(Ok(HttpReply::Body(bytes))) => match apply_response(&bytes, current_version()) {
            Ok(Some(rel)) => {
                info!("Update available: PhoLink v{}", rel.version);
                let asset = pick_platform_asset(&rel, std::env::consts::OS, std::env::consts::ARCH).cloned();
                let sums_url = rel.asset(updater::verify::SUMS_NAME).map(|a| a.url.clone()).unwrap_or_default();
                let sig_url = rel.asset(updater::verify::SIG_NAME).map(|a| a.url.clone()).unwrap_or_default();
                s.available = true;
                s.version = rel.version;
                s.notes = rel.notes;
                s.url = safe_release_url(&rel.page_url);
                s.asset_name = asset.as_ref().map(|a| a.name.clone()).unwrap_or_default();
                s.asset_url = asset.as_ref().map(|a| a.url.clone()).unwrap_or_default();
                s.asset_size = asset.as_ref().map(|a| a.size).unwrap_or(0);
                s.sums_url = sums_url;
                s.sig_url = sig_url;
                s.error.clear();
            }
            Ok(None) => {
                debug!("PhoLink v{} is up to date", current_version());
                s.available = false;
                s.version.clear();
                s.notes.clear();
                s.url.clear();
                s.asset_name.clear();
                s.asset_url.clear();
                s.asset_size = 0;
                s.sums_url.clear();
                s.sig_url.clear();
                s.error.clear();
            }
            Err(code) => {
                s.error = code.to_string();
            }
        },
        Ok(Ok(HttpReply::Redirect(_))) => {
            s.error = "network".to_string();
        }
        Ok(Err(e)) => {
            debug!("Update check failed: {}", e);
            s.error = "network".to_string();
        }
        Err(_) => {
            debug!("Update check timed out");
            s.error = "network".to_string();
        }
    }
}

async fn run_download() {
    let (version, asset_name, asset_url, asset_size, sums_url, sig_url) = {
        let s = state().lock().unwrap_or_else(|p| p.into_inner());
        (
            s.version.clone(),
            s.asset_name.clone(),
            s.asset_url.clone(),
            s.asset_size,
            s.sums_url.clone(),
            s.sig_url.clone(),
        )
    };
    if asset_name.is_empty() || !updater::release::safe_file_name(&asset_name) || asset_url.is_empty() {
        finish_download_err("unavailable");
        return;
    }

    let result = tokio::time::timeout(DOWNLOAD_TIMEOUT, async {
        // 1. Download SHA256SUMS (required to verify integrity).
        if sums_url.is_empty() {
            return Err("verify");
        }
        let sums = download_following_redirects(&sums_url, MAX_BODY_BYTES, None)
            .await
            .map_err(|_| "network")?;

        // 2. If a real release signing key is configured in this build, require
        //    a valid Ed25519 signature over SHA256SUMS bound to this version.
        let mut sig_ok = false;
        if updater::verify::signing_configured(updater::verify::RELEASE_SIGNING_PUBLIC_KEY_B64) {
            if sig_url.is_empty() {
                return Err("verify");
            }
            let sig = download_following_redirects(&sig_url, 4096, None)
                .await
                .map_err(|_| "network")?;
            updater::verify::verify_sums_signature(
                updater::verify::RELEASE_SIGNING_PUBLIC_KEY_B64,
                &sums,
                &sig,
            )
            .map_err(|_| "verify")?;
            updater::verify::check_sums_version(&sums, &version).map_err(|_| "verify")?;
            sig_ok = true;
        }

        // 3. Download the platform package/installer with progress updates.
        let file_bytes = download_following_redirects(&asset_url, MAX_ASSET_BYTES, Some(asset_size))
            .await
            .map_err(|_| "network")?;

        // 4. Verify SHA-256 against SHA256SUMS before writing to Downloads.
        let digest = updater::verify::sha256(&file_bytes);
        updater::verify::check_digest(&sums, &asset_name, &digest).map_err(|_| "verify")?;

        // 5. Write safely to Downloads via a temporary file in the same folder.
        let dir = downloads_dir().ok_or("write")?;
        std::fs::create_dir_all(&dir).map_err(|_| "write")?;
        let dest = unique_path(&dir, &asset_name);
        let tmp = dir.join(format!(".{asset_name}.part"));
        std::fs::write(&tmp, &file_bytes).map_err(|_| "write")?;
        if std::fs::rename(&tmp, &dest).is_err() {
            let _ = std::fs::remove_file(&tmp);
            return Err("write");
        }
        Ok((dest, dir, digest, sig_ok))
    })
    .await;

    match result {
        Ok(Ok((dest, dir, digest, sig_ok))) => {
            info!("Downloaded verified update to {}", dest.display());
            let mut s = state().lock().unwrap_or_else(|p| p.into_inner());
            s.downloading = false;
            s.progress = 100;
            s.downloaded_path = dest.to_string_lossy().into_owned();
            s.downloaded_dir = dir.to_string_lossy().into_owned();
            s.downloaded_sha256 = Some(digest);
            s.signature_verified = sig_ok;
            s.download_error.clear();
        }
        Ok(Err(code)) => finish_download_err(code),
        Err(_) => finish_download_err("network"),
    }
}

fn verify_file_before_install(path: &Path, expected_sha256: &[u8; 32]) -> Result<(), &'static str> {
    let meta = std::fs::symlink_metadata(path).map_err(|_| "verify")?;
    if !meta.file_type().is_file() || meta.len() > MAX_ASSET_BYTES as u64 {
        return Err("verify");
    }
    let bytes = std::fs::read(path).map_err(|_| "verify")?;
    if updater::verify::sha256(&bytes) != *expected_sha256 {
        return Err("verify");
    }
    Ok(())
}

async fn run_install() {
    let (path_str, expected_sha256, sig_ok) = {
        let s = state().lock().unwrap_or_else(|p| p.into_inner());
        (s.downloaded_path.clone(), s.downloaded_sha256, s.signature_verified)
    };
    let Some(expected) = expected_sha256 else {
        finish_install(Some("verify"));
        return;
    };
    if !sig_ok || path_str.is_empty() {
        finish_install(Some("verify"));
        return;
    }
    let path = PathBuf::from(&path_str);
    if verify_file_before_install(&path, &expected).is_err() {
        finish_install(Some("verify"));
        return;
    }

    #[cfg(target_os = "linux")]
    {
        let status = tokio::process::Command::new("pkexec")
            .arg("apt-get")
            .arg("install")
            .arg("-y")
            .arg("--")
            .arg(&path)
            .status()
            .await;
        match status {
            Ok(st) if st.success() => {
                info!("Installed update from {}", path.display());
                finish_install(None);
            }
            Ok(st) if matches!(st.code(), Some(126 | 127)) => {
                finish_install(Some("cancelled"));
            }
            _ => {
                finish_install(Some("failed"));
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        match tokio::process::Command::new(&path).spawn() {
            Ok(_) => {
                info!("Launched update installer {}", path.display());
                finish_install(None);
            }
            Err(_) => {
                finish_install(Some("failed"));
            }
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        finish_install(Some("failed"));
    }
}

fn finish_install(err: Option<&str>) {
    let mut s = state().lock().unwrap_or_else(|p| p.into_inner());
    s.installing = false;
    s.install_error = err.unwrap_or("").to_string();
}

fn finish_download_err(code: &str) {
    let mut s = state().lock().unwrap_or_else(|p| p.into_inner());
    s.downloading = false;
    s.download_error = code.to_string();
}

enum HttpReply {
    Body(Vec<u8>),
    Redirect(String),
}

async fn download_following_redirects(
    start_url: &str,
    max_bytes: usize,
    expected_size: Option<u64>,
) -> Result<Vec<u8>, Box<dyn std::error::Error + Send + Sync>> {
    let mut current = start_url.to_string();
    for _ in 0..=MAX_REDIRECTS {
        let (host, path) = parse_https_url(&current).map_err(|e| std::io::Error::other(e))?;
        if !is_allowed_download_host(host) {
            return Err(format!("refusing redirect to untrusted host {host}").into());
        }
        match https_get_bytes(host, path, "application/octet-stream", max_bytes, expected_size).await? {
            HttpReply::Body(bytes) => return Ok(bytes),
            HttpReply::Redirect(loc) => {
                current = loc;
            }
        }
    }
    Err("too many redirects".into())
}

async fn https_get_bytes(
    host: &str,
    path: &str,
    accept: &str,
    max_bytes: usize,
    expected_size: Option<u64>,
) -> Result<HttpReply, Box<dyn std::error::Error + Send + Sync>> {
    let mut roots = rustls::RootCertStore::empty();
    let native = rustls_native_certs::load_native_certs();
    for cert in native.certs {
        let _ = roots.add(cert);
    }
    if roots.is_empty() {
        return Err("no system root certificates".into());
    }
    let tls_config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let connector = tokio_rustls::TlsConnector::from(Arc::new(tls_config));
    let tcp = tokio::net::TcpStream::connect((host, 443)).await?;
    let server_name = rustls::pki_types::ServerName::try_from(host.to_string())?;
    let tls = connector.connect(server_name, tcp).await?;

    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(tls)).await?;
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let req = hyper::Request::builder()
        .method(http::Method::GET)
        .uri(path)
        .header(http::header::HOST, host)
        .header(http::header::USER_AGENT, updater::USER_AGENT)
        .header(http::header::ACCEPT, accept)
        .header(http::header::ACCEPT_ENCODING, "identity")
        .header(http::header::CONNECTION, "close")
        .body(Empty::<Bytes>::new())?;

    let resp = sender.send_request(req).await?;
    let status = resp.status();
    if status.is_redirection() {
        let loc = resp
            .headers()
            .get(http::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .ok_or("missing redirect Location")?;
        return Ok(HttpReply::Redirect(loc.to_string()));
    }
    if !status.is_success() {
        return Err(format!("HTTP {status}").into());
    }

    let total = resp
        .headers()
        .get(http::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
        .or(expected_size)
        .unwrap_or(0);

    if expected_size.is_none() {
        let collected = Limited::new(resp.into_body(), max_bytes).collect().await?;
        return Ok(HttpReply::Body(collected.to_bytes().to_vec()));
    }

    let mut body = resp.into_body();
    let mut out = Vec::with_capacity((total as usize).min(max_bytes));
    while let Some(frame) = body.frame().await {
        let frame = frame?;
        if let Some(chunk) = frame.data_ref() {
            if out.len().saturating_add(chunk.len()) > max_bytes {
                return Err("download exceeded size limit".into());
            }
            out.extend_from_slice(chunk);
            if total > 0 {
                let pct = ((out.len() as u64 * 100) / total).min(99) as u8;
                let mut s = state().lock().unwrap_or_else(|p| p.into_inner());
                s.progress = pct;
            }
        }
    }
    Ok(HttpReply::Body(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEWER: &str = r#"{
        "tag_name": "v9.9.9",
        "html_url": "https://github.com/VoidThrum/pholink/releases/tag/v9.9.9",
        "draft": false,
        "prerelease": false,
        "body": "Faster startup\r\n- Fix crash",
        "assets": [
            {"name": "pholink_9.9.9_amd64.deb", "size": 1234,
             "browser_download_url": "https://github.com/VoidThrum/pholink/releases/download/v9.9.9/pholink_9.9.9_amd64.deb"},
            {"name": "pholink_9.9.9_windows_x64_setup.exe", "size": 5678,
             "browser_download_url": "https://github.com/VoidThrum/pholink/releases/download/v9.9.9/pholink_9.9.9_windows_x64_setup.exe"},
            {"name": "SHA256SUMS", "size": 99,
             "browser_download_url": "https://github.com/VoidThrum/pholink/releases/download/v9.9.9/SHA256SUMS"}
        ]
    }"#;

    #[test]
    fn detects_newer_release_and_platform_assets() {
        let rel = apply_response(NEWER.as_bytes(), "0.9.8").unwrap().expect("should detect update");
        assert_eq!(rel.version, "9.9.9");
        assert_eq!(rel.notes, "Faster startup\n- Fix crash");
        assert_eq!(safe_release_url(&rel.page_url), "https://github.com/VoidThrum/pholink/releases/tag/v9.9.9");
        assert_eq!(pick_platform_asset(&rel, "linux", "x86_64").unwrap().name, "pholink_9.9.9_amd64.deb");
        assert_eq!(pick_platform_asset(&rel, "windows", "x86_64").unwrap().name, "pholink_9.9.9_windows_x64_setup.exe");
        assert!(pick_platform_asset(&rel, "macos", "aarch64").is_none());
    }

    #[test]
    fn ignores_same_or_older_release() {
        let same = NEWER.replace("v9.9.9", "v0.9.8");
        assert!(apply_response(same.as_bytes(), "0.9.8").unwrap().is_none());
        let older = NEWER.replace("v9.9.9", "v0.9.7");
        assert!(apply_response(older.as_bytes(), "0.9.8").unwrap().is_none());
    }

    #[test]
    fn rejects_invalid_json_and_untrusted_hosts() {
        assert_eq!(apply_response(b"not json", "0.9.8"), Err("invalid"));
        assert_eq!(safe_release_url("https://evil.example/pholink"), updater::RELEASES_PAGE);
        assert!(is_allowed_download_host("github.com"));
        assert!(is_allowed_download_host("objects.githubusercontent.com"));
        assert!(is_allowed_download_host("release-assets.githubusercontent.com"));
        assert!(!is_allowed_download_host("evil.example"));
        assert!(parse_https_url("http://github.com/a").is_err());
        assert!(parse_https_url("https://user@github.com/a").is_err());
    }

    #[test]
    fn install_rechecks_file_hash_before_running() {
        let dir = std::env::temp_dir().join(format!("pholink-upd-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("pholink_9.9.9_amd64.deb");
        std::fs::write(&file, b"signed package bytes").unwrap();
        let good = updater::verify::sha256(b"signed package bytes");
        assert!(verify_file_before_install(&file, &good).is_ok());
        std::fs::write(&file, b"tampered after download").unwrap();
        assert_eq!(verify_file_before_install(&file, &good), Err("verify"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
