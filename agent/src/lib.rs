use clap::Parser;
use std::sync::Arc;
use tokio::sync::mpsc;
use tracing::{debug, error, info, warn};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

use common::{RtcSdpType, RtcSessionDescription, SignalingMessage};
use webrtc::peer_connection::{RTCIceCandidateInit, RTCSessionDescription};

pub mod approval;
mod bridge;
mod buffer;
#[cfg(target_os = "linux")]
mod capture_service;
mod cli;
mod hub;
mod input;
pub mod keys;
mod media_hub;
pub mod pairing;
mod queue;
mod rtcp_forward;
mod share;
mod single;
mod status;
mod stream_priority;
mod tls;
mod video;
mod wake;
pub mod web;
#[cfg(target_os = "windows")]
pub mod win_service;
mod window_drag;
#[cfg(target_os = "linux")]
mod xerrors;

pub static LAST_ERROR: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
pub static LAST_STREAM_STOP_TIME_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn get_current_time_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

use crate::bridge::{setup_bridge_session, BridgeSession};
use crate::pairing::AgentConfig;

#[derive(Parser, Debug)]
#[command(
    name = "pholink",
    author,
    version,
    about = "PhoLink: control this computer from a browser on the same LAN or VPN",
    long_about = "PhoLink: control this computer from a browser on the same LAN or VPN.\n\n\
  pholink pair                      add a device (a browser)\n\
  pholink devices                   the devices that may connect\n\
  pholink status                    addresses and settings\n\
  pholink set KEY VALUE             change a setting (then restart)\n\
  pholink --cli                     run it (what the services run)\n\n\
--system uses the system service's config (Linux: /var/lib/pholink, \
Windows: %ProgramData%\\PhoLink); run it as root / administrator."
)]
struct Args {
    #[command(subcommand)]
    command: Option<Command>,

    /// Run in the foreground (what the services run; also without a command)
    #[arg(long)]
    cli: bool,

    /// Config file (default: ~/.config/pholink/agent_config.json,
    /// %APPDATA%\pholink\agent_config.json, or ./agent_config.json
    /// when it exists)
    #[arg(long, global = true, conflicts_with = "system")]
    config: Option<String>,

    /// Use the config of the system service instead of the user's
    #[arg(long, global = true)]
    system: bool,

    /// Try to open each encoder at 1920x1080@60 and print which ones work, then exit
    #[arg(long)]
    probe_encoders: bool,

    /// Port of the web page for this run (default 6868)
    #[arg(long)]
    port: Option<u16>,

    /// Windows: started by the Service Control Manager (see win_service.rs)
    #[cfg(target_os = "windows")]
    #[arg(long, hide = true)]
    service_run: bool,

    /// Windows: send Ctrl+C to the host process with this id (the service
    /// runs this program again for it, see win_service.rs)
    #[cfg(target_os = "windows")]
    #[arg(long, hide = true, value_name = "PID")]
    terminate: Option<u32>,

    /// Windows: install the service that runs the host as SYSTEM in the
    /// console session, start it and make it start at boot (needs an
    /// elevated prompt)
    #[cfg(target_os = "windows")]
    #[arg(long)]
    install_service: bool,

    /// Windows: stop and remove that service (needs an elevated prompt)
    #[cfg(target_os = "windows")]
    #[arg(long)]
    uninstall_service: bool,
}

#[derive(clap::Subcommand, Debug)]
enum Command {
    /// Add a device (a browser): makes a link to open there, then asks
    /// whether to let it in
    Pair {
        /// Do not compare the certificate: only where nobody can be between
        /// the browser and this computer (the same machine, a VPN)
        #[arg(long)]
        trust_network: bool,
        /// For a browser the link does not work in: the page this computer
        /// serves itself, with a code to type there
        #[arg(long)]
        code: bool,
        /// The page this computer serves itself, with a link
        #[arg(long, conflicts_with_all = ["trust_network", "code"])]
        link: bool,
        /// The device may only look
        #[arg(long)]
        view: bool,
    },
    /// A link for paired browsers, after this computer's address changed
    Address,
    /// The devices that may connect
    Devices,
    /// What happened here: who signed in, was in control, and how long
    Log {
        /// Only of this device (its ID, or the beginning of it)
        #[arg(long)]
        device: Option<String>,
    },
    /// Remove a device; what it has open ends at once
    Revoke {
        /// Its id, as `devices` shows it
        id: String,
    },
    /// Set the password asked for at sign-in (read from stdin), or make one
    Password {
        /// Make a strong one and show it
        #[arg(long)]
        random: bool,
    },
    /// Whether it runs, where its page is, and the settings
    Status,
    /// Change one setting in the config (used once it starts again)
    Set {
        #[arg(value_enum)]
        key: cli::SettingKey,
        value: String,
    },
}

