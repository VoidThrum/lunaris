//! The session logic's answers to the browsers they are for.
//!
//! The session logic sees one stream of [`SignalingMessage`]s, each with the
//! id of the connection it came from, and addresses its answers the same way.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use common::SignalingMessage;
use tokio::sync::mpsc;
use tracing::debug;

#[derive(Default)]
pub struct Hub(RwLock<HashMap<String, mpsc::UnboundedSender<SignalingMessage>>>);

impl Hub {
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    pub fn add(&self, conn: String, tx: mpsc::UnboundedSender<SignalingMessage>) {
        self.0.write().unwrap().insert(conn, tx);
    }

    pub fn remove(&self, conn: &str) {
        self.0.write().unwrap().remove(conn);
    }

    /// Delivers one message: to the connection it is for, and to no other.
    pub fn route(&self, sig: SignalingMessage) {
        let Some(target) = sig.target() else { return };
        match self.0.read().unwrap().get(target) {
            Some(tx) => {
                let _ = tx.send(sig.clone());
            }
            None => debug!("Nobody is there for a message to {}", target),
        }
    }
}

/// Starts the task that routes the session logic's answers; returns the
/// sender the session logic writes to.
pub fn spawn_router(hub: Arc<Hub>) -> (mpsc::UnboundedSender<SignalingMessage>, tokio::task::JoinHandle<()>) {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        while let Some(sig) = rx.recv().await {
            hub.route(sig);
        }
    });
    (tx, task)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_goes_to_its_browser_only() {
        let hub = Hub::new();
        let (a, mut at_a) = mpsc::unbounded_channel();
        let (b, mut at_b) = mpsc::unbounded_channel();
        hub.add("web-a".into(), a);
        hub.add("web-b".into(), b);
        hub.route(SignalingMessage::EndSession { target_id: "web-a".into() });
        hub.route(SignalingMessage::EndSession { target_id: "web-c".into() });
        hub.route(SignalingMessage::Error { message: "x".into() });
        assert!(matches!(at_a.try_recv(), Ok(SignalingMessage::EndSession { .. })));
        assert!(at_a.try_recv().is_err() && at_b.try_recv().is_err());
        hub.remove("web-a");
        hub.route(SignalingMessage::EndSession { target_id: "web-a".into() });
        assert!(at_a.try_recv().is_err());
    }
}
