//! Clipboard sharing with the viewing client, over a reliable, ordered
//! `clipboard` data channel the agent opens with each session: text both
//! ways, `{"type":"clipboard","text":"..."}`. A thread owns this computer's
//! clipboard for the session (on X11 the owner must stay alive for others to
//! paste), sets what the client sends and reports local changes (polled),
//! never echoing back what it just set.
//!
//! Can be turned off on this computer (AgentConfig allow_clipboard); the
//! client is told why when it tries.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::json;
use tracing::warn;
use webrtc::data_channel::{DataChannel, DataChannelEvent, RTCDataChannelInit, RTCDataChannelState};
use webrtc::peer_connection::PeerConnection;

use crate::queue::Input;

/// Clipboard text larger than this isn't sent (it would hold up the channel).
pub(crate) const MAX_CLIPBOARD_BYTES: usize = 1024 * 1024;
/// Whether it is on at this computer: sessions look at it all the time, so
/// turning it off holds at once.
static ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn set_on(on: bool) {
    ON.store(on, std::sync::atomic::Ordering::SeqCst);
}

fn is_on() -> bool {
    ON.load(std::sync::atomic::Ordering::SeqCst)
}

const CLIPBOARD_POLL: Duration = Duration::from_millis(500);

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ClipboardMsg {
    Clipboard { text: String },
}

/// Opens the `clipboard` channel on a new session's connection.
pub(crate) async fn attach(pc: &Arc<dyn PeerConnection>, input: &Arc<Input>) -> anyhow::Result<Vec<tokio::task::JoinHandle<()>>> {
    let reliable = RTCDataChannelInit { ordered: true, ..Default::default() };
    let clipboard = pc.create_data_channel("clipboard", Some(reliable)).await?;
    Ok(setup_clipboard(clipboard, is_on(), input.clone()))
}

// ---------------------------------------------------------------- clipboard

fn setup_clipboard(channel: Arc<dyn DataChannel>, allowed: bool, input: Arc<Input>) -> Vec<tokio::task::JoinHandle<()>> {
    if !allowed {
        // webrtc 0.21: events are polled, not delivered to callbacks.
        let ch = channel.clone();
        return vec![tokio::spawn(async move {
            while let Some(event) = ch.poll().await {
                if let DataChannelEvent::OnMessage(_) = event {
                    let _ = ch
                        .try_send_text(&json!({"type": "clipboard_error", "message": "Clipboard sharing is turned off on this computer"}).to_string())
                        .await;
                }
            }
        })];
    }

    // Text from the client -> the clipboard thread; local changes -> client.
    // Of each only the newest: who copies faster than it is taken replaces
    // what nobody has seen.
    let set = Arc::new(Newest::default());
    let (changed_tx, changed_rx) = tokio::sync::watch::channel(String::new());
    let from_client = set.clone();
    if std::thread::Builder::new()
        .name("lunaris-clipboard".into())
        .spawn(move || clipboard_thread(&from_client, changed_tx, &input))
        .is_err()
    {
        return Vec::new();
    }
    link_clipboard(channel, set, changed_rx)
}

/// A text that waits to be taken: the newest one.
#[derive(Default)]
pub(crate) struct Newest(Mutex<Option<String>>, Condvar);

impl Newest {
    fn put(&self, text: String) {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = Some(text);
        self.1.notify_one();
    }

    /// None: nothing came in that time.
    fn take(&self, longest: Duration) -> Option<String> {
        let waiting = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let (mut waiting, _) = self.1.wait_timeout_while(waiting, longest, |t| t.is_none()).unwrap_or_else(|p| p.into_inner());
        waiting.take()
    }
}

