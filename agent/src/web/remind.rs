//! Nobody is controlled without knowing: a notice when control begins, and
//! every 15 minutes while it lasts. Made here from what the controller writes
//! down at each taking of control, so one of a moment is not missed. A notice
//! waits until the window (pholink-helper) says it showed it. Where none does,
//! on Linux the agent shows it, so closing the tray icon does not silence it.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;

const EVERY: Duration = Duration::from_secs(15 * 60);
/// Away for less than this is not away: neither said again when it is back,
/// nor does the quarter of an hour begin anew.
const GAP: Duration = Duration::from_secs(60);
/// Notices kept (shown ones go first, then those of the device that has most,
/// counted in another of its own); and told the window at once (a line of
/// its channel is 64 KiB).
const KEPT: usize = 256;
const TOLD: usize = 32;
/// How long a window that runs has to show one before the agent does.
#[cfg(any(target_os = "linux", test))]
const PATIENCE: Duration = Duration::from_secs(15);
#[cfg(target_os = "linux")]
const RETRY: Duration = Duration::from_secs(30);

/// Who is in control: the device (its id: a name is the device's own word, and
/// two may have the same) and where it connects from.
pub type Who = (String, Option<IpAddr>);

struct Spell {
    since: Instant,
    said: Instant,
    seen: Instant,
}

#[derive(Default)]
pub struct Reminder(HashMap<Who, Spell>);

impl Reminder {
    /// Who took control since the last time, and who has it now: what is to be
    /// said, and for how many minutes it has been so (0: it began).
    pub fn step(&mut self, began: Vec<Who>, has: Option<Who>, now: Instant) -> Vec<(Who, u64)> {
        self.0.retain(|_, s| now.duration_since(s.seen) < GAP);
        let mut said = Vec::new();
        for who in began.into_iter().chain(has) {
            match self.0.get_mut(&who) {
                Some(spell) => {
                    spell.seen = now;
                    if now.duration_since(spell.said) >= EVERY {
                        spell.said = now;
                        said.push((who, now.duration_since(spell.since).as_secs() / 60));
                    }
                }
                None => {
                    self.0.insert(who.clone(), Spell { since: now, said: now, seen: now });
                    said.push((who, 0));
                }
            }
        }
        said
    }
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub seq: u64,
    pub name: String,
    pub address: String,
    pub minutes: u64,
    /// Times that are not listed on their own, for want of room.
    pub more: u64,
    /// Seconds since it was made.
    pub age: u64,
    #[serde(skip)]
    device: String,
    #[serde(skip)]
    made: Instant,
    #[serde(skip)]
    shown: bool,
}

pub struct Notices {
    /// Of this start of the program: the numbers begin anew with each.
    pub run: String,
    list: Mutex<(u64, VecDeque<Notice>)>,
}

impl Default for Notices {
    fn default() -> Self {
        Self { run: crate::pairing::to_hex(&crate::pairing::random_bytes(8)), list: Default::default() }
    }
}

impl Notices {
    fn lock(&self) -> std::sync::MutexGuard<'_, (u64, VecDeque<Notice>)> {
        self.list.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn add(&self, device: &str, name: String, address: String, minutes: u64, now: Instant) {
        let mut list = self.lock();
        list.0 += 1;
        let notice = Notice { seq: list.0, name, address, minutes, more: 0, age: 0, device: device.into(), made: now, shown: false };
        list.1.push_back(notice);
        while list.1.len() > KEPT {
            make_room(&mut list.1);
        }
    }

    /// What was not shown yet, for the window: of many the newest (old ones
    /// nobody takes must not hide what happens now), in their order.
    pub fn waiting(&self, now: Instant) -> Vec<Notice> {
        let list = self.lock();
        let mut newest: Vec<_> = list.1.iter().rev().filter(|n| !n.shown).take(TOLD).map(|n| Notice { age: now.duration_since(n.made).as_secs(), ..n.clone() }).collect();
        newest.reverse();
        newest
    }

    /// The window showed these; one told by an earlier start of the program
    /// says nothing about this one.
    pub fn shown(&self, run: &str, seqs: &[u64]) {
        if run == self.run {
            self.lock().1.iter_mut().filter(|n| seqs.contains(&n.seq)).for_each(|n| n.shown = true);
        }
    }

    /// What the agent has to show itself, the newest first: where no window runs,
    /// or it did not.
    #[cfg(any(target_os = "linux", test))]
    fn own(&self, attended: bool, now: Instant) -> Option<Notice> {
        let list = self.lock();
        let notice = list.1.iter().rev().find(|n| !n.shown && (!attended || now.duration_since(n.made) >= PATIENCE))?;
        Some(Notice { age: now.duration_since(notice.made).as_secs(), ..notice.clone() })
    }
}

