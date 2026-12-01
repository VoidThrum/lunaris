//! Who may have a shell of this computer (shell.rs) in the browser, and when
//! it ends. Off for every device until the person here allows it. The shell
//! is of one device and one sign-in: when that ends, or somebody else gets
//! control, it and what it started are killed. Nothing of what is in it is
//! kept or logged.

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use base64::Engine;
use common::SignalingMessage;
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender;

use super::access::Allowed;
use super::listener::Web;
use super::shell::{Out, Shell};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;
/// How long a shell waits for the connection that was lost.
const AWAY: Duration = Duration::from_secs(120);
/// Raw bytes of one input message.
const MAX_INPUT: usize = 8 * 1024;
/// A device that was not let in is not asked about again at once.
const ASK_AGAIN: Duration = Duration::from_secs(30);
const ASK_AGAIN_MAX: Duration = Duration::from_secs(3600);
/// Before this program is replaced: for what is being killed. (A shell that
/// ended by itself has a second to say its last, and 2.6 to be killed.)
const REPLACED: Duration = Duration::from_secs(6);
/// New shells: one in this time.
const APART: Duration = Duration::from_secs(1);

/// The connection a message came from.
pub struct From<'a> {
    pub conn: &'a str,
    pub device: &'a str,
    pub token: &'a str,
    pub ip: IpAddr,
    pub tx: &'a UnboundedSender<SignalingMessage>,
}

struct Held {
    shell: Arc<Shell>,
    device: String,
    token: String,
    ip: IpAddr,
    since: Instant,
    /// The connection it is shown to: its id, the shell's number for it.
    shown: Option<(String, u64, UnboundedSender<SignalingMessage>)>,
    left: Instant,
    /// In the log until it ends, however it does.
    _spell: super::log::Spell,
}

#[derive(Default)]
struct State {
    held: Option<Held>,
    /// Shells being killed: no new one starts meanwhile.
    ending: u32,
    /// The program is about to be replaced: no new one starts any more.
    stopping: bool,
    asking: bool,
    started: Option<Instant>,
    refused: HashMap<String, (u32, Instant)>,
}

#[derive(Default)]
pub struct Terminal {
    state: Arc<Mutex<State>>,
    /// Where the shells there are are noted, for the next run (shell.rs).
    notes: OnceLock<PathBuf>,
}

fn lock(state: &Mutex<State>) -> std::sync::MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|p| p.into_inner())
}

/// The terminal of this program, for what restarts it.
static THIS: Mutex<Weak<Mutex<State>>> = Mutex::new(Weak::new());

fn this() -> Option<Arc<Mutex<State>>> {
    THIS.lock().unwrap_or_else(|p| p.into_inner()).upgrade()
}

/// A terminal is open, or just being closed: an upgrade may run in it.
pub fn busy() -> bool {
    this().is_some_and(|state| {
        let state = lock(&state);
        state.held.is_some() || state.ending > 0
    })
}

/// Before this program is replaced (exec closes nothing by itself): closes the
/// terminal, waits for that for a bounded time, and lets none be opened.
pub fn stop() {
    if let Some(state) = this() {
        lock(&state).stopping = true;
        end_all(&state);
    }
}

/// It was not replaced after all.
pub fn go_on() {
    if let Some(state) = this() {
        lock(&state).stopping = false;
    }
}

