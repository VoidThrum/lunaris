//! Files a paired device sends here. Off for every device until the person
//! here allows it, and then every single file is asked about. One way: nothing
//! here is listed, read or deleted, and what came is neither opened nor run.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use common::SignalingMessage;

use super::listener::Web;
use super::terminal::From;

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

pub const MOST: u64 = 50 * 1024 * 1024;
/// Of one message.
const CHUNK: usize = 32 * 1024;
/// What may be on its way to the disk.
const WINDOW: u64 = 16 * CHUNK as u64;
const AN_HOUR: usize = 20;
const HOUR: Duration = Duration::from_secs(3600);
/// A device that says nothing more.
const QUIET: Duration = Duration::from_secs(30);
/// A device that was not let is not asked about again at once.
const ASK_AGAIN: Duration = Duration::from_secs(10);
const ASK_AGAIN_MAX: Duration = Duration::from_secs(3600);

enum Job {
    Data(Vec<u8>),
    /// All was sent: its SHA-256.
    End(String),
}

struct Running {
    id: u64,
    conn: String,
    device: String,
    token: String,
    size: u64,
    got: u64,
    written: Arc<AtomicU64>,
    heard: Instant,
    ending: bool,
    jobs: Sender<Job>,
    tx: tokio::sync::mpsc::UnboundedSender<SignalingMessage>,
}

#[derive(Default)]
struct State {
    asking: bool,
    count: u64,
    running: Option<Running>,
    refused: HashMap<String, (u32, Instant)>,
    hour: VecDeque<Instant>,
}

#[derive(Default)]
pub struct Files {
    state: Arc<Mutex<State>>,
    /// (Tests have one of their own.)
    pub home: std::sync::OnceLock<std::path::PathBuf>,
    /// Held by a test: a whole file waits there before it is looked at.
    #[cfg(test)]
    pub gate: Arc<Mutex<()>>,
    #[cfg(test)]
    pub taken: AtomicU64,
}

/// What a device wants to send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub name: String,
    pub size: u64,
}

impl Offer {
    /// For the person here. (The name has no line of its own in it.)
    pub fn text(&self) -> String {
        format!("{}\n{}", self.name, said_size(self.size))
    }
}

fn said_size(n: u64) -> String {
    match n {
        0..=1023 => format!("{n} B"),
        1024..=1048575 => format!("{:.1} KB", n as f64 / 1024.0),
        _ => format!("{:.1} MB", n as f64 / 1048576.0),
    }
}

pub enum Next {
    /// Nothing more; whether it was a part of a file that was let in.
    Done(bool),
    Ask(Offer, Asking),
}

/// The person here is being asked: the remote mouse and keyboard do nothing.
pub struct Asking {
    state: Arc<Mutex<State>>,
    _input: crate::bridge::InputHeld,
}

impl Drop for Asking {
    fn drop(&mut self) {
        lock(&self.state).asking = false;
    }
}

fn lock<T>(state: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    state.lock().unwrap_or_else(|p| p.into_inner())
}

fn message(action: &str, status: &str, name: &str, n: u64) -> SignalingMessage {
    SignalingMessage::File { target_id: "this".into(), action: action.into(), status: status.into(), name: name.into(), data: String::new(), n }
}

pub fn supported() -> bool {
    super::inbox::supported()
}

/// Whether `from` may send here now.
fn may(web: &Web, conn: &str, device: &str, token: &str) -> bool {
    web.controller.holds(conn) && web.controller.may_act(conn) && web.access.files_allowed(device) && web.access.peek(token, Instant::now()).is_some()
}

