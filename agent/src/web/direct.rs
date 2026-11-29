//! The way in for a page that is not served here: PhoLink's own page on
//! GitHub, loaded over ordinary HTTPS, connects by WebTransport (QUIC) and is
//! told by its link which certificate to expect. The browser checks that
//! before it sends anything, so nobody can be in between, and there is no
//! warning to click through and no fingerprint to compare.
//!
//! One stream carries lines of JSON: requests and answers until the device is
//! signed in, then the same signaling as the WebSocket.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tracing::{debug, error, info, warn};
use wtransport::tls::{Certificate, CertificateChain, PrivateKey};
use wtransport::{Endpoint, Identity, RecvStream, SendStream, ServerConfig};

use super::access::{unix_now, Login, PairStatus};
use super::listener::{admit, run_session, Incoming, Known, Open, Outgoing, Shared, HANDSHAKE_TIMEOUT, MAX_MESSAGE};

/// The only pages that may connect (checked on the request's `Origin`).
pub const PAGE_ORIGIN: &str = "https://voidthrum.github.io";
pub const PAGE: &str = "https://voidthrum.github.io/pholink/";

const DAY: u64 = 24 * 3600;
/// Browsers take a certificate named by its hash only when it is valid for at
/// most 14 days: one for every 12, a day longer at both ends for clocks that
/// differ.
const PERIOD: u64 = 12 * DAY;
/// How far ahead they are made: a paired device is told them, and finds this
/// computer after being away for so long.
const AHEAD: u64 = 730 * DAY;
const FILE: &str = "direct_certs.json";

/// How long one that is not signed in may say nothing, and stay at all.
const QUIET: Duration = Duration::from_secs(60);
const STAY: Duration = Duration::from_secs(600);
/// Requests before signing in (the page asks every second whether it was let in).
const REQUESTS: u32 = 900;

#[derive(Serialize, Deserialize, Clone)]
struct Kept {
    /// Start of its period, since 1970.
    from: u64,
    cert: Vec<u8>,
    key: Vec<u8>,
}

/// The certificates, by period.
pub struct Certs(Vec<Kept>);

impl Certs {
    /// Those kept in `dir`, with what is missing made and kept. A file that
    /// cannot be read is an error: new ones would shut every device out.
    pub fn open(dir: Option<&Path>, now: u64) -> Result<Self, String> {
        let file = dir.map(|d| d.join(FILE));
        let mut kept: Vec<Kept> = match file.as_deref().map(std::fs::read) {
            None => Vec::new(),
            Some(Ok(data)) => serde_json::from_slice(&data).map_err(|e| format!("{FILE}: {e}"))?,
            Some(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Some(Err(e)) => return Err(format!("{FILE}: {e}")),
        };
        let before = kept.len();
        kept.retain(|k| k.from + PERIOD + DAY > now);
        let mut changed = kept.len() != before;
        let first = now / PERIOD * PERIOD;
        // (A quarter of what is ahead may be used up before more is made.)
        if kept.iter().map(|k| k.from).max().is_none_or(|last| last < now + AHEAD * 3 / 4) || !kept.iter().any(|k| k.from == first) {
            let mut from = first;
            while from < now + AHEAD {
                if !kept.iter().any(|k| k.from == from) {
                    kept.push(make(from)?);
                }
                from += PERIOD;
            }
            changed = true;
        }
        kept.sort_by_key(|k| k.from);
        if let Some(file) = file.filter(|_| changed) {
            let data = serde_json::to_vec(&kept).map_err(|e| e.to_string())?;
            crate::pairing::write_private(&file, &data).map_err(|e| format!("{}: {e}", file.display()))?;
        }
        Ok(Self(kept))
    }

    fn current(&self, now: u64) -> Option<&Kept> {
        self.0.iter().find(|k| k.from == now / PERIOD * PERIOD)
    }

    /// SHA-256 of the one in use and those to come, hex.
    pub fn hashes(&self, now: u64) -> Vec<String> {
        self.0.iter().filter(|k| k.from + PERIOD + DAY > now).map(|k| crate::pairing::to_hex(ring::digest::digest(&ring::digest::SHA256, &k.cert).as_ref())).collect()
    }

    fn identity(&self, now: u64) -> Result<Identity, String> {
        let k = self.current(now).ok_or("no certificate for today")?;
        let cert = Certificate::from_der(k.cert.clone()).map_err(|e| e.to_string())?;
        Ok(Identity::new(CertificateChain::single(cert), PrivateKey::from_der_pkcs8(k.key.clone())))
    }
}

fn make(from: u64) -> Result<Kept, String> {
    let at = |t: u64| time::OffsetDateTime::from_unix_timestamp(t as i64).map_err(|e| e.to_string());
    let mut params = rcgen::CertificateParams::new(vec!["pholink".to_string()]).map_err(|e| e.to_string())?;
    params.not_before = at(from.saturating_sub(DAY))?;
    params.not_after = at(from + PERIOD + DAY - 1)?;
    // P-256: browsers take no other.
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).map_err(|e| e.to_string())?;
    let cert = params.self_signed(&key).map_err(|e| e.to_string())?;
    Ok(Kept { from, cert: cert.der().to_vec(), key: key.serialize_der() })
}