/// `--probe-encoders`: open each codec's encoder for real and report it.
fn probe_encoders() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let _ = tracing_subscriber::registry()
        .with(tracing_subscriber::EnvFilter::new(
            std::env::var("RUST_LOG").unwrap_or_else(|_| "off,ffmpeg=warn,lunaris_media=error".into()),
        ))
        .with(tracing_subscriber::fmt::layer())
        .try_init();
    for codec in [
        lunaris_media::VideoCodec::H264,
        lunaris_media::VideoCodec::H265,
        lunaris_media::VideoCodec::AV1,
    ] {
        match lunaris_media::encode::probe_encoder(codec, 1920, 1080, 60) {
            Some(e) => println!("{:?}: {} ({:?})", codec, e.name, e.hw_type),
            None => println!("{:?}: no working encoder", codec),
        }
    }
    Ok(())
}

/// The config of the system service (`--system`), where there is one.
pub fn system_config_path() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "linux")]
    {
        Some(std::path::PathBuf::from(SYSTEM_DATA_DIR).join("agent_config.json"))
    }
    #[cfg(target_os = "windows")]
    {
        Some(win_service::data_dir().join("agent_config.json"))
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        None
    }
}

/// Linux: the data folder of `pholink-system.service` (its
/// StateDirectory), owned by the `pholink` user.
#[cfg(target_os = "linux")]
pub const SYSTEM_DATA_DIR: &str = "/var/lib/pholink";

