# Lunaris Mini

**Control a computer from a web browser, on the same LAN or VPN.** Install it only on the computer you want to control. No server, no accounts.

> **This is an unofficial fork of [Lunaris](https://github.com/collyn/lunaris)** by **Nguyen Tien Huy ([@collyn](https://github.com/collyn))**. The foundation (screen capture, encoding, streaming, input, the Windows and Linux services) is the original author's work. This version is heavily modified, and is neither released nor maintained by the original author. For the full-featured product, use [the original](https://github.com/collyn/lunaris).

## Why a mini version

The original Lunaris is a complete system: a central server, many computers and users, a native client, file transfer, chat, game controllers, connections to RDP, VNC, Sunshine and RustDesk, and access over the Internet. Mini keeps one job:

- **One package.** No server, agent or client to understand.
- **The browser is the viewer.** Nothing to install on the controlling side.
- **LAN and VPN only.** No Internet access, no service in between.
- **Security first.** Knowing the address, or the password, is not enough to get in.
- **Little to configure, and smooth.** The original's streaming path is kept.

| | Lunaris | Lunaris Mini |
|---|---|---|
| To install | server + agent, client optional | one package on the controlled computer |
| Viewer | web, native client | browser |
| Reach | LAN, VPN, Internet (TURN) | LAN, VPN |
| Getting in | account on the server, or a direct password | a device approved at the computer **and** a password |
| Many computers, users, groups | yes | no |
| File transfer, chat, game controllers | yes | no |
| RDP, VNC, Sunshine, RustDesk | yes | no |

## How it works

```mermaid
flowchart LR
    subgraph B["Computer B: controls"]
        BR["Browser<br/>(nothing installed)"]
    end
    subgraph A["Computer A: controlled, runs Lunaris Mini"]
        WEB["Web page and sign-in<br/>HTTPS 6868"]
        CORE["Screen capture, GPU encoding,<br/>mouse and keyboard"]
        WIN["Window at the computer:<br/>add, approve, disconnect"]
        WEB --- CORE
        WIN -- "local channel" --- WEB
    end
    BR -- "HTTPS / WSS, TCP 6868" --> WEB
    BR <-- "WebRTC: video, sound, mouse, keyboard<br/>UDP 6869-6888" --> CORE
```

Video and input go directly between the two computers, through no server.

### Adding a device (once per browser)

```mermaid
sequenceDiagram
    actor P as Person at computer A
    participant A as Lunaris Mini (A)
    participant B as Browser (B)
    P->>A: Add a device
    alt Both on the same Tailscale account (A runs Linux)
        A-->>P: Single-use link
    else Over the LAN
        P->>B: Open A's address
        B-->>P: SHA-256 fingerprint, from the browser's certificate window
        P->>A: Paste it, a link is made only if it matches
        A-->>P: Single-use link
    end
    P->>B: Send the link and open it
    B->>B: Make a key that cannot leave the browser
    B->>A: Secret from the link + public key
    A-->>P: 6 digits
    B-->>P: 6 digits
    P->>A: Allow, if they are the same
    Note over A,B: Tailscale: signed in. LAN: type the password.
```

### Every time after that

```mermaid
sequenceDiagram
    participant B as Paired browser
    participant A as Computer A
    B->>A: Open https://IP:6868
    A-->>B: Single-use nonce
    B->>A: Signature by the device's key + password
    A->>A: Check the signature, then the password (Argon2id)
    A-->>B: Session (30 min idle, 12 h at most)
    B->>A: Ask for control
    A-->>B: Video and sound
    B->>A: Mouse and keyboard
```

One device controls at a time; a second one has to be allowed by the person at computer A. Removing a device or changing the password cuts a running session at once.

## Usage

1. **Install on the computer to control**, from the [releases](https://github.com/VoidThrum/lunaris-mini/releases). Linux (Ubuntu 24.04+, Mint 22+, Debian 13+): `sudo apt install ./lunaris-mini_<version>_amd64.deb`. Windows: the `.exe` installer (**not tried on a real computer yet**).
2. **Open Lunaris Mini** from the menu, choose **Add a device** and follow the steps. On Windows, in a terminal as administrator: `lunaris-mini --system pair --link`.
3. **From then on:** open the page on the other computer, type the password, control.

Firewall: TCP 6868 and UDP 6869-6888 (Linux with ufw: `sudo ufw allow lunaris-mini`).

| Command | What it does |
|---|---|
| `lunaris-mini pair [--link]` | add a device by a code, or by a link |
| `lunaris-mini devices`, `revoke <id>` | list, remove devices |
| `lunaris-mini password [--random]` | change the password, sign every device out |
| `lunaris-mini status` | addresses and state |
| `lunaris-mini set clipboard on` | share the clipboard (off by default) |

The web page is in Vietnamese only for now; the window follows the system's language (English or Vietnamese).

## Security

- Getting in takes **a device approved at the computer** and **the password**. One exception: the first sign-in right after pairing by a link over Tailscale asks for no password.
- LAN and VPN addresses only, HTTPS only. **Do not open the ports to the Internet.**
- The certificate is self-signed, so browsers warn the first time. On a LAN its fingerprint is compared before there is a link. If the browser warns **again** after that, or on a paired device: stop, and do not type the password.
- Whoever is in control can do what the person at the computer can, including adding devices.
- Windows: the web port is served by the service that runs as SYSTEM (not separated yet).
- There is no signing key yet, so there are no automatic updates.

Design and limits (in Vietnamese): [`docs/superpowers/specs`](docs/superpowers/specs/2026-11-29-lunaris-mini-design.md).

## Building

Linux: `scripts/packaging/linux/build-packages.sh <output dir>` in an `ubuntu:24.04` container. Windows: the **Build** workflow, started by hand. Details: [`lunaris-build-test`](.claude/skills/lunaris-build-test/SKILL.md).

## Origin and credits

| | |
|---|---|
| Original project | [Lunaris](https://github.com/collyn/lunaris) |
| Original author | Nguyen Tien Huy ([@collyn](https://github.com/collyn)) |
| Capture and encoding | [lunaris-media](https://github.com/collyn/lunaris-media), same author, used unmodified |
| Forked from | Lunaris 0.8.10, commit [`6f588f2`](https://github.com/collyn/lunaris/commit/6f588f20d3977396477e33369c940fcff698a624), modified since 2026-11-29 |
| Mini version by | [VoidThrum](https://github.com/VoidThrum), with the help of an AI assistant |
| License | GPL-3.0-or-later, the same as the original: [LICENSE](LICENSE) |

The original author's commit history is kept in this repository. Please **do not report problems of Lunaris Mini to the original author**.

Thanks to Nguyen Tien Huy, and to the projects Lunaris builds on: [RustDesk](https://rustdesk.com/), [Sunshine](https://github.com/LizardByte/Sunshine), [Moonlight](https://moonlight-stream.org/). Bundled components and ported code: [THIRD-PARTY-NOTICES](scripts/packaging/THIRD-PARTY-NOTICES.md).
