//! Waking another computer (Wake-on-LAN) for a paired device. The device names
//! hardware addresses and nothing else: where the packet goes is this
//! computer's decision, and that is only the broadcast address of the private
//! networks its own cards are on.

use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub type Mac = [u8; 6];

/// Of one request.
pub const MOST: usize = 4;
/// Of one device, and of all.
const EVERY: Duration = Duration::from_secs(5);
const EVERY_ALL: Duration = Duration::from_secs(1);
/// "Discard": nobody listens there, a network card only looks for the pattern.
const PORT: u16 = 9;

/// A card of this computer, on one of its networks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub mac: Mac,
    pub ip: Ipv4Addr,
    pub mask: Ipv4Addr,
}

impl Card {
    /// The network's broadcast address, when it is one a packet may go to.
    fn broadcast(&self) -> Option<Ipv4Addr> {
        let (ip, mask) = (u32::from(self.ip), u32::from(self.mask));
        let prefix = mask.leading_ones();
        // (A mask with holes, a network of one or two, or one that is wider
        // than any private one.)
        let usable = self.ip.is_private() && prefix == mask.count_ones() && (8..=30).contains(&prefix);
        let all = Ipv4Addr::from(ip | !mask);
        (usable && all.is_private() && Ipv4Addr::from(ip & mask).is_private()).then_some(all)
    }
}

/// `aa:bb:cc:dd:ee:ff`, of one card: not of a group, not of nobody.
pub fn mac_of(text: &str) -> Option<Mac> {
    if text.len() != 17 || !text.bytes().enumerate().all(|(i, b)| if i % 3 == 2 { b == b':' } else { b.is_ascii_hexdigit() }) {
        return None;
    }
    let mut mac = [0; 6];
    for (to, part) in mac.iter_mut().zip(text.split(':')) {
        *to = u8::from_str_radix(part, 16).ok()?;
    }
    (mac[0] & 1 == 0 && mac != [0; 6]).then_some(mac)
}

pub fn text_of(mac: &Mac) -> String {
    mac.map(|b| format!("{b:02x}")).join(":")
}

/// All of them, each once, or nothing.
fn macs_of(asked: &[String]) -> Option<Vec<Mac>> {
    if asked.is_empty() || asked.len() > MOST {
        return None;
    }
    let mut macs = asked.iter().map(|m| mac_of(m)).collect::<Option<Vec<_>>>()?;
    macs.sort();
    macs.dedup();
    Some(macs)
}

/// Six times ff, then the address sixteen times.
fn packet(mac: &Mac) -> [u8; 102] {
    let mut out = [0xff; 102];
    out[6..].chunks_exact_mut(6).for_each(|part| part.copy_from_slice(mac));
    out
}

#[derive(Default)]
pub struct Wol {
    /// Whether devices may ask for it here: off until it is turned on.
    pub on: AtomicBool,
    asked: Mutex<(HashMap<String, Instant>, Option<Instant>)>,
    /// (Tests send nothing.)
    #[cfg(test)]
    pub sent: Mutex<Vec<(Ipv4Addr, Ipv4Addr, Vec<u8>)>>,
    #[cfg(test)]
    pub cards: Mutex<Vec<Card>>,
}

impl Wol {
    pub fn is_on(&self) -> bool {
        supported() && self.on.load(Ordering::Relaxed)
    }

    /// The hardware addresses to ask for (only those on a private network).
    pub fn macs(&self) -> Vec<String> {
        let mut macs: Vec<_> = self.cards().iter().filter(|c| c.broadcast().is_some()).map(|c| c.mac).collect();
        macs.sort();
        macs.dedup();
        macs.iter().take(MOST).map(text_of).collect()
    }

