//! A shell of this computer's user on a PTY, for the terminal of the page.
//! What it says is kept in memory only, and never logged. Linux only.
#![cfg_attr(not(target_os = "linux"), allow(dead_code, unused_imports, unused_variables))]

/// Output that may be on its way, not acknowledged.
pub const WINDOW: u64 = 256 * 1024;
/// Largest piece given to the sink.
pub const CHUNK: usize = 16 * 1024;

/// What the one attached is given. `n`: bytes since this attach, this included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Out {
    Replay { data: Vec<u8>, n: u64 },
    Data { data: Vec<u8>, n: u64 },
    Ended,
}

pub use imp::{supported, sweep, Shell};

#[cfg(not(target_os = "linux"))]
mod imp {
    use super::Out;
    use std::sync::Arc;

    pub struct Shell(());

    pub fn supported() -> bool {
        false
    }

    pub fn sweep(state: &std::path::Path) {}

    impl Shell {
        pub fn spawn(cols: u16, rows: u16, state: Option<&std::path::Path>) -> std::io::Result<Arc<Shell>> {
            Err(std::io::ErrorKind::Unsupported.into())
        }
        pub fn input(&self, data: &[u8]) -> bool {
            false
        }
        pub fn resize(&self, cols: u16, rows: u16) {}
        pub fn attach(&self, sink: Box<dyn Fn(Out) + Send + Sync>) -> u64 {
            0
        }
        pub fn ack(&self, attach: u64, n: u64) {}
        pub fn detach(&self, attach: u64) {}
        pub fn screen(&self) -> String {
            String::new()
        }
        pub fn ended(&self) -> bool {
            true
        }
        pub fn kill(&self) {}
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::screen::Screen;
    use super::cgroup::Group;
    use super::procs::{self, Lead, Target, Verdict};
    use super::record::{self, Entry};
    use super::{Out, CHUNK, WINDOW};
    use std::collections::VecDeque;
    use std::ffi::{CStr, CString, OsString};
    use std::io::{Error, ErrorKind, Result};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::sync::{Arc, Condvar, Mutex, MutexGuard};
    use std::time::{Duration, Instant};

    const KEPT: usize = 256 * 1024;
    const QUEUE: usize = 256 * 1024;
    /// Between the two changes of size that make a program draw again.
    const REDRAW: Duration = Duration::from_millis(60);
    /// Looking again at a PTY nobody has open just now.
    const IDLE: Duration = Duration::from_millis(50);
    const HUNT: Duration = Duration::from_millis(1200);
    const KILL: Duration = Duration::from_millis(2600);
    /// How long what is left is gone after when nobody waits for it any more.
    const PURSUE: Duration = Duration::from_secs(60);
    /// For all that earlier runs left, at the start of this one.
    const SWEEP: Duration = Duration::from_secs(5);

    type Sink = Arc<dyn Fn(Out) + Send + Sync>;

    struct Attached {
        id: u64,
        sink: Sink,
        /// Where it is in all output, and where what was said before it ends.
        pos: u64,
        replay_to: u64,
        sent: u64,
        acked: u64,
        redraw: bool,
    }

    struct State {
        kept: VecDeque<u8>,
        /// Bytes ever read; `kept` is the end of them.
        total: u64,
        attached: Option<Attached>,
        last_id: u64,
        size: (u16, u16),
        /// When the size is put back.
        back: Option<Instant>,
        /// A size the screen does not have yet: given to it by whoever works
        /// on it next, as who resizes must not wait for that.
        resized: Option<(u16, u16)>,
    }

    struct Core {
        master: OwnedFd,
        wake: OwnedFd,
        /// What there is to end. Its pid is used only while `reaped` says no.
        target: Target,
        /// Where it is noted until it is known that nothing is left.
        record: Option<(PathBuf, String)>,
        state: Mutex<State>,
        queue: Mutex<VecDeque<u8>>,
        queued: Condvar,
        screen: Mutex<Screen>,
        /// The shell was reaped: its pid may be another's from then on, so
        /// nothing is looked up by it. Held while processes are killed.
        reaped: Mutex<bool>,
        exited: AtomicBool,
        closing: AtomicBool,
    }

    /// Its threads hold only `Core`, so that dropping it ends them.
    pub struct Shell(Arc<Core>);

    pub(super) struct Setup {
        pub shells: Vec<PathBuf>,
        pub home: PathBuf,
        pub user: OsString,
        pub env: Vec<(OsString, OsString)>,
        /// A cgroup of its own, where there can be one.
        pub group: bool,
        pub state: Option<PathBuf>,
    }

    fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
        m.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn check(r: i32) -> Result<i32> {
        if r < 0 { Err(Error::last_os_error()) } else { Ok(r) }
    }

    fn own(r: i32) -> Result<OwnedFd> {
        let fd = check(r)?;
        // SAFETY: just opened, and nobody else's.
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    fn clamp(cols: u16, rows: u16) -> (u16, u16) {
        (cols.clamp(20, 400), rows.clamp(5, 200))
    }

    fn set_size(fd: RawFd, (cols, rows): (u16, u16)) {
        let size = libc::winsize { ws_row: rows, ws_col: cols, ws_xpixel: 0, ws_ypixel: 0 };
        // SAFETY: `size` lives through the call.
        unsafe { libc::ioctl(fd, libc::TIOCSWINSZ, &size) };
    }

    /// Waits for `events`; the first descriptor that has any is true.
    fn poll<const N: usize>(fds: [(RawFd, i16); N], wait: Duration) -> [bool; N] {
        let mut set = fds.map(|(fd, events)| libc::pollfd { fd, events, revents: 0 });
        let ms = wait.as_millis().min(60_000) as i32;
        // SAFETY: `set` lives through the call and has N entries.
        unsafe { libc::poll(set.as_mut_ptr(), N as libc::nfds_t, ms) };
        set.map(|p| p.revents != 0)
    }

    type User = (PathBuf, PathBuf, OsString);

    /// The shell an account may have a terminal with, if any. `listed`:
    /// /etc/shells, as what is not in there is no login shell.
    pub(super) fn login_shell(configured: &Path, listed: &str) -> Option<PathBuf> {
        // (None configured means this one, by passwd(5).)
        let empty = configured.as_os_str().is_empty();
        let shell = if empty { Path::new("/bin/sh") } else { configured };
        // (Some systems list them.)
        let name = shell.file_name()?.to_str()?;
        let none = ["nologin", "false", "true", "sync", "halt", "shutdown"].contains(&name);
        let known = empty || listed.lines().any(|l| l.trim() == shell.as_os_str());
        (!none && known && executable(shell)).then(|| shell.to_path_buf())
    }

    fn executable(shell: &Path) -> bool {
        let may = c(shell).is_ok_and(|s| {
            // SAFETY: `s` lives through the call.
            unsafe { libc::access(s.as_ptr(), libc::X_OK) == 0 }
        });
        shell.is_absolute() && shell.is_file() && may
    }

    #[cfg(test)]
    thread_local! {
        /// The configured shell (None: no entry can be read), and /etc/shells.
        pub(super) static LOGIN: std::cell::RefCell<(Option<PathBuf>, String)> = std::cell::RefCell::new((Some("/bin/sh".into()), "/bin/sh\n".into()));
    }

    /// The user's entry and /etc/shells. (Tests: not whatever the user of this
    /// computer has set up.)
    fn account() -> (Option<User>, String) {
        #[cfg(test)]
        return {
            let (_, dir, user) = passwd().unwrap_or_default();
            let (shell, listed) = LOGIN.with_borrow(|l| l.clone());
            (shell.map(|s| (s, dir, user)), listed)
        };
        #[cfg(not(test))]
        (passwd(), std::fs::read_to_string("/etc/shells").unwrap_or_default())
    }

    /// The user's shell, home and name. None: no terminal of this account.
    fn login() -> Option<User> {
        // SAFETY: no arguments, cannot fail.
        if unsafe { libc::geteuid() == 0 || libc::getuid() == 0 } {
            return None;
        }
        let (user, listed) = account();
        let (shell, dir, name) = user?;
        Some((login_shell(&shell, &listed)?, dir, name))
    }

    pub fn supported() -> bool {
        #[cfg(test)]
        return login().is_some();
        // (Asked for every second by the window, and the entry may come from
        // a server.)
        #[cfg(not(test))]
        {
            static KNOWN: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
            let known = *lock(&KNOWN);
            if let Some((_, is)) = known.filter(|(at, _)| at.elapsed() < Duration::from_secs(30)) {
                return is;
            }
            let is = login().is_some();
            *lock(&KNOWN) = Some((Instant::now(), is));
            is
        }
    }

    /// Kills what shells of an earlier run of this program left (a crash, or
    /// one that could not wait), as it is noted in `state`.
    pub fn sweep(state: &Path) {
        let until = Instant::now() + SWEEP;
        let mut left = Vec::new();
        for entry in record::load(state).into_iter().rev() {
            let target = leftover(&entry);
            let verdict = procs::hunt(&target, HUNT.min(until.saturating_duration_since(Instant::now())));
            if !forget(state, &entry, &target, verdict) {
                left.push((entry, target));
            }
        }
        if left.is_empty() {
            return;
        }
        let state = state.to_path_buf();
        let _ = std::thread::Builder::new().name("shell-sweep".into()).spawn(move || {
            for (entry, target) in left {
                // (Not known: the next start tries again.)
                if !forget(&state, &entry, &target, pursue(&target)) {
                    tracing::warn!("Something an earlier terminal started may be left");
                }
            }
        });
    }

    fn leftover(entry: &Entry) -> Target {
        let lead = if entry.pid > 1 { Lead::Was(entry.pid, entry.started) } else { Lead::None };
        Target::new(entry.tag.as_bytes(), lead, Group::open(&entry.cgroup, &entry.tag), entry.started)
    }

    pub(super) fn forget(state: &Path, entry: &Entry, target: &Target, verdict: Verdict) -> bool {
        // (Replaced by exec, this program still has it as a child.)
        if matches!(verdict, Verdict::Clean | Verdict::Hidden) {
            target.reap();
        }
        if verdict == Verdict::Clean {
            record::remove(state, &entry.tag);
        } else if verdict != Verdict::Left {
            record::faint(state, &entry.tag);
        }
        verdict == Verdict::Clean
    }

    /// Goes on until it is known that nothing is left, for a bounded time.
    fn pursue(target: &Target) -> Verdict {
        pursue_for(target, PURSUE)
    }

    pub(super) fn pursue_for(target: &Target, time: Duration) -> Verdict {
        let until = Instant::now() + time;
        let mut pause = Duration::from_millis(20);
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let verdict = procs::hunt(target, Duration::from_millis(400).min(left));
            if matches!(verdict, Verdict::Clean | Verdict::Hidden) || left.is_zero() {
                return verdict;
            }
            std::thread::sleep(pause.min(left));
            pause = (pause * 2).min(Duration::from_millis(500));
        }
    }

    /// Login shell, home and name of the user, as the system has them.
    fn passwd() -> Option<(PathBuf, PathBuf, OsString)> {
        let mut buf: Vec<libc::c_char> = vec![0; 1024];
        loop {
            // SAFETY: all zero is a valid passwd; the pointers live through
            // the call, and the strings are copied before `buf` goes.
            unsafe {
                let mut entry: libc::passwd = std::mem::zeroed();
                let mut found = std::ptr::null_mut();
                let r = libc::getpwuid_r(libc::getuid(), &mut entry, buf.as_mut_ptr(), buf.len(), &mut found);
                if r == libc::ERANGE && buf.len() < 1 << 20 {
                    buf.resize(buf.len() * 2, 0);
                    continue;
                }
                if r != 0 || found.is_null() {
                    return None;
                }
                let text = |p: *const libc::c_char| match p.is_null() {
                    true => OsString::new(),
                    false => OsString::from_vec(CStr::from_ptr(p).to_bytes().to_vec()),
                };
                return Some((text(entry.pw_shell).into(), text(entry.pw_dir).into(), text(entry.pw_name)));
            }
        }
    }

    /// Variables that are the service's, or another terminal's.
    fn of_the_service(name: &[u8]) -> bool {
        const EXACT: [&str; 18] = [
            "INVOCATION_ID", "JOURNAL_STREAM", "NOTIFY_SOCKET", "MANAGERPID", "MANAGERPIDFDID", "SYSTEMD_EXEC_PID",
            "WATCHDOG_PID", "WATCHDOG_USEC", "MAINPID", "FDSTORE", "MEMORY_PRESSURE_WATCH", "MEMORY_PRESSURE_WRITE",
            "CREDENTIALS_DIRECTORY", "RUNTIME_DIRECTORY", "STATE_DIRECTORY", "COLUMNS", "LINES", "OLDPWD",
        ];
        name.starts_with(b"PHOLINK_") || name.starts_with(b"LISTEN_") || EXACT.iter().any(|e| e.as_bytes() == name)
    }

    fn environment(setup: &Setup, shell: &std::path::Path, tag: &str) -> Vec<OsString> {
        let ours: [(&str, OsString); 8] = [
            ("TERM", "xterm-256color".into()),
            ("COLORTERM", "truecolor".into()),
            ("PHOLINK_TERMINAL", tag.into()),
            ("SHELL", shell.into()),
            ("HOME", setup.home.clone().into()),
            ("PWD", setup.home.clone().into()),
            ("USER", setup.user.clone()),
            ("LOGNAME", setup.user.clone()),
        ];
        // (Started at boot there may be none: letters would come as marks.)
        let spoken = setup.env.iter().any(|(k, v)| !v.is_empty() && ["LANG", "LC_ALL", "LC_CTYPE"].iter().any(|n| k == n));
        let language = (!spoken).then(|| ("LANG".into(), "C.UTF-8".into()));
        let kept = setup.env.iter().filter(|(k, _)| !of_the_service(k.as_bytes()) && !ours.iter().any(|(o, _)| k == o));
        kept.map(|(k, v)| (k.clone(), v.clone()))
            .chain(language)
            .chain(ours.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| ((*k).into(), v.clone())))
            .map(|(mut k, v)| {
                k.push("=");
                k.push(v);
                k
            })
            .collect()
    }

    fn c(text: impl Into<OsString>) -> Result<CString> {
        Ok(CString::new(text.into().into_vec())?)
    }

