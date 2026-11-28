//! The person at this computer speaks to the running agent: opening
//! pairing, accepting a device, revoking one, the password. A Unix socket
//! beside the config, for this account (and root) only: one JSON request a
//! line, one JSON answer a line. (Windows: the tray window, later.)

use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::listener::Web;

pub const SOCKET: &str = "control.sock";

#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Pair,
    ClosePairing,
    Pending,
    Answer { check: String, accept: bool },
    Devices,
    Revoke { id: String },
    Password { password: String },
    Status,
}

pub fn answer(web: &Web, request: Request) -> Value {
    let done = |r: Result<(), String>| match r {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "error": e }),
    };
    let now = Instant::now();
    match request {
        Request::Pair => match web.access.open_pairing(now) {
            Ok(code) => json!({ "code": code, "cert": web.access.cert }),
            Err(e) => json!({ "error": e }),
        },
        Request::ClosePairing => {
            web.access.close_pairing();
            json!({ "ok": true })
        }
        Request::Pending => json!({ "pending": web.access.pending(now), "open": web.access.pairing_open(now) }),
        Request::Answer { check, accept } => done(web.access.answer(&check, accept, now)),
        Request::Devices => {
            let devices: Vec<Value> = web.access.devices().into_iter().map(|d| json!({ "id": d.id, "name": d.name, "added": d.added, "last_used": d.last_used })).collect();
            json!({ "devices": devices })
        }
        Request::Revoke { id } => done(web.access.revoke(&id)),
        Request::Password { password } => done(web.access.set_password(&password)),
        Request::Status => json!({ "password": web.access.has_password(), "cert": web.access.cert, "controlled_by": web.controller.device() }),
    }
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

#[cfg(not(unix))]
pub async fn serve(_path: std::path::PathBuf, _web: Arc<Web>) {
    std::future::pending::<()>().await
}

/// One request to the running agent.
#[cfg(unix)]
pub fn ask(path: &std::path::Path, request: &Request) -> Result<Value, String> {
    use std::io::{BufRead, BufReader, Write};
    let mut stream = std::os::unix::net::UnixStream::connect(path)
        .map_err(|e| format!("Lunaris Mini is not running here, or not for this account ({}: {e})", path.display()))?;
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(30)));
    let text = serde_json::to_string(request).map_err(|e| e.to_string())?;
    stream.write_all(format!("{text}\n").as_bytes()).map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).map_err(|e| e.to_string())?;
    let answer: Value = serde_json::from_str(&line).map_err(|_| "no answer".to_string())?;
    match answer.get("error").and_then(Value::as_str) {
        Some(e) => Err(e.to_string()),
        None => Ok(answer),
    }
}

#[cfg(not(unix))]
pub fn ask(_path: &std::path::Path, _request: &Request) -> Result<Value, String> {
    Err("not available on this system yet".into())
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
        let web = Arc::new(Web { access: Arc::new(Access::open(None, "ab".into()).unwrap()), controller: Controller::default(), computer: "x".into() });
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
        assert!(ask(Request::Pair).await.is_err(), "no password yet");
        assert!(ask(Request::Password { password: "short".into() }).await.is_err());
        assert!(ask(Request::Password { password: "a-long-password".into() }).await.is_ok());
        assert_eq!(ask(Request::Pair).await.unwrap()["code"].as_str().unwrap().len(), 9);
        assert_eq!(ask(Request::Pending).await.unwrap()["open"], true);
        ask(Request::ClosePairing).await.unwrap();
        assert_eq!(ask(Request::Pending).await.unwrap()["open"], false);
        assert!(ask(Request::Answer { check: "1".into(), accept: true }).await.is_err());
        assert!(ask(Request::Revoke { id: "x".into() }).await.is_err());
        let status = ask(Request::Status).await.unwrap();
        assert!(status["password"] == true && !status.to_string().contains("a-long"));
        task.abort();
        let _ = std::fs::remove_dir_all(dir);
    }
}