/// Runs the agent with command-line arguments (the first one is the program
/// name): the `pholink` program.
pub fn run<I, T>(args: I) -> std::process::ExitCode
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    let args: Vec<std::ffi::OsString> = args.into_iter().map(Into::into).collect();
    // Before any thread starts: frames come from this program's own service.
    #[cfg(target_os = "linux")]
    if std::env::var_os("LUNARIS_CAPTURE_SOCKET").is_none() {
        std::env::set_var("LUNARIS_CAPTURE_SOCKET", capture_service::SOCKET_PATH);
    }
    // Where the computer's sound cannot be recorded, lunaris-media takes the
    // default input of ALSA instead: the microphone. Without a configuration
    // ALSA opens none, so nobody's room is listened to; the sound itself
    // comes through PulseAudio or PipeWire, which do not read this.
    #[cfg(target_os = "linux")]
    std::env::set_var("ALSA_CONFIG_PATH", "/dev/null");
    // The root capture service (Linux, see capture_service.rs).
    #[cfg(target_os = "linux")]
    if let Some(code) = capture_service::dispatch(&args) {
        return code;
    }
    let args = match Args::try_parse_from(args) {
        Ok(args) => args,
        Err(e) => e.exit(),
    };
    // Service commands (Windows): same order as sunshinesvc.cpp main().
    #[cfg(target_os = "windows")]
    {
        if let Some(pid) = args.terminate {
            win_service::terminate_main(pid);
        }
        if args.install_service || args.uninstall_service {
            let result = if args.install_service {
                win_service::install_service(crate::pairing::config_path())
            } else {
                win_service::uninstall_service()
            };
            return match result {
                Ok(()) => std::process::ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("error: {e}");
                    std::process::ExitCode::FAILURE
                }
            };
        }
        if args.service_run {
            win_service::service_run_main();
        }
    }
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("error: cannot start the async runtime: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    match runtime.block_on(main_async(args)) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

async fn main_async(args: Args) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    if args.probe_encoders {
        return probe_encoders();
    }
    let config_arg = if args.system {
        let path = system_config_path().ok_or("--system: there is no system service on this platform")?;
        Some(path.to_string_lossy().into_owned())
    } else {
        args.config.clone()
    };
    crate::pairing::set_config_path(config_arg);
    let config_path = crate::pairing::config_path().to_string();

    match &args.command {
        Some(Command::Status) => return cli::status(&config_path).await,
        Some(Command::Pair { trust_network, code, link, view }) => return cli::pair(&config_path, *trust_network, *code, *link, *view),
        Some(Command::Address) => return cli::address(&config_path),
        Some(Command::Devices) => return cli::devices(&config_path),
        Some(Command::Log { device }) => return cli::log(&config_path, device.as_deref()),
        Some(Command::Revoke { id }) => return cli::revoke(&config_path, id),
        Some(Command::Password { random }) => return cli::password(&config_path, *random),
        Some(Command::Set { key, value }) => return cli::set(&config_path, *key, value),
        None => {}
    }

    let _ = tracing_subscriber::registry()
        .with(tracing_subscriber::EnvFilter::new(std::env::var("RUST_LOG").unwrap_or_else(|_| {
            "info,agent=info,webrtc_sctp=off,dtls=error,rtc_sctp=off,rtc_dtls=error,rtc_mdns=error".into()
        })))
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stdout))
        .try_init();
    // One agent per config (single.rs).
    crate::single::hold(&config_path).await;
    if !args.cli {
        info!("Running in the foreground (as with --cli)");
    }

    // One that exists but can't be read is left alone.
    let mut config = if std::path::Path::new(&config_path).exists() {
        match crate::pairing::load_config(&config_path) {
            Ok(c) => c,
            Err(e) => {
                error!("Failed to load the config from {}: {:?}", config_path, e);
                std::process::exit(1);
            }
        }
    } else {
        let config = AgentConfig::default();
        if let Some(dir) = std::path::Path::new(&config_path).parent().filter(|d| !d.as_os_str().is_empty()) {
            let _ = std::fs::create_dir_all(dir);
        }
        match crate::pairing::save_config(&config, &config_path) {
            Ok(()) => info!("No config yet: made a new one in {}", config_path),
            Err(e) => warn!("Could not save a new config in {}: {}", config_path, e),
        }
        config
    };
    if let Some(port) = args.port {
        config.port = port;
    }
    println!("PhoLink: open one of these in a browser (`pholink pair` adds one):");
    for addr in web::net::local_addresses().await {
        println!("    https://{}:{}", addr, config.port);
    }

    // The person here answers through the helper, if one connects.
    approval::spawn_helper_listener();

    // A package upgrade does not restart this: it starts the new program
    // itself once its file was replaced.
    #[cfg(target_os = "linux")]
    updater::restart::watch_executable(std::time::Duration::from_secs(30), updater::restart::Open {
        busy: web::terminal::busy,
        stop: web::terminal::stop,
        go_on: web::terminal::go_on,
    });

    // For `pholink status`.
    let _status = status::RunState::start(&config_path);

    run_agent(config).await
}

/// Windows: DLLs loaded later by name (the encoders' runtimes: NVENC's
/// nvEncodeAPI64.dll, AMF's amfrt64.dll, FFmpeg's own loads) are looked
/// for only in System32 and in this program's folder (FFmpeg's DLLs and the
/// C runtime are installed there), no longer in the current folder or the
/// folders of the PATH, where a user may be able to plant one that the
/// service, running as SYSTEM, would load. DLLs this program imports
/// directly are found by the loader before main runs and are not affected.
/// One loader that may be affected: lunaris-media's native Quick Sync
/// encoder loads the oneVPL dispatcher `libvpl.dll`, which the installer
/// does not ship; one found only through the PATH (an Intel oneAPI install)
/// is no longer used, the FFmpeg encoders remain.
#[cfg(target_os = "windows")]
pub fn harden_dll_search() -> bool {
    use windows::Win32::System::LibraryLoader::{
        SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_APPLICATION_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    // Before logging is set up: the outcome is only returned.
    unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_APPLICATION_DIR).is_ok() }
}

