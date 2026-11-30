//! What a viewer's mouse and keyboard sent and this computer has not done yet:
//! one session's, and only as long as that session may control.
//!
//! Ending control throws away what waits, here and now: it is not done
//! afterwards. And what waits is bounded, however much is sent: presses,
//! moves, scrolling and text over the bound are dropped; releases have more
//! room, and a viewer that fills that too has its session ended.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};

use crate::input::{InboundPacket, KeyAction, MouseButtonAction};

/// A packet, and the count its position is compared with.
pub(crate) type Item = (InboundPacket, Arc<std::sync::atomic::AtomicU32>);

/// Of one queue (the mouse's, the keyboard's).
pub(crate) const MAX_WAITING: usize = 1024;
/// With the releases.
pub(crate) const MAX_IN_ALL: usize = 4096;
/// Text.
pub(crate) const MAX_BYTES: usize = 256 * 1024;

#[derive(Default)]
struct Waiting {
    items: VecDeque<Item>,
    bytes: usize,
    dropped: bool,
}

#[derive(Default)]
pub(crate) struct Queue {
    waiting: Mutex<Waiting>,
    more: Condvar,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Put {
    Waits,
    Dropped,
    /// The session has to end.
    TooMuch,
}

/// A session's input.
#[derive(Default)]
pub(crate) struct Input {
    ended: AtomicBool,
    pub(crate) mouse: Queue,
    pub(crate) keys: Queue,
    /// Closes the session's connection.
    close: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

fn weight(packet: &InboundPacket) -> usize {
    match packet {
        InboundPacket::Text { text } => text.len(),
        _ => 0,
    }
}

pub(crate) fn is_release(packet: &InboundPacket) -> bool {
    matches!(packet, InboundPacket::MouseButton { action: MouseButtonAction::Release, .. } | InboundPacket::Key { action: KeyAction::Up, .. })
}

impl Input {
    pub(crate) fn alive(&self) -> bool {
        !self.ended.load(Ordering::SeqCst)
    }

    /// Nothing more is done of what this viewer sent. Waits for nobody (what
    /// is being injected at this moment, a key or a few letters, is not
    /// waited for).
    pub(crate) fn end(&self) {
        self.ended.store(true, Ordering::SeqCst);
        for queue in [&self.mouse, &self.keys] {
            // (Under the lock: who looked before it waits for what comes after.)
            *queue.lock() = Waiting::default();
            queue.more.notify_all();
        }
    }

    /// How its connection is closed, for `cut`.
    pub(crate) fn on_cut(&self, close: Box<dyn Fn() + Send + Sync>) {
        let _ = self.close.set(close);
    }

    /// Ends it from this side: what it sends is too much.
    pub(crate) fn cut(&self) {
        self.end();
        if let Some(close) = self.close.get() {
            close();
        }
    }

    pub(crate) fn put(&self, queue: &Queue, item: Item) -> Put {
        let mut waiting = queue.lock();
        if !self.alive() {
            return Put::Dropped;
        }
        // Moves behind each other are one move, also while nobody takes them.
        let item = match waiting.items.pop_back() {
            Some(last) => match crate::bridge::coalesce_mouse_input(last, item) {
                Ok(both) => both,
                Err((last, item)) => {
                    waiting.items.push_back(last);
                    item
                }
            },
            None => item,
        };
        let (n, bytes) = (waiting.items.len(), waiting.bytes + weight(&item.0));
        if n >= MAX_IN_ALL {
            return Put::TooMuch;
        }
        if !is_release(&item.0) && (n >= MAX_WAITING || bytes > MAX_BYTES) {
            if !std::mem::replace(&mut waiting.dropped, true) {
                tracing::warn!("The viewer sends faster than this computer takes it: input was dropped");
            }
            return Put::Dropped;
        }
        waiting.bytes = bytes;
        waiting.items.push_back(item);
        drop(waiting);
        queue.more.notify_one();
        Put::Waits
    }

