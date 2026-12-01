//! The person at this computer speaks to the running agent: opening
//! pairing, accepting a device, revoking one, the password. A Unix socket
//! beside the config, for this account (and root) only; on Windows a pipe for
//! administrators. One JSON request a line, one JSON answer a line.

use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::listener::Web;

pub const SOCKET: &str = "control.sock";

#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    /// `fingerprint`: how the browser's own certificate window shows it, at
    /// least 16 hex digits. Compared before there is a code or a password to
    /// steal: somebody in between serves a page of their own, so nothing the
    /// page shows proves anything. `trust_network`: nobody can be in between.
    Pair {
        #[serde(default)]
        fingerprint: String,
        #[serde(default)]
        trust_network: bool,
    },
    /// The link to copy, for PhoLink's own page (direct.rs).
    Invite,
    /// A link that says where this computer is now, for browsers paired
    /// already: no secret in it, and it opens nothing.
    Address,
    /// The links to copy. With `fingerprint` (as for `Pair`) one for each
    /// address; without, those that work over the VPN, and for the others the
    /// plain address.
    Link {
        #[serde(default)]
        fingerprint: String,
    },
    ClosePairing,
    Pending,
    Answer { check: String, accept: bool },
    /// Lets it in, only to look. (Not a field of `Answer`: a program that does
    /// not know it would let the device control.)
    LetLook { check: String },
    /// It may only look from now on.
    LookOnly { id: String },
    Devices,
    /// What happened (log.rs), the newest first; of a device, by its id or
    /// the beginning of it.
    Log {
        #[serde(default)]
        device: String,
    },
    Revoke { id: String },
    Password { password: String },
    /// A strong one, made here and told once.
    NewPassword,
    /// Clipboard sharing.
    Clipboard { on: bool },
    /// Whether devices may have this computer wake others.
    WakeOthers { on: bool },
    /// A line of the chat, to the browser in control, if it is the one that
    /// `Status` named in `chat_with`.
    Chat { text: String, to: u64 },
    /// The window showed these notices of `run` (remind.rs).
    NoticesShown { run: String, seqs: Vec<u64> },
    /// The chat's lines after number `after`.
    ChatLines { after: u64 },
    /// Whether a device may open a terminal.
    TerminalAllow { id: String, mode: super::access::Allowed },
    /// Whether a device may sign in with a passkey.
    PasskeyAllow { id: String, on: bool },
    /// Whether a device may send files here, each asked about.
    FilesAllow { id: String, on: bool },
    /// What the open one shows, as text.
    TerminalScreen,
    TerminalClose,
    /// Ends what is open now; the device has to sign in again.
    Disconnect,
    Status,
}

pub const NOT_OUR_CERTIFICATE: &str = "that is not this computer's certificate: do not type a code or password into that page, and do not let that device in. Somebody may be between the browser and this computer, or it was mistyped";

/// Whether `typed` begins this computer's fingerprint: 16 hex digits at
/// least (fewer could be matched by a certificate made for it).
pub fn fingerprint_matches(typed: &str, cert: &str) -> bool {
    let typed: String = typed.chars().filter(|c| !c.is_whitespace() && *c != ':').collect::<String>().to_ascii_lowercase();
    typed.len() >= 16 && cert.starts_with(&typed)
}

/// A paired device, for the administrator here.
fn of_device(web: &Web, d: &super::access::Device, holder: Option<&str>) -> Value {
    json!({ "id": d.id, "name": d.name, "view": d.view, "files": d.files, "added": d.added, "last_used": d.last_used, "address": d.address,
        "terminal": d.terminal, "passkey": { "state": d.remembered.state(super::access::unix_now()), "until": d.remembered.until }, "connected": web.controller.connected(&d.id), "control": holder == Some(d.id.as_str()) })
}

