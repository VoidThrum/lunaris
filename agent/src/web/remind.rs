//! Nobody is controlled without knowing: a notification when control begins,
//! and every 15 minutes while it lasts. The window (pholink-helper) shows them;
//! where none runs on Linux, the agent does, so closing the tray icon does not
//! silence them.

use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_secs(15 * 60);

/// Who is in control: the device's name and where it connects from.
pub type Who = (String, String);

#[derive(Default)]
pub struct Reminder {
    now: Option<(Who, Instant, Instant)>,
}

impl Reminder {
    /// What is to be said now, if anything: for how many minutes it has been
    /// so (0: it began).
    pub fn due(&mut self, who: Option<Who>, now: Instant) -> Option<(Who, u64)> {
        let Some(who) = who else {
            self.now = None;
            return None;
        };
        match &mut self.now {
            Some((was, since, said)) if *was == who => {
                if now.duration_since(*said) < EVERY {
                    return None;
                }
                *said = now;
                Some((who, now.duration_since(*since).as_secs() / 60))
            }
            _ => {
                self.now = Some((who.clone(), now, now));
                Some((who, 0))
            }
        }
    }
}

/// Runs as long as the agent does.
#[cfg(target_os = "linux")]
pub async fn run(web: std::sync::Arc<super::listener::Web>) {
    let mut reminder = Reminder::default();
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        // (The window has a clock of its own. Where it goes away in the middle,
        // this begins anew, and says so at once.)
        let who = if crate::approval::attended() { None } else { web.in_control() };
        if let Some(((name, address), minutes)) = reminder.due(who, Instant::now()) {
            let text = if minutes == 0 { format!("{name}, IP {address}") } else { format!("{name}, IP {address}, for {minutes} minutes") };
            tracing::info!("Web: telling the desktop who is in control: {text}");
            // As arguments, no shell. A name has no markup in it (clean_name).
            let shown = tokio::process::Command::new("/usr/bin/notify-send")
                .args(["--app-name=PhoLink", "--icon=pholink", "--urgency=critical", "--", "PhoLink: this computer is being controlled", &text])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .kill_on_drop(true)
                .status();
            if !matches!(tokio::time::timeout(Duration::from_secs(10), shown).await, Ok(Ok(s)) if s.success()) {
                tracing::warn!("Web: no window runs here, and the desktop did not take the notification");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_said_at_once_and_every_quarter_of_an_hour() {
        let mut r = Reminder::default();
        let t = Instant::now();
        let min = |n: u64| t + Duration::from_secs(n * 60);
        let one = || Some(("Chrome".to_string(), "100.64.0.9".to_string()));
        assert_eq!(r.due(None, t), None);
        assert_eq!(r.due(one(), t).unwrap().1, 0);
        assert_eq!(r.due(one(), min(14)), None);
        assert_eq!(r.due(one(), min(15)).unwrap().1, 15);
        assert_eq!(r.due(one(), min(16)), None);
        assert_eq!(r.due(one(), min(30)).unwrap().1, 30);
        // From elsewhere, or another device: at once.
        assert_eq!(r.due(Some(("Chrome".into(), "10.0.0.1".into())), min(31)).unwrap().1, 0);
        // It ended and began again.
        assert_eq!(r.due(None, min(32)), None);
        assert_eq!(r.due(one(), min(32)).unwrap().1, 0);
    }
}
