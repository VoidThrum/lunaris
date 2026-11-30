//! Nobody is controlled without knowing: a notice when control begins, and
//! every 15 minutes while it lasts. Made here from what the controller writes
//! down at each taking of control, so one of a moment is not missed. The window
//! (pholink-helper) shows them; where none runs on Linux, the agent does, so
//! closing the tray icon does not silence them.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;

const EVERY: Duration = Duration::from_secs(15 * 60);
/// Away for less than this is not away: neither said again when it is back,
/// nor does the quarter of an hour begin anew.
const GAP: Duration = Duration::from_secs(60);
const KEPT: usize = 16;
#[cfg(target_os = "linux")]
const RETRY: Duration = Duration::from_secs(30);

/// Who is in control: the device's name and where it connects from.
pub type Who = (String, String);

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
}

/// The last notices, for the window.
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
    fn add(&self, (name, address): Who, minutes: u64) -> Notice {
        let mut list = self.list.lock().unwrap_or_else(|p| p.into_inner());
        list.0 += 1;
        let notice = Notice { seq: list.0, name, address, minutes };
        list.1.push_back(notice.clone());
        while list.1.len() > KEPT {
            list.1.pop_front();
        }
        notice
    }

    pub fn all(&self) -> Vec<Notice> {
        self.list.lock().unwrap_or_else(|p| p.into_inner()).1.iter().cloned().collect()
    }
}

/// What the agent itself has to show, until it was shown.
#[derive(Default)]
pub struct Outbox {
    waiting: VecDeque<Notice>,
    next: Option<Instant>,
    attended: bool,
}

impl Outbox {
    /// `new` notices; `attended`: a window shows them. `has`: the notice of who
    /// is in control now, said again when the window goes away meanwhile.
    pub fn take(&mut self, new: Vec<Notice>, attended: bool, has: Option<Notice>) {
        if attended {
            self.waiting.clear();
            self.next = None;
        } else {
            if self.attended && new.is_empty() {
                self.waiting.extend(has);
            }
            self.waiting.extend(new);
            while self.waiting.len() > KEPT {
                self.waiting.pop_front();
            }
        }
        self.attended = attended;
    }

    /// The next to be shown, if it is time.
    pub fn due(&self, now: Instant) -> Option<&Notice> {
        self.waiting.front().filter(|_| self.next.is_none_or(|at| now >= at))
    }

    /// Shown, or not: then it is tried again.
    pub fn done(&mut self, shown: bool, now: Instant, retry: Duration) {
        if shown {
            self.waiting.pop_front();
            self.next = None;
        } else {
            self.next = Some(now + retry);
        }
    }
}

/// Runs as long as the agent does.
pub async fn run(web: std::sync::Arc<super::listener::Web>) {
    let mut reminder = Reminder::default();
    #[cfg(target_os = "linux")]
    let (mut outbox, mut quiet) = (Outbox::default(), false);
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let began = web.controller.began().into_iter().map(|(device, from)| web.who(device, from)).collect();
        let has = web.in_control();
        let new: Vec<Notice> = reminder
            .step(began, has.clone(), Instant::now())
            .into_iter()
            .map(|(who, minutes)| {
                tracing::info!("Web: telling the person here that {} at {} is in control ({minutes} min)", who.0, who.1);
                web.notices.add(who, minutes)
            })
            .collect();
        #[cfg(target_os = "linux")]
        {
            let has = has.map(|(name, address)| Notice { seq: 0, name, address, minutes: 0 });
            outbox.take(new, crate::approval::attended(), has);
            if let Some(notice) = outbox.due(Instant::now()).cloned() {
                let shown = show(&notice).await;
                if !shown && !quiet {
                    tracing::warn!("Web: no window runs here, and the desktop does not take the notification; trying again");
                }
                quiet = !shown;
                outbox.done(shown, Instant::now(), RETRY);
            }
        }
        #[cfg(not(target_os = "linux"))]
        drop((new, has));
    }
}

#[cfg(target_os = "linux")]
async fn show(notice: &Notice) -> bool {
    let Notice { name, address, minutes, .. } = notice;
    let text = if *minutes == 0 { format!("{name}, IP {address}") } else { format!("{name}, IP {address}, for {minutes} minutes") };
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

    fn who(ip: &str) -> Who {
        ("Chrome".into(), ip.into())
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
        // From elsewhere: at once.
        let later = t + Duration::from_secs(31 * 60 + 1);
        assert_eq!(r.step(vec![], Some(who("b")), later), [(who("b"), 0)]);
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
    fn what_was_not_shown_is_tried_again() {
        let mut o = Outbox::default();
        let t = Instant::now();
        let retry = Duration::from_secs(30);
        let n = |seq| Notice { seq, name: "Chrome".into(), address: "a".into(), minutes: 0 };
        o.take(vec![n(1), n(2)], false, None);
        assert_eq!(o.due(t), Some(&n(1)));
        o.done(false, t, retry);
        assert_eq!(o.due(t + Duration::from_secs(29)), None);
        assert_eq!(o.due(t + retry), Some(&n(1)));
        o.done(true, t + retry, retry);
        assert_eq!(o.due(t + retry), Some(&n(2)));
        // A window runs now: it shows them.
        o.take(vec![], true, Some(n(0)));
        assert_eq!(o.due(t + retry * 9), None);
        // It is closed while somebody is in control: said here, at once and once.
        o.take(vec![], false, Some(n(0)));
        assert_eq!(o.due(t), Some(&n(0)));
        o.done(true, t, retry);
        o.take(vec![], false, Some(n(0)));
        assert_eq!(o.due(t), None);
    }

    #[test]
    fn the_window_is_told_the_last_ones() {
        let notices = Notices::default();
        for _ in 0..KEPT * 2 {
            notices.add(who("a"), 0);
        }
        let all = notices.all();
        assert_eq!((all.len(), all[KEPT - 1].seq), (KEPT, KEPT as u64 * 2));
        assert_ne!(notices.run, Notices::default().run);
    }
}