pub fn answer(web: &Web, request: Request) -> Value {
    let done = |r: Result<(), String>| match r {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "error": e }),
    };
    let now = Instant::now();
    match request {
        Request::Pair { fingerprint, trust_network } if !trust_network && !fingerprint_matches(&fingerprint, &web.access.cert) => {
            json!({ "error": NOT_OUR_CERTIFICATE })
        }
        Request::Pair { .. } => match web.access.open_pairing(now) {
            Ok(code) => json!({ "code": code }),
            Err(e) => json!({ "error": e }),
        },
        Request::Invite | Request::Address => {
            let (Some(certs), port) = (&web.certs, web.direct_port.load(std::sync::atomic::Ordering::SeqCst)) else {
                return json!({ "error": "links do not work on this computer" });
            };
            let ips = web.ips();
            if port == 0 || ips.is_empty() {
                return json!({ "error": "this computer has no address on a LAN or VPN" });
            }
            // The certificate in use and the next ones (it may change before
            // the link is opened).
            let hashes: Vec<String> = certs.hashes(super::access::unix_now()).into_iter().take(3).collect();
            let ips: Vec<String> = ips.iter().take(super::listener::MAX_ADDRESSES_TOLD).map(|ip| ip.to_string()).collect();
            let mut link = json!({ "n": web.computer, "p": port, "a": ips, "h": &hashes, "v": 2 });
            if matches!(request, Request::Invite) {
                match web.access.open_direct(&hashes, now) {
                    Ok(secret) => link["s"] = json!(secret),
                    Err(e) => return json!({ "error": e }),
                }
            }
            use base64::Engine;
            let link = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(link.to_string());
            json!({ "link": format!("{}#{link}", super::direct::PAGE) })
        }
        Request::Link { fingerprint } if !fingerprint.trim().is_empty() && !fingerprint_matches(&fingerprint, &web.access.cert) => {
            json!({ "error": NOT_OUR_CERTIFICATE })
        }
        Request::Link { fingerprint } => {
            let verified = !fingerprint.trim().is_empty();
            let pages = web.addresses.lock().unwrap_or_else(|p| p.into_inner()).clone();
            let ips = web.ips();
            if ips.len() != pages.len() || ips.is_empty() {
                return json!({ "error": "this computer has no address on a LAN or VPN" });
            }
            match web.access.open_link(&ips, verified, now) {
                Ok(secrets) => {
                    let links: Vec<Value> = pages.iter().zip(secrets).map(|(page, (ip, secret))| {
                        // (No secret for what is not to be trusted with one.)
                        let usable = verified || super::net::tailscale_range(ip);
                        json!({ "address": ip.to_string(), "link": if usable { format!("{page}/#lm={secret}") } else { page.clone() }, "ready": usable })
                    }).collect();
                    json!({ "links": links })
                }
                Err(e) => json!({ "error": e }),
            }
        }
        Request::ClosePairing => {
            web.access.close_pairing();
            json!({ "ok": true })
        }
        Request::Pending => json!({ "pending": web.access.pending(now), "open": web.access.pairing_open(now) || web.access.link_open(now) }),
        Request::Answer { check, accept } => done(web.access.answer_as(&check, accept, false, now)),
        Request::LetLook { check } => done(web.access.answer_as(&check, true, true, now)),
        Request::LookOnly { id } => done(web.access.look_only(&id)),
        Request::Devices => {
            let holder = web.controller.device();
            let devices: Vec<Value> = web.access.devices().iter().map(|d| of_device(web, d, holder.as_deref())).collect();
            json!({ "devices": devices })
        }
        Request::Log { device } => json!({ "log": web.access.log.told(&device) }),
        Request::Revoke { id } => done(web.access.revoke(&id)),
        Request::Password { password } => done(web.access.set_password(&password)),
        Request::NewPassword => {
            let password = crate::pairing::generate_password();
            match web.access.set_password(&password) {
                Ok(()) => json!({ "password": password }),
                Err(e) => json!({ "error": e }),
            }
        }
        Request::Clipboard { on } => done(clipboard(web, on)),
        Request::WakeOthers { on: true } if !super::wol::supported() => json!({ "error": "not on this system" }),
        Request::WakeOthers { on: true } if web.controller.device().is_some() || web.terminal.is_open() => {
            json!({ "error": "somebody is in control now: press Disconnect first" })
        }
        Request::WakeOthers { on } => done(wake_others(web, on)),
        Request::Chat { text, to } => match super::chat::clean(&text) {
            None => json!({ "error": "nothing to send, or too long" }),
            Some(text) => {
                let message = common::SignalingMessage::Chat { target_id: "this".into(), id: String::new(), text: text.clone() };
                if web.controller.tell(to, message) {
                    web.chat.from_here(&text);
                    json!({ "ok": true })
                } else {
                    json!({ "error": "not connected any more" })
                }
            }
        },
        Request::NoticesShown { run, seqs } => {
            web.notices.shown(&run, &seqs);
            json!({ "ok": true })
        }
        Request::ChatLines { after } => json!({ "lines": web.chat.after(after) }),
        // More, only while nobody is in control: it would be them who does it.
        Request::TerminalAllow { id, mode } if mode > web.access.terminal_allowed(&id) && (web.controller.device().is_some() || web.terminal.is_open()) => {
            json!({ "error": "somebody is in control now: press Disconnect first" })
        }
        Request::TerminalAllow { id, mode } => done(web.access.allow_terminal(&id, mode)),
        Request::PasskeyAllow { on: true, .. } if web.controller.device().is_some() || web.terminal.is_open() => {
            json!({ "error": "somebody is in control now: press Disconnect first" })
        }
        Request::PasskeyAllow { id, on } => done(web.access.allow_passkey(&id, on)),
        Request::FilesAllow { on: true, .. } if web.controller.device().is_some() || web.terminal.is_open() => {
            json!({ "error": "somebody is in control now: press Disconnect first" })
        }
        Request::FilesAllow { id, on } => {
            let saved = web.access.allow_files(&id, on);
            web.files.look(web);
            done(saved)
        }
        Request::TerminalScreen => web.terminal.screen(),
        Request::TerminalClose => {
            web.terminal.close("closed");
            json!({ "ok": true })
        }
        Request::Disconnect => {
            // Also the one whose terminal waits for a lost connection.
            let mut saved = Ok(());
            for device in [web.controller.device(), web.terminal.device()].into_iter().flatten() {
                saved = saved.and(web.access.sign_out(&device));
            }
            web.terminal.close("closed");
            // (It is over either way. After a restart its passkey may not be.)
            done(saved)
        }
        Request::Status => {
            let known = web.access.devices();
            let holder = web.controller.device();
            let controlled_by = holder.clone().map(|id| known.iter().find(|d| d.id == id).map(|d| d.name.clone()).unwrap_or(id));
            let devices: Vec<Value> = known.iter().map(|d| of_device(web, d, holder.as_deref())).collect();
            let addresses = web.addresses.lock().unwrap_or_else(|p| p.into_inner()).clone();
            json!({ "log": true, "look_only": true, "files_supported": super::files::supported(), "files_dir": web.files.folder(), "wake_others": super::wol::supported().then(|| web.wol.is_on()), "watched": web.controller.watched(), "password": web.access.has_password(), "chat": web.chat.last(), "chat_with": web.controller.turn(), "clipboard": web.clipboard.load(std::sync::atomic::Ordering::Relaxed), "controlled_by": controlled_by, "notices": web.notices.waiting(now), "notices_of": web.notices.run, "controlled_from": web.controller.from().map(|ip| ip.to_string()), "addresses": addresses, "terminal_supported": super::shell::supported(), "terminal": web.terminal.status(web), "devices": devices, "pending": web.access.pending(now), "open": web.access.pairing_open(now) || web.access.link_open(now) })
        },
    }
}