impl Files {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        lock(&self.state)
    }

    fn home(&self) -> Option<std::path::PathBuf> {
        #[cfg(target_os = "linux")]
        return self.home.get().cloned().or_else(super::inbox::home);
        #[cfg(not(target_os = "linux"))]
        None
    }

    /// Where they are, for the window; only once something is there.
    pub fn folder(&self) -> Option<String> {
        #[cfg(target_os = "linux")]
        {
            let path = super::inbox::Inbox::path(&self.home()?);
            (supported() && path.is_dir()).then(|| path.to_string_lossy().into_owned())
        }
        #[cfg(not(target_os = "linux"))]
        None
    }

    pub fn is_running(&self) -> bool {
        self.lock().running.is_some()
    }

    pub fn from_browser(&self, web: &Web, from: &From<'_>, action: &str, name: &str, data: &str, n: u64) -> Next {
        let refused = |status: &str| {
            let _ = from.tx.send(message("refused", status, "", 0));
            Next::Done(false)
        };
        match action {
            "offer" => match self.offer(web, from, name, n) {
                Ok(offer) => {
                    let _ = from.tx.send(message("waiting", "", "", 0));
                    Next::Ask(offer, Asking { state: self.state.clone(), _input: crate::bridge::InputHeld::new() })
                }
                Err(status) => refused(status),
            },
            "data" => Next::Done(self.data(web, from, data)),
            "end" => {
                if self.ours(web, from) {
                    let mut state = self.lock();
                    if let Some(r) = state.running.as_mut().filter(|r| r.conn == from.conn && !r.ending) {
                        r.ending = true;
                        r.heard = Instant::now();
                        let _ = r.jobs.send(Job::End(data.to_string()));
                    }
                }
                Next::Done(false)
            }
            "cancel" => {
                self.stop("cancelled", |r| r.conn == from.conn);
                Next::Done(false)
            }
            _ => Next::Done(false),
        }
    }

    fn offer(&self, web: &Web, from: &From<'_>, name: &str, size: u64) -> Result<Offer, &'static str> {
        if !supported() {
            return Err("unavailable");
        }
        if !web.access.files_allowed(from.device) {
            return Err("off");
        }
        if !may(web, from.conn, from.device, from.token) {
            return Err("busy");
        }
        let name = super::inbox::clean_name(name).ok_or("name")?;
        if size > MOST {
            return Err("big");
        }
        if !crate::approval::attended() {
            return Err("unattended");
        }
        let mut state = self.lock();
        if state.asking || state.running.is_some() {
            return Err("busy");
        }
        if let Some((times, last)) = state.refused.get(from.device) {
            if last.elapsed() < ASK_AGAIN.saturating_mul(1 << (*times).clamp(1, 10) - 1).min(ASK_AGAIN_MAX) {
                return Err("denied");
            }
        }
        while state.hour.front().is_some_and(|at| at.elapsed() >= HOUR) {
            state.hour.pop_front();
        }
        if state.hour.len() >= AN_HOUR {
            return Err("many");
        }
        state.asking = true;
        Ok(Offer { name, size })
    }

    /// The question is over.
    pub fn answered(&self, web: &Arc<Web>, from: &From<'_>, decision: crate::approval::Decision, offer: &Offer) {
        let accepted = decision == crate::approval::Decision::Accepted;
        if !accepted {
            self.withdrawn(from.device);
            let _ = from.tx.send(message("refused", decision.status(), "", 0));
            return;
        }
        self.lock().refused.remove(from.device);
        if let Err(status) = self.start(web, from, offer) {
            let _ = from.tx.send(message("refused", status, "", 0));
        }
    }

    /// Withdrawn counts as refused: coming back is no way to ask without end.
    pub fn withdrawn(&self, device: &str) {
        let mut state = self.lock();
        let times = state.refused.get(device).map_or(0, |(n, _)| *n);
        state.refused.insert(device.into(), (times.saturating_add(1), Instant::now()));
    }

    #[cfg(not(target_os = "linux"))]
    fn start(&self, _: &Arc<Web>, _: &From<'_>, _: &Offer) -> Result<(), &'static str> {
        Err("unavailable")
    }

    #[cfg(target_os = "linux")]
    fn start(&self, web: &Arc<Web>, from: &From<'_>, offer: &Offer) -> Result<(), &'static str> {
        // (It may have lost it while the person here was asked.)
        if !may(web, from.conn, from.device, from.token) {
            return Err("busy");
        }
        let folder = self.home().ok_or("folder")?;
        let inbox = super::inbox::Inbox::open(&folder).map_err(|e| {
            tracing::warn!("Web: no file can be received in {}: {e}", super::inbox::Inbox::path(&folder).display());
            "folder"
        })?;
        let mut state = self.lock();
        if state.running.is_some() {
            return Err("busy");
        }
        inbox.sweep();
        #[cfg(not(test))]
        let more = 0;
        #[cfg(test)]
        let more = self.taken.load(Ordering::SeqCst);
        if !inbox.fits(offer.size.saturating_add(more)) {
            return Err("full");
        }
        let part = inbox.part().map_err(|_| "folder")?;
        let (jobs, inbound) = std::sync::mpsc::channel();
        let written = Arc::new(AtomicU64::new(0));
        state.count += 1;
        let id = state.count;
        let writer = Writer {
            id, state: self.state.clone(), web: Arc::downgrade(web), part, offer: offer.clone(), written: written.clone(), tx: from.tx.clone(),
            conn: from.conn.into(), device: from.device.into(), token: from.token.into(), ip: from.ip,
            #[cfg(test)]
            gate: self.gate.clone(),
        };
        std::thread::Builder::new().name("pholink-file".into()).spawn(move || writer.run(inbound)).map_err(|_| "folder")?;
        state.hour.push_back(Instant::now());
        let (conn, device, token) = (from.conn.into(), from.device.into(), from.token.into());
        state.running = Some(Running { id, conn, device, token, size: offer.size, got: 0, written, heard: Instant::now(), ending: false, jobs, tx: from.tx.clone() });
        let _ = from.tx.send(message("go", "", &offer.name, CHUNK as u64));
        Ok(())
    }

    /// Whether what is being received is of this connection, which still may.
    fn ours(&self, web: &Web, from: &From<'_>) -> bool {
        if !self.lock().running.as_ref().is_some_and(|r| r.conn == from.conn) {
            return false;
        }
        let may = may(web, from.conn, from.device, from.token);
        if !may {
            self.stop("busy", |r| r.conn == from.conn);
        }
        may
    }

    fn data(&self, web: &Web, from: &From<'_>, data: &str) -> bool {
        if !self.ours(web, from) {
            return false;
        }
        let bytes = if data.len() <= CHUNK.div_ceil(3) * 4 { B64.decode(data).ok() } else { None };
        let good = {
            let mut state = self.lock();
            let Some(r) = state.running.as_mut().filter(|r| r.conn == from.conn) else { return false };
            match bytes {
                Some(bytes) if !bytes.is_empty() && bytes.len() <= CHUNK && !r.ending && bytes.len() as u64 <= r.size - r.got && r.got + bytes.len() as u64 - r.written.load(Ordering::SeqCst) <= WINDOW => {
                    r.got += bytes.len() as u64;
                    r.heard = Instant::now();
                    r.jobs.send(Job::Data(bytes)).is_ok()
                }
                _ => false,
            }
        };
        if !good {
            self.stop("broken", |r| r.conn == from.conn);
        }
        good
    }

    /// The one that is `which` is not received any more; what came of it goes.
    fn stop(&self, status: &str, which: impl Fn(&Running) -> bool) {
        let taken = self.lock().running.take_if(|r| which(r));
        if let Some(r) = taken {
            tracing::info!("Web: a file was not received ({status})");
            let _ = r.tx.send(message("failed", status, "", 0));
        }
    }

    /// That connection is gone.
    pub fn left(&self, conn: &str) {
        self.stop("gone", |r| r.conn == conn);
    }

    /// Whether what is being received may go on; ends it if not.
    pub fn look(&self, web: &Web) {
        let Some((id, conn, device, token, quiet)) = self.lock().running.as_ref().map(|r| (r.id, r.conn.clone(), r.device.clone(), r.token.clone(), r.heard.elapsed() >= QUIET)) else { return };
        if quiet || !may(web, &conn, &device, &token) {
            self.stop(if quiet { "quiet" } else { "busy" }, |r| r.id == id);
        }
    }
}

#[cfg(target_os = "linux")]
struct Writer {
    id: u64,
    state: Arc<Mutex<State>>,
    web: std::sync::Weak<Web>,
    part: super::inbox::Part,
    offer: Offer,
    written: Arc<AtomicU64>,
    tx: tokio::sync::mpsc::UnboundedSender<SignalingMessage>,
    conn: String,
    device: String,
    token: String,
    ip: std::net::IpAddr,
    #[cfg(test)]
    gate: Arc<Mutex<()>>,
}

#[cfg(target_os = "linux")]
impl Writer {
    fn run(mut self, jobs: Receiver<Job>) {
        let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
        // Ended by itself when the sending end goes (`stop`): the part is
        // deleted with it.
        while let Ok(job) = jobs.recv() {
            match job {
                Job::Data(bytes) => {
                    if self.part.write(&bytes).is_err() {
                        return self.over(Err("disk"));
                    }
                    hash.update(&bytes);
                    let n = self.written.fetch_add(bytes.len() as u64, Ordering::SeqCst) + bytes.len() as u64;
                    let _ = self.tx.send(message("ack", "", "", n));
                }
                Job::End(said) => {
                    let is = crate::pairing::to_hex(hash.finish().as_ref());
                    if self.written.load(Ordering::SeqCst) != self.offer.size || said != is {
                        return self.over(Err("broken"));
                    }
                    return self.over(Ok(()));
                }
            }
        }
    }

    fn over(self, whole: Result<(), &'static str>) {
        #[cfg(test)]
        let gate = self.gate.clone();
        #[cfg(test)]
        let _gate = lock(&gate);
        // (On the disk before it is seen, and outside the lock: it may take long.)
        let whole = whole.and_then(|()| self.part.sync().map_err(|_| "disk"));
        let Writer { id, state, web, part, offer, tx, conn, device, token, ip, .. } = self;
        let web = web.upgrade();
        let allowed = web.as_ref().is_some_and(|web| may(web, &conn, &device, &token));
        // Looked at and kept at once: what was stopped is not there afterwards.
        let mut state = lock(&state);
        if state.running.take_if(|r| r.id == id).is_none() {
            return;
        }
        let done = whole.and_then(|()| if allowed { part.keep(&offer.name).map_err(|_| "disk") } else { Err("busy") });
        drop(state);
        match done {
            Ok(name) => {
                tracing::info!("Web: received a file of {} bytes", offer.size);
                if let Some(web) = web {
                    let (who, address) = web.who((device.clone(), Some(ip.to_canonical())));
                    web.access.log.put(super::log::Entry { what: "file".into(), device, name: who, address, detail: format!("{name} ({})", said_size(offer.size)), ..Default::default() });
                }
                let _ = tx.send(message("done", "", &name, offer.size));
            }
            Err(status) => {
                let _ = tx.send(message("failed", status, "", 0));
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
impl Files {
    pub fn quiet_for(&self, time: Duration) {
        if let Some(r) = self.lock().running.as_mut() {
            r.heard = Instant::now().checked_sub(time).unwrap();
        }
    }
    /// As if nothing were written any more.
    pub fn stall(&self) {
        if let Some(r) = self.lock().running.as_mut() {
            r.written = Arc::default();
        }
    }
    pub fn forget(&self) {
        let mut state = self.lock();
        state.refused.clear();
        state.hour.clear();
    }
}
