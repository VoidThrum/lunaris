//! The chat of this computer's sessions (`SignalingMessage::ChatMessage`):
//! the people watching it and the person here write to each other. Lines
//! come from the server and go to the approval helper's chat window, which
//! sends back what the person here writes (approval-channel). A helper that
//! starts later is shown the last lines.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use approval_channel::{ChatEntry, ChatEntryFile, ChatSend};
use common::{AgentMessage, ChatFile, SignalingMessage};
use tokio::sync::mpsc::UnboundedSender;
use tracing::{debug, warn};

type Sink = Arc<dyn Fn(ChatEntry) + Send + Sync>;

/// Lines kept for a helper that starts later.
const RECENT: usize = 50;

static SINK: Mutex<Option<(u64, Sink)>> = Mutex::new(None);
static TOKEN: AtomicU64 = AtomicU64::new(0);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static SERVER: Mutex<Option<UnboundedSender<AgentMessage>>> = Mutex::new(None);
static RECENT_LINES: Mutex<VecDeque<ChatEntry>> = Mutex::new(VecDeque::new());

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Where the lines of the person here go: the server's connection while
/// there is one (None: it went away).
pub fn set_server(server: Option<UnboundedSender<AgentMessage>>) {
    *lock(&SERVER) = server;
}

/// A helper shows the chat from now on; it gets the last lines first.
pub fn attach(sink: Box<dyn Fn(ChatEntry) + Send + Sync>) -> u64 {
    let sink: Sink = Arc::from(sink);
    let token = TOKEN.fetch_add(1, Ordering::SeqCst) + 1;
    let recent: Vec<ChatEntry> = lock(&RECENT_LINES).iter().cloned().collect();
    *lock(&SINK) = Some((token, sink.clone()));
    for entry in recent {
        sink(entry);
    }
    token
}

/// The helper of `token` went away (unless another one attached since).
pub fn detach(token: u64) {
    let mut sink = lock(&SINK);
    if sink.as_ref().map(|(t, _)| *t) == Some(token) {
        *sink = None;
    }
}

/// A chat line from the server (None: not one).
pub fn entry_of(sig: &SignalingMessage) -> Option<ChatEntry> {
    let SignalingMessage::ChatMessage { id, text, file, from, from_host, sent_at, .. } = sig else {
        return None;
    };
    Some(ChatEntry {
        id: id.clone(),
        text: text.clone(),
        file: file.as_ref().map(|f| ChatEntryFile { name: f.name.clone(), size: f.size, path: f.path.clone() }),
        from: from.clone().unwrap_or_default(),
        from_host: *from_host,
        sent_at: sent_at.unwrap_or(0),
    })
}

/// A line of the chat arrived: kept, and shown by the helper when one is there.
pub fn received(entry: ChatEntry) {
    {
        let mut recent = lock(&RECENT_LINES);
        if recent.len() >= RECENT {
            recent.pop_front();
        }
        recent.push_back(entry.clone());
    }
    // Not under the lock while the callback runs.
    let sink = lock(&SINK).as_ref().map(|(_, s)| s.clone());
    if let Some(sink) = sink {
        sink(entry);
    }
}

/// The name the person here writes under: the user the agent runs as,
/// unless that is the system's own account (the Windows service, a daemon
/// of root): then none, and the chat shows the computer's name.
fn local_name() -> Option<String> {
    let name = ["USERNAME", "USER", "LOGNAME"].iter().find_map(|k| std::env::var(k).ok())?;
    person_name(&name)
}

fn person_name(name: &str) -> Option<String> {
    let name = common::chat_name(name);
    let system = name.is_empty()
        || name.ends_with('$')
        || ["system", "root", "local service", "network service"].contains(&name.to_lowercase().as_str());
    (!system).then_some(name)
}

/// What goes to the server for what the person here wrote; None when there
/// is nothing to say, it is over a limit, or the file is not one.
pub fn message_of(send: &ChatSend) -> Option<SignalingMessage> {
    let file = match send.file_path.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        Some(path) => {
            let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
            let name = std::path::Path::new(path).file_name()?.to_string_lossy().into_owned();
            Some(ChatFile { name, size: meta.len(), path: Some(path.to_string()) })
        }
        None => None,
    };
    let id = format!("h{:x}-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0), NEXT_ID.fetch_add(1, Ordering::SeqCst));
    let (text, file) = common::chat_clean(&id, &send.text, file.as_ref())?;
    Some(SignalingMessage::ChatMessage {
        // The server knows whose chat an agent writes in: its own.
        host_id: String::new(),
        id,
        text,
        file,
        from: local_name(),
        from_host: true,
        sender: None,
        sent_at: None,
    })
}

