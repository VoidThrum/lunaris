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
use quinn::{RecvStream, SendStream};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tracing::{debug, error, info, warn};
use wtransport_proto::bytes::BufferReader;
use wtransport_proto::frame::{Frame, FrameKind};
use wtransport_proto::headers::Headers;
use wtransport_proto::session::{SessionRequest, SessionResponse};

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
/// More than the clock may have been wrong for: then the old ones go.
const MANY: usize = 600;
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
        // By the clock alone nothing goes: one that is wrong for a moment (a
        // flat battery) must not cost the certificates devices were told.
        if kept.len() > MANY {
            kept.retain(|k| k.from + PERIOD + DAY > now);
        }
        let mut changed = kept.len() != before;
        let first = now / PERIOD * PERIOD;
        // (A quarter of what is ahead may be used up before more is made.)
        if kept.iter().map(|k| k.from).filter(|from| *from < now + AHEAD).max().is_none_or(|last| last < now + AHEAD * 3 / 4) || !kept.iter().any(|k| k.from == first) {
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

    /// SHA-256 of the one in use and those to come, hex. (Not those made while
    /// the clock was far ahead.)
    pub fn hashes(&self, now: u64) -> Vec<String> {
        self.0.iter().filter(|k| k.from + PERIOD + DAY > now && k.from < now + AHEAD).map(|k| crate::pairing::to_hex(ring::digest::digest(&ring::digest::SHA256, &k.cert).as_ref())).collect()
    }

    fn server(&self, now: u64) -> Result<quinn::ServerConfig, String> {
        let k = self.current(now).ok_or("no certificate for today")?;
        let cert = rustls::pki_types::CertificateDer::from(k.cert.clone());
        let key = rustls::pki_types::PrivatePkcs8KeyDer::from(k.key.clone());
        let mut tls = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|e| e.to_string())?
            .with_no_client_auth()
            .with_single_cert(vec![cert], key.into())
            .map_err(|e| e.to_string())?;
        tls.alpn_protocols = vec![b"h3".to_vec()];
        let crypto = quinn::crypto::rustls::QuicServerConfig::try_from(tls).map_err(|e| e.to_string())?;
        let mut config = quinn::ServerConfig::with_crypto(Arc::new(crypto));
        // Little for whoever is not signed in: what they send waits here.
        let mut transport = quinn::TransportConfig::default();
        transport
            .max_concurrent_bidi_streams(4u32.into())
            .max_concurrent_uni_streams(8u32.into())
            .stream_receive_window((64u32 * 1024).into())
            .receive_window((256u32 * 1024).into())
            .send_window(512 * 1024)
            .datagram_receive_buffer_size(Some(8 * 1024))
            .keep_alive_interval(Some(Duration::from_secs(10)))
            .max_idle_timeout(Some(quinn::IdleTimeout::from(quinn::VarInt::from_u32(30_000))));
        config.transport_config(Arc::new(transport)).migration(false);
        config.max_incoming(64).incoming_buffer_size(64 * 1024).incoming_buffer_size_total(1024 * 1024);
        Ok(config)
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

/// IPv6 and IPv4; IPv4 alone where IPv6 is off.
fn socket(port: u16) -> std::io::Result<std::net::UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let both = || -> std::io::Result<std::net::UdpSocket> {
        let socket = Socket::new(Domain::IPV6, Type::DGRAM, Some(Protocol::UDP))?;
        socket.set_only_v6(false)?;
        socket.bind(&std::net::SocketAddr::from((std::net::Ipv6Addr::UNSPECIFIED, port)).into())?;
        Ok(socket.into())
    };
    match both() {
        Err(e) if e.kind() != std::io::ErrorKind::AddrInUse => std::net::UdpSocket::bind(("0.0.0.0", port)),
        other => other,
    }
}

fn endpoint(certs: &Certs, port: u16) -> Result<quinn::Endpoint, String> {
    let config = certs.server(unix_now())?;
    let socket = socket(port).map_err(|e| format!("UDP port {port}: {e}"))?;
    quinn::Endpoint::new(quinn::EndpointConfig::default(), Some(config), socket, Arc::new(quinn::TokioRuntime)).map_err(|e| e.to_string())
}

