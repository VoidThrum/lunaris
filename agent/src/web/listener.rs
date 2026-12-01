//! The HTTPS listener: static page, pairing, sign-in and, for a signed-in
//! device only, the WebSocket that carries the session's signaling.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Extension, Path, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use common::SignalingMessage;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::json;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use super::access::{unix_now, Access, Denied, Login};
use super::net;
use crate::hub::Hub;

pub(super) const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_PER_ADDRESS: usize = 32;
/// More than a browser opens beside each other.
const BROWSER_OPENS: usize = 8;
// (Fewer in tests: opening them takes time.)
const MAX_CONNECTIONS: usize = if cfg!(test) { 40 } else { 256 };
/// Addresses a page takes from a link or after signing in (readPlace, way.js).
pub(super) const MAX_ADDRESSES_TOLD: usize = 16;
const MAX_BODY: usize = 4 * 1024;
pub(super) const MAX_MESSAGE: usize = 64 * 1024;
/// Candidates a browser may name for one session.
const MAX_CANDIDATES: u32 = 32;
const COOKIE: &str = "__Host-lm";
/// How long a device that was not let in waits before the person here is
/// asked about it again, at first and at most.
const ASK_AGAIN: Duration = Duration::from_secs(30);
const ASK_AGAIN_MAX: Duration = Duration::from_secs(3600);
/// Takings of control kept until they are told (half a second).
const MAX_BEGAN: usize = 64;
/// Messages the session logic has yet to look at, and their bytes: of one
/// connection (closed when it sends more); of a device, with what connections
/// of it that are gone left there; and of all that are not in control, whose
/// device has its own room whatever the others do. What does not fit in those
/// two is not passed on.
const MAX_QUEUED: (usize, usize) = (128, 512 * 1024);
const MAX_QUEUED_OF_DEVICE: (usize, usize) = (256, 1024 * 1024);
const MAX_QUEUED_IN_ALL: (usize, usize) = (1024, 4 * 1024 * 1024);
/// Open WebSockets of one device.
const MAX_PER_DEVICE: usize = 4;
const WAKE_EVERY: Duration = Duration::from_secs(1);
/// While nobody is in control: a device that only looks in does not keep this
/// computer from locking itself.
const WAKE_ALONE: Duration = if cfg!(test) { Duration::from_secs(3) } else { Duration::from_secs(10) };
const SLOW_EVERY: Duration = Duration::from_secs(1);
const PING: Duration = Duration::from_secs(15);
/// A browser that answers no ping is gone.
const SILENCE: Duration = Duration::from_secs(45);
const MESSAGES_PER_SEC: f64 = 50.0;
const MESSAGE_BURST: f64 = 200.0;

/// Who controls this computer: one connection at a time. And which
/// connections are open at all.
///
/// Ending control closes the stream here and now. The session logic takes
/// its messages one after the other and may be busy with a slow one, which a
/// browser can see to: cutting somebody off must not wait in that queue.
#[derive(Default)]
pub struct Controller(Mutex<Control>);

#[derive(Default)]
struct Control {
    holder: Option<Holder>,
    /// Whose turn it is: another number for another device, also after this
    /// program started again. And the device that had control last.
    turn: u64,
    last_device: String,
    /// Each taking of control, until it was told (remind.rs).
    began: Vec<super::remind::Who>,
    /// How many did not fit there.
    began_more: usize,
    /// Open connection -> its device, and where it comes from.
    open: HashMap<String, (String, IpAddr)>,
    /// Connections of devices that may only look.
    lookers: std::collections::HashSet<String>,
    /// The connection the person here is being asked about.
    asking: Option<String>,
    /// Device -> how often in a row it was not let in, and when last.
    refused: HashMap<String, (u32, Instant)>,
    /// Connection -> its device, and what the session logic has yet to look at
    /// of it: messages, bytes.
    queued: HashMap<String, (String, usize, usize)>,
    /// Connections the session logic heard a request of: it is told their end.
    heard: std::collections::HashSet<String>,
    /// When the screen was lit up last.
    woke: Option<Instant>,
}

struct Holder {
    device: String,
    conn: String,
    tx: mpsc::UnboundedSender<SignalingMessage>,
    /// Closes the stream, once there is one.
    close: Option<Box<dyn FnOnce() + Send>>,
    /// In the log until control ends, however it does.
    spell: Option<super::log::Spell>,
}

impl Drop for Holder {
    fn drop(&mut self) {
        if let Some(close) = self.close.take() {
            close();
        }
    }
}

impl Controller {
    fn lock(&self) -> std::sync::MutexGuard<'_, Control> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// `conn` may only look. Said before anything of it is heard.
    fn looks(&self, conn: &str) {
        self.lock().lookers.insert(conn.into());
    }

    /// Whether what `conn` does here counts; not of one that is gone, or never
    /// was.
    pub fn may_act(&self, conn: &str) -> bool {
        let control = self.lock();
        control.open.contains_key(conn) && !control.lookers.contains(conn)
    }

    /// Takes a new connection of `device` in, unless it has too many.
    pub(super) fn enter(&self, conn: &str, device: &str, from: IpAddr) -> bool {
        let mut control = self.lock();
        if control.open.values().filter(|(d, _)| d == device).count() >= MAX_PER_DEVICE {
            return false;
        }
        control.open.insert(conn.into(), (device.into(), from.to_canonical()));
        true
    }

    /// Whether `conn` may light up the screen at all: it is in control, or
    /// nobody is (true: then the person here is told).
    fn may_wake(&self, conn: &str) -> Option<bool> {
        let control = self.lock();
        match &control.holder {
            _ if !control.open.contains_key(conn) || control.lookers.contains(conn) => None,
            Some(h) if h.conn == conn => Some(false),
            Some(_) => None,
            None => Some(true),
        }
    }

    /// And now: once in a while, whoever asks.
    fn wakes(&self, conn: &str, now: Instant) -> Option<bool> {
        let alone = self.may_wake(conn)?;
        let mut control = self.lock();
        let every = if alone { WAKE_ALONE } else { WAKE_EVERY };
        if control.woke.is_some_and(|at| now.duration_since(at) < every) {
            return None;
        }
        control.woke = Some(now);
        Some(alone)
    }

    /// Whether `sig`, from a browser of `device`, may wait for the session
    /// logic (then it counts until it is looked at).
    fn queue(&self, device: &str, sig: &SignalingMessage) -> Queued {
        let (Some(conn), Some(bytes)) = (sig.target(), weight(sig)) else { return Queued::Yes };
        let mut control = self.lock();
        let sum = |of: &dyn Fn(&str, &str) -> bool| control.queued.iter().filter(|(c, q)| of(c, &q.0)).fold((1, bytes), |n, (_, q)| (n.0 + q.1, n.1 + q.2));
        let over = |n: (usize, usize), most: (usize, usize)| n.0 > most.0 || n.1 > most.1;
        if over(sum(&|c, _| c == conn), MAX_QUEUED) {
            return Queued::TooMuch;
        }
        let in_control = control.holder.as_ref().is_some_and(|h| h.device == device);
        if over(sum(&|_, d| d == device), MAX_QUEUED_OF_DEVICE) || (!in_control && over(sum(&|_, _| true), MAX_QUEUED_IN_ALL)) {
            return Queued::Full;
        }
        let of = control.queued.entry(conn.into()).or_insert_with(|| (device.into(), 0, 0));
        (of.1, of.2) = (of.1 + 1, of.2 + bytes);
        Queued::Yes
    }

    /// The session logic took `sig` from its queue (or it was not put there).
    pub fn taken(&self, sig: &SignalingMessage) {
        let (Some(conn), Some(bytes)) = (sig.target(), weight(sig)) else { return };
        let mut control = self.lock();
        let Some(of) = control.queued.get_mut(conn) else { return };
        (of.1, of.2) = (of.1.saturating_sub(1), of.2.saturating_sub(bytes));
        if of.1 == 0 {
            control.queued.remove(conn);
        }
    }

    /// The session logic is about to hear a request of `conn`.
    fn hears_of(&self, conn: &str) {
        self.lock().heard.insert(conn.into());
    }

    /// Whether the session logic has to be told that `conn` is gone.
    fn forget(&self, conn: &str) -> bool {
        self.lock().heard.remove(conn)
    }

    pub(super) fn leave(&self, conn: &str) {
        // Withdrawn counts as refused: leaving and coming back is no way to
        // ask without end.
        self.asked(conn, false);
        self.lock().open.remove(conn);
        self.release(conn);
        self.lock().lookers.remove(conn);
    }

    /// Whether the person here may be asked about `conn` now: one question
    /// at a time, and a device that was not let in waits, longer each time.
    /// The connection now in control, whom the answer is about.
    fn may_ask(&self, conn: &str, device: &str, now: Instant) -> Option<String> {
        let mut control = self.lock();
        let holder = control.holder.as_ref().map(|h| h.conn.clone())?;
        if control.lookers.contains(conn) {
            return None;
        }
        if control.asking.is_some() {
            return None;
        }
        if let Some((times, last)) = control.refused.get(device) {
            let wait = ASK_AGAIN.saturating_mul(1 << (*times).min(7).saturating_sub(1)).min(ASK_AGAIN_MAX);
            if now.duration_since(*last) < wait {
                return None;
            }
        }
        control.asking = Some(conn.into());
        Some(holder)
    }

    /// The question about `conn`, if it is the one asked, is over.
    fn asked(&self, conn: &str, accepted: bool) {
        let mut control = self.lock();
        if control.asking.as_deref() != Some(conn) {
            return;
        }
        control.asking = None;
        let Some((device, _)) = control.open.get(conn).cloned() else { return };
        if accepted {
            control.refused.remove(&device);
        } else {
            let times = control.refused.get(&device).map_or(0, |(n, _)| *n);
            control.refused.insert(device, (times.saturating_add(1), Instant::now()));
        }
    }

    /// Whether the session logic still has to look at `sig`: not at what a
    /// browser that is gone (or no longer in control) left in the queue.
    pub fn wants(&self, sig: &SignalingMessage) -> bool {
        let Some(target) = sig.target().filter(|t| t.starts_with(super::CONN_PREFIX)) else { return true };
        match sig {
            SignalingMessage::EndSession { .. } => true,
            SignalingMessage::GetCapabilities { .. } => self.lock().open.contains_key(target),
            _ => self.holds(target),
        }
    }

    /// `conn`'s stream is ready; `close` ends it. False (and it was closed)
    /// when `conn` lost control while it was made.
    pub fn attach(&self, conn: &str, close: Box<dyn FnOnce() + Send>) -> bool {
        let mut control = self.lock();
        match control.holder.as_mut().filter(|h| h.conn == conn) {
            Some(holder) => {
                holder.close = Some(close);
                true
            }
            None => {
                drop(control);
                close();
                false
            }
        }
    }

    /// Takes control for `conn`. The same device takes over from itself
    /// (the connection replaced is returned); another device does not, unless
    /// the person here `allowed` it: over that connection, no later one.
    pub(super) fn claim(&self, device: &str, conn: &str, tx: &mpsc::UnboundedSender<SignalingMessage>, allowed: Option<&str>) -> Result<Option<String>, ()> {
        let mut control = self.lock();
        let replaced = match control.holder.as_ref() {
            Some(h) if h.conn == conn => return Ok(None),
            // Who may only look takes it from nobody. From them it is taken
            // without a question.
            Some(h) if h.device != device && control.lookers.contains(conn) => return Err(()),
            Some(h) if h.device != device && allowed != Some(h.conn.as_str()) && !control.lookers.contains(&h.conn) => return Err(()),
            Some(h) => {
                let _ = h.tx.send(SignalingMessage::EndSession { target_id: "this".into() });
                Some(h.conn.clone())
            }
            None => None,
        };
        if control.last_device != device {
            control.last_device = device.into();
            control.turn = another_turn(control.turn);
        }
        let from = control.open.get(conn).map(|(_, from)| *from);
        let who = (device.to_string(), from);
        // (Each once: one that comes and goes does not push others out.)
        if !control.began.contains(&who) {
            if control.began.len() < MAX_BEGAN {
                control.began.push(who);
            } else {
                control.began_more += 1;
            }
        }
        control.holder = Some(Holder { device: device.into(), conn: conn.into(), tx: tx.clone(), close: None, spell: None });
        Ok(replaced)
    }

    /// In the log from now on. (Where `conn` lost control meanwhile: till now.)
    fn logged(&self, conn: &str, begin: impl FnOnce() -> super::log::Spell) {
        let mut control = self.lock();
        match control.holder.as_mut() {
            Some(h) if h.conn == conn && h.spell.is_some() => {}
            Some(h) if h.conn == conn => h.spell = Some(begin()),
            _ => drop(begin()),
        }
    }

    pub(super) fn holds(&self, conn: &str) -> bool {
        self.lock().holder.as_ref().is_some_and(|h| h.conn == conn)
    }

    fn release(&self, conn: &str) {
        let mut control = self.lock();
        if control.holder.as_ref().is_some_and(|h| h.conn == conn) {
            control.holder = None;
        }
    }

    /// To the browser in control, if it still is `turn`'s device: what was
    /// written to one must not reach another that came in between.
    pub fn tell(&self, turn: u64, message: SignalingMessage) -> bool {
        let control = self.lock();
        control.turn == turn && control.holder.as_ref().is_some_and(|h| h.tx.send(message).is_ok())
    }

    /// Whose turn it is now (0: nobody's).
    pub fn turn(&self) -> u64 {
        let control = self.lock();
        if control.holder.is_some() { control.turn } else { 0 }
    }

    /// Whether `device` has a connection open.
    pub fn connected(&self, device: &str) -> bool {
        self.lock().open.values().any(|(d, _)| d == device)
    }

    /// The device in control, for the person at this computer.
    pub fn device(&self) -> Option<String> {
        self.lock().holder.as_ref().map(|h| h.device.clone())
    }

    /// Who took control since the last time, and how many more.
    pub fn began(&self) -> (Vec<super::remind::Who>, usize) {
        let mut control = self.lock();
        (std::mem::take(&mut control.began), std::mem::take(&mut control.began_more))
    }

    /// And where the connection in control comes from: of that very one, a
    /// device may have another open elsewhere.
    pub fn from(&self) -> Option<IpAddr> {
        self.holder()?.1
    }

    /// The device in control; not one that only looks.
    pub fn acting(&self) -> Option<String> {
        let control = self.lock();
        control.holder.as_ref().filter(|h| !control.lookers.contains(&h.conn)).map(|h| h.device.clone())
    }

    /// Whether whoever has the screen now only looks. Not sure: no, so that
    /// control is never said to be less.
    pub fn watched(&self) -> bool {
        let control = self.lock();
        control.holder.as_ref().is_some_and(|h| control.lookers.contains(&h.conn))
    }

    #[cfg(test)]
    pub fn holder_conn(&self) -> String {
        self.lock().holder.as_ref().map(|h| h.conn.clone()).unwrap_or_default()
    }

    pub fn holder(&self) -> Option<super::remind::Who> {
        let control = self.lock();
        let holder = control.holder.as_ref()?;
        Some((holder.device.clone(), control.open.get(&holder.conn).map(|(_, from)| *from)))
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Queued {
    Yes,
    /// There is no room now. It is not this connection's doing.
    Full,
    /// This connection sends too much.
    TooMuch,
}

/// The memory of a message that waits; None: it counts for nothing (an end
/// has to get through, and there is one for each request at most).
fn weight(sig: &SignalingMessage) -> Option<usize> {
    let len = |s: &Option<String>| s.as_ref().map_or(0, |s| s.len());
    let text = match sig {
        SignalingMessage::EndSession { .. } => return None,
        SignalingMessage::RequestSession { request, .. } => len(&request.codec) + len(&request.display_id) + request.decode_codecs.iter().flatten().map(|c| c.len() + 24).sum::<usize>(),
        SignalingMessage::Sdp { sdp, .. } => sdp.sdp.len(),
        SignalingMessage::IceCandidate { candidate, .. } => candidate.candidate.len() + len(&candidate.sdp_mid) + len(&candidate.username_fragment),
        _ => 0,
    };
    Some(text + 256)
}

/// What a browser names (a codec, a display), as the rest may use and log it:
/// nothing that begins a line of its own there, or looks like another one.
/// None for anything else.
fn named(name: Option<String>, longest: usize) -> Option<String> {
    name.filter(|n| n.len() <= longest && n.bytes().all(|b| b == b' ' || b.is_ascii_graphic()))
}

/// A number nobody was told before: one that was counted would be the same
/// for somebody else after a start. (31 bits: the window's numbers are so
/// wide. Never 0, which is nobody.)
fn another_turn(old: u64) -> u64 {
    loop {
        let bytes = crate::pairing::random_bytes(4);
        let new = u64::from(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) >> 1);
        if new != 0 && new != old {
            return new;
        }
    }
}

pub struct Web {
    pub access: Arc<Access>,
    pub controller: Controller,
    /// This computer's name, as a `Host` may say it.
    pub computer: String,
    /// Where the page is reached, for the person here.
    pub addresses: Mutex<Vec<String>>,
    /// Clipboard sharing is on here (the page then offers its own).
    pub clipboard: std::sync::atomic::AtomicBool,
    /// Of the way in for PhoLink's page (direct.rs), and the UDP port it has
    /// (0: none).
    pub certs: Option<Arc<super::direct::Certs>>,
    pub direct_port: std::sync::atomic::AtomicU16,
    pub chat: super::chat::Chat,
    pub notices: super::remind::Notices,
    pub terminal: super::terminal::Terminal,
    pub wol: super::wol::Wol,
    pub files: super::files::Files,
    /// Where settings are kept (nowhere in tests).
    pub config: std::sync::OnceLock<String>,
}

impl Web {
    /// What a device is told of this computer when it signed in.
    pub(super) fn about(&self, device: &str) -> serde_json::Value {
        use std::sync::atomic::Ordering::Relaxed;
        let addresses: Vec<String> = self.ips().iter().take(MAX_ADDRESSES_TOLD).map(|ip| ip.to_string()).collect();
        let hashes = self.certs.as_ref().map(|c| c.hashes(unix_now())).unwrap_or_default();
        let mut about = json!({ "computer": self.computer, "clipboard": self.clipboard.load(Relaxed), "addresses": addresses, "port": self.direct_port.load(Relaxed), "hashes": hashes, "chat": true, "wake": true });
        if self.access.only_looks(device) {
            about["view"] = json!(true);
            about["clipboard"] = json!(false);
            about["wake"] = json!(false);
        } else if super::shell::supported() {
            about["terminal"] = json!(self.access.terminal_allowed(device));
        }
        if about.get("view").is_none() && super::files::supported() {
            about["files"] = json!(self.access.files_allowed(device));
        }
        // (Who may only look wakes nothing, and needs not know the cards.)
        if about.get("view").is_none() && super::wol::supported() {
            about["macs"] = json!(self.wol.macs());
            about["wakes_others"] = json!(self.wol.is_on());
        }
        about
    }

    /// Who is in control, by name, and from where.
    pub fn in_control(&self) -> Option<(String, String)> {
        Some(self.who(self.controller.holder()?))
    }

    pub(super) fn who(&self, (id, from): super::remind::Who) -> (String, String) {
        let name = self.access.devices().into_iter().find(|d| d.id == id).map(|d| d.name).unwrap_or(id);
        (name, from.map(|ip| ip.to_string()).unwrap_or_default())
    }

    /// Where this computer is reached (`https://<ip>:<port>`, as the listener
    /// put them there).
    pub(super) fn ips(&self) -> Vec<IpAddr> {
        let pages = self.addresses.lock().unwrap_or_else(|p| p.into_inner());
        pages.iter().filter_map(|p| p.parse::<axum::http::Uri>().ok()?.host()?.parse().ok()).collect()
    }
}

#[derive(Clone)]
pub(super) struct Shared {
    pub(super) web: Arc<Web>,
    hub: Arc<Hub>,
    inbound: mpsc::UnboundedSender<SignalingMessage>,
    /// Closed when the listener ends: so do its WebSockets, which run in
    /// tasks of their own.
    running: tokio::sync::watch::Receiver<()>,
}

#[derive(Clone)]
struct Peer {
    ip: IpAddr,
    local: SocketAddr,
    /// A WebSocket keeps it: it counts as long as it is open.
    slot: Arc<Slot>,
}

#[cfg(test)]
impl Open {
    pub(super) fn held(&self) -> Vec<Arc<Known>> {
        self.0.lock().unwrap().list.values().map(|p| p.known.clone()).collect()
    }
}

#[cfg(test)]
impl Shared {
    pub(super) fn new(web: Arc<Web>, hub: Arc<Hub>, inbound: mpsc::UnboundedSender<SignalingMessage>, running: tokio::sync::watch::Receiver<()>) -> Self {
        Self { web, hub, inbound, running }
    }
}

/// Whose share a connection takes: an IPv6 host has a /64 to choose its
/// address from.
fn share(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => {
            let mut s = v6.segments();
            s[4..].fill(0);
            IpAddr::from(s)
        }
        v4 => v4,
    }
}

/// Connections now open, in all and per address.
#[derive(Default)]
pub(super) struct Open(Mutex<OpenNow>);

#[derive(Default)]
struct OpenNow {
    next: u64,
    per_address: HashMap<IpAddr, usize>,
    /// By age.
    list: std::collections::BTreeMap<u64, Place>,
}

struct Place {
    share: IpAddr,
    /// The address itself: of a share, several may be there.
    ip: IpAddr,
    known: Arc<Known>,
}

impl OpenNow {
    /// One that is not signed in makes room: the oldest (a young one, in its
    /// handshake, only when there is no older one). Of a `share` in which one
    /// address holds more than any browser does, the oldest of that address:
    /// it pushes out its own. It counts no more from here on: it ends now.
    fn make_room(&mut self, share: Option<IpAddr>) -> bool {
        let waiting: Vec<(u64, IpAddr)> = self.list.iter().filter(|(_, p)| share.is_none_or(|s| s == p.share) && !p.known.is_signed_in()).map(|(id, p)| (*id, p.ip)).collect();
        let held = |ip: IpAddr| waiting.iter().filter(|(_, other)| *other == ip).count();
        let most = waiting.iter().map(|(_, ip)| (held(*ip), *ip)).max().filter(|(n, _)| share.is_some() && *n > BROWSER_OPENS);
        // (In the order they came.)
        let Some((id, _)) = waiting.iter().find(|(_, ip)| most.is_none_or(|(_, m)| m == *ip)).copied() else { return false };
        if let Some(known) = self.gone(id) {
            // Everybody who waits for it, and who begins to wait later.
            known.out.notify_waiters();
            known.out.notify_one();
        }
        true
    }

    /// Once for each, whoever says it first.
    fn gone(&mut self, id: u64) -> Option<Arc<Known>> {
        let Place { share, known, .. } = self.list.remove(&id)?;
        if let Some(n) = self.per_address.get_mut(&share) {
            *n -= 1;
            if *n == 0 {
                self.per_address.remove(&share);
            }
        }
        Some(known)
    }
}

/// What becomes known of a connection.
pub(super) struct Known {
    open: std::sync::Weak<Open>,
    id: u64,
    /// It showed a session that is valid.
    signed_in: std::sync::atomic::AtomicBool,
    /// It has to make room.
    pub(super) out: tokio::sync::Notify,
}

pub(super) struct Slot {
    open: Arc<Open>,
    id: u64,
    known: Arc<Known>,
}