    /// The addresses, when `device` may ask for them now.
    pub fn may(&self, device: &str, asked: &[String], now: Instant) -> Result<Vec<Mac>, &'static str> {
        if !self.is_on() {
            return Err("off");
        }
        let macs = macs_of(asked).ok_or("bad")?;
        let (devices, last) = &mut *self.asked.lock().unwrap_or_else(|p| p.into_inner());
        devices.retain(|_, at| now.duration_since(*at) < EVERY);
        if devices.contains_key(device) || last.is_some_and(|at| now.duration_since(at) < EVERY_ALL) {
            return Err("slow");
        }
        devices.insert(device.into(), now);
        *last = Some(now);
        Ok(macs)
    }

    /// On each network once for each address. Whether anything went out.
    pub fn send(&self, macs: &[Mac]) -> bool {
        let mut networks: Vec<_> = self.cards().iter().filter_map(|c| Some((c.ip, c.broadcast()?))).collect();
        networks.sort();
        networks.dedup_by_key(|(_, all)| *all);
        let mut any = false;
        for (from, to) in networks {
            for mac in macs {
                any |= self.out(from, to, &packet(mac));
            }
        }
        any
    }

    #[cfg(not(test))]
    fn out(&self, from: Ipv4Addr, to: Ipv4Addr, data: &[u8]) -> bool {
        // (Bound to the card's address: not whatever way a VPN would take it.)
        let sent = std::net::UdpSocket::bind((from, 0)).and_then(|s| {
            s.set_broadcast(true)?;
            s.send_to(data, (to, PORT))
        });
        if let Err(e) = &sent {
            tracing::warn!("Web: nothing to wake could be sent to {to}: {e}");
        }
        sent.is_ok()
    }

    #[cfg(test)]
    fn out(&self, from: Ipv4Addr, to: Ipv4Addr, data: &[u8]) -> bool {
        assert_eq!(PORT, 9);
        self.sent.lock().unwrap().push((from, to, data.to_vec()));
        true
    }

    /// As if only this device had asked.
    #[cfg(test)]
    pub fn forget_others(&self) {
        self.asked.lock().unwrap().1 = None;
    }

    #[cfg(not(test))]
    fn cards(&self) -> Vec<Card> {
        cards()
    }

    #[cfg(test)]
    fn cards(&self) -> Vec<Card> {
        self.cards.lock().unwrap().clone()
    }
}

/// Only where the cards are known: elsewhere nothing is asked or told.
pub const fn supported() -> bool {
    cfg!(target_os = "linux")
}

#[cfg(not(target_os = "linux"))]
#[cfg_attr(test, allow(dead_code))]
fn cards() -> Vec<Card> {
    Vec::new()
}

