//! The folder files are received in: `Downloads/PhoLink` of the user this
//! program runs as. Every step is relative to a folder that is open already,
//! so nobody can put a link in the way between a look and a use.

/// What a file may be called here: the last part of `name`, without what is
/// not seen or turns the text around, and not hidden. None: nothing is left.
pub fn clean_name(name: &str) -> Option<String> {
    let unseen = |c: char| c.is_control() || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{fff0}'..='\u{ffff}' | '\u{e0000}'..='\u{e0fff}');
    let last = name.rsplit(['/', '\\']).next()?;
    let kept: String = last.chars().filter(|c| !unseen(*c)).map(|c| if c.is_whitespace() { ' ' } else if ":*?\"<>|".contains(c) { '_' } else { c }).collect();
    let kept = kept.trim_start_matches(|c: char| c == '.' || c == ' ').trim_end_matches(|c: char| c == '.' || c == ' ');
    if kept.is_empty() {
        return None;
    }
    // (What begins with a dash is an option to many programs.)
    let kept = if kept.starts_with('-') { format!("_{kept}") } else { kept.to_string() };
    let (stem, ending) = split(&kept);
    Some(cut(stem, MOST_CHARS - ending.chars().count(), MOST_BYTES - ending.len()) + ending)
}

const MOST_CHARS: usize = 120;
/// (A file system takes 255, and a number may have to fit, too.)
const MOST_BYTES: usize = 200;

/// The name, and its ending if that is a short one.
fn split(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(at) if at > 0 && name.len() - at <= 16 => name.split_at(at),
        _ => (name, ""),
    }
}

fn cut(text: &str, chars: usize, bytes: usize) -> String {
    let mut out = String::new();
    for c in text.chars().take(chars) {
        if out.len() + c.len_utf8() > bytes {
            break;
        }
        out.push(c);
    }
    out
}

#[cfg(target_os = "linux")]
pub use here::{home, supported, Inbox, Part};

#[cfg(not(target_os = "linux"))]
pub fn supported() -> bool {
    false
}