/// Off holds at once, also when it cannot be written.
fn wake_others(web: &Web, on: bool) -> Result<(), String> {
    if !on {
        web.wol.on.store(false, std::sync::atomic::Ordering::Relaxed);
    }
    in_config(web, |c| c.wake_others = on)?;
    web.wol.on.store(on, std::sync::atomic::Ordering::Relaxed);
    web.access.log.put(super::log::Entry { what: "allowed".into(), detail: format!("wake others {}", if on { "on" } else { "off" }), ..Default::default() });
    Ok(())
}

/// Changes one thing in the config, where there is one.
fn in_config(web: &Web, change: impl FnOnce(&mut crate::pairing::AgentConfig)) -> Result<(), String> {
    if let Some(path) = web.config.get() {
        let mut config = if std::path::Path::new(path).exists() {
            crate::pairing::load_config(path).map_err(|e| format!("{path}: {e}"))?
        } else {
            crate::pairing::AgentConfig::default()
        };
        change(&mut config);
        crate::pairing::save_config(&config, path).map_err(|e| format!("{path}: {e}"))?;
    }
    Ok(())
}

/// Holds at once for what is open, and for the starts to come.
fn clipboard(web: &Web, on: bool) -> Result<(), String> {
    in_config(web, |c| c.allow_clipboard = on)?;
    web.clipboard.store(on, std::sync::atomic::Ordering::Relaxed);
    crate::share::set_on(on);
    Ok(())
}

#[cfg(unix)]
pub async fn serve(path: std::path::PathBuf, web: Arc<Web>) {
    use std::os::unix::fs::PermissionsExt;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    let _ = std::fs::remove_file(&path);
    let listener = match tokio::net::UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => {
            tracing::error!("Web: {} cannot be opened ({e}): devices cannot be paired", path.display());
            return;
        }
    };
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    let mine = unsafe { libc::geteuid() };
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            continue;
        };
        // The file's mode keeps others out; this does not depend on it.
        if !stream.peer_cred().is_ok_and(|c| c.uid() == mine || c.uid() == 0) {
            continue;
        }
        let web = web.clone();
        tokio::spawn(async move {
            let (read, mut write) = stream.into_split();
            let mut lines = BufReader::new(read.take(64 * 1024)).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let reply = match serde_json::from_str::<Request>(&line) {
                    // Argon2 runs in here: not on the runtime's threads.
                    Ok(request) => {
                        let web = web.clone();
                        tokio::task::spawn_blocking(move || answer(&web, request)).await.unwrap_or_else(|_| json!({ "error": "failed" }))
                    }
                    Err(_) => json!({ "error": "not understood" }),
                };
                if write.write_all(format!("{reply}\n").as_bytes()).await.is_err() {
                    break;
                }
            }
        });
    }
}

