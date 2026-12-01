//! The commands of the person at this computer: `status`, `set`, and what
//! manages the devices (`pair`, `devices`, `revoke`, `password`).

use std::io::{BufRead, IsTerminal};

use crate::pairing::AgentConfig;
use crate::status::Seen;
use crate::web::control::Request;

type Res<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// The settings `set` changes.
#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingKey {
    /// Port of the web page (1024-65535)
    Port,
    /// Clipboard sharing: on|off
    Clipboard,
    /// Devices may have this computer wake others (Linux): on|off
    WakeOthers,
    /// Screen capture on Wayland: auto|portal
    WaylandCapture,
}

/// Only to look is a request of its own: an agent that does not know it (not
/// started again since an update) refuses.
fn answer_of(check: String, accept: bool, view: bool) -> Request {
    if accept && view {
        Request::LetLook { check }
    } else {
        Request::Answer { check, accept }
    }
}

/// One line from stdin (a secret: never on the command line).
fn read_stdin_line(what: &str) -> Res<String> {
    if std::io::stdin().is_terminal() {
        eprintln!("{what} (then Enter):");
    }
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    let line = line.trim_end_matches(['\r', '\n']).to_string();
    if line.is_empty() {
        return Err(format!("no {what} on stdin").into());
    }
    Ok(line)
}

/// Makes the change in `config` (no file involved).
fn apply(config: &mut AgentConfig, key: SettingKey, value: &str) -> Res<()> {
    let value = value.trim().to_ascii_lowercase();
    match key {
        SettingKey::Port => config.port = value.parse().ok().filter(|p| *p >= 1024).ok_or("a port from 1024 to 65535")?,
        SettingKey::Clipboard => {
            config.allow_clipboard = match value.as_str() {
                "on" => true,
                "off" => false,
                _ => return Err("on or off".into()),
            }
        }
        SettingKey::WakeOthers => {
            config.wake_others = match value.as_str() {
                "on" => true,
                "off" => false,
                _ => return Err("on or off".into()),
            }
        }
        SettingKey::WaylandCapture => {
            if !["auto", "portal"].contains(&value.as_str()) {
                return Err("auto or portal".into());
            }
            config.wayland_capture = value;
        }
    }
    Ok(())
}

/// `pholink set KEY VALUE`.
pub fn set(config_path: &str, key: SettingKey, value: &str) -> Res<()> {
    let mut config = if std::path::Path::new(config_path).exists() {
        crate::pairing::load_config(config_path).map_err(|e| format!("cannot read {config_path}: {e}"))?
    } else {
        AgentConfig::default()
    };
    apply(&mut config, key, value)?;
    if let Some(dir) = std::path::Path::new(config_path).parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    crate::pairing::save_config(&config, config_path)?;
    println!("Saved in {config_path}.");
    if matches!(crate::status::read(config_path), Seen::Running(_)) {
        println!("It is used once PhoLink starts again: {}", restart_hint(config_path));
    }
    Ok(())
}

fn restart_hint(config_path: &str) -> &'static str {
    let system = crate::system_config_path().is_some_and(|p| p.to_string_lossy() == config_path);
    if cfg!(target_os = "windows") {
        "Restart-Service PhoLinkService"
    } else if system {
        "sudo systemctl restart pholink-system"
    } else {
        "systemctl --user restart pholink"
    }
}

/// Where the running agent with this config listens for the person here.
fn control_path(config_path: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new(config_path).parent().filter(|d| !d.as_os_str().is_empty());
    dir.unwrap_or(std::path::Path::new(".")).join(crate::web::control::SOCKET)
}

fn ask(config_path: &str, request: Request) -> Res<serde_json::Value> {
    crate::web::control::ask(&control_path(config_path), &request).map_err(Into::into)
}

/// Text that came from another computer, for a terminal.
fn plain(value: &serde_json::Value) -> String {
    value.as_str().unwrap_or_default().chars().filter(|c| !c.is_control()).collect()
}

/// `pholink password`.
pub fn password(config_path: &str, random: bool) -> Res<()> {
    let password = if random { crate::pairing::generate_password() } else { read_stdin_line("the new password")? };
    ask(config_path, Request::Password { password: password.clone() })?;
    if random {
        println!("Password: {password}");
    }
    println!("Saved. Every device has to sign in again.");
    Ok(())
}