/// The `clipboard` channel's two directions: text from the client goes to
/// `set`, text from `changed_rx` to the client.
fn link_clipboard(
    channel: Arc<dyn DataChannel>,
    set: Arc<Newest>,
    mut changed_rx: tokio::sync::watch::Receiver<String>,
) -> Vec<tokio::task::JoinHandle<()>> {
    let reader = channel.clone();
    let on_message = tokio::spawn(async move {
        while let Some(event) = reader.poll().await {
            let DataChannelEvent::OnMessage(msg) = event else { continue };
            if msg.is_string {
                match serde_json::from_slice::<ClipboardMsg>(&msg.data) {
                    Ok(ClipboardMsg::Clipboard { text }) if text.len() <= MAX_CLIPBOARD_BYTES => {
                        set.put(text);
                    }
                    Ok(_) => {
                        // Not taken, and said so (never cut short).
                        warn!("Clipboard text from the client is too large; ignored");
                        let _ = reader
                            .try_send_text(&json!({"type": "clipboard_error", "message": "The copied text is too large to send (more than 1 MB)"}).to_string())
                            .await;
                    }
                    // (Not what was sent: that may be anything, and as long as it likes.)
                    Err(e) => warn!("Bad clipboard message (line {}, column {})", e.line(), e.column()),
                }
            }
        }
    });

    let ch = channel.clone();
    let sender = tokio::spawn(async move {
        while changed_rx.changed().await.is_ok() {
            let out = changed_rx.borrow_and_update().clone();
            if !matches!(ch.ready_state().await, Ok(RTCDataChannelState::Open)) {
                continue;
            }
            let payload = json!({"type": "clipboard", "text": out}).to_string();
            if let Err(e) = ch.send_text(&payload).await {
                warn!("Could not send the clipboard to the client: {}", e);
            }
        }
    });
    vec![on_message, sender]
}

/// Owns this computer's clipboard for the session: sets the client's text,
/// reports local changes. Ends with the session's input; what came before that
/// and was not set yet is not set any more.
pub(crate) fn clipboard_thread(set: &Newest, changed_tx: tokio::sync::watch::Sender<String>, input: &Input) {
    let mut clipboard = match arboard::Clipboard::new() {
        Ok(c) => c,
        Err(e) => {
            warn!("Clipboard unavailable on this computer: {}", e);
            return;
        }
    };
    // Don't send what was already there when the session started.
    let mut last = clipboard.get_text().unwrap_or_default();
    loop {
        let came = set.take(CLIPBOARD_POLL);
        if !input.alive() {
            return;
        }
        match came {
            Some(text) => {
                if text != last && is_on() {
                    match clipboard.set_text(text.clone()) {
                        Ok(()) => last = text,
                        Err(e) => warn!("Could not set the clipboard: {}", e),
                    }
                }
            }
            None => {
                if let Ok(text) = clipboard.get_text() {
                    if text != last && is_own_clipboard(&text) {
                        // Put there to type text (type_text below), not copied.
                        last = text;
                    } else if text != last && !text.is_empty() && text.len() <= MAX_CLIPBOARD_BYTES {
                        last = text.clone();
                        // (What was copied while it is off is not sent later.)
                        if is_on() && input.alive() && changed_tx.send(text).is_err() {
                            return;
                        }
                    }
                }
            }
        }
    }
}

// ------------------------------------------------------------- typing text

/// Text from the client's keyboard (phones send characters, not keys). On
/// Wayland the input device can only press keys of the compositor's layout,
/// so characters it doesn't have (Vietnamese, …) are pasted: put on the
/// clipboard, Ctrl+V, and the previous clipboard is put back once typing
/// pauses. Everything else goes through the injector.
///
/// A few letters at a time, and only as long as `go` says so: a long text does
/// not go on after control ended.
pub fn type_text(injector: &lunaris_media::input::InputInjector, text: &str, go: &dyn Fn() -> bool) {
    let wayland = std::env::var("XDG_SESSION_TYPE").unwrap_or_default() == "wayland";
    if !wayland || text.is_ascii() {
        type_chunks(injector, text, go);
        return;
    }
    // ASCII runs as keys, the rest pasted, in order.
    let mut run = String::new();
    let mut run_ascii = true;
    for ch in text.chars() {
        if !run.is_empty() && ch.is_ascii() != run_ascii {
            type_run(injector, &run, run_ascii, go);
            run.clear();
            if !go() {
                return;
            }
        }
        run_ascii = ch.is_ascii();
        run.push(ch);
    }
    if !run.is_empty() {
        type_run(injector, &run, run_ascii, go);
    }
}

/// Letters typed between two looks at whether to go on.
const CHUNK: usize = 16;

