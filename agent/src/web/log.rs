//! What happened, for the person at this computer: who was paired, signed in,
//! was in control and for how long, opened a terminal. One JSON object a line,
//! in a file of this user only; nothing on the network reads it.
//!
//! Never what is typed, run, written or copied. And it proves nothing: whoever
//! controls this computer can change the file.
//!
//! It is written by a thread of its own, from a queue with an end: the disk
//! holds up nothing, least of all that somebody is cut off.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// What the person here did, what devices did, and what strangers tried: each
/// in files of its own, so that no one of them can push the others out. Of
/// each the file, the one before it, and how large one becomes.
const FILES: [(&str, &str, u64); 3] = [
    ("access_log.jsonl", "access_log.1.jsonl", 512 * 1024),
    ("access_use.jsonl", "access_use.1.jsonl", 1024 * 1024),
    ("access_strangers.jsonl", "access_strangers.1.jsonl", 64 * 1024),
];
const LARGEST: u64 = 1024 * 1024;

fn file_of(what: &str) -> usize {
    match what {
        "stranger" => 2,
        "signed_in" | "wrong" | "watch" | "watch_end" | "control" | "control_end" | "terminal" | "terminal_end" | "woke" | "woke_other" | "file" => 1,
        _ => 0,
    }
}

const KEPT: u64 = 90 * 24 * 3600;
const QUEUE: usize = 512;
/// What somebody can make happen again and again is written once in this time,
/// with how often it was.
const AGAIN: Duration = Duration::from_secs(60);
/// So many of those are told apart.
const APART: usize = 256;
/// What the window is told at once (its channel's line has 64 KiB).
const TOLD_BYTES: usize = 40 * 1024;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Entry {
    /// Unix seconds.
    pub at: u64,
    /// And millionths: the files are read together, in order.
    pub us: u32,
    /// "paired", "refused", "removed", "signed_in", "wrong", "stranger",
    /// "control", "control_end", "watch", "watch_end", "terminal", "terminal_end", "woke",
    /// "password", "allowed", "lost".
    pub what: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub device: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub address: String,
    /// How long it was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secs: Option<u64>,
    /// How often, where that is more than once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub times: Option<u64>,
    /// What was allowed.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

enum Job {
    Write(Entry),
    #[cfg_attr(not(test), allow(dead_code))]
    Done(std::sync::mpsc::Sender<()>),
}

#[derive(Default)]
struct Often(HashMap<String, (Instant, Entry, u64)>);

impl Often {
    /// What is written now of `entry`: itself, the first time.
    fn first(&mut self, entry: Entry, now: Instant) -> Option<Entry> {
        // (Strangers are one: they have addresses without end.)
        let mut key = if entry.what == "stranger" { entry.what.clone() } else { format!("{} {}", entry.what, entry.device) };
        if !self.0.contains_key(&key) && self.0.len() >= APART {
            key = format!("{} *", entry.what);
        }
        match self.0.get_mut(&key) {
            Some((_, kept, more)) => {
                *more += 1;
                // What is not the same of all is said of none.
                for (kept, new) in [(&mut kept.device, &entry.device), (&mut kept.name, &entry.name), (&mut kept.address, &entry.address), (&mut kept.detail, &entry.detail)] {
                    if kept != new {
                        kept.clear();
                    }
                }
                None
            }
            None => {
                self.0.insert(key, (now, entry.clone(), 0));
                Some(entry)
            }
        }
    }

    /// How often it was since, of those whose time is over.
    fn over(&mut self, now: Instant) -> Vec<Entry> {
        let mut out = Vec::new();
        self.0.retain(|_, (since, entry, more)| {
            if now.duration_since(*since) < AGAIN {
                return true;
            }
            if *more > 0 {
                out.push(Entry { times: Some(*more), ..entry.clone() });
            }
            false
        });
        out
    }
}

pub struct Log {
    dir: Option<PathBuf>,
    tx: Option<SyncSender<Job>>,
    lost: Arc<AtomicU64>,
    /// Waiting to be written.
    waiting: Arc<AtomicU64>,
    often: Mutex<Often>,
    /// The last moment given, in millionths: each one is later than it.
    last: AtomicU64,
}

impl Log {
    /// Beside the config; nowhere without a folder.
    pub fn open(dir: Option<&Path>) -> Arc<Self> {
        let (lost, waiting) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
        let tx = dir.and_then(|dir| {
            let (tx, rx) = sync_channel(QUEUE);
            let (dir, lost, waiting) = (dir.to_path_buf(), lost.clone(), waiting.clone());
            let started = std::thread::Builder::new().name("access-log".into()).spawn(move || write_all(&dir, &rx, &lost, &waiting));
            match started {
                Ok(_) => Some(tx),
                Err(e) => {
                    tracing::warn!("Web: no log is written: {e}");
                    None
                }
            }
        });
        Arc::new(Self { dir: dir.map(Path::to_path_buf), tx, lost, waiting, often: Default::default(), last: AtomicU64::new(0) })
    }

    /// Never waits.
    pub fn put(&self, entry: Entry) {
        let Some(tx) = &self.tx else { return };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_micros() as u64;
        // Later than the last, so that what was put in files of their own is
        // read back in this order (the clock may not have moved).
        let last = self.last.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |last| Some(now.max(last + 1))).unwrap_or(0);
        let at = now.max(last + 1);
        let entry = Entry { at: at / 1_000_000, us: (at % 1_000_000) as u32, ..entry };
        // Half of the queue is for what the person here does.
        let full = file_of(&entry.what) != 0 && self.waiting.load(Ordering::Relaxed) >= QUEUE as u64 / 2;
        self.waiting.fetch_add(1, Ordering::Relaxed);
        if full || tx.try_send(Job::Write(entry)).is_err() {
            self.waiting.fetch_sub(1, Ordering::Relaxed);
            self.lost.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// What a device, or anybody, can make happen without end.
    /// Whether it is written now.
    pub fn often(&self, entry: Entry) -> bool {
        let now = Instant::now();
        let (over, first) = {
            let mut often = self.often.lock().unwrap_or_else(|p| p.into_inner());
            (often.over(now), often.first(entry, now))
        };
        let written = first.is_some();
        over.into_iter().chain(first).for_each(|e| self.put(e));
        written
    }

    /// Looked at now and then: the counts of what happened often.
    pub fn tick(&self) {
        let over = self.often.lock().unwrap_or_else(|p| p.into_inner()).over(Instant::now());
        over.into_iter().for_each(|e| self.put(e));
    }

    /// Begins now and ends when what is returned is dropped.
    pub fn begin(self: &Arc<Self>, what: &'static str, device: &str, name: &str, address: &str) -> Spell {
        let entry = Entry { device: device.into(), name: name.into(), address: address.into(), ..Default::default() };
        let written = self.often(Entry { what: what.into(), ..entry.clone() });
        Spell { log: self.clone(), what, entry, since: Instant::now(), written }
    }

    /// For the person here, the newest first: of `device` ("": of all). Each
    /// kind has a share of its own here, too: what there is much of hides
    /// nothing else. What does not fit is of the oldest.
    pub fn told(&self, device: &str) -> Vec<Entry> {
        let Some(dir) = &self.dir else { return Vec::new() };
        let mut all = Vec::new();
        // (Of the same moment, too: in the order they were written.)
        for (file, old, _) in FILES {
            let mut bytes = 0;
            let kind = entries(&dir.join(old)).into_iter().chain(entries(&dir.join(file))).filter(|e| e.device.starts_with(device));
            let mut kind: Vec<Entry> = kind.collect();
            kind.sort_by_key(|e| (e.at, e.us));
            all.extend(kind.into_iter().rev().take_while(|e| {
                bytes += serde_json::to_string(e).map_or(0, |s| s.len() + 1);
                bytes <= TOLD_BYTES / FILES.len()
            }));
        }
        // (Each kind is the newest first already, which a stable sort keeps.)
        all.sort_by_key(|e| std::cmp::Reverse((e.at, e.us)));
        all
    }

    /// All there is, the newest first.
    #[cfg(test)]
    pub fn read(&self, most: usize) -> Vec<Entry> {
        let Some(dir) = &self.dir else { return Vec::new() };
        let mut all: Vec<Entry> = FILES.iter().flat_map(|(file, old, _)| [old, file]).flat_map(|name| entries(&dir.join(name))).collect();
        all.sort_by_key(|e| (e.at, e.us));
        all.reverse();
        all.truncate(most);
        all
    }

    /// As if a minute had passed.
    #[cfg(test)]
    pub fn forget_often(&self) {
        self.often.lock().unwrap().0.clear();
    }

    #[cfg(test)]
    pub fn written(&self) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.tx.as_ref().unwrap().send(Job::Done(tx)).unwrap();
        rx.recv().unwrap();
    }
}

pub struct Spell {
    log: Arc<Log>,
    what: &'static str,
    entry: Entry,
    since: Instant,
    /// Its beginning is.
    written: bool,
}

impl Drop for Spell {
    fn drop(&mut self) {
        // One of many short ones in a row is counted only; a long one never.
        if !self.written && self.since.elapsed() < AGAIN {
            return;
        }
        self.log.put(Entry { what: format!("{}_end", self.what), secs: Some(self.since.elapsed().as_secs()), ..self.entry.clone() });
    }
}

/// The lines of a file that can be read: one that cannot hides no other.
fn entries(path: &Path) -> Vec<Entry> {
    use std::io::Read;
    let mut bytes = Vec::new();
    // (It may be anybody's who could write here.)
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let Ok(file) = options.open(path) else { return Vec::new() };
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Vec::new();
    }
    if file.take(2 * LARGEST).read_to_end(&mut bytes).is_err() {
        return Vec::new();
    }
    bytes.split(|b| *b == b'\n').filter(|l| !l.is_empty()).filter_map(|l| serde_json::from_slice(l).ok()).collect()
}