/// `pholink address`.
pub fn address(config_path: &str) -> Res<()> {
    let made = ask(config_path, Request::Address)?;
    println!("Open this in a browser that is paired already: it then finds this computer again.");
    println!("    {}", plain(&made["link"]));
    Ok(())
}

/// `pholink devices`.
pub fn devices(config_path: &str) -> Res<()> {
    let answer = ask(config_path, Request::Devices)?;
    let devices = answer["devices"].as_array().cloned().unwrap_or_default();
    if devices.is_empty() {
        println!("No devices. `pholink pair` adds one.");
    }
    for d in devices {
        let now = if d["control"] == true { "in control" } else if d["connected"] == true { "connected" } else { "" };
        println!("{}  {}  {}  {}{now}", plain(&d["id"]), plain(&d["name"]), plain(&d["address"]), if d["view"] == true { "only looks " } else { "" });
    }
    Ok(())
}

/// `pholink log`.
pub fn log(config_path: &str, device: Option<&str>) -> Res<()> {
    let answer = ask(config_path, Request::Log { device: device.unwrap_or_default().into() })?;
    for e in answer["log"].as_array().into_iter().flatten().rev() {
        let at = e["at"].as_u64().map(iso).unwrap_or_default();
        let mut line = format!("{at}  {}", plain(&e["what"]));
        for part in ["name", "device", "address", "detail"] {
            if e[part].is_string() {
                line += &format!("  {}", plain(&e[part]));
            }
        }
        for (part, unit) in [("secs", "s"), ("times", " more times")] {
            if let Some(n) = e[part].as_u64() {
                line += &format!("  {n}{unit}");
            }
        }
        println!("{line}");
    }
    Ok(())
}

/// 2026-12-01T08:30:00Z
fn iso(unix: u64) -> String {
    let (days, secs) = ((unix / 86400) as i64, unix % 86400);
    // Days to a date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", secs / 3600, secs / 60 % 60, secs % 60)
}

/// `pholink revoke ID`.
pub fn revoke(config_path: &str, id: &str) -> Res<()> {
    ask(config_path, Request::Revoke { id: id.into() })?;
    println!("Removed; what it had open has ended.");
    Ok(())
}

/// `pholink pair`: only with a person at the terminal.
pub fn pair(config_path: &str, trust_network: bool, code: bool, link: bool, view: bool) -> Res<()> {
    if !std::io::stdin().is_terminal() {
        return Err("a person has to accept the device: run this in a terminal".into());
    }
    let status = ask(config_path, Request::Status)?;
    if status["password"] != true {
        password(config_path, true)?;
        println!("Write it down: it is not shown again.\n");
    }
    let invite = !trust_network && !code && !link;
    let mut fingerprint = String::new();
    if !trust_network && !invite {
        if link {
            println!("(Only Tailscale on both computers, yours? Press Enter: the link for it needs no fingerprint.)");
        }
        println!("Open https://<address of this computer>:<port> in the browser. At its warning, show the");
        println!("certificate and type here the first 16 characters of its SHA-256 fingerprint");
        println!("(not the public key's):");
        std::io::stdin().lock().read_line(&mut fingerprint)?;
    }
    if invite {
        let made = ask(config_path, Request::Invite)?;
        println!("Open this in Chrome or Edge on the other device (ten minutes, once; send it to nobody else):");
        println!("    {}", plain(&made["link"]));
    } else if link {
        let made = ask(config_path, Request::Link { fingerprint })?;
        println!("Open one of these in the other browser (ten minutes, once; send it to nobody else):");
        for l in made["links"].as_array().into_iter().flatten() {
            if l["ready"] == true {
                println!("    {}", plain(&l["link"]));
            }
        }
    } else {
        let opened = ask(config_path, Request::Pair { fingerprint, trust_network })?;
        println!("Code (two minutes): {}", plain(&opened["code"]));
        println!("Type it in the browser, with the password.");
    }
    let waiting = loop {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let now = ask(config_path, Request::Pending)?;
        if !now["pending"].is_null() {
            break now["pending"].clone();
        }
        if now["open"] != true {
            return Err("no device gave the code in time, or it was tried too often".into());
        }
    };
    println!("\n{} from {} wants in.", plain(&waiting["name"]), plain(&waiting["address"]));
    println!("The browser must show the same number:  {}", plain(&waiting["check"]));
    println!("{} Type yes:", if view { "Let it in, only to look?" } else { "Let it in?" });
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    let accept = line.trim().eq_ignore_ascii_case("yes");
    ask(config_path, answer_of(plain(&waiting["check"]), accept, view))?;
    println!("{}", if accept { "Added." } else { "Refused." });
    Ok(())
}