fn config(certs: &Certs, port: u16) -> Result<ServerConfig, String> {
    ServerConfig::builder()
        .with_bind_default(port)
        .with_identity(certs.identity(unix_now())?)
        .keep_alive_interval(Some(Duration::from_secs(10)))
        .max_idle_timeout(Some(Duration::from_secs(30)))
        .map(|c| c.allow_migration(false).build())
        .map_err(|_| "idle timeout".to_string())
}

/// Serves until dropped.
pub(super) async fn serve(port: u16, shared: Shared, open: Arc<Open>) {
    let Some(certs) = shared.web.certs.clone() else { return };
    let endpoint = match config(&certs, port).and_then(|c| Endpoint::server(c).map_err(|e| e.to_string())) {
        Ok(endpoint) => endpoint,
        Err(e) => {
            error!("Direct: links do not work: UDP port {port}: {e}");
            return;
        }
    };
    let bound = endpoint.local_addr().map(|a| a.port()).unwrap_or(port);
    shared.web.direct_port.store(bound, std::sync::atomic::Ordering::SeqCst);
    info!("Direct: UDP port {bound}");
    let mut period = unix_now() / PERIOD;
    let mut connections = tokio::task::JoinSet::new();
    loop {
        while connections.try_join_next().is_some() {}
        let incoming = tokio::select! {
            incoming = endpoint.accept() => incoming,
            _ = tokio::time::sleep(Duration::from_secs(60)) => {
                // The next certificate, in time.
                if unix_now() / PERIOD != period {
                    match config(&certs, port).and_then(|c| endpoint.reload_config(c, false).map_err(|e| e.to_string())) {
                        Ok(()) => period = unix_now() / PERIOD,
                        Err(e) => warn!("Direct: the next certificate: {e}"),
                    }
                }
                continue;
            }
        };
        let ip = incoming.remote_address().ip().to_canonical();
        if !super::net::peer_allowed(ip) {
            incoming.ignore();
            continue;
        }
        // Whoever sends in another's name costs nothing, and takes no place.
        if !incoming.remote_address_validated() {
            incoming.retry();
            continue;
        }
        let Some(slot) = admit(&open, ip) else {
            incoming.refuse();
            continue;
        };
        let shared = shared.clone();
        connections.spawn(async move {
            let known = slot.known();
            tokio::select! {
                _ = known.out.notified() => debug!("Direct: a connection of {ip} made room for another"),
                _ = connection(incoming, shared, ip, known.clone()) => {}
            }
            drop(slot);
        });
    }
}

async fn connection(incoming: wtransport::endpoint::IncomingSession, shared: Shared, ip: std::net::IpAddr, known: Arc<Known>) {
    let Ok(Ok(request)) = tokio::time::timeout(HANDSHAKE_TIMEOUT, incoming).await else { return };
    if request.origin() != Some(PAGE_ORIGIN) || request.path() != "/pholink" {
        request.forbidden().await;
        return;
    }
    let Ok(Ok(connection)) = tokio::time::timeout(HANDSHAKE_TIMEOUT, request.accept()).await else { return };
    let Ok(Ok((mut out, incoming))) = tokio::time::timeout(HANDSHAKE_TIMEOUT, connection.accept_bi()).await else { return };
    let mut lines = Lines(BufReader::new(incoming));
    let until = Instant::now() + STAY;
    let mut signed_in = None;
    for _ in 0..REQUESTS {
        let left = until.saturating_duration_since(Instant::now()).min(QUIET);
        let Ok(Some(line)) = tokio::time::timeout(left, lines.next()).await else { return };
        let (answer, token) = respond(&shared, ip, &line).await;
        if line_out(&mut out, &answer).await.is_err() {
            return;
        }
        if token.is_some() {
            signed_in = token;
            break;
        }
    }
    let Some((token, device)) = signed_in else { return };
    // Read in a task of its own: a line that is half there is not lost when
    // something else happens meanwhile.
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    let reader = tokio::spawn(async move {
        while let Some(line) = lines.next().await {
            if tx.send(line).await.is_err() {
                return;
            }
        }
    });
    run_session(Outgoing::Direct(out), Incoming::Direct(rx), shared, token, device, ip, &known).await;
    reader.abort();
    connection.close(0u32.into(), b"");
}