#[cfg(target_os = "windows")]
pub async fn serve(_path: std::path::PathBuf, web: Arc<Web>) {
    loop {
        let result = approval_channel::serve_admin(|line| match serde_json::from_str(line) {
            Ok(request) => answer(&web, request).to_string(),
            Err(_) => json!({ "error": "not understood" }).to_string(),
        })
        .await;
        if let Err(e) = result {
            tracing::error!("Web: the administrators' pipe: {e}; devices cannot be paired now");
        }
        tokio::time::sleep(std::time::Duration::from_secs(10)).await;
    }
}

/// One request to the running agent.
#[cfg(unix)]
pub fn ask(path: &std::path::Path, request: &Request) -> Result<Value, String> {
    use std::io::{BufRead, BufReader, Write};
    let mut stream = std::os::unix::net::UnixStream::connect(path)
        .map_err(|e| format!("PhoLink is not running here, or not for this account ({}: {e})", path.display()))?;
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(30)));
    let text = serde_json::to_string(request).map_err(|e| e.to_string())?;
    stream.write_all(format!("{text}\n").as_bytes()).map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).map_err(|e| e.to_string())?;
    understood(&line)
}

fn understood(line: &str) -> Result<Value, String> {
    let answer: Value = serde_json::from_str(line).map_err(|_| "no answer".to_string())?;
    match answer.get("error").and_then(Value::as_str) {
        Some(e) => Err(e.to_string()),
        None => Ok(answer),
    }
}