/// `pholink status`.
pub async fn status(config_path: &str) -> Res<()> {
    println!("PhoLink {}", env!("CARGO_PKG_VERSION"));
    println!("Config:    {config_path}");
    let config = match std::path::Path::new(config_path).exists() {
        true => crate::pairing::load_config(config_path).map_err(|e| format!("cannot read {config_path}: {e}"))?,
        false => AgentConfig::default(),
    };
    match crate::status::read(config_path) {
        Seen::Running(s) => {
            println!("Running:   yes (pid {}, version {})", s.pid, s.version);
            if let Some(e) = s.last_error {
                println!("Problem:   {e}");
            }
        }
        Seen::Stale(_) | Seen::NotRunning => println!("Running:   no"),
    }
    for addr in crate::web::net::local_addresses().await {
        println!("Page:      https://{}:{}", addr, config.port);
    }
    println!("Clipboard: {}", if config.allow_clipboard { "on" } else { "off" });
    if let Ok(status) = ask(config_path, Request::Status) {
        println!("Devices:   {}", status["devices"].as_array().map_or(0, Vec::len));
        if !status["controlled_by"].is_null() {
            println!("In control now: {}", plain(&status["controlled_by"]));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_agent_never_takes_only_looking_for_control() {
        let said = |accept, view| serde_json::to_value(answer_of("1".into(), accept, view)).unwrap();
        assert_eq!(said(true, true), serde_json::json!({ "cmd": "let_look", "check": "1" }));
        assert_eq!(said(true, false), serde_json::json!({ "cmd": "answer", "check": "1", "accept": true }));
        for view in [true, false] {
            assert_eq!(said(false, view)["accept"], false);
        }
    }

    #[test]
    fn a_fingerprint_is_compared_as_browsers_show_it() {
        let cert = "ab01cd23ef456789".repeat(4);
        for yes in ["ab01cd23ef456789", "AB:01:CD:23:EF:45:67:89\n", "ab01 cd23 ef45 6789 ab01", &cert] {
            assert!(crate::web::control::fingerprint_matches(yes, &cert), "{yes}");
        }
        for no in ["", "ab01cd23ef45678", "ab01cd23ef456788", "yes", &format!("{cert}0")] {
            assert!(!crate::web::control::fingerprint_matches(no, &cert), "{no}");
        }
        assert!(!crate::web::control::fingerprint_matches("ab01cd23ef456789", ""));
    }

    #[test]
    fn a_time_is_a_date() {
        assert_eq!(iso(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso(951_782_399), "2000-02-28T23:59:59Z");
        assert_eq!(iso(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(iso(1_796_083_200), "2026-12-01T00:00:00Z");
    }

    #[test]
    fn settings_are_checked() {
        let mut c = AgentConfig::default();
        assert!(!c.allow_clipboard, "off until asked for");
        apply(&mut c, SettingKey::Port, "9000").unwrap();
        apply(&mut c, SettingKey::Clipboard, "ON").unwrap();
        apply(&mut c, SettingKey::WaylandCapture, "portal").unwrap();
        assert_eq!((c.port, c.allow_clipboard, c.wayland_capture.as_str()), (9000, true, "portal"));
        for (key, value) in [(SettingKey::Port, "80"), (SettingKey::Port, "x"), (SettingKey::Port, "70000"), (SettingKey::Clipboard, "maybe"), (SettingKey::WaylandCapture, "kms")] {
            assert!(apply(&mut c, key, value).is_err(), "{value}");
        }
    }
}
