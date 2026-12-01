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
/// Away for less than this is not away: the quarter of an hour does not begin
/// anew.
const GAP: Duration = Duration::from_secs(60);
/// Each connecting is said, but not more often than this of the same (what was
/// said then is still on the screen).
const AGAIN: Duration = Duration::from_secs(10);
/// Notices kept (shown ones go first, then those of the device that has most,
/// counted in another of its own); and told the window at once (a line of
/// its channel is 64 KiB).
const KEPT: usize = 256;
const TOLD: usize = 48;
/// How long a window that runs has to show one before the agent does.
#[cfg(any(target_os = "linux", test))]
const PATIENCE: Duration = Duration::from_secs(5);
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
        let began = began.into_iter().map(|who| (who, true));
        for (who, connected) in began.chain(has.map(|who| (who, false))) {
            match self.0.get_mut(&who) {
                Some(spell) => {
                    spell.seen = now;
                    if now.duration_since(spell.said) >= EVERY {
                        spell.said = now;
                        said.push((who, now.duration_since(spell.since).as_secs() / 60));
                    } else if connected && now.duration_since(spell.said) >= AGAIN {
                        spell.said = now;
                        said.push((who, 0));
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
    /// A terminal is open.
    pub terminal: bool,
    /// It lit up the screen, and controls nothing.
    pub woke: bool,
    /// It had this computer wake another, and controls nothing.
    pub woke_other: bool,
    /// It may only look.
    pub watches: bool,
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
    list: Mutex<Listed>,
}

#[derive(Default)]
struct Listed {
    last: u64,
    list: VecDeque<Notice>,
    /// When a notice of a device was last shown (a count).
    served: HashMap<String, u64>,
    turns: u64,
}

impl Listed {
    /// What was not shown, in the order of showing: in turns, beginning with the
    /// device not heard of for longest, the newest of each. One that makes many
    /// keeps nobody else's waiting.
    fn in_turns(&self, wanted: impl Fn(&Notice) -> bool) -> Vec<&Notice> {
        let mut seen: HashMap<&str, usize> = HashMap::new();
        let mut order: Vec<(usize, u64, &Notice)> = Vec::new();
        for n in self.list.iter().rev().filter(|n| !n.shown && wanted(n)) {
            let round = seen.entry(&n.device).or_default();
            order.push((*round, self.served.get(&n.device).copied().unwrap_or(0), n));
            *round += 1;
        }
        order.sort_by_key(|(round, served, _)| (*round, *served));
        order.into_iter().map(|(_, _, n)| n).collect()
    }

    /// One less: a shown one, or the oldest of the device with the most, counted
    /// in the newest that device has.
    fn make_room(&mut self) {
        if let Some(at) = self.list.iter().position(|n| n.shown) {
            self.list.remove(at);
            return;
        }
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for n in &self.list {
            *counts.entry(&n.device).or_default() += 1;
        }
        let Some(most) = counts.into_iter().max_by_key(|(_, n)| *n).map(|(device, _)| device.to_string()) else { return };
        let Some(old) = self.list.iter().position(|n| n.device == most).and_then(|at| self.list.remove(at)) else { return };
        let Some(at) = self.list.iter().rposition(|n| n.device == most) else { return };
        let Some(mut newest) = self.list.remove(at) else { return };
        newest.more += old.more + 1;
        newest.terminal |= old.terminal;
        // (Control counts for more than the screen.)
        newest.woke &= old.woke;
        newest.woke_other &= old.woke_other;
        newest.watches &= old.watches;
        if newest.seq == self.last {
            // Just made: nobody was told of it yet.
            self.list.insert(at, newest);
        } else {
            // Perhaps being shown just now, without what is counted in it since:
            // that would be taken for shown, too. So it is another.
            self.last += 1;
            newest.seq = self.last;
            self.list.push_back(newest);
        }
    }
}

impl Default for Notices {
    fn default() -> Self {
        Self { run: crate::pairing::to_hex(&crate::pairing::random_bytes(8)), list: Default::default() }
    }
}

impl Notices {
    fn lock(&self) -> std::sync::MutexGuard<'_, Listed> {
        self.list.lock().unwrap_or_else(|p| p.into_inner())
    }

    #[cfg(test)]
    fn add(&self, device: &str, name: String, address: String, minutes: u64, now: Instant) {
        self.put(device, name, address, minutes, false, now);
    }

    /// A terminal was opened.
    pub fn terminal(&self, device: &str, name: String, address: String, now: Instant) {
        self.put(device, name, address, 0, true, now);
    }

    /// The screen was lit up while nobody is in control. Said once a minute of
    /// each device: it may ask every second.
    pub fn woke(&self, device: &str, name: String, address: String, now: Instant) {
        let again = |n: &Notice| n.woke && n.device == device && now.duration_since(n.made) < GAP;
        if !self.lock().list.iter().any(again) {
            self.put_as(device, name, address, 0, (false, true, false), now);
        }
    }

    /// Another computer was woken from here. As seldom said.
    pub fn woke_other(&self, device: &str, name: String, address: String, now: Instant) {
        let again = |n: &Notice| n.woke_other && n.device == device && now.duration_since(n.made) < GAP;
        if !self.lock().list.iter().any(again) {
            self.add_notice(device, name, address, 0, Notice { woke_other: true, ..Notice::of(now) }, now);
        }
    }

    fn put(&self, device: &str, name: String, address: String, minutes: u64, terminal: bool, now: Instant) {
        self.put_as(device, name, address, minutes, (terminal, false, false), now);
    }

    fn put_as(&self, device: &str, name: String, address: String, minutes: u64, (terminal, woke, watches): (bool, bool, bool), now: Instant) {
        self.add_notice(device, name, address, minutes, Notice { terminal, woke, watches, ..Notice::of(now) }, now);
    }

    fn add_notice(&self, device: &str, name: String, address: String, minutes: u64, kind: Notice, now: Instant) {
        let mut listed = self.lock();
        listed.last += 1;
        let notice = Notice { seq: listed.last, name, address, minutes, device: device.into(), made: now, ..kind };
        listed.list.push_back(notice);
        while listed.list.len() > KEPT {
            listed.make_room();
        }
        let Listed { list, served, .. } = &mut *listed;
        served.retain(|device, _| list.iter().any(|n| n.device == *device));
    }

    /// What was not shown yet, for the window, as many as it is told at once
    /// (old ones nobody takes must not hide what happens now).
    pub fn waiting(&self, now: Instant) -> Vec<Notice> {
        let listed = self.lock();
        let mut told: Vec<_> = listed.in_turns(|_| true).into_iter().take(TOLD).map(|n| n.at(now)).collect();
        told.sort_by_key(|n| n.seq);
        told
    }

    /// The window showed these; one told by an earlier start of the program
    /// says nothing about this one.
    pub fn shown(&self, run: &str, seqs: &[u64]) {
        if run != self.run {
            return;
        }
        let Listed { list, served, turns, .. } = &mut *self.lock();
        for n in list.iter_mut().filter(|n| !n.shown && seqs.contains(&n.seq)) {
            n.shown = true;
            *turns += 1;
            served.insert(n.device.clone(), *turns);
        }
    }

    /// What the agent has to show itself: where no window runs, or it did not.
    #[cfg(any(target_os = "linux", test))]
    fn own(&self, attended: bool, now: Instant) -> Option<Notice> {
        let listed = self.lock();
        let late = |n: &Notice| !attended || now.duration_since(n.made) >= PATIENCE;
        let notice = listed.in_turns(late).first()?.at(now);
        Some(notice)
    }
}

impl Notice {
    fn of(now: Instant) -> Notice {
        Notice { seq: 0, name: String::new(), address: String::new(), minutes: 0, more: 0, terminal: false, woke: false, woke_other: false, watches: false, age: 0, device: String::new(), made: now, shown: false }
    }

    fn at(&self, now: Instant) -> Notice {
        Notice { age: now.duration_since(self.made).as_secs(), ..self.clone() }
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
    let mut saved = Instant::now();
    loop {
        if saved.elapsed() >= Duration::from_secs(10) {
            saved = Instant::now();
            web.access.save_again();
            web.access.log.tick();
        }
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
            // (Somebody before them, or not sure: in control.)
            let watches = web.controller.watched() && web.controller.holder().as_ref() == Some(&who);
            let device = who.0.clone();
            let (name, address) = web.who(who);
            tracing::info!("Web: telling the person here that {name} at {address} {} ({minutes} min)", if watches { "looks at the screen" } else { "is in control" });
            web.notices.put_as(&device, name, address, minutes, (web.terminal.is_open(), false, watches), now);
        }
        if lost > 0 {
            tracing::warn!("Web: control was taken from {lost} more addresses than can be listed");
            web.notices.put("", format!("{lost} more"), "?".into(), 0, false, now);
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
    let Notice { name, address, minutes, more, age, terminal, woke, woke_other, watches, .. } = notice;
    let mut text = if *minutes == 0 { format!("{name}, IP {address}") } else { format!("{name}, IP {address}, for {minutes} minutes") };
    if *more > 0 {
        text += &format!(", and {more} more times");
    }
    // (Shown late: it may be over.)
    if *age >= 120 {
        text += &format!(" ({} minutes ago)", age / 60);
    }
    let title = if *woke_other { "PhoLink: another computer was woken from this one" } else if *watches { "PhoLink: this computer's screen is being watched" } else if *woke { "PhoLink: this computer's screen was lit up" } else if *terminal { "PhoLink: a terminal of this computer is open" } else { "PhoLink: this computer is being controlled" };
    // As arguments, no shell. A name has no markup in it (clean_name).
    let sent = tokio::process::Command::new("/usr/bin/notify-send")
        .args(["--app-name=PhoLink", "--icon=pholink", "--urgency=critical", "--", title, &text])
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
    fn who_lights_up_the_screen_is_told_of_once_a_minute() {
        let n = Notices::default();
        let t = Instant::now();
        for s in 0..120 {
            n.woke("a", "Phone".into(), "10.0.0.1".into(), t + Duration::from_secs(s));
        }
        n.woke("b", "Other".into(), "10.0.0.2".into(), t + Duration::from_secs(1));
        let told = n.waiting(t);
        assert_eq!(told.iter().map(|n| (n.name.as_str(), n.woke, n.terminal)).collect::<Vec<_>>(), [("Phone", true, false), ("Phone", true, false), ("Other", true, false)]);
        n.add("a", "Phone".into(), "10.0.0.1".into(), 0, t);
        assert!(n.waiting(t).iter().any(|n| !n.woke), "control is said beside it");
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
    fn each_connecting_is_said() {
        let mut r = Reminder::default();
        let t = Instant::now();
        let at = |s: u64| t + Duration::from_secs(s);
        // Nobody has it any more when this looks.
        assert_eq!(r.step(vec![who("a"), who("b")], None, t), [(who("a"), 0), (who("b"), 0)]);
        // Back after a while, also a short one.
        assert_eq!(r.step(vec![who("a")], Some(who("a")), at(20)), [(who("a"), 0)]);
        // There all the time: nothing new.
        assert_eq!(r.step(vec![], Some(who("a")), at(40)), []);
        // In and out without end: said, but not each time.
        let mut r = Reminder::default();
        let said: usize = (0..100).map(|s| r.step(vec![who("a")], None, at(s)).len()).sum();
        assert_eq!(said, 10);
        // One that is there for a quarter of an hour after that is said to be.
        let minutes: Vec<u64> = (100..100 + 16 * 60).flat_map(|s| r.step(vec![], Some(who("a")), at(s))).map(|(_, m)| m).collect();
        assert_eq!(minutes.len(), 1);
        assert!(minutes[0] >= 15);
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
        assert_eq!(n.lock().list[0].name, "first");
        assert_eq!(n.lock().list.len(), KEPT);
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
        let list = n.lock().list.clone();
        assert_eq!((list.len(), list[0].name.as_str(), list[0].more), (KEPT, "quiet", 0));
        assert_eq!(list.iter().skip(1).map(|n| n.more + 1).sum::<u64>(), KEPT as u64 * 3);
    }

    /// However fast one makes new ones, the others' turns come.
    #[test]
    fn a_flood_keeps_nobody_waiting() {
        let n = Notices::default();
        let t = Instant::now();
        n.add("quiet", "quiet".into(), "a".into(), 0, t);
        n.add("other", "other".into(), "a".into(), 0, t);
        let mut shown = Vec::new();
        for _ in 0..6 {
            for _ in 0..10 {
                n.add("noisy", "noisy".into(), "b".into(), 0, t);
            }
            let next = n.own(false, t).unwrap();
            n.shown(&n.run, &[next.seq]);
            shown.push(next.name);
        }
        assert!(shown[..3].contains(&"quiet".to_string()) && shown[..3].contains(&"other".to_string()), "{shown:?}");
        // The window is told of each, too.
        let n = Notices::default();
        n.add("quiet", "quiet".into(), "a".into(), 0, t);
        for _ in 0..TOLD * 3 {
            n.add("noisy", "noisy".into(), "b".into(), 0, t);
        }
        assert!(n.waiting(t).iter().any(|w| w.name == "quiet"));
    }

    /// What is counted in a notice while it is being shown was not shown.
    #[test]
    fn who_wakes_another_computer_is_told_of_once_a_minute() {
        let n = Notices::default();
        let t = Instant::now();
        for s in 0..120 {
            n.woke_other("a", "Phone".into(), "10.0.0.1".into(), t + Duration::from_secs(s));
        }
        let told = n.waiting(t);
        assert!(told.len() == 2 && told.iter().all(|n| n.woke_other && !n.woke));
    }

    /// Counted together with control, it was control.
    #[test]
    fn looking_hides_no_control() {
        let n = Notices::default();
        let t = Instant::now();
        n.put_as("a", "a".into(), "b".into(), 0, (false, false, false), t);
        for _ in 0..KEPT {
            n.put_as("a", "a".into(), "b".into(), 0, (false, false, true), t);
        }
        let all = n.lock().list.iter().cloned().collect::<Vec<_>>();
        assert!(all.iter().any(|x| x.more > 0 && !x.watches) && all.iter().any(|x| x.watches));
    }

    #[test]
    fn what_is_added_while_it_is_shown_is_not_lost() {
        let n = Notices::default();
        let t = Instant::now();
        for _ in 0..KEPT {
            n.add("noisy", "noisy".into(), "b".into(), 0, t);
        }
        let told = n.waiting(t);
        let newest = told.last().unwrap().seq;
        assert_eq!(newest, KEPT as u64);
        // Another device's takes the room: one of these is counted in the newest.
        n.add("quiet", "quiet".into(), "a".into(), 0, t);
        n.shown(&n.run, &told.iter().map(|n| n.seq).collect::<Vec<_>>());
        let again = n.lock().list.iter().find(|n| n.more > 0).cloned().unwrap();
        assert_eq!((again.more, again.shown, again.name.as_str()), (1, false, "noisy"));
        assert!(again.seq > newest && n.waiting(t).iter().any(|n| n.seq == again.seq));
    }
}
