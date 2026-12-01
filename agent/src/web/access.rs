//! Paired devices, the password, pairing, sign-in and sessions.
//!
//! Sign-in takes both: a signature by a paired device's key over a nonce of
//! this computer, then the password. In that order, so that a stranger can
//! neither make this computer run Argon2 nor lock a paired device out:
//! failures without a valid signature count for the address only, and a
//! valid signature is looked at whatever the address did.

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

pub const MIN_PASSWORD_CHARS: usize = 12;
const MAX_PASSWORD_BYTES: usize = 256;
const PAIRING_OPEN: Duration = Duration::from_secs(120);
/// How long the person here has to accept a device that gave the code.
const PAIRING_ANSWER: Duration = Duration::from_secs(60);
/// A link has to get to the other browser first; nobody guesses 128 bits.
const LINK_OPEN: Duration = Duration::from_secs(600);
/// The one sign-in without the password, right after being let in.
const TICKET: Duration = Duration::from_secs(60);
/// Passwords tried with the right code, from all addresses together.
const PAIRING_PASSWORDS: u32 = 5;
/// Wrong codes of all addresses together. Few would let one machine with many
/// IPv6 addresses close every pairing the person here opens; so many of 31^8
/// codes find nothing (one in eight million), and behind the code there still
/// are the password and the person.
const PAIRING_TRIES: u32 = 100_000;
/// Of those, how many are logged.
const TRIES_LOGGED: u32 = 100;
const NONCE_SECS: u64 = 60;
pub const SESSION_IDLE: Duration = Duration::from_secs(30 * 60);
pub const SESSION_MAX: Duration = Duration::from_secs(12 * 3600);
const MAX_DEVICES: usize = 32;
const MAX_SESSIONS_PER_DEVICE: usize = 4;
/// Failures allowed per address (no valid signature, or pairing).
const ADDRESS_TRIES: u32 = 5;
const ADDRESS_LOCK: Duration = Duration::from_secs(60);
const MAX_ADDRESSES: usize = 4096;
/// Wrong passwords with a valid signature, per device.
const DEVICE_TRIES: u32 = 5;
const DEVICE_LOCK: Duration = Duration::from_secs(5 * 60);
const DEVICE_LOCK_MAX: Duration = Duration::from_secs(24 * 3600);
/// No 0/O, 1/I/L: the code is read from one screen and typed at another.
const CODE_ALPHABET: &[u8; 32] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ*";

/// The one refusal there is: it never says what was wrong.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct Denied;

/// What the person here allows a device.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd)]
#[serde(rename_all = "lowercase")]
pub enum Allowed {
    #[default]
    Off,
    /// They are asked each time.
    Ask,
    /// Also while nobody is here.
    Always,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
    /// Uncompressed P-256 point, hex.
    pub public_key: String,
    /// The certificate this computer had when the device was paired.
    pub cert: String,
    pub added: u64,
    #[serde(default)]
    pub last_used: u64,
    /// Where it last connected from ("": not known). For the person here to
    /// tell devices apart; nothing is decided by it.
    #[serde(default)]
    pub address: String,
    /// What it was paired by (`binding`), for what it signs: "" for one paired
    /// without (before 0.9.6, or on the page served here).
    #[serde(default)]
    pub bind: String,
    /// Whether it may open a terminal (terminal.rs).
    #[serde(default)]
    pub terminal: Allowed,
    /// Its passkey, in place of the password for a while (passkey.rs).
    #[serde(default)]
    pub remembered: super::passkey::Remembered,
    /// Whether it may send files here, each asked about (files.rs).
    #[serde(default)]
    pub files: bool,
    /// It sees the screen and does nothing here. Kept in a list of its own
    /// (`Stored`): a program before this, which would let it control, does not
    /// know it at all.
    #[serde(skip)]
    pub view: bool,
    /// When this was last written to the file.
    #[serde(skip)]
    saved: u64,
    /// Counts the times it was signed out: a sign-in under way ends with them.
    #[serde(skip)]
    outs: u64,
}

impl Device {
    /// It is here, at `ip`. Whether that is to be written: at most once an
    /// hour, or once a minute when it is somewhere else.
    fn seen(&mut self, ip: IpAddr, unix: u64) -> bool {
        let address = ip.to_canonical().to_string();
        let moved = self.address != address;
        self.address = address;
        self.last_used = unix;
        let since = unix.saturating_sub(self.saved);
        let write = since > 3600 || (moved && since > 60);
        if write {
            self.saved = unix;
        }
        write
    }
}

#[derive(Serialize, Deserialize, Default)]
struct Stored {
    #[serde(default)]
    password_hash: Option<String>,
    #[serde(default)]
    devices: Vec<Device>,
    /// In the file only: the devices that may only look.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    watchers: Vec<Device>,
}

impl Stored {
    /// As it is in the file.
    fn apart(&self) -> Stored {
        let (watchers, devices) = self.devices.iter().cloned().partition(|d| d.view);
        Stored { password_hash: self.password_hash.clone(), devices, watchers }
    }

    /// As it is in memory. A device in both lists may only look.
    fn together(mut self) -> Stored {
        let watchers = std::mem::take(&mut self.watchers);
        self.devices.retain(|d| !watchers.iter().any(|w| w.id == d.id || w.public_key == d.public_key));
        let only_look = |w: Device| Device { view: true, terminal: Allowed::Off, files: false, remembered: Default::default(), ..w };
        self.devices.extend(watchers.into_iter().map(only_look));
        self
    }
}

/// A device that gave the right code and password and waits for the person here.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Pending {
    pub name: String,
    pub address: String,
    /// Six digits shown on both screens.
    pub check: String,
}

struct Waiting {
    request: String,
    device: Device,
    pending: Pending,
    until: Instant,
    /// Came by a link over the VPN.
    ticket: bool,
}

enum Pairing {
    Closed,
    Open { code: String, tries: u32, passwords: u32, until: Instant },
    /// `verified`: the fingerprint was compared, before there was a secret for
    /// a page in between to take. Comparing it afterwards proves nothing:
    /// whoever is in between takes the secret, then steps aside.
    Link { key: [u8; 32], until: Instant, verified: bool },
    /// By a link of PhoLink's own page: taken over the direct way only, where
    /// the browser knows whom it speaks to. Never on the page served here.
    /// `certs`: the certificates the link names, as it names them.
    Direct { secret: String, certs: Vec<String>, until: Instant },
    /// A browser opened it, and was told what this computer commits to.
    Committed { waiting: Waiting, transcript: String, nonce: String },
    Waiting(Waiting),
}

#[derive(Debug, PartialEq, Eq, Clone, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PairStatus {
    Waiting,
    /// `ticket`: it may sign in once without the password.
    Accepted { device: String, cert: String, ticket: bool },
    Refused,
}

struct Session {
    device: String,
    started: Instant,
    used: Instant,
    /// Of PhoLink's own page: it goes on with a signature, never as a cookie.
    page: bool,
}

struct State {
    stored: Stored,
    pairing: Pairing,
    /// The last pairing request and what became of it, for its browser.
    answered: Option<(String, PairStatus)>,
    /// Token hash -> session.
    sessions: HashMap<[u8; 32], Session>,
    /// Request and device of one let in by a link, not signed in yet.
    ticket: Option<(String, String, Instant)>,
    /// Nonces of valid signatures, until they expire.
    used_nonces: HashMap<String, u64>,
    addresses: HashMap<IpAddr, (u32, Instant)>,
    device_failures: HashMap<String, (u32, Instant)>,
    /// What was taken back is not in the file yet.
    unsaved: bool,
}

#[derive(Default)]
pub struct Login<'a> {
    pub device: &'a str,
    pub nonce: &'a str,
    /// P1363 (r || s), hex: what WebCrypto makes.
    pub signature: &'a str,
    pub password: &'a str,
    /// In place of the password, once: the request of the link.
    pub ticket: Option<&'a str>,
    /// In place of the password: the device's passkey.
    pub passkey: Option<&'a super::passkey::Assertion>,
    /// With the password: the passkey to remember it by.
    pub remember: Option<&'a super::passkey::Key>,
}

pub struct Access {
    file: Option<PathBuf>,
    /// SHA-256 of this computer's certificate, hex.
    pub cert: String,
    nonce_key: ring::hmac::Key,
    state: Mutex<State>,
    /// Argon2 runs at once (each takes memory).
    hashing: tokio::sync::Semaphore,
    /// What happened, for the person here.
    pub log: std::sync::Arc<super::log::Log>,
    /// Raised when sessions were ended: open connections look again.
    ended: tokio::sync::watch::Sender<u64>,
}

fn random<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    SystemRandom::new().fill(&mut out).expect("the system's random source");
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.bytes().all(|b| b.is_ascii_hexdigit()) || text.len() % 2 != 0 {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok()).collect()
}

fn sha256(data: &[u8]) -> [u8; 32] {
    ring::digest::digest(&ring::digest::SHA256, data).as_ref().try_into().expect("32 bytes")
}

fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn argon() -> argon2::Argon2<'static> {
    // OWASP's Argon2id parameters; small in tests.
    let (memory, rounds) = if cfg!(test) { (64, 1) } else { (19 * 1024, 2) };
    argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, argon2::Params::new(memory, rounds, 1, None).expect("valid parameters"))
}

fn hash_password(password: &str) -> String {
    let salt = SaltString::encode_b64(&random::<16>()).expect("a salt");
    argon().hash_password(password.as_bytes(), &salt).expect("argon2").to_string()
}

fn verify_password(hash: &str, password: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|h| argon().verify_password(password.as_bytes(), &h).is_ok())
}

/// What a device signs to sign in.
/// `bind`: of its pairing, so that what one computer is given is of no use at
/// another, whatever that one says its certificate is.
pub fn login_message(origin: &str, cert: &str, device: &str, nonce: &str, bind: &str) -> String {
    bound("login", &[origin, cert, device, nonce], bind)
}

/// What it signs. Version 1 is of a device paired without a binding.
fn bound(what: &str, parts: &[&str], bind: &str) -> String {
    match bind {
        "" => format!("pholink {what} v1\n{}", parts.join("\n")),
        bind => format!("pholink {what} v2\n{}\n{bind}", parts.join("\n")),
    }
}

pub fn passkey_message(origin: &str, cert: &str, device: &str, nonce: &str, bind: &str) -> String {
    bound("passkey", &[origin, cert, device, nonce], bind)
}

pub fn logout_message(origin: &str, cert: &str, device: &str, nonce: &str, bind: &str) -> String {
    bound("logout", &[origin, cert, device, nonce], bind)
}

/// All a pairing by a link of PhoLink's page rests on. Both sides make it
/// from what they know themselves: the browser the certificates it accepts,
/// this computer those it named. The six digits and the binding come from it.
///
/// Six digits alone can be tried through by somebody in between who knows the
/// link. So this computer commits to its number before it hears the browser's,
/// and tells it after: whoever is in between has one guess in a million.
fn transcript(public_key: &str, secret: &str, cert: &str, certs: &[String], theirs: &str, ours: &str) -> String {
    format!("{public_key}\n{secret}\n{cert}\n{}\n{theirs}\n{ours}", certs.join(","))
}

fn commitment(request: &str, nonce: &str) -> String {
    hex(&sha256(format!("pholink commit v1\n{request}\n{nonce}").as_bytes()))
}

fn six_digits(transcript: &str) -> String {
    let d = sha256(format!("pholink pair v2\n{transcript}").as_bytes());
    format!("{:06}", u32::from_be_bytes([d[0], d[1], d[2], d[3]]) % 1_000_000)
}

fn binding(transcript: &str) -> String {
    hex(&sha256(format!("pholink bind v1\n{transcript}").as_bytes()))
}

/// What it signs to come back with the token of its session: a token alone,
/// taken out of a page, is worth nothing.
pub fn resume_message(origin: &str, cert: &str, device: &str, nonce: &str, token: &str, bind: &str) -> String {
    bound("resume", &[origin, cert, device, nonce, &hex(&sha256(token.as_bytes()))], bind)
}

/// The browser works the same out from the key it made (page/app.js). It
/// guards against two people pairing at once, not against somebody who
/// changes the page on its way: that is what the certificate is compared
/// for before a code is given out (cli.rs `pair`).
fn check_number(public_key: &str, code: &str) -> String {
    let d = sha256(format!("pholink pair v1\n{public_key}\n{code}").as_bytes());
    format!("{:06}", u32::from_be_bytes([d[0], d[1], d[2], d[3]]) % 1_000_000)
}

fn link_secret(key: &[u8; 32], address: IpAddr) -> String {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, key);
    hex(&ring::hmac::sign(&key, address.to_canonical().to_string().as_bytes()).as_ref()[..16])
}

/// A code as typed: case, spaces and dashes do not matter.
fn plain_code(code: &str) -> String {
    code.chars().filter(|c| !c.is_whitespace() && *c != '-').map(|c| c.to_ascii_uppercase()).collect()
}

fn clean_name(name: &str) -> String {
    let name: String = name.chars().filter(|c| c.is_alphanumeric() || " ._-()/".contains(*c)).take(48).collect();
    let name = name.trim().to_string();
    if name.is_empty() { "Browser".into() } else { name }
}

