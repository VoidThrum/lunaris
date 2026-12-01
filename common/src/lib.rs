//! What the browser's page and the agent say to each other over the session's
//! WebSocket.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RtcSdpType {
    Offer,
    Answer,
    Pranswer,
    Rollback,
    Unspecified,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct RtcSessionDescription {
    pub ty: RtcSdpType,
    pub sdp: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct RtcIceCandidate {
    pub candidate: String,
    pub sdp_mid: Option<String>,
    pub sdp_mline_index: Option<u16>,
    pub username_fragment: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct DisplayInfoMsg {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub refresh_rate: f64,
    pub is_primary: bool,
}

/// What a browser asks of a session.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionRequest {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<u32>,
    /// kbps.
    pub bitrate: Option<u32>,
    pub codec: Option<String>,
    #[serde(default)]
    pub display_id: Option<String>,
    /// The video codecs the browser decodes ("h264", "h265", "av1").
    #[serde(default)]
    pub decode_codecs: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "type", content = "payload")]
pub enum SignalingMessage {
    /// Browser: show me the screen. `client_id` is never the browser's word:
    /// the listener puts its connection there.
    RequestSession {
        #[serde(default)]
        client_id: String,
        #[serde(flatten)]
        request: SessionRequest,
    },
    /// The agent's offer, the browser's answer.
    Sdp { target_id: String, sdp: RtcSessionDescription },
    IceCandidate { target_id: String, candidate: RtcIceCandidate },
    EndSession { target_id: String },
    GetCapabilities { target_id: String },
    CapabilitiesResponse { target_id: String, displays: Vec<DisplayInfoMsg>, host_os: String },
    EncoderStatus {
        target_id: String,
        encoder: String,
        hw_type: String,
        /// The picture's size. A decoder may give a taller (or wider) frame:
        /// H.265 encoders round it up to their block size (1080 -> 1088) and
        /// say what to crop, which Chrome's D3D11 H.265 decoder on Windows
        /// ignores. The page shows only this much.
        width: u32,
        height: u32,
    },
    /// A takeover waits for the person at the computer ("waiting"), or they
    /// did not allow it ("denied", "timeout", "unattended").
    AccessRequest { target_id: String, status: String },
    /// The session could not be started, or its picture ended.
    Failed { target_id: String, reason: String },
    /// A line of the chat. From the browser in control, or (with an empty `id`)
    /// from the person at the computer.
    Chat { target_id: String, id: String, text: String },
    /// What became of a browser's line: "shown", "unattended" or "refused".
    ChatSent { target_id: String, id: String, status: String },
    /// The terminal, both ways; `data` is base64, `n` counts bytes
    /// (docs/superpowers/specs/2026-11-30-pholink-terminal-design.md).
    Terminal {
        target_id: String,
        action: String,
        #[serde(default)]
        status: String,
        #[serde(default)]
        data: String,
        #[serde(default)]
        n: u64,
        #[serde(default)]
        cols: u16,
        #[serde(default)]
        rows: u16,
    },
    /// A file of the browser's, both ways: "offer" (name, `n` bytes), "data"
    /// (base64), "end" (SHA-256), "cancel"; "waiting", "go", "ack" (`n` bytes
    /// written), "done", "refused", "failed" (why).
    File {
        target_id: String,
        action: String,
        #[serde(default)]
        status: String,
        #[serde(default)]
        name: String,
        #[serde(default)]
        data: String,
        #[serde(default)]
        n: u64,
    },
    /// Browser: light up the display, if it went dark. Of the one in control, or
    /// while nobody is; at most once a second.
    Wake { #[serde(default)] target_id: String },
    /// Whether that was done.
    Woken { target_id: String, ok: bool },
    /// Browser: wake another computer. What it may name are hardware addresses.
    WakeOther {
        #[serde(default)]
        target_id: String,
        macs: Vec<String>,
    },
    /// "sent", "off", "slow", "bad", "failed" or "refused".
    WokeOther { target_id: String, status: String },
    /// "busy": another device controls this computer; "too fast".
    Error { message: String },
}

impl SignalingMessage {
    /// The connection a message is for, or came from.
    pub fn target(&self) -> Option<&str> {
        use SignalingMessage::*;
        match self {
            RequestSession { client_id, .. } => Some(client_id),
            Sdp { target_id, .. }
            | IceCandidate { target_id, .. }
            | EndSession { target_id }
            | GetCapabilities { target_id }
            | CapabilitiesResponse { target_id, .. }
            | EncoderStatus { target_id, .. }
            | AccessRequest { target_id, .. }
            | Chat { target_id, .. }
            | ChatSent { target_id, .. }
            | Terminal { target_id, .. }
            | File { target_id, .. }
            | Wake { target_id }
            | Woken { target_id, .. }
            | WakeOther { target_id, .. }
            | WokeOther { target_id, .. }
            | Failed { target_id, .. } => Some(target_id),
            Error { .. } => None,
        }
    }

    /// The same message for (or from) `target`.
    pub fn with_target(mut self, target: &str) -> Self {
        use SignalingMessage::*;
        match &mut self {
            RequestSession { client_id, .. } => *client_id = target.to_string(),
            Sdp { target_id, .. }
            | IceCandidate { target_id, .. }
            | EndSession { target_id }
            | GetCapabilities { target_id }
            | CapabilitiesResponse { target_id, .. }
            | EncoderStatus { target_id, .. }
            | AccessRequest { target_id, .. }
            | Chat { target_id, .. }
            | ChatSent { target_id, .. }
            | Terminal { target_id, .. }
            | File { target_id, .. }
            | Wake { target_id }
            | Woken { target_id, .. }
            | WakeOther { target_id, .. }
            | WokeOther { target_id, .. }
            | Failed { target_id, .. } => *target_id = target.to_string(),
            Error { .. } => {}
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_read_with_what_the_page_leaves_out() {
        let json = r#"{"type":"RequestSession","payload":{"width":1280,"height":720,"fps":60,"bitrate":8000,"codec":"h264","display_id":null,"more":1}}"#;
        let Ok(SignalingMessage::RequestSession { client_id, request }) = serde_json::from_str(json) else { panic!() };
        assert_eq!((client_id.as_str(), request.width, request.display_id), ("", Some(1280), None));
    }

    #[test]
    fn waking_is_asked_and_answered() {
        let asked = serde_json::from_str(r#"{"type":"Wake","payload":{"target_id":"this"}}"#);
        assert!(matches!(asked, Ok(SignalingMessage::Wake { target_id }) if target_id == "this"));
        let answer = SignalingMessage::Woken { target_id: "this".into(), ok: true };
        assert_eq!(serde_json::to_string(&answer).unwrap(), r#"{"type":"Woken","payload":{"target_id":"this","ok":true}}"#);
    }

    #[test]
    fn every_message_is_for_one_connection() {
        let m = SignalingMessage::EndSession { target_id: "a".into() }.with_target("b");
        assert_eq!(m.target(), Some("b"));
        assert_eq!(SignalingMessage::Error { message: String::new() }.target(), None);
    }
}