fn end_all(state: &Arc<Mutex<State>>) {
    let until = Instant::now() + REPLACED;
    let held = {
        let mut state = lock(state);
        let held = state.held.take();
        state.ending += u32::from(held.is_some());
        held
    };
    if let Some(held) = held {
        let _ended = Ending(state.clone());
        if let Some((_, attach, tx)) = &held.shown {
            held.shell.detach(*attach);
            let _ = tx.send(message("ended", "closed", b"", 0));
        }
        held.shell.kill();
    }
    while lock(state).ending > 0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn message(action: &str, status: &str, data: &[u8], n: u64) -> SignalingMessage {
    SignalingMessage::Terminal { target_id: "this".into(), action: action.into(), status: status.into(), data: B64.encode(data), n, cols: 0, rows: 0 }
}

fn refused(tx: &UnboundedSender<SignalingMessage>, status: &str) {
    let _ = tx.send(message("refused", status, b"", 0));
}

/// The person here is being asked. Taken down with it: the remote mouse and
/// keyboard do something again.
pub struct Asking {
    state: Arc<Mutex<State>>,
    _input: crate::bridge::InputHeld,
}

impl Drop for Asking {
    fn drop(&mut self) {
        lock(&self.state).asking = false;
    }
}

pub enum Next {
    Done,
    /// To be asked, then `open` with the answer.
    Ask(Asking),
}

impl Terminal {
    /// `dir`: of the settings.
    pub fn keep_notes_in(&self, dir: &std::path::Path) {
        let _ = self.notes.set(dir.join("terminal.json"));
    }

    /// The one that `busy`, `stop` and `go_on` are about.
    pub fn is_this(&self) {
        *THIS.lock().unwrap_or_else(|p| p.into_inner()) = Arc::downgrade(&self.state);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// Whose it is, also while its connection is lost.
    pub fn device(&self) -> Option<String> {
        self.lock().held.as_ref().map(|h| h.device.clone())
    }

    pub fn is_open(&self) -> bool {
        self.lock().held.is_some()
    }

    /// For the person here.
    pub fn status(&self, web: &Web) -> Value {
        let (who, attached, since) = match &self.lock().held {
            Some(h) => ((h.device.clone(), Some(h.ip)), h.shown.is_some(), h.since),
            None => return Value::Null,
        };
        let (name, address) = web.who(who);
        json!({ "name": name, "address": address, "attached": attached, "minutes": since.elapsed().as_secs() / 60 })
    }

    pub fn screen(&self) -> Value {
        let shell = self.lock().held.as_ref().map(|h| h.shell.clone());
        match shell {
            Some(shell) => json!({ "open": true, "text": shell.screen() }),
            None => json!({ "open": false, "text": "" }),
        }
    }

    /// A message of the browser's. `open` may come back as a question.
    pub fn from_browser(&self, web: &Web, from: &From<'_>, action: &str, data: &str, n: u64, cols: u16, rows: u16) -> Next {
        // (A page that left without a connection says it over another, and
        // takes no control for that.)
        if action == "close" && self.close_where("closed", |h| h.device == from.device) {
            return Next::Done;
        }
        if !web.controller.may_act(from.conn) && web.controller.holds(from.conn) {
            refused(from.tx, "off");
            return Next::Done;
        }
        // The connection in control and no other, whatever else it asks.
        if !web.controller.holds(from.conn) {
            refused(from.tx, "busy");
            return Next::Done;
        }
        match action {
            "open" => return self.asked_for(web, from, cols, rows),
            "close" => {}
            _ => {
                let Some((shell, attach)) = self.lock().held.as_ref().and_then(|h| {
                    let (conn, attach, _) = h.shown.as_ref()?;
                    (conn == from.conn).then(|| (h.shell.clone(), *attach))
                }) else { return Next::Done };
                match action {
                    "input" if data.len() <= MAX_INPUT.div_ceil(3) * 4 => {
                        let Ok(data) = B64.decode(data) else { return Next::Done };
                        // Typing is use of the session, as a mouse is.
                        if web.access.session(from.token, Instant::now()).is_some() {
                            shell.input(&data);
                        }
                    }
                    "resize" => shell.resize(cols, rows),
                    "ack" => shell.ack(attach, n),
                    _ => {}
                }
            }
        }
        Next::Done
    }

    fn asked_for(&self, web: &Web, from: &From<'_>, cols: u16, rows: u16) -> Next {
        let allowed = web.access.terminal_allowed(from.device);
        if !super::shell::supported() {
            refused(from.tx, "unavailable");
            return Next::Done;
        }
        if allowed == Allowed::Off {
            refused(from.tx, "off");
            return Next::Done;
        }
        if self.resume(web, from) {
            return Next::Done;
        }
        if allowed == Allowed::Always {
            self.start(web, from, cols, rows);
            return Next::Done;
        }
        if !crate::approval::attended() {
            refused(from.tx, "unattended");
            return Next::Done;
        }
        let mut state = self.lock();
        if state.asking {
            refused(from.tx, "busy");
            return Next::Done;
        }
        if let Some((times, last)) = state.refused.get(from.device) {
            if last.elapsed() < ASK_AGAIN.saturating_mul(1 << (*times).clamp(1, 8) - 1).min(ASK_AGAIN_MAX) {
                refused(from.tx, "denied");
                return Next::Done;
            }
        }
        state.asking = true;
        let _ = from.tx.send(message("waiting", "", b"", 0));
        Next::Ask(Asking { state: self.state.clone(), _input: crate::bridge::InputHeld::new() })
    }

    /// The question is over.
    pub fn answered(&self, web: &Web, from: &From<'_>, decision: crate::approval::Decision, cols: u16, rows: u16) {
        let accepted = decision == crate::approval::Decision::Accepted;
        {
            let mut state = self.lock();
            if accepted {
                state.refused.remove(from.device);
            } else {
                let times = state.refused.get(from.device).map_or(0, |(n, _)| *n);
                state.refused.insert(from.device.into(), (times.saturating_add(1), Instant::now()));
            }
        }
        if !accepted {
            refused(from.tx, decision.status());
        } else if web.access.terminal_allowed(from.device) == Allowed::Off {
            refused(from.tx, "off");
        } else {
            self.start(web, from, cols, rows);
        }
    }

    /// Withdrawn counts as refused: coming back is no way to ask without end.
    pub fn withdrawn(&self, device: &str) {
        let mut state = self.lock();
        let times = state.refused.get(device).map_or(0, |(n, _)| *n);
        state.refused.insert(device.into(), (times.saturating_add(1), Instant::now()));
    }

    /// The shell this device left, if there is one.
    fn resume(&self, web: &Web, from: &From<'_>) -> bool {
        let mut state = self.lock();
        let Some(held) = state.held.as_mut().filter(|h| h.device == from.device && !h.shell.ended()) else { return false };
        if let Some((_, attach, _)) = held.shown.take() {
            held.shell.detach(attach);
        }
        held.token = from.token.into();
        held.ip = from.ip;
        show(held, from, "resumed");
        drop(state);
        self.say(web, from);
        true
    }

    fn start(&self, web: &Web, from: &From<'_>, cols: u16, rows: u16) {
        // (Somebody may have lost it while the person here was asked.)
        if web.access.peek(from.token, Instant::now()).is_none() || !web.controller.holds(from.conn) {
            return refused(from.tx, "busy");
        }
        // One that ended, or another device's that waits: it goes now.
        let other = self.lock().held.is_some();
        if other {
            self.close("closed");
        }
        let mut state = self.lock();
        if state.stopping || state.ending > 0 || state.held.is_some() || state.started.is_some_and(|at| at.elapsed() < APART) {
            drop(state);
            return refused(from.tx, "busy");
        }
        state.started = Some(Instant::now());
        let shell = match Shell::spawn(cols, rows, self.notes.get().map(PathBuf::as_path)) {
            Ok(shell) => shell,
            Err(e) => {
                drop(state);
                tracing::warn!("Web: no shell could be started: {e}");
                return refused(from.tx, "unavailable");
            }
        };
        tracing::info!("Web: a terminal was opened by device {}", from.device);
        let now = Instant::now();
        let (name, address) = web.who((from.device.into(), Some(from.ip.to_canonical())));
        let spell = web.access.log.begin("terminal", from.device, &name, &address);
        let held = state.held.insert(Held { _spell: spell, shell, device: from.device.into(), token: from.token.into(), ip: from.ip, since: now, shown: None, left: now });
        show(held, from, "new");
        drop(state);
        self.say(web, from);
    }

    /// The person here is told.
    fn say(&self, web: &Web, from: &From<'_>) {
        let (name, address) = web.who((from.device.into(), Some(from.ip.to_canonical())));
        web.notices.terminal(from.device, name, address, Instant::now());
    }

    /// Kills the shell that is open; at once, whoever waits for it.
    pub fn close(&self, status: &str) {
        self.close_where(status, |_| true);
    }

    /// The one that is open, if it is `which`: looked at and taken at once, as
    /// another may be open a moment later. Whether it was.
    fn close_where(&self, status: &str, which: impl Fn(&Held) -> bool) -> bool {
        let mut state = self.lock();
        let Some(held) = state.held.take_if(|h| which(h)) else { return false };
        state.ending += 1;
        drop(state);
        if let Some((_, attach, tx)) = &held.shown {
            held.shell.detach(*attach);
            let _ = tx.send(message("ended", status, b"", 0));
        }
        tracing::info!("Web: the terminal was closed");
        let ended = Ending(self.state.clone());
        // A thread of its own: whoever ends it does not wait.
        let shell = held.shell;
        std::thread::spawn(move || {
            shell.kill();
            drop(ended);
        });
        true
    }

    /// As `close`, and waits until it and those that were being closed are
    /// gone (the program ends).
    pub fn close_now(&self) {
        end_all(&self.state);
    }

    /// Whether what is open may stay so; ends it if not.
    fn look(&self, web: &Web) {
        let (device, token, conn, left, ended) = match &self.lock().held {
            None => return,
            Some(h) => (h.device.clone(), h.token.clone(), h.shown.as_ref().map(|(conn, ..)| conn.clone()), h.left, h.shell.ended()),
        };
        // (Who only looks ends nobody's.)
        let other = web.controller.acting().is_some_and(|d| d != device);
        if ended {
            return self.ended();
        }
        if other || web.access.peek(&token, Instant::now()).is_none() || web.access.terminal_allowed(&device) == Allowed::Off {
            return self.close_if(&token, "closed");
        }
        match conn {
            Some(conn) if !web.controller.holds(&conn) => self.left(&conn),
            None if left.elapsed() >= AWAY => self.close_if(&token, "closed"),
            _ => {}
        }
    }

    /// The shell ended by itself: what it still has to say goes out first, and
    /// then that it ended (both by its own thread).
    fn ended(&self) {
        let mut state = self.lock();
        let Some(held) = state.held.take_if(|h| h.shell.ended()) else { return };
        state.ending += 1;
        drop(state);
        tracing::info!("Web: the terminal ended");
        let ended = Ending(self.state.clone());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(1));
            held.shell.kill();
            drop(ended);
        });
    }

    /// Unless another sign-in has taken it over since it was looked at.
    fn close_if(&self, token: &str, status: &str) {
        self.close_where(status, |h| h.token == token);
    }

    /// That connection is gone, or not in control any more.
    pub fn left(&self, conn: &str) {
        let mut state = self.lock();
        let Some(held) = state.held.as_mut().filter(|h| h.shown.as_ref().is_some_and(|(c, ..)| c == conn)) else { return };
        if let Some((_, attach, _)) = held.shown.take() {
            held.shell.detach(attach);
        }
        held.left = Instant::now();
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn away_for(&self, time: Duration) {
        if let Some(held) = self.lock().held.as_mut() {
            held.left = Instant::now().checked_sub(time).unwrap();
        }
    }
}