pub async fn run_agent(config: AgentConfig) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    #[cfg(target_os = "linux")]
    xerrors::survive();
    let hub = hub::Hub::new();
    let (agent_tx, router) = hub::spawn_router(hub.clone());
    let (inbound_tx, mut inbound_rx) = mpsc::unbounded_channel::<SignalingMessage>();
    let mut tasks = AbortOnDrop(vec![router]);
    // (Not the user's own folder in unit tests.)
    let dir = (!cfg!(test)).then(config_dir);
    let site = match web::open(dir.as_deref()) {
        Ok(site) => Some(site),
        Err(e) => {
            // Never with an empty list instead: see web/access.rs.
            report_error(format!("The web page is not served: {e}"));
            None
        }
    };
    if let Some(site) = &site {
        site.web.clipboard.store(config.allow_clipboard, std::sync::atomic::Ordering::Relaxed);
        share::set_on(config.allow_clipboard);
        site.web.wol.on.store(config.wake_others, std::sync::atomic::Ordering::Relaxed);
        if dir.is_some() {
            let _ = site.web.config.set(crate::pairing::config_path().to_string());
        }
        if let Some(dir) = &dir {
            site.web.terminal.keep_notes_in(dir);
            site.web.terminal.is_this();
            web::terminal::sweep(&site.web).await;
        }
        tasks.0.push(tokio::spawn(web::terminal::watch(site.web.clone())));
        approval::set_web(&site.web);
        tasks.0.push(tokio::spawn(web::remind::run(site.web.clone())));
    }
    if let (Some(site), Some(dir)) = (&site, &dir) {
        tasks.0.push(tokio::spawn(web::control::serve(dir.join(web::control::SOCKET), site.web.clone())));
    }
    // Before any session can create a capture backend.
    apply_wayland_capture(&config);
    let local = start_local_services(&config, site.as_ref(), &hub, &inbound_tx);
    // `inbound_tx` stays alive here, so the session logic runs on when
    // nothing is connected.
    run_session_logic(agent_tx, &mut inbound_rx, site.as_ref().map(|s| s.web.clone())).await;
    local.stop().await;
    if let Some(site) = &site {
        site.web.terminal.close_now();
    }
    drop(tasks);
    Ok(())
}

/// The agent's local listener (the web page). Dropped, it is aborted: it must not keep its port.
struct LocalServices(Vec<tokio::task::JoinHandle<()>>);

impl LocalServices {
    /// Stops them and waits until their ports are free again.
    async fn stop(mut self) {
        let tasks = std::mem::take(&mut self.0);
        for task in &tasks {
            task.abort();
        }
        for task in tasks {
            let _ = task.await;
        }
    }
}

impl Drop for LocalServices {
    fn drop(&mut self) {
        for task in &self.0 {
            task.abort();
        }
    }
}

/// The folder of the agent's config file (files kept with it, such as the
/// direct listener's certificate).
fn config_dir() -> std::path::PathBuf {
    match std::path::Path::new(crate::pairing::config_path()).parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.to_path_buf(),
        _ => std::path::PathBuf::from("."),
    }
}

/// Logged, and shown by `status`.
fn report_error(msg: String) {
    error!("{}", msg);
    if let Ok(mut last) = LAST_ERROR.lock() {
        *last = Some(msg);
    }
}

fn start_local_services(
    config: &AgentConfig,
    site: Option<&web::Site>,
    hub: &Arc<hub::Hub>,
    inbound_tx: &mpsc::UnboundedSender<SignalingMessage>,
) -> LocalServices {
    let Some(site) = site else { return LocalServices(Vec::new()) };
    let (port, web, tls, hub, inbound_tx) = (config.port, site.web.clone(), site.tls.clone(), hub.clone(), inbound_tx.clone());
    LocalServices(vec![tokio::spawn(async move {
        match web::bind(port).await {
            Ok(listener) => {
                info!("Web page: https://<address of this computer>:{port}");
                web::listener::serve(listener, tls, web, hub, inbound_tx).await
            }
            Err(e) => report_error(format!("The web page is not served: cannot listen on port {port}: {e}")),
        }
    })])
}

/// Hands the config's `wayland_capture` to lunaris-media, which reads it
/// whenever it creates a screen capture backend on a Wayland session.
fn apply_wayland_capture(config: &AgentConfig) {
    let (preference, known) = crate::pairing::wayland_capture_preference(&config.wayland_capture);
    if !known {
        warn!(
            "wayland_capture {:?} is not \"auto\" or \"portal\"; using \"auto\"",
            config.wayland_capture
        );
    }
    lunaris_media::capture::set_wayland_capture_preference(preference);
    info!("Wayland screen capture: {}", preference.as_str());
}