/// One less: a shown one, or the oldest of the device with the most, counted
/// in the newest that device has.
fn make_room(list: &mut VecDeque<Notice>) {
    if let Some(at) = list.iter().position(|n| n.shown) {
        list.remove(at);
        return;
    }
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for n in list.iter() {
        *counts.entry(&n.device).or_default() += 1;
    }
    let Some(most) = counts.into_iter().max_by_key(|(_, n)| *n).map(|(device, _)| device.to_string()) else { return };
    let Some(old) = list.iter().position(|n| n.device == most).and_then(|at| list.remove(at)) else { return };
    if let Some(newest) = list.iter_mut().rev().find(|n| n.device == most) {
        newest.more += old.more + 1;
    }
}

/// Runs as long as the agent does.
pub async fn run(web: std::sync::Arc<super::listener::Web>) {
    #[cfg(target_os = "linux")]
    // Beside each other: a desktop that is slow to answer holds up nothing.
    tokio::join!(watch(&web), show(&web));
    #[cfg(not(target_os = "linux"))]
    watch(&web).await;
}

async fn watch(web: &super::listener::Web) {
    let mut reminder = Reminder::default();
    let mut attended = crate::approval::attended();
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let now = Instant::now();
        let (began, lost) = web.controller.began();
        let has = web.controller.holder();
        let mut said = reminder.step(began, has.clone(), now);
        // A window came or went in the middle: it is said again.
        if crate::approval::attended() != attended {
            attended = !attended;
            if let Some(who) = has.filter(|w| !said.iter().any(|(s, _)| s == w)) {
                said.push((who, 0));
            }
        }
        for (who, minutes) in said {
            let device = who.0.clone();
            let (name, address) = web.who(who);
            tracing::info!("Web: telling the person here that {name} at {address} is in control ({minutes} min)");
            web.notices.add(&device, name, address, minutes, now);
        }
        if lost > 0 {
            tracing::warn!("Web: control was taken from {lost} more addresses than can be listed");
            web.notices.add("", format!("{lost} more"), "?".into(), 0, now);
        }
    }
}

#[cfg(target_os = "linux")]
async fn show(web: &super::listener::Web) {
    let mut quiet = false;
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let Some(notice) = web.notices.own(crate::approval::attended(), Instant::now()) else { continue };
        if send(&notice).await {
            web.notices.shown(&web.notices.run, &[notice.seq]);
            quiet = false;
            continue;
        }
        if !quiet {
            tracing::warn!("Web: no window shows who is in control, and the desktop does not take the notification; trying again");
            quiet = true;
        }
        tokio::time::sleep(RETRY).await;
    }
}