fn append(path: &Path, line: &str) -> std::io::Result<u64> {
    let mut options = std::fs::OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Not through a link, and without waiting at what is no file.
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other("not a file"));
    }
    file.write_all(line.as_bytes())?;
    Ok(file.metadata()?.len())
}

/// Without what is older than is kept.
fn forget_old(dir: &Path, now: u64) {
    for name in FILES.iter().flat_map(|(file, old, _)| [old, file]) {
        let path = dir.join(name);
        let all = entries(&path);
        let kept: Vec<&Entry> = all.iter().filter(|e| e.at.saturating_add(KEPT) >= now).collect();
        if all.is_empty() || kept.len() == all.len() {
            continue;
        }
        let text: String = kept.iter().filter_map(|e| serde_json::to_string(e).ok()).map(|l| l + "\n").collect();
        if let Err(e) = crate::pairing::write_private(&path, text.as_bytes()) {
            tracing::warn!("Web: the log could not be shortened: {e}");
        }
    }
}

fn write_all(dir: &Path, rx: &Receiver<Job>, lost: &AtomicU64, waiting: &AtomicU64) {
    const DAY: Duration = Duration::from_secs(24 * 3600);
    let mut failed = false;
    forget_old(dir, super::access::unix_now());
    let mut looked = Instant::now();
    loop {
        let job = match rx.recv_timeout(Duration::from_secs(3600)) {
            Ok(job) => Some(job),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        if looked.elapsed() >= DAY {
            looked = Instant::now();
            forget_old(dir, super::access::unix_now());
        }
        let mut lines = Vec::new();
        let missed = lost.swap(0, Ordering::Relaxed);
        if missed > 0 {
            lines.push(Entry { at: super::access::unix_now(), what: "lost".into(), times: Some(missed), ..Default::default() });
        }
        let done = match job {
            Some(Job::Write(entry)) => {
                waiting.fetch_sub(1, Ordering::Relaxed);
                lines.push(entry);
                None
            }
            Some(Job::Done(done)) => Some(done),
            None => None,
        };
        for entry in lines {
            let Ok(line) = serde_json::to_string(&entry) else { continue };
            let (file, old, largest) = FILES[file_of(&entry.what)];
            match append(&dir.join(file), &(line + "\n")) {
                Ok(size) if size > largest => {
                    let _ = std::fs::rename(dir.join(file), dir.join(old));
                    failed = false;
                }
                Ok(_) => failed = false,
                // (Said once, not for each.)
                Err(e) => {
                    if !std::mem::replace(&mut failed, true) {
                        tracing::warn!("Web: the log cannot be written: {e}");
                    }
                    lost.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        if let Some(done) = done {
            let _ = done.send(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);
    impl Dir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("pholink-log-{}", crate::pairing::to_hex(&crate::pairing::random_bytes(6))));
            std::fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn entry(what: &str, device: &str) -> Entry {
        Entry { what: what.into(), device: device.into(), ..Default::default() }
    }

    #[test]
    fn what_happens_is_kept_for_this_user_only() {
        let dir = Dir::new();
        let log = Log::open(Some(&dir.0));
        drop(log.begin("control", "d1", "Chrome\n{\"what\":\"x\"}", "192.168.1.20"));
        log.written();
        let all = log.read(10);
        assert_eq!(all.iter().map(|e| e.what.as_str()).collect::<Vec<_>>(), ["control_end", "control"]);
        assert_eq!((all[0].secs, all[1].secs), (Some(0), None));
        // A name begins no line of its own.
        assert_eq!(all[1].name, "Chrome\n{\"what\":\"x\"}");
        assert_eq!(std::fs::read_to_string(dir.0.join(FILES[1].0)).unwrap().lines().count(), 2);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(dir.0.join(FILES[1].0)).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // The next run goes on with it.
        drop(log);
        let log = Log::open(Some(&dir.0));
        log.put(entry("paired", "d2"));
        log.written();
        assert_eq!(log.read(10).len(), 3);
        assert_eq!(log.read(1)[0].what, "paired");
        assert_eq!(Log::open(None).read(10), []);
    }

    #[cfg(unix)]
    #[test]
    fn it_is_not_written_through_a_link_nor_held_up() {
        for pipe in [false, true] {
            let dir = Dir::new();
            let other = dir.0.join("other");
            if pipe {
                let name = std::ffi::CString::new(dir.0.join(FILES[0].0).to_str().unwrap()).unwrap();
                assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
            } else {
                std::fs::write(&other, "mine").unwrap();
                std::os::unix::fs::symlink(&other, dir.0.join(FILES[0].0)).unwrap();
            }
            // (Looking for old lines must not wait at a pipe either.)
            if pipe {
                let (tx, rx) = std::sync::mpsc::channel();
                let at = dir.0.clone();
                std::thread::spawn(move || {
                    let log = Log::open(Some(&at));
                    log.put(entry("paired", "d"));
                    log.written();
                    tx.send(log.read(10).len()).unwrap();
                });
                assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(0));
            } else {
                let log = Log::open(Some(&dir.0));
                log.put(entry("paired", "d"));
                log.written();
                assert_eq!(std::fs::read_to_string(&other).unwrap(), "mine");
            }
        }
    }

    #[test]
    fn what_was_not_written_is_counted_and_nobody_waits() {
        let (tx, rx) = sync_channel(QUEUE);
        let log = Log { dir: None, tx: Some(tx), lost: Default::default(), waiting: Default::default(), often: Default::default(), last: AtomicU64::new(0) };
        let began = Instant::now();
        for _ in 0..QUEUE + 7 {
            log.put(entry("paired", "d"));
        }
        assert!(began.elapsed() < Duration::from_secs(2));
        assert_eq!(log.lost.load(Ordering::Relaxed), 7);
        let (dir, lost) = (Dir::new(), log.lost.clone());
        drop(log);
        write_all(&dir.0, &rx, &lost, &Default::default());
        let all = entries(&dir.0.join(FILES[0].0));
        assert_eq!(all.len(), QUEUE + 1);
        assert_eq!((all[0].what.as_str(), all[0].times), ("lost", Some(7)));
    }

    #[test]
    fn the_file_has_an_end() {
        let dir = Dir::new();
        let log = Log::open(Some(&dir.0));
        let long = "x".repeat(8000);
        for i in 0..400 {
            log.put(Entry { name: format!("{i} {long}"), ..entry("paired", "d") });
            if i % 100 == 0 {
                log.written();
            }
        }
        log.written();
        for name in [FILES[0].0, FILES[0].1] {
            assert!(std::fs::metadata(dir.0.join(name)).map_or(0, |m| m.len()) <= FILES[0].2 + 9000, "{name}");
        }
        assert!(log.read(1)[0].name.starts_with("399 "));
        // And what the window is told of it fits into a line of its channel.
        assert!(serde_json::to_string(&log.told("")).unwrap().len() < 60_000);
        assert!(!log.told("").is_empty());
    }

    #[test]
    fn what_is_old_goes() {
        let dir = Dir::new();
        let now = 1_800_000_000;
        let line = |at: u64| serde_json::to_string(&Entry { at, ..entry("paired", "d") }).unwrap();
        std::fs::write(dir.0.join(FILES[0].0), format!("{}\nnonsense\n{}\n", line(now - KEPT - 1), line(now - KEPT))).unwrap();
        std::fs::write(dir.0.join(FILES[0].1), format!("{}\n", line(now - 2 * KEPT))).unwrap();
        forget_old(&dir.0, now);
        assert_eq!(entries(&dir.0.join(FILES[0].0)).iter().map(|e| e.at).collect::<Vec<_>>(), [now - KEPT]);
        assert_eq!(entries(&dir.0.join(FILES[0].1)), []);
    }

    #[test]
    fn what_comes_again_and_again_is_counted() {
        let (mut often, now) = (Often::default(), Instant::now());
        assert!(often.first(entry("wrong", "a"), now).is_some());
        for _ in 0..5 {
            assert!(often.first(entry("wrong", "a"), now).is_none());
        }
        assert!(often.over(now + AGAIN - Duration::from_secs(1)).is_empty());
        let over = often.over(now + AGAIN);
        assert_eq!((over.len(), over[0].times, over[0].device.as_str()), (1, Some(5), "a"));
        assert!(often.first(entry("wrong", "a"), now + AGAIN).is_some());
        // Strangers are one, whatever addresses they have, and it is not said
        // to be one of them.
        let stranger = |i: u32| Entry { address: format!("10.0.0.{i}"), ..entry("stranger", "") };
        assert!(often.first(stranger(0), now).is_some());
        assert!((1..1000).all(|i| often.first(stranger(i), now).is_none()));
        assert!(often.first(entry("signed_in", "b"), now).is_some());
        assert!(often.first(entry("wrong", "b"), now).is_some());
        let all = often.over(now + AGAIN);
        let strangers: Vec<_> = all.iter().filter(|e| e.what == "stranger").collect();
        assert_eq!((strangers.len(), strangers[0].times, strangers[0].address.as_str()), (1, Some(999), ""));
        // And there is an end to it, without naming one for another.
        for i in 0..2000 {
            often.first(entry("woke", &format!("{i}")), now);
        }
        assert!(often.0.len() <= APART + 1);
        let rest = often.over(now + AGAIN).into_iter().find(|e| e.times > Some(1)).unwrap();
        assert_eq!((rest.what.as_str(), rest.device.as_str()), ("woke", ""));
    }

    /// Neither strangers nor a device that comes and goes push out what the
    /// person here did.
    #[test]
    fn nobody_pushes_the_rest_out() {
        let dir = Dir::new();
        let log = Log::open(Some(&dir.0));
        log.put(entry("paired", "d"));
        log.written();
        let long = "x".repeat(4000);
        for (what, n) in [("stranger", 400), ("signed_in", 900)] {
            for i in 0..n {
                log.put(Entry { name: long.clone(), ..entry(what, "e") });
                if i % 50 == 0 {
                    log.written();
                }
            }
        }
        log.written();
        assert!(log.read(100_000).iter().any(|e| e.what == "paired"));
        // There was room in the queue, as it was written meanwhile.
        assert!(!log.read(100_000).iter().any(|e| e.what == "lost"));
        for (file, old, largest) in FILES {
            assert!([file, old].iter().all(|n| std::fs::metadata(dir.0.join(n)).map_or(0, |m| m.len()) <= largest + 5000), "{file}");
        }
        assert!(log.read(100_000).iter().any(|e| e.what == "stranger"));
        // (They are read in the order things happened.)
        assert!(log.read(100_000).windows(2).all(|w| w[0].at >= w[1].at));
    }

    /// What was put one after the other is told in that order, also when the
    /// clock did not move in between (Windows' moves in steps), and in files
    /// of their own.
    #[test]
    fn in_the_order_it_was_put() {
        let dir = Dir::new();
        let log = Log::open(Some(&dir.0));
        let whats = ["paired", "signed_in"];
        for i in 0..200 {
            log.put(Entry { name: i.to_string(), ..entry(whats[i % 2], "d") });
        }
        log.written();
        let names: Vec<String> = log.read(1000).into_iter().rev().map(|e| e.name).collect();
        assert_eq!(names, (0..200).map(|i| i.to_string()).collect::<Vec<_>>());
    }

    /// Nor when it is looked at.
    #[test]
    fn what_there_is_much_of_hides_nothing_else() {
        let dir = Dir::new();
        let log = Log::open(Some(&dir.0));
        log.put(entry("paired", "quiet"));
        log.put(entry("signed_in", "quiet"));
        log.written();
        for i in 0..700 {
            log.put(Entry { name: "n".repeat(48), ..entry(if i % 2 == 0 { "stranger" } else { "signed_in" }, if i % 2 == 0 { "" } else { "loud" }) });
            if i % 50 == 0 {
                log.written();
            }
        }
        log.written();
        let told = log.told("");
        assert!(told.iter().any(|e| e.what == "paired"));
        assert!(told.iter().any(|e| e.what == "stranger") && told.iter().any(|e| e.device == "loud"));
        assert!(told.windows(2).all(|w| (w[0].at, w[0].us) >= (w[1].at, w[1].us)));
        assert!(serde_json::to_string(&told).unwrap().len() < 60_000);
        // What the window sends, and the command.
        for (text, of) in [(r#"{"cmd":"log"}"#, ""), (r#"{"cmd":"log","device":"qui"}"#, "qui")] {
            assert!(matches!(serde_json::from_str(text), Ok(crate::web::control::Request::Log { device }) if device == of), "{text}");
        }
        // Of one device: looked for before anything is left out.
        let quiet: Vec<_> = log.told("qui").into_iter().map(|e| e.what).collect();
        assert_eq!(quiet, ["signed_in", "paired"]);
        assert!(log.told("nobody").is_empty());
        // The newest of each, not the oldest.
        let newest = log.read(1)[0].clone();
        assert!(told.contains(&newest));
    }

    /// Nor do they fill the queue for it.
    #[test]
    fn half_of_the_queue_is_for_the_person_here() {
        let (tx, _rx) = sync_channel(QUEUE);
        let log = Log { dir: None, tx: Some(tx), lost: Default::default(), waiting: Default::default(), often: Default::default(), last: AtomicU64::new(0) };
        for _ in 0..QUEUE {
            log.put(entry("signed_in", "d"));
        }
        assert_eq!(log.lost.swap(0, Ordering::Relaxed), QUEUE as u64 / 2);
        for _ in 0..QUEUE / 2 {
            log.put(entry("removed", "d"));
        }
        assert_eq!(log.lost.load(Ordering::Relaxed), 0);
    }

    /// What is counted together names no computer that only the first was about.
    #[test]
    fn what_is_counted_together_says_only_what_all_have() {
        let (mut often, t) = (Often::default(), Instant::now());
        let woke = |mac: &str| Entry { detail: mac.into(), ..entry("woke_other", "d") };
        assert_eq!(often.first(woke("a"), t).unwrap().detail, "a");
        assert!(often.first(woke("b"), t).is_none());
        let sum = often.over(t + AGAIN);
        assert!(sum.len() == 1 && sum[0].detail.is_empty() && sum[0].device == "d", "{sum:?}");
        assert!(often.first(woke("a"), t).is_some() && often.first(woke("a"), t).is_none());
        assert_eq!(often.over(t + AGAIN)[0].detail, "a");
    }

    /// Short ones in a row are counted; a long one is always written.
    #[test]
    fn taking_control_again_and_again_fills_nothing() {
        let dir = Dir::new();
        let log = Log::open(Some(&dir.0));
        for _ in 0..200 {
            drop(log.begin("control", "d", "Chrome", "192.168.1.20"));
        }
        let mut long = log.begin("control", "d", "Chrome", "192.168.1.20");
        long.since = Instant::now().checked_sub(AGAIN).unwrap();
        drop(long);
        // Another device is not counted with it.
        drop(log.begin("control", "e", "Edge", "192.168.1.21"));
        log.written();
        let all: Vec<_> = log.read(1000).into_iter().rev().map(|e| format!("{} {} {:?}", e.what, e.device, e.secs)).collect();
        assert_eq!(all, ["control d None", "control_end d Some(0)", "control_end d Some(60)", "control e None", "control_end e Some(0)"]);
    }
}