/// Aborts the agent's background tasks when `run_agent` stops.
struct AbortOnDrop(Vec<tokio::task::JoinHandle<()>>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        for task in &self.0 {
            task.abort();
        }
    }
}

/// Stream parameters from the client, bounded to what the capture and
/// encoders handle (lunaris-media divides by the frame rate, and a few
/// encoders take the bitrate in 16- or 32-bit fields).
fn clamp_stream_request(
    width: Option<u32>,
    height: Option<u32>,
    fps: Option<u32>,
    bitrate: Option<u32>,
) -> (Option<u32>, Option<u32>, Option<u32>, Option<u32>) {
    // Even sizes: 4:2:0 encoders need them.
    let size = |v: u32| v.clamp(64, 8192) & !1;
    (
        width.map(size),
        height.map(size),
        // lunaris-media keeps the frame rate within 1..=240 when it changes it.
        fps.map(clamp_fps),
        // kbps; the clients offer up to 150 Mbps.
        bitrate.map(clamp_bitrate),
    )
}

/// What a viewer had a hand in, for the log: one line, and not a long one.
pub(crate) fn said(what: impl std::fmt::Debug) -> String {
    let text = format!("{what:?}");
    match text.char_indices().nth(300) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text,
    }
}

/// kbps, from a viewer.
pub(crate) fn clamp_bitrate(kbps: u32) -> u32 {
    kbps.clamp(500, 500_000)
}

pub(crate) fn clamp_fps(fps: u32) -> u32 {
    fps.clamp(1, 240)
}

/// Tells the viewer (and no other) that its session will not come. What went
/// wrong is in this computer's log.
fn session_failed(agent_tx: &mpsc::UnboundedSender<SignalingMessage>, client: &str) {
    let _ = agent_tx.send(SignalingMessage::Failed {
        target_id: client.to_string(),
        reason: "The session could not be started on this computer".into(),
    });
}

/// Ends client `client`'s stream session, if it has one.
async fn close_stream(sessions: &mut std::collections::HashMap<String, Arc<BridgeSession>>, client: &str) -> bool {
    let Some(session) = sessions.remove(client) else { return false };
    session.input().end();
    let _ = session.peer_connection.close().await;
    if sessions.is_empty() {
        // The encoder is let go when its last viewer leaves.
        LAST_STREAM_STOP_TIME_MS.store(get_current_time_ms(), std::sync::atomic::Ordering::SeqCst);
    }
    info!("Stream session of {} ended ({} still streaming)", client, sessions.len());
    true
}

/// Whether a session is one that may only look: also where its connection is
/// not known (any more).
fn look_only(web: Option<&web::listener::Web>, client: &str) -> bool {
    web.is_some_and(|w| client.starts_with(web::CONN_PREFIX) && !w.controller.may_act(client))
}