impl Access {
    /// `file`: where devices and the password hash are kept (None: nowhere,
    /// in tests). A file that cannot be read is an error: starting empty
    /// would let the next person pair as if nobody ever had.
    pub fn open(file: Option<PathBuf>, cert: String) -> Result<Self, String> {
        let stored = match file.as_deref().map(std::fs::read_to_string) {
            None => Stored::default(),
            Some(Ok(text)) => serde_json::from_str::<Stored>(&text).map_err(|e| format!("the list of paired devices cannot be read: {e}"))?.together(),
            Some(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => Stored::default(),
            Some(Err(e)) => return Err(format!("the list of paired devices cannot be read: {e}")),
        };
        Ok(Self {
            log: super::log::Log::open(file.as_deref().and_then(std::path::Path::parent)),
            file,
            cert,
            nonce_key: ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &random::<32>()),
            state: Mutex::new(State {
                stored,
                pairing: Pairing::Closed,
                answered: None,
                ticket: None,
                sessions: HashMap::new(),
                used_nonces: HashMap::new(),
                addresses: HashMap::new(),
                device_failures: HashMap::new(),
                unsaved: false,
            }),
            hashing: tokio::sync::Semaphore::new(2),
            ended: tokio::sync::watch::channel(0).0,
        })
    }