/// The person here wrote in the chat (it comes back from the server, like
/// everyone's lines, and is shown then).
pub fn send(send: ChatSend) {
    let Some(message) = message_of(&send) else {
        debug!("Chat: nothing to send (empty, over a limit, or not a file)");
        return;
    };
    match lock(&SERVER).as_ref() {
        Some(server) => {
            let _ = server.send(AgentMessage::Signaling(message));
        }
        None => warn!("Chat: not connected to the server; the line was not sent"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_reach_the_helper_and_come_from_the_person_here() {
        let _serial = crate::approval::TEST_SERIAL.blocking_lock();
        lock(&RECENT_LINES).clear();
        let line = |id: &str| SignalingMessage::ChatMessage {
            host_id: "h1".into(),
            id: id.into(),
            text: "hello".into(),
            file: Some(ChatFile { name: "a.txt".into(), size: 3, path: Some("/tmp/a.txt".into()) }),
            from: Some("alice".into()),
            from_host: false,
            sender: Some("c1".into()),
            sent_at: Some(7),
        };
        assert_eq!(entry_of(&SignalingMessage::Error { message: "x".into() }), None);
        // Before a helper is there, lines are kept; it gets them when it starts.
        received(entry_of(&line("m1")).unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s = seen.clone();
        let token = attach(Box::new(move |e| s.lock().unwrap().push(e)));
        received(entry_of(&line("m2")).unwrap());
        let got = seen.lock().unwrap().clone();
        assert_eq!(got.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["m1", "m2"]);
        assert_eq!((got[0].from.as_str(), got[0].from_host, got[0].sent_at), ("alice", false, 7));
        assert_eq!(got[0].file.as_ref().map(|f| (f.name.as_str(), f.size, f.path.as_deref())), Some(("a.txt", 3, Some("/tmp/a.txt"))));
        // An older helper leaving does not take the newer one's place.
        detach(token - 1);
        assert!(lock(&SINK).is_some());
        detach(token);
        assert!(lock(&SINK).is_none());
        // Only the last lines are kept.
        for i in 0..(RECENT + 5) {
            received(entry_of(&line(&format!("n{i}"))).unwrap());
        }
        assert_eq!(lock(&RECENT_LINES).len(), RECENT);
        lock(&RECENT_LINES).clear();

        assert_eq!(person_name(" huy "), Some("huy".into()));
        for system in ["SYSTEM", "root", "DESKTOP-1$", "", "Local Service"] {
            assert_eq!(person_name(system), None, "{system}");
        }

        // What the person here writes: a text, a file of this computer.
        assert!(message_of(&ChatSend { text: "  ".into(), file_path: None }).is_none());
        assert!(message_of(&ChatSend { text: String::new(), file_path: Some("/no/such/file".into()) }).is_none());
        let dir = std::env::temp_dir().join(format!("lunaris-chat-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(message_of(&ChatSend { text: String::new(), file_path: Some(dir.to_string_lossy().into()) }).is_none(), "a folder is not a file");
        let path = dir.join("note.txt");
        std::fs::write(&path, b"12345").unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        set_server(Some(tx));
        send(ChatSend { text: " hi\u{7} ".into(), file_path: Some(path.to_string_lossy().into()) });
        let Some(AgentMessage::Signaling(SignalingMessage::ChatMessage { text, file, from_host, id, .. })) = rx.try_recv().ok() else {
            panic!("no chat line sent");
        };
        assert_eq!((text.as_str(), from_host), ("hi", true));
        assert!(!id.is_empty() && id.len() <= common::CHAT_MAX_ID);
        assert_eq!(file, Some(ChatFile { name: "note.txt".into(), size: 5, path: Some(path.to_string_lossy().into()) }));
        set_server(None);
        send(ChatSend { text: "lost".into(), file_path: None });
        let _ = std::fs::remove_dir_all(&dir);
    }
}