/// The agent's session logic, driven by signaling from server and direct
/// clients alike (addressed with the client's connection id). Replies go to
/// `agent_tx`, which the hub routes.
///
/// Any number of clients stream at once, as with RustDesk: viewers of the
/// same display share its capture and encoder (media_hub.rs), each with its
/// own connection and input.
async fn run_session_logic(
    agent_tx: mpsc::UnboundedSender<SignalingMessage>,
    inbound: &mut mpsc::UnboundedReceiver<SignalingMessage>,
    web: Option<Arc<web::listener::Web>>,
) {
    // Stream sessions, by client connection.
    let mut sessions: std::collections::HashMap<String, Arc<BridgeSession>> = std::collections::HashMap::new();

    let mut displays_known: Option<(std::time::Instant, Vec<common::DisplayInfoMsg>)> = None;

    while let Some(sig) = inbound.recv().await {
        if let Some(web) = &web {
            web.controller.taken(&sig);
        }
        if web.as_ref().is_some_and(|w| !w.controller.wants(&sig)) {
            continue;
        }
        match sig {
            SignalingMessage::RequestSession { client_id, request } => {
                let common::SessionRequest { width, height, fps, bitrate, codec, display_id, decode_codecs } = request;
                let (width, height, fps, bitrate) = clamp_stream_request(width, height, fps, bitrate);
                info!(
                    "Session asked by {}: codec={} res={:?}x{:?} fps={:?} bitrate={:?} display={}",
                    client_id, said(&codec), width, height, fps, bitrate, said(&display_id)
                );

                // This client's previous session.
                if close_stream(&mut sessions, &client_id).await {
                    info!("Replacing the previous session of {}", client_id);
                }
                // Wait if the stream was stopped very recently (let encoder release resources)
                let last_stop = LAST_STREAM_STOP_TIME_MS.load(std::sync::atomic::Ordering::SeqCst);
                if last_stop > 0 {
                    let now = get_current_time_ms();
                    let elapsed = now.saturating_sub(last_stop);
                    if elapsed < 1200 {
                        let longest = std::time::Duration::from_millis(1200 - elapsed);
                        let from = std::time::Instant::now();
                        // As long as the encoder is in use. On Windows, where
                        // drivers may hold on to it for longer, all of it.
                        if cfg!(target_os = "windows") {
                            tokio::time::sleep(longest).await;
                        } else {
                            media_hub::all_ended(longest).await;
                        }
                        info!("The previous stream stopped {}ms ago: waited {}ms for its encoder", elapsed, from.elapsed().as_millis());
                    }
                }

                // Initialize bridge session
                let session = match setup_bridge_session(
                    client_id.clone(),
                    agent_tx.clone(),
                    width,
                    height,
                    fps,
                    bitrate,
                    codec,
                    None,
                    display_id,
                    false,
                    None,
                    decode_codecs,
                    // (Not what the browser says: what its device is.)
                    look_only(web.as_deref(), &client_id),
                )
                .await
                {
                    Ok(s) => s,
                    Err(e) => {
                        error!("Failed to setup WebRTC bridge session: {}", said(&e));
                        session_failed(&agent_tx, &client_id);
                        continue;
                    }
                };

                // Not in control any more (revoked, replaced, gone) since it
                // asked; from here on losing it closes the connection at once.
                if let Some(web) = web.as_ref().filter(|_| client_id.starts_with(web::CONN_PREFIX)) {
                    let (pc, input) = (session.peer_connection.clone(), session.input());
                    let runtime = tokio::runtime::Handle::current();
                    let close = queue::closes(input, move || {
                        runtime.spawn(async move {
                            let _ = pc.close().await;
                        });
                    });
                    if !web.controller.attach(&client_id, close) {
                        continue;
                    }
                }

                // Generate SDP Offer
                let offer = match session.peer_connection.create_offer(None).await {
                    Ok(o) => o,
                    Err(e) => {
                        error!("Failed to create SDP Offer: {}", said(&e));
                        session_failed(&agent_tx, &client_id);
                        continue;
                    }
                };

                if let Err(e) = session
                    .peer_connection
                    .set_local_description(offer.clone())
                    .await
                {
                    error!("Failed to set local description: {}", said(&e));
                    session_failed(&agent_tx, &client_id);
                    continue;
                }

                // Send Offer to Client
                let sdp_msg = SignalingMessage::Sdp {
                    target_id: client_id.clone(),
                    sdp: RtcSessionDescription { ty: RtcSdpType::Offer, sdp: offer.sdp },
                };

                // CRITICAL: Store session BEFORE sending the offer to avoid a race
                // condition where the client's SDP answer arrives before the session
                // is stored, causing it to be silently dropped (=> no ICE candidate
                // pairs => connection timeout after ~7s).
                sessions.insert(client_id.clone(), session);
                info!("{} stream session(s) now", sessions.len());

                let _ = agent_tx.send(sdp_msg);
                warn!("[SIGNALING] SDP Offer sent to client: {}", client_id);
            }
            SignalingMessage::Sdp { target_id, .. } if !sessions.contains_key(&target_id) => {
                // Only a client an offer went to answers it.
                warn!("[SIGNALING] Ignoring an SDP answer from {} (no session of its own)", target_id);
            }
            SignalingMessage::Sdp { target_id, sdp } => {
                warn!("[SIGNALING] Received SDP answer from client: {}", target_id);
                if let Some(session) = sessions.get(&target_id) {
                    // Force Level 4.2 in SDP Answer to prevent browser decoder from silently rejecting Level 4.0/4.2 AMF GPU streams.
                    let forced_sdp = sdp
                        .sdp
                        .replace("profile-level-id=42001f", "profile-level-id=42002a")
                        // Same for H.264 High 4:4:4 (YUV 4:4:4 sessions).
                        .replace("profile-level-id=f4001f", "profile-level-id=f4002a");
                    match RTCSessionDescription::answer(forced_sdp.clone()) {
                        Ok(rtc_sdp) => {
                            if let Err(e) = session
                                .peer_connection
                                .set_remote_description(rtc_sdp)
                                .await
                            {
                                error!("[SIGNALING] Failed to set remote description: {}", said(&e));
                            } else {
                                warn!("[SIGNALING] SDP Answer set successfully! WebRTC negotiation in progress.");
                                match bridge::flexfec_in_answer(&forced_sdp) {
                                    Some(pt) => info!("FlexFEC-03 (20%): accepted by the client's answer (payload type {}), the video is protected by forward error correction", pt),
                                    None => info!("FlexFEC-03: not in use (offered only with LUNARIS_FEC=1, and the client has to accept it); lost packets are repaired by NACK"),
                                }
                            }
                        }
                        Err(e) => {
                            error!("[SIGNALING] Failed to parse SDP Answer: {}", said(&e));
                        }
                    }
                }
            }
            SignalingMessage::IceCandidate { target_id, .. } if !sessions.contains_key(&target_id) => {
                debug!("Ignoring an ICE candidate from {} (no session of its own)", target_id);
            }
            SignalingMessage::IceCandidate {
                target_id,
                candidate,
            } => {
                if let Some(session) = sessions.get(&target_id) {
                    let rtc_cand = RTCIceCandidateInit {
                        candidate: candidate.candidate,
                        sdp_mid: candidate.sdp_mid,
                        sdp_mline_index: candidate.sdp_mline_index,
                        username_fragment: candidate.username_fragment,
                        ..Default::default()
                    };
                    if let Err(e) =
                        session.peer_connection.add_ice_candidate(rtc_cand).await
                    {
                        debug!("Failed to add ICE candidate: {}", said(&e));
                    }
                }
            }
            SignalingMessage::EndSession { target_id } => {
                // A client ends its own session only: another one (e.g. a
                // direct connection that only asked for the display list)
                // disconnecting must not cut anyone's stream.
                if !close_stream(&mut sessions, &target_id).await {
                    debug!("Ignoring EndSession from {} (no session of its own)", target_id);
                    continue;
                }
                info!("Session ended by client: {}", target_id);
            }
            SignalingMessage::GetCapabilities { target_id } => {
                info!("Received GetCapabilities request from target: {}", target_id);

                // Looked up at most every few seconds, whoever asks: this
                // loop serves the one in control as well.
                if displays_known.as_ref().is_none_or(|(at, _)| at.elapsed() >= std::time::Duration::from_secs(5)) {
                    let mut displays = Vec::new();
                    match lunaris_media::capture::list_displays_for_capabilities().await {
                        Ok(list) => {
                            for d in list {
                                displays.push(common::DisplayInfoMsg {
                                    id: d.id.clone(),
                                    name: d.name.clone(),
                                    width: d.width,
                                    height: d.height,
                                    refresh_rate: d.refresh_rate,
                                    is_primary: d.is_primary,
                                });
                            }
                        }
                        Err(e) => error!("Failed to list displays: {:?}", e),
                    }
                    displays_known = Some((std::time::Instant::now(), displays));
                }
                let displays = displays_known.as_ref().map(|(_, d)| d.clone()).unwrap_or_default();

                let _ = agent_tx.send(SignalingMessage::CapabilitiesResponse {
                    target_id,
                    displays,
                    host_os: std::env::consts::OS.to_string(),
                });
            }
            _ => {}
        }
    }

    for (client, session) in sessions.drain() {
        info!("Stopping the stream session of {} on agent exit...", client);
        let _ = session.peer_connection.close().await;
    }
}