    fn entry(what: &str, device: &Device) -> super::log::Entry {
        super::log::Entry { what: what.into(), device: device.id.clone(), name: device.name.clone(), address: device.address.clone(), ..Default::default() }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn save(&self, stored: &Stored) -> Result<(), String> {
        let Some(file) = &self.file else { return Ok(()) };
        let text = serde_json::to_string_pretty(&stored.apart()).map_err(|e| e.to_string())?;
        crate::pairing::write_private(file, text.as_bytes()).map_err(|e| format!("{}: {e}", file.display()))
    }

    /// Told when sessions may have ended.
    pub fn ended(&self) -> tokio::sync::watch::Receiver<u64> {
        self.ended.subscribe()
    }

    fn end_sessions(&self, state: &mut State, which: impl Fn(&Session) -> bool) {
        state.sessions.retain(|_, s| !which(s));
        self.ended.send_modify(|n| *n += 1);
    }

    // ---- The person at this computer ----

    pub fn has_password(&self) -> bool {
        self.lock().stored.password_hash.is_some()
    }

    /// Sets the password and ends every session.
    pub fn set_password(&self, password: &str) -> Result<(), String> {
        if password.chars().count() < MIN_PASSWORD_CHARS || password.len() > MAX_PASSWORD_BYTES {
            return Err(format!("the password needs at least {MIN_PASSWORD_CHARS} characters (and at most {MAX_PASSWORD_BYTES} bytes)"));
        }
        let hash = hash_password(password);
        let mut state = self.lock();
        // In one write: never the new password with the old passkeys.
        let old = (state.stored.password_hash.replace(hash), state.stored.devices.clone());
        for device in &mut state.stored.devices {
            device.remembered.until = 0;
        }
        if let Err(e) = self.save(&state.stored) {
            (state.stored.password_hash, state.stored.devices) = old;
            return Err(e);
        }
        state.pairing = Pairing::Closed;
        state.ticket = None;
        // Tries at the old one say nothing about the new one: the person here
        // changes it because a device does not get in.
        state.device_failures.clear();
        self.end_sessions(&mut state, |_| true);
        info!("Web: the password was changed; every session ended");
        self.log.put(super::log::Entry { what: "password".into(), ..Default::default() });
        Ok(())
    }

    /// Opens pairing for two minutes; the code to type in the browser.
    pub fn open_pairing(&self, now: Instant) -> Result<String, String> {
        let mut state = self.lock();
        if state.stored.password_hash.is_none() {
            return Err("set a password first".into());
        }
        if state.stored.devices.len() >= MAX_DEVICES {
            return Err("too many paired devices: revoke one first".into());
        }
        // 31 symbols: the 32nd of the table is only there to reject it.
        let mut code = String::new();
        while code.len() < 8 {
            let symbol = CODE_ALPHABET[(random::<1>()[0] & 31) as usize];
            if symbol != b'*' {
                code.push(symbol as char);
            }
        }
        state.pairing = Pairing::Open { code: code.clone(), tries: 0, passwords: 0, until: now + PAIRING_OPEN };
        state.answered = None;
        info!("Web: pairing opened for {} s", PAIRING_OPEN.as_secs());
        Ok(format!("{}-{}", &code[..4], &code[4..]))
    }

    /// Opens pairing by link: the secret of each address's link. The one of
    /// an address is worth nothing on another, so one that was taken on the
    /// LAN cannot be used as if it came over the VPN.
    ///
    /// `verified`: the fingerprint was compared. Without that a link is only
    /// taken over the VPN (see `pair_link`).
    pub fn open_link(&self, addresses: &[IpAddr], verified: bool, now: Instant) -> Result<Vec<(IpAddr, String)>, String> {
        let mut state = self.lock();
        if state.stored.password_hash.is_none() {
            return Err("set a password first".into());
        }
        if state.stored.devices.len() >= MAX_DEVICES {
            return Err("too many paired devices: revoke one first".into());
        }
        let key = random::<32>();
        state.pairing = Pairing::Link { key, until: now + LINK_OPEN, verified };
        state.answered = None;
        info!("Web: pairing by link opened for {} s", LINK_OPEN.as_secs());
        Ok(addresses.iter().map(|ip| (*ip, link_secret(&key, *ip))).collect())
    }

    /// Opens pairing by the link for PhoLink's own page: its secret.
    pub fn open_direct(&self, certs: &[String], now: Instant) -> Result<String, String> {
        let mut state = self.lock();
        if state.stored.password_hash.is_none() {
            return Err("set a password first".into());
        }
        if state.stored.devices.len() >= MAX_DEVICES {
            return Err("too many paired devices: revoke one first".into());
        }
        let secret = hex(&random::<16>());
        state.pairing = Pairing::Direct { secret: secret.clone(), certs: certs.to_vec(), until: now + LINK_OPEN };
        state.answered = None;
        info!("Web: pairing by link opened for {} s", LINK_OPEN.as_secs());
        Ok(secret)
    }

    /// A browser that opened such a link: the request's id, and what this
    /// computer commits to. The link is used up with it.
    pub fn pair_begin(&self, secret: &str, name: &str, public_key: &str, ip: IpAddr, now: Instant) -> Result<(String, String), Denied> {
        let point = unhex(public_key).filter(|k| k.len() == 65 && k[0] == 4).ok_or(Denied)?;
        let public_key = hex(&point);
        let mut state = self.lock();
        if Self::address_locked(&state, ip, now) {
            return Err(Denied);
        }
        let (right, certs) = match &state.pairing {
            Pairing::Direct { secret, certs, until } if now < *until => (secret.clone(), certs.clone()),
            _ => return Err(Denied),
        };
        if !same(right.as_bytes(), secret.as_bytes()) {
            Self::address_failed(&mut state, ip, now);
            warn!("Web: wrong link from {ip}");
            return Err(Denied);
        }
        if state.stored.devices.iter().any(|d| d.public_key == public_key) {
            return Err(Denied);
        }
        let waiting = self.waits(public_key.clone(), name, ip, true, now);
        let (request, nonce) = (waiting.request.clone(), hex(&random::<32>()));
        // (What the browser adds comes between these two.)
        let transcript = transcript(&public_key, &right, &self.cert, &certs, "{theirs}", &nonce);
        let told = commitment(&request, &nonce);
        state.pairing = Pairing::Committed { waiting, transcript, nonce };
        Ok((request, told))
    }

    /// The browser's number, for this computer's: from here on it waits for
    /// the person here.
    pub fn pair_reveal(&self, request: &str, theirs: &str, now: Instant) -> Result<String, Denied> {
        let mut state = self.lock();
        let good = theirs.len() == 64 && theirs.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        match std::mem::replace(&mut state.pairing, Pairing::Closed) {
            Pairing::Committed { mut waiting, transcript, nonce } if good && now < waiting.until && same(waiting.request.as_bytes(), request.as_bytes()) => {
                let transcript = transcript.replacen("{theirs}", theirs, 1);
                waiting.pending.check = six_digits(&transcript);
                waiting.device.bind = binding(&transcript);
                info!("Web: device {:?} from {} waits to be accepted here", waiting.pending.name, waiting.pending.address);
                state.pairing = Pairing::Waiting(waiting);
                Ok(nonce)
            }
            other => {
                state.pairing = other;
                Err(Denied)
            }
        }
    }

    pub fn close_pairing(&self) {
        self.lock().pairing = Pairing::Closed;
    }

    pub fn pending(&self, now: Instant) -> Option<Pending> {
        match &self.lock().pairing {
            Pairing::Waiting(w) if now < w.until => Some(w.pending.clone()),
            _ => None,
        }
    }

    /// The person's answer to the device with this check number (so that an
    /// answer cannot land on another one that came in between).
    #[cfg(test)]
    pub fn answer(&self, check: &str, accept: bool, now: Instant) -> Result<(), String> {
        self.answer_as(check, accept, false, now)
    }

    /// `view`: it may only look.
    pub fn answer_as(&self, check: &str, accept: bool, view: bool, now: Instant) -> Result<(), String> {
        let mut state = self.lock();
        let waiting = match std::mem::replace(&mut state.pairing, Pairing::Closed) {
            Pairing::Waiting(w) if now < w.until && w.pending.check == check => w,
            other => {
                state.pairing = other;
                return Err("no such device is waiting".into());
            }
        };
        if !accept {
            info!("Web: device {:?} from {} refused here", waiting.pending.name, waiting.pending.address);
            self.log.put(super::log::Entry { what: "refused".into(), name: waiting.pending.name, address: waiting.pending.address, ..Default::default() });
            state.answered = Some((waiting.request, PairStatus::Refused));
            return Ok(());
        }
        let device = Device { view, ..waiting.device };
        state.ticket = waiting.ticket.then(|| (waiting.request.clone(), device.id.clone(), now + TICKET));
        state.stored.devices.push(device.clone());
        if let Err(e) = self.save(&state.stored) {
            state.stored.devices.pop();
            state.ticket = None;
            state.answered = Some((waiting.request, PairStatus::Refused));
            return Err(e);
        }
        info!("Web: device {:?} ({}) paired", device.name, device.id);
        let detail = if view { "view".into() } else { String::new() };
        self.log.put(super::log::Entry { address: waiting.pending.address.clone(), detail, ..Self::entry("paired", &device) });
        state.answered = Some((waiting.request, PairStatus::Accepted { device: device.id, cert: self.cert.clone(), ticket: waiting.ticket }));
        Ok(())
    }

    pub fn devices(&self) -> Vec<Device> {
        self.lock().stored.devices.clone()
    }

    /// A signed-in device opened a session from `ip` (a page that comes back
    /// with its session does not sign in again).
    pub fn seen(&self, id: &str, ip: IpAddr, unix: u64) {
        let mut state = self.lock();
        let Some(device) = state.stored.devices.iter_mut().find(|d| d.id == id) else { return };
        if device.seen(ip, unix) {
            if let Err(e) = self.save(&state.stored) {
                warn!("Web: the list of devices could not be saved: {e}");
            }
        }
    }

    /// Whether a device may only look; also one that is not known (any more).
    pub fn only_looks(&self, id: &str) -> bool {
        self.lock().stored.devices.iter().find(|d| d.id == id).is_none_or(|d| d.view)
    }

    /// From now on it may only look, also when that cannot be written. What it
    /// has open ends. The way back is to pair it again.
    pub fn look_only(&self, id: &str) -> Result<(), String> {
        let mut state = self.lock();
        let Some(device) = state.stored.devices.iter_mut().find(|d| d.id == id) else {
            return Err("no such device".into());
        };
        if device.view {
            // (Not "ok" while the file still says more.)
            return if state.unsaved { self.save_now(&mut state) } else { Ok(()) };
        }
        (device.view, device.terminal, device.remembered) = (true, Allowed::Off, Default::default());
        device.files = false;
        device.outs += 1;
        let entry = Self::entry("allowed", device);
        self.log.put(super::log::Entry { detail: "view".into(), ..entry });
        self.end_sessions(&mut state, |s| s.device == id);
        self.save_now(&mut state)
    }

    fn save_now(&self, state: &mut State) -> Result<(), String> {
        let saved = self.save(&state.stored);
        state.unsaved = saved.is_err();
        saved
    }

    pub fn terminal_allowed(&self, id: &str) -> Allowed {
        self.lock().stored.devices.iter().find(|d| d.id == id).map_or(Allowed::Off, |d| d.terminal)
    }

    /// Less holds also when the file cannot be written; more does not.
    pub fn allow_terminal(&self, id: &str, allowed: Allowed) -> Result<(), String> {
        let mut state = self.lock();
        let Some(device) = state.stored.devices.iter_mut().find(|d| d.id == id) else {
            return Err("no such device".into());
        };
        if device.view && allowed != Allowed::Off {
            return Err("that device may only look".into());
        }
        let old = std::mem::replace(&mut device.terminal, allowed);
        let saved = self.save(&state.stored);
        state.unsaved |= saved.is_err() && allowed < old;
        if saved.is_err() && allowed > old {
            if let Some(device) = state.stored.devices.iter_mut().find(|d| d.id == id) {
                device.terminal = old;
            }
        }
        if saved.is_ok() || allowed < old {
            if let Some(device) = state.stored.devices.iter().find(|d| d.id == id) {
                let mode = match allowed { Allowed::Off => "off", Allowed::Ask => "ask", Allowed::Always => "always" };
                self.log.put(super::log::Entry { detail: format!("terminal {mode}"), ..Self::entry("allowed", device) });
            }
        }
        // An open terminal looks again.
        self.ended.send_modify(|n| *n += 1);
        saved
    }

    /// Removes a device and ends its sessions.
    pub fn revoke(&self, id: &str) -> Result<(), String> {
        let mut state = self.lock();
        let Some(at) = state.stored.devices.iter().position(|d| d.id == id) else {
            return Err("no such device".into());
        };
        let device = state.stored.devices.remove(at);
        // Ended also when the file cannot be written.
        self.end_sessions(&mut state, |s| s.device == id);
        info!("Web: device {:?} ({}) revoked", device.name, device.id);
        self.log.put(Self::entry("removed", &device));
        let saved = self.save(&state.stored);
        state.unsaved = saved.is_err();
        saved
    }

    // ---- The network ----

    /// Of this very address: a LAN is one /64 (and every fe80:: is), and one
    /// neighbour's tries must not keep the others out. Guessing from many
    /// addresses is bounded by the pairing (PAIRING_TRIES, PAIRING_PASSWORDS).
    fn address_locked(state: &State, ip: IpAddr, now: Instant) -> bool {
        state.addresses.get(&ip).is_some_and(|(n, at)| *n >= ADDRESS_TRIES && now.duration_since(*at) < ADDRESS_LOCK)
    }

    fn address_failed(state: &mut State, ip: IpAddr, now: Instant) {
        if state.addresses.len() >= MAX_ADDRESSES && !state.addresses.contains_key(&ip) {
            state.addresses.retain(|_, (_, at)| now.duration_since(*at) < ADDRESS_LOCK);
            // Counted all the same: a full table is no way around it.
            if state.addresses.len() >= MAX_ADDRESSES {
                if let Some(oldest) = state.addresses.iter().min_by_key(|(_, (_, at))| *at).map(|(ip, _)| *ip) {
                    state.addresses.remove(&oldest);
                }
            }
        }
        let entry = state.addresses.entry(ip).or_insert((0, now));
        if now.duration_since(entry.1) >= ADDRESS_LOCK {
            entry.0 = 0;
        }
        *entry = (entry.0 + 1, now);
    }

    /// Whether the page should offer pairing now.
    pub fn pairing_open(&self, now: Instant) -> bool {
        matches!(&self.lock().pairing, Pairing::Open { until, .. } if now < *until)
    }

    /// For the person here: also pairing by link.
    pub fn link_open(&self, now: Instant) -> bool {
        matches!(&self.lock().pairing, Pairing::Link { until, .. } | Pairing::Direct { until, .. } | Pairing::Committed { waiting: Waiting { until, .. }, .. } if now < *until)
    }

    /// A browser that opened the link: (request id, check number). `local`:
    /// the address it came to; `vpn`: over the VPN, where nobody is in between.
    pub fn pair_link(&self, secret: &str, name: &str, public_key: &str, ip: IpAddr, local: IpAddr, vpn: bool, now: Instant) -> Result<(String, String), Denied> {
        let point = unhex(public_key).filter(|k| k.len() == 65 && k[0] == 4).ok_or(Denied)?;
        let public_key = hex(&point);
        let mut state = self.lock();
        if Self::address_locked(&state, ip, now) {
            return Err(Denied);
        }
        let right = match &state.pairing {
            Pairing::Link { key, until, verified } if now < *until && (*verified || vpn) => link_secret(key, local),
            _ => return Err(Denied),
        };
        if !same(right.as_bytes(), secret.as_bytes()) {
            Self::address_failed(&mut state, ip, now);
            warn!("Web: wrong link from {ip}");
            return Err(Denied);
        }
        if state.stored.devices.iter().any(|d| d.public_key == public_key) {
            return Err(Denied);
        }
        Ok(self.wait(&mut state, public_key, name, &right, ip, vpn, now))
    }

    /// The device waits for the person here. `ticket`: it may sign in once
    /// without the password. Not on a LAN: there the password, typed into this
    /// computer's own page, is what a device slipped in by somebody in between
    /// does not have.
    fn wait(&self, state: &mut State, public_key: String, name: &str, code: &str, ip: IpAddr, ticket: bool, now: Instant) -> (String, String) {
        let check = check_number(&public_key, code);
        let mut waiting = self.waits(public_key, name, ip, ticket, now);
        waiting.pending.check = check.clone();
        let request = waiting.request.clone();
        info!("Web: device {:?} from {} waits to be accepted here", waiting.pending.name, waiting.pending.address);
        state.pairing = Pairing::Waiting(waiting);
        (request, check)
    }

    fn waits(&self, public_key: String, name: &str, ip: IpAddr, ticket: bool, now: Instant) -> Waiting {
        let device = Device {
            view: false,
            files: false,
            id: hex(&random::<16>()),
            name: clean_name(name),
            public_key,
            cert: self.cert.clone(),
            added: unix_now(),
            last_used: 0,
            address: ip.to_canonical().to_string(),
            bind: String::new(),
            terminal: Allowed::Off,
            remembered: Default::default(),
            saved: 0,
            outs: 0,
        };
        let pending = Pending { name: device.name.clone(), address: ip.to_canonical().to_string(), check: String::new() };
        Waiting { request: hex(&random::<16>()), device, pending, until: now + PAIRING_ANSWER, ticket }
    }

    /// A browser gives the code and the password: (request id, check number).
    pub async fn pair(&self, code: &str, password: &str, name: &str, public_key: &str, ip: IpAddr, now: Instant) -> Result<(String, String), Denied> {
        let point = unhex(public_key).filter(|k| k.len() == 65 && k[0] == 4).ok_or(Denied)?;
        let code = plain_code(code);
        let (hash, stamp) = {
            let mut state = self.lock();
            if Self::address_locked(&state, ip, now) || password.len() > MAX_PASSWORD_BYTES {
                return Err(Denied);
            }
            let Pairing::Open { code: right, tries, passwords, until } = &mut state.pairing else { return Err(Denied) };
            if now >= *until {
                state.pairing = Pairing::Closed;
                return Err(Denied);
            }
            if *tries >= PAIRING_TRIES {
                return Err(Denied);
            }
            // Counted before anything else: tries sent at once count too.
            *tries += 1;
            let (right, until, over, logged) = (right.clone(), *until, *tries >= PAIRING_TRIES, *tries <= TRIES_LOGGED);
            let ok = same(right.as_bytes(), code.as_bytes());
            if ok {
                // Before the password is looked at: tries at once count too.
                if *passwords >= PAIRING_PASSWORDS {
                    return Err(Denied);
                }
                *passwords += 1;
            }
            if !ok {
                Self::address_failed(&mut state, ip, now);
                if logged {
                    warn!("Web: wrong pairing code from {ip}");
                }
            }
            if !ok {
                if over {
                    state.pairing = Pairing::Closed;
                    warn!("Web: pairing closed after {PAIRING_TRIES} tries");
                }
                return Err(Denied);
            }
            (state.stored.password_hash.clone().ok_or(Denied)?, (right, until))
        };
        if !self.password_ok(hash, password).await {
            let mut state = self.lock();
            Self::address_failed(&mut state, ip, now);
            if matches!(&state.pairing, Pairing::Open { code, passwords, .. } if *code == stamp.0 && *passwords >= PAIRING_PASSWORDS) {
                state.pairing = Pairing::Closed;
            }
            drop(state);
            warn!("Web: pairing from {ip} refused");
            return Err(Denied);
        }
        let public_key = hex(&point);
        let mut state = self.lock();
        // Still the same pairing: not closed, replaced or taken meanwhile.
        let (right, until) = stamp;
        let still = match &state.pairing {
            Pairing::Open { code, until: u, .. } => *code == right && *u == until,
            _ => false,
        };
        if !still || state.stored.devices.iter().any(|d| d.public_key == public_key) {
            return Err(Denied);
        }
        Ok(self.wait(&mut state, public_key, name, &right, ip, false, now))
    }

    pub fn pair_status(&self, request: &str, now: Instant) -> PairStatus {
        let state = self.lock();
        match &state.pairing {
            Pairing::Waiting(w) if now < w.until && same(w.request.as_bytes(), request.as_bytes()) => return PairStatus::Waiting,
            _ => {}
        }
        match &state.answered {
            Some((r, status)) if same(r.as_bytes(), request.as_bytes()) => status.clone(),
            _ => PairStatus::Refused,
        }
    }

    async fn password_ok(&self, hash: String, password: &str) -> bool {
        let Ok(_permit) = self.hashing.acquire().await else { return false };
        let password = password.to_string();
        tokio::task::spawn_blocking(move || verify_password(&hash, &password)).await.unwrap_or(false)
    }

    /// A nonce to sign. Nothing is kept for it (strangers may ask for as
    /// many as they like): it says itself when it was made and that it is
    /// this computer's.
    pub fn nonce(&self, unix: u64) -> String {
        let mut body = unix.to_be_bytes().to_vec();
        body.extend(random::<16>());
        let mac = ring::hmac::sign(&self.nonce_key, &body);
        body.extend(&mac.as_ref()[..16]);
        hex(&body)
    }

    fn nonce_fresh(&self, nonce: &str, unix: u64) -> bool {
        let Some(body) = unhex(nonce).filter(|b| b.len() == 40) else { return false };
        let mac = ring::hmac::sign(&self.nonce_key, &body[..24]);
        let made = u64::from_be_bytes(body[..8].try_into().expect("8 bytes"));
        same(&mac.as_ref()[..16], &body[24..]) && made <= unix && unix - made < NONCE_SECS
    }

    fn signed(&self, state: &State, login: &Login<'_>, origin: &str, unix: u64) -> bool {
        self.signed_by(state, login.device, login.nonce, login.signature, &login_message(origin, &self.cert, login.device, login.nonce, Self::bind(state, login.device)), unix)
    }

    fn bind<'s>(state: &'s State, device: &str) -> &'s str {
        state.stored.devices.iter().find(|d| d.id == device).map_or("", |d| &d.bind)
    }

    /// Takes a nonce: it counts once. (One text for one nonce: hex in either
    /// case is the same nonce.)
    fn use_nonce(state: &mut State, nonce: &str, unix: u64) -> bool {
        state.used_nonces.retain(|_, made| unix.saturating_sub(*made) < NONCE_SECS * 2);
        state.used_nonces.insert(nonce.to_ascii_lowercase(), unix).is_none()
    }

    /// The session of a token, for the device that signed in with it and no
    /// other: it shows its key again. Using it keeps it.
    pub fn resume(&self, token: &str, nonce: &str, signature: &str, origin: &str, unix: u64, now: Instant) -> Result<Device, Denied> {
        let device = self.peek(token, now).ok_or(Denied)?;
        {
            let mut state = self.lock();
            let message = resume_message(origin, &self.cert, &device.id, nonce, token, &device.bind);
            if !self.signed_by(&state, &device.id, nonce, signature, &message, unix) || !Self::use_nonce(&mut state, nonce, unix) {
                warn!("Web: a session of device {} was asked for without its key", device.id);
                return Err(Denied);
            }
        }
        self.session(token, now).ok_or(Denied)
    }

    fn signed_by(&self, state: &State, device: &str, nonce: &str, signature: &str, message: &str, unix: u64) -> bool {
        let Some(device) = state.stored.devices.iter().find(|d| d.id == device) else { return false };
        // Paired under another certificate: to be paired again.
        if device.cert != self.cert || !self.nonce_fresh(nonce, unix) {
            return false;
        }
        let (Some(key), Some(signature)) = (unhex(&device.public_key), unhex(signature)) else { return false };
        ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, key)
            .verify(message.as_bytes(), &signature)
            .is_ok()
    }

    /// Whether the device is (still) paired here: a page can say so instead
    /// of asking for a password in vain. Nobody guesses an id.
    pub fn known(&self, id: &str) -> bool {
        self.lock().stored.devices.iter().any(|d| d.id == id && d.cert == self.cert)
    }

    /// Signs a device in: the session's token.
    pub async fn login(&self, login: Login<'_>, origin: &str, ip: IpAddr, unix: u64, now: Instant) -> Result<String, Denied> {
        let (hash, outs) = {
            let mut state = self.lock();
            if !self.signed(&state, &login, origin, unix) {
                if !Self::address_locked(&state, ip, now) {
                    warn!("Web: sign-in without a paired device's key from {ip}");
                    self.log.often(super::log::Entry { what: "stranger".into(), address: ip.to_canonical().to_string(), ..Default::default() });
                }
                Self::address_failed(&mut state, ip, now);
                return Err(Denied);
            }
            if !Self::use_nonce(&mut state, login.nonce, unix) {
                return Err(Denied);
            }
            // Let in by a link just now: its key, and what only it was told.
            if let Some(ticket) = login.ticket {
                let good = matches!(&state.ticket, Some((request, device, until)) if now < *until && device == login.device && same(request.as_bytes(), ticket.as_bytes()));
                if !good {
                    return Err(Denied);
                }
                state.ticket = None;
                return self.sign_in(&mut state, login.device, ip, origin, unix, now);
            }
            // Counted apart: getting in by the one clears no wrong tries of the
            // other, and those shut the other out neither.
            let counted = if login.passkey.is_some() { format!("{} passkey", login.device) } else { login.device.to_string() };
            let failures = state.device_failures.entry(counted.clone()).or_insert((0, now));
            // After every five in a row it waits, twice as long each time: a
            // stolen device does not get to try for ever.
            let rounds = failures.0 / DEVICE_TRIES;
            let wait = DEVICE_LOCK.saturating_mul(1 << rounds.saturating_sub(1).min(16)).min(DEVICE_LOCK_MAX);
            let waiting = failures.0 > 0 && failures.0 % DEVICE_TRIES == 0 && now.duration_since(failures.1) < wait;
            if waiting || login.password.len() > MAX_PASSWORD_BYTES {
                return Err(Denied);
            }
            // Counted in advance: tries sent at once count too.
            *failures = (failures.0.saturating_add(1), now);
            if let Some(passkey) = login.passkey {
                let challenge = super::passkey::challenge(&passkey_message(origin, &self.cert, login.device, login.nonce, Self::bind(&state, login.device)));
                let device = state.stored.devices.iter().find(|d| d.id == login.device).ok_or(Denied)?;
                let good = device.remembered.fresh(unix) && device.remembered.key.as_ref().is_some_and(|k| super::passkey::verify(k, passkey, &challenge, origin));
                if !good {
                    warn!("Web: wrong passkey from device {} at {ip}", login.device);
                    self.log.often(super::log::Entry { address: ip.to_canonical().to_string(), ..Self::entry("wrong", device) });
                    return Err(Denied);
                }
                state.device_failures.remove(&counted);
                return self.sign_in(&mut state, login.device, ip, origin, unix, now);
            }
            let outs = state.stored.devices.iter().find(|d| d.id == login.device).map_or(0, |d| d.outs);
            (state.stored.password_hash.clone().ok_or(Denied)?, outs)
        };
        if !self.password_ok(hash.clone(), login.password).await {
            warn!("Web: wrong password from device {} at {ip}", login.device);
            if let Some(device) = self.lock().stored.devices.iter().find(|d| d.id == login.device) {
                self.log.often(super::log::Entry { address: ip.to_canonical().to_string(), ..Self::entry("wrong", device) });
            }
            return Err(Denied);
        }
        let mut state = self.lock();
        // Revoked, or the password changed, while it was checked.
        if state.stored.password_hash.as_deref() != Some(&hash) {
            return Err(Denied);
        }
        state.device_failures.remove(login.device);
        // Or signed out: what was asked for before that is over, too.
        if state.stored.devices.iter().find(|d| d.id == login.device).is_none_or(|d| d.outs != outs) {
            return Err(Denied);
        }
        let token = self.sign_in(&mut state, login.device, ip, origin, unix, now)?;
        if let (Some(key), Some(device)) = (login.remember, state.stored.devices.iter_mut().find(|d| d.id == login.device)) {
            let before = device.remembered.clone();
            if device.remembered.renew(key, unix) {
                info!("Web: device {} may sign in with its passkey for {} days", login.device, super::passkey::DAYS);
                if let Err(e) = self.save(&state.stored) {
                    warn!("Web: the list of devices could not be saved: {e}");
                    if let Some(device) = state.stored.devices.iter_mut().find(|d| d.id == login.device) {
                        device.remembered = before;
                    }
                }
            }
        }
        Ok(token)
    }

    /// What a device has of a passkey here: "off", "allowed", "ready" or
    /// "expired".
    pub fn passkey(&self, id: &str, unix: u64) -> &'static str {
        self.lock().stored.devices.iter().find(|d| d.id == id && d.cert == self.cert).map_or("off", |d| d.remembered.state(unix))
    }

    pub fn remembers(&self, id: &str, key: &super::passkey::Key, unix: u64) -> bool {
        self.lock().stored.devices.iter().any(|d| d.id == id && d.remembered.fresh(unix) && d.remembered.key.as_ref() == Some(key))
    }

    /// The person here allows a passkey, or takes it back. Either way the one
    /// there was counts no more.
    pub fn files_allowed(&self, id: &str) -> bool {
        self.lock().stored.devices.iter().any(|d| d.id == id && d.files && !d.view)
    }

    /// Less holds also when it cannot be written; more does not.
    pub fn allow_files(&self, id: &str, on: bool) -> Result<(), String> {
        let mut state = self.lock();
        let Some(device) = state.stored.devices.iter_mut().find(|d| d.id == id) else {
            return Err("no such device".into());
        };
        if device.view && on {
            return Err("that device may only look".into());
        }
        let old = std::mem::replace(&mut device.files, on);
        let entry = super::log::Entry { detail: format!("files {}", if on { "on" } else { "off" }), ..Self::entry("allowed", device) };
        let saved = self.save(&state.stored);
        if saved.is_ok() || !on {
            self.log.put(entry);
            state.unsaved = saved.is_err();
        } else if let Some(device) = state.stored.devices.iter_mut().find(|d| d.id == id) {
            device.files = old;
        }
        saved
    }

    pub fn allow_passkey(&self, id: &str, on: bool) -> Result<(), String> {
        let mut state = self.lock();
        let Some(device) = state.stored.devices.iter_mut().find(|d| d.id == id) else {
            return Err("no such device".into());
        };
        if device.view && on {
            return Err("that device may only look".into());
        }
        device.remembered = super::passkey::Remembered { allowed: on, ..Default::default() };
        let saved = self.save(&state.stored);
        if saved.is_ok() || !on {
            if let Some(device) = state.stored.devices.iter().find(|d| d.id == id) {
                self.log.put(super::log::Entry { detail: format!("passkey {}", if on { "on" } else { "off" }), ..Self::entry("allowed", device) });
            }
        }
        if let (Err(_), Some(device)) = (&saved, state.stored.devices.iter_mut().find(|d| d.id == id)) {
            device.remembered.allowed = false;
        }
        // (Less than before, either way.)
        state.unsaved = saved.is_err();
        saved
    }

    /// The password is asked for again. (In memory also when it cannot be
    /// written.)
    fn forget(&self, state: &mut State, which: impl Fn(&Device) -> bool) -> Result<(), String> {
        let mut some = state.unsaved;
        for device in state.stored.devices.iter_mut().filter(|d| which(d)) {
            device.outs += 1;
        }
        for device in state.stored.devices.iter_mut().filter(|d| d.remembered.until > 0 && which(d)) {
            device.remembered.until = 0;
            some = true;
        }
        if !some {
            return Ok(());
        }
        let saved = self.save(&state.stored);
        state.unsaved = saved.is_err();
        if let Err(e) = &saved {
            warn!("Web: the list of devices could not be saved: {e}");
        }
        saved
    }

    /// What was taken back but could not be written, tried again.
    pub fn save_again(&self) {
        let mut state = self.lock();
        if state.unsaved && self.save(&state.stored).is_ok() {
            state.unsaved = false;
            info!("Web: the list of devices is saved now");
        }
    }

    fn sign_in(&self, state: &mut State, id: &str, ip: IpAddr, origin: &str, unix: u64, now: Instant) -> Result<String, Denied> {
        let Some(device) = state.stored.devices.iter_mut().find(|d| d.id == id) else { return Err(Denied) };
        // (Seldom written: signing in is not slowed by the disk.)
        let write = device.seen(ip, unix);
        info!("Web: device {:?} ({}) signed in from {}", device.name, device.id, ip.to_canonical());
        self.log.often(super::log::Entry { address: ip.to_canonical().to_string(), ..Self::entry("signed_in", device) });
        if write {
            if let Err(e) = self.save(&state.stored) {
                warn!("Web: the list of devices could not be saved: {e}");
            }
        }
        state.sessions.retain(|_, s| alive(s, now));
        while state.sessions.values().filter(|s| s.device == id).count() >= MAX_SESSIONS_PER_DEVICE {
            let oldest = state.sessions.iter().filter(|(_, s)| s.device == id).min_by_key(|(_, s)| s.used).map(|(k, _)| *k);
            let Some(oldest) = oldest else { break };
            state.sessions.remove(&oldest);
            self.ended.send_modify(|n| *n += 1);
        }
        let token = hex(&random::<32>());
        state.sessions.insert(sha256(token.as_bytes()), Session { device: id.to_string(), started: now, used: now, page: origin == super::direct::PAGE_ORIGIN });
        Ok(token)
    }

    /// The device a session token stands for, or None; using it keeps it.
    pub fn session(&self, token: &str, now: Instant) -> Option<Device> {
        self.look_up(token, now, true)
    }

    /// Of the page served here, by its cookie. A token of PhoLink's own page
    /// is none: that one has to show its key (`resume`).
    pub fn served(&self, token: &str, now: Instant) -> Option<Device> {
        if self.lock().sessions.get(&sha256(token.as_bytes()))?.page {
            return None;
        }
        self.session(token, now)
    }

    /// As `session`, without counting as use: an open page alone must not
    /// keep its session from going idle.
    pub fn peek(&self, token: &str, now: Instant) -> Option<Device> {
        self.look_up(token, now, false)
    }

    fn look_up(&self, token: &str, now: Instant, used: bool) -> Option<Device> {
        let mut state = self.lock();
        let key = sha256(token.as_bytes());
        let session = state.sessions.get_mut(&key)?;
        if !alive(session, now) {
            state.sessions.remove(&key);
            return None;
        }
        if used {
            session.used = now;
        }
        let id = session.device.clone();
        state.stored.devices.iter().find(|d| d.id == id).cloned()
    }

    /// Ends every session of a device; it stays paired.
    /// (Ended at once, also when that cannot be written.)
    pub fn sign_out(&self, device: &str) -> Result<(), String> {
        let mut state = self.lock();
        self.end_sessions(&mut state, |s| s.device == device);
        info!("Web: device {device} signed out");
        self.forget(&mut state, |d| d.id == device)
    }

    /// The device signs itself out, also when its session has ended already.
    pub fn sign_out_signed(&self, device: &str, nonce: &str, signature: &str, origin: &str, unix: u64) -> Result<(), Denied> {
        {
            let mut state = self.lock();
            let message = logout_message(origin, &self.cert, device, nonce, Self::bind(&state, device));
            if !self.signed_by(&state, device, nonce, signature, &message, unix) || !Self::use_nonce(&mut state, nonce, unix) {
                return Err(Denied);
            }
        }
        let _ = self.sign_out(device);
        Ok(())
    }

    pub fn logout(&self, token: &str) {
        let key = sha256(token.as_bytes());
        let mut state = self.lock();
        if let Some(session) = state.sessions.remove(&key) {
            let _ = self.forget(&mut state, |d| d.id == session.device);
        }
        self.ended.send_modify(|n| *n += 1);
    }
}

