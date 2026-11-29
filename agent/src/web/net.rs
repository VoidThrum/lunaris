//! Who may reach the web listener at all.

use std::net::IpAddr;

/// Whether a connection from `ip` is served: this computer, its LAN or a
/// VPN. Never a public address, also when a router forwards the port here.
pub fn peer_allowed(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            v4.is_loopback() || v4.is_private() || v4.is_link_local() || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => peer_allowed(IpAddr::V4(v4)),
            None => v6.is_loopback() || v6.segments()[0] & 0xfe00 == 0xfc00 || v6.segments()[0] & 0xffc0 == 0xfe80,
        },
    }
}

/// Whether a request's `Host` names this computer: the address the
/// connection came in on, `localhost`, the computer's name (bare, `.local`,
/// or under Tailscale's `.ts.net`). Anything else is another site's name
/// that was made to point here (DNS rebinding).
pub fn host_allowed(host: &str, local: std::net::SocketAddr, computer: &str) -> bool {
    let Ok(authority) = host.parse::<axum::http::uri::Authority>() else { return false };
    if authority.as_str().contains('@') || authority.port_u16().unwrap_or(443) != local.port() {
        return false;
    }
    let name = authority.host().trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    if let Ok(ip) = name.parse::<IpAddr>() {
        return ip.to_canonical() == local.ip().to_canonical();
    }
    let computer = computer.to_ascii_lowercase();
    if name == "localhost" {
        return local.ip().to_canonical().is_loopback();
    }
    if computer.is_empty() {
        return false;
    }
    name == computer
        || name.strip_suffix(".local") == Some(computer.as_str())
        || (name.ends_with(".ts.net") && name.split('.').next() == Some(computer.as_str()))
}

/// Whether `origin` is the page this listener served under `host`.
pub fn origin_allowed(origin: Option<&str>, host: &str) -> bool {
    origin.is_some_and(|o| o.strip_prefix("https://").is_some_and(|o| o.eq_ignore_ascii_case(host)))
}

/// A Tailscale address, of the computer itself or of one of its peers.
fn tailscale_range(ip: IpAddr) -> bool {
    matches!(ip.to_canonical(), IpAddr::V4(v4) if v4.octets()[0] == 100 && (64..128).contains(&v4.octets()[1]))
}

/// Whether a connection came over Tailscale, where nobody sits in between.
/// Both ends, and the interface: a neighbour on the LAN can send to this
/// computer's Tailscale address, and a browser without Tailscale sends what
/// is for it to the LAN.
pub async fn over_vpn(peer: IpAddr, local: IpAddr) -> bool {
    over_vpn_with(peer, local, &interfaces().await)
}

fn over_vpn_with(peer: IpAddr, local: IpAddr, interfaces: &[(String, IpAddr)]) -> bool {
    tailscale_range(peer) && tailscale_range(local) && interfaces.iter().any(|(name, ip)| *ip == local.to_canonical() && vpn_interface(name))
}

fn vpn_interface(name: &str) -> bool {
    name.to_ascii_lowercase().starts_with("tailscale")
}

async fn interfaces() -> Vec<(String, IpAddr)> {
    let net = webrtc_util::vnet::net::Net::new(None);
    let interfaces = net.get_interfaces().await;
    interfaces.iter().flat_map(|i| i.addrs().iter().map(|a| (i.name().to_string(), a.addr().to_canonical())).collect::<Vec<_>>()).collect()
}