#[cfg(test)]
mod stream_limit_tests {
    use super::clamp_stream_request;

    #[test]
    fn audit_one_line_and_no_long_one() {
        assert_eq!(super::said("a\nb\u{1b}\u{2028}"), r#""a\nb\u{1b}\u{2028}""#);
        assert!(super::said("é".repeat(10_000)).len() < 700);
        assert_eq!(super::said(Some("h264")), r#"Some("h264")"#);
    }

    #[test]
    fn stream_parameters_are_bounded() {
        assert_eq!(clamp_stream_request(None, None, None, None), (None, None, None, None));
        assert_eq!(
            clamp_stream_request(Some(1920), Some(1080), Some(60), Some(20_000)),
            (Some(1920), Some(1080), Some(60), Some(20_000))
        );
        assert_eq!(
            clamp_stream_request(Some(0), Some(u32::MAX), Some(0), Some(u32::MAX)),
            (Some(64), Some(8192), Some(1), Some(500_000))
        );
        assert_eq!(clamp_stream_request(Some(1365), Some(767), Some(100_000), Some(0)), (Some(1364), Some(766), Some(240), Some(500)));
    }
}

#[cfg(test)]
mod local_services_tests {
    use super::*;

    fn free_port() -> u16 {
        std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port()
    }

    async fn listening(port: u16) -> bool {
        tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_ok()
    }

    async fn until(port: u16, open: bool) {
        for _ in 0..200 {
            if listening(port).await == open {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("port {} is not {}", port, if open { "open" } else { "closed" });
    }

    /// A change from the server starts the listeners again with the new
    /// settings: the old port is freed at once (so the same port can be
    /// taken again), the new one listens.
    #[tokio::test]
    async fn the_listeners_start_again_with_new_settings() {
        let hub = hub::Hub::new();
        let (inbound_tx, _inbound_rx) = mpsc::unbounded_channel::<SignalingMessage>();
        let site = web::open(None).unwrap();
        let mut config = AgentConfig::default();
        config.port = free_port();
        let first = config.port;
        let services = start_local_services(&config, Some(&site), &hub, &inbound_tx);
        until(first, true).await;
        services.stop().await;
        assert!(!listening(first).await, "stopped means the port is free");
        // The same port again (a change that kept it), then another one.
        let services = start_local_services(&config, Some(&site), &hub, &inbound_tx);
        until(first, true).await;
        services.stop().await;
        config.port = free_port();
        let services = start_local_services(&config, Some(&site), &hub, &inbound_tx);
        until(config.port, true).await;
        assert!(!listening(first).await);
        services.stop().await;
        // No list of devices that can be trusted: nothing listens.
        let services = start_local_services(&config, None, &hub, &inbound_tx);
        assert!(services.0.is_empty());
    }

    /// Dropping `run_agent` stops the agent (as the bridge and tests do):
    /// its listeners go with it and free their ports, so the next start can
    /// listen there again.
    #[tokio::test]
    async fn dropped_listeners_free_their_ports() {
        let hub = hub::Hub::new();
        let (inbound_tx, _inbound_rx) = mpsc::unbounded_channel::<SignalingMessage>();
        let site = web::open(None).unwrap();
        let mut config = AgentConfig::default();
        config.port = free_port();
        let direct_port = config.port;
        let services = start_local_services(&config, Some(&site), &hub, &inbound_tx);
        until(direct_port, true).await;
        drop(services);
        until(direct_port, false).await;
        // Taken again by the next start.
        let services = start_local_services(&config, Some(&site), &hub, &inbound_tx);
        until(direct_port, true).await;
        services.stop().await;
    }

    /// The old way in (`/ws/client` with the password, also over plain
    /// `ws://`) is gone from the port.
    #[tokio::test]
    async fn the_port_speaks_tls_only_whatever_the_config_allows() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let hub = hub::Hub::new();
        let (inbound_tx, mut inbound_rx) = mpsc::unbounded_channel::<SignalingMessage>();
        let site = web::open(None).unwrap();
        let mut config = AgentConfig::default();
        config.port = free_port();
        let port = config.port;
        let _services = start_local_services(&config, Some(&site), &hub, &inbound_tx);
        until(port, true).await;
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let request = format!(
            "GET /ws/client?password={} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
            "a-password"
        );
        s.write_all(request.as_bytes()).await.unwrap();
        let mut answer = Vec::new();
        let _ = s.read_to_end(&mut answer).await;
        assert!(!String::from_utf8_lossy(&answer).contains("HTTP/1.1"));
        assert!(inbound_rx.try_recv().is_err());
    }
}