/// Lines of at most `MAX_MESSAGE` bytes; None at the end and for a longer one.
struct Lines(BufReader<RecvStream>);

impl Lines {
    async fn next(&mut self) -> Option<String> {
        let mut line = Vec::new();
        let n = (&mut self.0).take(MAX_MESSAGE as u64 + 1).read_until(b'\n', &mut line).await.ok()?;
        if n == 0 || line.pop() != Some(b'\n') {
            return None;
        }
        String::from_utf8(line).ok()
    }
}

pub(super) async fn line_out(out: &mut SendStream, text: &str) -> Result<(), ()> {
    let line = format!("{text}\n");
    match tokio::time::timeout(HANDSHAKE_TIMEOUT, out.write_all(line.as_bytes())).await {
        Ok(Ok(())) => Ok(()),
        _ => Err(()),
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Ask {
    /// What a link gives, or (with the password) a code typed from the screen.
    Pair { id: u32, secret: String, name: String, public_key: String },
    Status { id: u32, request: String },
    Known { id: u32, device: String },
    Nonce { id: u32 },
    /// After the network was gone: the token this page signed in with.
    Resume { id: u32, token: String },
    Logout { id: u32, token: String },
    Login {
        id: u32,
        device: String,
        nonce: String,
        signature: String,
        #[serde(default)]
        password: String,
        #[serde(default)]
        ticket: Option<String>,
    },
}

/// The answer, and with it the session's token and device once signed in.
async fn respond(shared: &Shared, ip: std::net::IpAddr, line: &str) -> (String, Option<(String, String)>) {
    let access = &shared.web.access;
    let now = Instant::now();
    let Ok(ask) = serde_json::from_str::<Ask>(line) else { return (json!({ "error": "denied" }).to_string(), None) };
    let refused = |id: u32| json!({ "id": id, "error": "denied" });
    let (answer, token): (Value, _) = match ask {
        Ask::Pair { id, secret, name, public_key } => match access.pair_direct(&secret, &name, &public_key, ip, now) {
            Ok((request, _)) => (json!({ "id": id, "request": request }), None),
            Err(_) => (refused(id), None),
        },
        Ask::Status { id, request } => match access.pair_status(&request, now) {
            PairStatus::Waiting => (json!({ "id": id, "state": "waiting" }), None),
            PairStatus::Refused => (json!({ "id": id, "state": "refused" }), None),
            PairStatus::Accepted { device, cert, ticket } => (json!({ "id": id, "state": "accepted", "device": device, "cert": cert, "ticket": ticket }), None),
        },
        Ask::Known { id, device } => (json!({ "id": id, "known": access.known(&device) }), None),
        Ask::Nonce { id } => (json!({ "id": id, "nonce": access.nonce(unix_now()) }), None),
        Ask::Resume { id, token } => match access.session(&token, now) {
            Some(device) => {
                let mut answer = shared.web.about();
                answer["id"] = json!(id);
                (answer, Some((token, device.id)))
            }
            None => (refused(id), None),
        },
        Ask::Logout { id, token } => {
            access.logout(&token);
            (json!({ "id": id }), None)
        }
        Ask::Login { id, device, nonce, signature, password, ticket } => {
            let login = Login { device: &device, nonce: &nonce, signature: &signature, password: &password, ticket: ticket.as_deref() };
            match access.login(login, PAGE_ORIGIN, ip, unix_now(), now).await {
                Ok(token) => {
                    let mut answer = shared.web.about();
                    answer["id"] = json!(id);
                    answer["token"] = json!(token);
                    (answer, Some((token, device)))
                }
                Err(_) => (refused(id), None),
            }
        }
    };
    (answer.to_string(), token)
}

#[cfg(test)]
mod tests {
    use super::super::access::tests::{paired, Browser, PW};
    use super::super::access::Access;
    use super::super::listener::{Controller, Web};
    use super::*;
    use common::SignalingMessage;
    use tokio::sync::mpsc;

    struct Site {
        web: Arc<Web>,
        port: u16,
        inbound: mpsc::UnboundedReceiver<SignalingMessage>,
        task: tokio::task::JoinHandle<()>,
    }

    async fn site() -> Site {
        let access = Arc::new(Access::open(None, "ab".repeat(32)).unwrap());
        access.set_password(PW).unwrap();
        let certs = Arc::new(Certs::open(None, unix_now()).unwrap());
        let web = Arc::new(Web { access, controller: Controller::default(), computer: "den-pc".into(), addresses: Default::default(), clipboard: Default::default(), certs: Some(certs), direct_port: Default::default() });
        let (tx, inbound) = mpsc::unbounded_channel();
        let (running_tx, running) = tokio::sync::watch::channel(());
        let shared = Shared::new(web.clone(), crate::hub::Hub::new(), tx, running);
        let task = tokio::spawn(async move {
            let _running = running_tx;
            serve(0, shared, Arc::new(Open::default())).await
        });
        while web.direct_port.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let port = web.direct_port.load(std::sync::atomic::Ordering::SeqCst);
        Site { web, port, inbound, task }
    }

    struct Page {
        _endpoint: Endpoint<wtransport::endpoint::endpoint_side::Client>,
        _connection: wtransport::Connection,
        out: SendStream,
        lines: Lines,
    }

    impl Site {
        async fn connect_as(&self, hash: &str, origin: Option<&str>, path: &str) -> Option<Page> {
            let bytes: Vec<u8> = (0..hash.len()).step_by(2).map(|i| u8::from_str_radix(&hash[i..i + 2], 16).unwrap()).collect();
            let digest = wtransport::tls::Sha256Digest::new(bytes.try_into().unwrap());
            let config = wtransport::ClientConfig::builder().with_bind_default().with_server_certificate_hashes([digest]).build();
            let endpoint = Endpoint::client(config).unwrap();
            let mut options = wtransport::endpoint::ConnectOptions::builder(format!("https://127.0.0.1:{}{path}", self.port));
            if let Some(origin) = origin {
                options = options.add_header("origin", origin);
            }
            let connection = tokio::time::timeout(Duration::from_secs(5), endpoint.connect(options.build())).await.ok()?.ok()?;
            let (out, incoming) = connection.open_bi().await.ok()?.await.ok()?;
            Some(Page { _endpoint: endpoint, _connection: connection, out, lines: Lines(BufReader::new(incoming)) })
        }

        async fn page(&self) -> Page {
            let hash = self.web.certs.as_ref().unwrap().hashes(unix_now())[0].clone();
            self.connect_as(&hash, Some(PAGE_ORIGIN), "/pholink").await.expect("connected")
        }
    }

    impl Page {
        async fn raw(&mut self, text: &str) -> Option<Value> {
            self.out.write_all(format!("{text}\n").as_bytes()).await.ok()?;
            self.next().await
        }
        async fn next(&mut self) -> Option<Value> {
            let line = tokio::time::timeout(Duration::from_secs(3), self.lines.next()).await.ok()??;
            serde_json::from_str(&line).ok()
        }
        async fn ask(&mut self, ask: Value) -> Value {
            self.raw(&ask.to_string()).await.expect("an answer")
        }
        /// The computer closes: waiting in vain is not it.
        async fn gone(&mut self) {
            let line = tokio::time::timeout(Duration::from_secs(5), self.lines.next()).await.expect("closed, not silent");
            assert!(line.is_none(), "{line:?}");
        }
        async fn login(&mut self, web: &Web, b: &Browser, password: &str, ticket: Option<&str>) -> Value {
            let nonce = self.ask(json!({ "op": "nonce", "id": 1 })).await["nonce"].as_str().unwrap().to_string();
            let signature = b.sign(PAGE_ORIGIN, &web.access.cert, &nonce);
            self.ask(json!({ "op": "login", "id": 2, "device": b.id, "nonce": nonce, "signature": signature, "password": password, "ticket": ticket })).await
        }
    }

    fn pair(secret: &str, b: &Browser) -> Value {
        json!({ "op": "pair", "id": 1, "secret": secret, "name": "Chrome", "public_key": b.public() })
    }

    async fn hears(rx: &mut mpsc::UnboundedReceiver<SignalingMessage>) -> Option<SignalingMessage> {
        tokio::time::timeout(Duration::from_millis(500), rx.recv()).await.ok().flatten()
    }

    #[tokio::test]
    async fn a_link_is_all_it_takes_besides_a_yes_here() {
        let mut s = site().await;
        let mut page = s.page().await;
        let mut b = Browser::new();
        assert_eq!(page.ask(pair(&"00".repeat(16), &b)).await["error"], "denied", "no link was made");
        let secret = s.web.access.open_direct(Instant::now()).unwrap();
        let request = page.ask(pair(&secret, &b)).await["request"].as_str().unwrap().to_string();
        assert_eq!(page.ask(pair(&secret, &Browser::new())).await["error"], "denied", "once");
        assert_eq!(page.ask(json!({ "op": "status", "id": 3, "request": request })).await["state"], "waiting");
        let pending = s.web.access.pending(Instant::now()).unwrap();
        assert!(s.web.access.devices().is_empty(), "nothing before the yes");
        s.web.access.answer(&pending.check, true, Instant::now()).unwrap();
        let status = page.ask(json!({ "op": "status", "id": 4, "request": request })).await;
        b.id = status["device"].as_str().unwrap().into();
        let answer = page.login(&s.web, &b, "", Some(&request)).await;
        assert_eq!(answer["computer"], "den-pc", "{answer}");
        assert!(answer["hashes"].as_array().unwrap().len() > 50);
        // From here on, signaling.
        page.out.write_all(b"{\"type\":\"RequestSession\",\"payload\":{\"client_id\":\"x\"}}\n").await.unwrap();
        assert!(matches!(hears(&mut s.inbound).await, Some(SignalingMessage::RequestSession { client_id, .. }) if client_id.starts_with("web-")));
        // Gone with the device, at once.
        s.web.access.revoke(&b.id).unwrap();
        assert!(matches!(hears(&mut s.inbound).await, Some(SignalingMessage::EndSession { .. })));
        page.gone().await;
        assert!(s.web.controller.device().is_none());
    }

    #[tokio::test]
    async fn a_page_comes_back_with_its_token_until_the_session_ends() {
        let s = site().await;
        let b = paired(&s.web.access).await;
        let mut page = s.page().await;
        let token = page.login(&s.web, &b, PW, None).await["token"].as_str().unwrap().to_string();
        drop(page);
        let resume = json!({ "op": "resume", "id": 1, "token": token });
        let mut page = s.page().await;
        assert_eq!(page.ask(json!({ "op": "resume", "id": 1, "token": "00".repeat(32) })).await["error"], "denied");
        assert_eq!(page.ask(resume.clone()).await["computer"], "den-pc");
        s.web.access.sign_out(&b.id);
        page.gone().await;
        let mut page = s.page().await;
        assert_eq!(page.ask(resume).await["error"], "denied");
        let again = page.login(&s.web, &b, PW, None).await["token"].as_str().unwrap().to_string();
        let mut page = s.page().await;
        page.ask(json!({ "op": "logout", "id": 1, "token": again })).await;
        assert!(s.web.access.peek(&again, Instant::now()).is_none());
    }

    #[tokio::test]
    async fn the_browser_refuses_another_certificate() {
        let s = site().await;
        assert!(s.connect_as(&"00".repeat(32), Some(PAGE_ORIGIN), "/pholink").await.is_none());
    }

    #[tokio::test]
    async fn only_the_page_may_connect() {
        let s = site().await;
        let hash = s.web.certs.as_ref().unwrap().hashes(unix_now())[0].clone();
        for origin in [None, Some("https://evil.example"), Some("null"), Some("http://voidthrum.github.io"), Some("https://voidthrum.github.io.evil.example")] {
            assert!(s.connect_as(&hash, origin, "/pholink").await.is_none(), "{origin:?}");
        }
        assert!(s.connect_as(&hash, Some(PAGE_ORIGIN), "/other").await.is_none());
        assert!(s.connect_as(&hash, Some(PAGE_ORIGIN), "/pholink").await.is_some());
    }

    /// Nothing of a computer but these answers before signing in.
    #[tokio::test]
    async fn without_signing_in_there_is_no_signaling() {
        let mut s = site().await;
        let mut page = s.page().await;
        for line in [
            r#"{"type":"RequestSession","payload":{}}"#,
            r#"{"type":"GetCapabilities","payload":{"target_id":"x"}}"#,
            r#"{"op":"about","id":1}"#,
            r#"{"op":"nonce","id":1,"more":1}"#,
            "nonsense",
        ] {
            let answer = page.raw(line).await.unwrap();
            assert_eq!(answer["error"], "denied", "{line}");
            assert!(!answer.to_string().contains("den-pc"));
        }
        assert!(hears(&mut s.inbound).await.is_none());
        assert_eq!(page.ask(json!({ "op": "known", "id": 1, "device": "00" })).await["known"], false);
    }

    #[tokio::test]
    async fn the_key_and_the_password_are_both_asked() {
        let s = site().await;
        let b = paired(&s.web.access).await;
        let mut page = s.page().await;
        assert_eq!(page.login(&s.web, &b, "wrong-password", None).await["error"], "denied");
        let mut thief = Browser::new();
        thief.id = b.id.clone();
        assert_eq!(page.login(&s.web, &thief, PW, None).await["error"], "denied");
        assert_eq!(page.login(&s.web, &b, "", Some(&"00".repeat(16))).await["error"], "denied");
        assert_eq!(page.ask(json!({ "op": "known", "id": 1, "device": b.id })).await["known"], true);
        assert!(page.login(&s.web, &b, PW, None).await["hashes"].is_array());
    }

    /// Made for the page that knows whom it speaks to: the page served here
    /// may be somebody else's, and has no use for it.
    #[tokio::test]
    async fn a_link_opens_this_way_only() {
        let s = site().await;
        let a = &s.web.access;
        let now = Instant::now();
        let secret = a.open_direct(now).unwrap();
        let ip = "192.168.1.5".parse().unwrap();
        assert!(a.pair_link(&secret, "x", &Browser::new().public(), ip, ip, true, now).is_err());
        assert!(a.pair(&secret, PW, "x", &Browser::new().public(), ip, now).await.is_err());
        assert!(!a.pairing_open(now), "strangers are not told");
        // And the other way round.
        let other = a.open_link(&[ip], true, now).unwrap();
        assert!(a.pair_direct(&other[0].1, "x", &Browser::new().public(), ip, now).is_err());
        assert!(a.pair_direct(&secret, "x", &Browser::new().public(), ip, now).is_err(), "replaced");
        let secret = a.open_direct(now).unwrap();
        assert!(a.pair_direct(&secret, "x", &Browser::new().public(), ip, now + Duration::from_secs(600)).is_err(), "late");
        let stranger = "192.168.9.9".parse().unwrap();
        for _ in 0..100 {
            assert!(a.pair_direct(&"00".repeat(16), "x", &Browser::new().public(), stranger, now).is_err());
        }
        assert!(a.pair_direct(&secret, "x", &Browser::new().public(), stranger, now).is_err(), "locked");
        a.close_pairing();
        assert!(a.pair_direct(&secret, "x", &Browser::new().public(), ip, now).is_err(), "closed");
    }

    #[tokio::test]
    async fn too_long_a_line_and_the_end_of_the_listener_end_a_connection() {
        let s = site().await;
        let mut page = s.page().await;
        let long = format!("{}{}\n", r#"{"op":"nonce","id":1}"#, " ".repeat(MAX_MESSAGE));
        let _ = page.out.write_all(long.as_bytes()).await;
        page.gone().await;
        let b = paired(&s.web.access).await;
        let mut page = s.page().await;
        assert!(page.login(&s.web, &b, PW, None).await["hashes"].is_array());
        s.task.abort();
        page.gone().await;
    }

    #[test]
    fn certificates_are_short_lived_and_known_ahead() {
        let now = 1_800_000_000;
        let dir = std::env::temp_dir().join(format!("pholink-certs-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = Certs::open(Some(&dir), now).unwrap();
        let hashes = first.hashes(now);
        assert!(hashes.len() > 55 && PERIOD + 2 * DAY <= 14 * DAY);
        // The same after a start, and what a device was told holds for long.
        assert_eq!(Certs::open(Some(&dir), now).unwrap().hashes(now), hashes);
        for ahead in [PERIOD, 100 * DAY, 400 * DAY] {
            let later = Certs::open(Some(&dir), now + ahead).unwrap();
            let used = later.current(now + ahead).unwrap();
            let hash = crate::pairing::to_hex(ring::digest::digest(&ring::digest::SHA256, &used.cert).as_ref());
            assert!(hashes.contains(&hash), "{ahead}");
            assert!(later.identity(now + ahead).is_ok());
        }
        assert!(Certs::open(Some(&dir), now + 1000 * DAY).unwrap().current(now + 1000 * DAY).is_some());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(dir.join(FILE)).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::write(dir.join(FILE), "{").unwrap();
        assert!(Certs::open(Some(&dir), now).is_err(), "not replaced: devices would be shut out");
        let _ = std::fs::remove_dir_all(dir);
    }
}