/// Closed however it is left: connections do not outlive the listener.
struct Listening(quinn::Endpoint);

impl Drop for Listening {
    fn drop(&mut self) {
        self.0.close(0u32.into(), b"");
    }
}

/// Serves until dropped.
pub(super) async fn serve(port: u16, shared: Shared, open: Arc<Open>) {
    let Some(certs) = shared.web.certs.clone() else { return };
    loop {
        match endpoint(&certs, port) {
            Ok(endpoint) => listen(Listening(endpoint), &certs, &shared, &open).await,
            Err(e) => error!("Direct: links do not work: {e}"),
        }
        // The port is taken, or the network went away under the socket.
        shared.web.direct_port.store(0, std::sync::atomic::Ordering::SeqCst);
        tokio::time::sleep(Duration::from_secs(10)).await;
    }
}

async fn listen(listening: Listening, certs: &Certs, shared: &Shared, open: &Arc<Open>) {
    let endpoint = &listening.0;
    let Ok(here) = endpoint.local_addr() else { return };
    shared.web.direct_port.store(here.port(), std::sync::atomic::Ordering::SeqCst);
    info!("Direct: UDP port {}", here.port());
    let mut period = unix_now() / PERIOD;
    let mut look = tokio::time::interval(Duration::from_secs(60));
    let mut connections = tokio::task::JoinSet::new();
    loop {
        while connections.try_join_next().is_some() {}
        let incoming = tokio::select! {
            // First: whoever knocks without end does not keep it from coming.
            biased;
            _ = look.tick() => {
                // The next certificate, in time.
                if unix_now() / PERIOD != period {
                    match certs.server(unix_now()) {
                        Ok(config) => {
                            endpoint.set_server_config(Some(config));
                            period = unix_now() / PERIOD;
                        }
                        Err(e) => warn!("Direct: the next certificate: {e}"),
                    }
                }
                continue;
            }
            incoming = endpoint.accept() => match incoming {
                Some(incoming) => incoming,
                None => return,
            },
        };
        let ip = incoming.remote_address().ip().to_canonical();
        if !super::net::peer_allowed(ip) {
            incoming.ignore();
            continue;
        }
        // Whoever sends in another's name costs nothing, and takes no place.
        if !incoming.remote_address_validated() {
            let _ = incoming.retry();
            continue;
        }
        let Some(slot) = admit(open, ip) else {
            incoming.refuse();
            continue;
        };
        let Ok(connecting) = incoming.accept() else { continue };
        let shared = shared.clone();
        connections.spawn(async move {
            let known = slot.known();
            tokio::select! {
                _ = known.out.notified() => debug!("Direct: a connection of {ip} made room for another"),
                _ = connection(connecting, shared, ip, known.clone()) => {}
            }
            drop(slot);
        });
    }
}

/// Closed however it is left: nothing of it stays when its place is given on.
struct Held(quinn::Connection);

impl Drop for Held {
    fn drop(&mut self) {
        self.0.close(0u32.into(), b"");
    }
}

async fn connection(connecting: quinn::Connecting, shared: Shared, ip: std::net::IpAddr, known: Arc<Known>) {
    let Ok(Ok(quic)) = tokio::time::timeout(HANDSHAKE_TIMEOUT, connecting).await else { return };
    let held = Held(quic);
    let Ok(Some((out, incoming, rest))) = tokio::time::timeout(HANDSHAKE_TIMEOUT, web_transport(&held.0)).await else { return };
    tokio::select! {
        _ = rest.ended() => {}
        _ = talk(out, incoming, shared, ip, &known) => {}
    }
}

async fn talk(mut out: SendStream, incoming: RecvStream, shared: Shared, ip: std::net::IpAddr, known: &Known) {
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
    // something else happens meanwhile. Ended with this one.
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    let mut reader = tokio::task::JoinSet::new();
    reader.spawn(async move {
        while let Some(line) = lines.next().await {
            if tx.send(line).await.is_err() {
                return;
            }
        }
    });
    run_session(Outgoing::Direct(out), Incoming::Direct(rx), shared, token, device, ip, known).await;
}

// ---- WebTransport over HTTP/3, as far as one stream needs it ----