struct Ending(Arc<Mutex<State>>);

impl Drop for Ending {
    fn drop(&mut self) {
        lock(&self.0).ending -= 1;
    }
}

fn show(held: &mut Held, from: &From<'_>, status: &str) {
    let tx = from.tx.clone();
    let _ = tx.send(message("opened", status, b"", 0));
    let out = tx.clone();
    let attach = held.shell.attach(Box::new(move |o| {
        let _ = out.send(match o {
            Out::Replay { data, n } => message("output", "replay", &data, n),
            Out::Data { data, n } => message("output", "", &data, n),
            Out::Ended => message("ended", "exit", b"", 0),
        });
    }));
    held.shown = Some((from.conn.into(), attach, tx));
}

/// Ends the shells of before a crash or an update of this program.
pub async fn sweep(web: &Web) {
    let Some(notes) = web.terminal.notes.get().cloned() else { return };
    let _ = tokio::task::spawn_blocking(move || super::shell::sweep(&notes)).await;
}

/// Runs as long as the agent does.
pub async fn watch(web: Arc<Web>) {
    let mut ended = web.access.ended();
    loop {
        web.terminal.look(&web);
        tokio::select! {
            _ = ended.changed() => {}
            _ = tokio::time::sleep(Duration::from_millis(250)) => {}
        }
    }
}