    /// The master's end and the slave's, neither inherited by others.
    fn open_pty(size: (u16, u16)) -> Result<(OwnedFd, OwnedFd)> {
        // SAFETY: each pointer lives through its call; `name` is ended by the
        // last zero in any case.
        unsafe {
            let master = own(libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC | libc::O_NONBLOCK))?;
            let fd = master.as_raw_fd();
            check(libc::grantpt(fd))?;
            check(libc::unlockpt(fd))?;
            let mut name = [0 as libc::c_char; 128];
            if libc::ptsname_r(fd, name.as_mut_ptr(), name.len() - 1) != 0 {
                return Err(Error::last_os_error());
            }
            let slave = own(libc::open(name.as_ptr(), libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC))?;
            let mut modes: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(slave.as_raw_fd(), &mut modes) == 0 {
                modes.c_iflag |= libc::IUTF8;
                libc::tcsetattr(slave.as_raw_fd(), libc::TCSANOW, &modes);
            }
            set_size(fd, size);
            if slave.as_raw_fd() < 3 {
                return Err(Error::other("standard streams are closed"));
            }
            Ok((master, slave))
        }
    }

    /// Forks the shell onto `slave`: its pid.
    ///
    /// With `group` (a cgroup's folder) it is in there from its first moment.
    fn start(slave: RawFd, group: Option<RawFd>, shells: &[(CString, [*const libc::c_char; 2])], home: &CStr, env: &[*const libc::c_char]) -> Result<i32> {
        // SAFETY: everything the child uses was made before the fork; it
        // allocates nothing, and calls async-signal-safe functions only. All
        // signals are blocked across the fork, so that no handler of ours
        // runs in the child.
        unsafe {
            let mut limit: libc::rlimit = std::mem::zeroed();
            libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit);
            let most = limit.rlim_cur.min(1 << 20) as i32;
            let (mut all, mut before): (libc::sigset_t, libc::sigset_t) = (std::mem::zeroed(), std::mem::zeroed());
            libc::sigfillset(&mut all);
            libc::pthread_sigmask(libc::SIG_SETMASK, &all, &mut before);
            let pid = match group {
                None => libc::fork(),
                // (Flags, then the fifth: the signal at its end, and the last:
                // the cgroup. Without a stack of its own it goes on here.)
                Some(group) => {
                    const CLONE_INTO_CGROUP: u64 = 0x2_0000_0000;
                    let args: [u64; 11] = [CLONE_INTO_CGROUP, 0, 0, 0, libc::SIGCHLD as u64, 0, 0, 0, 0, 0, group as u64];
                    libc::syscall(libc::SYS_clone3, args.as_ptr(), std::mem::size_of_val(&args)) as i32
                }
            };
            if pid != 0 {
                let failed = Error::last_os_error();
                libc::pthread_sigmask(libc::SIG_SETMASK, &before, std::ptr::null_mut());
                return if pid < 0 { Err(failed) } else { Ok(pid) };
            }
            let quit = || libc::_exit(127);
            if libc::setsid() < 0 || libc::ioctl(slave, libc::TIOCSCTTY, 0) < 0 {
                quit();
            }
            for fd in 0..3 {
                if libc::dup2(slave, fd) < 0 {
                    quit();
                }
            }
            if libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) != 0 {
                for fd in 3..most {
                    libc::close(fd);
                }
            }
            // (By the kernel's own call: glibc's passes over 32 and 33, which
            // containers may hand on ignored. All zero is the default.)
            let default = [libc::SIG_DFL; 4];
            for signal in 1..65 {
                libc::syscall(libc::SYS_rt_sigaction, signal, default.as_ptr(), std::ptr::null_mut::<usize>(), 8usize);
            }
            libc::sigemptyset(&mut all);
            libc::sigprocmask(libc::SIG_SETMASK, &all, std::ptr::null_mut());
            if libc::chdir(home.as_ptr()) != 0 {
                libc::chdir(c"/".as_ptr());
            }
            for (path, args) in shells {
                libc::execve(path.as_ptr(), args.as_ptr(), env.as_ptr());
            }
            quit();
            unreachable!("_exit does not come back")
        }
    }

    impl Shell {
        /// `state`: where it is noted, so that a later run finds what is left.
        pub fn spawn(cols: u16, rows: u16, state: Option<&Path>) -> Result<Arc<Shell>> {
            let (shell, dir, user) = login().ok_or_else(|| Error::new(ErrorKind::PermissionDenied, "not of this account"))?;
            let home = std::env::var_os("HOME").filter(|h| !h.is_empty()).map_or(dir, PathBuf::from);
            let shells = vec![shell];
            // Nobody else's, and of this shell alone: programs may hand it on
            // to the desktop, whose services then have it for good.
            let tag = crate::pairing::to_hex(&crate::pairing::random_bytes(16));
            let state = state.map(Path::to_path_buf);
            Self::spawn_with(cols, rows, &tag, Setup { shells, home, user, env: std::env::vars_os().collect(), group: true, state })
        }

        pub(super) fn spawn_with(cols: u16, rows: u16, tag: &str, mut setup: Setup) -> Result<Arc<Shell>> {
            if !supported() {
                return Err(Error::new(ErrorKind::PermissionDenied, "not of this account"));
            }
            if tag.is_empty() {
                return Err(ErrorKind::InvalidInput.into());
            }
            if setup.home.as_os_str().is_empty() {
                setup.home = "/".into();
            }
            setup.shells.retain(|s| executable(s));
            let first = setup.shells.first().ok_or(ErrorKind::NotFound)?.clone();
            let size = clamp(cols, rows);
            let (master, slave) = open_pty(size)?;
            // SAFETY: no pointers.
            let wake = own(unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) })?;

            let mut names = Vec::new();
            for shell in &setup.shells {
                let mut name = OsString::from("-");
                name.push(shell.file_name().unwrap_or_default());
                names.push((c(shell)?, c(name)?));
            }
            let shells: Vec<_> = names.iter().map(|(p, n)| (p.clone(), [n.as_ptr(), std::ptr::null()])).collect();
            let env = environment(&setup, &first, tag).into_iter().map(c).collect::<Result<Vec<_>>>()?;
            let env: Vec<_> = env.iter().map(|e| e.as_ptr()).chain([std::ptr::null()]).collect();
            let home = c(&setup.home)?;
            let mut group = if setup.group { Group::make(tag) } else { None };
            let mut entry = Entry { tag: tag.into(), pid: 0, started: 0, cgroup: group.as_ref().map(|g| g.path.clone()).unwrap_or_default(), faint: false };
            // (Noted before there is anything to find.)
            let note = |entry: &Entry| {
                if let Some(Err(e)) = setup.state.as_ref().map(|s| record::put(s, entry)) {
                    tracing::warn!("The terminal could not be noted in the settings' folder: {e}");
                }
            };
            note(&entry);
            let mut pid = Err(Error::from(ErrorKind::Unsupported));
            if let Some(folder) = group.as_ref().and_then(|g| g.folder().ok()) {
                pid = start(slave.as_raw_fd(), Some(folder.as_raw_fd()), &shells, &home, &env);
            }
            if pid.is_err() {
                if let Some(group) = group.take() {
                    group.remove();
                }
                pid = start(slave.as_raw_fd(), None, &shells, &home, &env);
            }
            let forget = || {
                if let Some(state) = &setup.state {
                    record::remove(state, tag);
                }
            };
            let pid = pid.inspect_err(|_| forget())?;
            drop(slave);
            entry.pid = pid;
            entry.started = procs::started(pid).unwrap_or(0);
            if group.is_none() {
                entry.cgroup.clear();
            }
            note(&entry);

            let target = Target::new(tag.as_bytes(), Lead::Child(pid.into()), group, entry.started);
            let state = State { kept: VecDeque::new(), total: 0, attached: None, last_id: 0, size, back: None, resized: None };
            let core = Arc::new(Core {
                master,
                wake,
                target,
                record: setup.state.clone().map(|s| (s, tag.to_string())),
                state: Mutex::new(state),
                queue: Mutex::default(),
                queued: Condvar::new(),
                screen: Mutex::new(Screen::new(size.0, size.1)),
                reaped: Mutex::new(false),
                exited: AtomicBool::new(false),
                closing: AtomicBool::new(false),
            });
            let run = |name: &str, f: fn(&Core)| {
                let core = core.clone();
                std::thread::Builder::new().name(name.into()).spawn(move || f(&core))
            };
            // (The one that reaps comes first: without it there is no Shell,
            // and the child is ended here.)
            if let Err(e) = run("shell-wait", Core::wait) {
                procs::hunt(&core.target, HUNT);
                // SAFETY: a child of ours not reaped yet.
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                    libc::waitpid(pid, std::ptr::null_mut(), 0);
                }
                core.target.remove_group();
                forget();
                return Err(e);
            }
            let shell = Arc::new(Shell(core.clone()));
            run("shell-read", Core::read)?;
            run("shell-write", Core::write)?;
            Ok(shell)
        }

        /// Typed; false when it was not taken (too much waits, or it ended).
        pub fn input(&self, data: &[u8]) -> bool {
            let mut queue = lock(&self.0.queue);
            if self.ended() || data.len() > QUEUE.saturating_sub(queue.len()) {
                return false;
            }
            queue.extend(data);
            self.0.queued.notify_one();
            true
        }

        pub fn resize(&self, cols: u16, rows: u16) {
            let size = clamp(cols, rows);
            let mut state = lock(&self.0.state);
            state.size = size;
            state.back = None;
            state.resized = Some(size);
            set_size(self.0.master.as_raw_fd(), size);
        }

        /// From now on output goes to `sink`, always from one thread, with
        /// nothing locked. A call to an earlier sink may just be under way.
        pub fn attach(&self, sink: Box<dyn Fn(Out) + Send + Sync>) -> u64 {
            let sink: Sink = Arc::from(sink);
            let mut state = lock(&self.0.state);
            state.last_id += 1;
            let (id, total) = (state.last_id, state.total);
            let pos = total.saturating_sub((state.kept.len() as u64).min(KEPT as u64));
            let redraw = total > 0;
            let old = state.attached.replace(Attached { id, sink, pos, replay_to: total, sent: 0, acked: 0, redraw });
            drop(state);
            // (What goes with it may be a Shell: not under the lock.)
            drop(old);
            self.0.wake();
            id
        }

        pub fn ack(&self, attach: u64, n: u64) {
            let mut state = lock(&self.0.state);
            if let Some(a) = state.attached.as_mut().filter(|a| a.id == attach && n > a.acked && n <= a.sent) {
                a.acked = n;
                drop(state);
                self.0.wake();
            }
        }

        pub fn detach(&self, attach: u64) {
            let mut state = lock(&self.0.state);
            let old = state.attached.take_if(|a| a.id == attach);
            drop(state);
            drop(old);
            self.0.wake();
        }

        /// The visible screen as plain text.
        pub fn screen(&self) -> String {
            self.0.screen().text()
        }

        /// The shell is gone (its last output may still be on its way).
        pub fn ended(&self) -> bool {
            self.0.exited.load(SeqCst)
        }

        /// Kills the shell and all it started, and waits for that, but not
        /// without end: what is left then is gone after by a thread.
        pub fn kill(&self) {
            let until = Instant::now() + KILL;
            while Instant::now() < until {
                let reaped = match self.0.reaped.try_lock() {
                    Ok(reaped) => Some(reaped),
                    Err(std::sync::TryLockError::Poisoned(p)) => Some(p.into_inner()),
                    Err(_) => None,
                };
                if let Some(reaped) = reaped {
                    // (Reaped means also that it is known, or was tried for
                    // long, that nothing is left.)
                    if !*reaped {
                        let left = until.saturating_duration_since(Instant::now());
                        procs::hunt(&self.0.target, HUNT.min(left));
                    }
                    break;
                }
                // The other thread is at it, and has said that it ended.
                if self.ended() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            while !self.ended() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
            if !self.ended() {
                tracing::warn!("The terminal's shell could not be ended in time");
            }
        }
    }

    #[cfg(test)]
    impl Shell {
        pub(super) fn kept(&self) -> usize {
            lock(&self.0.state).kept.len()
        }

        /// How many still hold what the threads work on.
        pub(super) fn held(&self) -> Box<dyn Fn() -> usize> {
            let core = Arc::downgrade(&self.0);
            Box::new(move || core.strong_count())
        }

        pub(super) fn reaped(&self) -> bool {
            *lock(&self.0.reaped)
        }

        /// Stands for the kernel giving the number to another process.
        pub(super) fn becomes(&self, pid: i32) {
            let Lead::Child(number) = &self.0.target.lead else { panic!() };
            number.store(pid, SeqCst);
        }

        pub(super) fn pid(&self) -> i32 {
            self.0.target.child().unwrap()
        }

        /// The folder of its cgroup.
        pub(super) fn group(&self) -> Option<PathBuf> {
            self.0.target.group.as_ref().map(|g| g.dir())
        }

        /// The reader's work on the screen, held up.
        pub(super) fn busy_screen(&self) -> impl Drop + '_ {
            lock(&self.0.screen)
        }
    }

    impl Drop for Shell {
        fn drop(&mut self) {
            self.kill();
            self.0.closing.store(true, SeqCst);
            self.0.notify();
        }
    }

    enum Step {
        Give(Sink, Out),
        /// Read this much (0: nothing now), after waiting at most so long.
        Wait(usize, Duration),
        Done,
    }

    impl Core {
        fn wake(&self) {
            // SAFETY: eight bytes that live through the call.
            unsafe { libc::write(self.wake.as_raw_fd(), (&1u64 as *const u64).cast(), 8) };
        }

        fn notify(&self) {
            self.wake();
            let _queue = lock(&self.queue);
            self.queued.notify_all();
        }

        fn over(&self) -> bool {
            self.exited.load(SeqCst) || self.closing.load(SeqCst)
        }

        /// Waits for the shell's end, kills what it left, and only then reaps:
        /// until then its pid (the session's id) can be nobody else's.
        fn wait(&self) {
            let Some(pid) = self.target.child() else { return };
            let gone = loop {
                // SAFETY: `info` lives through the call.
                let r = unsafe {
                    let mut info: libc::siginfo_t = std::mem::zeroed();
                    libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, libc::WEXITED | libc::WNOWAIT)
                };
                if r == 0 {
                    break false;
                }
                if Error::last_os_error().kind() != ErrorKind::Interrupted {
                    break true; // (reaped by another: the pid says nothing any more)
                }
            };
            let mut reaped = lock(&self.reaped);
            let reap = || {
                if !gone {
                    // SAFETY: a child of ours that ended and was not reaped.
                    unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) };
                }
            };
            let without;
            let target = if gone {
                without = self.target.without_lead();
                &without
            } else {
                &self.target
            };
            let mut verdict = procs::hunt(target, HUNT);
            if matches!(verdict, Verdict::Unknown | Verdict::Left) {
                // Whoever waits for the end is told; this goes on.
                self.exited.store(true, SeqCst);
                self.notify();
                verdict = pursue(target);
            }
            if let (Verdict::Unknown | Verdict::Hidden, Some((state, tag))) = (verdict, &self.record) {
                record::faint(state, tag);
            }
            match verdict {
                Verdict::Clean => {
                    if let Some((state, tag)) = &self.record {
                        record::remove(state, tag);
                    }
                }
                Verdict::Unknown | Verdict::Hidden => tracing::warn!("Whether something started in the terminal is left could not be told"),
                Verdict::Left => tracing::warn!("Something started in the terminal could not be ended"),
            }
            target.remove_group();
            reap();
            *reaped = true;
            drop(reaped);
            self.exited.store(true, SeqCst);
            self.notify();
        }

        /// What is shown, in the size it has by now.
        fn screen(&self) -> MutexGuard<'_, Screen> {
            let mut screen = lock(&self.screen);
            let resized = lock(&self.state).resized.take();
            if let Some((cols, rows)) = resized {
                screen.resize(cols, rows);
            }
            screen
        }

        fn write(&self) {
            let fd = self.master.as_raw_fd();
            loop {
                let chunk: Vec<u8> = {
                    let mut queue = lock(&self.queue);
                    while queue.is_empty() && !self.over() {
                        queue = self.queued.wait(queue).unwrap_or_else(|p| p.into_inner());
                    }
                    queue.iter().take(4096).copied().collect()
                };
                if self.over() {
                    return;
                }
                // SAFETY: `chunk` lives through the call.
                let n = unsafe { libc::write(fd, chunk.as_ptr().cast(), chunk.len()) };
                if n > 0 {
                    // (Only this thread takes from it: it is counted as
                    // waiting until the program's side took it.)
                    let mut queue = lock(&self.queue);
                    let n = (n as usize).min(queue.len());
                    queue.drain(..n);
                } else if !poll([(fd, libc::POLLOUT)], IDLE)[0] {
                    continue;
                } else {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        }

        /// What comes next for the one attached. `drained`: no more output.
        fn step(&self, drained: bool) -> Step {
            let over = self.over();
            let mut guard = lock(&self.state);
            let state = &mut *guard;
            let now = Instant::now();
            let fd = self.master.as_raw_fd();
            if state.back.is_some_and(|at| now >= at) {
                state.back = None;
                set_size(fd, state.size);
            }
            let start = state.total.saturating_sub(state.kept.len() as u64);
            let mut room = CHUNK as u64;
            if let Some(a) = state.attached.as_mut() {
                // The end's last output is not held back by a page that does
                // not answer any more: it would never hear of the end.
                if !over {
                    room = room.min(WINDOW.saturating_sub(a.sent.saturating_sub(a.acked)));
                }
                let replay = a.pos < a.replay_to;
                let until = if replay { a.replay_to } else { state.total };
                let len = room.min(until.saturating_sub(a.pos));
                if len > 0 {
                    let skip = a.pos.saturating_sub(start) as usize;
                    let data: Vec<u8> = state.kept.iter().skip(skip).take(len as usize).copied().collect();
                    a.pos += len;
                    a.sent += len;
                    let n = a.sent;
                    return Step::Give(a.sink.clone(), if replay { Out::Replay { data, n } } else { Out::Data { data, n } });
                }
                if !replay && std::mem::take(&mut a.redraw) && !over {
                    let (cols, rows) = state.size;
                    set_size(fd, (cols, rows - 1));
                    state.back = Some(now + REDRAW);
                }
            }
            if drained {
                return match state.attached.take() {
                    Some(a) => Step::Give(a.sink, Out::Ended),
                    None if self.closing.load(SeqCst) => Step::Done,
                    None => Step::Wait(0, Duration::from_secs(60)),
                };
            }
            let wait = state.back.map_or(Duration::from_secs(60), |at| at.saturating_duration_since(now) + Duration::from_millis(1));
            Step::Wait(room as usize, wait)
        }

        /// Reads, keeps and hands out. Takes output only when the last was
        /// handed out, so that whoever does not acknowledge stops the program.
        fn read(&self) {
            let fd = self.master.as_raw_fd();
            let mut buf = vec![0u8; CHUNK];
            let (mut drained, mut idle) = (false, false);
            // Something that escaped may go on writing: what comes after the
            // end is bounded.
            let mut tail = WINDOW;
            loop {
                let (room, wait) = match self.step(drained) {
                    Step::Give(sink, out) => {
                        sink(out);
                        continue;
                    }
                    Step::Wait(room, wait) => (room, wait),
                    Step::Done => return,
                };
                let over = self.over();
                if !over || drained {
                    let events = if room > 0 && !idle { libc::POLLIN } else { 0 };
                    // (A descriptor of -1 is passed over: one that hung up
                    // would report that whatever is asked.)
                    let pty = if events == 0 { -1 } else { fd };
                    let wait = if idle { wait.min(IDLE) } else { wait };
                    let [woken, ready] = poll([(self.wake.as_raw_fd(), libc::POLLIN), (pty, events)], wait);
                    if woken {
                        let mut count = [0u8; 8];
                        // SAFETY: eight bytes that live through the call.
                        unsafe { libc::read(self.wake.as_raw_fd(), count.as_mut_ptr().cast(), 8) };
                    }
                    if !ready {
                        idle &= woken;
                        continue;
                    }
                }
                let room = room.min(buf.len());
                // SAFETY: `room` is at most what `buf` holds.
                let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), room) };
                let failed = if n < 0 { Error::last_os_error().kind() } else { ErrorKind::Other };
                if let Some(data) = usize::try_from(n).ok().and_then(|n| buf.get(..n)).filter(|d| !d.is_empty()) {
                    self.keep(data);
                    if over {
                        tail = tail.saturating_sub(data.len() as u64);
                        drained = tail == 0;
                    }
                } else if failed != ErrorKind::Interrupted {
                    // Nobody has it open (or nothing is there after all): the
                    // end only when the shell is gone too.
                    drained = over;
                    idle = failed != ErrorKind::WouldBlock;
                }
            }
        }

        fn keep(&self, data: &[u8]) {
            self.screen().feed(data);
            let mut state = lock(&self.state);
            state.kept.extend(data);
            state.total += data.len() as u64;
            // Not what somebody who attached meanwhile was not given yet.
            let start = state.total.saturating_sub(state.kept.len() as u64);
            let given = state.attached.as_ref().map_or(u64::MAX, |a| a.pos).saturating_sub(start);
            let spare = (state.kept.len().saturating_sub(KEPT) as u64).min(given) as usize;
            state.kept.drain(..spare);
        }
    }
}