/// SETTINGS on the control stream: no dynamic QPACK table, extended CONNECT,
/// datagrams and WebTransport (with the numbers older browsers know it by).
const SETTINGS: &[(u64, u64)] = &[(0x01, 0), (0x07, 0), (0x08, 1), (0x33, 1), (0xffd277, 1), (0x2b60_3742, 1), (0xc671_706a, 1), (0x14e9_cd29, 1)];
/// What begins a WebTransport stream both sides write to.
const STREAM: u64 = 0x41;
const MAX_HEADERS: usize = 8 * 1024;

fn varint(n: u64, out: &mut Vec<u8>) {
    match n {
        0..=0x3f => out.push(n as u8),
        0x40..=0x3fff => out.extend((n as u16 | 0x4000).to_be_bytes()),
        0x4000..=0x3fff_ffff => out.extend((n as u32 | 0x8000_0000).to_be_bytes()),
        _ => out.extend((n | 0xc000_0000_0000_0000).to_be_bytes()),
    }
}

fn settings() -> Vec<u8> {
    let mut body = Vec::new();
    for (id, value) in SETTINGS {
        varint(*id, &mut body);
        varint(*value, &mut body);
    }
    // A control stream (0), its first frame SETTINGS (4).
    let mut out = vec![0, 4];
    varint(body.len() as u64, &mut out);
    out.extend(body);
    out
}

/// The request that begins `data`: None while there is more to come.
fn request(data: &[u8]) -> Option<Result<SessionRequest, ()>> {
    let mut reader = BufferReader::new(data);
    loop {
        match Frame::read(&mut reader) {
            Ok(None) => return (data.len() >= MAX_HEADERS).then_some(Err(())),
            // Sent to see whether it is passed over.
            Ok(Some(f)) if matches!(f.kind(), FrameKind::Exercise(_)) => {}
            Ok(Some(f)) if matches!(f.kind(), FrameKind::Headers) => {
                return Some(Headers::with_frame(&f).map_err(|_| ()).and_then(|h| SessionRequest::try_from(h).map_err(|_| ())));
            }
            _ => return Some(Err(())),
        }
    }
}

/// What has to stay open as long as the session.
struct Rest {
    _control: SendStream,
    _answer: SendStream,
    asked: RecvStream,
}

impl Rest {
    /// A page that goes ends its request; the connection below may stay.
    async fn ended(mut self) {
        let mut part = [0u8; 1024];
        while let Ok(Some(_)) = self.asked.read(&mut part).await {}
    }
}

async fn read_varint(stream: &mut RecvStream) -> Option<u64> {
    let mut first = [0u8; 1];
    stream.read_exact(&mut first).await.ok()?;
    let mut n = u64::from(first[0] & 0x3f);
    for _ in 1..1usize << (first[0] >> 6) {
        let mut next = [0u8; 1];
        stream.read_exact(&mut next).await.ok()?;
        n = n << 8 | u64::from(next[0]);
    }
    Some(n)
}

