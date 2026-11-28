//! The agent's "accept this connection?" questions waiting here, for the
//! dialog to show (it polls [`pending_json`] and answers with [`answer`]);
//! the answers go back over the channel ([`set_remote`]).

use std::sync::Mutex;

use approval_channel::{AgentInfo, ChatEntry, ChatSend, Event, HelperRequest, Question};
use tokio::sync::mpsc::UnboundedSender;

/// The questions waiting for an answer, oldest first.
static PENDING: Mutex<Vec<Question>> = Mutex::new(Vec::new());

/// Where the answers go: the agent's channel while connected.
static REMOTE: Mutex<Option<UnboundedSender<HelperRequest>>> = Mutex::new(None);

/// What the connected agent said of itself (the tray's web page).
static INFO: Mutex<Option<AgentInfo>> = Mutex::new(None);

/// The chat's lines the window has not taken yet, oldest first.
static CHAT: Mutex<Vec<ChatEntry>> = Mutex::new(Vec::new());
/// Lines kept while the window does not take them.
const CHAT_KEEP: usize = 500;

/// The agent said what the tray offers. One that passes on the chat is
/// told that this helper shows it.
pub fn on_info(info: AgentInfo) {
    if info.chat {
        if let Some(remote) = REMOTE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let _ = remote.send(HelperRequest::ChatReady);
        }
    }
    *INFO.lock().unwrap_or_else(|e| e.into_inner()) = Some(info);
}

/// Whether the chat can be written in now: an agent that passes it on is
/// connected.
pub fn chat_available() -> bool {
    INFO.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|i| i.chat)
}

/// A line of the chat from the agent.
pub fn on_chat(entry: ChatEntry) {
    let mut chat = CHAT.lock().unwrap_or_else(|e| e.into_inner());
    if chat.len() >= CHAT_KEEP {
        chat.remove(0);
    }
    chat.push(entry);
}

/// The lines that came since the last call, as JSON (None: none), for the
/// chat window.
pub fn take_chat_json() -> Option<String> {
    let mut chat = CHAT.lock().unwrap_or_else(|e| e.into_inner());
    if chat.is_empty() {
        return None;
    }
    let lines = std::mem::take(&mut *chat);
    serde_json::to_string(&lines).ok()
}

/// The person here wrote in the chat (nothing without an agent that
/// passes it on).
pub fn send_chat(text: String, file_path: Option<String>) {
    if !chat_available() {
        return;
    }
    if let Some(remote) = REMOTE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        let _ = remote.send(HelperRequest::Chat(ChatSend { text, file_path }));
    }
}

/// The web page of the agent's server, while an agent that has one is
/// connected.
pub fn web_url() -> Option<String> {
    INFO.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|i| i.web_url.clone())
}

/// The tray's Restart: asks the connected agent to start again (nothing
/// without one).
pub fn restart_agent() {
    if let Some(remote) = REMOTE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        let _ = remote.send(HelperRequest::Restart);
    }
}

/// A question or withdrawal from the agent.
pub fn on_event(event: Event) {
    let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    match event {
        Event::Ask(q) => {
            pending.retain(|p| p.id != q.id);
            pending.push(q);
        }
        Event::Cancel(id) => pending.retain(|p| p.id != id),
    }
}

/// The questions waiting, as JSON: `[{"id":1,"requester":"…","kind":"control","timeout_s":30}]`.
pub fn pending_json() -> String {
    let pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    serde_json::to_string(&*pending).unwrap_or_else(|_| "[]".into())
}

/// The person here answered question `id` (dropped when no agent is
/// connected: it declined the question when the helper went away).
pub fn answer(id: u64, accept: bool) {
    PENDING.lock().unwrap_or_else(|e| e.into_inner()).retain(|q| q.id != id);
    if let Some(remote) = REMOTE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        let _ = remote.send(HelperRequest::Answer { id, accept });
    }
}

/// The answers go to `remote` from now on (None: the agent went away).
/// The questions shown are dropped either way.
pub fn set_remote(remote: Option<UnboundedSender<HelperRequest>>) {
    if remote.is_none() {
        *INFO.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
    *REMOTE.lock().unwrap_or_else(|e| e.into_inner()) = remote;
    PENDING.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed() -> Vec<serde_json::Value> {
        serde_json::from_str(&pending_json()).unwrap()
    }

    fn q(id: u64, kind: &'static str) -> Question {
        Question { id, requester: "huy".into(), kind, timeout_s: 30 }
    }

    #[tokio::test]
    async fn questions_listed_and_answers_sent() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        set_remote(Some(tx));
        on_event(Event::Ask(q(5, "control")));
        on_event(Event::Ask(q(6, "files")));
        on_event(Event::Cancel(6));
        let list = listed();
        assert_eq!(list.len(), 1);
        assert_eq!((list[0]["id"].as_u64(), list[0]["kind"].as_str()), (Some(5), Some("control")));
        answer(5, true);
        assert_eq!(rx.recv().await, Some(HelperRequest::Answer { id: 5, accept: true }));
        assert!(listed().is_empty());
        // The tray: the agent's web page, and its Restart.
        on_info(AgentInfo { web_url: Some("https://srv:8090/".into()), chat: false });
        assert_eq!(web_url().as_deref(), Some("https://srv:8090/"));
        // An agent from before the chat: nothing is said of it, nothing sent.
        assert!(!chat_available());
        send_chat("lost".into(), None);
        restart_agent();
        assert_eq!(rx.recv().await, Some(HelperRequest::Restart));
        // An agent with the chat is told this helper shows it; its lines
        // wait for the window, and what the person writes goes back.
        on_info(AgentInfo { web_url: None, chat: true });
        assert_eq!(rx.recv().await, Some(HelperRequest::ChatReady));
        assert!(chat_available());
        assert_eq!(take_chat_json(), None);
        on_chat(ChatEntry { id: "m1".into(), text: "hi".into(), from: "alice".into(), sent_at: 3, ..Default::default() });
        let lines: Vec<serde_json::Value> = serde_json::from_str(&take_chat_json().unwrap()).unwrap();
        assert_eq!((lines.len(), lines[0]["id"].as_str(), lines[0]["from"].as_str()), (1, Some("m1"), Some("alice")));
        assert_eq!(take_chat_json(), None);
        send_chat("hello".into(), Some("/tmp/a".into()));
        assert_eq!(rx.recv().await, Some(HelperRequest::Chat(ChatSend { text: "hello".into(), file_path: Some("/tmp/a".into()) })));
        // The agent went away: what was shown goes, late answers go nowhere.
        on_event(Event::Ask(q(7, "files")));
        set_remote(None);
        assert!(listed().is_empty());
        assert_eq!(web_url(), None);
        assert!(!chat_available());
        answer(7, true);
        assert!(rx.recv().await.is_none());
    }
}
