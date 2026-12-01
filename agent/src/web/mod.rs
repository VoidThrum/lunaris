//! The web page this computer serves to browsers on its LAN or VPN, and
//! everything that decides who gets past it.
//!
//! Knowing the address is not enough, and knowing the password is not
//! enough: a browser must be a paired device (paired once, accepted at this
//! computer) and send the password. Until then the port answers with the
//! static page, pairing and sign-in, and nothing else.

pub mod access;
pub mod chat;
pub mod control;
pub mod direct;
pub mod files;
pub mod inbox;
pub mod listener;
pub mod log;
pub mod net;
pub mod passkey;
pub mod remind;
pub mod shell;
pub mod terminal;
pub mod wol;

#[cfg(unix)]
use std::net::{Ipv6Addr, SocketAddr};
use std::path::Path;
use std::sync::Arc;

use access::Access;
use listener::{Controller, Web};

/// The devices and the password's hash, beside the config.
const ACCESS_FILE: &str = "web_access.json";

/// Connections of a browser (`Hub` ids).
pub const CONN_PREFIX: &str = "web-";

/// What the listener runs with, for as long as the agent runs: devices,
/// sessions and the certificate. `dir`: the config's folder (None in tests:
/// nothing is kept).
pub struct Site {
    pub web: Arc<Web>,
    pub tls: tokio_rustls::TlsAcceptor,
}

pub fn open(dir: Option<&Path>) -> Result<Site, String> {
    let tls = match dir {
        Some(dir) => crate::tls::load_or_make_tls_server(dir),
        None => crate::tls::make_tls_server(),
    }
    .map_err(|e| format!("no certificate: {e}"))?;
    let access = Access::open(dir.map(|d| d.join(ACCESS_FILE)), crate::pairing::to_hex(&tls.cert_hash))?;
    // Without them there are no links; the page served here does not need them.
    let certs = match direct::Certs::open(dir, access::unix_now()) {
        Ok(certs) => Some(Arc::new(certs)),
        Err(e) => {
            tracing::error!("Direct: links do not work: {e}");
            None
        }
    };
    // The host name, not the display name: it is what a browser is given.
    let computer = hostname::get().map(|h| h.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(Site { web: Arc::new(Web { access: Arc::new(access), controller: Controller::default(), computer, addresses: Default::default(), clipboard: Default::default(), certs, direct_port: Default::default(), config: Default::default(), chat: Default::default(), notices: Default::default(), terminal: Default::default(), wol: Default::default(), files: Default::default() }), tls: tls.acceptor })
}

/// IPv6 and IPv4; IPv4 alone where IPv6 is off.
pub async fn bind(port: u16) -> std::io::Result<tokio::net::TcpListener> {
    match bind_both(port) {
        Ok(listener) => Ok(listener),
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => Err(e),
        Err(_) => tokio::net::TcpListener::bind(("0.0.0.0", port)).await,
    }
}

#[cfg(unix)]
fn bind_both(port: u16) -> std::io::Result<tokio::net::TcpListener> {
    use std::os::unix::io::AsRawFd;
    let socket = tokio::net::TcpSocket::new_v6()?;
    socket.set_reuseaddr(true)?;
    let off: libc::c_int = 0;
    let set = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::IPPROTO_IPV6,
            libc::IPV6_V6ONLY,
            (&off as *const libc::c_int).cast(),
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        )
    };
    if set != 0 {
        return Err(std::io::Error::last_os_error());
    }
    socket.bind(SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)))?;
    socket.listen(128)
}

/// (Windows: an IPv6 socket is IPv6 only there.)
#[cfg(not(unix))]
fn bind_both(_port: u16) -> std::io::Result<tokio::net::TcpListener> {
    Err(std::io::ErrorKind::Unsupported.into())
}