/// The cgroup a shell has for itself, where this program's own may be divided
/// (pholink.service asks for that: Delegate=). Nothing that runs in it gets out
/// by forking. It has no controllers, so this program may stay where it is.
#[cfg(target_os = "linux")]
mod cgroup {
    use std::fs::File;
    use std::io::{Error, ErrorKind, Read, Result, Seek, SeekFrom, Write};
    use std::os::fd::OwnedFd;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
    use std::path::{Path, PathBuf};

    const ROOT: &str = "/sys/fs/cgroup";
    const NAME: &str = "pholink-shell-";

    pub struct Group {
        /// As /proc/<pid>/cgroup has it.
        pub path: String,
        /// (Open from the beginning: also when there are no descriptors left.)
        kill: File,
        events: File,
    }

    /// /proc/<pid>/cgroup.
    pub fn text(pid: &str) -> Result<String> {
        let mut data = Vec::new();
        File::open(format!("/proc/{pid}/cgroup"))?.take(64 << 10).read_to_end(&mut data)?;
        Ok(String::from_utf8_lossy(&data).into_owned())
    }

    /// Where it is in the one hierarchy (cgroup v2).
    pub fn path(text: &str) -> Option<&str> {
        text.lines().find_map(|l| l.strip_prefix("0::"))
    }

    /// The unit of systemd it belongs to: the path down to its name.
    fn unit(text: &str) -> Option<&str> {
        let old = || text.lines().find_map(|l| l.split_once(":name=systemd:")).map(|l| l.1);
        let path = path(text).filter(|p| *p != "/").or_else(old)?;
        let mut end = path.len();
        while end > 0 {
            let here = path.get(..end)?;
            if [".service", ".scope", ".slice"].iter().any(|s| here.ends_with(s)) {
                return Some(here);
            }
            end = here.rfind('/')?;
        }
        None
    }

    /// Started by a service manager, as a service that is not ours: it may have
    /// been handed a variable of the terminal, but the terminal is not what it
    /// belongs to. (Scopes are what programs of a terminal are put into.)
    pub fn of_another_service(theirs: &str, ours: &str) -> bool {
        unit(theirs).is_some_and(|u| u.ends_with(".service") && Some(u) != unit(ours))
    }

    /// In the same unit, or wherever there are no units.
    pub fn same_unit(theirs: &str, ours: &str) -> bool {
        unit(theirs) == unit(ours)
    }

    fn own(dir: &Path) -> bool {
        // SAFETY: no arguments, cannot fail.
        std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir() && m.uid() == unsafe { libc::getuid() })
    }

    /// The folder of a path as the kernel says it.
    fn folder_of(path: &str) -> Option<PathBuf> {
        // (Above a cgroup namespace's root: "/../x".)
        let whole = path.starts_with('/') && !path.split('/').any(|p| p == ".." || p == ".");
        // SAFETY: the path ends with a zero and `fs` lives through the call.
        let v2 = unsafe {
            let mut fs: libc::statfs = std::mem::zeroed();
            libc::statfs(c"/sys/fs/cgroup".as_ptr(), &mut fs) == 0 && fs.f_type as i64 == libc::CGROUP2_SUPER_MAGIC as i64
        };
        (whole && v2).then(|| Path::new(ROOT).join(path.trim_start_matches('/')))
    }

    impl Group {
        /// A new one in this program's own. None: the system does not let us.
        pub fn make(tag: &str) -> Option<Group> {
            let text = text("self").ok()?;
            let mine = path(&text)?;
            let dir = folder_of(mine)?;
            if !own(&dir) {
                return None;
            }
            let path = format!("{}/{NAME}{tag}", mine.trim_end_matches('/'));
            let dir = dir.join(format!("{NAME}{tag}"));
            std::fs::DirBuilder::new().mode(0o700).create(&dir).ok()?;
            let group = Group::at(path, &dir);
            if group.is_none() {
                let _ = std::fs::remove_dir(&dir);
            }
            group
        }

        /// One of an earlier run. Nothing but what `make` names so, for this tag.
        pub fn open(path: &str, tag: &str) -> Option<Group> {
            let name = path.rsplit_once('/')?.1.strip_prefix(NAME)?;
            let dir = folder_of(path).filter(|d| name == tag && own(d))?;
            Group::at(path.to_string(), &dir)
        }

        fn at(path: String, dir: &Path) -> Option<Group> {
            let kind = std::fs::read_to_string(dir.join("cgroup.type")).ok()?;
            let open = |name: &str, write: bool| {
                std::fs::OpenOptions::new().read(!write).write(write).custom_flags(libc::O_NOFOLLOW).open(dir.join(name)).ok()
            };
            let (kill, events) = (open("cgroup.kill", true)?, open("cgroup.events", false)?);
            (kind.trim() == "domain").then_some(Group { path, kill, events })
        }

        pub fn again(&self) -> Result<Group> {
            Ok(Group { path: self.path.clone(), kill: self.kill.try_clone()?, events: self.events.try_clone()? })
        }

        pub fn dir(&self) -> PathBuf {
            Path::new(ROOT).join(self.path.trim_start_matches('/'))
        }

        pub fn folder(&self) -> Result<OwnedFd> {
            let folder = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(self.dir())?;
            Ok(folder.into())
        }

        pub fn holds(&self, text: &str) -> bool {
            let rest = path(text).and_then(|p| p.strip_prefix(self.path.as_str()));
            rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
        }

        /// Kills all in it at once. Not when this program is in it (somebody
        /// moved it there): then they are looked for one by one.
        pub fn kill(&self) -> Result<()> {
            if text("self").map_or(true, |t| self.holds(&t)) {
                return Err(ErrorKind::PermissionDenied.into());
            }
            (&self.kill).write_all(b"1")
        }

        pub fn populated(&self) -> Result<bool> {
            let mut data = String::new();
            let mut events = &self.events;
            let read = events.seek(SeekFrom::Start(0)).and_then(|_| events.take(4096).read_to_string(&mut data));
            match read {
                // (Removed, and so empty.)
                Err(e) if e.raw_os_error() == Some(libc::ENODEV) => return Ok(false),
                read => read?,
            };
            match data.lines().find_map(|l| l.strip_prefix("populated ")) {
                Some("0") => Ok(false),
                Some("1") => Ok(true),
                _ => Err(Error::from(ErrorKind::InvalidData)),
            }
        }

        /// The folder goes, with those that were made in it.
        pub fn remove(&self) {
            fn clear(dir: &Path, deep: usize, left: &mut usize) {
                if std::fs::remove_dir(dir).is_ok() || deep == 0 {
                    return;
                }
                for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                    if *left == 0 {
                        return;
                    }
                    if entry.file_type().is_ok_and(|t| t.is_dir()) {
                        *left -= 1;
                        clear(&entry.path(), deep - 1, left);
                    }
                }
                let _ = std::fs::remove_dir(dir);
            }
            clear(&self.dir(), 16, &mut 1000);
        }
    }
}

/// Which shells there are, beside the settings, for the run after a crash.
/// Nothing in it makes anything be killed that does not prove to be a shell's.
#[cfg(target_os = "linux")]
mod record {
    use serde::{Deserialize, Serialize};
    use std::io::{Read, Result};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::path::Path;
    use std::sync::Mutex;

    const MOST: usize = 16;
    const SIZE: u64 = 64 * 1024;

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct Entry {
        pub tag: String,
        /// Of the shell, which leads its session, and when it was started.
        pub pid: i32,
        pub started: u64,
        /// "": none of its own.
        pub cgroup: String,
        /// Nobody of it was found, but that is not known for sure: it goes
        /// first when there are too many, and is hunted last.
        #[serde(default)]
        pub faint: bool,
    }

    #[derive(Default, Serialize, Deserialize)]
    struct File {
        boot: String,
        shells: Vec<Entry>,
    }

    static ONE: Mutex<()> = Mutex::new(());

    fn boot() -> String {
        std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap_or_default().trim().to_string()
    }

    /// Only what could be one of ours.
    fn sane(e: &Entry) -> bool {
        let hex = e.tag.len() == 32 && e.tag.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        hex && e.pid >= 0 && e.cgroup.len() <= 4096
    }

    /// None where there is nothing that can be understood.
    fn read(path: &Path) -> Option<File> {
        let file = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path).ok()?;
        let meta = file.metadata().ok()?;
        // SAFETY: no arguments, cannot fail.
        if !meta.is_file() || meta.uid() != unsafe { libc::getuid() } || meta.mode() & 0o022 != 0 {
            return None;
        }
        let mut data = Vec::new();
        file.take(SIZE + 1).read_to_end(&mut data).ok()?;
        let mut all: File = (data.len() as u64 <= SIZE).then(|| serde_json::from_slice(&data).ok())??;
        all.shells.retain(sane);
        Some(all)
    }

    /// Those of this run of the computer.
    pub fn load(path: &Path) -> Vec<Entry> {
        let mut all = read(path).unwrap_or_default();
        if all.boot.is_empty() || all.boot != boot() {
            all.shells.clear();
        }
        let more = all.shells.len().saturating_sub(MOST);
        all.shells.drain(..more);
        all.shells
    }

    fn change(path: &Path, f: impl FnOnce(&mut Vec<Entry>)) -> Result<()> {
        let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
        let mut shells = load(path);
        f(&mut shells);
        shells.sort_by_key(|s| !s.faint);
        let more = shells.len().saturating_sub(MOST);
        shells.drain(..more);
        let data = serde_json::to_vec(&File { boot: boot(), shells })?;
        crate::pairing::write_private(path, &data)
    }

    pub fn put(path: &Path, entry: &Entry) -> Result<()> {
        change(path, |shells| {
            shells.retain(|s| s.tag != entry.tag);
            shells.push(entry.clone());
        })
    }

    pub fn faint(path: &Path, tag: &str) {
        let _ = change(path, |shells| shells.iter_mut().filter(|s| s.tag == tag).for_each(|s| s.faint = true));
    }

    pub fn remove(path: &Path, tag: &str) {
        if let Err(e) = change(path, |shells| shells.retain(|s| s.tag != tag)) {
            tracing::warn!("The note of an ended terminal could not be removed: {e}");
        }
    }
}

/// Finding and killing what a shell started.
#[cfg(target_os = "linux")]
mod procs {
    use super::cgroup::{self, Group};
    use std::collections::HashSet;
    use std::io::{ErrorKind, Read};
    use std::sync::atomic::{AtomicI32, Ordering::SeqCst};
    use std::time::{Duration, Instant};

    /// What a program has to end by itself.
    const GRACE: Duration = Duration::from_millis(200);
    /// Looks that find nobody, spread over this, where it cannot be known.
    const SPREAD: Duration = Duration::from_millis(150);

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Verdict {
        /// Nobody is left, and nobody can have been missed.
        Clean,
        /// As far as /proc shows them: looking again would tell no more.
        Hidden,
        /// Nobody was found, but somebody may have been missed.
        Unknown,
        Left,
    }

    /// The shell itself, who leads its session.
    pub enum Lead {
        None,
        /// A child not reaped: the number is nobody else's.
        Child(AtomicI32),
        /// One that was started then, by an earlier run.
        Was(i32, u64),
    }

    pub struct Target {
        /// The variable all it starts have.
        entry: Vec<u8>,
        pub lead: Lead,
        pub group: Option<Group>,
        /// When it was started: what is older is not of it.
        since: u64,
        /// This program's cgroup.
        unit: String,
    }

    impl Target {
        pub fn new(tag: &[u8], lead: Lead, group: Option<Group>, since: u64) -> Target {
            let entry = [b"PHOLINK_TERMINAL=", tag].concat();
            Target { entry, lead, group, since, unit: cgroup::text("self").unwrap_or_default() }
        }

        pub fn child(&self) -> Option<i32> {
            match &self.lead {
                Lead::Child(pid) => Some(pid.load(SeqCst)),
                _ => None,
            }
        }

        pub fn remove_group(&self) {
            if let Some(group) = &self.group {
                group.remove();
            }
        }

        /// The shell's number says nothing any more.
        pub fn without_lead(&self) -> Target {
            let group = self.group.as_ref().and_then(|g| g.again().ok());
            Target { entry: self.entry.clone(), lead: Lead::None, group, since: self.since, unit: self.unit.clone() }
        }

