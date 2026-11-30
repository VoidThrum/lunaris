//! The agent's "accept this connection?" questions waiting here, for the
//! dialog to show (it polls [`pending_json`] and answers with [`answer`]);
//! the answers go back over the channel ([`set_remote`]).

use std::sync::Mutex;

use approval_channel::{AgentInfo, Event, HelperRequest, Question};
use tokio::sync::mpsc::UnboundedSender;

/// The questions waiting for an answer, oldest first.
static PENDING: Mutex<Vec<Question>> = Mutex::new(Vec::new());

/// Where the answers go: the agent's channel while connected.
static REMOTE: Mutex<Option<UnboundedSender<HelperRequest>>> = Mutex::new(None);

/// The agent's last answer to the window's question for its state, and the
/// answers to what the person asked for, oldest first.
static STATUS: Mutex<String> = Mutex::new(String::new());
static REPLIES: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// What was asked and not answered yet, oldest first: its name (answers come
/// in the order of the questions).
static ASKED: Mutex<std::collections::VecDeque<String>> = Mutex::new(std::collections::VecDeque::new());

/// What the agent is asked for its state.
pub const STATUS_REQUEST: &str = r#"{"cmd":"status"}"#;

/// What the agent says of itself: nothing the window needs.
pub fn on_info(_info: AgentInfo) {}

/// An answer of the agent.
pub fn on_reply(reply: String) {
    match ASKED.lock().unwrap_or_else(|e| e.into_inner()).pop_front() {
        Some(asked) if asked == "status" => *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = reply,
        Some(asked) => answered(&asked, &reply),
        None => {}
    }
}

/// For the window: which request it was that got this answer.
fn answered(asked: &str, reply: &str) {
    let reply: serde_json::Value = serde_json::from_str(reply).unwrap_or_else(|_| serde_json::json!({ "error": "not understood" }));
    let text = serde_json::json!({ "asked": asked, "answer": reply }).to_string();
    REPLIES.lock().unwrap_or_else(|e| e.into_inner()).push(text);
}