#[cfg(target_os = "linux")]
async fn send(notice: &Notice) -> bool {
    let Notice { name, address, minutes, more, age, .. } = notice;
    let mut text = if *minutes == 0 { format!("{name}, IP {address}") } else { format!("{name}, IP {address}, for {minutes} minutes") };
    if *more > 0 {
        text += &format!(", and {more} more times");
    }
    // (Shown late: it may be over.)
    if *age >= 120 {
        text += &format!(" ({} minutes ago)", age / 60);
    }
    // As arguments, no shell. A name has no markup in it (clean_name).
    let sent = tokio::process::Command::new("/usr/bin/notify-send")
        .args(["--app-name=PhoLink", "--icon=pholink", "--urgency=critical", "--", "PhoLink: this computer is being controlled", &text])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .status();
    matches!(tokio::time::timeout(Duration::from_secs(10), sent).await, Ok(Ok(status)) if status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn who(id: &str) -> Who {
        (id.into(), Some(IpAddr::from([10, 0, 0, 1])))
    }

    #[test]
    fn it_is_said_at_once_and_every_quarter_of_an_hour() {
        let mut r = Reminder::default();
        let t = Instant::now();
        let mut said = Vec::new();
        for s in 0..=31 * 60 {
            said.extend(r.step(vec![], Some(who("a")), t + Duration::from_secs(s)).into_iter().map(|(_, m)| (s / 60, m)));
        }
        assert_eq!(said, [(0, 0), (15, 15), (30, 30)]);
        // Another device, at the same address (and whatever its name): at once.
        let later = t + Duration::from_secs(31 * 60 + 1);
        assert_eq!(r.step(vec![], Some(who("b")), later), [(who("b"), 0)]);
        // The same one from elsewhere, too.
        let elsewhere = ("b".to_string(), Some(IpAddr::from([10, 0, 0, 2])));
        assert_eq!(r.step(vec![], Some(elsewhere.clone()), later), [(elsewhere, 0)]);
        // Really over, and begun again: said again.
        assert_eq!(r.step(vec![], Some(who("b")), later + GAP), [(who("b"), 0)]);
    }

    #[test]
    fn one_of_a_moment_is_said_and_leaving_for_a_moment_hides_nothing() {
        let mut r = Reminder::default();
        let t = Instant::now();
        // Nobody has it any more when this looks.
        assert_eq!(r.step(vec![who("a"), who("b")], None, t), [(who("a"), 0), (who("b"), 0)]);
        // In and out all the time: not said each time, and the quarter runs.
        let mut said = Vec::new();
        for s in 1..=1000 {
            let began = if s % 20 == 0 { vec![who("a")] } else { vec![] };
            said.extend(r.step(began, None, t + Duration::from_secs(s)));
        }
        assert_eq!(said, [(who("a"), 15)]);
    }

    #[test]
    fn a_notice_waits_until_it_was_shown() {
        let n = Notices::default();
        let t = Instant::now();
        n.add("1", "Chrome".into(), "a".into(), 0, t);
        n.add("1", "Chrome".into(), "b".into(), 0, t);
        let seqs = |now| n.waiting(now).iter().map(|n| n.seq).collect::<Vec<_>>();
        // Without a window the agent's own at once; with one, when it does not.
        assert_eq!(n.own(false, t).unwrap().seq, 2);
        assert_eq!(n.own(true, t), None);
        let own = n.own(true, t + PATIENCE).unwrap();
        assert_eq!((own.seq, own.age), (2, PATIENCE.as_secs()));
        // That a window runs shows nothing yet.
        assert_eq!(seqs(t), [1, 2]);
        n.shown("another start", &[1, 2]);
        assert_eq!(seqs(t), [1, 2]);
        n.shown(&n.run, &[2]);
        assert_eq!(seqs(t), [1]);
        assert_eq!(n.own(false, t).unwrap().seq, 1);
        assert_eq!(n.waiting(t + Duration::from_secs(7))[0].age, 7);
        n.shown(&n.run, &[1]);
        assert_eq!((seqs(t), n.own(false, t)), (vec![], None));
        assert_ne!(n.run, Notices::default().run);
    }

    #[test]
    fn many_unshown_ones_do_not_hide_what_happens_now() {
        let n = Notices::default();
        let t = Instant::now();
        for _ in 0..TOLD * 2 {
            n.add("1", "Chrome".into(), "a".into(), 0, t);
        }
        let now = t + Duration::from_secs(3600);
        n.add("2", "new".into(), "b".into(), 0, now);
        let waiting = n.waiting(now);
        let last = waiting.last().unwrap();
        assert_eq!((waiting.len(), last.name.as_str(), last.age), (TOLD, "new", 0));
        assert!(waiting.windows(2).all(|w| w[0].seq < w[1].seq));
        let long = Notice { name: "x".repeat(48), address: "x".repeat(45), more: u64::MAX, ..last.clone() };
        assert!(serde_json::to_string(&vec![long; TOLD]).unwrap().len() < 16 * 1024);
    }

    #[test]
    fn what_was_shown_makes_room_for_what_was_not() {
        let n = Notices::default();
        let t = Instant::now();
        n.add("1", "first".into(), "a".into(), 0, t);
        for _ in 1..KEPT {
            n.add("1", "Chrome".into(), "a".into(), 0, t);
        }
        n.shown(&n.run, &(2..=KEPT as u64).collect::<Vec<_>>());
        for _ in 0..KEPT - 1 {
            n.add("2", "later".into(), "b".into(), 0, t);
        }
        assert_eq!(n.lock().1[0].name, "first");
        assert_eq!(n.lock().1.len(), KEPT);
    }

    /// A device that moves from address to address pushes out only its own,
    /// and they are counted.
    #[test]
    fn a_flood_hides_nobody_else() {
        let n = Notices::default();
        let t = Instant::now();
        n.add("quiet", "quiet".into(), "a".into(), 0, t);
        for _ in 0..KEPT * 3 {
            n.add("noisy", "noisy".into(), "b".into(), 0, t);
        }
        let list = n.lock().1.clone();
        assert_eq!((list.len(), list[0].name.as_str(), list[0].more), (KEPT, "quiet", 0));
        assert_eq!(list.iter().skip(1).map(|n| n.more + 1).sum::<u64>(), KEPT as u64 * 3);
    }
}