    /// The next one, or None for good once this ended.
    pub(crate) fn next(&self, queue: &Queue) -> Option<Item> {
        let mut waiting = queue.lock();
        loop {
            if !self.alive() {
                return None;
            }
            if let Some(item) = waiting.take() {
                return Some(item);
            }
            waiting = queue.more.wait(waiting).unwrap_or_else(|p| p.into_inner());
        }
    }

    /// One that is there already.
    pub(crate) fn next_now(&self, queue: &Queue) -> Option<Item> {
        let mut waiting = queue.lock();
        self.alive().then(|| waiting.take()).flatten()
    }
}

impl Queue {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(|p| p.into_inner())
    }

    #[cfg(test)]
    pub(crate) fn holds(&self) -> (usize, usize) {
        let waiting = self.lock();
        (waiting.items.len(), waiting.bytes)
    }
}

impl Waiting {
    fn take(&mut self) -> Option<Item> {
        let item = self.items.pop_front()?;
        self.bytes -= weight(&item.0);
        Some(item)
    }
}

/// What closes a session: its input first and at once, before the one who
/// ended it goes on, then the rest.
pub(crate) fn closes(input: Arc<Input>, then: impl FnOnce() + Send + 'static) -> Box<dyn FnOnce() + Send> {
    Box::new(move || {
        input.end();
        then();
    })
}

/// Ends a session's input however the session ends (also before it began).
pub(crate) struct Ends(pub(crate) Arc<Input>);

impl Drop for Ends {
    fn drop(&mut self) {
        self.0.end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{KeyFlags, KeyModifiers, MouseButton};
    use std::time::{Duration, Instant};

    fn text(n: usize) -> Item {
        (InboundPacket::Text { text: "x".repeat(n) }, Default::default())
    }

    fn key(action: KeyAction) -> Item {
        (InboundPacket::Key { action, modifiers: KeyModifiers::empty(), key: 65, flags: KeyFlags::empty() }, Default::default())
    }

    fn button(action: MouseButtonAction) -> Item {
        (InboundPacket::MouseButton { action, button: MouseButton::Left }, Default::default())
    }

    #[test]
    fn audit_what_waits_when_control_ends_is_thrown_away() {
        let input = Arc::new(Input::default());
        for _ in 0..3 {
            assert_eq!(input.put(&input.keys, text(1000)), Put::Waits);
            input.put(&input.mouse, button(MouseButtonAction::Press));
        }
        assert!(input.next(&input.keys).is_some());
        assert!(input.next_now(&input.mouse).is_some());
        input.end();
        assert!(input.next(&input.keys).is_none() && input.next_now(&input.keys).is_none());
        assert!(input.next(&input.mouse).is_none() && input.next_now(&input.mouse).is_none());
        assert_eq!((input.keys.holds(), input.mouse.holds()), ((0, 0), (0, 0)), "and let go");
        assert_eq!(input.put(&input.keys, text(1)), Put::Dropped, "nor what comes late");
        assert_eq!(input.keys.holds(), (0, 0));
    }

    #[test]
    fn audit_whoever_waits_for_input_hears_of_the_end() {
        for n in 0..200 {
            let input = Arc::new(Input::default());
            let waits = input.clone();
            let thread = std::thread::spawn(move || waits.next(&waits.keys).is_none());
            // (Some wait by then, some do not yet.)
            std::thread::sleep(Duration::from_micros(n * 10));
            input.end();
            let from = Instant::now();
            while !thread.is_finished() {
                assert!(from.elapsed() < Duration::from_secs(5), "still waiting");
                std::thread::yield_now();
            }
            assert!(thread.join().unwrap());
        }
        let input = Arc::new(Input::default());
        drop(Ends(input.clone()));
        assert!(!input.alive());
    }

    #[test]
    fn audit_what_waits_is_bounded() {
        let input = Input::default();
        for _ in 0..100 {
            input.put(&input.keys, text(60_000));
        }
        let (n, bytes) = input.keys.holds();
        assert!(n == 4 && bytes == 240_000, "{n} {bytes}");
        // What was taken makes room again.
        input.next(&input.keys);
        assert_eq!(input.put(&input.keys, text(60_000)), Put::Waits);
        // Presses end before releases do; more of those than fit end the session.
        let input = Input::default();
        for n in 0..MAX_IN_ALL {
            let put = input.put(&input.keys, key(KeyAction::Down));
            assert_eq!(put, if n < MAX_WAITING { Put::Waits } else { Put::Dropped });
        }
        for _ in MAX_WAITING..MAX_IN_ALL {
            assert_eq!(input.put(&input.keys, key(KeyAction::Up)), Put::Waits);
        }
        assert_eq!(input.put(&input.keys, key(KeyAction::Up)), Put::TooMuch);
        let input = Input::default();
        for _ in 0..MAX_IN_ALL {
            input.put(&input.mouse, button(MouseButtonAction::Release));
        }
        assert_eq!(input.put(&input.mouse, button(MouseButtonAction::Release)), Put::TooMuch);
        assert_eq!(input.mouse.holds().0, MAX_IN_ALL);
    }

    /// A mouse that moves a thousand times while nobody takes it waits as one
    /// move, and presses nothing out of the queue.
    #[test]
    fn moves_wait_as_one() {
        let input = Input::default();
        let (seq, start) = (Arc::new(std::sync::atomic::AtomicU32::new(0)), 5u32);
        for n in 0..10_000u32 {
            let at = InboundPacket::MousePosition { x: n as i16, y: 0, reference_width: 1, reference_height: 1, timestamp: start + n };
            assert_eq!(input.put(&input.mouse, (at, seq.clone())), Put::Waits);
        }
        input.put(&input.mouse, button(MouseButtonAction::Press));
        assert_eq!(input.mouse.holds().0, 2);
        assert!(matches!(input.next(&input.mouse), Some((InboundPacket::MousePosition { x: 9999, .. }, _))));
        assert!(matches!(input.next(&input.mouse), Some((InboundPacket::MouseButton { .. }, _))));
    }

    #[test]
    fn too_much_closes_the_session() {
        let (input, closed) = (Input::default(), Arc::new(AtomicBool::new(false)));
        let told = closed.clone();
        input.on_cut(Box::new(move || told.store(true, Ordering::SeqCst)));
        input.cut();
        assert!(!input.alive() && closed.load(Ordering::SeqCst));
    }

    /// Run by hand: how long a packet takes to the thread that does it, here
    /// and through the channel that was used before.
    #[test]
    #[ignore]
    fn audit_latency() {
        for round in 0..3 {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(Instant, Item)>();
            let old = std::thread::spawn(move || {
                let mut took = Vec::new();
                while let Some((at, _)) = rx.blocking_recv() {
                    took.push(at.elapsed());
                }
                took
            });
            let input = Arc::new(Input::default());
            let (taker, sent) = (input.clone(), Arc::new(Mutex::new(Instant::now())));
            let at = sent.clone();
            let new = std::thread::spawn(move || {
                let mut took = Vec::new();
                while taker.next(&taker.keys).is_some() {
                    took.push(at.lock().unwrap().elapsed());
                }
                took
            });
            for _ in 0..2000 {
                std::thread::sleep(Duration::from_millis(1));
                tx.send((Instant::now(), key(KeyAction::Down))).unwrap();
                std::thread::sleep(Duration::from_millis(1));
                *sent.lock().unwrap() = Instant::now();
                input.put(&input.keys, key(KeyAction::Down));
            }
            drop(tx);
            std::thread::sleep(Duration::from_millis(50));
            input.end();
            for (name, thread) in [("before", old), ("now", new)] {
                let mut took = thread.join().unwrap();
                took.sort();
                println!("AUDIT {round} {name}: n={} p50 {:?} p99 {:?} max {:?}", took.len(), took[took.len() / 2], took[took.len() * 99 / 100], took[took.len() - 1]);
            }
        }
    }
}