/// Asks the agent for something; without one that is the answer.
pub fn control(request: &str) {
    let asked = serde_json::from_str::<serde_json::Value>(request).ok().and_then(|r| Some(r["cmd"].as_str()?.to_string())).unwrap_or_default();
    let remote = REMOTE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(remote) = remote.as_ref() {
        ASKED.lock().unwrap_or_else(|e| e.into_inner()).push_back(asked);
        let _ = remote.send(HelperRequest::Control(request.to_string()));
    } else if asked != "status" {
        answered(&asked, r#"{"error":"not running"}"#);
    }
}

/// The agent's state as JSON ("" before the first answer, and without an
/// agent); asks for the next one.
pub fn status() -> String {
    if ASKED.lock().unwrap_or_else(|e| e.into_inner()).len() < 4 {
        control(STATUS_REQUEST);
    }
    STATUS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Who is in control, by the agent's last word ("": nobody).
pub fn controller() -> String {
    let status: serde_json::Value = serde_json::from_str(&STATUS.lock().unwrap_or_else(|e| e.into_inner())).unwrap_or_default();
    match (status["controlled_by"].as_str(), status["controlled_from"].as_str()) {
        (Some(name), Some(ip)) => format!("{name}, IP {ip}"),
        (Some(name), None) => name.into(),
        _ => String::new(),
    }
}

/// Whose terminal is open, by the agent's last word ("": none). Only of an
/// agent that has terminals and lets this window manage it, like Main.qml's.
pub fn terminal() -> String {
    let status: serde_json::Value = serde_json::from_str(&STATUS.lock().unwrap_or_else(|e| e.into_inner())).unwrap_or_default();
    if status["terminal_supported"] != true || !status["devices"].is_array() || !status["terminal"].is_object() {
        return String::new();
    }
    let of = |key: &str| status["terminal"][key].as_str().filter(|s| !s.is_empty()).unwrap_or("?").to_string();
    // (Tooltips may take it for markup.)
    format!("{} ({})", of("name"), of("address")).replace(['<', '>', '&'], "")
}

/// The next answer to something the person asked for ("": none yet).
pub fn take_reply() -> String {
    let mut replies = REPLIES.lock().unwrap_or_else(|e| e.into_inner());
    if replies.is_empty() { String::new() } else { replies.remove(0) }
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
    STATUS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    REPLIES.lock().unwrap_or_else(|e| e.into_inner()).clear();
    ASKED.lock().unwrap_or_else(|e| e.into_inner()).clear();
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

    #[test]
    fn who_is_in_control_is_read_from_the_state() {
        let said = |status: &str| {
            *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = status.into();
            controller()
        };
        let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(said(r#"{"controlled_by":"Chrome (Android)","controlled_from":"10.0.0.9"}"#), "Chrome (Android), IP 10.0.0.9");
        assert_eq!(said(r#"{"controlled_by":"Chrome"}"#), "Chrome");
        for none in [r#"{"controlled_by":null}"#, "", "not JSON"] {
            assert_eq!(said(none), "");
        }
    }

    #[test]
    fn whose_terminal_is_read_from_the_state() {
        let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let said = |status: &str| {
            *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = status.into();
            terminal()
        };
        assert_eq!(said(r#"{"devices":[],"terminal_supported":true,"terminal":{"name":"Chrome <b>x","address":"10.0.0.9","attached":false}}"#), "Chrome bx (10.0.0.9)");
        assert_eq!(said(r#"{"devices":[],"terminal_supported":true,"terminal":{}}"#), "? (?)");
        for none in [
            r#"{"devices":[],"terminal_supported":true,"terminal":null}"#,
            r#"{"devices":[],"terminal_supported":true}"#,
            r#"{"devices":[],"terminal":{"name":"x","address":"y"}}"#,
            r#"{"devices":[],"terminal_supported":false,"terminal":{"name":"x","address":"y"}}"#,
            r#"{"terminal_supported":true,"terminal":{"name":"x","address":"y"}}"#,
            "",
            "not JSON",
            "[]",
        ] {
            assert_eq!(said(none), "", "{none}");
        }
    }

    /// (What is asked and answered is the whole program's.)
    static SERIAL: Mutex<()> = Mutex::new(());

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn questions_listed_and_answers_sent() {
        let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        set_remote(Some(tx));
        on_event(Event::Ask(q(5, "control")));
        on_event(Event::Ask(q(6, "files")));
        on_event(Event::Cancel(6));
        let list = listed();
        assert_eq!(list.len(), 1);
        assert_eq!((list[0]["id"].as_u64(), list[0]["kind"].as_str()), (Some(5), Some("control")));
        // A terminal's stays one: the dialog asks differently for it.
        on_event(Event::Ask(q(8, "terminal")));
        assert_eq!(listed()[1]["kind"], "terminal");
        on_event(Event::Cancel(8));
        answer(5, true);
        assert_eq!(rx.recv().await, Some(HelperRequest::Answer { id: 5, accept: true }));
        assert!(listed().is_empty());
        restart_agent();
        assert_eq!(rx.recv().await, Some(HelperRequest::Restart));
        // Answers come in the order of the questions: the state's is not
        // taken for what the person asked.
        assert_eq!(status(), "");
        control(r#"{"cmd":"pair"}"#);
        assert_eq!(rx.recv().await, Some(HelperRequest::Control(STATUS_REQUEST.into())));
        assert_eq!(rx.recv().await, Some(HelperRequest::Control(r#"{"cmd":"pair"}"#.into())));
        on_reply("state".into());
        // Two asked one after the other: each answer says whose it is.
        control(r#"{"cmd":"disconnect"}"#);
        assert_eq!(rx.recv().await, Some(HelperRequest::Control(r#"{"cmd":"disconnect"}"#.into())));
        on_reply(r#"{"code":"AB"}"#.into());
        on_reply(r#"{"ok":true}"#.into());
        let reply = || serde_json::from_str::<serde_json::Value>(&take_reply()).unwrap();
        assert_eq!(status(), "state");
        assert_eq!(reply(), serde_json::json!({ "asked": "pair", "answer": { "code": "AB" } }));
        assert_eq!(reply(), serde_json::json!({ "asked": "disconnect", "answer": { "ok": true } }));
        assert_eq!(take_reply(), "");
        assert_eq!(rx.recv().await, Some(HelperRequest::Control(STATUS_REQUEST.into())));
        // The agent went away: what was shown goes, late answers go nowhere.
        on_event(Event::Ask(q(7, "files")));
        set_remote(None);
        assert!(listed().is_empty());
        assert_eq!(status(), "", "nothing of an agent that is gone");
        // Asked for something then: not waited for in vain.
        control(r#"{"cmd":"invite"}"#);
        assert_eq!(take_reply(), r#"{"answer":{"error":"not running"},"asked":"invite"}"#);
        answer(7, true);
        assert!(rx.recv().await.is_none());
    }
}