fn alive(s: &Session, now: Instant) -> bool {
    now.duration_since(s.used) < SESSION_IDLE && now.duration_since(s.started) < SESSION_MAX
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};

    pub const PW: &str = "a-long-password";
    pub const ORIGIN: &str = "https://192.168.1.5:6868";

    pub struct Browser {
        key: EcdsaKeyPair,
        pub id: String,
        pub bind: String,
    }

    impl Browser {
        pub fn new() -> Self {
            let rng = SystemRandom::new();
            let doc = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
            Self { key: EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, doc.as_ref(), &rng).unwrap(), id: String::new(), bind: String::new() }
        }
        pub fn public(&self) -> String {
            hex(self.key.public_key().as_ref())
        }
        pub fn sign(&self, origin: &str, cert: &str, nonce: &str) -> String {
            let message = login_message(origin, cert, &self.id, nonce, &self.bind);
            hex(self.key.sign(&SystemRandom::new(), message.as_bytes()).unwrap().as_ref())
        }
        pub fn sign_resume(&self, origin: &str, cert: &str, nonce: &str, token: &str) -> String {
            hex(self.key.sign(&SystemRandom::new(), resume_message(origin, cert, &self.id, nonce, token, &self.bind).as_bytes()).unwrap().as_ref())
        }
        pub fn sign_logout(&self, origin: &str, cert: &str, nonce: &str) -> String {
            hex(self.key.sign(&SystemRandom::new(), logout_message(origin, cert, &self.id, nonce, &self.bind).as_bytes()).unwrap().as_ref())
        }
        /// Pairs by a link of PhoLink's page, as a browser does: the six
        /// digits it shows, worked out from what it knows itself.
        pub fn begin(&self, a: &Access, secret: &str, certs: &[String], now: Instant) -> Result<(String, String, String), Denied> {
            let (request, told) = a.pair_begin(secret, "Chrome", &self.public(), ip(), now)?;
            let theirs = hex(&random::<32>());
            let ours = a.pair_reveal(&request, &theirs, now)?;
            assert_eq!(commitment(&request, &ours), told, "what it committed to");
            let t = transcript(&self.public(), secret, &a.cert, certs, &theirs, &ours);
            Ok((request, six_digits(&t), binding(&t)))
        }
        pub async fn login(&self, a: &Access, password: &str, now: Instant) -> Result<String, Denied> {
            let nonce = a.nonce(unix_now());
            let signature = self.sign(ORIGIN, &a.cert, &nonce);
            a.login(Login { device: &self.id, nonce: &nonce, signature: &signature, password, ticket: None, ..Default::default() }, ORIGIN, ip(), unix_now(), now).await
        }
    }

    pub fn bind_of(b: &Browser, secret: &str, cert: &str, certs: &[String], theirs: &str, ours: &str) -> String {
        binding(&transcript(&b.public(), secret, cert, certs, theirs, ours))
    }

    pub fn ip() -> IpAddr {
        "192.168.1.20".parse().unwrap()
    }

    pub fn access() -> Access {
        let a = Access::open(None, "ab".repeat(32)).unwrap();
        a.set_password(PW).unwrap();
        a
    }

    pub async fn paired(a: &Access) -> Browser {
        let now = Instant::now();
        let code = a.open_pairing(now).unwrap();
        let mut b = Browser::new();
        let (request, check) = a.pair(&code, PW, "Chrome", &b.public(), ip(), now).await.unwrap();
        assert_eq!(a.pair_status(&request, now), PairStatus::Waiting);
        a.answer(&check, true, now).unwrap();
        let PairStatus::Accepted { device, .. } = a.pair_status(&request, now) else { panic!() };
        b.id = device;
        b
    }

    /// What was done is in the log, and no secret is.
    #[tokio::test]
    async fn what_only_looks_has_a_list_of_its_own() {
        let dir = std::env::temp_dir().join(format!("pholink-view-{}", crate::pairing::to_hex(&random::<6>())));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("web_access.json");
        let a = Access::open(Some(file.clone()), "ab".repeat(32)).unwrap();
        a.set_password(PW).unwrap();
        let (b, c) = (paired(&a).await, paired(&a).await);
        a.allow_terminal(&b.id, Allowed::Always).unwrap();
        a.allow_passkey(&b.id, true).unwrap();
        a.allow_files(&b.id, true).unwrap();
        let token = b.login(&a, PW, Instant::now()).await.unwrap();
        assert!(!a.only_looks(&b.id) && a.only_looks("nobody"));
        let seen = a.ended().borrow().to_owned();
        a.look_only(&b.id).unwrap();
        // What it had ends, and what else it was allowed.
        assert!(a.peek(&token, Instant::now()).is_none() && *a.ended().borrow() != seen);
        assert!(a.only_looks(&b.id) && !a.only_looks(&c.id));
        assert_eq!((a.terminal_allowed(&b.id), a.passkey(&b.id, unix_now())), (Allowed::Off, "off"));
        // Files too, also as the window shows it.
        assert!(!a.files_allowed(&b.id) && !a.devices().iter().find(|d| d.id == b.id).unwrap().files);
        assert!(a.allow_terminal(&b.id, Allowed::Ask).is_err() && a.allow_passkey(&b.id, true).is_err());
        assert!(a.allow_terminal(&b.id, Allowed::Off).is_ok() && a.allow_passkey(&b.id, false).is_ok());
        // It still gets in, with the password.
        assert!(b.login(&a, PW, Instant::now()).await.is_ok());
        // A program before this does not know it.
        #[derive(Deserialize)]
        struct Before {
            devices: Vec<serde_json::Value>,
        }
        let text = std::fs::read_to_string(&file).unwrap();
        let before: Before = serde_json::from_str(&text).unwrap();
        assert_eq!(before.devices.iter().map(|d| d["id"].as_str().unwrap()).collect::<Vec<_>>(), [c.id.as_str()]);
        assert!(!text.contains("\"view\""));
        // And this one, after a start.
        drop(a);
        let a = Access::open(Some(file.clone()), "ab".repeat(32)).unwrap();
        assert!(a.only_looks(&b.id) && !a.only_looks(&c.id) && a.devices().len() == 2);
        // In both lists, whoever put it there: it may only look.
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        let mut twice = v["watchers"][0].clone();
        twice["terminal"] = "always".into();
        v["devices"].as_array_mut().unwrap().push(twice.clone());
        v["watchers"][0] = twice;
        std::fs::write(&file, v.to_string()).unwrap();
        let a = Access::open(Some(file.clone()), "ab".repeat(32)).unwrap();
        assert!(a.only_looks(&b.id) && a.devices().len() == 2 && a.terminal_allowed(&b.id) == Allowed::Off);
        // Paired as such, from the beginning.
        let now = Instant::now();
        let code = a.open_pairing(now).unwrap();
        let d = Browser::new();
        let (request, check) = a.pair(&code, PW, "Chrome", &d.public(), ip(), now).await.unwrap();
        a.answer_as(&check, true, true, now).unwrap();
        let PairStatus::Accepted { device, .. } = a.pair_status(&request, now) else { panic!() };
        assert!(a.only_looks(&device));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn files_are_allowed_for_a_device_at_a_time() {
        let dir = std::env::temp_dir().join(format!("pholink-files-{}", crate::pairing::to_hex(&random::<6>())));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("web_access.json");
        let a = Access::open(Some(file.clone()), "ab".repeat(32)).unwrap();
        a.set_password(PW).unwrap();
        let (b, c) = (paired(&a).await, paired(&a).await);
        assert!(!a.files_allowed(&b.id) && !a.files_allowed("nobody") && a.allow_files("nobody", true).is_err());
        a.allow_files(&b.id, true).unwrap();
        assert!(a.files_allowed(&b.id) && !a.files_allowed(&c.id));
        assert!(Access::open(Some(file.clone()), "ab".repeat(32)).unwrap().files_allowed(&b.id));
        // More does not hold when it cannot be written; less does, and is written later.
        let away = dir.with_extension("away");
        std::fs::rename(&dir, &away).unwrap();
        assert!(a.allow_files(&c.id, true).is_err() && !a.files_allowed(&c.id));
        assert!(a.allow_files(&b.id, false).is_err() && !a.files_allowed(&b.id));
        std::fs::rename(&away, &dir).unwrap();
        a.save_again();
        assert!(!Access::open(Some(file.clone()), "ab".repeat(32)).unwrap().files_allowed(&b.id));
        // Who may only look sends nothing, also if the file says so.
        a.allow_files(&b.id, true).unwrap();
        a.look_only(&b.id).unwrap();
        assert!(!a.files_allowed(&b.id) && a.allow_files(&b.id, true).is_err() && a.allow_files(&b.id, false).is_ok());
        let mut v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(v["watchers"][0]["files"], false);
        v["watchers"][0]["files"] = true.into();
        std::fs::write(&file, v.to_string()).unwrap();
        let a = Access::open(Some(file), "ab".repeat(32)).unwrap();
        assert!(!a.files_allowed(&b.id) && !a.devices().iter().any(|d| d.files));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Less holds also when it cannot be written, and is written later.
    #[tokio::test]
    async fn only_looking_holds_also_when_it_cannot_be_written() {
        let dir = std::env::temp_dir().join(format!("pholink-view-{}", crate::pairing::to_hex(&random::<6>())));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("web_access.json");
        let a = Access::open(Some(file.clone()), "ab".repeat(32)).unwrap();
        a.set_password(PW).unwrap();
        let b = paired(&a).await;
        std::fs::rename(&dir, dir.with_extension("away")).unwrap();
        assert!(a.look_only(&b.id).is_err());
        assert!(a.only_looks(&b.id));
        assert!(a.look_only(&b.id).is_err(), "not said to be done while it is not");
        std::fs::rename(dir.with_extension("away"), &dir).unwrap();
        a.save_again();
        assert!(Access::open(Some(file), "ab".repeat(32)).unwrap().only_looks(&b.id));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn what_happens_is_in_the_log() {
        let dir = std::env::temp_dir().join(format!("pholink-access-{}", crate::pairing::to_hex(&random::<6>())));
        std::fs::create_dir(&dir).unwrap();
        let a = Access::open(Some(dir.join("web_access.json")), "ab".repeat(32)).unwrap();
        a.set_password(PW).unwrap();
        let b = paired(&a).await;
        b.login(&a, PW, Instant::now()).await.unwrap();
        for _ in 0..3 {
            assert!(b.login(&a, "not-the-password-9", Instant::now()).await.is_err());
        }
        assert!(Browser::new().login(&a, PW, Instant::now()).await.is_err());
        a.allow_terminal(&b.id, Allowed::Ask).unwrap();
        a.allow_passkey(&b.id, true).unwrap();
        a.revoke(&b.id).unwrap();
        a.log.written();
        let all: Vec<_> = a.log.read(50).into_iter().rev().collect();
        let whats: Vec<_> = all.iter().map(|e| format!("{} {}", e.what, e.detail)).collect();
        let mut sorted = whats.clone();
        sorted.sort();
        assert_eq!(sorted, ["allowed passkey on", "allowed terminal ask", "paired ", "password ", "removed ", "signed_in ", "stranger ", "wrong "]);
        assert!(all.iter().filter(|e| ["paired", "signed_in", "wrong"].contains(&e.what.as_str())).all(|e| e.device == b.id && e.name == "Chrome" && e.address == ip().to_string()));
        let text: String = std::fs::read_dir(&dir).unwrap().filter_map(|f| f.ok()).filter(|f| f.file_name().to_string_lossy().ends_with(".jsonl")).map(|f| std::fs::read_to_string(f.path()).unwrap()).collect();
        assert!(text.lines().count() == 8);
        assert!(!text.contains(PW) && !text.contains("not-the-password") && !text.contains(&b.public()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn a_paired_device_with_the_password_gets_in() {
        let a = access();
        let b = paired(&a).await;
        let now = Instant::now();
        let token = b.login(&a, PW, now).await.unwrap();
        assert_eq!(a.session(&token, now).unwrap().id, b.id);
        assert!(a.session("x", now).is_none());
        a.logout(&token);
        assert!(a.session(&token, now).is_none());
    }

    #[tokio::test]
    async fn a_token_is_worth_nothing_without_the_key_it_was_given_to() {
        let a = access();
        let (b, other) = (paired(&a).await, paired(&a).await);
        let (now, unix) = (Instant::now(), unix_now());
        let token = b.login(&a, PW, now).await.unwrap();
        let try_it = |by: &Browser, nonce: &str, token: &str, origin: &str, said: &str| a.resume(token, nonce, &by.sign_resume(origin, &a.cert, nonce, said), ORIGIN, unix, now);
        let n = || a.nonce(unix);
        assert_eq!(a.resume(&token, &n(), "", ORIGIN, unix, now), Err(Denied));
        assert_eq!(try_it(&other, &n(), &token, ORIGIN, &token), Err(Denied), "another paired device");
        let thief = Browser { id: b.id.clone(), ..Browser::new() };
        assert_eq!(try_it(&thief, &n(), &token, ORIGIN, &token), Err(Denied));
        assert_eq!(try_it(&b, &n(), &token, "https://evil.example", &token), Err(Denied), "signed at another page");
        assert_eq!(try_it(&b, &n(), &token, ORIGIN, "another token"), Err(Denied), "signed for another session");
        assert_eq!(try_it(&b, &a.nonce(unix - NONCE_SECS), &token, ORIGIN, &token), Err(Denied), "an old one");
        // What was signed to sign in opens no session, and the other way round.
        let nonce = n();
        assert_eq!(a.resume(&token, &nonce, &b.sign(ORIGIN, &a.cert, &nonce), ORIGIN, unix, now), Err(Denied));
        let nonce = n();
        assert_eq!(try_it(&b, &nonce, &token, ORIGIN, &token).unwrap().id, b.id);
        assert_eq!(try_it(&b, &nonce, &token, ORIGIN, &token), Err(Denied), "once");
        assert_eq!(try_it(&b, &nonce.to_uppercase(), &token, ORIGIN, &token), Err(Denied));
        let _ = a.sign_out(&b.id);
        assert_eq!(try_it(&b, &n(), &token, ORIGIN, &token), Err(Denied));
    }

    #[tokio::test]
    async fn a_passkey_stands_in_for_the_password_for_thirty_days() {
        use super::super::passkey::{challenge, tests::{Phone, ORIGIN as PAGE}, Assertion, Key, LASTS};
        let a = access();
        let (b, other) = (paired(&a).await, paired(&a).await);
        let phone = Phone::new();
        let t = unix_now();
        let a = &a;
        async fn try_it(a: &Access, b: &Browser, unix: u64, password: &str, passkey: Option<&Assertion>, remember: Option<&Key>, nonce: &str) -> Result<String, Denied> {
            let signature = b.sign(PAGE, &a.cert, nonce);
            a.login(Login { device: &b.id, nonce, signature: &signature, password, passkey, remember, ..Default::default() }, PAGE, ip(), unix, Instant::now()).await
        }
        let by_key = |by: &'static str, unix: u64| {
            let (b, phone) = (if by == "b" { &b } else { &other }, &phone);
            async move {
                let nonce = a.nonce(unix);
                let answer = phone.answers(&challenge(&passkey_message(PAGE, &a.cert, &b.id, &nonce, &b.bind)));
                try_it(a, b, unix, "", Some(&answer), None, &nonce).await
            }
        };
        let with_password = |password: &'static str, unix: u64| {
            let (b, phone) = (&b, &phone);
            async move { try_it(a, b, unix, password, None, Some(&phone.key()), &a.nonce(unix)).await }
        };
        assert_eq!(by_key("b", t).await, Err(Denied));
        // Not allowed here: the password gets in, and nothing is remembered.
        assert!(with_password(PW, t).await.is_ok());
        assert_eq!((a.passkey(&b.id, t), by_key("b", t).await), ("off", Err(Denied)));
        a.allow_passkey(&b.id, true).unwrap();
        assert_eq!((a.passkey(&b.id, t), by_key("b", t).await), ("allowed", Err(Denied)));
        assert!(with_password("not-the-password", t).await.is_err());
        assert_eq!(a.passkey(&b.id, t), "allowed", "a wrong password remembers nothing");
        assert!(with_password(PW, t).await.is_ok());
        assert_eq!(a.passkey(&b.id, t), "ready");
        assert!(by_key("b", t).await.is_ok() && by_key("b", t + LASTS - 1).await.is_ok());
        // Each device for itself, also with the same passkey.
        assert_eq!((a.passkey(&other.id, t), by_key("other", t).await), ("off", Err(Denied)));
        // The passkey without the device's key, and an answer to something else.
        let thief = Browser { id: b.id.clone(), ..Browser::new() };
        let nonce = a.nonce(t);
        let answer = phone.answers(&challenge(&passkey_message(PAGE, &a.cert, &b.id, &nonce, &b.bind)));
        assert_eq!(try_it(a, &thief, t, "", Some(&answer), None, &nonce).await, Err(Denied));
        assert_eq!(try_it(a, &b, t, "", Some(&answer), None, &a.nonce(t)).await, Err(Denied));
        assert!(try_it(a, &b, t, "", Some(&answer), None, &nonce).await.is_ok());
        assert_eq!(try_it(a, &b, t, "", Some(&answer), None, &nonce).await, Err(Denied), "once");
        // Using it makes it last no longer, the password does.
        assert_eq!((a.passkey(&b.id, t + LASTS), by_key("b", t + LASTS).await), ("expired", Err(Denied)));
        assert!(with_password(PW, t + LASTS).await.is_ok() && by_key("b", t + LASTS + 5).await.is_ok());
        // Another passkey is not slipped in its place, and one wrong is a wrong try.
        let another = Phone::new();
        assert!(try_it(a, &b, t + LASTS, PW, None, Some(&another.key()), &a.nonce(t + LASTS)).await.is_ok());
        assert!(by_key("b", t + LASTS).await.is_ok());
        for _ in 0..DEVICE_TRIES {
            let nonce = a.nonce(t + LASTS);
            let answer = another.answers(&challenge(&passkey_message(PAGE, &a.cert, &b.id, &nonce, &b.bind)));
            assert_eq!(try_it(a, &b, t + LASTS, "", Some(&answer), None, &nonce).await, Err(Denied));
        }
        assert_eq!(by_key("b", t + LASTS).await, Err(Denied), "after five it waits");
        // Getting in by the passkey is no way to go on trying passwords, and
        // wrong passwords do not shut the passkey out.
        a.set_password(PW).unwrap();
        a.allow_passkey(&b.id, true).unwrap();
        assert!(with_password(PW, t).await.is_ok());
        for _ in 0..DEVICE_TRIES {
            assert_eq!(with_password("not-the-password", t).await, Err(Denied));
            assert!(by_key("b", t).await.is_ok());
        }
        assert_eq!(with_password(PW, t).await, Err(Denied), "after five it waits");
        assert!(by_key("b", t).await.is_ok());
        assert_eq!(with_password(PW, t).await, Err(Denied), "and goes on waiting");
        // What ends a session asks for the password again.
        for how in ["disconnect", "password", "logout", "off", "anew"] {
            a.set_password(PW).unwrap();
            a.allow_passkey(&b.id, false).unwrap();
            a.allow_passkey(&b.id, true).unwrap();
            let token = with_password(PW, t).await.unwrap();
            assert!(by_key("b", t).await.is_ok());
            match how {
                "disconnect" => a.sign_out(&b.id).unwrap(),
                "password" => a.set_password(PW).unwrap(),
                "logout" => a.logout(&token),
                "off" => a.allow_passkey(&b.id, false).unwrap(),
                _ => a.allow_passkey(&b.id, true).unwrap(),
            }
            assert_eq!(by_key("b", t).await, Err(Denied), "{how}");
        }
        a.revoke(&b.id).unwrap();
        assert_eq!(a.passkey(&b.id, t), "off");
        // A list of before has none.
        let old: Device = serde_json::from_str(r#"{"id":"1","name":"Chrome","public_key":"04","cert":"c","added":5}"#).unwrap();
        assert_eq!(old.remembered.state(t), "off");
    }

    fn by_direct_link(a: &Access, now: Instant) -> Browser {
        let certs = ["aa".to_string(), "bb".into()];
        let secret = a.open_direct(&certs, now).unwrap();
        let mut b = Browser::new();
        let (request, check, bind) = b.begin(a, &secret, &certs, now).unwrap();
        assert_eq!(a.pending(now).unwrap().check, check, "the same on both screens");
        a.answer(&check, true, now).unwrap();
        let PairStatus::Accepted { device, .. } = a.pair_status(&request, now) else { panic!() };
        (b.id, b.bind) = (device, bind);
        b
    }

    /// Somebody in between who knows the link: their certificate in it, or
    /// their own key, and the digits differ; nothing is told before they have
    /// said their number.
    #[tokio::test]
    async fn a_pairing_that_is_relayed_shows_other_digits() {
        let a = access();
        let now = Instant::now();
        let certs = ["aa".to_string(), "bb".into()];
        for changed in [vec!["ee".to_string(), "bb".into()], vec!["aa".into()], vec!["aa".into(), "bb".into(), "ee".into()], vec!["bb".into(), "aa".into()]] {
            let secret = a.open_direct(&certs, now).unwrap();
            let (request, check, _) = Browser::new().begin(&a, &secret, &changed, now).unwrap();
            assert_ne!(a.pending(now).unwrap().check, check, "{changed:?}");
            assert!(a.pair_begin(&secret, "x", &Browser::new().public(), ip(), now).is_err(), "once");
            assert!(a.pair_reveal(&request, &"00".repeat(32), now).is_err(), "once");
            a.close_pairing();
        }
        // The number is committed to before the browser's is heard.
        let secret = a.open_direct(&certs, now).unwrap();
        let b = Browser::new();
        let (request, told) = a.pair_begin(&secret, "x", &b.public(), ip(), now).unwrap();
        assert!(a.pending(now).is_none() && a.answer("", true, now).is_err(), "nothing to say yes to yet");
        assert_eq!(a.pair_status(&request, now), PairStatus::Refused);
        for bad in ["", "00", &"0g".repeat(32), &"AA".repeat(32), &"{theirs}".repeat(8)] {
            assert!(a.pair_reveal(&request, bad, now).is_err());
        }
        assert!(a.pair_reveal(&"00".repeat(16), &"00".repeat(32), now).is_err(), "another's request");
        let ours = a.pair_reveal(&request, &"00".repeat(32), now).unwrap();
        assert_eq!(commitment(&request, &ours), told);
        // Another number of the browser's, another picture: both count.
        let digits = |theirs: &str, ours: &str| transcript(&b.public(), &secret, &a.cert, &certs, theirs, ours);
        assert_ne!(binding(&digits(&"00".repeat(32), &ours)), binding(&digits(&"11".repeat(32), &ours)));
        assert_eq!(a.pending(now).unwrap().check, six_digits(&digits(&"00".repeat(32), &ours)));
        a.close_pairing();
        let secret = a.open_direct(&certs, now).unwrap();
        let (request, _) = a.pair_begin(&secret, "x", &b.public(), ip(), now).unwrap();
        assert!(a.pair_reveal(&request, &"00".repeat(32), now + PAIRING_ANSWER).is_err(), "late");
    }

    /// As the page works them out (bind.js), worked out by neither here.
    #[test]
    fn the_digits_the_binding_and_the_commitment_are_these() {
        let t = transcript("k", "s", "c", &["a".into(), "b".into()], "T", "O");
        assert_eq!(six_digits(&t), "067047");
        assert_eq!(binding(&t), "2b28650a3c55d6efd400bcdbd45463f192931faffdad9b862e884cf9c5dda452");
        assert_eq!(commitment("r", "O"), "a77278c7d23d79c5f2ca735a21021e8c33d3ee392c2aa23dbf09296eb64b215c");
    }

    /// What one computer is given is of no use at another, whatever that one
    /// says its certificate, the device's id and the nonce are.
    #[tokio::test]
    async fn what_is_signed_is_for_one_pairing() {
        let a = access();
        let now = Instant::now();
        let mut b = by_direct_link(&a, now);
        assert_eq!(b.bind.len(), 64);
        assert!(b.login(&a, PW, now).await.is_ok());
        let right = std::mem::replace(&mut b.bind, "00".repeat(32));
        assert_eq!(b.login(&a, PW, now).await, Err(Denied), "another pairing's");
        b.bind = String::new();
        assert_eq!(b.login(&a, PW, now).await, Err(Denied), "nor as one without");
        b.bind = right;
        let token = b.login(&a, PW, now).await.unwrap();
        let nonce = a.nonce(unix_now());
        let stripped = Browser { key: EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new()).unwrap().as_ref(), &SystemRandom::new()).unwrap(), id: b.id.clone(), bind: b.bind.clone() };
        assert!(a.resume(&token, &nonce, &stripped.sign_resume(ORIGIN, &a.cert, &nonce, &token), ORIGIN, unix_now(), now).is_err());
        assert_ne!(passkey_message("o", "c", "d", "n", "x"), passkey_message("o", "c", "d", "n", "y"));
        // So is a passkey's answer.
        use super::super::passkey::{challenge, tests::{Phone, ORIGIN as PAGE}};
        let phone = Phone::new();
        a.allow_passkey(&b.id, true).unwrap();
        let sign = |nonce: &str| b.sign(PAGE, &a.cert, nonce);
        let nonce = a.nonce(unix_now());
        a.login(Login { device: &b.id, nonce: &nonce, signature: &sign(&nonce), password: PW, remember: Some(&phone.key()), ..Default::default() }, PAGE, ip(), unix_now(), now).await.unwrap();
        for (bind, good) in [("", false), (&*"00".repeat(32), false), (&*b.bind, true)] {
            let nonce = a.nonce(unix_now());
            let answer = phone.answers(&challenge(&passkey_message(PAGE, &a.cert, &b.id, &nonce, bind)));
            let got = a.login(Login { device: &b.id, nonce: &nonce, signature: &sign(&nonce), passkey: Some(&answer), ..Default::default() }, PAGE, ip(), unix_now(), now).await;
            assert_eq!(got.is_ok(), good, "{bind}");
        }
        // One paired before goes on as it was.
        let old = paired(&a).await;
        assert!(old.bind.is_empty() && old.login(&a, PW, now).await.is_ok());
    }

    /// A token of PhoLink's own page is no cookie.
    #[tokio::test]
    async fn a_token_of_the_page_opens_the_other_door_neither() {
        let a = access();
        let b = paired(&a).await;
        let now = Instant::now();
        let nonce = a.nonce(unix_now());
        let page = super::super::direct::PAGE_ORIGIN;
        let token = a.login(Login { device: &b.id, nonce: &nonce, signature: &b.sign(page, &a.cert, &nonce), password: PW, ..Default::default() }, page, ip(), unix_now(), now).await.unwrap();
        assert!(a.peek(&token, now).is_some() && a.served(&token, now).is_none());
        let token = b.login(&a, PW, now).await.unwrap();
        assert!(a.served(&token, now).is_some());
    }

    #[tokio::test]
    async fn a_device_signs_itself_out_also_when_its_session_is_over() {
        let a = access();
        let b = paired(&a).await;
        let now = Instant::now();
        a.allow_passkey(&b.id, true).unwrap();
        let key = super::super::passkey::tests::Phone::new().key();
        let nonce = a.nonce(unix_now());
        let token = a.login(Login { device: &b.id, nonce: &nonce, signature: &b.sign(ORIGIN, &a.cert, &nonce), password: PW, remember: Some(&key), ..Default::default() }, ORIGIN, ip(), unix_now(), now).await.unwrap();
        assert!(a.peek(&token, now + SESSION_MAX).is_none());
        let nonce = a.nonce(unix_now());
        let out = |by: &Browser, nonce: &str| a.sign_out_signed(&b.id, nonce, &by.sign_logout(ORIGIN, &a.cert, nonce), ORIGIN, unix_now());
        assert!(out(&Browser { id: b.id.clone(), ..Browser::new() }, &nonce).is_err());
        assert!(a.sign_out_signed(&b.id, &nonce, &b.sign(ORIGIN, &a.cert, &nonce), ORIGIN, unix_now()).is_err(), "signed for something else");
        assert_eq!(a.passkey(&b.id, unix_now()), "ready");
        assert!(out(&b, &nonce).is_ok() && out(&b, &nonce).is_err(), "once");
        assert_eq!(a.passkey(&b.id, unix_now()), "expired");
    }

    /// Signed out while its password is looked at: it stays out.
    #[tokio::test]
    async fn signing_out_ends_a_sign_in_under_way() {
        let a = std::sync::Arc::new(access());
        let b = paired(&a).await;
        a.allow_passkey(&b.id, true).unwrap();
        let key = super::super::passkey::tests::Phone::new().key();
        // (Nobody's password is looked at until these are given back.)
        let busy = a.hashing.acquire_many(2).await.unwrap();
        let nonce = a.nonce(unix_now());
        let signature = b.sign(ORIGIN, &a.cert, &nonce);
        let login = a.login(Login { device: &b.id, nonce: &nonce, signature: &signature, password: PW, remember: Some(&key), ..Default::default() }, ORIGIN, ip(), unix_now(), Instant::now());
        tokio::pin!(login);
        assert!(futures_util::poll!(&mut login).is_pending());
        a.sign_out(&b.id).unwrap();
        drop(busy);
        assert_eq!(login.await, Err(Denied));
        assert_eq!(a.passkey(&b.id, unix_now()), "allowed");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn what_was_taken_back_stays_so_after_a_restart() {
        use super::super::passkey::{tests::Phone, Remembered, LASTS};
        let dir = std::env::temp_dir().join(format!("pholink-back-{}", hex(&random::<8>())));
        let (here, gone) = (dir.join("here"), dir.join("gone"));
        std::fs::create_dir_all(&here).unwrap();
        let file = here.join("devices.json");
        let a = Access::open(Some(file.clone()), "ab".repeat(32)).unwrap();
        a.set_password(PW).unwrap();
        let b = paired(&a).await;
        let fresh = || Remembered { allowed: true, key: Some(Phone::new().key()), until: unix_now() + LASTS };
        let remember = || { let mut s = a.lock(); s.stored.devices[0].remembered = fresh(); a.save(&s.stored).unwrap(); };
        let restarted = || Access::open(Some(file.clone()), "ab".repeat(32)).unwrap().passkey(&b.id, unix_now());
        remember();
        assert_eq!(restarted(), "ready");
        // The folder is away: nothing can be written.
        std::fs::rename(&here, &gone).unwrap();
        std::fs::write(&here, "").unwrap();
        assert!(a.sign_out(&b.id).is_err(), "and that is said");
        assert_eq!(a.passkey(&b.id, unix_now()), "expired", "at once all the same");
        assert!(a.set_password("another-long-password").is_err());
        std::fs::remove_file(&here).unwrap();
        std::fs::rename(&gone, &here).unwrap();
        assert_eq!(restarted(), "ready", "not written yet");
        a.save_again();
        assert_eq!(restarted(), "expired");
        // So do a permission taken back, and a device removed.
        let away = |on: bool| if on { std::fs::rename(&here, &gone).unwrap(); std::fs::write(&here, "").unwrap() } else { std::fs::remove_file(&here).unwrap(); std::fs::rename(&gone, &here).unwrap() };
        let read = || Access::open(Some(file.clone()), "ab".repeat(32)).unwrap();
        a.allow_terminal(&b.id, Allowed::Always).unwrap();
        away(true);
        assert!(a.allow_terminal(&b.id, Allowed::Off).is_err());
        away(false);
        a.save_again();
        assert_eq!(read().terminal_allowed(&b.id), Allowed::Off);
        remember();
        away(true);
        assert!(a.allow_passkey(&b.id, false).is_err());
        away(false);
        a.save_again();
        assert_eq!(restarted(), "off");
        let other = paired(&a).await;
        away(true);
        assert!(a.allow_terminal(&other.id, Allowed::Always).is_err() && a.terminal_allowed(&other.id) == Allowed::Off, "more is not given");
        assert!(a.revoke(&other.id).is_err());
        away(false);
        a.save_again();
        assert_eq!(read().devices().len(), 1);
        // The password and what it ends: in one write.
        remember();
        a.set_password("another-long-password").unwrap();
        assert_eq!(restarted(), "expired");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn where_a_device_connects_from_is_kept() {
        let a = access();
        let b = paired(&a).await;
        let at = || a.devices()[0].clone();
        assert_eq!(at().address, "192.168.1.20", "where it was paired from");
        b.login(&a, PW, Instant::now()).await.unwrap();
        let t = unix_now() + 100;
        // As the same address, however it is written.
        a.seen(&b.id, "::ffff:100.64.0.9".parse().unwrap(), t);
        assert_eq!((at().address.as_str(), at().last_used), ("100.64.0.9", t));
        a.seen("another", ip(), t + 1);
        assert_eq!(at().address, "100.64.0.9");
        // Not written each time, however it moves about.
        let mut d = at();
        let writes = (0..60).filter(|n| d.seen(IpAddr::from([10, 0, 0, *n]), t + 1000 + u64::from(*n))).count();
        assert_eq!(writes, 1);
        assert_eq!(d.address, "10.0.0.59");
        // A list of before has none.
        let old: Device = serde_json::from_str(r#"{"id":"1","name":"Chrome","public_key":"04","cert":"c","added":5}"#).unwrap();
        assert_eq!(old.address, "");
    }

    #[tokio::test]
    async fn the_password_alone_or_the_device_alone_is_not_enough() {
        let a = access();
        let b = paired(&a).await;
        let now = Instant::now();
        assert_eq!(b.login(&a, "not-the-password", now).await, Err(Denied));
        // The right password, the right device id, another key.
        let mut thief = Browser::new();
        thief.id = b.id.clone();
        assert_eq!(thief.login(&a, PW, now).await, Err(Denied));
        let unknown = Browser { id: "00".repeat(16), ..Browser::new() };
        assert_eq!(unknown.login(&a, PW, now).await, Err(Denied));
        assert!(b.login(&a, PW, now).await.is_ok());
    }

    #[tokio::test]
    async fn nothing_pairs_unless_it_was_opened_here() {
        let a = access();
        let b = Browser::new();
        let now = Instant::now();
        assert_eq!(a.pair("AAAA-AAAA", PW, "x", &b.public(), ip(), now).await, Err(Denied));
        let code = a.open_pairing(now).unwrap();
        assert_eq!(code.len(), 9);
        // Too late.
        assert_eq!(a.pair(&code, PW, "x", &b.public(), ip(), now + PAIRING_OPEN).await, Err(Denied));
        assert!(!a.pairing_open(now));
        // Right code, wrong password; a key that is none.
        let code = a.open_pairing(now).unwrap();
        assert_eq!(a.pair(&code, "wrong-password", "x", &b.public(), ip(), now).await, Err(Denied));
        for bad in ["", "04", "zz", &"05".repeat(65), &format!("{}é", "04".repeat(64))] {
            assert_eq!(a.pair(&code, PW, "x", bad, ip(), now).await, Err(Denied));
        }
        assert!(a.devices().is_empty());
        // Typed in lower case without the dash: the same code.
        assert!(a.pair(&code.to_lowercase().replace('-', " "), PW, "x", &b.public(), ip(), now).await.is_ok());
    }

    #[tokio::test]
    async fn pairing_needs_a_password_to_be_set() {
        let a = Access::open(None, "c".into()).unwrap();
        assert!(a.open_pairing(Instant::now()).is_err());
        assert!(a.set_password("elevenchars").is_err());
        assert!(a.set_password(&"x".repeat(257)).is_err());
    }

    #[tokio::test]
    async fn wrong_codes_lock_their_address_and_not_the_person_who_pairs() {
        let a = access();
        let now = Instant::now();
        let code = a.open_pairing(now).unwrap();
        let stranger = IpAddr::from([192, 168, 2, 9]);
        for _ in 0..1000 {
            assert!(a.pair("2222-2222", PW, "x", &Browser::new().public(), stranger, now).await.is_err());
        }
        assert!(a.pair(&code, PW, "x", &Browser::new().public(), stranger, now).await.is_err(), "locked, also with the code");
        assert!(a.pairing_open(now), "a stranger does not close it");
        assert!(a.pair(&code, PW, "x", &Browser::new().public(), ip(), now).await.is_ok());
    }

    #[tokio::test]
    async fn a_code_pairs_one_device() {
        let a = access();
        let now = Instant::now();
        let code = a.open_pairing(now).unwrap();
        let (one, two) = (Browser::new(), Browser::new());
        let (p1, p2) = (one.public(), two.public());
        let (r1, r2) = tokio::join!(a.pair(&code, PW, "1", &p1, ip(), now), a.pair(&code, PW, "2", &p2, ip(), now));
        assert_eq!(r1.is_ok() as u8 + r2.is_ok() as u8, 1);
        let check = a.pending(now).unwrap().check;
        a.answer(&check, true, now).unwrap();
        assert_eq!(a.devices().len(), 1);
        assert!(a.pair(&code, PW, "3", &Browser::new().public(), ip(), now).await.is_err());
        assert!(a.answer(&check, true, now).is_err());
    }

    #[tokio::test]
    async fn the_person_here_decides_and_in_time() {
        let a = access();
        let now = Instant::now();
        let b = Browser::new();
        let code = a.open_pairing(now).unwrap();
        let (request, check) = a.pair(&code, PW, "x", &b.public(), ip(), now).await.unwrap();
        assert!(a.answer("not it", true, now).is_err());
        assert!(a.answer(&check, true, now + PAIRING_ANSWER).is_err());
        assert_eq!(a.pair_status(&request, now + PAIRING_ANSWER), PairStatus::Refused);
        assert_eq!(a.pair_status("other", now), PairStatus::Refused);
        a.answer(&check, false, now).unwrap();
        assert_eq!(a.pair_status(&request, now), PairStatus::Refused);
        assert!(a.devices().is_empty());
        // Pairing opened anew takes the place of one that waits.
        let code = a.open_pairing(now).unwrap();
        let (_, check) = a.pair(&code, PW, "x", &b.public(), ip(), now).await.unwrap();
        a.open_pairing(now).unwrap();
        assert!(a.answer(&check, true, now).is_err());
    }

    #[tokio::test]
    async fn a_nonce_is_ours_fresh_and_used_once() {
        let a = access();
        let b = paired(&a).await;
        let now = Instant::now();
        let unix = unix_now();
        let nonce = a.nonce(unix);
        let sign = |n: &str| b.sign(ORIGIN, &a.cert, n);
        let try_it = |n: String, at: u64| {
            let signature = sign(&n);
            let (a, id) = (&a, b.id.clone());
            async move { a.login(Login { device: &id, nonce: &n, signature: &signature, password: PW, ticket: None, ..Default::default() }, ORIGIN, ip(), at, now).await }
        };
        assert!(try_it(nonce.clone(), unix + NONCE_SECS).await.is_err(), "expired");
        assert!(try_it(nonce.clone(), unix - 1).await.is_err(), "from the future");
        assert!(try_it("00".repeat(40), unix).await.is_err(), "made up");
        let forged = format!("{}{}", hex(&unix.to_be_bytes()), "00".repeat(32));
        assert!(try_it(forged, unix).await.is_err(), "fresh, but not made here");
        let (x, y) = tokio::join!(try_it(nonce.clone(), unix), try_it(nonce.clone(), unix));
        assert_eq!(x.is_ok() as u8 + y.is_ok() as u8, 1, "one of two at once");
        assert!(try_it(nonce.to_uppercase(), unix).await.is_err(), "the same in other letters");
    }

    #[tokio::test]
    async fn a_signature_is_for_this_origin_and_certificate() {
        let a = access();
        let b = paired(&a).await;
        let now = Instant::now();
        for (origin, cert) in [("https://evil.example", a.cert.clone()), (ORIGIN, "cd".repeat(32))] {
            let nonce = a.nonce(unix_now());
            let signature = b.sign(origin, &cert, &nonce);
            assert!(a.login(Login { device: &b.id, nonce: &nonce, signature: &signature, password: PW, ticket: None, ..Default::default() }, ORIGIN, ip(), unix_now(), now).await.is_err());
        }
    }

    #[tokio::test]
    async fn strangers_do_not_lock_a_paired_device_out() {
        let a = access();
        let b = paired(&a).await;
        let now = Instant::now();
        for _ in 0..100 {
            let mut thief = Browser::new();
            thief.id = b.id.clone();
            assert!(thief.login(&a, "guess-a-password", now).await.is_err());
        }
        // Even from the same address.
        assert!(b.login(&a, PW, now).await.is_ok());
    }

    #[tokio::test]
    async fn a_new_password_lets_a_locked_device_try_again() {
        let a = access();
        let b = paired(&a).await;
        let now = Instant::now();
        for _ in 0..DEVICE_TRIES {
            assert!(b.login(&a, "wrong-password", now).await.is_err());
        }
        assert!(b.login(&a, PW, now).await.is_err(), "locked");
        a.set_password("another-long-password").unwrap();
        assert!(b.login(&a, PW, now).await.is_err(), "the old one");
        assert!(b.login(&a, "another-long-password", now).await.is_ok());
    }

    #[test]
    fn a_neighbour_does_not_lock_the_network_out() {
        let a = access();
        let now = Instant::now();
        for (bad, good) in [("fd00:1:2:3::1", "fd00:1:2:3::2"), ("fe80::1", "fe80::2"), ("192.168.1.66", "192.168.1.5")] {
            let secret = a.open_direct(&["aa".into()], now).unwrap();
            let (bad, good): (IpAddr, IpAddr) = (bad.parse().unwrap(), good.parse().unwrap());
            for _ in 0..20 {
                assert!(a.pair_begin(&"00".repeat(16), "x", &Browser::new().public(), bad, now).is_err());
            }
            assert!(Access::address_locked(&a.lock(), bad, now));
            assert!(a.pair_begin(&secret, "x", &Browser::new().public(), good, now).is_ok(), "{good}");
        }
    }

    /// One machine has as many IPv6 addresses as it likes: it does not use up
    /// the code of the person who pairs, and there still is an end.
    #[tokio::test]
    async fn codes_tried_from_many_addresses() {
        let a = access();
        let now = Instant::now();
        let code = a.open_pairing(now).unwrap();
        for n in 0..5000u32 {
            let ip = IpAddr::from([0xfd00, 0, 0, 0, 0, 0, (n >> 16) as u16, n as u16]);
            assert!(a.pair("AAAA-AAAA", PW, "x", &Browser::new().public(), ip, now).await.is_err());
        }
        assert!(a.pair(&code, PW, "x", &Browser::new().public(), ip(), now).await.is_ok());
        a.open_pairing(now).unwrap();
        if let Pairing::Open { tries, .. } = &mut a.lock().pairing {
            *tries = PAIRING_TRIES - 1;
        }
        assert!(a.pair("AAAA-AAAA", PW, "x", &Browser::new().public(), "fd01::1".parse().unwrap(), now).await.is_err());
        assert!(!a.pairing_open(now));
    }

    #[test]
    fn a_full_table_still_counts() {
        let a = access();
        let start = Instant::now();
        let mut state = a.lock();
        for n in 0..MAX_ADDRESSES as u32 {
            Access::address_failed(&mut state, IpAddr::from(std::net::Ipv4Addr::from(0x0a00_0000 + n)), start);
        }
        let (late, now) = ("192.168.1.66".parse().unwrap(), start + Duration::from_secs(1));
        for _ in 0..ADDRESS_TRIES {
            Access::address_failed(&mut state, late, now);
        }
        assert!(Access::address_locked(&state, late, now));
        assert!(state.addresses.len() <= MAX_ADDRESSES);
    }

    #[tokio::test]
    async fn wrong_passwords_sent_at_once_all_count() {
        let a = access();
        let b = paired(&a).await;
        let now = Instant::now();
        let tries = (0..20).map(|_| b.login(&a, "wrong-password", now));
        assert!(futures_util::future::join_all(tries).await.iter().all(|r| r.is_err()));
        assert_eq!(a.lock().device_failures[&b.id].0, DEVICE_TRIES);
        assert!(b.login(&a, PW, now).await.is_err(), "locked");
        // Longer each time.
        let later = now + DEVICE_LOCK;
        for _ in 0..DEVICE_TRIES {
            assert!(b.login(&a, "wrong-password", later).await.is_err());
        }
        assert!(b.login(&a, PW, later + DEVICE_LOCK).await.is_err());
        assert!(b.login(&a, PW, later + DEVICE_LOCK * 2).await.is_ok());
        // In again, it starts from nothing.
        assert!(b.login(&a, "wrong-password", later + DEVICE_LOCK * 2).await.is_err());
        assert!(b.login(&a, PW, later + DEVICE_LOCK * 2).await.is_ok());
    }

    #[tokio::test]
    async fn sessions_end_by_themselves_by_revoking_and_by_a_new_password() {
        let a = access();
        let b = paired(&a).await;
        let now = Instant::now();
        let token = b.login(&a, PW, now).await.unwrap();
        assert!(a.session(&token, now + SESSION_IDLE).is_none(), "idle");
        let token = b.login(&a, PW, now).await.unwrap();
        let mut at = now;
        while at + SESSION_IDLE / 2 < now + SESSION_MAX {
            at += SESSION_IDLE / 2;
            assert!(a.session(&token, at).is_some(), "used");
        }
        assert!(a.session(&token, now + SESSION_MAX).is_none(), "12 hours");

        let mut ended = a.ended();
        ended.borrow_and_update();
        let token = b.login(&a, PW, now).await.unwrap();
        a.set_password("another-long-one").unwrap();
        assert!(ended.has_changed().unwrap() && a.session(&token, now).is_none());
        assert!(b.login(&a, PW, now).await.is_err());
        let token = b.login(&a, "another-long-one", now).await.unwrap();
        ended.borrow_and_update();
        a.revoke(&b.id).unwrap();
        assert!(ended.has_changed().unwrap() && a.session(&token, now).is_none());
        assert!(b.login(&a, "another-long-one", now).await.is_err());
        assert!(a.revoke(&b.id).is_err());
    }

    #[tokio::test]
    async fn what_is_kept_survives_a_start_and_a_broken_file_does_not_reset_it() {
        let dir = std::env::temp_dir().join(format!("pholink-access-{}", hex(&random::<8>())));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("access.json");
        let cert = "ab".repeat(32);
        let a = Access::open(Some(file.clone()), cert.clone()).unwrap();
        a.set_password(PW).unwrap();
        let b = paired(&a).await;
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains(PW) && text.contains("$argon2id$"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let again = Access::open(Some(file.clone()), cert).unwrap();
        assert!(b.login(&again, PW, Instant::now()).await.is_ok());
        // Another certificate: paired again, not let in.
        let other = Access::open(Some(file.clone()), "cd".repeat(32)).unwrap();
        assert!(b.login(&other, PW, Instant::now()).await.is_err());
        std::fs::write(&file, "{").unwrap();
        assert!(Access::open(Some(file.clone()), String::new()).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn signing_out_here_ends_that_devices_sessions_only() {
        let a = access();
        let (b, c) = (paired(&a).await, paired(&a).await);
        let now = Instant::now();
        let (tb, tc) = (b.login(&a, PW, now).await.unwrap(), c.login(&a, PW, now).await.unwrap());
        let _ = a.sign_out(&b.id);
        assert!(a.session(&tb, now).is_none() && a.session(&tc, now).is_some());
        assert!(b.login(&a, PW, now).await.is_ok(), "still paired");
    }

    #[tokio::test]
    async fn looking_at_a_session_does_not_keep_it() {
        let a = access();
        let b = paired(&a).await;
        let now = Instant::now();
        let token = b.login(&a, PW, now).await.unwrap();
        assert!(a.peek(&token, now + SESSION_IDLE / 2).is_some());
        assert!(a.peek(&token, now + SESSION_IDLE).is_none());
    }

    #[tokio::test]
    async fn a_code_cannot_be_used_after_pairing_was_closed_here_or_tried_too_often() {
        let a = access();
        let now = Instant::now();
        let code = a.open_pairing(now).unwrap();
        a.close_pairing();
        assert!(a.pair(&code, PW, "x", &Browser::new().public(), ip(), now).await.is_err());
        // The right code with wrong passwords: so many, from any address.
        let code = a.open_pairing(now).unwrap();
        for i in 0..PAIRING_PASSWORDS as u8 {
            assert!(a.pair(&code, "wrong-password", "x", &Browser::new().public(), IpAddr::from([10, 0, 0, i]), now).await.is_err());
        }
        assert!(!a.pairing_open(now));
        assert!(a.pair(&code, PW, "x", &Browser::new().public(), ip(), now).await.is_err());
    }

    /// Sent all at once, with the right code: five passwords are looked at,
    /// whatever comes after them, also the right one.
    #[tokio::test]
    async fn passwords_tried_at_once_while_pairing_all_count() {
        let a = access();
        let now = Instant::now();
        let code = a.open_pairing(now).unwrap();
        let browsers: Vec<String> = (0..20).map(|_| Browser::new().public()).collect();
        let tries = browsers.iter().enumerate().map(|(i, key)| {
            let password = if i == 10 { PW } else { "wrong-password" };
            a.pair(&code, password, "x", key, IpAddr::from([10, 0, 1, i as u8]), now)
        });
        assert!(futures_util::future::join_all(tries).await.iter().all(|r| r.is_err()));
        assert!(!a.pairing_open(now));
    }

    const LAN: &str = "192.168.1.5";
    const VPN: &str = "100.96.0.5";

    fn link(a: &Access, now: Instant) -> (String, String) {
        let l = a.open_link(&[LAN.parse().unwrap(), VPN.parse().unwrap()], true, now).unwrap();
        (l[0].1.clone(), l[1].1.clone())
    }

    fn by_link(a: &Access, secret: &str, b: &Browser, to: &str, vpn: bool, now: Instant) -> Result<(String, String), Denied> {
        a.pair_link(secret, "Chrome", &b.public(), ip(), to.parse().unwrap(), vpn, now)
    }

    #[tokio::test]
    async fn a_link_pairs_one_device_and_on_a_lan_the_password_is_still_asked() {
        let a = access();
        let now = Instant::now();
        let (lan, _) = link(&a, now);
        assert_eq!(lan.len(), 32);
        let mut b = Browser::new();
        let (request, check) = by_link(&a, &lan, &b, LAN, false, now).unwrap();
        assert!(by_link(&a, &lan, &Browser::new(), LAN, false, now).is_err(), "once");
        assert!(a.devices().is_empty(), "not before the person here says so");
        a.answer(&check, true, now).unwrap();
        let PairStatus::Accepted { device, ticket: false, .. } = a.pair_status(&request, now) else { panic!() };
        b.id = device;
        assert!(with_ticket(&a, &b, &request, now).await.is_err(), "no way in without the password");
        assert!(b.login(&a, PW, now).await.is_ok());
    }

    /// Somebody in between would take the secret and then step aside, so that
    /// the certificate looked at afterwards is the right one: without the
    /// fingerprint first, a link is worth nothing but over the VPN.
    #[tokio::test]
    async fn without_the_fingerprint_first_a_link_is_for_the_vpn_only() {
        let a = access();
        let now = Instant::now();
        let open = || {
            let l = a.open_link(&[LAN.parse().unwrap(), VPN.parse().unwrap()], false, now).unwrap();
            (l[0].1.clone(), l[1].1.clone())
        };
        let (lan, vpn) = open();
        assert!(by_link(&a, &lan, &Browser::new(), LAN, false, now).is_err());
        assert!(by_link(&a, &vpn, &Browser::new(), VPN, false, now).is_err(), "to the VPN's address, not over it");
        let (_, check) = by_link(&a, &vpn, &Browser::new(), VPN, true, now).unwrap();
        a.answer(&check, true, now).unwrap();
        assert_eq!(a.devices().len(), 1);
    }

    #[tokio::test]
    async fn a_link_is_for_its_address() {
        let a = access();
        let now = Instant::now();
        let (lan, vpn) = link(&a, now);
        assert_ne!(lan, vpn);
        assert!(by_link(&a, &lan, &Browser::new(), VPN, true, now).is_err());
        assert!(by_link(&a, &vpn, &Browser::new(), LAN, false, now).is_err());
        let (request, check) = by_link(&a, &vpn, &Browser::new(), VPN, true, now).unwrap();
        a.answer(&check, false, now).unwrap();
        assert_eq!(a.pair_status(&request, now), PairStatus::Refused);
        assert!(a.devices().is_empty() && a.lock().ticket.is_none());
    }

    #[tokio::test]
    async fn a_link_ends() {
        let a = access();
        let now = Instant::now();
        let b = Browser::new();
        let (lan, _) = link(&a, now);
        assert!(by_link(&a, &lan, &b, LAN, false, now + LINK_OPEN).is_err(), "late");
        let (newer, _) = link(&a, now);
        assert!(by_link(&a, &lan, &b, LAN, false, now).is_err(), "replaced");
        a.close_pairing();
        assert!(by_link(&a, &newer, &b, LAN, false, now).is_err(), "closed");
        let (lan, _) = link(&a, now);
        a.set_password("another-long-one").unwrap();
        assert!(by_link(&a, &lan, &b, LAN, false, now).is_err(), "password changed");
        let (lan, _) = link(&a, now);
        a.open_pairing(now).unwrap();
        assert!(by_link(&a, &lan, &b, LAN, false, now).is_err(), "a code instead");
        let (lan, _) = link(&a, now);
        let (_, check) = by_link(&a, &lan, &b, LAN, false, now).unwrap();
        assert!(a.answer(&check, true, now + PAIRING_ANSWER).is_err(), "answered too late");
        assert!(Access::open(None, String::new()).unwrap().open_link(&[], true, now).is_err(), "no password yet");
    }

    #[tokio::test]
    async fn a_link_opens_no_other_way_in() {
        let a = access();
        let now = Instant::now();
        let (lan, _) = link(&a, now);
        assert!(!a.pairing_open(now), "strangers are not told");
        for code in ["", &lan, "00000000"] {
            assert!(a.pair(code, PW, "x", &Browser::new().public(), ip(), now).await.is_err());
        }
        // Wrong ones lock their address, and close nothing.
        let stranger = IpAddr::from([192, 168, 9, 9]);
        for _ in 0..1000 {
            assert!(a.pair_link(&"00".repeat(16), "x", &Browser::new().public(), stranger, LAN.parse().unwrap(), false, now).is_err());
        }
        assert!(a.pair_link(&lan, "x", &Browser::new().public(), stranger, LAN.parse().unwrap(), false, now).is_err());
        assert!(by_link(&a, &lan, &Browser::new(), LAN, false, now).is_ok());
    }

    async fn with_ticket(a: &Access, b: &Browser, ticket: &str, now: Instant) -> Result<String, Denied> {
        let nonce = a.nonce(unix_now());
        let signature = b.sign(ORIGIN, &a.cert, &nonce);
        a.login(Login { device: &b.id, nonce: &nonce, signature: &signature, password: "", ticket: Some(ticket), ..Default::default() }, ORIGIN, ip(), unix_now(), now).await
    }

    async fn linked(a: &Access, now: Instant) -> (Browser, String) {
        let (_, vpn) = link(a, now);
        let mut b = Browser::new();
        let (request, check) = by_link(a, &vpn, &b, VPN, true, now).unwrap();
        a.answer(&check, true, now).unwrap();
        let PairStatus::Accepted { device, .. } = a.pair_status(&request, now) else { panic!() };
        b.id = device;
        (b, request)
    }

    #[tokio::test]
    async fn the_first_sign_in_after_a_link_takes_no_password_and_is_the_only_one() {
        let a = access();
        let now = Instant::now();
        let (b, ticket) = linked(&a, now).await;
        let mut thief = Browser::new();
        thief.id = b.id.clone();
        assert!(with_ticket(&a, &thief, &ticket, now).await.is_err(), "another key");
        assert!(with_ticket(&a, &b, &"00".repeat(16), now).await.is_err(), "another request");
        assert!(with_ticket(&a, &b, "", now).await.is_err());
        let (x, y) = tokio::join!(with_ticket(&a, &b, &ticket, now), with_ticket(&a, &b, &ticket, now));
        assert_eq!(x.is_ok() as u8 + y.is_ok() as u8, 1);
        assert!(with_ticket(&a, &b, &ticket, now).await.is_err(), "once");

        let (b, ticket) = linked(&a, now).await;
        assert!(with_ticket(&a, &b, &ticket, now + TICKET).await.is_err(), "late");
        let (b, ticket) = linked(&a, now).await;
        a.revoke(&b.id).unwrap();
        assert!(with_ticket(&a, &b, &ticket, now).await.is_err(), "revoked");
        let (b, ticket) = linked(&a, now).await;
        a.set_password("another-long-one").unwrap();
        assert!(with_ticket(&a, &b, &ticket, now).await.is_err(), "the password changed");
        // Another paired device, with its own key and this one's ticket.
        let a = access();
        let other = paired(&a).await;
        let (b, ticket) = linked(&a, now).await;
        assert!(with_ticket(&a, &other, &ticket, now).await.is_err(), "another device");
        assert!(with_ticket(&a, &b, &ticket, now).await.is_ok());
        // Paired by a code: there is none.
        let a = access();
        let b = paired(&a).await;
        assert!(with_ticket(&a, &b, "", now).await.is_err() && a.lock().ticket.is_none());
    }

    #[test]
    fn hex_has_one_reading() {
        assert_eq!(unhex("0fA0"), Some(vec![15, 160]));
        for bad in ["+f", "f", "0x", "é", " f"] {
            assert_eq!(unhex(bad), None, "{bad}");
        }
    }

    #[test]
    fn names_are_harmless() {
        assert_eq!(clean_name("Chrome\u{202e}<b>\n (Máy)"), "Chromeb (Máy)");
        assert_eq!(clean_name("\n\u{0}"), "Browser");
    }
}