/// This computer's IPv4 addresses the page is reached at (LAN, VPN),
/// without loopback and link-local ones, sorted.
pub async fn local_addresses() -> Vec<String> {
    let mut addrs: Vec<String> = interfaces()
        .await
        .into_iter()
        // Container/VM bridges and tunnels to them are no use to a client.
        .filter(|(name, _)| {
            !["docker", "br-", "veth", "virbr", "lxcbr", "lxdbr", "podman", "cni", "vmnet", "vboxnet"].iter().any(|prefix| name.starts_with(prefix))
        })
        .filter_map(|(_, addr)| match addr {
            IpAddr::V4(v4) if !v4.is_loopback() && !v4.is_link_local() && !v4.is_unspecified() => Some(v4.to_string()),
            _ => None,
        })
        .collect();
    addrs.sort();
    addrs.dedup();
    addrs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_lan_and_vpn_addresses_are_served() {
        for yes in ["127.0.0.1", "10.1.2.3", "172.16.0.1", "172.31.255.1", "192.168.1.20", "169.254.3.4", "100.64.0.1", "100.127.255.255", "::1", "fd12::1", "fe80::1", "::ffff:192.168.1.2"] {
            assert!(peer_allowed(yes.parse().unwrap()), "{yes}");
        }
        for no in ["8.8.8.8", "172.32.0.1", "172.15.0.1", "100.63.0.1", "100.128.0.1", "192.169.0.1", "0.0.0.0", "255.255.255.255", "2001:4860::1", "2a00::1", "::", "::ffff:8.8.8.8", "fec0::1"] {
            assert!(!peer_allowed(no.parse().unwrap()), "{no}");
        }
    }

    #[test]
    fn the_vpn_is_told_by_both_ends_and_the_interface() {
        let ip = |t: &str| t.parse::<IpAddr>().unwrap();
        let here = [("tailscale0".to_string(), ip("100.96.0.5")), ("eth0".to_string(), ip("192.168.1.5")), ("eth1".to_string(), ip("100.70.0.5"))];
        assert!(over_vpn_with(ip("100.90.0.9"), ip("100.96.0.5"), &here));
        assert!(over_vpn_with(ip("::ffff:100.90.0.9"), ip("::ffff:100.96.0.5"), &here));
        // A neighbour on the LAN that sends to the Tailscale address.
        assert!(!over_vpn_with(ip("192.168.1.20"), ip("100.96.0.5"), &here));
        // A provider's network that uses the same range.
        assert!(!over_vpn_with(ip("100.70.0.9"), ip("100.70.0.5"), &here));
        assert!(!over_vpn_with(ip("100.90.0.9"), ip("192.168.1.5"), &here));
        assert!(!over_vpn_with(ip("100.90.0.9"), ip("100.96.0.5"), &[]));
    }

    #[tokio::test]
    async fn only_both_ends_on_the_vpn_are_over_it() {
        for (peer, local) in [("192.168.1.20", "192.168.1.5"), ("192.168.1.20", "100.96.0.5"), ("100.96.0.9", "192.168.1.5"), ("127.0.0.1", "127.0.0.1"), ("100.128.0.1", "100.63.0.1")] {
            assert!(!over_vpn(peer.parse().unwrap(), local.parse().unwrap()).await, "{peer} {local}");
        }
        // In the range, on no Tailscale interface of this computer.
        assert!(!over_vpn("100.64.0.9".parse().unwrap(), "100.127.255.254".parse().unwrap()).await);
        assert!(vpn_interface("tailscale0") && vpn_interface("Tailscale") && !vpn_interface("eth0") && !vpn_interface("wlan-tailscale"));
    }

    #[test]
    fn only_this_computers_names_are_a_host() {
        let local = "192.168.1.5:6868".parse().unwrap();
        for yes in ["192.168.1.5:6868", "den-pc:6868", "DEN-PC.local:6868", "den-pc.tail1234.ts.net:6868"] {
            assert!(host_allowed(yes, local, "den-pc"), "{yes}");
        }
        for no in ["192.168.1.6:6868", "192.168.1.5", "192.168.1.5:443", "evil.example:6868", "den-pc.evil.example:6868", "localhost:6868", "other.tail1234.ts.net:6868", "x@192.168.1.5:6868", "", "127.0.0.1:6868", "den-pc.ts.net.evil.com:6868"] {
            assert!(!host_allowed(no, local, "den-pc"), "{no}");
        }
        assert!(host_allowed("localhost:6868", "127.0.0.1:6868".parse().unwrap(), ""));
        assert!(host_allowed("[fd00::1]:6868", "[fd00::1]:6868".parse().unwrap(), "x"));
        assert!(!host_allowed(":6868", local, ""));
    }

    #[test]
    fn the_origin_is_the_page_itself() {
        assert!(origin_allowed(Some("https://192.168.1.5:6868"), "192.168.1.5:6868"));
        for no in [None, Some("null"), Some("http://192.168.1.5:6868"), Some("https://192.168.1.5"), Some("https://evil.example"), Some("https://192.168.1.5:6868.evil.example")] {
            assert!(!origin_allowed(no, "192.168.1.5:6868"), "{no:?}");
        }
    }
}
