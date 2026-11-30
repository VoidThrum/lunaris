//! After an upgrade on Linux the running window is the old one: it lacks what
//! the new agent counts on, above all the warning that somebody is in control.
//! So it starts itself again from where it was started (Windows' installer
//! ends it, and starts the new one).

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// So long the new file has to be there: an upgrade is more than one file.
const SETTLED: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Id(u64, u64);

struct Watch {
    path: PathBuf,
    at_start: Id,
    /// Open, so that its number is not given to another file.
    _held: std::fs::File,
    new: Option<(Id, Instant)>,
}

impl Watch {
    fn new(path: PathBuf) -> Option<Self> {
        let held = std::fs::File::open(&path).ok()?;
        let at_start = id(&path)?;
        Some(Self { path, at_start, _held: held, new: None })
    }

    /// Whether another file is there now, and has been for a while.
    fn replaced(&mut self, now: Instant) -> bool {
        match id(&self.path) {
            Some(id) if id != self.at_start => match self.new {
                Some((seen, since)) if seen == id => now.duration_since(since) >= SETTLED,
                _ => {
                    self.new = Some((id, now));
                    false
                }
            },
            _ => {
                self.new = None;
                false
            }
        }
    }
}

#[cfg(unix)]
fn id(path: &Path) -> Option<Id> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let m = std::fs::metadata(path).ok()?;
    (m.is_file() && m.permissions().mode() & 0o111 != 0).then(|| Id(m.dev(), m.ino()))
}

#[cfg(not(unix))]
fn id(_path: &Path) -> Option<Id> {
    None
}

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

/// At the start, while the program's own file is certainly there.
pub fn watch() {
    *WATCH.lock().unwrap_or_else(|e| e.into_inner()) = std::env::current_exe().ok().and_then(Watch::new);
}

pub fn replaced() -> bool {
    WATCH.lock().unwrap_or_else(|e| e.into_inner()).as_mut().is_some_and(|w| w.replaced(Instant::now()))
}

/// Becomes the new program; comes back only when that failed (then it is
/// tried again later).
pub fn start_again(show: bool) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let mut watch = WATCH.lock().unwrap_or_else(|e| e.into_inner());
        let Some(watch) = watch.as_mut() else { return };
        tracing::info!("Starting this program again, from where it is now");
        let mut new = std::process::Command::new(&watch.path);
        if show {
            new.arg("--show");
        }
        let e = new.exec();
        tracing::error!("The new program does not start: {e}");
        watch.new = None;
    }
    #[cfg(not(unix))]
    let _ = show;
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn another_file_that_stays_is_a_new_program() {
        let dir = std::env::temp_dir().join(format!("pholink-renew-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (path, next) = (dir.join("program"), dir.join("program.new"));
        let put = |mode: u32| {
            std::fs::write(&next, "x").unwrap();
            std::fs::set_permissions(&next, std::fs::Permissions::from_mode(mode)).unwrap();
            std::fs::rename(&next, &path).unwrap();
        };
        put(0o755);
        let mut w = Watch::new(path.clone()).unwrap();
        let t = Instant::now();
        assert!(!w.replaced(t) && !w.replaced(t + SETTLED * 2));
        // One that is not to be run, or is gone (being removed), is none.
        put(0o644);
        assert!(!w.replaced(t) && !w.replaced(t + SETTLED * 2));
        let _ = std::fs::remove_file(&path);
        assert!(!w.replaced(t + SETTLED * 2));
        put(0o755);
        let t = t + SETTLED * 3;
        assert!(!w.replaced(t), "not at once");
        assert!(!w.replaced(t + SETTLED / 2));
        assert!(w.replaced(t + SETTLED));
        // Replaced once more meanwhile: it waits for that one. (The old is held
        // open, so that its number is not used again.)
        let _held = std::fs::File::open(&path).unwrap();
        put(0o755);
        assert!(!w.replaced(t + SETTLED));
        assert!(w.replaced(t + SETTLED * 2));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