fn type_chunks(injector: &lunaris_media::input::InputInjector, text: &str, go: &dyn Fn() -> bool) {
    let mut left = text;
    while !left.is_empty() && go() {
        let end = left.char_indices().nth(CHUNK).map_or(left.len(), |(at, _)| at);
        injector.type_text(&left[..end]);
        left = &left[end..];
        // X11 takes what it is sent in its own time: it is waited for (it is
        // asked something), or a long text would be typed there afterwards.
        if cfg!(target_os = "linux") && !left.is_empty() && injector.types_unicode() {
            let _ = injector.lock_state(lunaris_media::input::LockKey::Caps);
        }
    }
}

fn type_run(injector: &lunaris_media::input::InputInjector, run: &str, ascii: bool, go: &dyn Fn() -> bool) {
    if ascii || !paste(injector, run, go) {
        type_chunks(injector, run, go);
    }
}

/// Clipboard contents the agent set itself (to paste, or restored after),
/// which the clipboard thread must not report to the client.
static OWN_CLIPBOARD: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());
const OWN_CLIPBOARD_FOR: Duration = Duration::from_secs(5);

pub(crate) fn note_own_clipboard(text: &str) {
    if let Ok(mut own) = OWN_CLIPBOARD.lock() {
        own.retain(|(_, at)| at.elapsed() < OWN_CLIPBOARD_FOR);
        own.push((text.to_string(), Instant::now()));
    }
}

fn is_own_clipboard(text: &str) -> bool {
    OWN_CLIPBOARD
        .lock()
        .map(|own| own.iter().any(|(t, at)| t == text && at.elapsed() < OWN_CLIPBOARD_FOR))
        .unwrap_or(false)
}

struct Paster {
    clipboard: arboard::Clipboard,
    /// What was on the clipboard before typing started (put back later).
    saved: Option<String>,
    last_paste: Instant,
}

static PASTER: Mutex<Option<Paster>> = Mutex::new(None);
/// Puts the clipboard back this long after the last paste.
const RESTORE_AFTER: Duration = Duration::from_millis(700);

fn paste(injector: &lunaris_media::input::InputInjector, text: &str, go: &dyn Fn() -> bool) -> bool {
    if !go() {
        return true;
    }
    let Ok(mut guard) = PASTER.lock() else { return false };
    if guard.is_none() {
        match arboard::Clipboard::new() {
            Ok(clipboard) => {
                *guard = Some(Paster { clipboard, saved: None, last_paste: Instant::now() });
                spawn_clipboard_restorer();
            }
            Err(e) => {
                warn!("Cannot paste typed text: clipboard unavailable: {}", e);
                return false;
            }
        }
    }
    let p = guard.as_mut().unwrap();
    if p.saved.is_none() {
        p.saved = Some(p.clipboard.get_text().unwrap_or_default());
    }
    note_own_clipboard(text);
    if let Err(e) = p.clipboard.set_text(text.to_string()) {
        warn!("Cannot paste typed text: {}", e);
        return false;
    }
    p.last_paste = Instant::now();
    drop(guard);
    // Let the clipboard reach the compositor before the app asks for it.
    std::thread::sleep(Duration::from_millis(30));
    if !go() {
        return true;
    }
    injector.keyboard_key(17, true); // Ctrl
    injector.keyboard_key(86, true); // V
    injector.keyboard_key(86, false);
    injector.keyboard_key(17, false);
    injector.flush();
    true
}

fn spawn_clipboard_restorer() {
    let _ = std::thread::Builder::new().name("lunaris-paste-restore".into()).spawn(|| loop {
        std::thread::sleep(Duration::from_millis(200));
        let Ok(mut guard) = PASTER.lock() else { return };
        let Some(p) = guard.as_mut() else { return };
        if p.saved.is_some() && p.last_paste.elapsed() >= RESTORE_AFTER {
            let saved = p.saved.take().unwrap_or_default();
            note_own_clipboard(&saved);
            if saved.is_empty() {
                let _ = p.clipboard.clear();
            } else if let Err(e) = p.clipboard.set_text(saved) {
                warn!("Could not put the clipboard back after typing: {}", e);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_clipboard_text_is_recognised() {
        note_own_clipboard("ệ");
        assert!(is_own_clipboard("ệ"));
        assert!(!is_own_clipboard("something the user copied"));
    }
}