/// The page's session, and the one stream it opens.
async fn web_transport(quic: &quinn::Connection) -> Option<(SendStream, RecvStream, Rest)> {
    let mut control = quic.open_uni().await.ok()?;
    control.write_all(&settings()).await.ok()?;
    // (Its own control streams are left unread: nothing there matters here.)
    let (mut answer, mut asked) = quic.accept_bi().await.ok()?;
    let session = quinn::VarInt::from(answer.id()).into_inner();
    let mut data = Vec::new();
    let request = loop {
        let mut part = [0u8; 1024];
        let n = asked.read(&mut part).await.ok()??;
        data.extend(&part[..n]);
        if let Some(request) = request(&data) {
            break request.ok()?;
        }
    };
    let good = request.origin() == Some(PAGE_ORIGIN) && request.path() == "/pholink";
    let response = if good { SessionResponse::ok() } else { SessionResponse::forbidden() };
    let mut out = Vec::new();
    response.headers().generate_frame().write(&mut out).ok()?;
    answer.write_all(&out).await.ok()?;
    if !good {
        let _ = answer.finish();
        let _ = answer.stopped().await;
        return None;
    }
    let (send, mut receive) = quic.accept_bi().await.ok()?;
    if read_varint(&mut receive).await? != STREAM || read_varint(&mut receive).await? != session {
        return None;
    }
    Some((send, receive, Rest { _control: control, _answer: answer, asked }))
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
    /// What a link gives; then the browser's number for this computer's.
    PairBegin { id: u32, secret: String, name: String, public_key: String },
    PairReveal { id: u32, request: String, nonce: String },
    /// Of a page of before 0.9.6: that pairing can be relayed.
    #[serde(alias = "pair")]
    PairOld { id: u32, #[serde(rename = "secret")] _secret: String, #[serde(rename = "name")] _name: String, #[serde(rename = "public_key")] _key: String },
    Status { id: u32, request: String },
    Known { id: u32, device: String },
    Nonce { id: u32 },
    /// After the network was gone: the token this page signed in with.
    /// (and its key: a page of before signs nothing, and is asked for the
    /// password).
    Resume {
        id: u32,
        token: String,
        #[serde(default)]
        nonce: String,
        #[serde(default)]
        signature: String,
    },
    /// (`device` and what follows: it shows its key, so that it is forgotten
    /// also when its session has ended.)
    Logout {
        id: u32,
        token: String,
        #[serde(default)]
        device: String,
        #[serde(default)]
        nonce: String,
        #[serde(default)]
        signature: String,
    },
    Login {
        id: u32,
        device: String,
        nonce: String,
        signature: String,
        #[serde(default)]
        password: String,
        #[serde(default)]
        ticket: Option<String>,
        #[serde(default)]
        passkey: Option<super::passkey::Assertion>,
        #[serde(default)]
        remember: Option<super::passkey::Key>,
    },
}

/// The answer, and with it the session's token and device once signed in.
async fn respond(shared: &Shared, ip: std::net::IpAddr, line: &str) -> (String, Option<(String, String)>) {
    let access = &shared.web.access;
    let now = Instant::now();
    let Ok(ask) = serde_json::from_str::<Ask>(line) else { return (json!({ "error": "denied" }).to_string(), None) };
    let refused = |id: u32| json!({ "id": id, "error": "denied" });
    let (answer, token): (Value, _) = match ask {
        Ask::PairBegin { id, secret, name, public_key } => match access.pair_begin(&secret, &name, &public_key, ip, now) {
            Ok((request, commitment)) => (json!({ "id": id, "request": request, "commitment": commitment, "cert": access.cert }), None),
            Err(_) => (refused(id), None),
        },
        Ask::PairReveal { id, request, nonce } => match access.pair_reveal(&request, &nonce, now) {
            Ok(nonce) => (json!({ "id": id, "nonce": nonce }), None),
            Err(_) => (refused(id), None),
        },
        Ask::PairOld { id, .. } => (refused(id), None),
        Ask::Status { id, request } => match access.pair_status(&request, now) {
            PairStatus::Waiting => (json!({ "id": id, "state": "waiting" }), None),
            PairStatus::Refused => (json!({ "id": id, "state": "refused" }), None),
            PairStatus::Accepted { device, cert, ticket } => (json!({ "id": id, "state": "accepted", "device": device, "cert": cert, "ticket": ticket }), None),
        },
        Ask::Known { id, device } => (json!({ "id": id, "known": access.known(&device), "passkey": access.passkey(&device, unix_now()) }), None),
        Ask::Nonce { id } => (json!({ "id": id, "nonce": access.nonce(unix_now()) }), None),
        Ask::Resume { id, token, nonce, signature } => match access.resume(&token, &nonce, &signature, PAGE_ORIGIN, unix_now(), now) {
            Ok(device) => {
                let mut answer = shared.web.about(&device.id);
                answer["id"] = json!(id);
                answer["bound"] = json!(true);
                answer["signout"] = json!(true);
                (answer, Some((token, device.id)))
            }
            Err(_) => (refused(id), None),
        },
        Ask::Logout { id, token, device, nonce, signature } => {
            access.logout(&token);
            if !device.is_empty() && access.sign_out_signed(&device, &nonce, &signature, PAGE_ORIGIN, unix_now()).is_err() {
                return (refused(id).to_string(), None);
            }
            (json!({ "id": id }), None)
        }
        Ask::Login { id, device, nonce, signature, password, ticket, passkey, remember } => {
            let login = Login { device: &device, nonce: &nonce, signature: &signature, password: &password, ticket: ticket.as_deref(), passkey: passkey.as_ref(), remember: remember.as_ref() };
            match access.login(login, PAGE_ORIGIN, ip, unix_now(), now).await {
                Ok(token) => {
                    let mut answer = shared.web.about(&device);
                    answer["id"] = json!(id);
                    answer["token"] = json!(token);
                    if let Some(key) = &remember {
                        answer["remembered"] = json!(access.remembers(&device, key, unix_now()));
                    }
                    // Coming back takes a signature (way.js).
                    answer["bound"] = json!(true);
                answer["signout"] = json!(true);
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
        open: Arc<Open>,
    }

    async fn site() -> Site {
        let access = Arc::new(Access::open(None, "ab".repeat(32)).unwrap());
        access.set_password(PW).unwrap();
        let certs = Arc::new(Certs::open(None, unix_now()).unwrap());
        let web = Arc::new(Web { access, controller: Controller::default(), computer: "den-pc".into(), addresses: Default::default(), clipboard: Default::default(), certs: Some(certs), direct_port: Default::default(), config: Default::default(), chat: Default::default(), notices: Default::default(), terminal: Default::default(), wol: Default::default(), files: Default::default() });
        let (tx, inbound) = mpsc::unbounded_channel();
        let (running_tx, running) = tokio::sync::watch::channel(());
        let shared = Shared::new(web.clone(), crate::hub::Hub::new(), tx, running);
        let open = Arc::new(Open::default());
        let task = tokio::spawn({
            let open = open.clone();
            async move {
                let _running = running_tx;
                serve(0, shared, open).await
            }
        });
        while web.direct_port.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let port = web.direct_port.load(std::sync::atomic::Ordering::SeqCst);
        Site { web, port, inbound, task, open }
    }

    struct Page {
        _endpoint: wtransport::Endpoint<wtransport::endpoint::endpoint_side::Client>,
        _connection: wtransport::Connection,
        out: wtransport::SendStream,
        lines: tokio::io::Lines<BufReader<wtransport::RecvStream>>,
    }

    impl Site {
        async fn connect_as(&self, hash: &str, origin: Option<&str>, path: &str) -> Option<Page> {
            let bytes: Vec<u8> = (0..hash.len()).step_by(2).map(|i| u8::from_str_radix(&hash[i..i + 2], 16).unwrap()).collect();
            let digest = wtransport::tls::Sha256Digest::new(bytes.try_into().unwrap());
            let config = wtransport::ClientConfig::builder().with_bind_default().with_server_certificate_hashes([digest]).build();
            let endpoint = wtransport::Endpoint::client(config).unwrap();
            let mut options = wtransport::endpoint::ConnectOptions::builder(format!("https://127.0.0.1:{}{path}", self.port));
            if let Some(origin) = origin {
                options = options.add_header("origin", origin);
            }
            let connection = tokio::time::timeout(Duration::from_secs(5), endpoint.connect(options.build())).await.ok()?.ok()?;
            let (out, incoming) = connection.open_bi().await.ok()?.await.ok()?;
            Some(Page { _endpoint: endpoint, _connection: connection, out, lines: BufReader::new(incoming).lines() })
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
            let line = tokio::time::timeout(Duration::from_secs(3), self.lines.next_line()).await.ok()?.ok()??;
            serde_json::from_str(&line).ok()
        }
        async fn ask(&mut self, ask: Value) -> Value {
            self.raw(&ask.to_string()).await.expect("an answer")
        }
        /// The computer closes: waiting in vain is not it.
        async fn gone(&mut self) {
            let line = tokio::time::timeout(Duration::from_secs(5), self.lines.next_line()).await.expect("closed, not silent");
            assert!(!matches!(line, Ok(Some(_))), "{line:?}");
        }
        async fn login(&mut self, web: &Web, b: &Browser, password: &str, ticket: Option<&str>) -> Value {
            let nonce = self.ask(json!({ "op": "nonce", "id": 1 })).await["nonce"].as_str().unwrap().to_string();
            let signature = b.sign(PAGE_ORIGIN, &web.access.cert, &nonce);
            self.ask(json!({ "op": "login", "id": 2, "device": b.id, "nonce": nonce, "signature": signature, "password": password, "ticket": ticket })).await
        }
    }

    fn pair(secret: &str, b: &Browser) -> Value {
        json!({ "op": "pair_begin", "id": 1, "secret": secret, "name": "Chrome", "public_key": b.public() })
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
        let secret = s.web.access.open_direct(&["aa".into()], Instant::now()).unwrap();
        let old = json!({ "op": "pair", "id": 9, "secret": secret, "name": "Chrome", "public_key": b.public() });
        assert_eq!(page.ask(old).await, json!({ "id": 9, "error": "denied" }), "a page of before is told, and uses nothing up");
        let begun = page.ask(pair(&secret, &b)).await;
        assert_eq!(begun["cert"], s.web.access.cert.as_str());
        let request = begun["request"].as_str().unwrap().to_string();
        assert_eq!(page.ask(json!({ "op": "pair_reveal", "id": 5, "request": request, "nonce": "x" })).await["error"], "denied");
        let ours = page.ask(json!({ "op": "pair_reveal", "id": 6, "request": request, "nonce": "00".repeat(32) })).await["nonce"].as_str().unwrap().to_string();
        b.bind = super::super::access::tests::bind_of(&b, &secret, &s.web.access.cert, &["aa".into()], &"00".repeat(32), &ours);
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
        let resume = |by: &Browser, token: &str| {
            let nonce = s.web.access.nonce(unix_now());
            json!({ "op": "resume", "id": 1, "token": token, "nonce": nonce, "signature": by.sign_resume(PAGE_ORIGIN, &s.web.access.cert, &nonce, token) })
        };
        let mut page = s.page().await;
        assert_eq!(page.ask(resume(&b, &"00".repeat(32))).await["error"], "denied");
        assert_eq!(page.ask(json!({ "op": "resume", "id": 1, "token": token })).await["error"], "denied", "the token alone");
        let other = paired(&s.web.access).await;
        assert_eq!(page.ask(resume(&other, &token)).await["error"], "denied", "another device's");
        assert_eq!(page.ask(resume(&b, &token)).await["computer"], "den-pc");
        s.web.access.sign_out(&b.id).unwrap();
        page.gone().await;
        let mut page = s.page().await;
        assert_eq!(page.ask(resume(&b, &token)).await["error"], "denied");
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
        let secret = a.open_direct(&["aa".into()], now).unwrap();
        let ip = "192.168.1.5".parse().unwrap();
        assert!(a.pair_link(&secret, "x", &Browser::new().public(), ip, ip, true, now).is_err());
        assert!(a.pair(&secret, PW, "x", &Browser::new().public(), ip, now).await.is_err());
        assert!(!a.pairing_open(now), "strangers are not told");
        // And the other way round.
        let other = a.open_link(&[ip], true, now).unwrap();
        assert!(a.pair_begin(&other[0].1, "x", &Browser::new().public(), ip, now).is_err());
        assert!(a.pair_begin(&secret, "x", &Browser::new().public(), ip, now).is_err(), "replaced");
        let secret = a.open_direct(&["aa".into()], now).unwrap();
        assert!(a.pair_begin(&secret, "x", &Browser::new().public(), ip, now + Duration::from_secs(600)).is_err(), "late");
        let stranger = "192.168.9.9".parse().unwrap();
        for _ in 0..100 {
            assert!(a.pair_begin(&"00".repeat(16), "x", &Browser::new().public(), stranger, now).is_err());
        }
        assert!(a.pair_begin(&secret, "x", &Browser::new().public(), stranger, now).is_err(), "locked");
        a.close_pairing();
        assert!(a.pair_begin(&secret, "x", &Browser::new().public(), ip, now).is_err(), "closed");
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
            assert!(later.server(now + ahead).is_ok());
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

    #[test]
    fn a_wrong_clock_costs_no_certificate() {
        let now = 1_800_000_000;
        let dir = std::env::temp_dir().join(format!("pholink-clock-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let told = Certs::open(Some(&dir), now).unwrap().hashes(now);
        for wrong in [now + 20 * 365 * DAY, now + 30 * 365 * DAY, 0] {
            assert!(Certs::open(Some(&dir), wrong).unwrap().server(wrong).is_ok(), "{wrong}");
        }
        let again = Certs::open(Some(&dir), now).unwrap();
        let used = again.current(now).unwrap();
        let hash = crate::pairing::to_hex(ring::digest::digest(&ring::digest::SHA256, &used.cert).as_ref());
        assert!(told.contains(&hash));
        // And what a device is told stays what it takes (readPlace, way.js).
        assert!(again.hashes(now).len() <= 128, "{}", again.hashes(now).len());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The page served here needs none of this: it goes on without.
    #[test]
    fn unreadable_certificates_leave_the_served_page() {
        let dir = std::env::temp_dir().join(format!("pholink-site-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(FILE), "{").unwrap();
        let site = super::super::open(Some(&dir)).unwrap();
        assert!(site.web.certs.is_none());
        assert_eq!(std::fs::read(dir.join(FILE)).unwrap(), b"{", "left as it is");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A link for browsers paired already opens nothing, and names no more
    /// addresses than a page takes.
    #[tokio::test]
    async fn the_link_to_a_new_address_has_no_secret() {
        use super::super::control::{answer, Request};
        use base64::Engine;
        let s = site().await;
        *s.web.addresses.lock().unwrap() = (1..=40).map(|n| format!("https://192.168.1.{n}:6868")).collect();
        let read = |made: Value| -> Value {
            let link = made["link"].as_str().unwrap().split('#').nth(1).unwrap().to_string();
            serde_json::from_slice(&base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(link).unwrap()).unwrap()
        };
        let link = read(answer(&s.web, Request::Address));
        assert!(link.get("s").is_none() && !s.web.access.link_open(Instant::now()), "{link}");
        assert_eq!((link["a"].as_array().unwrap().len(), link["h"].as_array().unwrap().len()), (16, 3));
        let invite = read(answer(&s.web, Request::Invite));
        assert_eq!(invite["s"].as_str().unwrap().len(), 32);
        assert!(s.web.access.link_open(Instant::now()));
        // Made while somebody is being invited, it takes nothing from them.
        answer(&s.web, Request::Address);
        assert!(s.web.access.pair_begin(invite["s"].as_str().unwrap(), "x", &Browser::new().public(), "192.168.1.5".parse().unwrap(), Instant::now()).is_ok());
    }

    #[tokio::test]
    async fn one_window_too_many_is_told_so() {
        let s = site().await;
        let b = paired(&s.web.access).await;
        let mut pages = Vec::new();
        for _ in 0..4 {
            let mut page = s.page().await;
            assert!(page.login(&s.web, &b, PW, None).await["token"].is_string());
            pages.push(page);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut page = s.page().await;
        assert!(page.login(&s.web, &b, PW, None).await["token"].is_string());
        let last = page.next().await.expect("told");
        assert_eq!((last["type"].as_str(), last["payload"]["message"].as_str()), (Some("Error"), Some("too many")), "{last}");
        page.gone().await;
    }

    /// A bare QUIC connection, for what no browser does.
    async fn quic(s: &Site) -> quinn::Connection {
        #[derive(Debug)]
        struct Any;
        use rustls::client::danger::*;
        impl ServerCertVerifier for Any {
            fn verify_server_cert(&self, _: &rustls::pki_types::CertificateDer<'_>, _: &[rustls::pki_types::CertificateDer<'_>], _: &rustls::pki_types::ServerName<'_>, _: &[u8], _: rustls::pki_types::UnixTime) -> Result<ServerCertVerified, rustls::Error> {
                Ok(ServerCertVerified::assertion())
            }
            fn verify_tls12_signature(&self, _: &[u8], _: &rustls::pki_types::CertificateDer<'_>, _: &rustls::DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
                Ok(HandshakeSignatureValid::assertion())
            }
            fn verify_tls13_signature(&self, _: &[u8], _: &rustls::pki_types::CertificateDer<'_>, _: &rustls::DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
                Ok(HandshakeSignatureValid::assertion())
            }
            fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
                vec![rustls::SignatureScheme::ECDSA_NISTP256_SHA256]
            }
        }
        let mut tls = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Any))
            .with_no_client_auth();
        tls.alpn_protocols = vec![b"h3".to_vec()];
        let mut endpoint = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
        endpoint.set_default_client_config(quinn::ClientConfig::new(Arc::new(quinn::crypto::rustls::QuicClientConfig::try_from(tls).unwrap())));
        endpoint.connect(format!("127.0.0.1:{}", s.port).parse().unwrap(), "x").unwrap().await.unwrap()
    }

    /// Its place and the connection end together: what is left open behind a
    /// place given on is counted by nobody.
    #[tokio::test]
    async fn a_connection_ends_with_its_place() {
        let s = site().await;
        let refused = quic(&s).await;
        let (mut out, _in) = refused.open_bi().await.unwrap();
        out.write_all(&[0x01, 0x02, 0xff, 0xff]).await.unwrap();
        tokio::time::timeout(Duration::from_secs(3), refused.closed()).await.expect("nonsense ends it");
        // Made to make room.
        let idle = quic(&s).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let held = s.open.held();
        assert_eq!(held.len(), 1);
        held[0].out.notify_one();
        tokio::time::timeout(Duration::from_secs(3), idle.closed()).await.expect("closed with its place");
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(s.open.held().is_empty());
    }

    /// How browsers close a page's session: the connection itself stays.
    #[tokio::test]
    async fn the_end_of_the_request_is_the_end() {
        let s = site().await;
        let c = quic(&s).await;
        let mut request = SessionRequest::new(format!("https://127.0.0.1:{}/pholink", s.port)).unwrap();
        request.insert("origin", PAGE_ORIGIN).unwrap();
        let mut data = Vec::new();
        request.headers().generate_frame().write(&mut data).unwrap();
        let (mut asked, mut answer) = c.open_bi().await.unwrap();
        asked.write_all(&data).await.unwrap();
        assert!(answer.read(&mut [0u8; 64]).await.unwrap().is_some());
        let (mut out, mut back) = c.open_bi().await.unwrap();
        let mut begin = Vec::new();
        varint(STREAM, &mut begin);
        varint(0, &mut begin);
        begin.extend(b"{\"op\":\"nonce\",\"id\":1}\n");
        out.write_all(&begin).await.unwrap();
        assert!(back.read(&mut [0u8; 256]).await.unwrap().is_some());
        assert_eq!(s.open.held().len(), 1);
        asked.finish().unwrap();
        tokio::time::timeout(Duration::from_secs(3), c.closed()).await.expect("closed");
    }

    /// One that says nothing, or does not take the refusal, does not stay.
    #[tokio::test]
    async fn the_opening_has_to_be_quick() {
        let s = site().await;
        let silent = quic(&s).await;
        tokio::time::timeout(HANDSHAKE_TIMEOUT + Duration::from_secs(3), silent.closed()).await.expect("closed");
    }

    #[tokio::test]
    async fn what_is_sent_unasked_does_not_pile_up() {
        let s = site().await;
        let c = quic(&s).await;
        let mut sent = 0;
        'streams: for _ in 0..16 {
            let Ok(Ok((mut out, _in))) = tokio::time::timeout(Duration::from_millis(200), c.open_bi()).await else { break };
            // (Not the first: that one is read.)
            if quinn::VarInt::from(out.id()).into_inner() == 0 {
                out.write_all(&[0x21]).await.unwrap();
            }
            loop {
                match tokio::time::timeout(Duration::from_millis(200), out.write(&[0x21; 4096])).await {
                    Ok(Ok(n)) => sent += n,
                    _ => continue 'streams,
                }
            }
        }
        // (What waits on this side to be sent is not there yet.)
        assert!(c.stats().udp_tx.bytes < 600 * 1024, "{} of {sent}", c.stats().udp_tx.bytes);
    }

    #[test]
    fn any_request_is_read_or_refused() {
        let mut seed = 1u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as u8
        };
        for _ in 0..100_000 {
            let len = next() as usize;
            let body: Vec<u8> = (0..len).map(|_| next()).collect();
            let mut data = vec![1];
            varint(len as u64, &mut data);
            data.extend(&body);
            let _ = request(&data);
            let _ = request(&body);
        }
        assert!(request(&[]).is_none() && request(&[0x21; MAX_HEADERS]).is_some());
        assert!(matches!(request(&[0, 1, 1]), Some(Err(()))), "data before the request");
        assert!(request(&[1, 0x40]).is_none());
    }
}