        /// A shell of an earlier run that is still this process's child.
        pub fn reap(&self) {
            if let Lead::Was(pid, started) = self.lead {
                if stat(pid).is_ok_and(|s| s.zombie && s.started == started && s.ppid == std::process::id() as i32) {
                    // SAFETY: plain numbers and a null pointer, which is allowed.
                    unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) };
                }
            }
        }

        /// Whether `session` is the shell's now. Its number is used again only
        /// when it and all of its session are gone.
        fn leads(&self, session: i32) -> bool {
            match &self.lead {
                Lead::None => false,
                Lead::Child(pid) => pid.load(SeqCst) == session,
                Lead::Was(pid, started) => {
                    let (pid, started) = (*pid, *started);
                    pid == session
                        && stat(pid).is_ok_and(|s| {
                            let ours = s.zombie && s.ppid == std::process::id() as i32;
                            s.started == started && (ours || self.tagged(pid).unwrap_or(false))
                        })
                }
            }
        }

        fn tagged(&self, pid: i32) -> std::io::Result<bool> {
            Ok(read(pid, "environ")?.split(|b| *b == 0).any(|v| v == self.entry))
        }
    }

    struct Stat {
        zombie: bool,
        ppid: i32,
        session: i32,
        started: u64,
    }

    fn read(pid: i32, what: &str) -> std::io::Result<Vec<u8>> {
        let mut data = Vec::new();
        std::fs::File::open(format!("/proc/{pid}/{what}"))?.take(8 << 20).read_to_end(&mut data)?;
        Ok(data)
    }

    fn stat(pid: i32) -> std::io::Result<Stat> {
        parse(&read(pid, "stat")?).ok_or(ErrorKind::InvalidData.into())
    }

    pub fn started(pid: i32) -> Option<u64> {
        stat(pid).ok().map(|s| s.started)
    }

    fn parse(stat: &[u8]) -> Option<Stat> {
        // (The name, in brackets, may hold anything.)
        let text = String::from_utf8_lossy(stat);
        let fields: Vec<&str> = text.get(text.rfind(')')? + 1..)?.split_whitespace().collect();
        let number = |i: usize| fields.get(i).and_then(|f| f.parse::<i64>().ok());
        Some(Stat {
            zombie: matches!(*fields.first()?, "Z" | "X" | "x"),
            ppid: i32::try_from(number(1)?).ok()?,
            session: i32::try_from(number(3)?).ok()?,
            started: fields.get(19)?.parse().ok()?,
        })
    }

    /// Real user id (the folder's owner is root for what hides its memory).
    fn uid(status: &[u8]) -> Option<u32> {
        let text = String::from_utf8_lossy(status);
        text.lines().find_map(|l| l.strip_prefix("Uid:"))?.split_whitespace().next()?.parse().ok()
    }

    /// A process of ours that belongs to the shell: when it was started. Err:
    /// cannot be told now.
    fn belongs(pid: i32, target: &Target) -> std::io::Result<Option<u64>> {
        // (Hidden: another's, by the hidepid of /proc.)
        let gone = |e: std::io::Error| match e.raw_os_error() {
            Some(libc::ENOENT | libc::ESRCH | libc::EPERM | libc::EACCES) => Ok(None),
            _ => Err(e),
        };
        let stat = match read(pid, "stat") {
            Ok(stat) => stat,
            Err(e) => return gone(e),
        };
        let Some(stat) = parse(&stat) else { return Ok(None) };
        // A process whose first thread ended lives on in the others.
        if stat.zombie && std::fs::read_dir(format!("/proc/{pid}/task")).map_or(0, |t| t.count()) < 2 {
            return Ok(None);
        }
        let status = match read(pid, "status") {
            Ok(status) => status,
            Err(e) => return gone(e),
        };
        // SAFETY: no arguments, cannot fail.
        if uid(&status) != Some(unsafe { libc::getuid() }) {
            return Ok(None);
        }
        if target.leads(stat.session) || target.child() == Some(pid) {
            return Ok(Some(stat.started));
        }
        if let Some(group) = &target.group {
            match cgroup::text(&pid.to_string()) {
                Ok(text) if group.holds(&text) => return Ok(Some(stat.started)),
                Ok(_) => {}
                Err(e) => return gone(e),
            }
        }
        match target.tagged(pid) {
            Ok(false) => Ok(None),
            Ok(true) => match cgroup::text(&pid.to_string()) {
                Ok(text) => Ok((!cgroup::of_another_service(&text, &target.unit)).then_some(stat.started)),
                Err(e) => gone(e),
            },
            // One that hides its memory. With a cgroup it was asked for
            // above; without, it may be of the shell if it is as young.
            Err(e) if e.kind() == ErrorKind::PermissionDenied => {
                let outside = || cgroup::text(&pid.to_string()).is_ok_and(|t| !cgroup::same_unit(&t, &target.unit));
                match target.group.is_some() || stat.started < target.since || outside() {
                    true => Ok(None),
                    false => Err(e),
                }
            }
            Err(e) => gone(e),
        }
    }

    /// This process and those that started it: never killed.
    pub(super) struct Line {
        pids: HashSet<i32>,
        /// Where one of them is hidden from us, those above it are not known:
        /// nobody as old as this process is killed then.
        whole: bool,
        began: u64,
    }

    impl Line {
        /// `look`: the parent of one, and when it was started. Err: not even
        /// this process can be looked at, and then nobody is killed.
        pub(super) fn of(me: i32, look: impl Fn(i32) -> std::io::Result<(i32, u64)>) -> std::io::Result<Line> {
            let (mut pid, began) = look(me)?;
            let mut line = Line { pids: HashSet::from([0, 1, me]), whole: true, began };
            while line.pids.insert(pid) {
                match look(pid) {
                    Ok((parent, _)) => pid = parent,
                    Err(e) => match e.raw_os_error() {
                        Some(libc::ENOENT | libc::ESRCH | libc::EPERM | libc::EACCES) => {
                            line.whole = false;
                            break;
                        }
                        // (Out of descriptors, say.)
                        _ => return Err(e),
                    },
                }
            }
            Ok(line)
        }

        pub(super) fn has(&self, pid: i32) -> bool {
            self.pids.contains(&pid)
        }

        /// Whether it could be one of them, hidden or not.
        pub(super) fn may_have(&self, pid: i32, started: u64) -> bool {
            self.has(pid) || !self.whole && started <= self.began
        }
    }

    fn ourselves() -> std::io::Result<Line> {
        Line::of(std::process::id() as i32, |pid| stat(pid).map(|s| (s.ppid, s.started)))
    }

    /// No hidepid that concerns us.
    pub(super) fn shows_all() -> bool {
        stat(1).is_ok()
    }

    /// The number the last new process got.
    fn newest() -> Option<i32> {
        let text = std::fs::read_to_string("/proc/sys/kernel/ns_last_pid").or_else(|_| std::fs::read_to_string("/proc/loadavg"));
        text.ok()?.split_whitespace().last()?.parse().ok()
    }

    /// What one look at all processes told.
    #[derive(Debug, Default)]
    pub(super) struct Seen {
        pub found: Vec<(i32, u64)>,
        /// One that belongs to it, but is (or may be) this process or one that
        /// started it: not killed, and so left.
        pub spared: bool,
        /// One that could not be looked at: it may belong to it.
        pub unreadable: bool,
        /// Nobody was born meanwhile, so that nobody was missed.
        pub quiet: bool,
    }

    /// Err: /proc could not be read through.
    pub(super) fn scan(target: &Target, line: &Line) -> std::io::Result<Seen> {
        let (mut seen, before) = (Seen::default(), newest());
        for dir in std::fs::read_dir("/proc")? {
            let Some(pid) = dir?.file_name().to_str().and_then(|n| n.parse::<i32>().ok()) else { continue };
            match belongs(pid, target) {
                Ok(Some(started)) if line.may_have(pid, started) => seen.spared = true,
                Ok(Some(started)) => seen.found.push((pid, started)),
                Ok(None) => {}
                // (This process and its parents are looked at for their
                // being spared only.)
                Err(_) if line.has(pid) => {}
                Err(_) => seen.unreadable = true,
            }
        }
        seen.quiet = before.is_some() && before == newest();
        Ok(seen)
    }

    /// Signals exactly the process that was found (`started`; None: whichever
    /// has the number now, if it belongs to the shell): it is held by a
    /// descriptor and looked at again, as the number may be another's by now.
    fn signal(pid: i32, started: Option<u64>, signal: i32, target: &Target, line: &Line) {
        // SAFETY: plain numbers and a null pointer, which is allowed there.
        unsafe {
            let fd = libc::syscall(libc::SYS_pidfd_open, pid, 0) as i32;
            // (What has no descriptor may be a thread, or gone: only one that
            // was found by its folder in /proc is signalled without.)
            if fd < 0 && (started.is_none() || std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)) {
                return;
            }
            let theirs = belongs(pid, target);
            if matches!(theirs, Ok(Some(s)) if started.is_none_or(|t| s == t) && !line.may_have(pid, s)) {
                // (Without descriptors of processes, an old kernel: what is
                // left is the moment since that look.)
                let sent = fd >= 0
                    && libc::syscall(libc::SYS_pidfd_send_signal, fd, signal, std::ptr::null::<libc::siginfo_t>(), 0) == 0;
                if !sent && (fd < 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOSYS)) {
                    libc::kill(pid, signal);
                }
            }
            if fd >= 0 {
                libc::close(fd);
            }
        }
    }

    /// Those that live only until they made the next one are gone before a
    /// scan comes to them. But numbers are given in order: the newest is
    /// looked at until one of them is hit.
    fn chase(target: &Target, line: &Line, time: Duration) {
        let began = Instant::now();
        // (As in `hunt`: an earlier shell comes last.)
        let lead = if let Lead::Was(pid, _) = target.lead { pid } else { 0 };
        while began.elapsed() < time {
            let Some(last) = newest() else { return };
            for pid in last..last.saturating_add(4) {
                if pid > 1 && pid != lead && !line.has(pid) {
                    signal(pid, None, libc::SIGKILL, target, line);
                }
            }
        }
    }

    /// Kills what has the tag, what is in the session of the shell, and all of
    /// its cgroup.
    pub fn hunt(target: &Target, limit: Duration) -> Verdict {
        let began = Instant::now();
        let mut asked = HashSet::new();
        // Twice nobody, as belonging is looked up for one after the other.
        let mut known = 0;
        let mut clean: Option<Instant> = None;
        let mut looks = 0;
        loop {
            let late = began.elapsed() >= GRACE;
            if let Some(group) = target.group.as_ref().filter(|_| late) {
                let _ = group.kill();
            }
            let empty = target.group.as_ref().is_none_or(|g| matches!(g.populated(), Ok(false)));
            let line = ourselves();
            let seen = line.as_ref().map_err(|e| e.kind().into()).and_then(|line| scan(target, line));
            let verdict = match seen {
                Ok(Seen { found, spared: false, unreadable, quiet }) if found.is_empty() && empty => {
                    looks += 1;
                    // (An empty cgroup is the kernel's word: nobody was missed in it,
                    // however many are born elsewhere meanwhile.)
                    known = if (quiet || target.group.is_some()) && !unreadable { known + 1 } else { 0 };
                    let since = *clean.get_or_insert_with(Instant::now);
                    if known == 2 {
                        target.remove_group();
                        // (Where /proc hides others, it also hides those of
                        // ours that hide their memory. Not in a cgroup.)
                        return if target.group.is_some() || shows_all() { Verdict::Clean } else { Verdict::Hidden };
                    }
                    if looks > 4 && late && since.elapsed() >= SPREAD && began.elapsed() >= GRACE + SPREAD {
                        return Verdict::Unknown;
                    }
                    if let (Ok(line), true, false) = (&line, late, quiet) {
                        chase(target, line, Duration::from_millis(15));
                    }
                    Verdict::Unknown
                }
                Ok(Seen { mut found, .. }) => {
                    (known, clean, looks) = (0, None, 0);
                    // The proof that a session is an earlier shell's goes with
                    // that shell: it is the last.
                    if let Lead::Was(pid, _) = target.lead {
                        if found.len() > 1 {
                            found.retain(|f| f.0 != pid);
                        }
                    }
                    if let Ok(line) = &line {
                        for (pid, started) in found {
                            if late {
                                signal(pid, Some(started), libc::SIGKILL, target, line);
                            } else if asked.insert((pid, started)) {
                                signal(pid, Some(started), libc::SIGHUP, target, line);
                            }
                        }
                        if late {
                            chase(target, line, Duration::from_millis(20));
                        }
                    }
                    Verdict::Left
                }
                Err(_) => {
                    (known, clean, looks) = (0, None, 0);
                    // (Out of descriptors, say: at least the shell itself.)
                    if let Some(pid) = target.child().filter(|_| late) {
                        // SAFETY: a child of ours, not reaped.
                        unsafe { libc::kill(pid, libc::SIGKILL) };
                    }
                    Verdict::Left
                }
            };
            if began.elapsed() >= limit {
                return verdict;
            }
            if clean.is_none() || verdict == Verdict::Unknown && known == 0 {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

/// What a terminal would show, as text: for the person here. Programs send
/// what they like, so it keeps nothing of a size they choose and indexes
/// nothing unchecked. (alacritty_terminal 0.26 does not: an OSC string and the
/// combining characters of a cell grow there without end.)
#[cfg(any(target_os = "linux", test))]
mod screen {
    /// (JSON makes a quote two bytes; a line of the window's channel is 64 KiB.)
    const TEXT: usize = 24 * 1024;
    const PARAMS: usize = 16;
    const LINES: &str = "◆▒␉␌␍␊°±␤␋┘┐┌└┼⎺⎻─⎼⎽├┤┴┬│≤≥π≠£·";

    /// A character with at most two marks on it. '\0' is nothing: the right
    /// half of a wide one, or no mark.
    #[derive(Clone, Copy, PartialEq)]
    struct Cell(char, [char; 2]);
    const BLANK: Cell = Cell(' ', ['\0'; 2]);
    const HALF: Cell = Cell('\0', ['\0'; 2]);

    /// Only as long as what is written in it.
    type Row = Vec<Cell>;

    #[derive(Clone, Copy, PartialEq)]
    enum Mode {
        Text,
        Esc,
        /// ESC and one of `( ) # %...`: which.
        Esc2(u8),
        Csi,
        /// A string that is skipped (OSC: ended by BEL too).
        Str(bool),
    }

    #[derive(Clone, Copy, Default)]
    struct Saved {
        x: usize,
        y: usize,
        lines: [bool; 2],
        shift: bool,
        origin: bool,
    }

    pub struct Screen {
        cols: usize,
        rows: usize,
        grid: Vec<Row>,
        /// The normal screen while a program has the other one.
        other: Vec<Row>,
        alt: bool,
        /// May be `cols`: the next character goes to the next line.
        x: usize,
        y: usize,
        top: usize,
        bottom: usize,
        saved: [Saved; 2],
        lines: [bool; 2],
        shift: bool,
        origin: bool,
        wrap: bool,
        insert: bool,
        last: char,
        mode: Mode,
        params: [u16; PARAMS],
        count: usize,
        private: u8,
        odd: bool,
        /// Of a character not complete: bytes missing, so far, least value.
        utf8: (u8, u32, u32),
    }

    /// Nothing to see, or what turns the order of a line around.
    fn unseen(c: char) -> bool {
        c.is_control()
            || matches!(c as u32,
                0xAD | 0x34F | 0x61C | 0x115F..=0x1160 | 0x17B4..=0x17B5 | 0x180B..=0x180F | 0x200B..=0x200F
                | 0x2028..=0x202E | 0x2060..=0x206F | 0x3164 | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0 | 0xFFF0..=0xFFFB
                | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A | 0xE0000..=0xE0FFF)
    }

    fn mark(c: char) -> bool {
        matches!(c as u32,
            0x300..=0x36F | 0x483..=0x489 | 0x591..=0x5BD | 0x610..=0x61A | 0x64B..=0x65F | 0x670 | 0x6D6..=0x6DC
            | 0xE31 | 0xE34..=0xE3A | 0xE47..=0xE4E | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF
            | 0x302A..=0x302D | 0x3099..=0x309A | 0xFE20..=0xFE2F)
    }

    fn wide(c: char) -> bool {
        matches!(c as u32,
            0x1100..=0x115F | 0x231A..=0x231B | 0x23E9..=0x23EC | 0x25FD..=0x25FE | 0x2614..=0x2615 | 0x26A1
            | 0x2705 | 0x274C | 0x274E | 0x2753..=0x2755 | 0x2795..=0x2797 | 0x2B1B..=0x2B1C | 0x2B50 | 0x2B55
            | 0x2E80..=0x303E | 0x3041..=0xA4CF | 0xA960..=0xA97C | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF
            | 0xFE30..=0xFE6F | 0xFF01..=0xFF60 | 0xFFE0..=0xFFE6 | 0x16FE0..=0x18CFF | 0x1AFF0..=0x1B2FF
            | 0x1F18E | 0x1F191..=0x1F19A | 0x1F200..=0x1F320 | 0x1F32D..=0x1F335 | 0x1F337..=0x1F37C
            | 0x1F37E..=0x1F393 | 0x1F3A0..=0x1F3CA | 0x1F3E0..=0x1F3F0 | 0x1F3F8..=0x1F43E | 0x1F440
            | 0x1F442..=0x1F4FC | 0x1F4FF..=0x1F53D | 0x1F54B..=0x1F567 | 0x1F595..=0x1F596 | 0x1F5FB..=0x1F64F
            | 0x1F680..=0x1F6C5 | 0x1F6D0..=0x1F6D2 | 0x1F6DC..=0x1F6DF | 0x1F6EB..=0x1F6EC | 0x1F6F4..=0x1F6FC
            | 0x1F7E0..=0x1F7EB | 0x1F90C..=0x1F9FF | 0x1FA70..=0x1FAFF | 0x20000..=0x3FFFD)
    }

    impl Screen {
        pub fn new(cols: u16, rows: u16) -> Screen {
            let (cols, rows) = (usize::from(cols.max(2)), usize::from(rows.max(2)));
            Screen { grid: vec![Row::new(); rows], other: vec![Row::new(); rows], ..Screen::empty(cols, rows) }
        }

        fn empty(cols: usize, rows: usize) -> Screen {
            Screen {
                cols,
                rows,
                grid: Vec::new(),
                other: Vec::new(),
                alt: false,
                x: 0,
                y: 0,
                top: 0,
                bottom: rows,
                saved: [Saved::default(); 2],
                lines: [false; 2],
                shift: false,
                origin: false,
                wrap: true,
                insert: false,
                last: ' ',
                mode: Mode::Text,
                params: [0; PARAMS],
                count: 0,
                private: 0,
                odd: false,
                utf8: (0, 0, 0),
            }
        }

        pub fn resize(&mut self, cols: u16, rows: u16) {
            let (cols, rows) = (usize::from(cols.max(2)), usize::from(rows.max(2)));
            let fit = |grid: &mut Vec<Row>, y: usize| {
                // (Lines below the cursor go first, then those at the top.)
                let above = (y + 1).saturating_sub(rows).min(grid.len());
                grid.drain(..above);
                grid.resize(rows, Row::new());
                for row in grid.iter_mut() {
                    row.truncate(cols);
                }
                y.saturating_sub(above)
            };
            let normal = self.saved[0].y;
            self.y = fit(&mut self.grid, self.y);
            let y = fit(&mut self.other, if self.alt { normal } else { 0 });
            if self.alt {
                self.saved[0].y = y;
            }
            (self.cols, self.rows, self.top, self.bottom) = (cols, rows, 0, rows);
            self.x = self.x.min(cols - 1);
        }

        pub fn text(&self) -> String {
            let lines: Vec<String> = self
                .grid
                .iter()
                .map(|row| {
                    let line: String = row.iter().flat_map(|c| [c.0, c.1[0], c.1[1]]).filter(|c| *c != '\0').collect();
                    line.trim_end().to_string()
                })
                .collect();
            // Too much (a large screen): the last of it.
            let mut text = lines.join("\n").trim_end().to_string();
            let mut cut = text.len().saturating_sub(TEXT);
            while !text.is_char_boundary(cut) {
                cut += 1;
            }
            text.drain(..cut);
            text
        }

        pub fn feed(&mut self, data: &[u8]) {
            for b in data {
                self.byte(*b);
            }
        }

        fn byte(&mut self, b: u8) {
            match (b, self.mode) {
                (0x18 | 0x1A, _) => self.mode = Mode::Text,
                (0x1B, _) => {
                    self.mode = Mode::Esc;
                    (self.params, self.count, self.private, self.odd, self.utf8) = ([0; PARAMS], 0, 0, false, (0, 0, 0));
                }
                (7, Mode::Str(true)) => self.mode = Mode::Text,
                (_, Mode::Str(_)) => {}
                (0..=0x1F, _) => self.control(b),
                (0x20..=0x2F, Mode::Esc) => self.mode = Mode::Esc2(b),
                (_, Mode::Esc) => self.escape(b),
                (0x20..=0x2F, Mode::Esc2(_)) => {}
                (_, Mode::Esc2(which)) => {
                    self.mode = Mode::Text;
                    match which {
                        b'(' => self.lines[0] = b == b'0',
                        b')' => self.lines[1] = b == b'0',
                        _ => {}
                    }
                }
                (b'0'..=b'9', Mode::Csi) => {
                    if let Some(p) = self.params.get_mut(self.count) {
                        *p = p.saturating_mul(10).saturating_add(u16::from(b - b'0'));
                    }
                }
                (b';', Mode::Csi) => self.count = (self.count + 1).min(PARAMS),
                (b'<'..=b'?', Mode::Csi) => self.private = b,
                (0x20..=0x3F, Mode::Csi) => self.odd = true,
                (0x40..=0x7E, Mode::Csi) => {
                    self.mode = Mode::Text;
                    if !self.odd {
                        self.csi(b);
                    }
                }
                (_, Mode::Csi) => {}
                (_, Mode::Text) => self.utf8(b),
            }
        }

        fn utf8(&mut self, b: u8) {
            let (missing, so_far, least) = self.utf8;
            if missing > 0 && (0x80..=0xBF).contains(&b) {
                let value = so_far << 6 | u32::from(b & 0x3F);
                self.utf8 = (missing - 1, value, least);
                if missing == 1 {
                    self.put(char::from_u32(value).filter(|_| value >= least).unwrap_or('\u{FFFD}'));
                }
                return;
            }
            self.utf8 = (0, 0, 0);
            if missing > 0 {
                self.put('\u{FFFD}');
            }
            match b {
                0x20..=0x7E => self.put(char::from(b)),
                0x7F => {}
                0xC2..=0xDF => self.utf8 = (1, u32::from(b & 0x1F), 0x80),
                0xE0..=0xEF => self.utf8 = (2, u32::from(b & 0xF), 0x800),
                0xF0..=0xF4 => self.utf8 = (3, u32::from(b & 7), 0x10000),
                _ => self.put('\u{FFFD}'),
            }
        }

        fn row(&mut self) -> Option<&mut Row> {
            self.grid.get_mut(self.y)
        }

        fn put(&mut self, c: char) {
            if unseen(c) {
                return;
            }
            let c = match c {
                '`'..='~' if self.lines[usize::from(self.shift)] => LINES.chars().nth(c as usize - '`' as usize).unwrap_or(c),
                c => c,
            };
            if mark(c) {
                let x = self.x.min(self.cols);
                let before = |row: &mut Row, x: usize| row.get(x).is_some_and(|c| *c == HALF);
                if let Some(row) = self.row() {
                    let back = if x >= 2 && before(row, x - 1) { 2 } else { 1 };
                    let cell = x.checked_sub(back).and_then(|x| row.get_mut(x));
                    if let Some(free) = cell.and_then(|c| c.1.iter_mut().find(|m| **m == '\0')) {
                        *free = c;
                    }
                }
                return;
            }
            self.last = c;
            self.write(c, 1);
        }

        /// The character so often, and at most so many as a line has.
        fn write(&mut self, c: char, n: usize) {
            let width = if wide(c) { 2 } else { 1 };
            let mut left = n.min(self.cols);
            while left > 0 {
                if self.x + width > self.cols {
                    if self.wrap {
                        self.x = 0;
                        self.feed_line();
                    } else {
                        self.x = self.cols - width;
                    }
                }
                // As many as this line takes, at once: one after the other
                // each would move the rest of the line.
                let run = left.min((self.cols - self.x) / width).max(1);
                left -= run;
                self.run(c, width, run);
                // (Without wrapping the rest would be written over the last.)
                if !self.wrap && self.x + width > self.cols {
                    break;
                }
            }
        }

        fn run(&mut self, c: char, width: usize, run: usize) {
            let (x, cols, insert, all) = (self.x, self.cols, self.insert, width * run);
            let Some(row) = self.row() else { return };
            if insert && x < row.len() {
                row.splice(x..x, std::iter::repeat_n(BLANK, all));
                row.truncate(cols);
            }
            if row.len() < x + all {
                row.resize(x + all, BLANK);
            }
            // Half of a wide one that is overwritten goes as a whole.
            if x > 0 && row.get(x).is_some_and(|c| *c == HALF) {
                if let Some(left) = row.get_mut(x - 1) {
                    *left = BLANK;
                }
            }
            if let Some(right) = row.get_mut(x + all).filter(|c| **c == HALF) {
                *right = BLANK;
            }
            if let Some(cells) = row.get_mut(x..x + all) {
                cells.fill(Cell(c, ['\0'; 2]));
                if width == 2 {
                    cells.iter_mut().skip(1).step_by(2).for_each(|c| *c = HALF);
                }
            }
            self.x += all;
        }

        fn control(&mut self, b: u8) {
            match b {
                8 => self.x = self.x.min(self.cols - 1).saturating_sub(1),
                9 => self.x = ((self.x / 8 + 1) * 8).min(self.cols - 1),
                10..=12 => self.feed_line(),
                13 => self.x = 0,
                14 => self.shift = true,
                15 => self.shift = false,
                _ => {}
            }
        }

        fn feed_line(&mut self) {
            if self.y + 1 == self.bottom {
                self.scroll(self.top, 1, true);
            } else {
                self.y = (self.y + 1).min(self.rows - 1);
            }
        }

        /// Lines from `top` to the region's end go up or down.
        fn scroll(&mut self, top: usize, n: usize, up: bool) {
            let Some(lines) = self.grid.get_mut(top..self.bottom) else { return };
            let n = n.min(lines.len());
            if up {
                lines.rotate_left(n);
                lines.iter_mut().rev().take(n).for_each(Vec::clear);
            } else {
                lines.rotate_right(n);
                lines.iter_mut().take(n).for_each(Vec::clear);
            }
        }

        fn escape(&mut self, b: u8) {
            self.mode = match b {
                b'[' => Mode::Csi,
                b']' => Mode::Str(true),
                b'P' | b'X' | b'^' | b'_' => Mode::Str(false),
                _ => Mode::Text,
            };
            match b {
                b'7' => self.save(),
                b'8' => self.restore(),
                b'D' => self.feed_line(),
                b'E' => {
                    self.x = 0;
                    self.feed_line();
                }
                b'M' if self.y == self.top => self.scroll(self.top, 1, false),
                b'M' => self.y = self.y.saturating_sub(1),
                b'c' => {
                    // (What was allocated is used again: it may come often.)
                    let (mut grid, mut other) = (std::mem::take(&mut self.grid), std::mem::take(&mut self.other));
                    grid.iter_mut().chain(&mut other).filter(|r| !r.is_empty()).for_each(Vec::clear);
                    *self = Screen { grid, other, ..Screen::empty(self.cols, self.rows) };
                }
                _ => {}
            }
        }

        fn save(&mut self) {
            let now = Saved { x: self.x, y: self.y, lines: self.lines, shift: self.shift, origin: self.origin };
            self.saved[usize::from(self.alt)] = now;
        }

        fn restore(&mut self) {
            let s = self.saved[usize::from(self.alt)];
            (self.x, self.y) = (s.x.min(self.cols - 1), s.y.min(self.rows - 1));
            (self.lines, self.shift, self.origin) = (s.lines, s.shift, s.origin);
        }

        fn go(&mut self, x: usize, y: usize) {
            let (from, to) = if self.origin { (self.top, self.bottom) } else { (0, self.rows) };
            (self.x, self.y) = (x.min(self.cols - 1), (from + y).min(to.saturating_sub(1)));
        }

        /// Blanks in the line of the cursor.
        fn erase(&mut self, from: usize, to: usize) {
            let Some(row) = self.row() else { return };
            if to >= row.len() {
                row.truncate(from);
            } else if let Some(cells) = row.get_mut(from..to) {
                cells.fill(BLANK);
            }
        }

        fn csi(&mut self, b: u8) {
            let params = self.params;
            let raw = |i: usize| usize::from(params.get(i).copied().unwrap_or(0));
            let n = raw(0).max(1);
            // (At most `cols`, which is right for the cursor past the edge.)
            let x = self.x.min(self.cols - 1);
            match (self.private, b) {
                (b'?', b'h' | b'l') => {
                    for p in params.iter().take(self.count + 1) {
                        self.set(*p, b == b'h');
                    }
                }
                (0, b'h' | b'l') if raw(0) == 4 => self.insert = b == b'h',
                (0, b'A') => self.y = self.y.saturating_sub(n).max(if self.y >= self.top { self.top } else { 0 }),
                (0, b'B' | b'e') => {
                    let most = if self.y < self.bottom { self.bottom } else { self.rows };
                    self.y = (self.y + n).min(most - 1);
                }
                (0, b'C' | b'a') => self.x = (x + n).min(self.cols - 1),
                (0, b'D') => self.x = x.saturating_sub(n),
                (0, b'E') => (self.x, self.y) = (0, (self.y + n).min(self.rows - 1)),
                (0, b'F') => (self.x, self.y) = (0, self.y.saturating_sub(n)),
                (0, b'G' | b'`') => self.x = (n - 1).min(self.cols - 1),
                (0, b'H' | b'f') => self.go(raw(1).max(1) - 1, n - 1),
                (0, b'd') => self.go(x, n - 1),
                (0, b'I') => self.x = ((x / 8 + n) * 8).min(self.cols - 1),
                (0, b'Z') => self.x = (x.div_ceil(8)).saturating_sub(n) * 8,
                (0 | b'?', b'J') => {
                    let (y, cut) = (self.y, raw(0));
                    let others = self.grid.iter_mut().enumerate();
                    others.filter(|(i, _)| cut >= 2 && cut != 3 || cut == 0 && *i > y || cut == 1 && *i < y).for_each(|(_, r)| r.clear());
                    match cut {
                        0 => self.erase(x, self.cols),
                        1 => self.erase(0, x + 1),
                        _ => {}
                    }
                }
                (0 | b'?', b'K') => match raw(0) {
                    0 => self.erase(x, self.cols),
                    1 => self.erase(0, x + 1),
                    _ => self.erase(0, self.cols),
                },
                (0, b'L' | b'M') if self.y >= self.top && self.y < self.bottom => {
                    self.scroll(self.y, n, b == b'M');
                    self.x = 0;
                }
                (0, b'S' | b'T') if self.count == 0 => self.scroll(self.top, n, b == b'S'),
                (0, b'X') => self.erase(x, (x + n).min(self.cols)),
                (0, b'P') => {
                    if let Some(row) = self.row() {
                        row.drain(x.min(row.len())..(x + n).min(row.len()));
                    }
                }
                (0, b'@') => {
                    let cols = self.cols;
                    if let Some(row) = self.row().filter(|r| x < r.len()) {
                        row.splice(x..x, std::iter::repeat_n(BLANK, n.min(cols - x)));
                        row.truncate(cols);
                    }
                }
                (0, b'b') => self.write(self.last, n),
                (0, b'r') => {
                    let bottom = if raw(1) == 0 { self.rows } else { raw(1).min(self.rows) };
                    if n < bottom {
                        (self.top, self.bottom) = (n - 1, bottom);
                        self.go(0, 0);
                    }
                }
                (0, b's') if self.count == 0 => self.save(),
                (0, b'u') => self.restore(),
                _ => {}
            }
        }

        fn set(&mut self, what: u16, on: bool) {
            match what {
                6 => {
                    self.origin = on;
                    self.go(0, 0);
                }
                7 => self.wrap = on,
                47 | 1047 | 1049 => {
                    if what == 1049 && on && !self.alt {
                        self.save();
                    }
                    if self.alt != on {
                        std::mem::swap(&mut self.grid, &mut self.other);
                        self.alt = on;
                        if on {
                            self.grid.iter_mut().for_each(Vec::clear);
                        }
                    }
                    if what == 1049 && !on {
                        self.restore();
                    }
                }
                1048 if on => self.save(),
                1048 => self.restore(),
                _ => {}
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn shown(cols: u16, rows: u16, data: &str) -> String {
            let mut s = Screen::new(cols, rows);
            s.feed(data.as_bytes());
            s.text()
        }

        #[test]
        fn shows_what_a_terminal_shows() {
            for (data, expected) in [
                ("a\r\nb", "a\nb"),
                ("abc\rX", "Xbc"),
                ("ab\x08\x08\x1b[1P", "b"),
                ("abcd\x1b[3G\x1b[2@", "ab  cd"),
                ("abcd\x1b[2G\x1b[4hXY", "aXYbcd"),
                ("\x1b[2;3Hx\x1b[H\x1b[31my\x1b[0m", "y\n  x"),
                ("one\r\ntwo\x1b[1K", "one"),
                ("one\r\ntwo\x1b[2Jx", "\n   x"),
                ("1\r\n2\r\n3\r\n4\r\n5\r\n6", "2\n3\n4\n5\n6"),
                ("1\r\n2\r\n3\x1b[2;4r\x1b[2H\x1b[M", "1\n3"),
                ("1\r\n2\r\n3\x1b[2H\x1b[L", "1\n\n2\n3"),
                ("\x1bMtop", "top"),
                ("sh$ \x1b[?1049hvim\x1b[?1049lx", "sh$ x"),
                ("\x1b]0;title\x07a\x1b]8;;http://x\x1b\\b\x1bPq\x07junk\x1b\\c", "abc"),
                ("\x1b(0lqk\x1b(Bq", "┌─┐q"),
                ("a\x1b[3b", "aaaa"),
                ("12345678901234567890X", "12345678901234567890\nX"),
                ("1234567890123456789漢", "1234567890123456789\n漢"),
                ("漢\x1b[2GX", " X"),
                ("Vie\u{302}\u{323}t \u{302}", "Vie\u{302}\u{323}t \u{302}"),
                ("a\u{202e}b\u{2066}c\u{200b}\u{85}d", "abcd"),
                ("\x1b[?7l1234567890123456789012", "12345678901234567892"),
            ] {
                assert_eq!(shown(20, 5, data), expected, "{data:?}");
            }
            let mut s = Screen::new(20, 5);
            s.feed(b"\xe2\x94");
            s.feed(b"\x82\xffA\xe2\x1b[mB");
            assert_eq!(s.text(), "│\u{fffd}AB");
        // Longer than needed, a surrogate, past the last one.
        let mut s = Screen::new(20, 5);
        s.feed(b"\xe0\x80\xaf \xed\xa0\x80 \xf4\x90\x80\x80");
        assert_eq!(s.text(), "\u{fffd} \u{fffd} \u{fffd}");
        }

        #[test]
        fn a_smaller_screen_keeps_the_cursor_line() {
            let mut s = Screen::new(20, 10);
            s.feed(b"1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7");
            s.resize(20, 5);
            assert_eq!(s.text(), "3\n4\n5\n6\n7");
            s.resize(30, 8);
            s.feed(b"x");
            assert_eq!(s.text(), "3\n4\n5\n6\n7x");
        }

        /// What any 16 KiB may cost (a page's worth of text: far below).
        #[test]
        fn no_input_takes_long() {
            let plain = {
                let mut s = Screen::new(400, 200);
                let began = std::time::Instant::now();
                for _ in 0..8 {
                    s.feed(&[b'x'; 16384]);
                }
                began.elapsed() / 8
            };
            for d in [
                "\x1b[4h\x1b[400G\x1b[65535b", "\x1b[4h\x1b[H漢\x1b[999b", "\x1b[4h\x1b[H\x1b[399b", "\x1b[H\x1b[399b", "\x1b[399b", "\x1b[H\x1b[400@", "\x1b[J", "\n",
                "\x1b[L", "\x1bM", "\x1bc", "\x1b[4h\rx", "\x1b[?1049h\x1b[?1049l", "\x1b[2J", "\x1b[?7l\x1b[b", "\x1b[4h\x1b[H漢\x1b[b",
            ] {
                // (The best of some: other tests run beside this one.)
                let once = || {
                    let mut s = Screen::new(400, 200);
                    s.feed("x".repeat(400 * 200).as_bytes());
                    let data = d.repeat(16384 / d.len());
                    let began = std::time::Instant::now();
                    s.feed(data.as_bytes());
                    began.elapsed()
                };
                let took = (0..8).map(|_| once()).min().unwrap_or_default();
                println!("{d:?} {took:?} ({plain:?})");
                assert!(took < plain * 40, "{d:?}: {took:?}, plain text {plain:?}");
            }
        }

        #[test]
        fn the_text_is_bounded() {
            let mut s = Screen::new(400, 200);
            for _ in 0..400 * 200 {
                s.feed("e\u{302}\u{323}\u{301}".as_bytes());
            }
            s.feed(b"last");
            let text = s.text();
            assert!(text.len() <= TEXT && text.len() > TEXT - 20 && text.ends_with("last"));
        }

        #[test]
        fn nothing_sent_breaks_it() {
            let mut seed = 0x9E37_79B9_7F4A_7C15u64;
            let mut random = move || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed as usize
            };
            const PIECES: [&str; 26] = [
                "\x1b[", "\x1b", "?", ";", "65535", "99999999999", "0", "1", "1049", "47", "6", "7", "4", "漢", "e\u{302}", "\u{302}",
                "\x1b]0;", "\x1bP", "\x07", "\x1b\\", "\x1b(0", "\x0e", "\n", "\r", "\x08\t", "😀",
            ];
            for (cols, rows) in [(20, 5), (0, 0), (1, 1), (80, 24), (400, 200)] {
                let mut s = Screen::new(cols, rows);
                for i in 0..120_000 {
                    match random() % 4 {
                        0 => s.byte(random() as u8),
                        1 => s.byte(0x40 + (random() % 63) as u8),
                        2 => s.feed(format!("\x1b[{};{}{}", random() % 450, random() % 250, char::from(0x40 + (random() % 63) as u8)).as_bytes()),
                        _ => s.feed(PIECES[random() % PIECES.len()].as_bytes()),
                    }
                    if random() % 500 == 0 {
                        s.resize((20 + random() % 381) as u16, (5 + random() % 196) as u16);
                        s.byte(0x18);
                    }
                    if i % 64 == 0 {
                        assert!(s.x <= s.cols && s.y < s.rows && s.top < s.bottom && s.bottom <= s.rows);
                        assert!(s.grid.len() == s.rows && s.other.len() == s.rows);
                        assert!(s.grid.iter().chain(&s.other).all(|r| r.len() <= s.cols));
                    }
                    if i % 1000 == 0 {
                        assert!(s.text().len() <= TEXT && !s.text().chars().any(|c| c != '\n' && unseen(c)));
                    }
                }
            }
            // Strings without an end are not kept.
            let mut s = Screen::new(20, 5);
            for start in ["\x1b]52;c;", "\x1bP", "\x1b_", "\x1b[?2026h\x1b]8;;"] {
                s.feed(start.as_bytes());
                s.feed(&vec![b'x'; 1 << 20]);
            }
            s.feed(b"\x1b\\ok");
            assert_eq!(s.text(), "ok");
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::imp::Setup;
    use super::procs::{Lead, Target, Verdict};
    use super::*;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command};
    use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn fresh(what: &str) -> String {
        format!("{what}-{}-{}", std::process::id(), NEXT.fetch_add(1, SeqCst))
    }

    struct Home(PathBuf);
    impl Home {
        fn new() -> Home {
            let dir = std::env::temp_dir().join(fresh("shell-test"));
            std::fs::create_dir_all(&dir).unwrap();
            // (Behind a hidden ancestor nothing as old as this is killed; the
            // kernel counts hundredths of a second.)
            std::thread::sleep(Duration::from_millis(30));
            Home(dir)
        }
        fn shell(&self, tag: &str) -> Arc<Shell> {
            let mut env: Vec<_> = std::env::vars_os().filter(|(k, _)| k != "ENV" && k != "PS1").collect();
            for k in ["INVOCATION_ID", "JOURNAL_STREAM", "NOTIFY_SOCKET", "MANAGERPID", "LISTEN_FDS", "LISTEN_PID", "SYSTEMD_EXEC_PID", "PHOLINK_SECRET", "PHOLINK_TERMINAL"] {
                env.push((k.into(), "of-the-service".into()));
            }
            env.push(("KEPT_ONE".into(), "yes".into()));
            let shells = vec!["/nonexistent".into(), "/etc/passwd".into(), "/bin/sh".into()];
            Shell::spawn_with(80, 24, tag, Setup { env, ..self.setup(shells) }).unwrap()
        }
        fn setup(&self, shells: Vec<PathBuf>) -> Setup {
            let state = Some(self.0.join("terminal.json"));
            Setup { shells, home: self.0.clone(), user: "tester".into(), env: vec![], group: std::env::var_os("PHOLINK_TEST_CGROUP").is_some(), state }
        }
        fn forgotten(&self) {
            // (Where /proc hides some it is never known.)
            until("forgotten", || self.noted().is_empty() || !procs::shows_all());
        }
        fn noted(&self) -> Vec<record::Entry> {
            record::load(&self.0.join("terminal.json"))
        }
    }
    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[derive(Clone, Default)]
    struct Seen(Arc<Mutex<Vec<Out>>>);
    impl Seen {
        fn sink(&self) -> Box<dyn Fn(Out) + Send + Sync> {
            let seen = self.clone();
            Box::new(move |out| seen.0.lock().unwrap().push(out))
        }
        fn all(&self) -> Vec<Out> {
            self.0.lock().unwrap().clone()
        }
        /// All bytes; they must be counted without a gap, replays first.
        fn bytes(&self) -> Vec<u8> {
            let (mut all, mut live) = (Vec::new(), false);
            for out in self.all() {
                let (data, n, replay) = match out {
                    Out::Replay { data, n } => (data, n, true),
                    Out::Data { data, n } => (data, n, false),
                    Out::Ended => continue,
                };
                assert!(!data.is_empty() && data.len() <= CHUNK && !(replay && live));
                live |= !replay;
                all.extend(data);
                assert_eq!(all.len() as u64, n);
            }
            all
        }
        fn has(&self, text: &str) -> bool {
            String::from_utf8_lossy(&self.bytes()).contains(text)
        }
        fn ends(&self) -> usize {
            self.all().iter().filter(|o| **o == Out::Ended).count()
        }
    }

    #[track_caller]
    /// (Beside other tests, which start and end processes all the time, the
    /// end is told late: what is asserted is that it comes.)
    fn until(what: &str, mut f: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !f() {
            assert!(Instant::now() < end, "never: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// (Not a zombie either.)
    fn alive(pid: i32) -> bool {
        std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.rsplit(')').next().unwrap_or("").starts_with(" Z"))
    }

    fn number(path: &Path) -> i32 {
        until("a pid is written", || std::fs::read_to_string(path).is_ok_and(|t| t.ends_with('\n')));
        std::fs::read_to_string(path).unwrap().trim().parse().unwrap()
    }

    struct Bystander(Child);
    impl Bystander {
        fn new(tag: &str) -> Bystander {
            std::thread::sleep(Duration::from_millis(if tag.is_empty() { 0 } else { 30 }));
            Bystander(Command::new("sleep").arg("60").env("PHOLINK_TERMINAL", tag).spawn().unwrap())
        }
    }
    impl Drop for Bystander {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    fn echoes_and_has_the_size() {
        let (home, seen) = (Home::new(), Seen::default());
        let shell = home.shell(&fresh("t"));
        shell.attach(seen.sink());
        assert!(shell.input(b"echo a$((40+2))b; pwd; stty size\n"));
        until("echo", || seen.has("a42b") && seen.has(home.0.to_str().unwrap()) && seen.has("24 80"));
        until("shown", || shell.screen().contains("a42b"));
        shell.resize(100, 30);
        shell.input(b"stty size\n");
        until("resized", || seen.has("30 100"));
        shell.resize(0, 65535);
        shell.input(b"stty size\n");
        until("clamped", || seen.has("200 20"));
        assert!(!shell.ended());
        shell.kill();
        until("ended", || shell.ended());
    }

    #[test]
    fn the_environment_is_the_users() {
        let (home, seen, tag) = (Home::new(), Seen::default(), fresh("t"));
        let shell = home.shell(&tag);
        shell.attach(seen.sink());
        shell.input(b"env >e; echo $0 >a; tty >t; echo do''ne\n");
        until("done", || seen.has("done"));
        let env = std::fs::read_to_string(home.0.join("e")).unwrap();
        for line in ["TERM=xterm-256color", "COLORTERM=truecolor", "KEPT_ONE=yes", "SHELL=/bin/sh", "USER=tester", &format!("PHOLINK_TERMINAL={tag}")] {
            assert!(env.lines().any(|l| l == line), "{line} in {env}");
        }
        assert!(!env.contains("of-the-service"), "{env}");
        assert_eq!(std::fs::read_to_string(home.0.join("a")).unwrap().trim(), "-sh");
        assert!(std::fs::read_to_string(home.0.join("t")).unwrap().starts_with("/dev/pts/"));
    }

    #[test]
    fn no_descriptor_and_no_signal_setting_is_inherited() {
        use std::os::fd::AsRawFd;
        let file = std::fs::File::open("/dev/null").unwrap();
        // (Inheritable on purpose; SIGPIPE is ignored by Rust's start.)
        let fd = unsafe { libc::dup2(file.as_raw_fd(), 200) };
        assert_eq!(fd, 200);
        // (Also one of those glibc keeps to itself, as containers hand it on.)
        let ignore = [libc::SIG_IGN, 0, 0, 0];
        assert_eq!(unsafe { libc::syscall(libc::SYS_rt_sigaction, 32, ignore.as_ptr(), std::ptr::null_mut::<usize>(), 8) }, 0);
        let (home, seen) = (Home::new(), Seen::default());
        let mut blocked: libc::sigset_t = unsafe { std::mem::zeroed() };
        unsafe {
            libc::sigaddset(&mut blocked, libc::SIGTERM);
            libc::pthread_sigmask(libc::SIG_BLOCK, &blocked, std::ptr::null_mut());
        }
        let shell = home.shell(&fresh("t"));
        let mut now = blocked;
        unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, std::ptr::null(), &mut now) };
        assert!(unsafe { libc::sigismember(&now, libc::SIGTERM) == 1 && libc::sigismember(&now, libc::SIGHUP) == 0 });
        unsafe { libc::pthread_sigmask(libc::SIG_UNBLOCK, &blocked, std::ptr::null_mut()) };
        shell.attach(seen.sink());
        // (Of a child, as dash keeps its terminal at 10.)
        shell.input(b"ls -l /proc/self/fd >f; grep Sig /proc/self/status >s; ls -l /proc/$$/fd >g; echo do''ne\n");
        until("done", || seen.has("done"));
        unsafe { libc::close(fd) };
        let list = std::fs::read_to_string(home.0.join("f")).unwrap();
        // 0, 1, 2 and the folder that ls itself opened.
        assert_eq!(list.lines().filter(|l| l.contains(" -> ")).count(), 4, "{list}");
        let list = std::fs::read_to_string(home.0.join("g")).unwrap();
        assert!(!list.contains("ptmx") && !list.contains("eventfd") && !list.contains(" 200 ->"), "{list}");
        let status = std::fs::read_to_string(home.0.join("s")).unwrap();
        for line in ["SigBlk:\t0000000000000000", "SigIgn:\t0000000000000000"] {
            assert!(status.contains(line), "{status}");
        }
    }

    #[test]
    fn the_signal_mask_is_not_inherited() {
        use std::os::unix::fs::PermissionsExt;
        // (Shells reset it themselves: this is none. Again while the file
        // is busy in a child that another test is forking.)
        let home = Home::new();
        let path = home.0.join("status");
        std::fs::write(&path, "#!/bin/cat /proc/self/status\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        until("the mask", || {
            let seen = Seen::default();
            let setup = home.setup(vec![path.clone()]);
            let shell = Shell::spawn_with(80, 24, &fresh("t"), setup).unwrap();
            shell.attach(seen.sink());
            until("ended", || seen.ends() == 1);
            seen.has("SigBlk:\t0000000000000000")
        });
    }

    #[test]
    fn who_does_not_acknowledge_stops_it() {
        let (home, seen) = (Home::new(), Seen::default());
        let shell = home.shell(&fresh("t"));
        let id = shell.attach(seen.sink());
        shell.input(b"head -c 1000000 /dev/zero | tr '\\0' x; echo d''one\n");
        let count = || seen.bytes().len() as u64;
        until("full", || count() == WINDOW);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(count(), WINDOW);
        shell.ack(id + 1, WINDOW);
        shell.ack(id, WINDOW + 1);
        shell.ack(id, u64::MAX);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(count(), WINDOW, "acknowledged by another, or more than was sent");
        shell.ack(id, 1000);
        shell.ack(id, 10);
        until("a little", || count() == WINDOW + 1000);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(count(), WINDOW + 1000);
        until("the rest", || {
            shell.ack(id, count());
            seen.has("done")
        });
        assert!(count() > 1_000_000);
    }

    #[test]
    fn an_acknowledging_sink_gets_everything() {
        let home = Home::new();
        let shell = home.shell(&fresh("t"));
        let (seen, end) = (Seen::default(), Arc::new(AtomicU64::new(0)));
        let (weak, keep, done) = (Arc::downgrade(&shell), seen.sink(), end.clone());
        shell.attach(Box::new(move |out| {
            // Everything may be called from within.
            if let (Out::Data { n, .. }, Some(shell)) = (&out, weak.upgrade()) {
                shell.ack(1, *n);
                shell.screen();
                shell.resize(80, 24);
                shell.input(b"");
                done.store(*n, SeqCst);
            }
            keep(out);
        }));
        shell.input(b"echo; i=0; while [ $i -lt 20000 ]; do i=$((i+1)); echo line $i .; done; exit\n");
        until("the end", || seen.ends() == 1);
        let text = String::from_utf8(seen.bytes()).unwrap();
        let lines: Vec<_> = text.split("\r\n").filter(|l| l.starts_with("line ")).collect();
        assert_eq!(lines.len(), 20000);
        assert!(lines.iter().enumerate().all(|(i, l)| *l == format!("line {} .", i + 1)));
        assert_eq!(end.load(SeqCst), text.len() as u64);
    }

    #[test]
    fn comes_back_to_where_it_was() {
        let (home, first) = (Home::new(), Seen::default());
        let shell = home.shell(&fresh("t"));
        let id = shell.attach(first.sink());
        // Numbers without an end, so that each attach is in the middle.
        shell.input(b"stty -onlcr; i=1000000; while :; do i=$((i+1)); echo $i; done\n");
        until("some", || {
            shell.ack(id, first.bytes().len() as u64);
            first.bytes().len() > 100_000
        });
        shell.detach(id);
        std::thread::sleep(Duration::from_millis(100));
        let before = first.bytes().len();
        // (It goes on into what is kept, until there is more than that.)
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(first.bytes().len(), before, "nothing after detach");
        for _ in 0..20 {
            let seen = Seen::default();
            let id = shell.attach(seen.sink());
            until("replay and more", || {
                shell.ack(id, seen.bytes().len() as u64);
                seen.all().iter().filter(|o| matches!(o, Out::Data { .. })).count() > 3
            });
            let replay: usize = seen.all().iter().map(|o| if let Out::Replay { data, .. } = o { data.len() } else { 0 }).sum();
            assert!(replay > 10_000 && replay <= 256 * 1024, "{replay}");
            let text = String::from_utf8(seen.bytes()).unwrap();
            let mut numbers: Vec<u64> = text.split('\n').filter_map(|l| l.trim().parse().ok()).collect();
            numbers.pop();
            numbers.remove(0);
            assert!(numbers.len() > 1000 && numbers.windows(2).all(|w| w[1] == w[0] + 1));
            shell.detach(id);
        }
        assert_eq!(shell.attach(first.sink()), 22);
    }

    #[test]
    fn a_full_replay_is_whole_when_output_comes_meanwhile() {
        let home = Home::new();
        let shell = home.shell(&fresh("t"));
        shell.input(b"stty -onlcr; i=1000000; while [ $i -lt 1050000 ]; do i=$((i+1)); echo $i; done; echo f''ull; while :; do i=$((i+1)); echo $i; done\n");
        until("full", || shell.screen().lines().any(|l| l.parse::<u64>().is_ok_and(|n| n > 1_050_000)));
        for _ in 0..200 {
            let seen = Seen::default();
            let id = shell.attach(seen.sink());
            until("replayed", || seen.bytes().len() >= 100_000);
            let text = String::from_utf8(seen.bytes()).unwrap();
            let mut numbers: Vec<u64> = text.split('\n').filter_map(|l| l.trim().parse().ok()).collect();
            numbers.pop();
            numbers.remove(0);
            assert!(numbers.windows(2).all(|w| w[1] == w[0] + 1));
            shell.detach(id);
            assert!(shell.kept() <= 256 * 1024 + CHUNK);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn a_second_one_replaces_the_first() {
        let (home, first, second) = (Home::new(), Seen::default(), Seen::default());
        let shell = home.shell(&fresh("t"));
        let one = shell.attach(first.sink());
        shell.input(b"echo fi''rst\n");
        until("first", || first.has("first"));
        std::thread::sleep(Duration::from_millis(150));
        let two = shell.attach(second.sink());
        let before = first.all().len();
        shell.detach(one);
        shell.input(b"echo sec''ond\n");
        until("second", || second.has("first") && second.has("second"));
        assert_eq!(first.all().len(), before);
        assert!(matches!(second.all().first(), Some(Out::Replay { .. })));
        assert!(two > one);
        shell.kill();
        until("ended", || second.ends() == 1);
        assert_eq!(first.ends(), 0);
    }

    #[test]
    fn a_program_is_made_to_draw_again() {
        let (home, seen) = (Home::new(), Seen::default());
        let shell = home.shell(&fresh("t"));
        shell.input(b"sh -c 'trap \"stty size >>w\" WINCH; echo rea\"\"dy; while :; do sleep 0.01; done'\n");
        until("ready", || shell.screen().contains("ready"));
        shell.attach(seen.sink());
        until("two sizes", || std::fs::read_to_string(home.0.join("w")).is_ok_and(|w| w == "23 80\n24 80\n"));
    }

    #[test]
    fn all_it_started_is_killed() {
        let (home, tag) = (Home::new(), fresh("t"));
        let other = Bystander::new(&format!("{tag}x"));
        let shell = home.shell(&tag);
        // `setsid env -u PHOLINK_TERMINAL sleep 60` clears both marks and
        // escapes: documented, and not tried here as nothing would end it.
        shell.input(
            b"sleep 61 & echo $! >a\n\
              nohup sleep 62 >/dev/null 2>&1 & echo $! >b\n\
              setsid sh -c 'echo $$ >c; exec sleep 63' &\n\
              env -u PHOLINK_TERMINAL sleep 64 & echo $! >d\n\
              sh -c 'trap \"\" HUP TERM INT; echo $$ >e; while :; do sleep 1; done' &\n\
              setsid sh -c 'trap \"\" HUP TERM; echo $$ >f; while :; do sleep 1; done' &\n\
              sh -c 'echo $$ >g; kill -STOP $$' &\n\
              echo $$ >h\n",
        );
        let pids: Vec<i32> = "abcdefgh".chars().map(|f| number(&home.0.join(f.to_string()))).collect();
        until("all run", || pids.iter().all(|p| alive(*p)));
        let began = Instant::now();
        shell.kill();
        assert!(began.elapsed() < Duration::from_secs(3));
        until("ended", || shell.ended() && !shell.input(b"x"));
        until("all gone", || !pids.iter().any(|p| alive(*p)));
        let left: Vec<_> = pids.iter().filter(|p| alive(**p)).collect();
        assert!(left.is_empty(), "{left:?} of {pids:?}");
        // Reaped: not even a zombie.
        until("reaped", || !Path::new(&format!("/proc/{}", pids[7])).exists());
        assert!(alive(other.0.id() as i32));
        shell.kill();
    }

    #[test]
    fn its_end_ends_the_rest_and_is_told_once() {
        let (home, seen) = (Home::new(), Seen::default());
        let shell = home.shell(&fresh("t"));
        shell.attach(seen.sink());
        shell.input(b"setsid sh -c 'echo $$ >a; exec sleep 60' &\n(trap '' HUP; exec sleep 60) & echo $! >b\n");
        let pids = [number(&home.0.join("a")), number(&home.0.join("b"))];
        shell.input(b"echo la''st; exit\n");
        until("ended", || seen.ends() > 0);
        assert!(seen.has("last") && shell.ended());
        until("the rest gone", || !pids.iter().any(|p| alive(*p)));
        assert_eq!(seen.all().last(), Some(&Out::Ended));
        shell.kill();
        // One who comes later is told too.
        let late = Seen::default();
        shell.attach(late.sink());
        until("told", || late.ends() == 1);
        assert!(late.has("last"));
        drop(shell);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!((seen.ends(), late.ends()), (1, 1));
    }

    #[test]
    fn the_end_is_told_to_one_that_does_not_acknowledge() {
        let (home, seen) = (Home::new(), Seen::default());
        let shell = home.shell(&fresh("t"));
        shell.attach(seen.sink());
        shell.input(b"yes\n");
        until("full", || seen.bytes().len() as u64 == WINDOW);
        shell.kill();
        until("ended", || seen.ends() == 1);
        // What is left over the window when it exits by itself comes, too.
        let seen = Seen::default();
        let shell = home.shell(&fresh("t"));
        shell.attach(seen.sink());
        shell.input(b"head -c 262144 /dev/zero | tr '\\0' x; echo la''st; exit\n");
        until("ended", || seen.ends() == 1);
        assert!(seen.has("last") && seen.bytes().len() as u64 > WINDOW);
    }

    #[test]
    fn dropping_it_kills_it_and_ends_its_threads() {
        let (home, seen) = (Home::new(), Seen::default());
        let shell = home.shell(&fresh("t"));
        let gone = Arc::new(());
        let (weak, inner) = (Arc::downgrade(&gone), seen.sink());
        shell.attach(Box::new(move |out| {
            let _held = &gone;
            inner(out)
        }));
        shell.input(b"echo $$ >p\n");
        let pid = number(&home.0.join("p"));
        let held = shell.held();
        drop(shell);
        assert!(!alive(pid));
        until("its threads end", || held() == 0);
        until("the sink is let go", || weak.upgrade().is_none());
        assert_eq!(seen.ends(), 1);
    }

    #[test]
    fn a_program_that_does_not_read_blocks_nobody() {
        let home = Home::new();
        let shell = home.shell(&fresh("t"));
        shell.input(b"stty raw -echo; echo rea''dy; exec sleep 60\n");
        until("ready", || shell.screen().contains("ready"));
        std::thread::sleep(Duration::from_millis(50));
        assert!(!shell.input(&vec![b'x'; 256 * 1024 + 1]));
        let began = Instant::now();
        let taken = (0..1000).take_while(|_| shell.input(&[b'x'; 8192])).count();
        assert!((30..60).contains(&taken), "{taken}");
        std::thread::sleep(Duration::from_millis(300));
        assert!(!shell.input(&vec![b'x'; 128 * 1024]));
        shell.kill();
        assert!(began.elapsed() < Duration::from_secs(4));
        until("ended", || shell.ended());
    }

    fn hex() -> String {
        crate::pairing::to_hex(&crate::pairing::random_bytes(16))
    }

    fn target(tag: &str) -> Target {
        Target::new(tag.as_bytes(), Lead::None, None, 0)
    }

    fn hunt(tag: &str) -> Verdict {
        procs::hunt(&target(tag), Duration::from_millis(1200))
    }

    /// Where the shells' notes of one test are, as a crash leaves them.
    fn note(home: &Home, entry: &record::Entry) -> PathBuf {
        let state = home.0.join("terminal.json");
        record::put(&state, entry).unwrap();
        state
    }

    fn entry(tag: &str, pid: i32, started: u64) -> record::Entry {
        record::Entry { tag: tag.into(), pid, started, cgroup: String::new(), faint: false }
    }

    fn session(program: &str, args: &[&str], tag: &str) -> Bystander {
        use std::os::unix::process::CommandExt;
        let mut command = Command::new(program);
        command.args(args).env("PHOLINK_TERMINAL", tag);
        // SAFETY: setsid is async-signal-safe.
        unsafe { command.pre_exec(|| if libc::setsid() < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }) };
        Bystander(command.spawn().unwrap())
    }

    #[test]
    fn tagged_ones_are_killed_and_nobody_else() {
        let (tag, home) = (hex(), Home::new());
        let (mut mine, other) = (Bystander::new(&tag), Bystander::new(&format!("{tag}0")));
        let untagged = Bystander::new("");
        // Nothing that could be another's is taken from the notes.
        for tag in ["", "0", "x\0y", &tag.to_uppercase(), &format!("{tag}0")] {
            record::put(&home.0.join("terminal.json"), &entry(tag, 0, 0)).unwrap();
            sweep(&home.0.join("terminal.json"));
        }
        assert!(alive(mine.0.id() as i32) && alive(untagged.0.id() as i32) && alive(other.0.id() as i32));
        sweep(&note(&home, &entry(&tag, 0, 0)));
        assert!(!alive(mine.0.id() as i32) && alive(other.0.id() as i32) && alive(untagged.0.id() as i32));
        home.forgotten();
        mine.0.wait().unwrap();
    }

    #[test]
    fn notes_prove_nothing() {
        let home = Home::new();
        let (tag, other) = (hex(), session("sleep", &["60"], "another"));
        let pid = other.0.id() as i32;
        let started = procs::started(pid).unwrap();
        // The session of somebody else, with the right time even.
        for e in [entry(&tag, pid, started), entry(&tag, pid, started + 1), entry(&tag, 1, 0), entry(&tag, i32::MAX, 1), entry(&tag, -pid, started)] {
            sweep(&note(&home, &e));
            assert!(alive(pid), "{e:?}");
        }
        // Nor does what is in a cgroup of another name, or is not there.
        for path in ["/", "", "/..", "/user.slice", "//", "/a/../../x", &format!("/../pholink-shell-{tag}"), "/pholink-shell-", "pholink-shell-x"] {
            assert!(cgroup::Group::open(path, &tag).is_none() && cgroup::Group::open(path, "").is_none(), "{path}");
        }
        assert!(alive(pid));
    }

    #[test]
    fn notes_are_private_bounded_and_may_be_anything() {
        use std::os::unix::fs::PermissionsExt;
        let home = Home::new();
        let state = home.0.join("terminal.json");
        for i in 0..40 {
            record::put(&state, &entry(&format!("{i:032x}"), 5, 6)).unwrap();
        }
        assert_eq!(std::fs::metadata(&state).unwrap().permissions().mode() & 0o777, 0o600);
        let kept = home.noted();
        assert_eq!((kept.len(), kept[15].tag.as_str()), (16, "00000000000000000000000000000027"));
        let good = std::fs::read_to_string(&state).unwrap();
        // Of an earlier run of the computer: the numbers mean nothing.
        std::fs::write(&state, good.replacen("\"boot\":\"", "\"boot\":\"x", 1)).unwrap();
        assert!(home.noted().is_empty());
        std::fs::write(&state, &good).unwrap();
        assert_eq!(home.noted().len(), 16);
        // Others could have written it.
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o622)).unwrap();
        assert!(home.noted().is_empty());
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o600)).unwrap();
        let deep = "[".repeat(50_000);
        for bad in ["", "{", "null", "[]", "\u{0}\u{1}", &deep, &good.replace("\"pid\":5", "\"pid\":99999999999"), &good.replace("\"pid\":5", "\"pid\":-5"), &format!("{good}{}", " ".repeat(70_000))] {
            std::fs::write(&state, bad).unwrap();
            assert!(home.noted().is_empty(), "{}", bad.get(..40).unwrap_or(bad));
            sweep(&state);
            record::put(&state, &entry(&hex(), 5, 6)).unwrap();
            assert_eq!(home.noted().len(), 1);
        }
        // A link, a pipe, a folder: not read (nor waited for).
        std::fs::remove_file(&state).unwrap();
        std::fs::write(home.0.join("real"), &good).unwrap();
        std::fs::set_permissions(home.0.join("real"), std::fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(home.0.join("real"), &state).unwrap();
        assert!(home.noted().is_empty());
        std::fs::remove_file(&state).unwrap();
        assert!(Command::new("mkfifo").arg(&state).status().unwrap().success());
        assert!(home.noted().is_empty());
        std::fs::remove_file(&state).unwrap();
        std::fs::create_dir(&state).unwrap();
        assert!(home.noted().is_empty());
        sweep(&state);
        // Where it cannot be written, there is a terminal all the same.
        let shell = home.shell(&hex());
        shell.kill();
        until("ended", || shell.ended());
    }

    #[test]
    fn a_shell_is_noted_as_long_as_there_is_something() {
        let (home, tag) = (Home::new(), hex());
        let shell = home.shell(&tag);
        let noted = home.noted();
        assert_eq!((noted.len(), noted[0].tag.as_str(), noted[0].pid), (1, tag.as_str(), shell.pid()));
        assert_eq!(noted[0].started, procs::started(shell.pid()).unwrap());
        shell.kill();
        home.forgotten();
    }

    #[test]
    fn each_shell_has_a_tag_of_its_own() {
        // What an earlier one left to the desktop is nobody's later.
        let home = Home::new();
        let tags: Vec<String> = (0..2)
            .map(|_| {
                let home = Home::new();
                let state = home.0.join("terminal.json");
                let shell = Shell::spawn(80, 24, Some(&state)).unwrap();
                let tag = home.noted().last().unwrap().tag.clone();
                shell.kill();
                until("reaped", || shell.reaped());
                home.forgotten();
                tag
            })
            .collect();
        assert!(tags.iter().all(|t| t.len() == 32) && tags[0] != tags[1]);
        let service = Bystander::new(&tags[0]);
        let shell = home.shell(&tags[1]);
        shell.kill();
        assert!(alive(service.0.id() as i32));
    }

    #[test]
    fn services_are_not_of_the_terminal() {
        let another = cgroup::of_another_service;
        let app = "0::/user.slice/user-1000.slice/user@1000.service/app.slice";
        let ours = format!("{app}/pholink.service\n");
        for theirs in ["dbus.service", "app-dbus\\x2d:1.2\\x2dorg.x.slice/dbus-:1.2-org.x@0.service", "foo.service/sub/group"] {
            assert!(another(&format!("{app}/{theirs}\n"), &ours), "{theirs}");
            assert!(another(&format!("{app}/{theirs}\n"), &format!("{app}/vte.scope\n")), "{theirs}");
        }
        for theirs in ["tmux-spawn-1.scope", "pholink.service", "pholink.service/pholink-shell-1", "run-1.scope/x"] {
            assert!(!another(&format!("{app}/{theirs}\n"), &ours), "{theirs}");
        }
        assert!(!another("0::/\n", "0::/\n") && !another("", "") && !another("0::/a/b\n", "0::/\n") && !another("nonsense", "0::\n"));
        assert!(another("12:pids:/x\n1:name=systemd:/system.slice/x.service\n", "1:name=systemd:/system.slice/y.service\n"));
        assert!(another("1:name=systemd:/system.slice/x.service\n0::/\n", "1:name=systemd:/a.scope\n0::/\n"));
    }

    #[test]
    fn a_hidden_ancestor_ends_the_line_and_endangers_nobody() {
        let error = |e: i32| std::io::Error::from_raw_os_error(e);
        // 10 (this) < 9 < 8 (hidden) < 7, and the whole line.
        for e in [libc::ENOENT, libc::EPERM, libc::EACCES, libc::ESRCH] {
            let line = procs::Line::of(10, |pid| match pid {
                10 => Ok((9, 500)),
                9 => Ok((8, 400)),
                8 => Err(error(e)),
                _ => panic!("{pid}"),
            })
            .unwrap();
            assert!([10, 9, 8, 1, 0].iter().all(|p| line.has(*p) && line.may_have(*p, 501)));
            assert!(line.may_have(7, 300) && line.may_have(7, 500), "older: may be one that started us");
            assert!(!line.may_have(11, 501));
        }
        let line = procs::Line::of(10, |pid| Ok((if pid == 10 { 9 } else { 1 }, 500))).unwrap();
        assert!(line.has(9) && !line.may_have(7, 300));
        // Out of descriptors, or this process cannot be seen: nothing at all.
        assert!(procs::Line::of(10, |_| Err(error(libc::EMFILE))).is_err());
        assert!(procs::Line::of(10, |p| if p == 10 { Ok((9, 1)) } else { Err(error(libc::EMFILE)) }).is_err());
        assert!(procs::Line::of(10, |_| Err(error(libc::ENOENT))).is_err());
    }

    #[test]
    fn the_one_that_kills_and_its_parents_are_spared() {
        if let Ok(tag) = std::env::var("SHELL_TEST_INNER") {
            // It is of it, and so are its parents: that is not "nobody left".
            assert_eq!(hunt(&tag), Verdict::Left);
            println!("still here");
            return;
        }
        let tag = fresh("t");
        let script = "\"$0\" the_one_that_kills --nocapture; echo parent too";
        let me = std::env::current_exe().unwrap();
        let out = Command::new("sh").args(["-c", script]).arg(me).env("PHOLINK_TERMINAL", &tag).env("SHELL_TEST_INNER", &tag).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        assert!(text.contains("still here") && text.contains("parent too"), "{text}");
    }

    #[test]
    fn a_child_is_killed_whatever_it_has() {
        let home = Home::new();
        let shell = home.shell(&hex());
        // (Of the session only, and deaf.)
        shell.input(b"env -i /bin/sh -c 'trap \"\" HUP; echo $$ >p; while :; do /bin/sleep 0.2; done' &\n");
        let pid = number(&home.0.join("p"));
        shell.kill();
        assert!(!alive(pid));
    }

    #[test]
    fn reaped_means_the_number_is_not_used() {
        // A session of ours with the number a shell had: not the shell's.
        let other = session("sleep", &["60"], "");
        let (home, pid) = (Home::new(), other.0.id() as i32);
        let shell = home.shell(&fresh("t"));
        shell.kill();
        until("reaped", || shell.reaped());
        shell.becomes(pid);
        shell.kill();
        assert!(alive(pid));
    }

    #[test]
    fn one_that_hides_its_memory_is_not_said_to_be_gone() {
        if std::env::var_os("SHELL_TEST_HIDES").is_some() {
            // SAFETY: plain numbers.
            unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0) };
            println!("hidden");
            return std::thread::sleep(Duration::from_secs(20));
        }
        let tag = hex();
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args(["one_that_hides", "--nocapture"]).env("SHELL_TEST_HIDES", "1").env("PHOLINK_TERMINAL", &tag);
        let other = Bystander(command.stdout(std::process::Stdio::null()).spawn().unwrap());
        until("hidden", || std::fs::read(format!("/proc/{}/environ", other.0.id())).is_err());
        assert!(alive(other.0.id() as i32) || !procs::shows_all());
        let here = procs::Line::of(std::process::id() as i32, |_| Ok((1, 0))).unwrap();
        let seen = procs::scan(&target(&tag), &here).unwrap();
        assert!(seen.unreadable || !procs::shows_all(), "{seen:?}");
        assert!(!seen.spared && seen.found.is_empty());
        // Gone after for a while, it is still not known.
        let verdict = super::imp::pursue_for(&target(&tag), Duration::from_millis(300));
        assert!(matches!(verdict, Verdict::Unknown) || !procs::shows_all(), "{verdict:?}");
        let verdict = hunt(&tag);
        assert!(!matches!(verdict, Verdict::Clean | Verdict::Hidden) || verdict == Verdict::Hidden && !procs::shows_all());
    }

    #[test]
    fn only_what_is_known_is_forgotten() {
        let (home, tag) = (Home::new(), hex());
        let e = entry(&tag, 0, 0);
        let state = note(&home, &e);
        for verdict in [Verdict::Left, Verdict::Unknown, Verdict::Hidden] {
            assert!(!super::imp::forget(&state, &e, &target(&tag), verdict));
            assert_eq!(home.noted(), [record::Entry { faint: verdict != Verdict::Left, ..e.clone() }], "{verdict:?}");
        }
        assert!(super::imp::forget(&state, &e, &target(&tag), Verdict::Clean));
        assert!(home.noted().is_empty());
    }

    #[test]
    fn what_is_not_known_evicts_nobody() {
        let home = Home::new();
        let tag = |i: usize| format!("{i:032x}");
        let state = note(&home, &entry(&tag(0), 0, 0));
        // Newer ones than those that are left, again and again.
        for i in 1..40 {
            record::put(&state, &entry(&tag(i), 0, 0)).unwrap();
            if i > 5 {
                record::faint(&state, &tag(i));
            }
        }
        let noted = home.noted();
        // (The order they are hunted in is from the end.)
        assert_eq!(noted.iter().filter(|e| e.faint).count(), 10);
        assert!((0..6).all(|i| noted[10 + i].tag == tag(i) && !noted[10 + i].faint), "{noted:?}");
    }

    #[test]
    fn what_is_spared_is_told_from_what_cannot_be_read() {
        let me = std::process::id() as i32;
        let tag = hex();
        let one = Bystander::new(&tag);
        let pid = one.0.id() as i32;
        // All of the line can be seen: it is found.
        let line = procs::Line::of(me, |p| Ok((1, if p == me { 1 } else { 0 }))).unwrap();
        let seen = procs::scan(&target(&tag), &line).unwrap();
        assert!(seen.found.iter().any(|f| f.0 == pid) && !seen.spared, "{seen:?}");
        // It is one that started us.
        let line = procs::Line::of(me, |p| Ok((if p == me { pid } else { 1 }, 1))).unwrap();
        let seen = procs::scan(&target(&tag), &line).unwrap();
        assert!(seen.found.is_empty() && seen.spared, "{seen:?}");
        // It may be, as old as it is.
        let old = |p: i32| if p == me { Ok((pid + 1_000_000, u64::MAX)) } else { Err(std::io::Error::from_raw_os_error(libc::ENOENT)) };
        let line = procs::Line::of(me, old).unwrap();
        let seen = procs::scan(&target(&tag), &line).unwrap();
        assert!(seen.found.is_empty() && seen.spared, "{seen:?}");
        // Another's: neither.
        let seen = procs::scan(&target(&hex()), &line).unwrap();
        assert!(seen.found.is_empty() && !seen.spared, "{seen:?}");
        assert!(alive(pid));
    }

    #[test]
    fn a_shell_that_outlived_a_crash_goes_with_its_session() {
        let (home, tag) = (Home::new(), hex());
        // (Not a child of this process: started by one that is gone.)
        let script = "cd \"$0\"; trap '' HUP; env -i /bin/sh -c 'trap \"\" HUP; echo $$ >p; while :; do /bin/sleep 0.2; done' & echo $$ >q; wait; sleep 60";
        std::thread::sleep(Duration::from_millis(30));
        let started = Command::new("setsid").args(["-f", "sh", "-c", script]).arg(&home.0).env("PHOLINK_TERMINAL", &tag).status();
        assert!(started.unwrap().success());
        let (pid, inner) = (number(&home.0.join("q")), number(&home.0.join("p")));
        sweep(&note(&home, &entry(&tag, pid, procs::started(pid).unwrap())));
        assert!(!alive(pid) && !alive(inner), "{} {}", alive(pid), alive(inner));
    }

    /// An earlier run was replaced by exec, or crashed, with a shell open.
    fn left_by(how: &str) {
        let Ok(dir) = std::env::var("SHELL_TEST_LEFT") else {
            let home = Home::new();
            let out = Command::new(std::env::current_exe().unwrap())
                .args([&format!("left_by_{how}"), "--nocapture", "--test-threads=1"])
                .env("SHELL_TEST_LEFT", &home.0)
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
            let pids: Vec<i32> = "abc".chars().map(|f| number(&home.0.join(f.to_string()))).collect();
            let left = |i: usize| alive(pids[i]);
            let grouped = std::env::var_os("PHOLINK_TEST_CGROUP").is_some();
            if how == "exec" {
                assert!(text.contains("swept"), "{text}");
            } else {
                assert!(left(1), "{text}");
                assert_eq!(home.noted().len(), 1);
                sweep(&home.0.join("terminal.json"));
            }
            until("both gone", || !left(0) && !left(1));
            // Nothing says whose it is, except its session as long as the
            // shell's number is taken, and the cgroup.
            if how == "exec" || grouped {
                assert!(!left(2), "{text}");
            }
            // SAFETY: plain numbers; of this test.
            unsafe { libc::kill(pids[2], libc::SIGKILL) };
            home.forgotten();
            return;
        };
        let state = Path::new(&dir).join("terminal.json");
        if std::env::var_os("SHELL_TEST_SWEEP").is_some() {
            let pid = record::load(&state)[0].pid;
            assert!(Path::new(&format!("/proc/{pid}")).exists());
            sweep(&state);
            until("forgotten", || record::load(&state).is_empty() || !procs::shows_all());
            until("reaped", || !Path::new(&format!("/proc/{pid}")).exists());
            println!("swept");
            return;
        }
        let home = std::mem::ManuallyDrop::new(Home(dir.clone().into()));
        std::thread::sleep(Duration::from_millis(30));
        let shell = home.shell(&hex());
        shell.input(
            b"(trap '' HUP; echo $(exec sh -c 'echo $PPID') >a; exec sleep 60) &\n\
              setsid sh -c 'trap \"\" HUP; echo $$ >b; exec sleep 61' &\n\
              env -i /bin/sh -c 'trap \"\" HUP; echo $$ >c; exec /bin/sleep 62' &\n",
        );
        for f in ["a", "b", "c"] {
            number(&home.0.join(f));
        }
        if how == "exec" {
            use std::os::unix::process::CommandExt;
            let e = Command::new(std::env::current_exe().unwrap()).args(std::env::args_os().skip(1)).env("SHELL_TEST_SWEEP", "1").exec();
            panic!("{e}");
        }
        // SAFETY: no pointers.
        unsafe { libc::_exit(1) };
    }

    #[test]
    fn left_by_exec() {
        left_by("exec");
    }

    #[test]
    fn left_by_crash() {
        left_by("crash");
    }

    #[test]
    fn a_resize_waits_for_nobody() {
        let home = Home::new();
        let shell = home.shell(&fresh("t"));
        let busy = shell.busy_screen();
        let began = Instant::now();
        let other = shell.clone();
        let done = std::thread::spawn(move || other.resize(100, 30));
        while !done.is_finished() && began.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(done.is_finished());
        drop(busy);
        // And is heard of by whoever looks next.
        shell.input(b"printf '\\033[2J\\033[1;90Hx%s\\n' yz\n");
        until("wide", || shell.screen().lines().any(|l| l.len() == 92 && l.ends_with("xyz")));
    }

    // ---- With a cgroup (PHOLINK_TEST_CGROUP: where this may make one) ----

    fn grouped() -> bool {
        let is = std::env::var_os("PHOLINK_TEST_CGROUP").is_some();
        if !is {
            println!("not tried: no cgroup");
        }
        is
    }

    #[test]
    fn what_a_service_was_handed_is_not_killed() {
        if !grouped() {
            return;
        }
        let tag = hex();
        let text = cgroup::text("self").unwrap();
        let up = PathBuf::from(format!("/sys/fs/cgroup{}", cgroup::path(&text).unwrap()));
        let dir = up.join(format!("{tag}.service"));
        std::fs::create_dir(&dir).unwrap();
        let mut service = Bystander::new(&tag);
        let pid = service.0.id();
        std::fs::write(dir.join("cgroup.procs"), format!("{pid}\n")).unwrap();
        hunt(&tag);
        let spared = alive(pid as i32);
        std::fs::write(up.join("cgroup.procs"), format!("{pid}\n")).unwrap();
        hunt(&tag);
        let killed = !alive(pid as i32);
        service.0.wait().unwrap();
        std::fs::remove_dir(&dir).unwrap();
        assert!(spared && killed, "{spared} {killed}");
    }

    #[test]
    fn a_group_holds_all_whatever_they_clear() {
        if !grouped() {
            return;
        }
        let (home, tag) = (Home::new(), hex());
        let other = Bystander::new("");
        let shell = home.shell(&tag);
        let dir = shell.group().expect("a cgroup");
        assert!(dir.is_dir() && home.noted()[0].cgroup.ends_with(&format!("/pholink-shell-{tag}")));
        // Clears both marks, as nothing without a cgroup finds; in folders of
        // its own below; a daemon.
        shell.input(
            format!(
                "setsid env -i /bin/sh -c 'trap \"\" HUP TERM; echo $$ >a; while :; do /bin/sleep 1; done' &\n\
                 mkdir -p {0}/x/y; sh -c 'echo $$ >{0}/x/y/cgroup.procs; exec setsid env -i /bin/sh -c \"trap : HUP; echo \\$\\$ >b; /bin/sleep 60; :\"' &\n\
                 (setsid env -i /bin/sh -c '/bin/sleep 60 & echo $! >c' &)\n\
                 echo $$ >d\n",
                dir.display()
            )
            .as_bytes(),
        );
        let pids: Vec<i32> = "abcd".chars().map(|f| number(&home.0.join(f.to_string()))).collect();
        for pid in &pids {
            assert!(std::fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap().contains(&tag), "from its first moment");
        }
        // This process and its other children are where they were.
        for pid in [std::process::id(), other.0.id()] {
            assert!(!std::fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap().contains("pholink-shell"));
        }
        shell.kill();
        let left: Vec<_> = pids.iter().filter(|p| alive(**p)).collect();
        assert!(left.is_empty(), "{left:?} of {pids:?}");
        until("the folder goes", || !dir.exists());
        assert!(alive(other.0.id() as i32));
        home.forgotten();
    }

    #[test]
    fn a_group_is_killed_as_one() {
        if !grouped() {
            return;
        }
        let tag = hex();
        let group = cgroup::Group::make(&tag).unwrap();
        let mut one = Bystander::new("");
        std::fs::write(group.dir().join("cgroup.procs"), format!("{}\n", one.0.id())).unwrap();
        assert!(group.populated().unwrap());
        let again = cgroup::Group::open(&group.path, &tag).unwrap();
        assert!(cgroup::Group::open(&group.path, &hex()).is_none());
        again.kill().unwrap();
        until("killed", || !alive(one.0.id() as i32) && !group.populated().unwrap());
        one.0.wait().unwrap();
        group.remove();
        assert!(!group.dir().exists() && !again.populated().unwrap());
    }

    #[test]
    fn its_own_end_ends_the_group() {
        if !grouped() {
            return;
        }
        let home = Home::new();
        let shell = home.shell(&hex());
        let dir = shell.group().unwrap();
        shell.input(b"setsid env -i /bin/sh -c 'trap \"\" HUP; echo $$ >a; while :; do /bin/sleep 1; done' &\n");
        let pid = number(&home.0.join("a"));
        shell.input(b"exit\n");
        until("ended", || shell.ended());
        until("all", || !alive(pid) && !dir.exists());
    }

    #[test]
    fn what_this_program_is_in_is_not_killed() {
        // Alone in a process: it goes into the cgroup itself.
        if std::env::var_os("SHELL_TEST_IN").is_none() {
            if grouped() {
                let out = Command::new(std::env::current_exe().unwrap()).args(["what_this_program", "--nocapture"]).env("SHELL_TEST_IN", "1").output().unwrap();
                let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
                assert!(text.contains("still here"), "{text}");
            }
            return;
        }
        let home = Home::new();
        let shell = home.shell(&hex());
        let dir = shell.group().unwrap();
        let pid = shell.pid();
        let mut out = Bystander::new("");
        std::fs::write(dir.join("cgroup.procs"), format!("{}\n", std::process::id())).unwrap();
        shell.kill();
        assert!(!alive(pid));
        println!("still here");
        // (And out again, so that the folder can go.)
        let up = std::fs::read_to_string(dir.join("../cgroup.procs")).unwrap();
        std::fs::write(dir.join("../cgroup.procs"), format!("{}\n", std::process::id())).unwrap();
        let _ = (up, out.0.kill());
        until("the folder goes", || !dir.exists());
    }

    #[test]
    fn without_a_cgroup_it_works_too() {
        let home = Home::new();
        let seen = Seen::default();
        let shell = Shell::spawn_with(80, 24, &hex(), Setup { group: false, ..home.setup(vec!["/bin/sh".into()]) }).unwrap();
        assert!(shell.group().is_none() && home.noted()[0].cgroup.is_empty());
        shell.attach(seen.sink());
        shell.input(b"echo a''b\n");
        until("echo", || seen.has("ab"));
        shell.kill();
        until("ended", || shell.ended());
    }

    /// Processes that live only as long as it takes to make the next one (with
    /// the same memory, so that this is as short as can be).
    #[test]
    fn inner_racer() {
        const STACK: usize = 16 * 1024;
        const STACKS: usize = 4096;
        struct Racer {
            file: std::ffi::CString,
            stacks: *mut u8,
            end: i64,
            i: u64,
        }
        fn now() -> i64 {
            // SAFETY: a null pointer is allowed.
            unsafe { libc::time(std::ptr::null_mut()) }
        }
        // SAFETY (of all in it): only one of them goes on at a time, each on
        // a stack that the one thousands before it has left long ago.
        extern "C" fn step(racer: *mut libc::c_void) -> i32 {
            unsafe {
                let r = racer.cast::<Racer>();
                (*r).i += 1;
                let i = (*r).i;
                if i % 20 == 0 {
                    let fd = libc::open((*r).file.as_ptr(), libc::O_WRONLY | libc::O_CREAT, 0o600);
                    libc::pwrite(fd, (&i as *const u64).cast(), 8, 0);
                    libc::close(fd);
                }
                // (Not faster than the dead are cleared away: at the limit of
                // processes it would end by itself, and prove nothing.)
                libc::usleep(300);
                while now() < (*r).end && libc::clone(step, (*r).stacks.add((i as usize % STACKS + 1) * STACK).cast(), libc::CLONE_VM | libc::SIGCHLD, racer) < 0 {
                    libc::usleep(1000);
                }
                libc::_exit(0)
            }
        }
        let Ok(file) = std::env::var("SHELL_TEST_RACER") else { return };
        let stacks = Box::leak(vec![0u8; STACK * (STACKS + 1)].into_boxed_slice()).as_mut_ptr();
        // SAFETY: plain numbers.
        unsafe { libc::signal(libc::SIGHUP, libc::SIG_IGN) };
        let mut racer = Racer { file: std::ffi::CString::new(file).unwrap(), stacks, end: now() + 14, i: 0 };
        step((&raw mut racer).cast());
    }

    /// So that looking at all of them takes a while.
    fn crowd() -> Vec<Bystander> {
        (0..300).map(|_| Bystander::new("")).collect()
    }

    fn beats(file: &Path) -> bool {
        let before = std::fs::read(file).unwrap_or_default();
        std::thread::sleep(Duration::from_millis(400));
        std::fs::read(file).unwrap_or_default() != before
    }

    fn race(home: &Home, shell: &Shell) -> Vec<PathBuf> {
        let me = std::env::current_exe().unwrap();
        let files: Vec<_> = (0..3).map(|i| home.0.join(format!("race{i}"))).collect();
        for f in &files {
            shell.input(format!("SHELL_TEST_RACER={} {} inner_racer --test-threads=1 >/dev/null 2>&1 &\n", f.display(), me.display()).as_bytes());
        }
        until("they race", || files.iter().all(|f| beats(f)));
        files
    }

    /// That it goes on, left alone, for as long as it is looked at below.
    #[test]
    #[ignore = "thousands of processes: by themselves, and where the dead are cleared away (in a container: --init)"]
    fn fork_racers_do_not_end_by_themselves() {
        let home = Home::new();
        let shell = home.shell(&fresh("t"));
        let files = race(&home, &shell);
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            assert!(files.iter().all(|f| beats(f)));
        }
        shell.kill();
        until("ended", || shell.ended());
    }

    #[test]
    #[ignore = "thousands of processes: by themselves, and where the dead are cleared away (in a container: --init)"]
    fn fork_racers_are_killed() {
        let (home, _crowd) = (Home::new(), crowd());
        let shell = home.shell(&fresh("t"));
        let files = race(&home, &shell);
        let began = Instant::now();
        shell.kill();
        assert!(began.elapsed() < Duration::from_secs(3));
        until("ended", || shell.ended());
        // Never said to be done when it is not.
        let noted = !home.noted().is_empty();
        let left: Vec<_> = files.iter().filter(|f| beats(f)).collect();
        println!("after {:?}: {} left, noted {noted}", began.elapsed(), left.len());
        assert!(left.is_empty() || noted, "{left:?}");
        // (Their own end is far later than this.)
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end && files.iter().any(|f| beats(f)) {}
        assert!(!files.iter().any(|f| beats(f)));
        home.forgotten();
    }

    #[test]
    fn refuses_what_cannot_be() {
        let setup = |shells: Vec<PathBuf>| Setup { shells, home: "/tmp".into(), user: "t".into(), env: vec![], group: false, state: None };
        assert!(Shell::spawn_with(80, 24, "", setup(vec!["/bin/sh".into()])).is_err());
        assert!(Shell::spawn_with(80, 24, "a\0b", setup(vec!["/bin/sh".into()])).is_err());
        assert!(Shell::spawn_with(80, 24, "t", setup(vec!["/etc/passwd".into(), "/bin".into(), "sh".into()])).is_err());
        assert!(supported());
    }

    #[test]
    fn an_account_without_a_login_has_none() {
        use super::imp::{login_shell, LOGIN};
        let home = Home::new();
        let made = |name: &str, mode: u32| {
            use std::os::unix::fs::PermissionsExt;
            let path = home.0.join(name);
            std::fs::write(&path, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
            path
        };
        let (good, plain, nologin, falsy) = (made("fish", 0o700), made("plain", 0o600), made("nologin", 0o700), made("false", 0o700));
        let listed: String = ["/bin/sh", "sh", "/nonexistent", home.0.to_str().unwrap(), "# comment"]
            .iter()
            .map(|s| s.to_string())
            .chain([&good, &plain, &nologin, &falsy].map(|p| p.display().to_string()))
            .map(|l| l + "\n")
            .collect();
        let unlisted = made("other", 0o700);
        // Not a login shell, not listed, not absolute, not there, a folder,
        // not executable; a list that cannot be read.
        for shell in [&nologin, &falsy, &unlisted, Path::new("sh"), Path::new("/nonexistent"), &home.0, &plain, Path::new("/"), Path::new("# comment"), Path::new("/bin/sh ")] {
            assert_eq!(login_shell(shell, &listed), None, "{shell:?}");
            LOGIN.set((Some(shell.into()), listed.clone()));
            assert!(!supported() && Shell::spawn(80, 24, None).is_err(), "{shell:?}");
        }
        assert_eq!(login_shell(&good, ""), None);
        assert_eq!(login_shell(&good, &format!("{}x\n", good.display())), None);
        assert_eq!(login_shell(&good, &listed), Some(good.clone()));
        // None configured means /bin/sh; not so when there is no entry.
        assert_eq!(login_shell(Path::new(""), ""), Some("/bin/sh".into()));
        LOGIN.set((Some("".into()), String::new()));
        assert!(supported());
        LOGIN.set((None, listed));
        assert!(!supported() && Shell::spawn(80, 24, None).is_err());
    }
}
