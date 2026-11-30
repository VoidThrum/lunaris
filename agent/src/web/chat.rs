//! The chat between whoever controls this computer and the person at it. Kept
//! in memory only, and read by the window (`Request::ChatLines`).

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Instant;

use serde::Serialize;

/// Longest line, in bytes, and longest id.
pub const MAX_TEXT: usize = 4000;
const MAX_ID: usize = 64;
const KEPT: usize = 100;
/// What one answer to the window holds (a line of its channel is 64 KiB).
const ANSWER: usize = 32 * 1024;
/// Lines a browser may write at once, and how fast it may go on.
const BURST: f64 = 8.0;
const PER_SEC: f64 = 1.0;

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub seq: u64,
    /// Written at this computer.
    pub here: bool,
    /// The device's name ("" for a line written here).
    pub from: String,
    pub text: String,
    pub at: u64,
}

#[derive(Default)]
struct State {
    lines: VecDeque<Line>,
    last: u64,
    allowance: Option<(f64, Instant)>,
}

#[derive(Default)]
pub struct Chat(Mutex<State>);

/// A text as it may be passed on: no control characters besides line breaks,
/// not too long, and something to say.
pub fn clean(text: &str) -> Option<String> {
    if text.len() > MAX_TEXT {
        return None;
    }
    let text: String = text.chars().filter(|c| *c == '\n' || !c.is_control()).collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

pub fn clean_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_ID && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

impl Chat {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn add(state: &mut State, here: bool, from: &str, text: String) {
        state.last += 1;
        let line = Line { seq: state.last, here, from: from.into(), text, at: super::access::unix_now() };
        state.lines.push_back(line);
        while state.lines.len() > KEPT {
            state.lines.pop_front();
        }
    }

    /// From the browser in control; false when it is nothing to pass on, or
    /// too much.
    pub fn from_browser(&self, device: &str, text: &str, now: Instant) -> bool {
        let Some(text) = clean(text) else { return false };
        let mut state = self.lock();
        let (left, at) = state.allowance.unwrap_or((BURST, now));
        let left = (left + now.duration_since(at).as_secs_f64() * PER_SEC).min(BURST);
        if left < 1.0 {
            state.allowance = Some((left, now));
            return false;
        }
        state.allowance = Some((left - 1.0, now));
        Self::add(&mut state, false, device, text);
        true
    }

    /// From the person here: the text as it is passed on.
    pub fn from_here(&self, text: &str) -> Option<String> {
        let text = clean(text)?;
        Self::add(&mut self.lock(), true, "", text.clone());
        Some(text)
    }

    /// The number of the last line (0: none yet).
    pub fn last(&self) -> u64 {
        self.lock().last
    }

    /// The lines after number `after`, as many as fit an answer.
    pub fn after(&self, after: u64) -> Vec<Line> {
        let mut room = ANSWER;
        self.lock()
            .lines
            .iter()
            .filter(|l| l.seq > after)
            .take_while(|l| {
                // (JSON makes a byte of text up to six.)
                let size = serde_json::to_string(l).map_or(usize::MAX, |t| t.len());
                let fits = size <= room;
                room = room.saturating_sub(size);
                fits
            })
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn lines_are_cleaned_and_bounded() {
        assert_eq!(clean(" a\u{7}b\r\nc ").as_deref(), Some("ab\nc"));
        assert!(clean(" \n\t ").is_none() && clean(&"x".repeat(MAX_TEXT + 1)).is_none());
        assert!(clean_id("a-1") && !clean_id("") && !clean_id("a b") && !clean_id(&"x".repeat(65)));
        let chat = Chat::default();
        for n in 0..KEPT * 2 {
            chat.from_here(&format!("line {n}"));
        }
        assert_eq!(chat.last(), KEPT as u64 * 2);
        assert_eq!(chat.lock().lines.len(), KEPT);
        assert_eq!(chat.after(KEPT as u64 * 2 - 1).len(), 1);
    }

    #[test]
    fn a_browser_cannot_flood_the_window() {
        let chat = Chat::default();
        let now = Instant::now();
        assert_eq!((0..100).filter(|_| chat.from_browser("Chrome", "x", now)).count(), BURST as usize);
        assert!(chat.from_browser("Chrome", "x", now + Duration::from_millis(1500)));
        assert!(!chat.from_browser("Chrome", "x", now + Duration::from_millis(1600)));
    }

    #[test]
    fn an_answer_fits_the_channel() {
        let chat = Chat::default();
        for _ in 0..50 {
            chat.from_here(&"\"\\\n".repeat(MAX_TEXT / 3));
        }
        let mut after = 0;
        let mut seen = 0;
        loop {
            let lines = chat.after(after);
            let Some(last) = lines.last() else { break };
            assert!(serde_json::to_string(&lines).unwrap().len() < 60 * 1024);
            after = last.seq;
            seen += lines.len();
        }
        assert_eq!(seen, 50, "none is left behind");
    }
}