#[cfg(target_os = "linux")]
mod here {
    use std::ffi::CString;
    use std::fs::File;
    use std::io::{Error, ErrorKind, Result, Write};
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};

    /// What has to stay free.
    const FREE: u64 = 500 * 1024 * 1024;
    const DOWNLOADS: &str = "Downloads";
    pub const FOLDER: &str = "PhoLink";

    /// Not for a service (no login shell, or root): whose folder would it be?
    pub fn supported() -> bool {
        // SAFETY: no arguments, cannot fail.
        super::super::shell::supported() && unsafe { libc::geteuid() } != 0
    }

    pub fn home() -> Option<PathBuf> {
        std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_absolute())
    }

    fn c(name: &str) -> Result<CString> {
        CString::new(name).map_err(|_| ErrorKind::InvalidInput.into())
    }

    fn open(dir: &File, name: &str, flags: i32, mode: libc::mode_t) -> Result<File> {
        let name = c(name)?;
        // SAFETY: an open descriptor and a string that ends.
        let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags | libc::O_NOFOLLOW | libc::O_CLOEXEC, mode as libc::c_uint) };
        if fd < 0 {
            return Err(Error::last_os_error());
        }
        // SAFETY: just opened, and nobody else's.
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    /// This user's own, where nobody else writes.
    fn ours(dir: &File) -> Result<()> {
        let m = dir.metadata()?;
        // SAFETY: no arguments, cannot fail.
        if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o022 != 0 {
            return Err(ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }

    fn folder(dir: &File, name: &str, mode: libc::mode_t) -> Result<File> {
        let text = c(name)?;
        // SAFETY: an open descriptor and a string that ends.
        if unsafe { libc::mkdirat(dir.as_raw_fd(), text.as_ptr(), mode) } != 0 {
            let e = Error::last_os_error();
            if e.kind() != ErrorKind::AlreadyExists {
                return Err(e);
            }
        }
        open(dir, name, libc::O_RDONLY | libc::O_DIRECTORY, 0)
    }

    /// The folder, open.
    pub struct Inbox(File);

    impl Inbox {
        pub fn open(home: &Path) -> Result<Inbox> {
            let home = File::open(home)?;
            let m = home.metadata()?;
            // SAFETY: no arguments, cannot fail.
            if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o002 != 0 {
                return Err(ErrorKind::PermissionDenied.into());
            }
            let downloads = folder(&home, DOWNLOADS, 0o755)?;
            let m = downloads.metadata()?;
            // SAFETY: no arguments, cannot fail.
            if m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o002 != 0 {
                return Err(ErrorKind::PermissionDenied.into());
            }
            let inbox = folder(&downloads, FOLDER, 0o700)?;
            ours(&inbox)?;
            Ok(Inbox(inbox))
        }

        pub fn path(home: &Path) -> PathBuf {
            home.join(DOWNLOADS).join(FOLDER)
        }

        /// Whether a file of `size` fits, with room to spare.
        pub fn fits(&self, size: u64) -> bool {
            // SAFETY: zero is a valid value of it, and it is written by the call.
            let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
            let known = unsafe { libc::fstatvfs(self.0.as_raw_fd(), &mut s) } == 0;
            known && (s.f_bavail as u64).saturating_mul(s.f_frsize as u64) >= size.saturating_add(FREE)
        }

        /// What an earlier run of this program left half received.
        pub fn sweep(&self) {
            let Ok(list) = std::fs::read_dir(format!("/proc/self/fd/{}", self.0.as_raw_fd())) else { return };
            for name in list.flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| is_part(n)) {
                self.remove(&name);
            }
        }

        fn remove(&self, name: &str) {
            if let Ok(name) = c(name) {
                // SAFETY: an open descriptor and a string that ends.
                unsafe { libc::unlinkat(self.0.as_raw_fd(), name.as_ptr(), 0) };
            }
        }

        /// A new file, not seen by its name until it is whole.
        pub fn part(self) -> Result<Part> {
            let name = format!(".{}.part", crate::pairing::to_hex(&crate::pairing::random_bytes(16)));
            let file = open(&self.0, &name, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL, 0o600)?;
            Ok(Part { dir: self, name, file, kept: false })
        }
    }

    pub fn is_part(name: &str) -> bool {
        name.strip_prefix('.').and_then(|n| n.strip_suffix(".part")).is_some_and(|n| n.len() == 32 && n.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
    }

    /// A file that is being received. Deleted unless it was kept.
    pub struct Part {
        dir: Inbox,
        name: String,
        file: File,
        kept: bool,
    }

    impl Part {
        pub fn write(&mut self, data: &[u8]) -> Result<()> {
            self.file.write_all(data)
        }

        pub fn sync(&self) -> Result<()> {
            self.file.sync_all()
        }

        /// Under `name`, or that with a number: never in place of another file.
        pub fn keep(mut self, name: &str) -> Result<String> {
            let (stem, ending) = super::split(name);
            let from = c(&self.name)?;
            for n in 0..1000 {
                let name = if n == 0 { name.to_string() } else { format!("{stem} ({n}){ending}") };
                let to = c(&name)?;
                let dir = self.dir.0.as_raw_fd();
                // SAFETY: an open descriptor and strings that end.
                if unsafe { libc::renameat2(dir, from.as_ptr(), dir, to.as_ptr(), libc::RENAME_NOREPLACE) } == 0 {
                    self.kept = true;
                    let _ = self.dir.0.sync_all();
                    return Ok(name);
                }
                let e = Error::last_os_error();
                if e.kind() != ErrorKind::AlreadyExists {
                    return Err(e);
                }
            }
            Err(ErrorKind::AlreadyExists.into())
        }
    }

    impl Drop for Part {
        fn drop(&mut self) {
            if !self.kept {
                self.dir.remove(&self.name);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_only_a_name() {
        for (said, is) in [
            ("report.pdf", "report.pdf"),
            ("/etc/passwd", "passwd"),
            ("..\\..\\evil.exe", "evil.exe"),
            ("../../.bashrc", "bashrc"),
            ("...hidden", "hidden"),
            (" a  b.txt. ", "a  b.txt"),
            ("ảnh đẹp.png", "ảnh đẹp.png"),
            ("a\nb\t\u{7}c.txt", "abc.txt"),
            ("invoice\u{202e}fdp.exe", "invoicefdp.exe"),
            ("a\u{200b}\u{feff}b", "ab"),
            ("a\u{a0}\u{3000}b", "a  b"),
            ("C:x?.txt", "C_x_.txt"),
            ("-rf.txt", "_-rf.txt"),
        ] {
            assert_eq!(clean_name(said).as_deref(), Some(is), "{said:?}");
        }
        for none in ["", "/", "a/", ".", "..", "...", " . ", "\u{202e}", "\0", "x/.."] {
            assert_eq!(clean_name(none), None, "{none:?}");
        }
        let long = clean_name(&format!("{}.tar.gz", "a".repeat(500))).unwrap();
        assert!(long.chars().count() == 120 && long.ends_with(".gz"));
        let wide = clean_name(&format!("{}.png", "ế".repeat(300))).unwrap();
        assert!(wide.len() <= 200 && wide.ends_with("ế.png"), "{}", wide.len());
        let odd = clean_name(&format!("a.{}", "b".repeat(300))).unwrap();
        assert_eq!(odd.chars().count(), 120);
        for said in ["..", "a/../b", "\u{202e}..x", "....", "-", "a:b", "CON"] {
            let again = clean_name(said).map(|n| clean_name(&n).unwrap());
            assert_eq!(again, clean_name(said), "{said}");
        }
    }

    #[cfg(target_os = "linux")]
    mod folder {
        use super::super::here::*;
        use std::os::unix::fs::{symlink, PermissionsExt};
        use std::path::PathBuf;

        struct Dir(PathBuf);

        impl Dir {
            fn new() -> Self {
                let dir = std::env::temp_dir().join(format!("pholink-inbox-{}", crate::pairing::to_hex(&crate::pairing::random_bytes(6))));
                std::fs::create_dir(&dir).unwrap();
                std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
                Self(dir)
            }
            fn list(&self) -> Vec<String> {
                let mut all: Vec<_> = std::fs::read_dir(Inbox::path(&self.0)).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
                all.sort();
                all
            }
        }

        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        #[test]
        fn a_whole_file_appears_under_its_name_and_never_in_place_of_another() {
            let d = Dir::new();
            for (n, name) in ["a.txt", "a (1).txt", "a (2).txt"].iter().enumerate() {
                let mut part = Inbox::open(&d.0).unwrap().part().unwrap();
                part.write(format!("file {n}").as_bytes()).unwrap();
                assert!(d.list().iter().filter(|n| is_part(n)).count() == 1);
                assert_eq!(part.keep("a.txt").unwrap(), *name);
            }
            assert_eq!(d.list(), ["a (1).txt", "a (2).txt", "a.txt"]);
            assert_eq!(std::fs::read_to_string(Inbox::path(&d.0).join("a.txt")).unwrap(), "file 0");
            let mode = |p: PathBuf| std::fs::metadata(p).unwrap().permissions().mode() & 0o7777;
            assert_eq!((mode(Inbox::path(&d.0)), mode(Inbox::path(&d.0).join("a.txt"))), (0o700, 0o600));
        }

        #[test]
        fn a_half_one_is_deleted() {
            let d = Dir::new();
            let mut part = Inbox::open(&d.0).unwrap().part().unwrap();
            part.write(b"half").unwrap();
            drop(part);
            assert!(d.list().is_empty());
            // Also what a crash left; and nothing else.
            let left = format!(".{}.part", "0a".repeat(16));
            for name in [left.as_str(), ".other.part", "mine.part", ".bashrc"] {
                std::fs::write(Inbox::path(&d.0).join(name), "x").unwrap();
            }
            Inbox::open(&d.0).unwrap().sweep();
            assert_eq!(d.list(), [".bashrc", ".other.part", "mine.part"]);
        }

        #[test]
        fn links_and_folders_of_others_are_refused() {
            for which in ["Downloads", "Downloads/PhoLink"] {
                let (d, elsewhere) = (Dir::new(), Dir::new());
                std::fs::create_dir_all(d.0.join(which).parent().unwrap()).unwrap();
                symlink(&elsewhere.0, d.0.join(which)).unwrap();
                assert!(Inbox::open(&d.0).is_err(), "{which}");
                assert!(std::fs::read_dir(&elsewhere.0).unwrap().next().is_none());
            }
            for (which, mode) in [("", 0o777), ("Downloads", 0o777), ("Downloads/PhoLink", 0o777), ("Downloads/PhoLink", 0o770)] {
                let d = Dir::new();
                std::fs::create_dir_all(d.0.join("Downloads/PhoLink")).unwrap();
                for p in ["Downloads", "Downloads/PhoLink"] {
                    std::fs::set_permissions(d.0.join(p), std::fs::Permissions::from_mode(0o700)).unwrap();
                }
                assert!(Inbox::open(&d.0).is_ok());
                std::fs::set_permissions(d.0.join(which), std::fs::Permissions::from_mode(mode)).unwrap();
                assert!(Inbox::open(&d.0).is_err(), "{which:?} {mode:o}");
            }
            // A file, or a pipe, where the folder should be.
            let d = Dir::new();
            std::fs::create_dir(d.0.join("Downloads")).unwrap();
            std::fs::write(d.0.join("Downloads/PhoLink"), "x").unwrap();
            assert!(Inbox::open(&d.0).is_err());
        }

        /// Swapped for a link after it was opened: what was opened is written to.
        #[test]
        fn a_folder_swapped_meanwhile_changes_nothing() {
            let (d, elsewhere) = (Dir::new(), Dir::new());
            let mut part = Inbox::open(&d.0).unwrap().part().unwrap();
            std::fs::rename(Inbox::path(&d.0), d.0.join("aside")).unwrap();
            symlink(&elsewhere.0, Inbox::path(&d.0)).unwrap();
            part.write(b"x").unwrap();
            part.keep("a.txt").unwrap();
            assert!(d.0.join("aside/a.txt").exists() && std::fs::read_dir(&elsewhere.0).unwrap().next().is_none());
        }

        /// A link under the very name is not followed, and not replaced.
        #[test]
        fn a_link_of_the_same_name_stays() {
            let (d, elsewhere) = (Dir::new(), Dir::new());
            let inbox = Inbox::open(&d.0).unwrap();
            symlink(elsewhere.0.join("target"), Inbox::path(&d.0).join("a.txt")).unwrap();
            let part = inbox.part().unwrap();
            assert_eq!(part.keep("a.txt").unwrap(), "a (1).txt");
            assert!(!elsewhere.0.join("target").exists());
        }

        #[test]
        fn room_is_left() {
            let d = Dir::new();
            let inbox = Inbox::open(&d.0).unwrap();
            assert!(!inbox.fits(u64::MAX) && !inbox.fits(u64::MAX / 2));
        }
    }
}