impl Slot {
    /// With every place taken, or every one of its share (a neighbour on IPv6
    /// is in the same one), the oldest connection there that is not signed in
    /// makes room: holding connections open keeps nobody else out.
    fn take(open: &Arc<Open>, ip: IpAddr) -> Option<Self> {
        let (ip, real) = (share(ip), ip.to_canonical());
        let mut o = open.0.lock().unwrap_or_else(|p| p.into_inner());
        if o.per_address.get(&ip).copied().unwrap_or(0) >= MAX_PER_ADDRESS && !o.make_room(Some(ip)) {
            return None;
        }
        if o.list.len() >= MAX_CONNECTIONS && !o.make_room(None) {
            return None;
        }
        let id = o.next;
        o.next += 1;
        *o.per_address.entry(ip).or_insert(0) += 1;
        let known = Arc::new(Known { open: Arc::downgrade(open), id, signed_in: Default::default(), out: Default::default() });
        o.list.insert(id, Place { share: ip, ip: real, known: known.clone() });
        Some(Slot { open: open.clone(), id, known })
    }

    pub(super) fn known(&self) -> Arc<Known> {
        self.known.clone()
    }
}

impl Known {
    /// It stays from here on: not told to make room any more. False when it
    /// was told so already (its place is somebody else's: it has to end).
    fn signed_in(&self) -> bool {
        let Some(open) = self.open.upgrade() else { return false };
        // Under the lock of those who look for one to go.
        let o = open.0.lock().unwrap_or_else(|p| p.into_inner());
        let stays = o.list.contains_key(&self.id);
        if stays {
            self.signed_in.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        stays
    }

    fn is_signed_in(&self) -> bool {
        self.signed_in.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut o = self.open.0.lock().unwrap_or_else(|p| p.into_inner());
        o.gone(self.id);
    }
}

pub async fn serve(
    listener: TcpListener,
    tls: tokio_rustls::TlsAcceptor,
    web: Arc<Web>,
    hub: Arc<Hub>,
    inbound: mpsc::UnboundedSender<SignalingMessage>,
) {
    serve_in(Arc::default(), listener, tls, web, hub, inbound).await
}

async fn serve_in(
    open: Arc<Open>,
    listener: TcpListener,
    tls: tokio_rustls::TlsAcceptor,
    web: Arc<Web>,
    hub: Arc<Hub>,
    inbound: mpsc::UnboundedSender<SignalingMessage>,
) {
    let (_running, running) = tokio::sync::watch::channel(());
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    let page = web.clone();
    let shared = Shared { web, hub, inbound, running };
    let app = router(shared.clone());
    // Ended with this future.
    let mut connections = tokio::task::JoinSet::new();
    connections.spawn(async move {
        loop {
            let here = net::local_addresses().await;
            *page.addresses.lock().unwrap_or_else(|p| p.into_inner()) = here.iter().map(|a| format!("https://{a}:{port}")).collect();
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    });
    connections.spawn(super::direct::serve(port, shared, open.clone()));
    loop {
        while connections.try_join_next().is_some() {}
        let (stream, peer) = match listener.accept().await {
            Ok(c) => c,
            Err(e) => {
                warn!("Web: accept failed: {e}");
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }
        };
        let ip = peer.ip().to_canonical();
        let Some(slot) = admit(&open, ip) else { continue };
        let (tls, app) = (tls.clone(), app.clone());
        connections.spawn(async move {
            let known = slot.known.clone();
            tokio::select! {
                _ = known.out.notified() => debug!("Web: a connection of {ip} made room for another"),
                _ = connection(stream, ip, Arc::new(slot), tls, app) => {}
            }
        });
    }
}

/// The way into the listener: only from the LAN or a VPN, and not too many.
pub(super) fn admit(open: &Arc<Open>, ip: IpAddr) -> Option<Slot> {
    if !net::peer_allowed(ip) {
        debug!("Web: connection from {ip} refused: not a LAN or VPN address");
        return None;
    }
    let slot = Slot::take(open, ip);
    if slot.is_none() {
        debug!("Web: connection from {ip} refused: too many");
    }
    slot
}

async fn connection(stream: TcpStream, ip: IpAddr, slot: Arc<Slot>, tls: tokio_rustls::TlsAcceptor, app: Router) {
    let Ok(local) = stream.local_addr() else { return };
    let _ = stream.set_nodelay(true);
    let Ok(Ok(stream)) = tokio::time::timeout(HANDSHAKE_TIMEOUT, tls.accept(stream)).await else { return };
    let app = app.layer(Extension(Peer { ip, local, slot }));
    let service = hyper_util::service::TowerToHyperService::new(app);
    let served = hyper::server::conn::http1::Builder::new()
        .timer(hyper_util::rt::TokioTimer::new())
        .header_read_timeout(HANDSHAKE_TIMEOUT)
        .max_buf_size(16 * 1024)
        .serve_connection(hyper_util::rt::TokioIo::new(stream), service)
        .with_upgrades()
        .await;
    if let Err(e) = served {
        debug!("Web: connection from {ip} ended: {e}");
    }
}

fn router(shared: Shared) -> Router {
    let file = |body: &'static str, kind: &'static str| get(move || async move { ([(header::CONTENT_TYPE, kind)], body) });
    Router::new()
        .route("/", file(include_str!("page/index.html"), "text/html; charset=utf-8"))
        .route("/app.js", file(include_str!("page/app.js"), "text/javascript; charset=utf-8"))
        .route("/input.js", file(include_str!("page/input.js"), "text/javascript; charset=utf-8"))
        .route("/others.js", file(include_str!("page/others.js"), "text/javascript; charset=utf-8"))
        .route("/viewer.js", file(include_str!("page/viewer.js"), "text/javascript; charset=utf-8"))
        .route("/text.js", file(include_str!("page/text.js"), "text/javascript; charset=utf-8"))
        .route("/chat.js", file(include_str!("page/chat.js"), "text/javascript; charset=utf-8"))
        .route("/phone.js", file(include_str!("page/phone.js"), "text/javascript; charset=utf-8"))
        .route("/touch.js", file(include_str!("page/touch.js"), "text/javascript; charset=utf-8"))
        .route("/terminal.js", file(include_str!("page/terminal.js"), "text/javascript; charset=utf-8"))
        .route("/shell.js", file(include_str!("page/shell.js"), "text/javascript; charset=utf-8"))
        .route("/xterm.js", file(include_str!("page/xterm.js"), "text/javascript; charset=utf-8"))
        .route("/xterm-unicode11.js", file(include_str!("page/xterm-unicode11.js"), "text/javascript; charset=utf-8"))
        .route("/xterm.css", file(include_str!("page/xterm.css"), "text/css; charset=utf-8"))
        .route("/xterm-license.txt", file(include_str!("page/xterm-license.txt"), "text/plain; charset=utf-8"))
        .route("/bind.js", file(include_str!("page/bind.js"), "text/javascript; charset=utf-8"))
        .route("/guard.js", file(include_str!("page/guard.js"), "text/javascript; charset=utf-8"))
        .route("/sendkeys.js", file(include_str!("page/sendkeys.js"), "text/javascript; charset=utf-8"))
        .route("/wake.js", file(include_str!("page/wake.js"), "text/javascript; charset=utf-8"))
        .route("/keysmenu.js", file(include_str!("page/keysmenu.js"), "text/javascript; charset=utf-8"))
        .route("/passkey.js", file(include_str!("page/passkey.js"), "text/javascript; charset=utf-8"))
        .route("/way.js", file(include_str!("page/way.js"), "text/javascript; charset=utf-8"))
        .route("/style.css", file(include_str!("page/style.css"), "text/css; charset=utf-8"))
        .route("/api/state", get(state))
        .route("/api/pair", post(pair))
        .route("/api/pair-link", post(pair_link))
        .route("/api/pair/{request}", get(pair_status))
        .route("/api/known", post(known))
        .route("/api/nonce", get(nonce))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/session", get(session))
        .route("/ws", get(ws))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(axum::middleware::from_fn_with_state(shared.clone(), guard))
        .with_state(shared)
}

/// Every request: for this computer's name, changes and sockets only from
/// its own page, and the headers that keep the page to itself.
async fn guard(State(shared): State<Shared>, Extension(peer): Extension<Peer>, request: Request, next: Next) -> Response {
    let mut response = match check(&shared, &peer, &request) {
        Err(status) => status.into_response(),
        Ok(()) => match tokio::time::timeout(Duration::from_secs(30), next.run(request)).await {
            Ok(response) => response,
            Err(_) => StatusCode::REQUEST_TIMEOUT.into_response(),
        },
    };
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data: blob:; media-src 'self' blob:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"),
        (header::X_FRAME_OPTIONS, "DENY"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::CACHE_CONTROL, "no-store"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    headers.insert("cross-origin-opener-policy", HeaderValue::from_static("same-origin"));
    headers.insert("cross-origin-resource-policy", HeaderValue::from_static("same-origin"));
    response
}

fn check(shared: &Shared, peer: &Peer, request: &Request) -> Result<(), StatusCode> {
    // Exactly one Host: which of two counts is not ours to guess.
    let mut hosts = request.headers().get_all(header::HOST).iter();
    let host = match (hosts.next().and_then(|h| h.to_str().ok()), hosts.next()) {
        (Some(host), None) if request.uri().authority().is_none() => host,
        _ => return Err(StatusCode::MISDIRECTED_REQUEST),
    };
    if !net::host_allowed(host, peer.local, &shared.web.computer) {
        return Err(StatusCode::MISDIRECTED_REQUEST);
    }
    let changes = !matches!(*request.method(), Method::GET | Method::HEAD);
    if changes || request.uri().path() == "/ws" {
        let mut origins = request.headers().get_all(header::ORIGIN).iter();
        let origin = origins.next().and_then(|o| o.to_str().ok());
        if origins.next().is_some() || !net::origin_allowed(origin, host) {
            return Err(StatusCode::FORBIDDEN);
        }
    }
    Ok(())
}

fn denied() -> Response {
    (StatusCode::UNAUTHORIZED, Json(json!({ "error": "denied" }))).into_response()
}

impl IntoResponse for Denied {
    fn into_response(self) -> Response {
        denied()
    }
}

fn token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|c| c.to_str().ok())
        .flat_map(|c| c.split(';'))
        .find_map(|c| c.trim().strip_prefix(COOKIE)?.strip_prefix('='))
}

async fn state(State(s): State<Shared>) -> Response {
    Json(json!({ "pairing": s.web.access.pairing_open(Instant::now()) })).into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PairForm {
    code: String,
    password: String,
    name: String,
    public_key: String,
}

async fn pair(State(s): State<Shared>, Extension(peer): Extension<Peer>, form: Result<Json<PairForm>, axum::extract::rejection::JsonRejection>) -> Response {
    let Ok(Json(f)) = form else { return denied() };
    match s.web.access.pair(&f.code, &f.password, &f.name, &f.public_key, peer.ip, Instant::now()).await {
        // The number to compare stays here: the browser works it out from
        // the key it made. One that was sent would match whatever happened.
        Ok((request, _)) => Json(json!({ "request": request })).into_response(),
        Err(e) => e.into_response(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkForm {
    secret: String,
    name: String,
    public_key: String,
}

async fn pair_link(State(s): State<Shared>, Extension(peer): Extension<Peer>, form: Result<Json<LinkForm>, axum::extract::rejection::JsonRejection>) -> Response {
    let Ok(Json(f)) = form else { return denied() };
    // Strangers cannot make it list interfaces without end.
    if !s.web.access.link_open(Instant::now()) {
        return denied();
    }
    let vpn = net::over_vpn(peer.ip, peer.local.ip()).await;
    match s.web.access.pair_link(&f.secret, &f.name, &f.public_key, peer.ip, peer.local.ip(), vpn, Instant::now()) {
        Ok((request, _)) => Json(json!({ "request": request, "vpn": vpn })).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn pair_status(State(s): State<Shared>, Path(request): Path<String>) -> Response {
    Json(s.web.access.pair_status(&request, Instant::now())).into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KnownForm {
    device: String,
}

async fn known(State(s): State<Shared>, form: Result<Json<KnownForm>, axum::extract::rejection::JsonRejection>) -> Response {
    let Ok(Json(f)) = form else { return denied() };
    Json(json!({ "known": s.web.access.known(&f.device) })).into_response()
}

async fn nonce(State(s): State<Shared>) -> Response {
    Json(json!({ "nonce": s.web.access.nonce(unix_now()) })).into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LoginForm {
    device: String,
    nonce: String,
    signature: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    ticket: Option<String>,
}

async fn login(
    State(s): State<Shared>,
    Extension(peer): Extension<Peer>,
    headers: HeaderMap,
    form: Result<Json<LoginForm>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let Ok(Json(f)) = form else { return denied() };
    // (Checked by `guard`: it is this page's.)
    let origin = headers.get(header::ORIGIN).and_then(|o| o.to_str().ok()).unwrap_or("");
    let login = Login { device: &f.device, nonce: &f.nonce, signature: &f.signature, password: &f.password, ticket: f.ticket.as_deref(), ..Default::default() };
    match s.web.access.login(login, origin, peer.ip, unix_now(), Instant::now()).await {
        Ok(token) => {
            let cookie = format!("{COOKIE}={token}; Path=/; Secure; HttpOnly; SameSite=Strict");
            ([(header::SET_COOKIE, cookie)], Json(json!({ "ok": true }))).into_response()
        }
        Err(e) => e.into_response(),
    }
}

async fn logout(State(s): State<Shared>, headers: HeaderMap) -> Response {
    if let Some(token) = token(&headers) {
        s.web.access.logout(token);
    }
    let gone = format!("{COOKIE}=; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=0");
    ([(header::SET_COOKIE, gone)], Json(json!({ "ok": true }))).into_response()
}

async fn session(State(s): State<Shared>, headers: HeaderMap) -> Response {
    match token(&headers).and_then(|t| s.web.access.served(t, Instant::now())) {
        Some(device) => {
            let mut about = s.web.about(&device.id);
            about["device"] = json!(device.name);
            Json(about).into_response()
        },
        None => denied(),
    }
}

/// Without a session there is no WebSocket here at all. (The session is
/// looked at before the upgrade, so its absence is not an upgrade error.)
async fn ws(State(s): State<Shared>, Extension(peer): Extension<Peer>, headers: HeaderMap, upgrade: Result<WebSocketUpgrade, axum::extract::ws::rejection::WebSocketUpgradeRejection>) -> Response {
    let Some(token) = token(&headers).map(str::to_string) else { return denied() };
    let Some(device) = s.web.access.served(&token, Instant::now()) else { return denied() };
    match upgrade {
        Ok(upgrade) => upgrade
            .max_message_size(MAX_MESSAGE)
            .max_frame_size(MAX_MESSAGE)
            .on_upgrade(move |socket| async move {
                let (out, incoming) = socket.split();
                // (The task of its TCP connection is over: nobody else ends it.)
                tokio::select! {
                    biased;
                    _ = peer.slot.known.out.notified() => debug!("Web: a connection of {} made room for another", peer.ip),
                    _ = run_session(Outgoing::Page(out), Incoming::Page(incoming), s, token, device.id, peer.ip, &peer.slot.known) => {}
                }
            }),
        Err(_) => StatusCode::BAD_REQUEST.into_response(),
    }
}

/// A browser's ICE candidate as it is used: browsers hide their address
/// behind an mDNS name, which takes seconds to resolve and does not pass a
/// VPN; `peer` is where this very browser's connection comes from. None for
/// any other address: this computer sends there unasked, and is no way for a
/// browser to reach what it cannot reach itself.
///
/// Written anew from what was understood: the reader behind it cannot
/// understand something else.
fn candidate_of(line: &str, peer: IpAddr) -> Option<String> {
    let parts: Vec<&str> = line.split(' ').collect();
    // candidate:<foundation> <component> udp <priority> <address> <port> typ <type> ...
    let [foundation, component, protocol, priority, address, port, "typ", kind, ..] = parts[..] else { return None };
    let foundation = foundation.strip_prefix("candidate:")?;
    let plain = |t: &str| !t.is_empty() && t.len() <= 32 && t.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/-_".contains(&b));
    if !plain(foundation) || !protocol.eq_ignore_ascii_case("udp") || !["host", "srflx", "prflx"].contains(&kind) {
        return None;
    }
    let (component, priority, port): (u8, u32, u16) = (component.parse().ok()?, priority.parse().ok()?, port.parse().ok()?);
    let address = if address.to_ascii_lowercase().ends_with(".local") {
        peer.to_canonical()
    } else {
        address.parse::<IpAddr>().ok().map(|ip| ip.to_canonical()).filter(|ip| *ip == peer.to_canonical())?
    };
    // (All are host candidates to this side: others name a related address.)
    Some(format!("candidate:{foundation} {component} udp {priority} {address} {port} typ host"))
}

/// An SDP without candidates: those come one by one and are checked there.
/// Any line that speaks of one goes, however it is written.
fn sdp_of(sdp: &str) -> String {
    let mut out = String::with_capacity(sdp.len());
    for line in sdp.split(['\r', '\n']) {
        if !line.is_empty() && !line.to_ascii_lowercase().contains("candidate") {
            out.push_str(line);
            out.push_str("\r\n");
        }
    }
    // (What was left out is not kept, nor counted.)
    out.shrink_to_fit();
    out
}

/// What a browser may send, as the session logic takes it. Another
/// computer's picture, files, chat and everything else there is in the
/// protocol is not for a browser.
fn admitted(sig: SignalingMessage, conn: &str, peer: IpAddr) -> Option<SignalingMessage> {
    use SignalingMessage::*;
    match &sig {
        RequestSession { .. } | Sdp { .. } | IceCandidate { .. } | EndSession { .. } | GetCapabilities { .. } => {}
        _ => return None,
    }
    let mut sig = sig.with_target(conn);
    match &mut sig {
        // (An empty one says there are no more.)
        IceCandidate { candidate, .. } => {
            if !candidate.candidate.is_empty() {
                candidate.candidate = candidate_of(&candidate.candidate, peer)?;
            }
            candidate.sdp_mid = named(candidate.sdp_mid.take(), 64);
            candidate.username_fragment = named(candidate.username_fragment.take(), 256);
        }
        Sdp { sdp, .. } => sdp.sdp = sdp_of(&sdp.sdp),
        RequestSession { request, .. } => {
            request.codec = named(request.codec.take(), 32);
            request.display_id = named(request.display_id.take(), 256);
            // (A list of its own: one collected from what came may keep the
            // memory of that.)
            request.decode_codecs = request.decode_codecs.take().map(|all| {
                let mut few = Vec::with_capacity(16);
                few.extend(all.into_iter().take(16).filter_map(|c| named(Some(c), 32)));
                few
            });
        }
        _ => {}
    }
    Some(sig)
}

/// Ends what the connection had, however it ends.
struct Gone {
    shared: Shared,
    conn: String,
}

impl Drop for Gone {
    fn drop(&mut self) {
        self.shared.hub.remove(&self.conn);
        self.shared.web.terminal.left(&self.conn);
        self.shared.web.files.left(&self.conn);
        self.shared.web.controller.leave(&self.conn);
        if self.shared.web.controller.forget(&self.conn) {
            let _ = self.shared.inbound.send(SignalingMessage::EndSession { target_id: self.conn.clone() });
        }
        info!("Web: connection {} closed", self.conn);
    }
}

/// A signed-in page's connection: the WebSocket of the page served here, or
/// the stream of PhoLink's own (direct.rs).
pub(super) enum Outgoing {
    Page(futures_util::stream::SplitSink<WebSocket, Message>),
    Direct(quinn::SendStream),
}

pub(super) enum Incoming {
    Page(futures_util::stream::SplitStream<WebSocket>),
    Direct(mpsc::Receiver<String>),
}

impl Outgoing {
    async fn text(&mut self, text: String) -> Result<(), ()> {
        match self {
            Outgoing::Page(out) => send(out, Message::Text(text.into())).await,
            Outgoing::Direct(out) => super::direct::line_out(out, &text).await,
        }
    }

    /// The last word before the connection is closed: it has to arrive.
    async fn last(&mut self, message: SignalingMessage) {
        let Ok(text) = serde_json::to_string(&message) else { return };
        if self.text(text).await.is_err() {
            return;
        }
        if let Outgoing::Direct(out) = self {
            let _ = out.finish();
            let _ = tokio::time::timeout(Duration::from_secs(1), out.stopped()).await;
        }
    }

    /// A browser that answers no ping is gone. (QUIC sees to that itself.)
    async fn ping(&mut self) -> Result<(), ()> {
        match self {
            Outgoing::Page(out) => send(out, Message::Ping(Default::default())).await,
            Outgoing::Direct(_) => Ok(()),
        }
    }
}

impl Incoming {
    /// None: gone. "" for what is not text.
    async fn next(&mut self) -> Option<String> {
        match self {
            Incoming::Page(incoming) => match incoming.next().await? {
                Ok(Message::Text(text)) => Some(text.to_string()),
                Ok(_) => Some(String::new()),
                Err(_) => None,
            },
            Incoming::Direct(incoming) => incoming.recv().await,
        }
    }
}

pub(super) async fn run_session(mut out: Outgoing, incoming: Incoming, shared: Shared, token: String, device: String, peer: IpAddr, known: &Known) {
    let conn = format!("{}{}", super::CONN_PREFIX, uuid::Uuid::new_v4());
    if !shared.web.controller.enter(&conn, &device, peer) {
        info!("Web: device {device} has too many connections open");
        out.last(SignalingMessage::Error { message: "too many".into() }).await;
        return;
    }
    // (Made so after this, its session has ended: that is looked at next.)
    if shared.web.access.only_looks(&device) {
        shared.web.controller.looks(&conn);
    }
    // Only now, and as long as it runs: a session token alone holds no place.
    if !known.signed_in() {
        shared.web.controller.leave(&conn);
        return;
    }
    let (tx, rx) = mpsc::unbounded_channel::<SignalingMessage>();
    shared.hub.add(conn.clone(), tx.clone());
    let _gone = Gone { shared: shared.clone(), conn: conn.clone() };
    shared.web.access.seen(&device, peer, unix_now());
    info!("Web: device {device} connected ({conn})");
    // Beside each other: a browser that takes nothing holds up its own
    // messages, never its end.
    let who = Who { conn: &conn, device: &device, token: &token, peer };
    tokio::select! {
        biased;
        _ = session_ends(&shared, &conn, &token) => {}
        _ = pump(out, incoming, &shared, &who, tx, rx) => {}
    }
}

async fn session_ends(shared: &Shared, conn: &str, token: &str) {
    // Before the look at the session: an end in between is not missed.
    let mut ended = shared.web.access.ended();
    let mut running = shared.running.clone();
    let access = &shared.web.access;
    loop {
        // A page whose mouse or keyboard does something here is in use; one
        // that is only open is not, also when it shows the screen.
        let now = Instant::now();
        if (if shared.web.controller.holds(conn) && crate::bridge::input_within(Duration::from_secs(10)) { access.session(token, now) } else { access.peek(token, now) }).is_none() {
            return;
        }
        tokio::select! {
            _ = running.changed() => return,
            changed = ended.changed() => if changed.is_err() { return },
            _ = tokio::time::sleep(Duration::from_secs(5)) => {}
        }
    }
}

/// Whose connection it is.
struct Who<'a> {
    conn: &'a str,
    device: &'a str,
    token: &'a str,
    peer: IpAddr,
}

async fn pump(
    mut out: Outgoing,
    mut incoming: Incoming,
    shared: &Shared,
    who: &Who<'_>,
    tx: mpsc::UnboundedSender<SignalingMessage>,
    mut rx: mpsc::UnboundedReceiver<SignalingMessage>,
) {
    let quiet_means_gone = matches!(out, Outgoing::Page(_));
    let mut ping = tokio::time::interval(PING);
    let (mut heard, mut tokens, mut last) = (Instant::now(), MESSAGE_BURST, Instant::now());
    let mut candidates = 0u32;
    let mut slow: HashMap<std::mem::Discriminant<SignalingMessage>, Instant> = HashMap::new();
    // The person here is asked to let this device take over: the request,
    // and their answer. Withdrawn with this connection.
    let mut asking: Option<(SignalingMessage, String, std::pin::Pin<Box<dyn std::future::Future<Output = crate::approval::Decision> + Send>>)> = None;
    // The person here is asked to let it open a terminal. Dropped in any way
    // before the answer, it is withdrawn.
    let mut terminal: Option<AskedTerminal> = None;
    // And to take a file of it.
    let mut file: Option<AskedFile> = None;
    let from = super::terminal::From { conn: who.conn, device: who.device, token: who.token, ip: who.peer, tx: &tx };
    loop {
        tokio::select! {
            _ = ping.tick() => {
                // Somebody else's turn now: not asked for this one any more.
                if terminal.is_some() && !shared.web.controller.holds(who.conn) {
                    terminal = None;
                }
                if file.is_some() && !shared.web.controller.holds(who.conn) {
                    file = None;
                }
                shared.web.files.look(&shared.web);
                if (quiet_means_gone && heard.elapsed() > SILENCE) || out.ping().await.is_err() {
                    return;
                }
            }
            decision = async { asking.as_mut().expect("checked").2.as_mut().await }, if asking.is_some() => {
                let Some((sig, holder, _)) = asking.take() else { continue };
                let accepted = decision == crate::approval::Decision::Accepted;
                shared.web.controller.asked(who.conn, accepted);
                if accepted {
                    let taken = take(shared, who, &tx, sig, Some(&holder));
                    if matches!(taken, Taken::TooMuch) {
                        return;
                    }
                    if matches!(taken, Taken::Ask(_)) {
                        // Somebody else has control by now: the yes was not about them.
                        let _ = tx.send(SignalingMessage::Error { message: "busy".into() });
                    }
                } else {
                    let status = decision.status().to_string();
                    let _ = tx.send(SignalingMessage::AccessRequest { target_id: "this".into(), status });
                }
            }
            decision = async { terminal.as_mut().expect("checked").decision.as_mut().await }, if terminal.is_some() => {
                let Some(mut asked) = terminal.take() else { continue };
                asked.over = true;
                let (cols, rows) = asked.size;
                // (Input passes again only after it was dealt with.)
                shared.web.terminal.answered(&shared.web, &from, decision, cols, rows);
            }
            decision = async { file.as_mut().expect("checked").decision.as_mut().await }, if file.is_some() => {
                let Some(mut asked) = file.take() else { continue };
                asked.over = true;
                shared.web.files.answered(&shared.web, &from, decision, &asked.offer);
            }
            message = rx.recv() => {
                let Some(message) = message else { return };
                let Ok(text) = serde_json::to_string(&message) else { continue };
                if out.text(text).await.is_err() {
                    return;
                }
            }
            message = incoming.next() => {
                let Some(text) = message else { return };
                heard = Instant::now();
                tokens = (tokens + last.elapsed().as_secs_f64() * MESSAGES_PER_SEC).min(MESSAGE_BURST);
                last = heard;
                if tokens < 1.0 {
                    warn!("Web: {} sends too much; closed", who.conn);
                    return;
                }
                tokens -= 1.0;
                let Ok(sig) = serde_json::from_str::<SignalingMessage>(&text) else { continue };
                // What takes the session logic long is not asked in a row.
                let wants_in = matches!(sig, SignalingMessage::RequestSession { .. });
                if wants_in || matches!(sig, SignalingMessage::GetCapabilities { .. }) {
                    let kind = std::mem::discriminant(&sig);
                    if slow.get(&kind).is_some_and(|at| at.elapsed() < SLOW_EVERY) {
                        let _ = tx.send(SignalingMessage::Error { message: "too fast".into() });
                        continue;
                    }
                    // (One that was refused did not take long.)
                    match take(shared, who, &tx, sig, None) {
                        Taken::Passed => {
                            slow.insert(kind, heard);
                            if wants_in {
                                candidates = 0;
                            }
                            // Let in without the answer: it is not waited for.
                            if wants_in && asking.take().is_some() {
                                shared.web.controller.asked(who.conn, false);
                            }
                        }
                        Taken::Ask(_) if asking.is_some() => {
                            slow.insert(kind, heard);
                        }
                        Taken::Ask(sig) => {
                            slow.insert(kind, heard);
                            let holder = if crate::approval::attended() { shared.web.controller.may_ask(who.conn, who.device, heard) } else { None };
                            let Some(holder) = holder else {
                                info!("Web: {} refused: another device controls this computer", who.conn);
                                let _ = tx.send(SignalingMessage::Error { message: "busy".into() });
                                continue;
                            };
                            let name = shared.web.access.devices().into_iter().find(|d| d.id == who.device).map(|d| d.name).unwrap_or_default();
                            let requester = format!("{} ({})", name, who.peer.to_canonical());
                            let status = "waiting".to_string();
                            let _ = tx.send(SignalingMessage::AccessRequest { target_id: "this".into(), status });
                            asking = Some((sig, holder, Box::pin(async move { crate::approval::ask(&requester, crate::approval::Kind::Control).await })));
                        }
                        Taken::Dropped => {}
                        Taken::TooMuch => return,
                    }
                    continue;
                }
                if matches!(sig, SignalingMessage::IceCandidate { .. }) {
                    candidates += 1;
                    if candidates > MAX_CANDIDATES {
                        continue;
                    }
                }
                if let SignalingMessage::Wake { .. } = &sig {
                    wake(shared, who, &tx, heard);
                    continue;
                }
                if let SignalingMessage::WakeOther { macs, .. } = &sig {
                    wake_other(shared, who, &tx, macs, heard);
                    continue;
                }
                if let SignalingMessage::Chat { id, text, .. } = &sig {
                    // Only of the one in control: the person here sees who that is.
                    if super::chat::clean_id(id) {
                        let name = shared.web.access.devices().into_iter().find(|d| d.id == who.device).map(|d| d.name).unwrap_or_default();
                        let taken = shared.web.controller.holds(who.conn) && shared.web.chat.from_browser(&name, text, heard);
                        let status = if !taken { "refused" } else if crate::approval::attended() { "shown" } else { "unattended" };
                        let _ = tx.send(SignalingMessage::ChatSent { target_id: "this".into(), id: id.clone(), status: status.into() });
                    }
                    continue;
                }
                if let SignalingMessage::Terminal { action, data, n, cols, rows, .. } = &sig {
                    if action == "close" {
                        terminal = None;
                    }
                    if let super::terminal::Next::Ask(asking) = shared.web.terminal.from_browser(&shared.web, &from, action, data, *n, *cols, *rows) {
                        let name = shared.web.access.devices().into_iter().find(|d| d.id == who.device).map(|d| d.name).unwrap_or_default();
                        let requester = format!("{} ({})", name, who.peer.to_canonical());
                        let decision = Box::pin(async move { crate::approval::ask(&requester, crate::approval::Kind::Terminal).await });
                        terminal = Some(AskedTerminal { decision, size: (*cols, *rows), over: false, shared: shared.clone(), device: who.device.into(), _asking: asking });
                    }
                    continue;
                }
                if let SignalingMessage::File { action, name, data, n, .. } = &sig {
                    if action == "cancel" {
                        file = None;
                    }
                    match shared.web.files.from_browser(&shared.web, &from, action, name, data, *n) {
                        // (What was let in, and no faster than it is written.)
                        super::files::Next::Done(true) => tokens = (tokens + 1.0).min(MESSAGE_BURST),
                        super::files::Next::Done(false) => {}
                        super::files::Next::Ask(offer, asking) => {
                            let name = shared.web.access.devices().into_iter().find(|d| d.id == who.device).map(|d| d.name).unwrap_or_default();
                            let requester = format!("{} ({})\n{}", name, who.peer.to_canonical(), offer.text());
                            let decision = Box::pin(async move { crate::approval::ask(&requester, crate::approval::Kind::Files).await });
                            file = Some(AskedFile { decision, offer, over: false, shared: shared.clone(), device: who.device.into(), _asking: asking });
                        }
                    }
                    continue;
                }
                if matches!(sig, SignalingMessage::EndSession { .. }) {
                    file = None;
                    shared.web.files.left(who.conn);
                    terminal = None;
                }
                // It does not want in any more.
                if matches!(sig, SignalingMessage::EndSession { .. }) && asking.take().is_some() {
                    shared.web.controller.asked(who.conn, false);
                }
                if matches!(take(shared, who, &tx, sig, None), Taken::TooMuch) {
                    return;
                }
            }
        }
    }
}

/// Lights up the screen here. Begins no control, and leaves nothing behind.
fn wake(shared: &Shared, who: &Who<'_>, tx: &mpsc::UnboundedSender<SignalingMessage>, now: Instant) {
    let (tx, web) = (tx.clone(), shared.web.clone());
    let done = move |ok| {
        let _ = tx.send(SignalingMessage::Woken { target_id: "this".into(), ok });
    };
    // (The session is in use, as by a key that is pressed; last, so that what
    // is refused does not prolong it.)
    let alone = if crate::bridge::input_held() { None } else { web.controller.wakes(who.conn, now) };
    // Without control it is no use of the session.
    let Some(alone) = alone.filter(|alone| if *alone { web.access.peek(who.token, now) } else { web.access.session(who.token, now) }.is_some()) else { return done(false) };
    let (conn, device, token, ip) = (who.conn.to_string(), who.device.to_string(), who.token.to_string(), who.peer.to_canonical());
    if alone {
        let (name, address) = web.who((device.clone(), Some(ip)));
        info!("Web: {name:?} at {address} lights up the screen; nobody is in control");
        web.access.log.often(super::log::Entry { what: "woke".into(), device: device.clone(), name: name.clone(), address: address.clone(), ..Default::default() });
        web.notices.woke(&device, name, address, now);
    }
    // Looked at again when it happens: somebody may have taken control since.
    let allowed = move || web.controller.may_wake(&conn).is_some() && !crate::bridge::input_held() && web.access.peek(&token, Instant::now()).is_some();
    crate::wake::start(allowed, done);
}

/// Wakes another computer. It needs no control here and takes none, so also
/// while somebody else is in control.
fn wake_other(shared: &Shared, who: &Who<'_>, tx: &mpsc::UnboundedSender<SignalingMessage>, macs: &[String], now: Instant) {
    let web = shared.web.clone();
    let answer = |tx: &mpsc::UnboundedSender<SignalingMessage>, status: &str| {
        let _ = tx.send(SignalingMessage::WokeOther { target_id: "this".into(), status: status.into() });
    };
    if !web.controller.may_act(who.conn) || web.access.only_looks(who.device) || web.access.peek(who.token, now).is_none() {
        return answer(tx, "refused");
    }
    let macs = match web.wol.may(who.device, macs, now) {
        Ok(macs) => macs,
        Err(status) => return answer(tx, status),
    };
    let (name, address) = web.who((who.device.into(), Some(who.peer.to_canonical())));
    info!("Web: {name:?} at {address} wakes another computer");
    let detail = macs.iter().map(super::wol::text_of).collect::<Vec<_>>().join(" ");
    web.access.log.often(super::log::Entry { what: "woke_other".into(), device: who.device.into(), name: name.clone(), address: address.clone(), detail, ..Default::default() });
    web.notices.woke_other(who.device, name, address, now);
    // (Sending may wait, for a card that is busy.)
    let (tx, web) = (tx.clone(), web);
    tokio::task::spawn_blocking(move || answer(&tx, if web.wol.send(&macs) { "sent" } else { "failed" }));
}

/// Field order: the question is taken down before input passes again.
struct AskedTerminal {
    decision: std::pin::Pin<Box<dyn std::future::Future<Output = crate::approval::Decision> + Send>>,
    size: (u16, u16),
    over: bool,
    shared: Shared,
    device: String,
    _asking: super::terminal::Asking,
}

impl Drop for AskedTerminal {
    fn drop(&mut self) {
        if !self.over {
            self.shared.web.terminal.withdrawn(&self.device);
        }
    }
}

/// Field order: as `AskedTerminal`.
struct AskedFile {
    decision: std::pin::Pin<Box<dyn std::future::Future<Output = crate::approval::Decision> + Send>>,
    offer: super::files::Offer,
    over: bool,
    shared: Shared,
    device: String,
    _asking: super::files::Asking,
}

impl Drop for AskedFile {
    fn drop(&mut self) {
        if !self.over {
            self.shared.web.files.withdrawn(&self.device);
        }
    }
}

/// A browser that takes nothing must not hold its session open.
async fn send(out: &mut futures_util::stream::SplitSink<WebSocket, Message>, message: Message) -> Result<(), ()> {
    match tokio::time::timeout(HANDSHAKE_TIMEOUT, out.send(message)).await {
        Ok(Ok(())) => Ok(()),
        _ => Err(()),
    }
}

enum Taken {
    Passed,
    Dropped,
    /// More waits for the session logic already than may: it is closed.
    TooMuch,
    /// Another device controls this computer: to be asked for (it is
    /// admitted already).
    Ask(SignalingMessage),
}

/// Passes a message on to the session logic, when it may be.
fn take(shared: &Shared, who: &Who<'_>, tx: &mpsc::UnboundedSender<SignalingMessage>, sig: SignalingMessage, allowed: Option<&str>) -> Taken {
    let Who { conn, device, peer, .. } = *who;
    let sig = match sig {
        // (Asked for before: only `take` itself makes one.)
        sig @ SignalingMessage::RequestSession { .. } if allowed.is_some() => sig,
        sig => match admitted(sig, conn, peer) {
            Some(sig) => sig,
            None => return Taken::Dropped,
        },
    };
    let controller = &shared.web.controller;
    // (Before anything is taken over for it.)
    match controller.queue(device, &sig) {
        Queued::Yes => {}
        Queued::Full => {
            if matches!(sig, SignalingMessage::RequestSession { .. } | SignalingMessage::GetCapabilities { .. }) {
                let _ = tx.send(SignalingMessage::Error { message: "busy".into() });
            }
            return Taken::Dropped;
        }
        Queued::TooMuch => {
            warn!("Web: {conn} sends more than is looked at; closed");
            return Taken::TooMuch;
        }
    }
    match &sig {
        SignalingMessage::GetCapabilities { .. } => {}
        SignalingMessage::RequestSession { .. } => match controller.claim(device, conn, tx, allowed) {
            Ok(None) => {}
            Ok(Some(old)) => {
                let _ = shared.inbound.send(SignalingMessage::EndSession { target_id: old });
            }
            Err(()) => {
                controller.taken(&sig);
                return Taken::Ask(sig);
            }
        },
        _ if !controller.holds(conn) => {
            controller.taken(&sig);
            return Taken::Dropped;
        }
        SignalingMessage::EndSession { .. } => controller.release(conn),
        _ => {}
    }
    if matches!(sig, SignalingMessage::RequestSession { .. }) {
        let what = if controller.may_act(conn) { "control" } else { "watch" };
        controller.logged(conn, || {
            let (name, _) = shared.web.who((device.into(), None));
            shared.web.access.log.begin(what, device, &name, &who.peer.to_canonical().to_string())
        });
        controller.hears_of(conn);
    }
    let _ = shared.inbound.send(sig);
    Taken::Passed
}

#[cfg(test)]
mod tests {
    use super::super::access::tests::{paired, Browser, PW};
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    struct Site {
        web: Arc<Web>,
        addr: SocketAddr,
        inbound: mpsc::UnboundedReceiver<SignalingMessage>,
        _task: tokio::task::JoinHandle<()>,
    }

    async fn site() -> Site {
        site_in(Arc::default()).await
    }

    async fn site_in(open: Arc<Open>) -> Site {
        site_at(open, None).await
    }

    /// With its file, and so its log, at `file`.
    async fn site_at(open: Arc<Open>, file: Option<std::path::PathBuf>) -> Site {
        let tls = crate::tls::make_tls_server().unwrap();
        let cert = tls.cert_hash.iter().map(|b| format!("{b:02x}")).collect();
        let access = Arc::new(Access::open(file, cert).unwrap());
        access.set_password(PW).unwrap();
        let web = Arc::new(Web { access, controller: Controller::default(), computer: "den-pc".into(), addresses: Default::default(), clipboard: Default::default(), certs: None, direct_port: Default::default(), config: Default::default(), chat: Default::default(), notices: Default::default(), terminal: Default::default(), wol: Default::default(), files: Default::default() });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, inbound) = mpsc::unbounded_channel();
        let task = tokio::spawn(serve_in(open, listener, tls.acceptor, web.clone(), Hub::new(), tx));
        Site { web, addr, inbound, _task: task }
    }

    type Tls = tokio_rustls::client::TlsStream<TcpStream>;

    impl Site {
        fn origin(&self) -> String {
            format!("https://{}", self.addr)
        }

        async fn tls(&self) -> Tls {
            let config = crate::tls::test_client::client_tls_config().unwrap();
            let name = rustls::pki_types::ServerName::try_from("pholink").unwrap();
            tokio_rustls::TlsConnector::from(config).connect(name, TcpStream::connect(self.addr).await.unwrap()).await.unwrap()
        }

        /// One raw request: (status, whole answer).
        async fn raw(&self, request: String) -> (u16, String) {
            let mut s = self.tls().await;
            s.write_all(request.as_bytes()).await.unwrap();
            let mut answer = Vec::new();
            let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut answer)).await;
            let text = String::from_utf8_lossy(&answer).to_string();
            (text.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), text)
        }

        async fn get(&self, path: &str, extra: &str) -> (u16, String) {
            self.raw(format!("GET {path} HTTP/1.1\r\nHost: {}\r\n{extra}Connection: close\r\n\r\n", self.addr)).await
        }

        async fn post(&self, path: &str, body: &str, extra: &str) -> (u16, String) {
            let origin = if extra.contains("Origin:") { String::new() } else { format!("Origin: {}\r\n", self.origin()) };
            self.raw(format!(
                "POST {path} HTTP/1.1\r\nHost: {}\r\n{origin}{extra}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                self.addr,
                body.len()
            ))
            .await
        }

        async fn login(&self, b: &Browser, password: &str) -> (u16, String) {
            let nonce = self.web.access.nonce(unix_now());
            let signature = b.sign(&self.origin(), &self.web.access.cert, &nonce);
            self.post("/api/login", &json!({ "device": b.id, "nonce": nonce, "signature": signature, "password": password }).to_string(), "").await
        }

        async fn cookie(&self, b: &Browser) -> String {
            let (status, text) = self.login(b, PW).await;
            assert_eq!(status, 200, "{text}");
            let line = text.lines().find(|l| l.to_ascii_lowercase().starts_with("set-cookie:")).unwrap();
            assert!(line.contains("__Host-lm=") && line.contains("Secure") && line.contains("HttpOnly") && line.contains("SameSite=Strict") && line.contains("Path=/") && !line.contains("Domain"), "{line}");
            line.split_once(':').unwrap().1.split(';').next().unwrap().trim().to_string()
        }

        fn upgrade(&self, cookie: &str, origin: &str) -> String {
            format!("GET /ws HTTP/1.1\r\nHost: {}\r\n{origin}Cookie: {cookie}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n", self.addr)
        }

        async fn socket(&self, cookie: &str) -> tokio_tungstenite::WebSocketStream<Tls> {
            use tokio_tungstenite::tungstenite::client::IntoClientRequest;
            let mut request = format!("wss://{}/ws", self.addr).into_client_request().unwrap();
            request.headers_mut().insert("Cookie", cookie.parse().unwrap());
            request.headers_mut().insert("Origin", self.origin().parse().unwrap());
            tokio_tungstenite::client_async(request, self.tls().await).await.unwrap().0
        }
    }

    fn request_session() -> SignalingMessage {
        SignalingMessage::RequestSession { client_id: "other".into(), request: Default::default() }
    }

    async fn say(ws: &mut tokio_tungstenite::WebSocketStream<Tls>, sig: SignalingMessage) {
        let text = serde_json::to_string(&sig).unwrap();
        ws.send(tokio_tungstenite::tungstenite::Message::Text(text.into())).await.unwrap();
    }

    async fn closed(ws: &mut tokio_tungstenite::WebSocketStream<Tls>) -> bool {
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(Ok(m)) = ws.next().await {
                if m.is_close() {
                    return;
                }
            }
        })
        .await
        .is_ok()
    }

    async fn hears(rx: &mut mpsc::UnboundedReceiver<SignalingMessage>) -> Option<SignalingMessage> {
        tokio::time::timeout(Duration::from_millis(500), rx.recv()).await.ok().flatten()
    }

    #[tokio::test]
    async fn without_a_session_there_is_only_the_page_pairing_and_sign_in() {
        let s = site().await;
        for path in ["/", "/app.js", "/input.js", "/viewer.js", "/others.js", "/terminal.js", "/shell.js", "/passkey.js", "/bind.js", "/guard.js", "/sendkeys.js", "/wake.js", "/keysmenu.js", "/xterm.js", "/xterm-unicode11.js", "/xterm.css", "/xterm-license.txt", "/style.css", "/api/state", "/api/nonce"] {
            let (status, text) = s.get(path, "").await;
            assert_eq!(status, 200, "{path}");
            // Nothing about this computer.
            assert!(!text.contains("den-pc") && !text.contains("AGENT"), "{path}");
            let lower = text.to_ascii_lowercase();
            for name in ["content-security-policy: default-src 'none'", "x-frame-options: deny", "nosniff", "no-referrer", "no-store"] {
                assert!(lower.contains(name), "{path} {name}");
            }
        }
        for path in ["/api/session", "/ws"] {
            assert_eq!(s.get(path, &format!("Origin: {}\r\n", s.origin())).await.0, 401, "{path}");
        }
        for path in ["/ws/client", "/ws/server", "/ws/agent", "/api/hosts", "/api/devices", "/..%2f..%2fetc/passwd", "/../../etc/passwd", "/api/", "/index.html", "/.env"] {
            assert_eq!(s.get(path, "").await.0, 404, "{path}");
        }
        assert_eq!(s.post("/", "", "").await.0, 405);
    }

    #[tokio::test]
    async fn the_socket_needs_a_session_and_this_pages_origin() {
        let s = site().await;
        let b = paired(&s.web.access).await;
        let cookie = s.cookie(&b).await;
        let ours = format!("Origin: {}\r\n", s.origin());
        for c in ["", "__Host-lm=", "__Host-lm=00", "lm=x", &cookie.replace("__Host-lm", "__Host-lmx")] {
            assert_eq!(s.raw(s.upgrade(c, &ours)).await.0, 401, "{c}");
        }
        for origin in ["", "Origin: null\r\n", "Origin: https://evil.example\r\n", &format!("Origin: http://{}\r\n", s.addr), &format!("{ours}Origin: https://evil.example\r\n")] {
            assert_eq!(s.raw(s.upgrade(&cookie, origin)).await.0, 403, "{origin}");
        }
        assert_eq!(s.raw(s.upgrade(&cookie, &ours)).await.0, 101);
        // The token in the address is no session.
        let token = cookie.split_once('=').unwrap().1;
        assert_eq!(s.get(&format!("/ws?token={token}"), &ours).await.0, 401);
    }

    #[tokio::test]
    async fn another_name_or_page_is_refused() {
        let s = site().await;
        for host in ["evil.example", "evil.example:6868", &format!("192.168.1.9:{}", s.addr.port()), "127.0.0.1", ""] {
            assert_eq!(s.raw(format!("GET / HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n")).await.0, 421, "{host}");
        }
        assert_eq!(s.raw(format!("GET / HTTP/1.1\r\nHost: {0}\r\nHost: {0}\r\nConnection: close\r\n\r\n", s.addr)).await.0, 421);
        assert_eq!(s.raw(format!("GET https://evil.example/ HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n", s.addr)).await.0, 421);
        assert_eq!(s.raw("GET / HTTP/1.0\r\n\r\n".into()).await.0, 421);
        for path in ["/api/pair", "/api/login", "/api/logout"] {
            assert_eq!(s.post(path, "{}", "Origin: https://evil.example\r\n").await.0, 403, "{path}");
        }
        // Forwarded headers say nothing here.
        assert_eq!(s.get("/api/session", "X-Forwarded-For: 127.0.0.1\r\nX-Forwarded-Host: x\r\n").await.0, 401);
    }

    #[tokio::test]
    async fn refusals_all_look_the_same() {
        let s = site().await;
        let b = paired(&s.web.access).await;
        let mut thief = Browser::new();
        thief.id = b.id.clone();
        let body = |t: &str| t.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
        let wrong_password = s.login(&b, "wrong-password").await;
        let wrong_key = s.login(&thief, PW).await;
        let unknown = s.login(&Browser::new(), PW).await;
        let nonsense = s.post("/api/login", "{", "").await;
        let no_pairing = s.post("/api/pair", &json!({"code":"x","password":PW,"name":"x","public_key":thief.public()}).to_string(), "").await;
        for r in [&wrong_password, &wrong_key, &unknown, &nonsense, &no_pairing] {
            assert_eq!((r.0, body(&r.1).as_str()), (401, r#"{"error":"denied"}"#));
        }
    }

    #[tokio::test]
    async fn plain_http_and_silent_connections_get_nothing() {
        let s = site().await;
        let mut plain = TcpStream::connect(s.addr).await.unwrap();
        plain.write_all(format!("GET / HTTP/1.1\r\nHost: {}\r\n\r\n", s.addr).as_bytes()).await.unwrap();
        let mut answer = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(5), plain.read_to_end(&mut answer)).await.expect("closed");
        assert!(!String::from_utf8_lossy(&answer).contains("HTTP"));
        // Too large a body, too large a header.
        assert_eq!(s.post("/api/login", &"x".repeat(MAX_BODY + 1), "").await.0, 401);
        assert_ne!(s.get("/", &format!("X: {}\r\n", "x".repeat(40_000))).await.0, 200);
        // TLS and then nothing.
        let mut silent = s.tls().await;
        let mut rest = Vec::new();
        assert!(tokio::time::timeout(HANDSHAKE_TIMEOUT + Duration::from_secs(5), silent.read_to_end(&mut rest)).await.is_ok());
        // Half a header.
        let mut slow = s.tls().await;
        slow.write_all(b"GET / HTTP/1.1\r\nHo").await.unwrap();
        let mut rest = Vec::new();
        assert!(tokio::time::timeout(HANDSHAKE_TIMEOUT + Duration::from_secs(5), slow.read_to_end(&mut rest)).await.is_ok());
        // One address cannot hold more than its share.
        let mut held = Vec::new();
        for _ in 0..MAX_PER_ADDRESS {
            held.push(TcpStream::connect(s.addr).await.unwrap());
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        let _over = TcpStream::connect(s.addr).await.unwrap();
        let mut b = [0u8; 1];
        assert!(matches!(tokio::time::timeout(Duration::from_secs(2), held[0].read(&mut b)).await, Ok(Ok(0)) | Ok(Err(_))));
    }

    #[tokio::test]
    async fn a_session_passes_what_a_browser_may_send_and_nothing_else() {
        let mut s = site().await;
        let b = paired(&s.web.access).await;
        let cookie = s.cookie(&b).await;
        let mut ws = s.socket(&cookie).await;
        // Before it has control.
        say(&mut ws, SignalingMessage::EndSession { target_id: "x".into() }).await;
        say(&mut ws, SignalingMessage::Failed { target_id: "x".into(), reason: "x".into() }).await;
        say(&mut ws, SignalingMessage::AccessRequest { target_id: "x".into(), status: "accepted".into() }).await;
        say(&mut ws, SignalingMessage::CapabilitiesResponse { target_id: "x".into(), displays: Vec::new(), host_os: "x".into() }).await;
        assert!(hears(&mut s.inbound).await.is_none());
        say(&mut ws, request_session()).await;
        match hears(&mut s.inbound).await {
            Some(SignalingMessage::RequestSession { client_id, .. }) => assert!(client_id.starts_with("web-"), "not what it said"),
            other => panic!("{other:?}"),
        }
        say(&mut ws, SignalingMessage::EndSession { target_id: "someone-else".into() }).await;
        // Addressed with its own id, whatever it says.
        assert!(matches!(hears(&mut s.inbound).await, Some(SignalingMessage::EndSession { target_id }) if target_id.starts_with("web-")));
    }

    #[tokio::test]
    async fn one_device_controls_and_its_newer_window_takes_over() {
        let _serial = crate::approval::TEST_SERIAL.lock().await;
        crate::approval::detach();
        let mut s = site().await;
        let (one, two) = (paired(&s.web.access).await, paired(&s.web.access).await);
        let (c1, c2) = (s.cookie(&one).await, s.cookie(&two).await);
        let mut first = s.socket(&c1).await;
        say(&mut first, request_session()).await;
        assert!(matches!(hears(&mut s.inbound).await, Some(SignalingMessage::RequestSession { .. })));
        assert_eq!(s.web.controller.device().as_deref(), Some(one.id.as_str()));
        let mut other = s.socket(&c2).await;
        say(&mut other, request_session()).await;
        assert!(hears(&mut s.inbound).await.is_none(), "another device waits");
        let mut newer = s.socket(&c1).await;
        say(&mut newer, request_session()).await;
        assert!(matches!(hears(&mut s.inbound).await, Some(SignalingMessage::EndSession { .. })));
        assert!(matches!(hears(&mut s.inbound).await, Some(SignalingMessage::RequestSession { .. })));
        // The older window closing does not take control from the newer.
        drop(first);
        assert!(matches!(hears(&mut s.inbound).await, Some(SignalingMessage::EndSession { .. })));
        assert!(s.web.controller.device().is_some());
        drop(newer);
        assert!(hears(&mut s.inbound).await.is_some());
        assert!(s.web.controller.device().is_none());
        tokio::time::sleep(SLOW_EVERY).await;
        say(&mut other, request_session()).await;
        assert!(matches!(hears(&mut s.inbound).await, Some(SignalingMessage::RequestSession { .. })));
    }

    #[tokio::test]
    async fn revoking_signing_out_and_a_new_password_cut_a_running_session() {
        for how in ["revoke", "password", "logout"] {
            let mut s = site().await;
            let b = paired(&s.web.access).await;
            let cookie = s.cookie(&b).await;
            let mut ws = s.socket(&cookie).await;
            say(&mut ws, request_session()).await;
            assert!(hears(&mut s.inbound).await.is_some());
            match how {
                "revoke" => s.web.access.revoke(&b.id).unwrap(),
                "password" => s.web.access.set_password("another-long-one").unwrap(),
                _ => assert_eq!(s.post("/api/logout", "", &format!("Cookie: {cookie}\r\n")).await.0, 200),
            }
            assert!(closed(&mut ws).await, "{how}");
            assert!(matches!(hears(&mut s.inbound).await, Some(SignalingMessage::EndSession { .. })), "{how}");
            assert!(s.web.controller.device().is_none(), "{how}");
            assert_eq!(s.get("/api/session", &format!("Cookie: {cookie}\r\n")).await.0, 401, "{how}");
        }
    }

    /// The session logic is busy (nobody reads `inbound`): the stream ends
    /// all the same, and what is left in the queue is not looked at.
    #[tokio::test]
    async fn revoking_closes_the_stream_without_waiting_for_the_session_logic() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let mut s = site().await;
        let b = paired(&s.web.access).await;
        let cookie = s.cookie(&b).await;
        let mut ws = s.socket(&cookie).await;
        say(&mut ws, SignalingMessage::GetCapabilities { target_id: "x".into() }).await;
        say(&mut ws, request_session()).await;
        let caps = hears(&mut s.inbound).await.unwrap();
        let request = hears(&mut s.inbound).await.unwrap();
        let conn = request.target().unwrap().to_string();
        assert!(s.web.controller.wants(&caps) && s.web.controller.wants(&request));
        let done = Arc::new(AtomicBool::new(false));
        let d = done.clone();
        assert!(s.web.controller.attach(&conn, Box::new(move || d.store(true, Ordering::SeqCst))));
        s.web.access.revoke(&b.id).unwrap();
        assert!(closed(&mut ws).await);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(done.load(Ordering::SeqCst), "the stream is closed");
        assert!(!s.web.controller.wants(&caps) && !s.web.controller.wants(&request));
        // One that was being made when it happened is closed, not kept.
        let late = Arc::new(AtomicBool::new(false));
        let l = late.clone();
        assert!(!s.web.controller.attach(&conn, Box::new(move || l.store(true, Ordering::SeqCst))));
        assert!(late.load(Ordering::SeqCst));
    }

    /// What a browser is told next, pings aside.
    async fn told<S>(ws: &mut S) -> Option<SignalingMessage>
    where
        S: futures_util::Stream<Item = Result<tokio_tungstenite::tungstenite::Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
    {
        loop {
            let message = tokio::time::timeout(Duration::from_millis(500), ws.next()).await.ok()??.ok()?;
            if message.is_text() {
                return serde_json::from_str(&message.into_text().ok()?).ok();
            }
        }
    }

    /// What the window held on to from before a start is nobody's after it.
    #[test]
    fn a_turn_is_not_the_same_after_a_start() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut seen = std::collections::HashSet::new();
        for _ in 0..50 {
            let c = Controller::default();
            assert_eq!(c.turn(), 0);
            c.claim("one", "a", &tx, None).unwrap();
            let first = c.turn();
            assert!(first > 0 && first <= i32::MAX as u64 && seen.insert(first), "{first}");
            // The same device again keeps its turn.
            c.release("a");
            assert_eq!(c.turn(), 0);
            c.claim("one", "b", &tx, None).unwrap();
            assert_eq!(c.turn(), first);
        }
    }

    /// One that comes and goes does not push another's notice out; what does
    /// not fit is counted.
    #[test]
    fn no_taking_of_control_goes_unsaid() {
        let c = Controller::default();
        let (tx, _rx) = mpsc::unbounded_channel();
        let take = |device: &str, from: [u8; 4]| {
            c.enter("x", device, IpAddr::from(from));
            c.claim(device, "x", &tx, None).unwrap();
            c.leave("x");
        };
        take("quiet", [10, 0, 0, 1]);
        for _ in 0..MAX_BEGAN * 3 {
            take("noisy", [10, 0, 0, 2]);
        }
        let (began, more) = c.began();
        assert_eq!((began.len(), began[0].0.as_str(), more), (2, "quiet", 0));
        for n in 0..MAX_BEGAN as u8 + 5 {
            take("wandering", [10, 0, 1, n]);
        }
        let (began, more) = c.began();
        assert_eq!((began.len(), more), (MAX_BEGAN, 5));
    }

    #[tokio::test]
    async fn the_chat_is_for_the_one_in_control() {
        use super::super::control::{answer, Request};
        let mut s = site().await;
        let chat = |id: &str, text: &str| SignalingMessage::Chat { target_id: "x".into(), id: id.into(), text: text.into() };
        let (a, b) = (paired(&s.web.access).await, paired(&s.web.access).await);
        let (ca, cb) = (s.cookie(&a).await, s.cookie(&b).await);
        // (Signed in elsewhere; what counts is where it is now.)
        s.web.access.seen(&a.id, std::net::IpAddr::from([10, 9, 9, 9]), unix_now());
        let (mut wa, mut wb) = (s.socket(&ca).await, s.socket(&cb).await);
        let status = |v: Option<SignalingMessage>| match v { Some(SignalingMessage::ChatSent { status, .. }) => status, other => format!("{other:?}") };
        // Nobody is in control yet.
        assert!(answer(&s.web, Request::Chat { text: "hi".into(), to: s.web.controller.turn() })["error"].is_string());
        say(&mut wa, chat("a-1", "not yet")).await;
        assert_eq!(status(told(&mut wa).await), "refused");
        // Who is here, and from where.
        let here = |s: &Site| answer(&s.web, Request::Status)["devices"].clone();
        assert_eq!((&here(&s)[0]["connected"], &here(&s)[0]["control"], &here(&s)[0]["address"]), (&true.into(), &false.into(), &"127.0.0.1".into()));
        say(&mut wa, request_session()).await;
        assert!(hears(&mut s.inbound).await.is_some());
        say(&mut wa, chat("a-2", "<b>hello</b>\u{7}")).await;
        assert!(["shown", "unattended"].contains(&status(told(&mut wa).await).as_str()));
        // Another device, signed in, is not part of it.
        say(&mut wb, chat("b-1", "me too")).await;
        assert_eq!(status(told(&mut wb).await), "refused");
        // Nor is an id that is none answered, or anything passed on.
        say(&mut wa, chat("not an id", "x")).await;
        assert!(hears(&mut s.inbound).await.is_none());
        let lines = answer(&s.web, Request::ChatLines { after: 0 });
        assert_eq!(lines["lines"].as_array().unwrap().len(), 1);
        assert_eq!((lines["lines"][0]["text"].as_str(), lines["lines"][0]["here"].as_bool()), (Some("<b>hello</b>"), Some(false)));
        assert_eq!((&here(&s)[0]["control"], &here(&s)[1]["control"]), (&true.into(), &false.into()));
        assert_eq!(answer(&s.web, Request::Status)["chat"], 1);
        // From where, of the connection in control: not of another the device
        // has open, nor where it was last.
        s.web.access.seen(&a.id, std::net::IpAddr::from([10, 9, 9, 9]), unix_now());
        s.web.controller.enter("elsewhere", &a.id, std::net::IpAddr::from([10, 9, 9, 8]));
        assert_eq!(answer(&s.web, Request::Status)["controlled_from"], "127.0.0.1");
        assert_eq!(s.web.in_control().unwrap().1, "127.0.0.1");
        s.web.controller.leave("elsewhere");
        // Written down when it happened, whatever came after.
        assert_eq!(s.web.controller.began(), (vec![(a.id.clone(), Some(IpAddr::from([127, 0, 0, 1])))], 0));
        assert_eq!(s.web.controller.began(), (vec![], 0));
        // Back: to the one in control only.
        assert_eq!(answer(&s.web, Request::Chat { text: " hello there ".into(), to: s.web.controller.turn() })["ok"], true);
        assert!(matches!(told(&mut wa).await, Some(SignalingMessage::Chat { text, id, .. }) if text == "hello there" && id.is_empty()));
        assert!(told(&mut wb).await.is_none());
        assert_eq!(answer(&s.web, Request::ChatLines { after: 1 })["lines"][0]["here"], true);
        // Written to the first, sent when a second has taken its place.
        let to_a = s.web.controller.turn();
        s.web.controller.lock().holder = None;
        assert!(answer(&s.web, Request::Chat { text: "x".into(), to: to_a })["error"].is_string(), "gone");
        say(&mut wb, request_session()).await;
        assert!(hears(&mut s.inbound).await.is_some());
        assert_ne!(s.web.controller.turn(), to_a);
        assert!(answer(&s.web, Request::Chat { text: "for a".into(), to: to_a })["error"].is_string());
        assert!(told(&mut wb).await.is_none());
        assert_eq!(answer(&s.web, Request::Status)["chat_with"], s.web.controller.turn());
        assert!(answer(&s.web, Request::Chat { text: " ".into(), to: s.web.controller.turn() })["error"].is_string());
    }

    /// A browser that takes nothing must not put its own end off.
    #[tokio::test]
    async fn revoking_does_not_wait_for_a_browser_that_reads_nothing() {
        let mut s = site().await;
        let b = paired(&s.web.access).await;
        let cookie = s.cookie(&b).await;
        let mut ws = s.socket(&cookie).await;
        say(&mut ws, request_session()).await;
        assert!(hears(&mut s.inbound).await.is_some());
        let tx = s.web.controller.lock().holder.as_ref().unwrap().tx.clone();
        for _ in 0..40 {
            let _ = tx.send(SignalingMessage::Error { message: "x".repeat(1 << 20) });
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        s.web.access.revoke(&b.id).unwrap();
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(s.web.controller.device().is_none());
        drop(ws);
    }

    #[tokio::test]
    async fn a_device_cannot_pile_up_connections_or_slow_questions() {
        let mut s = site().await;
        let b = paired(&s.web.access).await;
        let cookie = s.cookie(&b).await;
        let mut held = Vec::new();
        for _ in 0..MAX_PER_DEVICE {
            held.push(s.socket(&cookie).await);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(closed(&mut s.socket(&cookie).await).await);
        while let Ok(_) = s.inbound.try_recv() {}
        for _ in 0..20 {
            say(&mut held[0], SignalingMessage::GetCapabilities { target_id: "x".into() }).await;
        }
        assert!(hears(&mut s.inbound).await.is_some());
        assert!(hears(&mut s.inbound).await.is_none());
    }

    #[tokio::test]
    async fn a_link_pairs_over_the_wire() {
        let s = site().await;
        let form = |secret: &str, b: &Browser| json!({ "secret": secret, "name": "x", "public_key": b.public() }).to_string();
        let body = |t: &str| serde_json::from_str::<serde_json::Value>(t.split("\r\n\r\n").nth(1).unwrap_or("")).unwrap_or_default();
        let mut b = Browser::new();
        assert_eq!(s.post("/api/pair-link", &form(&"00".repeat(16), &b), "").await.0, 401, "none was made");
        let links = s.web.access.open_link(&[s.addr.ip(), "100.96.0.5".parse().unwrap()], true, Instant::now()).unwrap();
        assert_eq!(s.get("/api/state", "").await.1.split("\r\n\r\n").nth(1), Some(r#"{"pairing":false}"#), "nobody is told");
        assert_eq!(s.post("/api/pair-link", &form(&links[1].1, &b), "").await.0, 401, "another address's");
        assert_eq!(s.post("/api/pair-link", &form(&links[0].1, &b), "Origin: https://evil.example\r\n").await.0, 403);
        let (status, text) = s.post("/api/pair-link", &form(&links[0].1, &b), "").await;
        let answer = body(&text);
        assert_eq!((status, &answer["vpn"]), (200, &json!(false)));
        let request = answer["request"].as_str().unwrap().to_string();
        let pending = s.web.access.pending(Instant::now()).unwrap();
        assert!(!text.contains(&pending.check));
        assert!(!text.contains(&s.web.access.cert[..16]), "nothing to copy the fingerprint from");
        s.web.access.answer(&pending.check, true, Instant::now()).unwrap();
        b.id = body(&s.get(&format!("/api/pair/{request}"), "").await.1)["device"].as_str().unwrap().into();
        let nonce = s.web.access.nonce(unix_now());
        let signature = b.sign(&s.origin(), &s.web.access.cert, &nonce);
        let login = json!({ "device": b.id, "nonce": nonce, "signature": signature, "ticket": request }).to_string();
        assert_eq!(s.post("/api/login", &login, "").await.0, 401, "not over the VPN: the password is asked");
        assert_eq!(s.login(&b, PW).await.0, 200);
    }

    /// The link's address is the one the browser came to, not its own.
    #[tokio::test]
    async fn a_link_is_checked_against_this_computers_address() {
        let s = site().await;
        let key = Browser::new().public();
        let links = s.web.access.open_link(&["127.0.0.1".parse().unwrap(), "127.0.0.9".parse().unwrap()], true, Instant::now()).unwrap();
        for (secret, status) in [(&links[1].1, 401), (&links[0].1, 200)] {
            let socket = tokio::net::TcpSocket::new_v4().unwrap();
            socket.bind("127.0.0.9:0".parse().unwrap()).unwrap();
            let config = crate::tls::test_client::client_tls_config().unwrap();
            let name = rustls::pki_types::ServerName::try_from("pholink").unwrap();
            let mut tls = tokio_rustls::TlsConnector::from(config).connect(name, socket.connect(s.addr).await.unwrap()).await.unwrap();
            let body = json!({ "secret": secret, "name": "x", "public_key": key }).to_string();
            let request = format!("POST /api/pair-link HTTP/1.1\r\nHost: {0}\r\nOrigin: https://{0}\r\nContent-Type: application/json\r\nContent-Length: {1}\r\nConnection: close\r\n\r\n{body}", s.addr, body.len());
            tls.write_all(request.as_bytes()).await.unwrap();
            let mut answer = Vec::new();
            let _ = tls.read_to_end(&mut answer).await;
            assert!(String::from_utf8_lossy(&answer).starts_with(&format!("HTTP/1.1 {status}")));
        }
    }

    /// The computer's number is not told to the browser.
    #[tokio::test]
    async fn the_number_to_compare_is_not_sent() {
        let s = site().await;
        let code = s.web.access.open_pairing(Instant::now()).unwrap();
        let body = json!({"code": code, "password": PW, "name": "x", "public_key": Browser::new().public()}).to_string();
        let (status, text) = s.post("/api/pair", &body, "").await;
        assert_eq!(status, 200);
        let check = s.web.access.pending(Instant::now()).unwrap().check;
        assert!(!text.contains("check") && !text.contains(&check));
    }

    #[tokio::test]
    async fn a_listener_that_ends_takes_its_sockets_along() {
        let mut s = site().await;
        let b = paired(&s.web.access).await;
        let cookie = s.cookie(&b).await;
        let mut ws = s.socket(&cookie).await;
        say(&mut ws, request_session()).await;
        assert!(hears(&mut s.inbound).await.is_some());
        s._task.abort();
        assert!(closed(&mut ws).await);
        assert!(s.web.controller.device().is_none());
    }

    #[tokio::test]
    async fn open_sockets_count_as_connections() {
        let s = site().await;
        let mut held = Vec::new();
        for _ in 0..MAX_PER_ADDRESS / MAX_PER_DEVICE {
            let b = paired(&s.web.access).await;
            let cookie = s.cookie(&b).await;
            for _ in 0..MAX_PER_DEVICE {
                held.push(s.socket(&cookie).await);
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut over = TcpStream::connect(s.addr).await.unwrap();
        let mut b = [0u8; 1];
        assert!(matches!(tokio::time::timeout(Duration::from_secs(2), over.read(&mut b)).await, Ok(Ok(0)) | Ok(Err(_))));
    }

    #[test]
    fn candidates_stay_on_the_lan() {
        let peer = "192.168.1.20".parse().unwrap();
        let c = |a: &str| candidate_of(&format!("candidate:1 1 udp 2113937151 {a} 52004 typ host generation 0"), peer);
        assert_eq!(c("53ada031-5994.local").unwrap(), "candidate:1 1 udp 2113937151 192.168.1.20 52004 typ host");
        assert!(c("192.168.1.20").unwrap().contains(" 192.168.1.20 "));
        for no in ["10.0.0.7", "192.168.1.21", "127.0.0.1", "8.8.8.8", "evil.example", "2001:4860::1", "0.0.0.0", "255.255.255.255", "224.0.0.1", "x.local.evil.example", "10.0.0.7\t8.8.8.8", "10.0.0.7 8.8.8.8", ""] {
            assert!(c(no).is_none(), "{no}");
        }
        for no in [
            "candidate:1 1 udp",
            "a=candidate:1 1 udp 1 10.0.0.7 1 typ host",
            "candidate: 1 udp 1 10.0.0.7 1 typ host",
            "candidate:1 1 udp 1 10.0.0.7 1 typ relay raddr 8.8.8.8 rport 1",
            "candidate:1 1 tcp 1 10.0.0.7 1 typ host",
            "candidate:1\r\na=candidate:2 1 udp 1 10.0.0.7 1 typ host",
            "candidate:1 1 udp 1 10.0.0.7 99999 typ host",
        ] {
            assert!(candidate_of(no, peer).is_none(), "{no}");
        }
        // What follows is not passed on.
        let long = candidate_of("candidate:1 1 udp 1 192.168.1.20 1 typ host raddr 8.8.8.8 rport 9\r\na=candidate:x", peer).unwrap();
        assert_eq!(long, "candidate:1 1 udp 1 192.168.1.20 1 typ host");
        // And that it is done to what a browser sends.
        let ice = |line: &str| SignalingMessage::IceCandidate {
            target_id: "x".into(),
            candidate: common::RtcIceCandidate { candidate: line.into(), sdp_mid: None, sdp_mline_index: None, username_fragment: None },
        };
        assert!(admitted(ice("candidate:1 1 udp 1 8.8.8.8 1 typ host"), "web-1", peer).is_none());
        assert!(matches!(admitted(ice("candidate:1 1 udp 1 x.local 1 typ host"), "web-1", peer), Some(SignalingMessage::IceCandidate { candidate, .. }) if candidate.candidate.contains("192.168.1.20")));
        assert!(admitted(ice(""), "web-1", peer).is_some());
        let sdp = SignalingMessage::Sdp {
            target_id: "x".into(),
            sdp: common::RtcSessionDescription { ty: common::RtcSdpType::Answer, sdp: "v=0\r\na=candidate:1 1 udp 1 8.8.8.8 1 typ host\r\n".into() },
        };
        assert!(matches!(admitted(sdp, "web-1", peer), Some(SignalingMessage::Sdp { sdp, .. }) if sdp.sdp == "v=0\r\n"));
        for line in ["a=candidate:1 1 udp 1 8.8.8.8 1 typ host", "a= candidate:1 1 udp 1 8.8.8.8 1 typ host", "a=Candidate:1", " a=candidate:1", "a=remote-candidates:1 8.8.8.8 1"] {
            for end in ["\r\n", "\n", "\r"] {
                let sdp = format!("v=0{end}{line}{end}a=mid:0{end}");
                assert_eq!(sdp_of(&sdp), "v=0\r\na=mid:0\r\n", "{line:?}");
            }
        }
    }

    /// Every place taken by connections that say nothing: the next one gets in
    /// all the same, and nobody who is signed in makes room.
    #[test]
    fn held_connections_keep_nobody_out() {
        let open = Arc::new(Open::default());
        let ip = |n: usize| IpAddr::from([10, 1, (n / 200) as u8, (n % 200) as u8]);
        let signed = Slot::take(&open, ip(0)).unwrap();
        assert!(signed.known.signed_in());
        let mut held: Vec<Slot> = (1..MAX_CONNECTIONS).map(|n| Slot::take(&open, ip(n)).unwrap()).collect();
        let newcomer = Slot::take(&open, ip(900)).unwrap();
        let told = |s: &Slot| !open.0.lock().unwrap().list.contains_key(&s.id);
        assert!(told(&held[0]) && !told(&held[1]) && !told(&signed) && !told(&newcomer));
        assert_eq!(open.0.lock().unwrap().list.len(), MAX_CONNECTIONS);
        // The one told to go counts no more, and is not taken off twice.
        drop(held.remove(0));
        assert_eq!(open.0.lock().unwrap().list.len(), MAX_CONNECTIONS);
        // All signed in: the next one waits outside.
        for s in &held {
            assert!(s.known.signed_in());
        }
        assert!(newcomer.known.signed_in());
        assert!(Slot::take(&open, ip(901)).is_none());
    }

    /// Asking with a session does not make a connection one that stays: only a
    /// WebSocket that runs does, and a device has few of those.
    #[tokio::test]
    async fn a_session_alone_holds_no_place() {
        let s = site().await;
        let b = paired(&s.web.access).await;
        let cookie = s.cookie(&b).await;
        let peer = |open: &Arc<Open>| Peer { ip: "127.0.0.1".parse().unwrap(), local: s.addr, slot: Arc::new(Slot::take(open, "127.0.0.1".parse().unwrap()).unwrap()) };
        let open = Arc::new(Open::default());
        let p = peer(&open);
        let (inbound, _rx) = mpsc::unbounded_channel();
        let (_running, running) = tokio::sync::watch::channel(());
        let shared = Shared { web: s.web.clone(), hub: Hub::new(), inbound, running };
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, cookie.parse().unwrap());
        let no_upgrade: Result<WebSocketUpgrade, _> = <WebSocketUpgrade as axum::extract::FromRequestParts<()>>::from_request_parts(&mut Request::new(axum::body::Body::empty()).into_parts().0, &()).await;
        let answer = ws(State(shared), Extension(p.clone()), headers, no_upgrade).await;
        assert_eq!(answer.status(), StatusCode::BAD_REQUEST);
        assert!(!p.slot.known.is_signed_in());
    }

    /// Whatever ends control, the input of the one who had it has ended when
    /// that returns: no key of theirs comes after somebody else has control.
    #[test]
    fn audit_input_ends_with_control() {
        use crate::queue::{closes, Input};
        let (tx, _rx) = mpsc::unbounded_channel();
        let ip: IpAddr = "192.168.1.20".parse().unwrap();
        for how in 0..4 {
            let c = Controller::default();
            assert!(c.enter("web-1", "a", ip) && c.enter("web-2", "a", ip) && c.enter("web-3", "b", ip));
            c.claim("a", "web-1", &tx, None).unwrap();
            let input = Arc::new(Input::default());
            assert!(c.attach("web-1", closes(input.clone(), || {})) && input.alive());
            match how {
                0 => c.release("web-1"),
                1 => c.leave("web-1"),
                2 => drop(c.claim("a", "web-2", &tx, None).unwrap()),
                _ => drop(c.claim("b", "web-3", &tx, Some("web-1")).unwrap()),
            }
            assert!(!input.alive(), "{how}");
            // And what is ready only afterwards never begins.
            let late = Arc::new(Input::default());
            assert!(!c.attach("web-1", closes(late.clone(), || {})) && !late.alive());
        }
    }

    /// What waits for the session logic is bounded, of a connection, of a
    /// device that comes back again and again, and in all; and one device's
    /// queue costs no other its connection, nor the one in control its room.
    #[test]
    fn audit_what_waits_for_the_session_logic_is_bounded() {
        let c = Controller::default();
        let big = |conn: &str| SignalingMessage::Sdp { target_id: conn.into(), sdp: common::RtcSessionDescription { ty: common::RtcSdpType::Answer, sdp: "x".repeat(60_000) } };
        let small = |conn: &str| SignalingMessage::GetCapabilities { target_id: conn.into() };
        let fill = |device: &str, conn: &str| (0..200).filter(|_| c.queue(device, &big(conn)) == Queued::Yes).count();
        assert_eq!(fill("a", "web-1"), 8);
        assert_eq!(c.queue("a", &big("web-1")), Queued::TooMuch);
        c.taken(&big("web-1"));
        assert_eq!((c.queue("a", &big("web-1")), c.queue("a", &big("web-1"))), (Queued::Yes, Queued::TooMuch));
        // Of a device, whatever connections it uses up: those that come are
        // not closed for it.
        assert_eq!((0..50).map(|n| fill("a", &format!("web-again{n}"))).sum::<usize>(), 9);
        assert_eq!(c.queue("a", &big("web-new")), Queued::Full);
        // In all: many devices. Nobody is closed for what others sent.
        assert_eq!(fill("b", "web-b"), 8);
        for n in 0..40 {
            fill(&format!("d{n}"), &format!("web-d{n}"));
        }
        assert_eq!(c.queue("e", &big("web-e")), Queued::Full);
        let bytes = c.lock().queued.values().map(|q| q.2).sum::<usize>();
        assert!(bytes <= MAX_QUEUED_IN_ALL.1 && bytes > MAX_QUEUED_IN_ALL.1 * 9 / 10, "{bytes}");
        // Who is in control has its room all the same, and no more than that.
        let (tx, _rx) = mpsc::unbounded_channel();
        c.claim("e", "web-e", &tx, None).unwrap();
        assert_eq!(fill("e", "web-e"), 8);
        assert_eq!(c.queue("e", &big("web-e")), Queued::TooMuch);
        assert_eq!(c.queue("f", &SignalingMessage::EndSession { target_id: "web-f".into() }), Queued::Yes, "an end gets through");
        // Looked at, there is room again.
        let left: Vec<(String, usize)> = c.lock().queued.iter().map(|(conn, q)| (conn.clone(), q.1)).collect();
        for (conn, n) in left {
            (0..n).for_each(|_| c.taken(&big(&conn)));
        }
        assert!(c.lock().queued.is_empty());
        // Small ones are counted.
        assert_eq!((0..500).filter(|_| c.queue("a", &small("web-1")) == Queued::Yes).count(), MAX_QUEUED.0);
        assert_eq!((0..2000).filter(|n| c.queue("a", &small(&format!("web-x{n}"))) == Queued::Yes).count(), MAX_QUEUED_OF_DEVICE.0 - MAX_QUEUED.0);
        assert_eq!((0..5000).filter(|n| c.queue(&format!("d{n}"), &small(&format!("web-y{n}"))) == Queued::Yes).count(), MAX_QUEUED_IN_ALL.0 - MAX_QUEUED_OF_DEVICE.0);
    }

    /// Refused and gone, again and again, leaves nothing behind; only who
    /// asked and was heard has an end.
    #[tokio::test]
    async fn audit_a_refused_request_leaves_no_end() {
        let _serial = crate::approval::TEST_SERIAL.lock().await;
        crate::approval::detach();
        let mut s = site().await;
        let (one, two) = (paired(&s.web.access).await, paired(&s.web.access).await);
        let mut first = s.socket(&s.cookie(&one).await).await;
        say(&mut first, request_session()).await;
        assert!(matches!(hears(&mut s.inbound).await, Some(SignalingMessage::RequestSession { .. })));
        let cookie = s.cookie(&two).await;
        for _ in 0..3 {
            let mut other = s.socket(&cookie).await;
            say(&mut other, request_session()).await;
            let refused = tokio::time::timeout(Duration::from_secs(3), other.next()).await;
            assert!(matches!(refused, Ok(Some(Ok(_)))), "{refused:?}");
            drop(other);
        }
        while s.web.controller.connected(&two.id) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(hears(&mut s.inbound).await.is_none());
        assert!(s.web.controller.lock().queued.len() == 1, "nor is it counted");
        drop(first);
        assert!(matches!(hears(&mut s.inbound).await, Some(SignalingMessage::EndSession { .. })));
        assert!(s.web.controller.lock().heard.is_empty());
    }

    /// What is counted is what is held.
    #[test]
    fn audit_what_waits_holds_no_more_than_it_counts() {
        let sdp = sdp_of(&"a=candidate:1\r\n".repeat(4000));
        assert!(sdp.is_empty() && sdp.capacity() < 100, "{}", sdp.capacity());
        let request = common::SessionRequest { decode_codecs: Some(vec!["a".into(); 16_000]), ..Default::default() };
        let Some(SignalingMessage::RequestSession { request, .. }) = admitted(SignalingMessage::RequestSession { client_id: "x".into(), request }, "web-1", "10.0.0.1".parse().unwrap()) else { panic!() };
        let codecs = request.decode_codecs.unwrap();
        assert!(codecs.len() == 16 && codecs.capacity() <= 16, "{}", codecs.capacity());
    }

    /// With no room it takes nothing over, and its connection stays.
    #[tokio::test]
    async fn audit_one_devices_queue_closes_no_other() {
        let mut s = site().await;
        let (one, two) = (paired(&s.web.access).await, paired(&s.web.access).await);
        let mut ws = s.socket(&s.cookie(&two).await).await;
        for n in 0..MAX_QUEUED_IN_ALL.0 {
            assert_eq!(s.web.controller.queue(&format!("{}{}", one.id, n % 5), &SignalingMessage::GetCapabilities { target_id: format!("web-{n}") }), Queued::Yes);
        }
        say(&mut ws, request_session()).await;
        let mut heard = String::new();
        while let Ok(Some(Ok(m))) = tokio::time::timeout(Duration::from_secs(2), ws.next()).await {
            heard = m.into_text().unwrap().to_string();
            if heard.contains("busy") {
                break;
            }
        }
        assert!(heard.contains("busy") && s.web.controller.device().is_none() && hears(&mut s.inbound).await.is_none(), "{heard}");
        for n in 0..MAX_QUEUED_IN_ALL.0 {
            s.web.controller.taken(&SignalingMessage::GetCapabilities { target_id: format!("web-{n}") });
        }
        // (Refused, it was not slow: asked again at once.)
        say(&mut ws, request_session()).await;
        assert!(hears(&mut s.inbound).await.is_some(), "the same connection, later");
    }

    /// A browser that sends faster than the session logic looks is closed.
    #[tokio::test]
    async fn audit_a_browser_that_sends_too_much_is_closed() {
        let s = site().await;
        let b = paired(&s.web.access).await;
        let cookie = s.cookie(&b).await;
        let mut ws = s.socket(&cookie).await;
        say(&mut ws, request_session()).await;
        for _ in 0..12 {
            let sdp = SignalingMessage::Sdp { target_id: "x".into(), sdp: common::RtcSessionDescription { ty: common::RtcSdpType::Answer, sdp: "x".repeat(60_000) } };
            let text = serde_json::to_string(&sdp).unwrap();
            if ws.send(tokio_tungstenite::tungstenite::Message::Text(text.into())).await.is_err() {
                break;
            }
        }
        assert!(closed(&mut ws).await);
        assert!(s.web.controller.device().is_none());
        assert!(s.inbound.len() <= 12, "{}", s.inbound.len());
    }

    /// Codecs and displays reach logs (also of libraries that print them as
    /// they are): nothing in them begins another line.
    #[test]
    fn audit_what_a_browser_names_forges_no_line() {
        let bad = ["x\n2026-12-01 INFO revoked", "x\r", "\u{1b}[2J", "\u{2028}x", "\u{202e}x", "é"];
        for bad in bad.into_iter().chain([&*"x".repeat(5000)]) {
            let request = common::SessionRequest { codec: Some(bad.into()), display_id: Some(bad.into()), decode_codecs: Some(vec![bad.into(), "h264".into()]), ..Default::default() };
            let Some(SignalingMessage::RequestSession { request, .. }) = admitted(SignalingMessage::RequestSession { client_id: "x".into(), request }, "web-1", "10.0.0.1".parse().unwrap()) else { panic!() };
            assert_eq!((request.codec, request.display_id, request.decode_codecs), (None, None, Some(vec!["h264".to_string()])), "{bad:?}");
            let candidate = common::RtcIceCandidate { candidate: String::new(), sdp_mid: Some(bad.into()), sdp_mline_index: None, username_fragment: Some(bad.into()) };
            let Some(SignalingMessage::IceCandidate { candidate, .. }) = admitted(SignalingMessage::IceCandidate { target_id: "x".into(), candidate }, "web-1", "10.0.0.1".parse().unwrap()) else { panic!() };
            assert_eq!((candidate.sdp_mid, candidate.username_fragment), (None, None));
        }
        let fine = common::SessionRequest { codec: Some("h264".into()), display_id: Some("\\\\.\\DISPLAY1".into()), decode_codecs: Some(vec!["av1".into(); 40]), ..Default::default() };
        let Some(SignalingMessage::RequestSession { request, .. }) = admitted(SignalingMessage::RequestSession { client_id: "x".into(), request: fine.clone() }, "web-1", "10.0.0.1".parse().unwrap()) else { panic!() };
        assert_eq!((request.codec, request.display_id, request.decode_codecs.unwrap().len()), (fine.codec, fine.display_id, 16));
    }

    async fn woken(ws: &mut tokio_tungstenite::WebSocketStream<Tls>) -> bool {
        say(ws, SignalingMessage::Wake { target_id: "this".into() }).await;
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(Ok(m)) = ws.next().await {
                let Ok(text) = m.into_text() else { continue };
                if let Ok(SignalingMessage::Woken { target_id, ok }) = serde_json::from_str(&text) {
                    assert_eq!(target_id, "this");
                    return ok;
                }
            }
            panic!("closed");
        })
        .await
        .expect("an answer")
    }

    /// Of the one in control, or while nobody is; once a second, and not while
    /// the person here is asked something. It is no control.
    #[tokio::test]
    async fn the_screen_is_lit_up_for_who_is_in_control_or_for_anybody_while_nobody_is() {
        let _serial = crate::approval::TEST_SERIAL.lock().await;
        while crate::bridge::input_held() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let mut s = site().await;
        let (one, two) = (paired(&s.web.access).await, paired(&s.web.access).await);
        let (mut first, mut other) = (s.socket(&s.cookie(&one).await).await, s.socket(&s.cookie(&two).await).await);
        let pause = || tokio::time::sleep(WAKE_EVERY + Duration::from_millis(50));
        assert!(s.web.about(&one.id)["wake"] == true);
        assert!(woken(&mut first).await, "nobody is in control");
        assert!(!woken(&mut first).await && !woken(&mut other).await, "once a second, whoever asks");
        assert!(s.web.controller.device().is_none() && hears(&mut s.inbound).await.is_none(), "no control");
        assert!(s.web.controller.began().0.is_empty());
        let told = s.web.notices.waiting(Instant::now());
        assert!(told.len() == 1 && told[0].woke, "{told:?}");
        pause().await;
        assert!(!woken(&mut first).await, "while nobody is in control, seldom");
        tokio::time::sleep(WAKE_ALONE).await;
        let question = crate::bridge::InputHeld::new();
        assert!(!woken(&mut first).await, "the person here is asked something");
        drop(question);
        while crate::bridge::input_held() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(woken(&mut other).await, "what was refused does not count");
        assert_eq!(s.web.notices.waiting(Instant::now()).len(), 2);
        say(&mut first, request_session()).await;
        assert!(hears(&mut s.inbound).await.is_some());
        pause().await;
        assert!(!woken(&mut other).await, "another device is in control");
        assert!(woken(&mut first).await);
        assert_eq!(s.web.notices.waiting(Instant::now()).len(), 2, "the person here knows of that one");
        // The same device's other window is not the one in control.
        let mut second = s.socket(&s.cookie(&one).await).await;
        pause().await;
        assert!(!woken(&mut second).await);
        // And who asked before somebody else took control does nothing afterwards.
        assert!(s.web.controller.may_wake("web-gone").is_none());
    }

    /// A page that only lights up the screen now and then is in use.
    /// Who may only look takes control from nobody, wakes nothing and asks
    /// nobody; who may do more takes it from them.
    #[tokio::test]
    async fn who_may_only_look_is_in_nobodys_way() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let c = Controller::default();
        let from: IpAddr = "192.168.1.20".parse().unwrap();
        for (conn, device) in [("look", "a"), ("act", "b"), ("act2", "c")] {
            assert!(c.enter(conn, device, from));
        }
        c.looks("look");
        assert!(c.may_act("act") && !c.may_act("look") && !c.may_act("nobody"));
        let now = Instant::now();
        assert_eq!((c.wakes("look", now), c.may_wake("look")), (None, None));
        assert!(!c.watched());
        assert!(c.claim("a", "look", &tx, None).unwrap().is_none());
        assert!(c.watched());
        assert_eq!((c.wakes("look", now), c.may_wake("look")), (None, None));
        // Taken without a question.
        assert_eq!(c.claim("b", "act", &tx, None).unwrap().as_deref(), Some("look"));
        assert!(c.holds("act") && !c.watched());
        // And not back, also if somebody said yes, nor may they be asked.
        assert!(c.claim("a", "look", &tx, None).is_err());
        assert!(c.claim("a", "look", &tx, Some("act")).is_err());
        assert_eq!(c.may_ask("look", "a", now), None);
        assert!(c.holds("act"));
        // Two that may act ask each other as before.
        assert!(c.claim("c", "act2", &tx, None).is_err());
        assert_eq!(c.may_ask("act2", "c", now).as_deref(), Some("act"));
        // Gone, it is nobody; the number is not somebody else's.
        c.leave("look");
        assert!(!c.may_act("look") && c.lock().lookers.is_empty());
    }

    /// Also if its terminal were allowed: the connection only looks.
    #[tokio::test]
    async fn a_connection_that_only_looks_has_no_terminal() {
        let mut s = site().await;
        let b = paired(&s.web.access).await;
        s.web.access.allow_terminal(&b.id, super::super::access::Allowed::Always).unwrap();
        let cookie = s.cookie(&b).await;
        let mut ws = s.socket(&cookie).await;
        say(&mut ws, request_session()).await;
        let conn = hears(&mut s.inbound).await.unwrap().target().unwrap().to_string();
        s.web.controller.looks(&conn);
        for action in ["open", "input", "resize"] {
            say(&mut ws, SignalingMessage::Terminal { target_id: "x".into(), action: action.into(), status: String::new(), data: String::new(), n: 0, cols: 80, rows: 24 }).await;
            let Some(SignalingMessage::Terminal { action, status, .. }) = told(&mut ws).await else { panic!() };
            assert_eq!((action.as_str(), status.as_str()), ("refused", "off"));
        }
        assert!(!s.web.terminal.is_open());
    }

    /// What a session may do is the computer's word: of one that is gone, or
    /// not known, nothing.
    #[tokio::test]
    async fn the_session_logic_asks_what_a_device_may() {
        let s = site().await;
        let from: IpAddr = "192.168.1.20".parse().unwrap();
        let (act, look) = (format!("{}1", super::super::CONN_PREFIX), format!("{}2", super::super::CONN_PREFIX));
        assert!(s.web.controller.enter(&act, "a", from) && s.web.controller.enter(&look, "b", from));
        s.web.controller.looks(&look);
        assert!(!crate::look_only(Some(&s.web), &act));
        assert!(crate::look_only(Some(&s.web), &look));
        s.web.controller.leave(&act);
        assert!(crate::look_only(Some(&s.web), &act));
        // Said of the connection: one that was revoked while it controlled did not just look.
        let (tx, _rx) = mpsc::unbounded_channel();
        assert!(s.web.controller.enter(&act, "gone", from));
        assert!(s.web.controller.claim("gone", &act, &tx, None).is_ok());
        assert!(s.web.access.only_looks("gone") && !s.web.controller.watched());
    }

    /// The same over a connection: what the device is, not what it says.
    #[tokio::test]
    async fn a_device_that_may_only_look() {
        let mut s = site().await;
        let b = paired(&s.web.access).await;
        let mut ws = { let cookie = s.cookie(&b).await; s.socket(&cookie).await };
        s.web.access.look_only(&b.id).unwrap();
        // Its session ended with that.
        assert!(tokio::time::timeout(Duration::from_secs(5), async { while let Some(Ok(_)) = futures_util::StreamExt::next(&mut ws).await {} }).await.is_ok());
        let cookie = s.cookie(&b).await;
        let about = s.web.about(&b.id);
        assert!(about["view"] == true && about["clipboard"] == false && about["wake"] == false && about.get("terminal").is_none());
        let mut ws = s.socket(&cookie).await;
        say(&mut ws, request_session()).await;
        let Some(SignalingMessage::RequestSession { client_id, .. }) = tokio::time::timeout(Duration::from_secs(5), s.inbound.recv()).await.unwrap() else { panic!() };
        assert!(s.web.controller.holds(&client_id) && !s.web.controller.may_act(&client_id));
        // No terminal, and the screen is not lit up.
        say(&mut ws, SignalingMessage::Terminal { target_id: "x".into(), action: "open".into(), status: String::new(), data: String::new(), n: 0, cols: 80, rows: 24 }).await;
        say(&mut ws, SignalingMessage::Wake { target_id: "x".into() }).await;
        let (mut refused, mut woken) = (false, None);
        while !refused || woken.is_none() {
            match tokio::time::timeout(Duration::from_secs(5), async { loop { if let Some(Ok(tokio_tungstenite::tungstenite::Message::Text(t))) = futures_util::StreamExt::next(&mut ws).await { break serde_json::from_str::<SignalingMessage>(&t).unwrap() } } }).await.unwrap() {
                SignalingMessage::Terminal { action, status, .. } => { assert_eq!((action.as_str(), status.as_str()), ("refused", "off")); refused = true }
                SignalingMessage::Woken { ok, .. } => woken = Some(ok),
                _ => {}
            }
        }
        assert_eq!(woken, Some(false));
        assert!(!s.web.terminal.is_open());
    }

    #[cfg(target_os = "linux")]
    mod files {
        use super::*;
        use base64::Engine;

        type Ws = tokio_tungstenite::WebSocketStream<Tls>;
        const PART: usize = 32 * 1024;

        struct Run {
            s: Site,
            b: Browser,
            ws: Ws,
            cookie: String,
            home: std::path::PathBuf,
            asked: Arc<Mutex<Vec<crate::approval::Event>>>,
        }

        impl Drop for Run {
            fn drop(&mut self) {
                crate::approval::detach();
                let _ = std::fs::remove_dir_all(&self.home);
            }
        }

        fn file(action: &str, name: &str, n: u64) -> SignalingMessage {
            SignalingMessage::File { target_id: "x".into(), action: action.into(), status: String::new(), name: name.into(), data: String::new(), n }
        }

        fn data(action: &str, data: String) -> SignalingMessage {
            SignalingMessage::File { target_id: "x".into(), action: action.into(), status: String::new(), name: String::new(), data, n: 0 }
        }

        fn part(bytes: &[u8]) -> SignalingMessage {
            data("data", base64::engine::general_purpose::STANDARD.encode(bytes))
        }

        fn end(bytes: &[u8]) -> SignalingMessage {
            data("end", crate::pairing::to_hex(ring::digest::digest(&ring::digest::SHA256, bytes).as_ref()))
        }

        async fn answer(ws: &mut Ws) -> String {
            tokio::time::timeout(Duration::from_secs(5), async {
                while let Some(Ok(m)) = ws.next().await {
                    if let Ok(SignalingMessage::File { action, status, name, n, .. }) = serde_json::from_str(m.to_text().unwrap_or_default()) {
                        return format!("{action} {status}{name}{}", if n > 0 { format!(" {n}") } else { String::new() });
                    }
                }
                "gone".into()
            })
            .await
            .unwrap_or_else(|_| "nothing".into())
        }

        /// A device in control that may send files, and somebody to ask.
        async fn with(allowed: bool) -> Run {
            crate::approval::detach();
            let home = std::env::temp_dir().join(format!("pholink-home-{}", uuid::Uuid::new_v4().simple()));
            std::fs::create_dir(&home).unwrap();
            let config = home.join(".config");
            std::fs::create_dir(&config).unwrap();
            let s = site_at(Arc::default(), Some(config.join("web_access.json"))).await;
            s.web.files.home.set(home.clone()).unwrap();
            let b = paired(&s.web.access).await;
            s.web.access.allow_files(&b.id, allowed).unwrap();
            let cookie = s.cookie(&b).await;
            let mut ws = s.socket(&cookie).await;
            say(&mut ws, request_session()).await;
            let asked = Arc::new(Mutex::new(Vec::new()));
            let a = asked.clone();
            crate::approval::attach(move |e| a.lock().unwrap().push(e));
            while s.web.controller.device().is_none() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            Run { s, b, ws, cookie, home, asked }
        }

        impl Run {
            fn list(&self) -> Vec<String> {
                let mut all: Vec<String> = std::fs::read_dir(self.home.join("Downloads/PhoLink")).map(|d| d.map(|e| e.unwrap().file_name().into_string().unwrap()).collect()).unwrap_or_default();
                all.sort();
                all
            }
            fn read(&self, name: &str) -> Vec<u8> {
                std::fs::read(self.home.join("Downloads/PhoLink").join(name)).unwrap()
            }
            async fn question(&self) -> crate::approval::Question {
                for _ in 0..200 {
                    let q = self.asked.lock().unwrap().drain(..).find_map(|e| match e {
                        crate::approval::Event::Ask(q) => Some(q),
                        _ => None,
                    });
                    if let Some(q) = q {
                        return q;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                panic!("nobody was asked");
            }
            /// Offered, and let in.
            async fn accepted(&mut self, name: &str, size: usize) {
                say(&mut self.ws, file("offer", name, size as u64)).await;
                assert_eq!(answer(&mut self.ws).await, "waiting ");
                crate::approval::answer(self.question().await.id, true);
                let go = answer(&mut self.ws).await;
                assert!(go.starts_with("go "), "{go}");
            }
            async fn none_left(&self) {
                for _ in 0..200 {
                    if self.list().is_empty() && !self.s.web.files.is_running() {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                panic!("{:?}", self.list());
            }
        }

        #[tokio::test]
        async fn none_unless_it_was_allowed_here() {
            let _serial = crate::approval::TEST_SERIAL.lock().await;
            let mut r = with(false).await;
            assert_eq!(r.s.web.about(&r.b.id)["files"], false);
            say(&mut r.ws, file("offer", "a.txt", 3)).await;
            assert_eq!(answer(&mut r.ws).await, "refused off");
            for m in [part(b"abc"), end(b"abc"), file("cancel", "", 0)] {
                say(&mut r.ws, m).await;
            }
            // Nor does one in control get it allowed.
            assert!(crate::web::control::answer(&r.s.web, crate::web::control::Request::FilesAllow { id: r.b.id.clone(), on: true })["error"].is_string());
            assert!(!r.s.web.access.files_allowed(&r.b.id) && r.asked.lock().unwrap().is_empty() && !r.home.join("Downloads").exists());
        }

        #[tokio::test]
        async fn each_is_asked_about_and_arrives_whole() {
            let _serial = crate::approval::TEST_SERIAL.lock().await;
            let mut r = with(true).await;
            assert_eq!(r.s.web.about(&r.b.id)["files"], true);
            // Several parts, more than may be under way at once.
            let bytes: Vec<u8> = (0..PART * 20 + 7).map(|i| (i * 7 % 251) as u8).collect();
            for (name, kept) in [("../a\u{202e}b.bin", "ab.bin"), ("ab.bin", "ab (1).bin")] {
                say(&mut r.ws, file("offer", name, bytes.len() as u64)).await;
                assert_eq!(answer(&mut r.ws).await, "waiting ");
                let q = r.question().await;
                assert_eq!(q.kind, "files");
                let lines: Vec<&str> = q.requester.split('\n').collect();
                assert!(lines.len() == 3 && lines[0].starts_with("Chrome (") && lines[1] == "ab.bin" && lines[2] == "640.0 KB", "{lines:?}");
                assert!(crate::bridge::input_held(), "the viewer's mouse does nothing now");
                assert!(!r.s.web.files.is_running());
                crate::approval::answer(q.id, true);
                assert!(answer(&mut r.ws).await.starts_with("go "));
                for (n, chunk) in bytes.chunks(PART).enumerate() {
                    say(&mut r.ws, part(chunk)).await;
                    let written = ((n + 1) * PART).min(bytes.len());
                    assert_eq!(answer(&mut r.ws).await, format!("ack  {written}"));
                    assert!(r.list().iter().all(|f| f != kept), "not before it is whole");
                }
                say(&mut r.ws, end(&bytes)).await;
                assert_eq!(answer(&mut r.ws).await, format!("done {kept} {}", bytes.len()));
                assert!(r.read(kept) == bytes);
            }
            assert_eq!(r.list(), ["ab (1).bin", "ab.bin"]);
            // An empty one, too.
            r.accepted("empty", 0).await;
            say(&mut r.ws, end(b"")).await;
            assert_eq!(answer(&mut r.ws).await, "done empty");
        }

        #[tokio::test]
        async fn what_is_not_as_it_was_said_is_not_kept() {
            let _serial = crate::approval::TEST_SERIAL.lock().await;
            let mut r = with(true).await;
            let big = vec![1u8; PART + 1];
            for (what, size, sent, said) in [
                ("another content", 3, vec![part(b"abc"), end(b"abd")], "broken"),
                ("too little", 4, vec![part(b"abc"), end(b"abc")], "broken"),
                ("too much", 2, vec![part(b"abc")], "broken"),
                ("more after the end", 6, vec![part(b"abc"), end(b"abc"), part(b"abc")], "broken"),
                ("nothing in it", 3, vec![part(b"")], "broken"),
                ("a part too big", big.len(), vec![part(&big)], "broken"),
                ("not base64", 3, vec![data("data", "***".into())], "broken"),
                ("cancelled", 3, vec![part(b"abc"), file("cancel", "", 0)], "cancelled"),
            ] {
                r.s.web.files.forget();
                r.accepted("a.txt", size).await;
                for m in sent {
                    say(&mut r.ws, m).await;
                }
                let mut last = answer(&mut r.ws).await;
                while last.starts_with("ack") {
                    last = answer(&mut r.ws).await;
                }
                assert_eq!(last, format!("failed {said}"), "{what}");
                r.none_left().await;
            }
            // Nothing more is taken of it.
            say(&mut r.ws, part(b"abc")).await;
            say(&mut r.ws, end(b"abc")).await;
            r.accepted("b.txt", 1).await;
        }

        #[tokio::test]
        async fn what_may_not_be_sent_is_not_asked_about() {
            let _serial = crate::approval::TEST_SERIAL.lock().await;
            let mut r = with(true).await;
            for (name, size, why) in [("..", 3, "name"), ("", 3, "name"), ("a", 50 * 1024 * 1024 + 1, "big"), ("a", u64::MAX, "big")] {
                say(&mut r.ws, file("offer", name, size)).await;
                assert_eq!(answer(&mut r.ws).await, format!("refused {why}"));
            }
            assert!(r.asked.lock().unwrap().is_empty());
            // One question at a time, one file at a time.
            say(&mut r.ws, file("offer", "a", 3)).await;
            assert_eq!(answer(&mut r.ws).await, "waiting ");
            say(&mut r.ws, file("offer", "b", 3)).await;
            assert_eq!(answer(&mut r.ws).await, "refused busy");
            let q = r.question().await;
            assert!(r.asked.lock().unwrap().is_empty());
            crate::approval::answer(q.id, true);
            assert!(answer(&mut r.ws).await.starts_with("go "));
            say(&mut r.ws, file("offer", "b", 3)).await;
            assert_eq!(answer(&mut r.ws).await, "refused busy");
            say(&mut r.ws, file("cancel", "", 0)).await;
            assert_eq!(answer(&mut r.ws).await, "failed cancelled");
            // Declined is declined for a while; so is going away before the answer.
            for cancel in [false, true] {
                r.s.web.files.forget();
                say(&mut r.ws, file("offer", "a", 3)).await;
                assert_eq!(answer(&mut r.ws).await, "waiting ");
                let q = r.question().await;
                if cancel {
                    say(&mut r.ws, file("cancel", "", 0)).await;
                } else {
                    crate::approval::answer(q.id, false);
                    assert_eq!(answer(&mut r.ws).await, "refused denied");
                }
                say(&mut r.ws, file("offer", "a", 3)).await;
                assert_eq!(answer(&mut r.ws).await, "refused denied");
            }
            // 20 in an hour.
            r.s.web.files.forget();
            for _ in 0..20 {
                r.accepted("e", 0).await;
                say(&mut r.ws, end(b"")).await;
                assert!(answer(&mut r.ws).await.starts_with("done "));
            }
            say(&mut r.ws, file("offer", "e", 0)).await;
            assert_eq!(answer(&mut r.ws).await, "refused many");
            // Nobody to ask.
            r.s.web.files.forget();
            crate::approval::detach();
            say(&mut r.ws, file("offer", "a", 3)).await;
            assert_eq!(answer(&mut r.ws).await, "refused unattended");
        }

        #[tokio::test]
        async fn only_the_connection_in_control_sends() {
            let _serial = crate::approval::TEST_SERIAL.lock().await;
            let mut r = with(true).await;
            r.accepted("a.txt", 6).await;
            say(&mut r.ws, part(b"abc")).await;
            assert_eq!(answer(&mut r.ws).await, "ack  3");
            // The same device's other window, and another device that may.
            let two = paired(&r.s.web.access).await;
            r.s.web.access.allow_files(&two.id, true).unwrap();
            let c2 = r.s.cookie(&two).await;
            for cookie in [r.cookie.clone(), c2] {
                let mut other = r.s.socket(&cookie).await;
                for m in [part(b"xyz"), end(b"abcxyz"), file("cancel", "", 0)] {
                    say(&mut other, m).await;
                }
                say(&mut other, file("offer", "b", 3)).await;
                assert_eq!(answer(&mut other).await, "refused busy");
            }
            say(&mut r.ws, part(b"def")).await;
            say(&mut r.ws, end(b"abcdef")).await;
            assert_eq!(answer(&mut r.ws).await, "ack  6");
            assert_eq!(answer(&mut r.ws).await, "done a.txt 6");
            assert_eq!(r.read("a.txt"), b"abcdef");
            // And the person here can see it came, from which device.
            r.s.web.access.log.written();
            let all = r.s.web.access.log.read(50);
            assert!(all.iter().any(|e| e.what == "file" && e.device == r.b.id && e.detail.starts_with("a.txt")), "{all:?}");
        }

        /// Many small parts are not "too much": what was let in is not counted.
        #[tokio::test]
        async fn a_file_is_not_too_many_messages() {
            let _serial = crate::approval::TEST_SERIAL.lock().await;
            let mut r = with(true).await;
            let n = MESSAGE_BURST as usize * 3;
            r.accepted("many", n).await;
            for _ in 0..n {
                say(&mut r.ws, part(b"x")).await;
            }
            say(&mut r.ws, end(&vec![b'x'; n])).await;
            let mut last = String::new();
            while !last.starts_with("done") && last != "gone" && last != "nothing" {
                last = answer(&mut r.ws).await;
            }
            assert_eq!(last, format!("done many {n}"));
        }

        /// One that says nothing more is let go by the connection's own clock.
        #[tokio::test]
        async fn quiet_is_found_by_itself() {
            let _serial = crate::approval::TEST_SERIAL.lock().await;
            let mut r = with(true).await;
            r.accepted("a", 6).await;
            r.s.web.files.quiet_for(Duration::from_secs(31));
            // (Within one ping of the connection.)
            for _ in 0..(PING.as_millis() / 100 + 20) {
                if !r.s.web.files.is_running() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            assert_eq!(answer(&mut r.ws).await, "failed quiet");
            r.none_left().await;
        }

        #[tokio::test]
        async fn it_ends_with_what_let_it_in() {
            let _serial = crate::approval::TEST_SERIAL.lock().await;
            use crate::web::control::{answer as ctl, Request as Ask};
            for how in ["disconnect", "revoke", "off", "look only", "gone", "end", "password", "logout", "quiet"] {
                let mut r = with(true).await;
                r.accepted("a.txt", 6).await;
                say(&mut r.ws, part(b"abc")).await;
                assert_eq!(answer(&mut r.ws).await, "ack  3");
                let web = r.s.web.clone();
                match how {
                    "disconnect" => drop(ctl(&web, Ask::Disconnect)),
                    "revoke" => web.access.revoke(&r.b.id).unwrap(),
                    "off" => drop(ctl(&web, Ask::FilesAllow { id: r.b.id.clone(), on: false })),
                    "look only" => web.access.look_only(&r.b.id).unwrap(),
                    "gone" => r.ws.close(None).await.unwrap(),
                    "end" => say(&mut r.ws, SignalingMessage::EndSession { target_id: "x".into() }).await,
                    "password" => web.access.set_password("another-long-password").unwrap(),
                    "logout" => web.access.logout(r.cookie.split_once('=').unwrap().1),
                    _ => {
                        web.files.quiet_for(Duration::from_secs(29));
                        web.files.look(&web);
                        assert!(web.files.is_running());
                        web.files.quiet_for(Duration::from_secs(30));
                        web.files.look(&web);
                    }
                }
                if how == "off" {
                    assert!(!web.files.is_running(), "at once");
                }
                r.none_left().await;
                let _ = r.ws.send(tokio_tungstenite::tungstenite::Message::Text(serde_json::to_string(&part(b"def")).unwrap().into())).await;
                let _ = r.ws.send(tokio_tungstenite::tungstenite::Message::Text(serde_json::to_string(&end(b"abcdef")).unwrap().into())).await;
                tokio::time::sleep(Duration::from_millis(50)).await;
                assert!(r.list().is_empty(), "{how}");
            }
        }

        /// Allowed until the very end: what was taken back while the last of it
        /// was on its way to the disk is not kept.
        #[tokio::test]
        async fn a_permission_taken_back_at_the_end_counts() {
            let _serial = crate::approval::TEST_SERIAL.lock().await;
            for who in ["offered", "sending"] {
                let mut r = with(true).await;
                if who == "offered" {
                    say(&mut r.ws, file("offer", "a", 3)).await;
                    assert_eq!(answer(&mut r.ws).await, "waiting ");
                    let q = r.question().await;
                    r.s.web.access.allow_files(&r.b.id, false).unwrap();
                    crate::approval::answer(q.id, true);
                    assert_eq!(answer(&mut r.ws).await, "refused busy");
                } else {
                    r.accepted("a", 3).await;
                    say(&mut r.ws, part(b"abc")).await;
                    assert_eq!(answer(&mut r.ws).await, "ack  3");
                    // (Without telling `files`: only what is sent next finds out.)
                    r.s.web.access.allow_files(&r.b.id, false).unwrap();
                    say(&mut r.ws, end(b"abc")).await;
                    assert_eq!(answer(&mut r.ws).await, "failed busy");
                }
                r.none_left().await;
            }
        }

        /// Each of what is asked for, on its own.
        #[tokio::test]
        async fn each_condition_counts() {
            let _serial = crate::approval::TEST_SERIAL.lock().await;
            let mut r = with(true).await;
            // Not in control: the same device's other window.
            let mut other = r.s.socket(&r.cookie).await;
            say(&mut other, file("offer", "a", 3)).await;
            assert_eq!(answer(&mut other).await, "refused busy");
            // A session that is over.
            let (tx, mut rx) = mpsc::unbounded_channel();
            let conn = r.s.web.controller.holder_conn();
            let device = r.b.id.clone();
            let token = r.cookie.split_once('=').unwrap().1.to_string();
            let mut from = crate::web::terminal::From { conn: &conn, device: &device, token: "x", ip: "127.0.0.1".parse().unwrap(), tx: &tx };
            r.s.web.files.from_browser(&r.s.web, &from, "offer", "a", "", 3);
            assert!(matches!(rx.try_recv(), Ok(SignalingMessage::File { action, status, .. }) if action == "refused" && status == "busy"));
            assert!(r.asked.lock().unwrap().is_empty());
            // No room.
            r.s.web.files.taken.store(u64::MAX / 2, std::sync::atomic::Ordering::SeqCst);
            say(&mut r.ws, file("offer", "a", 3)).await;
            assert_eq!(answer(&mut r.ws).await, "waiting ");
            crate::approval::answer(r.question().await.id, true);
            assert_eq!(answer(&mut r.ws).await, "refused full");
            r.s.web.files.taken.store(0, std::sync::atomic::Ordering::SeqCst);
            r.none_left().await;
            // Taken back while it is sent: the next part is not taken.
            r.accepted("a", 3).await;
            r.s.web.access.allow_files(&r.b.id, false).unwrap();
            say(&mut r.ws, part(b"abc")).await;
            assert_eq!(answer(&mut r.ws).await, "failed busy");
            r.none_left().await;
            r.s.web.access.allow_files(&r.b.id, true).unwrap();
            // Taken back when all of it is here, and before it has its name.
            r.accepted("a", 3).await;
            say(&mut r.ws, part(b"abc")).await;
            assert_eq!(answer(&mut r.ws).await, "ack  3");
            let gate = r.s.web.files.gate.clone();
            let held = gate.lock().unwrap_or_else(|p| p.into_inner());
            from.token = &token;
            let hash = crate::pairing::to_hex(ring::digest::digest(&ring::digest::SHA256, b"abc").as_ref());
            r.s.web.files.from_browser(&r.s.web, &from, "end", "", &hash, 0);
            std::thread::sleep(Duration::from_millis(100));
            r.s.web.access.allow_files(&r.b.id, false).unwrap();
            drop(held);
            assert_eq!(answer(&mut r.ws).await, "failed busy");
            r.none_left().await;
            r.s.web.access.allow_files(&r.b.id, true).unwrap();
            // A connection that only looks, whatever its device may.
            r.s.web.controller.looks(&conn);
            say(&mut r.ws, file("offer", "a", 3)).await;
            assert_eq!(answer(&mut r.ws).await, "refused busy");
        }

        /// Faster than it is written is not taken.
        #[tokio::test]
        async fn only_so_much_is_under_way() {
            let _serial = crate::approval::TEST_SERIAL.lock().await;
            let mut r = with(true).await;
            r.accepted("a", PART * 400).await;
            let from = crate::web::terminal::From { conn: &r.s.web.controller.holder_conn(), device: &r.b.id, token: r.cookie.split_once('=').unwrap().1, ip: "127.0.0.1".parse().unwrap(), tx: &mpsc::unbounded_channel().0 };
            let chunk = base64::engine::general_purpose::STANDARD.encode(vec![0u8; PART]);
            r.s.web.files.stall();
            let mut taken = 0;
            while matches!(r.s.web.files.from_browser(&r.s.web, &from, "data", "", &chunk, 0), crate::web::files::Next::Done(true)) {
                taken += 1;
                assert!(taken <= 16);
            }
            assert_eq!(taken, 16);
            r.none_left().await;
        }

        /// A folder that is not this user's alone.
        #[tokio::test]
        async fn nowhere_else() {
            let _serial = crate::approval::TEST_SERIAL.lock().await;
            let mut r = with(true).await;
            let elsewhere = r.home.join("elsewhere");
            std::fs::create_dir_all(&elsewhere).unwrap();
            std::os::unix::fs::symlink(&elsewhere, r.home.join("Downloads")).unwrap();
            say(&mut r.ws, file("offer", "a", 3)).await;
            assert_eq!(answer(&mut r.ws).await, "waiting ");
            crate::approval::answer(r.question().await.id, true);
            assert_eq!(answer(&mut r.ws).await, "refused folder");
            assert!(std::fs::read_dir(&elsewhere).unwrap().next().is_none() && !r.s.web.files.is_running());
        }
    }

    /// Another computer is woken by a device that may control, where it is
    /// turned on, and by nobody else. No control is taken for it.
    #[tokio::test]
    #[cfg(target_os = "linux")]
    async fn another_computer_is_woken() {
        let s = site().await;
        *s.web.wol.cards.lock().unwrap() = vec![super::super::wol::tests::card("192.168.1.20", "255.255.255.0")];
        let b = paired(&s.web.access).await;
        let cookie = s.cookie(&b).await;
        let mut ws = s.socket(&cookie).await;
        let mac = || vec!["02:aa:00:00:00:01".to_string()];
        async fn ask(ws: &mut tokio_tungstenite::WebSocketStream<Tls>, macs: Vec<String>) -> String {
            say(ws, SignalingMessage::WakeOther { target_id: "x".into(), macs }).await;
            let Some(SignalingMessage::WokeOther { status, .. }) = told(ws).await else { panic!() };
            status
        }
        assert_eq!(s.web.about(&b.id)["wakes_others"], false);
        assert_eq!(ask(&mut ws, mac()).await, "off");
        s.web.wol.on.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!((&s.web.about(&b.id)["wakes_others"], &s.web.about(&b.id)["macs"][0]), (&json!(true), &json!("02:00:00:00:00:01")));
        assert_eq!(ask(&mut ws, vec!["192.168.1.1".into()]).await, "bad");
        assert!(s.web.wol.sent.lock().unwrap().is_empty() && s.web.notices.waiting(Instant::now()).is_empty());
        assert_eq!(ask(&mut ws, mac()).await, "sent");
        assert_eq!(s.web.wol.sent.lock().unwrap()[0].1.to_string(), "192.168.1.255");
        s.web.wol.forget_others();
        assert_eq!(ask(&mut ws, mac()).await, "slow", "the same device");
        assert_eq!(s.web.wol.sent.lock().unwrap().len(), 1);
        // The person here is told.
        let told_here = s.web.notices.waiting(Instant::now());
        assert!(told_here.len() == 1 && told_here[0].woke_other && !told_here[0].watches);
        assert!(s.web.controller.holder().is_none());
        // Each on its own: a session that is over, a device that may only look.
        let (token, conn) = (cookie.split_once('=').unwrap().1.to_string(), s.web.controller.lock().open.keys().next().unwrap().clone());
        let hub = Hub::new();
        let (running, inbound) = (tokio::sync::watch::channel(()).1, mpsc::unbounded_channel().0);
        let shared = Shared { web: s.web.clone(), hub, inbound, running };
        let (tx, mut rx) = mpsc::unbounded_channel();
        let peer: IpAddr = "192.168.1.20".parse().unwrap();
        let mut straight = |token: &str, device: &str, later: u64| {
            wake_other(&shared, &Who { conn: &conn, device, token, peer }, &tx, &mac(), Instant::now() + Duration::from_secs(later));
            rx.try_recv().ok()
        };
        let refused = |m: Option<SignalingMessage>| matches!(m, Some(SignalingMessage::WokeOther { status, .. }) if status == "refused");
        assert!(refused(straight("x", &b.id, 10)) && refused(straight(&token, "nobody", 10)));
        assert!(straight(&token, &b.id, 20).is_none(), "taken: it answers when it was sent");
        tokio::time::sleep(Duration::from_millis(100)).await;
        s.web.wol.sent.lock().unwrap().truncate(1);
        // Who may only look: not, and is not told the cards.
        s.web.access.look_only(&b.id).unwrap();
        let cookie = s.cookie(&b).await;
        let mut ws = s.socket(&cookie).await;
        assert_eq!(ask(&mut ws, mac()).await, "refused");
        let about = s.web.about(&b.id);
        assert!(about.get("macs").is_none() && about.get("wakes_others").is_none());
        assert_eq!(s.web.wol.sent.lock().unwrap().len(), 1);
        // Nor a connection that only looks, whatever its device is.
        let c = paired(&s.web.access).await;
        let cookie = s.cookie(&c).await;
        let mut ws = s.socket(&cookie).await;
        say(&mut ws, SignalingMessage::GetCapabilities { target_id: "x".into() }).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let conns: Vec<String> = s.web.controller.lock().open.keys().cloned().collect();
        conns.iter().for_each(|conn| s.web.controller.looks(conn));
        assert_eq!(ask(&mut ws, mac()).await, "refused");
        assert_eq!(s.web.wol.sent.lock().unwrap().len(), 1);
    }

    /// Who was in control, and for how long: however it ended.
    #[tokio::test]
    async fn control_is_in_the_log_until_it_ends() {
        let dir = std::env::temp_dir().join(format!("pholink-control-{}", crate::pairing::to_hex(&crate::pairing::random_bytes(6))));
        std::fs::create_dir(&dir).unwrap();
        let log = super::super::log::Log::open(Some(&dir));
        let whats = || {
            log.written();
            log.read(50).into_iter().rev().map(|e| format!("{} {}", e.what, e.device)).collect::<Vec<_>>()
        };
        let begin = |device: &'static str| { let log = log.clone(); move || { log.forget_often(); log.begin("control", device, "Chrome", "192.168.1.20") } };
        let (tx, _rx) = mpsc::unbounded_channel();
        let c = Controller::default();
        let from: IpAddr = "192.168.1.20".parse().unwrap();
        for (conn, device) in [("web-1", "a"), ("web-2", "a"), ("web-3", "b")] {
            assert!(c.enter(conn, device, from));
        }
        c.claim("a", "web-1", &tx, None).unwrap();
        c.logged("web-1", begin("a"));
        // New settings over the same connection are the same control.
        c.claim("a", "web-1", &tx, None).unwrap();
        c.logged("web-1", begin("a"));
        assert_eq!(whats(), ["control a"]);
        // Taken over, left, and lost before it was written down.
        c.claim("b", "web-3", &tx, Some("web-1")).unwrap();
        c.logged("web-3", begin("b"));
        assert_eq!(whats()[1..], ["control_end a", "control b"]);
        c.leave("web-3");
        assert_eq!(whats()[3..], ["control_end b"]);
        c.logged("web-2", begin("a"));
        assert_eq!(whats()[4..], ["control a", "control_end a"]);
        c.claim("a", "web-2", &tx, None).unwrap();
        c.logged("web-2", begin("a"));
        c.release("web-2");
        assert_eq!(whats()[6..], ["control a", "control_end a"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn waking_is_use_of_the_session_and_being_refused_is_not() {
        let _serial = crate::approval::TEST_SERIAL.lock().await;
        while crate::bridge::input_held() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let s = site().await;
        let b = paired(&s.web.access).await;
        let (refused, token) = (s.cookie(&b).await, s.cookie(&b).await);
        let (refused, token) = (refused.split_once('=').unwrap().1, token.split_once('=').unwrap().1);
        let a = &s.web.access;
        let ip: IpAddr = "10.0.0.1".parse().unwrap();
        let (inbound, _rx) = mpsc::unbounded_channel();
        let (_running, running) = tokio::sync::watch::channel(());
        let shared = Shared { web: s.web.clone(), hub: Hub::new(), inbound, running };
        let (tx, mut rx) = mpsc::unbounded_channel();
        assert!(s.web.controller.enter("web-1", &b.id, ip) && s.web.controller.enter("web-2", &b.id, ip));
        let late = Instant::now() + Duration::from_secs(20 * 60);
        // (Later than a session lives that nobody uses.)
        let end = Instant::now() + Duration::from_secs(31 * 60);
        let who = |token| Who { conn: "web-1", device: &b.id, token, peer: ip };
        s.web.controller.claim(&b.id, "web-2", &tx, None).unwrap();
        wake(&shared, &who(refused), &tx, late);
        assert!(matches!(rx.recv().await, Some(SignalingMessage::Woken { ok: false, .. })));
        assert!(a.peek(refused, end).is_none(), "refused: not in use");
        s.web.controller.release("web-2");
        wake(&shared, &who(token), &tx, late);
        assert!(matches!(rx.recv().await, Some(SignalingMessage::Woken { ok: true, .. })));
        assert!(a.peek(token, end).is_none(), "not while nobody is in control: it only looks in");
        s.web.controller.claim(&b.id, "web-1", &tx, None).unwrap();
        // (That look ended it: another session.)
        let token = s.cookie(&b).await;
        let token = token.split_once('=').unwrap().1;
        let late = Instant::now() + Duration::from_secs(25 * 60);
        wake(&shared, &who(token), &tx, late);
        assert!(matches!(rx.recv().await, Some(SignalingMessage::Woken { ok: true, .. })));
        assert!(a.peek(token, end).is_some(), "in use");
        // Without a session it does nothing.
        a.logout(token);
        wake(&shared, &who(token), &tx, late + Duration::from_secs(5));
        assert!(matches!(rx.recv().await, Some(SignalingMessage::Woken { ok: false, .. })));
        // Allowed when it was asked, and not any more when it is done.
        let (told, hears) = std::sync::mpsc::channel();
        crate::wake::start(|| false, move |ok| told.send(ok).unwrap());
        assert_eq!(hears.recv_timeout(Duration::from_secs(5)), Ok(false));
    }

    /// One host of a /64 holds what it can: its neighbours still get in, as
    /// often as they come, and nobody who is signed in makes room.
    #[test]
    fn audit_neighbour_v6() {
        let open = Arc::new(Open::default());
        let ip = |n: usize| -> IpAddr { format!("fe80::{n:x}").parse().unwrap() };
        let signed = Slot::take(&open, ip(2)).unwrap();
        assert!(signed.known.signed_in());
        let elsewhere = Slot::take(&open, "fd00::1".parse().unwrap()).unwrap();
        let mut held: Vec<_> = (1..MAX_PER_ADDRESS).map(|_| Slot::take(&open, ip(1)).unwrap()).collect();
        let there = |s: &Slot| open.0.lock().unwrap().list.contains_key(&s.id);
        let neighbour = Slot::take(&open, ip(3)).expect("one neighbour keeps another out");
        assert!(there(&neighbour) && there(&signed) && there(&elsewhere) && !there(&held[0]) && there(&held[1]));
        // The one that made room is counted off once.
        drop(held.remove(0));
        assert_eq!(open.0.lock().unwrap().per_address[&share(ip(1))], MAX_PER_ADDRESS);
        for s in held.iter().chain([&neighbour]) {
            assert!(s.known.signed_in());
        }
        assert!(Slot::take(&open, ip(3)).is_none(), "all of them signed in");
        drop((held, neighbour, signed, elsewhere));
        let o = open.0.lock().unwrap();
        assert!(o.list.is_empty() && o.per_address.is_empty());
    }

    /// A browser with the six connections browsers open, and somebody of the
    /// same /64 who opens without end: from one address, from many.
    #[test]
    fn audit_a_browser_beside_a_neighbour_that_opens_many() {
        let ip = |n: usize| -> IpAddr { format!("fe80::{n:x}").parse().unwrap() };
        let six = |open: &Arc<Open>| (0..6).map(|_| Slot::take(open, ip(0xb)).unwrap()).collect::<Vec<_>>();
        for browser_first in [true, false] {
            let open = Arc::new(Open::default());
            let there = |s: &Slot| open.0.lock().unwrap().list.contains_key(&s.id);
            let before: Vec<_> = (0..MAX_PER_ADDRESS * !browser_first as usize).map(|_| Slot::take(&open, ip(1)).unwrap()).collect();
            let browser = six(&open);
            let many: Vec<_> = (0..MAX_PER_ADDRESS * 3).map(|_| Slot::take(&open, ip(1)).unwrap()).collect();
            assert!(browser.iter().all(there), "pushed out by one address's many");
            assert_eq!(many.iter().filter(|s| there(s)).count(), MAX_PER_ADDRESS - 6);
            assert!(there(&many[many.len() - 1]) && !before.iter().any(there), "its own oldest go");
        }
        // Many addresses, one each: the browser's six are not "most", the
        // oldest go, and those are not the ones that just came.
        let open = Arc::new(Open::default());
        let there = |s: &Slot| open.0.lock().unwrap().list.contains_key(&s.id);
        let one_each = |from: usize, n: usize| (from..from + n).map(|n| Slot::take(&open, ip(0x100 + n)).unwrap()).collect::<Vec<_>>();
        let old = one_each(0, MAX_PER_ADDRESS);
        let browser = six(&open);
        assert!(browser.iter().all(there) && !old[..6].iter().any(there) && old[6..].iter().all(there));
        let _more = one_each(1000, MAX_PER_ADDRESS - 6);
        assert!(browser.iter().all(there), "steered onto the browser");
        assert!(!old.iter().any(there));
        // Eight is what a browser may have; more than that is not.
        let open = Arc::new(Open::default());
        let there = |s: &Slot| open.0.lock().unwrap().list.contains_key(&s.id);
        let old = Slot::take(&open, ip(0x100)).unwrap();
        let eight: Vec<_> = (0..BROWSER_OPENS).map(|_| Slot::take(&open, ip(0xb)).unwrap()).collect();
        let _rest: Vec<_> = (0..MAX_PER_ADDRESS - BROWSER_OPENS).map(|n| Slot::take(&open, ip(0x200 + n)).unwrap()).collect();
        assert!(!there(&old) && eight.iter().all(there));
        // All places taken: the oldest of all, whoever has many.
        let open = Arc::new(Open::default());
        let first = Slot::take(&open, "10.1.1.1".parse().unwrap()).unwrap();
        let _rest: Vec<_> = (1..=MAX_CONNECTIONS).map(|n| Slot::take(&open, IpAddr::from([10, 2, (n / 20) as u8, 1])).unwrap()).collect();
        assert!(!open.0.lock().unwrap().list.contains_key(&first.id));
    }

    /// Told to make room and signing in at the same time: one of the two
    /// happens, never both.
    #[test]
    fn audit_who_made_room_does_not_sign_in() {
        let open = Arc::new(Open::default());
        let ip: IpAddr = "10.1.1.1".parse().unwrap();
        let first = Slot::take(&open, ip).unwrap();
        let mut held: Vec<_> = (0..MAX_PER_ADDRESS).map(|_| Slot::take(&open, ip).unwrap()).collect();
        assert!(!first.known.signed_in() && !first.known.is_signed_in(), "its place is somebody else's");
        for _ in 0..500 {
            let oldest = held.remove(0);
            let newcomer = std::thread::scope(|s| {
                let comes = s.spawn(|| Slot::take(&open, ip).unwrap());
                let stays = oldest.known.signed_in();
                let newcomer = comes.join().unwrap();
                assert_eq!(stays, open.0.lock().unwrap().list.contains_key(&oldest.id));
                newcomer
            });
            held.push(newcomer);
            // (As many as before again.)
            let now = open.0.lock().unwrap().per_address[&ip];
            drop(oldest);
            if now > open.0.lock().unwrap().per_address[&ip] {
                held.push(Slot::take(&open, ip).unwrap());
            }
        }
    }

    /// The upgrade may come after it was told: the socket ends all the same,
    /// and is nobody's session. And told while it is a socket, it ends too.
    #[tokio::test]
    async fn audit_a_socket_told_to_make_room_ends() {
        let open = Arc::new(Open::default());
        let mut s = site_in(open.clone()).await;
        let b = paired(&s.web.access).await;
        let cookie = s.cookie(&b).await;
        for told_before in [true, false] {
            while !open.held().is_empty() {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            let mut tls = s.tls().await;
            tls.write_all(s.upgrade(&cookie, &format!("Origin: {}\r\n", s.origin())).as_bytes()[..10].as_ref()).await.unwrap();
            while open.held().is_empty() {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            let known = open.held()[0].clone();
            if told_before {
                open.0.lock().unwrap().gone(known.id);
            }
            tls.write_all(s.upgrade(&cookie, &format!("Origin: {}\r\n", s.origin())).as_bytes()[10..].as_ref()).await.unwrap();
            if !told_before {
                while !s.web.controller.connected(&b.id) {
                    tokio::time::sleep(Duration::from_millis(2)).await;
                }
                known.out.notify_one();
            }
            let mut rest = Vec::new();
            let ended = tokio::time::timeout(Duration::from_secs(3), tls.read_to_end(&mut rest)).await;
            assert!(ended.is_ok() && rest.starts_with(b"HTTP/1.1 101"), "{told_before}: {}", String::from_utf8_lossy(&rest));
            assert!(!s.web.controller.connected(&b.id));
            assert!(hears(&mut s.inbound).await.is_none(), "what was no session has no end");
        }
    }

    /// Only the first connection is a real one: making one more may take as
    /// long as a firewall of this computer likes to think about it (one here
    /// took up to five seconds for each), which is not what is looked at.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_connection_told_to_make_room_closes() {
        let (open, s) = (Arc::new(Open::default()), site().await);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let tls = crate::tls::make_tls_server().unwrap();
        let (inbound, _rx) = mpsc::unbounded_channel();
        let _task = tokio::spawn(serve_in(open.clone(), listener, tls.acceptor, s.web.clone(), Hub::new(), inbound));
        let mut first = TcpStream::connect(addr).await.unwrap();
        while open.held().is_empty() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let start = Instant::now();
        let others: Vec<_> = (0..MAX_CONNECTIONS).map(|n| admit(&open, IpAddr::from([10, 1, 0, n as u8])).unwrap()).collect();
        assert_eq!(others.len(), MAX_CONNECTIONS);
        let mut b = [0u8; 1];
        assert!(matches!(tokio::time::timeout(Duration::from_secs(2), first.read(&mut b)).await, Ok(Ok(0)) | Ok(Err(_))));
        assert!(start.elapsed() < HANDSHAKE_TIMEOUT - Duration::from_millis(500), "told, not timed out: {:?}", start.elapsed());
    }

    #[tokio::test]
    async fn a_browser_names_so_many_candidates_and_no_more() {
        let mut s = site().await;
        let b = paired(&s.web.access).await;
        let cookie = s.cookie(&b).await;
        let mut ws = s.socket(&cookie).await;
        say(&mut ws, request_session()).await;
        assert!(hears(&mut s.inbound).await.is_some());
        for n in 0..MAX_CANDIDATES + 20 {
            let line = format!("candidate:1 1 udp 1 x.local {} typ host", 1000 + n);
            say(&mut ws, SignalingMessage::IceCandidate { target_id: "x".into(), candidate: common::RtcIceCandidate { candidate: line, sdp_mid: None, sdp_mline_index: None, username_fragment: None } }).await;
        }
        let mut passed = 0;
        while hears(&mut s.inbound).await.is_some() {
            passed += 1;
        }
        assert_eq!(passed, MAX_CANDIDATES);
    }

    #[test]
    fn the_listener_takes_nobody_from_outside() {
        let open = Arc::new(Open::default());
        for no in ["8.8.8.8", "::ffff:8.8.8.8", "2001:4860::1", "172.32.0.1"] {
            assert!(admit(&open, no.parse().unwrap()).is_none(), "{no}");
        }
        assert!(admit(&open, "192.168.1.20".parse().unwrap()).is_some());
    }

    /// Another device comes in over a running session only by a yes here.
    #[tokio::test]
    async fn a_second_device_takes_over_only_when_the_person_here_says_so() {
        let _serial = crate::approval::TEST_SERIAL.lock().await;
        for yes in [false, true] {
            crate::approval::detach();
            let mut s = site().await;
            let (one, two) = (paired(&s.web.access).await, paired(&s.web.access).await);
            let (c1, c2) = (s.cookie(&one).await, s.cookie(&two).await);
            let mut first = s.socket(&c1).await;
            say(&mut first, request_session()).await;
            assert!(hears(&mut s.inbound).await.is_some());
            let asked = Arc::new(Mutex::new(Vec::new()));
            let a = asked.clone();
            crate::approval::attach(move |e| a.lock().unwrap().push(e));
            let mut other = s.socket(&c2).await;
            say(&mut other, request_session()).await;
            let question = loop {
                if let Some(crate::approval::Event::Ask(q)) = asked.lock().unwrap().first() {
                    break q.clone();
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            };
            assert!(question.requester.contains("127.0.0.1"), "{}", question.requester);
            assert!(hears(&mut s.inbound).await.is_none(), "nothing before the answer");
            crate::approval::answer(question.id, yes);
            if yes {
                assert!(matches!(hears(&mut s.inbound).await, Some(SignalingMessage::EndSession { .. })));
                assert!(matches!(hears(&mut s.inbound).await, Some(SignalingMessage::RequestSession { .. })));
                assert_eq!(s.web.controller.device().as_deref(), Some(two.id.as_str()));
            } else {
                assert!(hears(&mut s.inbound).await.is_none());
                assert_eq!(s.web.controller.device().as_deref(), Some(one.id.as_str()));
            }
            crate::approval::detach();
        }
    }

    /// Revoked while the question is up: the question goes, nothing is let in.
    #[tokio::test]
    async fn a_question_goes_with_the_device_that_asked() {
        let _serial = crate::approval::TEST_SERIAL.lock().await;
        crate::approval::detach();
        let mut s = site().await;
        let (one, two) = (paired(&s.web.access).await, paired(&s.web.access).await);
        let (c1, c2) = (s.cookie(&one).await, s.cookie(&two).await);
        let mut first = s.socket(&c1).await;
        say(&mut first, request_session()).await;
        assert!(hears(&mut s.inbound).await.is_some());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let a = asked.clone();
        crate::approval::attach(move |e| a.lock().unwrap().push(e));
        let mut other = s.socket(&c2).await;
        say(&mut other, request_session()).await;
        while asked.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        s.web.access.revoke(&two.id).unwrap();
        assert!(closed(&mut other).await);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(matches!(asked.lock().unwrap().last(), Some(crate::approval::Event::Cancel(_))));
        assert_eq!(s.web.controller.device().as_deref(), Some(one.id.as_str()));
        crate::approval::detach();
    }

    #[test]
    fn a_device_cannot_ask_without_end() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let c = Controller::default();
        c.enter("a", "one", IpAddr::from([10, 0, 0, 1]));
        c.claim("one", "a", &tx, None).unwrap();
        for conn in ["b1", "b2"] {
            assert!(c.enter(conn, "two", IpAddr::from([10, 0, 0, 1])));
        }
        c.enter("c", "three", IpAddr::from([10, 0, 0, 1]));
        let now = Instant::now();
        assert_eq!(c.may_ask("b1", "two", now).as_deref(), Some("a"));
        // One question at a time, whoever asks.
        assert!(c.may_ask("b2", "two", now).is_none() && c.may_ask("c", "three", now).is_none());
        // Leaving takes the question down, and is no way to the next one.
        c.leave("b1");
        assert!(c.may_ask("b2", "two", Instant::now()).is_none());
        assert!(c.may_ask("c", "three", now).is_some());
        c.asked("c", true);
        let later = Instant::now() + ASK_AGAIN;
        assert!(c.may_ask("b2", "two", later).is_some());
        c.asked("b2", false);
        assert!(c.may_ask("b2", "two", later).is_none(), "longer each time");
        assert!(c.may_ask("b2", "two", later + ASK_AGAIN + Duration::from_secs(1)).is_some());
    }

    /// A yes is about the one in control when it was asked.
    #[test]
    fn a_yes_does_not_carry_over_to_another_holder() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let c = Controller::default();
        c.claim("one", "a", &tx, None).unwrap();
        c.release("a");
        c.claim("three", "c", &tx, None).unwrap();
        assert!(c.claim("two", "b", &tx, Some("a")).is_err());
        assert!(c.claim("two", "b", &tx, Some("c")).is_ok());
    }

    #[test]
    fn a_stream_belongs_to_the_connection_that_asked_for_it() {
        use std::sync::atomic::{AtomicU32, Ordering};
        let (tx, _rx) = mpsc::unbounded_channel();
        let c = Controller::default();
        let closed = Arc::new(AtomicU32::new(0));
        let close = || -> Box<dyn FnOnce() + Send> {
            let closed = closed.clone();
            Box::new(move || {
                closed.fetch_add(1, Ordering::SeqCst);
            })
        };
        c.claim("d", "old", &tx, None).unwrap();
        c.claim("d", "new", &tx, None).unwrap();
        // The older window's, finished after the newer one took over.
        assert!(!c.attach("old", close()));
        assert_eq!(closed.load(Ordering::SeqCst), 1);
        assert!(c.attach("new", close()));
        c.release("old");
        assert_eq!(closed.load(Ordering::SeqCst), 1);
        c.release("new");
        assert_eq!(closed.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn an_ipv6_host_has_one_share() {
        assert_eq!(share("fd00::1".parse().unwrap()), share("fd00::ffff:1".parse().unwrap()));
        assert_ne!(share("fd00::1".parse().unwrap()), share("fd00:0:0:1::1".parse().unwrap()));
        assert_eq!(share("::ffff:10.0.0.1".parse().unwrap()), "10.0.0.1".parse::<IpAddr>().unwrap());
    }

    #[tokio::test]
    async fn a_browser_that_floods_or_sends_too_much_is_cut_off() {
        let s = site().await;
        let b = paired(&s.web.access).await;
        let cookie = s.cookie(&b).await;
        let mut ws = s.socket(&cookie).await;
        for _ in 0..(MESSAGE_BURST as usize + 100) {
            if ws.send(tokio_tungstenite::tungstenite::Message::Text("{}".into())).await.is_err() {
                break;
            }
        }
        assert!(closed(&mut ws).await);
        let mut ws = s.socket(&cookie).await;
        let _ = ws.send(tokio_tungstenite::tungstenite::Message::Text("x".repeat(MAX_MESSAGE + 1).into())).await;
        assert!(closed(&mut ws).await);
    }

    // ---- The terminal ----

    #[cfg(target_os = "linux")]
    mod terminal {
        use super::*;
        use crate::web::access::Allowed;
        use crate::web::control::{answer, Request as Ask};
        use base64::Engine;

        type Ws = tokio_tungstenite::WebSocketStream<Tls>;
        const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

        fn term(action: &str, data: &str) -> SignalingMessage {
            SignalingMessage::Terminal { target_id: "x".into(), action: action.into(), status: String::new(), data: B64.encode(data), n: 0, cols: 80, rows: 24 }
        }

        /// The next message of the terminal: action, status, data.
        async fn next(ws: &mut Ws) -> Option<(String, String, String)> {
            tokio::time::timeout(Duration::from_secs(5), async {
                while let Some(Ok(m)) = ws.next().await {
                    let Ok(text) = m.to_text() else { continue };
                    if let Ok(SignalingMessage::Terminal { action, status, data, .. }) = serde_json::from_str(text) {
                        return Some((action, status, String::from_utf8_lossy(&B64.decode(data).unwrap()).into_owned()));
                    }
                }
                None
            })
            .await
            .ok()
            .flatten()
        }

        async fn status(ws: &mut Ws) -> String {
            let (action, status, _) = next(ws).await.expect("an answer");
            format!("{action} {status}")
        }

        /// The shell's answer: what is between two marks it makes.
        async fn run(ws: &mut Ws, command: &str) -> String {
            say(ws, term("input", &format!("echo \"<<\"\"<$({command})>\"\">>\"\n"))).await;
            let mut seen = String::new();
            loop {
                let (action, _, data) = next(ws).await.unwrap_or_else(|| panic!("no answer: {seen}"));
                assert_eq!(action, "output");
                seen += &data;
                if let Some(out) = seen.split("<<<").nth(1).and_then(|r| r.split_once(">>>")) {
                    return out.0.to_string();
                }
            }
        }

        fn alive(pid: &str) -> bool {
            std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "))
        }

        async fn gone(pid: &str) -> bool {
            for _ in 0..100 {
                if !alive(pid) {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            false
        }

        struct Run {
            s: Site,
            b: Browser,
            cookie: String,
            ws: Ws,
            watch: tokio::task::JoinHandle<()>,
        }

        impl Drop for Run {
            fn drop(&mut self) {
                self.watch.abort();
                self.s.web.terminal.close_now();
            }
        }

        /// A device in control that may (or may not) have a terminal.
        async fn with(allowed: Allowed) -> Run {
            let s = site().await;
            let b = paired(&s.web.access).await;
            s.web.access.allow_terminal(&b.id, allowed).unwrap();
            let cookie = s.cookie(&b).await;
            let mut ws = s.socket(&cookie).await;
            say(&mut ws, request_session()).await;
            let watch = tokio::spawn(crate::web::terminal::watch(s.web.clone()));
            while s.web.controller.device().is_none() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            Run { s, b, cookie, ws, watch }
        }

        async fn opened(r: &mut Run) -> String {
            say(&mut r.ws, term("open", "")).await;
            assert_eq!(status(&mut r.ws).await, "opened new");
            run(&mut r.ws, "echo $$").await
        }

        #[tokio::test]
        async fn none_unless_it_was_allowed_here() {
            let mut r = with(Allowed::Off).await;
            assert_eq!(paired(&r.s.web.access).await.id.is_empty(), false);
            assert!(r.s.web.access.devices().iter().all(|d| d.terminal == Allowed::Off), "a new device has none");
            say(&mut r.ws, term("open", "")).await;
            assert_eq!(status(&mut r.ws).await, "refused off");
            say(&mut r.ws, term("input", "touch /tmp/no\n")).await;
            assert!(!r.s.web.terminal.is_open());
            assert!(r.s.get("/api/session", &format!("Cookie: {}\r\n", r.cookie)).await.1.contains(r#""terminal":"off""#));
            // Nor does one in control get it allowed.
            for mode in [Allowed::Ask, Allowed::Always] {
                assert!(answer(&r.s.web, Ask::TerminalAllow { id: r.b.id.clone(), mode })["error"].is_string());
            }
            assert!(answer(&r.s.web, Ask::PasskeyAllow { id: r.b.id.clone(), on: true })["error"].is_string());
            assert_eq!(r.s.web.access.passkey(&r.b.id, unix_now()), "off");
            assert_eq!(r.s.web.access.terminal_allowed(&r.b.id), Allowed::Off);
        }

        #[tokio::test]
        async fn only_the_connection_in_control_has_it() {
            let mut r = with(Allowed::Always).await;
            let pid = opened(&mut r).await;
            assert!(alive(&pid));
            assert_eq!(run(&mut r.ws, "stty size").await, "24 80");
            // The same device's other window, and another device.
            let two = paired(&r.s.web.access).await;
            r.s.web.access.allow_terminal(&two.id, Allowed::Always).unwrap();
            let c2 = r.s.cookie(&two).await;
            for (cookie, close) in [(r.cookie.clone(), "input"), (c2, "close")] {
                let mut other = r.s.socket(&cookie).await;
                for (action, data) in [("open", ""), ("input", "kill $$\n"), (close, "")] {
                    say(&mut other, term(action, data)).await;
                    assert_eq!(status(&mut other).await, "refused busy");
                }
            }
            assert_eq!(run(&mut r.ws, "echo $$").await, pid);
            let shown = answer(&r.s.web, Ask::TerminalScreen);
            assert!(shown["open"] == true && shown["text"].as_str().unwrap().contains(&pid));
            let status = answer(&r.s.web, Ask::Status);
            assert!(status["terminal"]["attached"] == true && status["terminal"]["name"] == "Chrome", "{status}");
            assert!(status["notices"].as_array().unwrap().iter().any(|n| n["terminal"] == true));
        }

        /// A terminal that waits for its device is not ended by one that only looks.
        #[tokio::test]
        async fn who_only_looks_does_not_end_it() {
            let mut r = with(Allowed::Always).await;
            let pid = opened(&mut r).await;
            let two = paired(&r.s.web.access).await;
            r.s.web.access.look_only(&two.id).unwrap();
            r.ws.close(None).await.unwrap();
            while r.s.web.controller.device().is_some() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            let c2 = r.s.cookie(&two).await;
            let mut other = r.s.socket(&c2).await;
            say(&mut other, request_session()).await;
            while r.s.web.controller.device().as_deref() != Some(two.id.as_str()) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert!(r.s.web.controller.acting().is_none());
            say(&mut other, term("close", "")).await;
            // (Longer than the watch looks.)
            tokio::time::sleep(Duration::from_millis(2500)).await;
            assert!(alive(&pid) && r.s.web.terminal.is_open());
            // It is there again for its device, which takes over without a question.
            let mut back = r.s.socket(&r.cookie).await;
            say(&mut back, request_session()).await;
            say(&mut back, term("open", "")).await;
            assert_eq!(status(&mut back).await, "opened resumed");
        }

        #[tokio::test]
        async fn it_ends_with_what_let_it_in() {
            for how in ["disconnect", "revoke", "password", "off", "close here", "close", "logout", "disconnect while away", "closed without control", "taken over"] {
                let mut r = with(Allowed::Always).await;
                let pid = opened(&mut r).await;
                let web = r.s.web.clone();
                match how {
                    "disconnect" => drop(answer(&web, Ask::Disconnect)),
                    "revoke" => web.access.revoke(&r.b.id).unwrap(),
                    "password" => web.access.set_password("another-long-password").unwrap(),
                    "off" => drop(answer(&web, Ask::TerminalAllow { id: r.b.id.clone(), mode: Allowed::Off })),
                    "close here" => drop(answer(&web, Ask::TerminalClose)),
                    "close" => say(&mut r.ws, term("close", "")).await,
                    "logout" => web.access.logout(r.cookie.split_once('=').unwrap().1),
                    "closed without control" => {
                        r.ws.close(None).await.unwrap();
                        while web.controller.device().is_some() {
                            tokio::time::sleep(Duration::from_millis(5)).await;
                        }
                        let mut other = r.s.socket(&r.cookie).await;
                        say(&mut other, term("close", "")).await;
                        assert!(gone(&pid).await && web.controller.device().is_none(), "{how}");
                    }
                    "disconnect while away" => {
                        r.ws.close(None).await.unwrap();
                        while web.controller.device().is_some() {
                            tokio::time::sleep(Duration::from_millis(5)).await;
                        }
                        assert!(alive(&pid));
                        let token = r.cookie.split_once('=').unwrap().1;
                        assert!(web.access.peek(token, Instant::now()).is_some());
                        drop(answer(&web, Ask::Disconnect));
                        assert!(web.access.peek(token, Instant::now()).is_none(), "it has to sign in again");
                    }
                    _ => {
                        let two = paired(&web.access).await;
                        let cookie = r.s.cookie(&two).await;
                        r.ws.close(None).await.unwrap();
                        while web.controller.device().is_some() {
                            tokio::time::sleep(Duration::from_millis(5)).await;
                        }
                        assert!(alive(&pid), "waits for its own device");
                        let mut other = r.s.socket(&cookie).await;
                        say(&mut other, request_session()).await;
                        assert!(gone(&pid).await, "{how}");
                        continue;
                    }
                }
                assert!(gone(&pid).await, "{how}");
                assert!(!web.terminal.is_open(), "{how}");
            }
        }

        #[tokio::test]
        async fn a_lost_connection_finds_it_again_for_two_minutes() {
            let mut r = with(Allowed::Always).await;
            let pid = opened(&mut r).await;
            for _ in 0..2 {
                r.ws.close(None).await.unwrap();
                while r.s.web.controller.device().is_some() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                // (At once, not when the watch looks next.)
                assert_eq!(r.s.web.terminal.status(&r.s.web)["attached"], false);
                r.ws = r.s.socket(&r.cookie).await;
                say(&mut r.ws, request_session()).await;
                say(&mut r.ws, term("open", "")).await;
                assert_eq!(status(&mut r.ws).await, "opened resumed");
                // What was shown before comes as that.
                let (action, how, data) = next(&mut r.ws).await.unwrap();
                assert_eq!((action.as_str(), how.as_str(), data.contains(&pid)), ("output", "replay", true));
                assert_eq!(run(&mut r.ws, "echo x$$").await, format!("x{pid}"));
                assert_eq!(r.s.web.terminal.status(&r.s.web)["attached"], true);
            }
            r.ws.close(None).await.unwrap();
            while r.s.web.controller.device().is_some() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
            r.s.web.terminal.away_for(Duration::from_secs(115));
            tokio::time::sleep(Duration::from_millis(600)).await;
            assert!(alive(&pid));
            r.s.web.terminal.away_for(Duration::from_secs(120));
            assert!(gone(&pid).await);
        }

        #[tokio::test]
        async fn the_person_here_is_asked_and_the_viewer_cannot_answer() {
            let _serial = crate::approval::TEST_SERIAL.lock().await;
            crate::approval::detach();
            let mut r = with(Allowed::Ask).await;
            say(&mut r.ws, term("open", "")).await;
            assert_eq!(status(&mut r.ws).await, "refused unattended");
            let asked = Arc::new(Mutex::new(Vec::new()));
            let a = asked.clone();
            crate::approval::attach(move |e| if let crate::approval::Event::Ask(q) = e { a.lock().unwrap().push((q.id, q.kind)) });
            let question = || asked.lock().unwrap().pop();
            say(&mut r.ws, term("open", "")).await;
            assert_eq!(status(&mut r.ws).await, "waiting ");
            tokio::time::sleep(Duration::from_millis(100)).await;
            let (id, kind) = question().unwrap();
            assert_eq!(kind, "terminal");
            assert!(crate::bridge::input_held(), "the viewer's mouse does nothing now");
            assert!(!r.s.web.terminal.is_open(), "nothing starts before the answer");
            // Asking twice asks once.
            say(&mut r.ws, term("open", "")).await;
            assert_eq!(status(&mut r.ws).await, "refused busy");
            assert!(question().is_none());
            crate::approval::answer(id, true);
            assert_eq!(status(&mut r.ws).await, "opened new");
            let pid = run(&mut r.ws, "echo $$").await;
            tokio::time::sleep(Duration::from_millis(700)).await;
            assert!(!crate::bridge::input_held());
            // Each new one is asked for; declined is declined for a while.
            say(&mut r.ws, term("close", "")).await;
            assert!(gone(&pid).await);
            while next(&mut r.ws).await.unwrap().0 != "ended" {}
            say(&mut r.ws, term("open", "")).await;
            assert_eq!(status(&mut r.ws).await, "waiting ");
            tokio::time::sleep(Duration::from_millis(100)).await;
            crate::approval::answer(question().unwrap().0, false);
            assert_eq!(status(&mut r.ws).await, "refused denied");
            say(&mut r.ws, term("open", "")).await;
            assert_eq!(status(&mut r.ws).await, "refused denied");
            assert!(question().is_none() && !r.s.web.terminal.is_open());
            crate::approval::detach();
        }

        /// A yes that comes after its browser is gone starts nothing.
        #[tokio::test]
        async fn a_question_is_withdrawn_with_its_connection() {
            let _serial = crate::approval::TEST_SERIAL.lock().await;
            let mut r = with(Allowed::Ask).await;
            let events = Arc::new(Mutex::new(Vec::new()));
            let e = events.clone();
            crate::approval::attach(move |event| e.lock().unwrap().push(event));
            say(&mut r.ws, term("open", "")).await;
            assert_eq!(status(&mut r.ws).await, "waiting ");
            r.ws.close(None).await.unwrap();
            tokio::time::sleep(Duration::from_millis(300)).await;
            let seen = events.lock().unwrap().clone();
            let [crate::approval::Event::Ask(q), crate::approval::Event::Cancel(id)] = &seen[..] else { panic!("{seen:?}") };
            assert_eq!(q.id, *id);
            crate::approval::answer(q.id, true);
            tokio::time::sleep(Duration::from_millis(600)).await;
            assert!(!r.s.web.terminal.is_open() && !crate::bridge::input_held());
            crate::approval::detach();
        }

        /// Something deaf in a session of its own: it takes a while to end.
        async fn deaf(r: &mut Run) -> String {
            let pid = run(&mut r.ws, "setsid sh -c 'trap \"\" HUP; echo $$; exec sleep 60 >/dev/null 2>&1' & sleep 0.3").await;
            assert!(alive(pid.trim()), "{pid}");
            pid.trim().to_string()
        }

        #[tokio::test]
        async fn closing_now_waits_also_for_what_is_being_closed() {
            for closing in [false, true] {
                let mut r = with(Allowed::Always).await;
                opened(&mut r).await;
                let pid = deaf(&mut r).await;
                if closing {
                    r.s.web.terminal.close("closed");
                }
                let began = std::time::Instant::now();
                r.s.web.terminal.close_now();
                assert!(!alive(&pid), "closing: {closing}");
                assert!(began.elapsed() < Duration::from_secs(7));
            }
        }

        #[tokio::test]
        async fn none_is_opened_once_the_program_is_to_be_replaced() {
            // (Alone in its process: the terminal of this program is one.)
            if std::env::var_os("TERMINAL_TEST_INNER").is_none() {
                let text = inner("none_is_opened_once", "1");
                return assert!(text.contains("1 passed"), "{text}");
            }
            assert!(!crate::web::terminal::busy());
            let mut r = with(Allowed::Always).await;
            r.s.web.terminal.is_this();
            assert!(!crate::web::terminal::busy());
            opened(&mut r).await;
            let pid = deaf(&mut r).await;
            assert!(crate::web::terminal::busy());
            r.s.web.terminal.close("closed");
            assert!(crate::web::terminal::busy(), "also while it is being closed");
            tokio::task::spawn_blocking(crate::web::terminal::stop).await.unwrap();
            assert!(!alive(&pid) && !crate::web::terminal::busy());
            while status(&mut r.ws).await != "ended closed" {}
            tokio::time::sleep(Duration::from_millis(1100)).await;
            say(&mut r.ws, term("open", "")).await;
            assert_eq!(status(&mut r.ws).await, "refused busy");
            crate::web::terminal::go_on();
            opened(&mut r).await;
        }

        fn inner(name: &str, what: &str) -> String {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args([name, "--nocapture", "--test-threads=1"])
                .env("TERMINAL_TEST_INNER", what)
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
        }

        /// Started again by exec: in the new program nothing of it is left.
        #[tokio::test]
        async fn a_restart_closes_it_first() {
            let again = std::env::var("TERMINAL_TEST_AGAIN");
            if let Ok(pid) = again {
                return println!("after: {}", alive(&pid));
            }
            let Ok(what) = std::env::var("TERMINAL_TEST_INNER") else {
                let text = inner("a_restart_closes_it_first", "restart");
                return assert!(text.contains("after: false"), "{text}");
            };
            assert_eq!(what, "restart");
            let mut r = with(Allowed::Always).await;
            r.s.web.terminal.is_this();
            opened(&mut r).await;
            let pid = deaf(&mut r).await;
            updater::restart::set_relaunch_env("TERMINAL_TEST_AGAIN", &pid);
            tokio::task::spawn_blocking(crate::approval::restart_agent).await.unwrap();
        }

        /// The program's file is replaced while a terminal is open: it is
        /// waited for, and what is left when it is closed is closed first.
        #[tokio::test]
        async fn an_upgrade_waits_for_it() {
            use crate::web::terminal::{busy, go_on, stop};
            use std::os::unix::fs::PermissionsExt;
            let Ok(dir) = std::env::var("TERMINAL_TEST_INNER") else {
                for patient in ["1", ""] {
                    let dir = std::env::temp_dir().join(format!("pholink-up-{}", std::process::id()));
                    std::fs::create_dir_all(&dir).unwrap();
                    std::fs::copy(std::env::current_exe().unwrap(), dir.join("old")).unwrap();
                    // (Busy as long as a child another test is making has it open.)
                    let out = loop {
                        let out = std::process::Command::new(dir.join("old"))
                            .args(["an_upgrade_waits_for_it", "--nocapture", "--test-threads=1"])
                            .env("TERMINAL_TEST_INNER", &dir)
                            .env("TERMINAL_TEST_PATIENT", patient)
                            .output();
                        match out {
                            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => std::thread::sleep(Duration::from_millis(10)),
                            out => break out.unwrap(),
                        }
                    };
                    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
                    let _ = std::fs::remove_dir_all(&dir);
                    let new = text.find("new program").expect(&text);
                    assert_eq!(text.find("stayed").is_some_and(|s| s < new), !patient.is_empty(), "{text}");
                    assert!(text.contains("left: no"), "{text}");
                }
                return;
            };
            // (Without patience: as when it waited long enough.)
            let patient = std::env::var("TERMINAL_TEST_PATIENT").is_ok_and(|p| !p.is_empty());
            let busy: fn() -> bool = if patient { busy } else { || false };
            let dir = std::path::PathBuf::from(dir);
            let mut r = with(Allowed::Always).await;
            r.s.web.terminal.is_this();
            opened(&mut r).await;
            let pid = deaf(&mut r).await;
            updater::restart::watch_executable(Duration::from_millis(50), updater::restart::Open { busy, stop, go_on });
            let script = format!("#!/bin/sh\necho new program\ngrep -q '^State:.[^Z]' /proc/{pid}/status 2>/dev/null && echo left: yes || echo left: no\n");
            std::fs::write(dir.join("new"), script).unwrap();
            std::fs::set_permissions(dir.join("new"), std::fs::Permissions::from_mode(0o700)).unwrap();
            std::fs::rename(dir.join("new"), dir.join("old")).unwrap();
            tokio::time::sleep(Duration::from_millis(1000)).await;
            assert!(alive(&pid));
            println!("stayed");
            r.s.web.terminal.close("closed");
            tokio::time::sleep(Duration::from_secs(20)).await;
            panic!("not started again");
        }

        #[tokio::test]
        async fn nonsense_does_nothing() {
            let mut r = with(Allowed::Always).await;
            let pid = opened(&mut r).await;
            for (action, data, n, cols, rows) in [("x", "", 0, 0, 0), ("resize", "", 0, 0, 0), ("resize", "", 0, u16::MAX, u16::MAX), ("ack", "", u64::MAX, 0, 0), ("input", "%%%", 0, 0, 0), ("input", &"A".repeat(40_000), 0, 0, 0)] {
                say(&mut r.ws, SignalingMessage::Terminal { target_id: "x".into(), action: action.into(), status: "x".into(), data: data.into(), n, cols, rows }).await;
            }
            assert_eq!(run(&mut r.ws, "echo $$").await, pid);
            let pid = { say(&mut r.ws, term("input", "exit\n")).await; pid };
            assert!(gone(&pid).await);
            loop {
                let (action, status, _) = next(&mut r.ws).await.unwrap();
                if action == "ended" {
                    assert_eq!(status, "exit");
                    break;
                }
            }
        }
    }
}