#[cfg(target_os = "windows")]
pub fn ask(_path: &std::path::Path, request: &Request) -> Result<Value, String> {
    let text = serde_json::to_string(request).map_err(|e| e.to_string())?;
    // (A thread of its own: this is called from within the runtime.)
    let line = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
        runtime
            .block_on(approval_channel::ask_admin(&text))
            .map_err(|e| format!("PhoLink is not running, or this prompt is not an administrator's ({e})"))
    })
    .join()
    .map_err(|_| "failed".to_string())??;
    understood(&line)
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::access::Access;
    use super::super::listener::Controller;
    use super::*;

    #[tokio::test]
    async fn the_person_here_manages_it_over_the_socket() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("lm-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(SOCKET);
        let web = Arc::new(Web { access: Arc::new(Access::open(None, "ab01cd23ef456789".repeat(4)).unwrap()), controller: Controller::default(), computer: "x".into(), addresses: Default::default(), clipboard: Default::default(), certs: None, direct_port: Default::default(), config: Default::default(), chat: Default::default(), notices: Default::default(), terminal: Default::default(), wol: Default::default(), files: Default::default() });
        let task = tokio::spawn(serve(path.clone(), web.clone()));
        while !path.exists() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let ask = |r: Request| {
            let path = path.clone();
            async move { tokio::task::spawn_blocking(move || super::ask(&path, &r)).await.unwrap() }
        };
        let pair = |f: &str| Request::Pair { fingerprint: f.into(), trust_network: false };
        assert!(ask(pair("ab01cd23ef456789")).await.is_err(), "no password yet");
        assert!(ask(Request::Password { password: "short".into() }).await.is_err());
        assert!(ask(Request::Password { password: "a-long-password".into() }).await.is_ok());
        for no in ["", "ab01cd23ef45678", "ab01cd23ef456788"] {
            assert!(ask(pair(no)).await.is_err(), "{no}");
            assert_eq!(ask(Request::Pending).await.unwrap()["open"], false);
        }
        let status = ask(Request::Status).await.unwrap().to_string();
        assert!(!status.contains("ab01cd23"), "nothing to copy the fingerprint from");
        assert_eq!(ask(pair("AB:01:CD:23:EF:45:67:89")).await.unwrap()["code"].as_str().unwrap().len(), 9);
        assert_eq!(ask(Request::Pending).await.unwrap()["open"], true);
        ask(Request::ClosePairing).await.unwrap();
        assert_eq!(ask(Request::Pending).await.unwrap()["open"], false);
        assert!(ask(Request::Answer { check: "1".into(), accept: true }).await.is_err());
        assert!(ask(Request::Revoke { id: "x".into() }).await.is_err());
        // Let in, only to look.
        let code = ask(pair("AB:01:CD:23:EF:45:67:89")).await.unwrap()["code"].as_str().unwrap().to_string();
        let browser = super::super::access::tests::Browser::new();
        let (_, check) = web.access.pair(&code, "a-long-password", "Chrome", &browser.public(), "192.168.1.9".parse().unwrap(), Instant::now()).await.unwrap();
        ask(Request::LetLook { check }).await.unwrap();
        let devices = ask(Request::Devices).await.unwrap()["devices"].clone();
        assert!(devices[0]["view"] == true && web.access.only_looks(devices[0]["id"].as_str().unwrap()), "{devices}");
        assert!(ask(Request::Link { fingerprint: String::new() }).await.is_err(), "no address");
        *web.addresses.lock().unwrap() = vec!["https://192.168.1.5:6868".into(), "https://100.96.0.5:6868".into()];
        let links = ask(Request::Link { fingerprint: " ".into() }).await.unwrap()["links"].clone();
        assert_eq!(links[0], json!({ "address": "192.168.1.5", "link": "https://192.168.1.5:6868", "ready": false }), "no secret before the fingerprint");
        assert!(links[1]["link"].as_str().unwrap().starts_with("https://100.96.0.5:6868/#lm="));
        assert!(ask(Request::Link { fingerprint: "ab01cd23ef456788".into() }).await.is_err());
        let links = ask(Request::Link { fingerprint: "AB:01:CD:23:EF:45:67:89".into() }).await.unwrap()["links"].clone();
        assert!(links[0]["link"].as_str().unwrap().starts_with("https://192.168.1.5:6868/#lm="), "{links}");
        assert_eq!(links[1]["address"], "100.96.0.5");
        assert_eq!(ask(Request::Pending).await.unwrap()["open"], true);
        let shown = ask(Request::Status).await.unwrap().to_string();
        assert!(!shown.contains("#lm=") && !shown.contains(links[0]["link"].as_str().unwrap().split('=').nth(1).unwrap()));
        let status = ask(Request::Status).await.unwrap();
        assert!(status["password"] == true && !status.to_string().contains("a-long"));
        assert!(ask(Request::Invite).await.is_err(), "no certificates here, so no such link");
        // The switch holds at once, and after the next start.
        let file = dir.join("agent_config.json").to_string_lossy().into_owned();
        crate::pairing::save_config(&crate::pairing::AgentConfig { port: 7000, ..Default::default() }, &file).unwrap();
        web.config.set(file.clone()).unwrap();
        assert_eq!(ask(Request::Status).await.unwrap()["clipboard"], false);
        for on in [true, false] {
            ask(Request::Clipboard { on }).await.unwrap();
            let kept = crate::pairing::load_config(&file).unwrap();
            assert_eq!((kept.allow_clipboard, kept.port), (on, 7000));
            assert_eq!(ask(Request::Status).await.unwrap()["clipboard"], on);
        }
        assert_eq!(ask(Request::Status).await.unwrap()["wake_others"], super::super::wol::supported().then_some(false).map_or(Value::Null, Value::from));
        if super::super::wol::supported() {
            // More only while nobody is in control; less at once.
            let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
            assert!(web.controller.enter("c", "d", "10.0.0.1".parse().unwrap()) && web.controller.claim("d", "c", &tx, None).is_ok());
            assert!(ask(Request::WakeOthers { on: true }).await.is_err() && !web.wol.is_on());
            web.controller.leave("c");
            ask(Request::WakeOthers { on: true }).await.unwrap();
            assert!(web.wol.is_on() && crate::pairing::load_config(&file).unwrap().wake_others);
            assert!(web.controller.enter("c", "d", "10.0.0.1".parse().unwrap()) && web.controller.claim("d", "c", &tx, None).is_ok());
            ask(Request::WakeOthers { on: false }).await.unwrap();
            assert!(!web.wol.is_on() && !crate::pairing::load_config(&file).unwrap().wake_others);
            web.wol.on.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        std::fs::write(&file, "{").unwrap();
        assert!(ask(Request::WakeOthers { on: false }).await.is_err() && !web.wol.is_on(), "off, though it cannot be written");
        assert!(ask(Request::Clipboard { on: true }).await.is_err(), "a file that cannot be read is not written over");
        assert_eq!(ask(Request::Status).await.unwrap()["clipboard"], false);
        task.abort();
        let _ = std::fs::remove_dir_all(dir);
    }
}