/// The real network cards that are up, with their IPv4 addresses.
#[cfg(target_os = "linux")]
#[cfg_attr(test, allow(dead_code))]
fn cards() -> Vec<Card> {
    let mut first: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut first) } != 0 {
        return Vec::new();
    }
    let mut found: Vec<(String, Ipv4Addr, Ipv4Addr)> = Vec::new();
    let mut next = first;
    while let Some(a) = unsafe { next.as_ref() } {
        next = a.ifa_next;
        let v4 = |p: *const libc::sockaddr| -> Option<Ipv4Addr> {
            if p.is_null() || unsafe { (*p).sa_family } as i32 != libc::AF_INET {
                return None;
            }
            let raw = unsafe { std::ptr::read_unaligned(p.cast::<libc::sockaddr_in>()) };
            Some(Ipv4Addr::from(u32::from_be(raw.sin_addr.s_addr)))
        };
        let up = a.ifa_flags & libc::IFF_UP as u32 != 0 && a.ifa_flags & libc::IFF_RUNNING as u32 != 0 && a.ifa_flags & libc::IFF_BROADCAST as u32 != 0;
        if let (true, Some(ip), Some(mask), false) = (up, v4(a.ifa_addr), v4(a.ifa_netmask), a.ifa_name.is_null()) {
            found.push((unsafe { std::ffi::CStr::from_ptr(a.ifa_name) }.to_string_lossy().into_owned(), ip, mask));
        }
    }
    unsafe { libc::freeifaddrs(first) };
    found.into_iter().filter_map(|(name, ip, mask)| {
        // (An alias, `eth0:1`, is of the card before the colon.)
        let name = name.split(':').next()?;
        let dir = std::path::Path::new("/sys/class/net").join(name);
        // A real card: containers, bridges, tunnels have no device.
        if name.contains('/') || !dir.join("device").exists() {
            return None;
        }
        Some(Card { mac: mac_of(std::fs::read_to_string(dir.join("address")).ok()?.trim())?, ip, mask })
    }).collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn card(ip: &str, mask: &str) -> Card {
        Card { mac: [0x02, 0, 0, 0, 0, 1], ip: ip.parse().unwrap(), mask: mask.parse().unwrap() }
    }

    #[test]
    fn only_the_address_of_one_card() {
        assert_eq!(mac_of("AA:bb:0c:dd:ee:ff"), Some([0xaa, 0xbb, 0x0c, 0xdd, 0xee, 0xff]));
        for no in ["", "aa:bb:cc:dd:ee", "aa:bb:cc:dd:ee:ff:00", "aa-bb-cc-dd-ee-ff", "aabbccddeeff", "ff:ff:ff:ff:ff:ff", "01:00:5e:00:00:01", "00:00:00:00:00:00", "ag:bb:cc:dd:ee:ff", "+a:bb:cc:dd:ee:ff", "aa:bb:cc:dd:ee:f\u{e9}", " a:bb:cc:dd:ee:ff"] {
            assert_eq!(mac_of(no), None, "{no}");
        }
        let one = || "02:00:00:00:00:01".to_string();
        assert_eq!(macs_of(&[one(), one()]).unwrap().len(), 1);
        assert!(macs_of(&[]).is_none() && macs_of(&vec![one(); MOST + 1]).is_none() && macs_of(&vec![one(); MOST]).is_some());
        assert!(macs_of(&[one(), "x".into()]).is_none(), "all of them, or none");
    }

    #[test]
    fn only_to_this_computers_private_networks() {
        let to = |ip, mask| card(ip, mask).broadcast().map(|a| a.to_string());
        assert_eq!(to("192.168.1.20", "255.255.255.0").as_deref(), Some("192.168.1.255"));
        assert_eq!(to("10.1.2.3", "255.0.0.0").as_deref(), Some("10.255.255.255"));
        assert_eq!(to("172.16.5.6", "255.240.0.0").as_deref(), Some("172.31.255.255"));
        for (ip, mask) in [
            ("8.8.8.8", "255.255.255.0"), ("100.64.0.4", "255.255.255.0"), ("169.254.1.1", "255.255.0.0"), ("127.0.0.1", "255.0.0.0"),
            // Nobody else is there.
            ("192.168.1.20", "255.255.255.255"), ("192.168.1.20", "255.255.255.254"),
            // Wider than what is private, or no mask at all.
            ("192.168.1.20", "255.0.0.0"), ("192.168.1.20", "255.254.0.0"), ("192.168.1.20", "0.0.0.0"), ("10.1.2.3", "254.0.0.0"), ("172.16.0.1", "255.224.0.0"),
            ("192.168.1.20", "255.255.0.255"),
        ] {
            assert_eq!(to(ip, mask), None, "{ip} {mask}");
        }
    }

    #[test]
    fn what_is_sent_is_the_pattern_and_goes_nowhere_else() {
        let w = Wol::default();
        *w.cards.lock().unwrap() = vec![card("192.168.1.20", "255.255.255.0"), card("192.168.1.21", "255.255.255.0"), card("8.8.8.8", "255.255.255.0"), card("10.0.0.5", "255.255.255.0")];
        let mac = [2, 1, 2, 3, 4, 5];
        assert!(w.send(&[mac]));
        let sent = w.sent.lock().unwrap().clone();
        assert_eq!(sent.iter().map(|(from, to, _)| format!("{from} {to}")).collect::<Vec<_>>(), ["10.0.0.5 10.0.0.255", "192.168.1.20 192.168.1.255"]);
        for (_, _, data) in sent {
            assert_eq!((data.len(), &data[..6], data[6..].chunks(6).all(|c| c == mac)), (102, &[0xff; 6][..], true));
        }
        assert_eq!(w.macs(), ["02:00:00:00:00:01"]);
        *w.cards.lock().unwrap() = vec![card("8.8.8.8", "255.255.255.0")];
        assert!(!w.send(&[mac]) && w.macs().is_empty(), "a card on a public network is nobody's business");
    }

    /// (Only where it is: elsewhere it is always off.)
    #[test]
    #[cfg(target_os = "linux")]
    fn off_until_turned_on_and_not_in_a_row() {
        let w = Wol::default();
        let (t, s) = (Instant::now(), Duration::from_secs(1));
        let mac = vec!["02:00:00:00:00:01".to_string()];
        assert_eq!(w.may("a", &mac, t), Err("off"));
        w.on.store(true, Ordering::Relaxed);
        assert_eq!(w.may("a", &["x".into()], t), Err("bad"));
        assert!(w.may("a", &mac, t).is_ok());
        assert_eq!(w.may("a", &mac, t + 4 * s), Err("slow"));
        assert_eq!(w.may("b", &mac, t + s / 2), Err("slow"));
        assert!(w.may("b", &mac, t + s).is_ok());
        assert!(w.may("a", &mac, t + 5 * s).is_ok());
        assert_eq!(w.asked.lock().unwrap().0.len(), 2);
    }

    /// The cards here are read without a fault, whatever there is.
    #[test]
    fn the_cards_here() {
        for c in cards() {
            assert!(!c.ip.is_loopback() && mac_of(&text_of(&c.mac)) == Some(c.mac), "{c:?}");
        }
    }
}
