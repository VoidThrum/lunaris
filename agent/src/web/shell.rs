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

pub use imp::{kill_tagged, supported, Shell};

#[cfg(not(target_os = "linux"))]
mod imp {
    use super::Out;
    use std::sync::Arc;

    pub struct Shell(());

    pub fn supported() -> bool {
        false
    }

    pub fn kill_tagged(tag: &str) {}

    impl Shell {
        pub fn spawn(cols: u16, rows: u16, tag: &str) -> std::io::Result<Arc<Shell>> {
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
    use super::{procs, Out, CHUNK, WINDOW};
    use std::collections::VecDeque;
    use std::ffi::{CStr, CString, OsString};
    use std::io::{Error, ErrorKind, Result};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::path::PathBuf;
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
    }

    struct Core {
        master: OwnedFd,
        wake: OwnedFd,
        pid: std::sync::atomic::AtomicI32,
        tag: Vec<u8>,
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

    pub fn supported() -> bool {
        // SAFETY: no arguments, cannot fail.
        unsafe { libc::geteuid() != 0 && libc::getuid() != 0 }
    }

    /// Kills everything of ours that was started with this tag.
    pub fn kill_tagged(tag: &str) {
        if !tag.is_empty() {
            procs::hunt(tag.as_bytes(), None, HUNT);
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
    fn start(slave: RawFd, shells: &[(CString, [*const libc::c_char; 2])], home: &CStr, env: &[*const libc::c_char]) -> Result<i32> {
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
            let pid = libc::fork();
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
        pub fn spawn(cols: u16, rows: u16, tag: &str) -> Result<Arc<Shell>> {
            let (shell, dir, user) = passwd().unwrap_or_default();
            let home = std::env::var_os("HOME").filter(|h| !h.is_empty()).map_or(dir, PathBuf::from);
            // (Tests: not whatever the user of this computer has set up.)
            let shell = if cfg!(test) { "/bin/sh".into() } else { shell };
            let shells = vec![shell, "/bin/bash".into(), "/bin/sh".into()];
            Self::spawn_with(cols, rows, tag, Setup { shells, home, user, env: std::env::vars_os().collect() })
        }

        pub(super) fn spawn_with(cols: u16, rows: u16, tag: &str, mut setup: Setup) -> Result<Arc<Shell>> {
            if !supported() {
                return Err(Error::new(ErrorKind::PermissionDenied, "not as root"));
            }
            if tag.is_empty() {
                return Err(ErrorKind::InvalidInput.into());
            }
            if setup.home.as_os_str().is_empty() {
                setup.home = "/".into();
            }
            setup.shells.retain(|s| {
                let executable = c(s).is_ok_and(|s| {
                    // SAFETY: `s` lives through the call.
                    unsafe { libc::access(s.as_ptr(), libc::X_OK) == 0 }
                });
                s.is_absolute() && s.is_file() && executable
            });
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
            let pid = start(slave.as_raw_fd(), &shells, &home, &env)?;
            drop(slave);

            let state = State { kept: VecDeque::new(), total: 0, attached: None, last_id: 0, size, back: None };
            let core = Arc::new(Core {
                master,
                wake,
                pid: pid.into(),
                tag: tag.as_bytes().to_vec(),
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
                // SAFETY: a child of ours not reaped yet.
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                    libc::waitpid(pid, std::ptr::null_mut(), 0);
                }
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
            {
                let mut state = lock(&self.0.state);
                state.size = size;
                state.back = None;
                set_size(self.0.master.as_raw_fd(), size);
            }
            lock(&self.0.screen).resize(size.0, size.1);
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
            lock(&self.0.screen).text()
        }

        /// The shell is gone (its last output may still be on its way).
        pub fn ended(&self) -> bool {
            self.0.exited.load(SeqCst)
        }

        /// Kills the shell and all it started, and waits for that.
        pub fn kill(&self) {
            let until = Instant::now() + KILL;
            loop {
                let reaped = match self.0.reaped.try_lock() {
                    Ok(reaped) => Some(reaped),
                    Err(std::sync::TryLockError::Poisoned(p)) => Some(p.into_inner()),
                    Err(_) => None,
                };
                if let Some(reaped) = reaped {
                    let left = until.saturating_duration_since(Instant::now());
                    procs::hunt(&self.0.tag, (!*reaped).then(|| self.0.pid.load(SeqCst)), HUNT.min(left));
                    break;
                }
                if Instant::now() >= until {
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

        /// Stands for the kernel giving the number to another process.
        pub(super) fn reaped_as(&self, pid: i32) -> bool {
            self.0.pid.store(pid, SeqCst);
            *lock(&self.0.reaped)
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
            let pid = self.pid.load(SeqCst);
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
            {
                let mut reaped = lock(&self.reaped);
                if !procs::hunt(&self.tag, (!gone).then_some(pid), HUNT) {
                    tracing::warn!("Something started in the terminal could not be ended");
                }
                if !gone {
                    // SAFETY: a child of ours that ended and was not reaped.
                    unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) };
                }
                *reaped = true;
            }
            self.exited.store(true, SeqCst);
            self.notify();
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
            lock(&self.screen).feed(data);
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

/// Finding and killing what a shell started.
#[cfg(target_os = "linux")]
mod procs {
    use std::collections::HashSet;
    use std::io::{ErrorKind, Read};
    use std::time::{Duration, Instant};

    /// What a program has to end by itself.
    const GRACE: Duration = Duration::from_millis(200);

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
    fn belongs(pid: i32, entry: &[u8], shell: Option<i32>) -> std::io::Result<Option<u64>> {
        let gone = |e: std::io::Error| match e.raw_os_error() {
            Some(libc::ENOENT | libc::ESRCH) => Ok(None),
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
        if shell.is_some_and(|s| s == pid || s == stat.session) {
            return Ok(Some(stat.started));
        }
        match read(pid, "environ") {
            Ok(env) => Ok(env.split(|b| *b == 0).any(|v| v == entry).then_some(stat.started)),
            Err(e) if e.kind() == ErrorKind::PermissionDenied => Ok(None),
            Err(e) => gone(e),
        }
    }

    /// This process and those that started it: never killed. Err: not all of
    /// them can be told now, and then nobody is killed by what is found.
    fn ourselves() -> std::io::Result<HashSet<i32>> {
        let mut pid = std::process::id() as i32;
        let mut line = HashSet::from([0, 1]);
        while line.insert(pid) {
            let stat = parse(&read(pid, "stat")?).ok_or(ErrorKind::InvalidData)?;
            pid = stat.ppid;
        }
        Ok(line)
    }

    /// Those that belong to it, and whether all could be looked at. Err: /proc
    /// could not be read through.
    fn scan(entry: &[u8], shell: Option<i32>) -> std::io::Result<(Vec<(i32, u64)>, bool)> {
        let ours = ourselves()?;
        let (mut found, mut sure) = (Vec::new(), true);
        for dir in std::fs::read_dir("/proc")? {
            let Some(pid) = dir?.file_name().to_str().and_then(|n| n.parse::<i32>().ok()) else { continue };
            if !ours.contains(&pid) {
                match belongs(pid, entry, shell) {
                    Ok(Some(started)) => found.push((pid, started)),
                    Ok(None) => {}
                    Err(_) => sure = false,
                }
            }
        }
        Ok((found, sure))
    }

    /// Signals exactly the process that was found: it is held by a descriptor
    /// and looked at again, as the number may be another's by now.
    fn signal(pid: i32, started: u64, signal: i32, entry: &[u8], shell: Option<i32>) {
        // SAFETY: plain numbers and a null pointer, which is allowed there.
        unsafe {
            let fd = libc::syscall(libc::SYS_pidfd_open, pid, 0) as i32;
            if fd < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
                return;
            }
            if matches!(belongs(pid, entry, shell), Ok(Some(s)) if s == started) {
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

    /// Kills what has the tag, and what is in the session of `shell` (a child
    /// not reaped yet). False when something is left after `limit`.
    pub fn hunt(tag: &[u8], shell: Option<i32>, limit: Duration) -> bool {
        let entry = [b"PHOLINK_TERMINAL=", tag].concat();
        let began = Instant::now();
        let mut asked = HashSet::new();
        // Twice nobody: one scan may miss a child born while it goes by.
        let mut clean = 0;
        loop {
            match scan(&entry, shell) {
                Ok((found, true)) if found.is_empty() => {
                    clean += 1;
                    if clean == 2 {
                        return true;
                    }
                    continue;
                }
                Ok((found, _)) => {
                    clean = 0;
                    for (pid, started) in found {
                        if began.elapsed() >= GRACE {
                            signal(pid, started, libc::SIGKILL, &entry, shell);
                        } else if asked.insert((pid, started)) {
                            signal(pid, started, libc::SIGHUP, &entry, shell);
                        }
                    }
                }
                Err(_) => {
                    clean = 0;
                    // (Out of descriptors, say: at least the shell itself.)
                    if let Some(pid) = shell.filter(|_| began.elapsed() >= GRACE) {
                        // SAFETY: a child of ours, not reaped.
                        unsafe { libc::kill(pid, libc::SIGKILL) };
                    }
                }
            }
            if began.elapsed() >= limit {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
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
            Screen {
                cols,
                rows,
                grid: vec![Row::new(); rows],
                other: vec![Row::new(); rows],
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
            let width = if wide(c) { 2 } else { 1 };
            if self.x + width > self.cols {
                if self.wrap {
                    self.x = 0;
                    self.feed_line();
                } else {
                    self.x = self.cols - width;
                }
            }
            let (x, cols, insert) = (self.x, self.cols, self.insert);
            let Some(row) = self.row() else { return };
            if row.len() < x + width {
                row.resize(x + width, BLANK);
            } else if insert {
                row.splice(x..x, std::iter::repeat_n(BLANK, width));
                row.truncate(cols);
            }
            // Half of a wide one that is overwritten goes as a whole.
            if x > 0 && row.get(x).is_some_and(|c| *c == HALF) {
                if let Some(left) = row.get_mut(x - 1) {
                    *left = BLANK;
                }
            }
            if let Some(right) = row.get_mut(x + width).filter(|c| **c == HALF) {
                *right = BLANK;
            }
            if let Some(cell) = row.get_mut(x) {
                *cell = Cell(c, ['\0'; 2]);
            }
            if let Some(cell) = row.get_mut(x + 1).filter(|_| width == 2) {
                *cell = HALF;
            }
            self.x += width;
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
                b'c' => *self = Screen::new(self.cols as u16, self.rows as u16),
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
                (0, b'b') => {
                    for _ in 0..n.min(self.cols) {
                        self.put(self.last);
                    }
                }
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
            Home(dir)
        }
        fn shell(&self, tag: &str) -> Arc<Shell> {
            let mut env: Vec<_> = std::env::vars_os().filter(|(k, _)| k != "ENV" && k != "PS1").collect();
            for k in ["INVOCATION_ID", "JOURNAL_STREAM", "NOTIFY_SOCKET", "MANAGERPID", "LISTEN_FDS", "LISTEN_PID", "SYSTEMD_EXEC_PID", "PHOLINK_SECRET", "PHOLINK_TERMINAL"] {
                env.push((k.into(), "of-the-service".into()));
            }
            env.push(("KEPT_ONE".into(), "yes".into()));
            let shells = vec!["/nonexistent".into(), "/etc/passwd".into(), "/bin/sh".into()];
            Shell::spawn_with(80, 24, tag, Setup { shells, home: self.0.clone(), user: "tester".into(), env }).unwrap()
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
        assert!(shell.ended());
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
            let setup = Setup { shells: vec![path.clone()], home: home.0.clone(), user: "t".into(), env: vec![] };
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
        assert!(shell.ended() && !shell.input(b"x"));
        let left: Vec<_> = pids.iter().filter(|p| alive(**p)).collect();
        assert!(left.is_empty(), "{left:?} of {pids:?}");
        // Reaped: not even a zombie.
        assert!(!Path::new(&format!("/proc/{}", pids[7])).exists());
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
        assert!(!pids.iter().any(|p| alive(*p)));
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
        assert!(shell.ended() && began.elapsed() < Duration::from_secs(4));
    }

    #[test]
    fn tagged_ones_are_killed_and_nobody_else() {
        let tag = fresh("t");
        let (mut mine, other) = (Bystander::new(&tag), Bystander::new(&format!("{tag}0")));
        let untagged = Bystander::new("");
        kill_tagged("");
        assert!(alive(mine.0.id() as i32) && alive(untagged.0.id() as i32));
        kill_tagged(&tag);
        assert!(!alive(mine.0.id() as i32) && alive(other.0.id() as i32));
        mine.0.wait().unwrap();
    }

    #[test]
    fn the_one_that_kills_and_its_parents_are_spared() {
        if let Ok(tag) = std::env::var("SHELL_TEST_INNER") {
            kill_tagged(&tag);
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
    fn reaped_means_the_number_is_not_used() {
        // A session of ours with the number a shell had: not the shell's.
        use std::os::unix::process::CommandExt;
        let mut command = Command::new("sleep");
        command.arg("60");
        // SAFETY: setsid is async-signal-safe.
        unsafe { command.pre_exec(|| if libc::setsid() < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }) };
        let other = Bystander(command.spawn().unwrap());
        let (home, pid) = (Home::new(), other.0.id() as i32);
        let shell = home.shell(&fresh("t"));
        shell.kill();
        assert!(shell.reaped_as(pid));
        shell.kill();
        assert!(alive(pid));
    }

    #[test]
    fn refuses_what_cannot_be() {
        let setup = |shells: Vec<PathBuf>| Setup { shells, home: "/tmp".into(), user: "t".into(), env: vec![] };
        assert!(Shell::spawn_with(80, 24, "", setup(vec!["/bin/sh".into()])).is_err());
        assert!(Shell::spawn_with(80, 24, "a\0b", setup(vec!["/bin/sh".into()])).is_err());
        assert!(Shell::spawn_with(80, 24, "t", setup(vec!["/etc/passwd".into(), "/bin".into(), "sh".into()])).is_err());
        assert!(supported());
    }
}
