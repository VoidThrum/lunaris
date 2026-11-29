# PhoLink

**Control a computer from a web browser, on the same LAN or VPN.** Install it only on the computer you want to control. No server, no accounts.

> **This is an unofficial fork of [Lunaris](https://github.com/collyn/lunaris)** by **Nguyen Tien Huy ([@collyn](https://github.com/collyn))**. The foundation (screen capture, encoding, streaming, input, the Windows and Linux services) is the original author's work. This version is heavily modified, and is neither released nor maintained by the original author. For the full-featured product, use [the original](https://github.com/collyn/lunaris).

## Why a mini version

The original Lunaris is a complete system: a central server, many computers and users, a native client, file transfer, chat, game controllers, connections to RDP, VNC, Sunshine and RustDesk, and access over the Internet. Mini keeps one job:

- **One package.** No server, agent or client to understand.
- **The browser is the viewer.** Nothing to install on the controlling side.
- **LAN and VPN only.** No Internet access, no service in between.
- **Security first.** Knowing the address, or the password, is not enough to get in.
- **Little to configure, and smooth.** The original's streaming path is kept.

| | Lunaris | PhoLink |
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
    subgraph A["Computer A: controlled, runs PhoLink"]
        WEB["Pairing and sign-in<br/>port 6868"]
        CORE["Screen capture, GPU encoding,<br/>mouse and keyboard"]
        WIN["Window at the computer:<br/>add, approve, disconnect"]
        WEB --- CORE
        WIN -- "local channel" --- WEB
    end
    PAGE["voidthrum.github.io/pholink<br/>(static page, GitHub Pages)"] -- "HTTPS: the page only" --> BR
    BR -- "WebTransport UDP 6868, or HTTPS TCP 6868" --> WEB
    BR <-- "WebRTC: video, sound, mouse, keyboard<br/>UDP 6869-6888" --> CORE
```

Video and input go directly between the two computers, through no server.

### Adding a device (once per browser)

```mermaid
sequenceDiagram
    actor P as Person at computer A
    participant A as PhoLink (A)
    participant B as Browser (B)
    P->>A: Let another device control this computer
    A-->>P: Single-use link, copied
    P->>B: Send the link and open it
    Note over B: Page from voidthrum.github.io/pholink. What is after # in the link stays in the browser:<br/>A's address, the fingerprint of its certificate, a secret
    B->>A: Connect directly (WebTransport). The browser itself refuses any other certificate
    B->>B: Make a key that cannot leave the browser
    B->>A: Secret from the link + public key
    A-->>P: 6 digits
    B-->>P: 6 digits
    P->>A: Allow, if they are the same
    Note over A,B: Signed in
```

GitHub only serves the page. The connection goes straight from the browser to computer A, over the LAN or VPN, and nothing about it is sent to GitHub.

### Every time after that

```mermaid
sequenceDiagram
    participant B as Paired browser
    participant A as Computer A
    B->>A: Open voidthrum.github.io/pholink, choose the computer: connect directly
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

1. **Install on the computer to control**, from the [releases](https://github.com/VoidThrum/pholink/releases). Linux (Ubuntu 24.04+, Mint 22+, Debian 13+): `sudo apt install ./pholink_<version>_amd64.deb`. Windows: the `.exe` installer (**not tried on a real computer yet**).
2. **Open PhoLink** from the menu and click **Let another device control this computer**. The link is copied. (Windows asks for an administrator first.)
3. **Send the link to the other device** (chat, mail), open it there in Chrome or Edge, and click **Allow** back at the computer.
4. **From then on:** open [voidthrum.github.io/pholink](https://voidthrum.github.io/pholink/) there, choose the computer, type the password.

The first time, the browser asks whether the page may access your local network: allow it. Browsers in which the link does not work: **Other ways** in the window makes one for the page computer A serves itself (`https://<address>:6868`), which needs the certificate compared once.

| Browser | By link |
|---|---|
| Chrome, Edge (from 2025 on) | yes; tried: Chrome 156 on Linux |
| Firefox | no (tried: 158), use **Other ways** |
| Safari | not tried |

Firewall: TCP 6868 and UDP 6868-6888. Linux with ufw: the window offers to open it, or `sudo ufw allow pholink`.

| Command | What it does |
|---|---|
| `pholink pair` | add a device by a link (`--code`, `--link`: for the page the computer serves itself) |
| `pholink devices`, `revoke <id>` | list, remove devices |
| `pholink password [--random]` | change the password, sign every device out |
| `pholink status` | addresses and state |
| `pholink set clipboard on` | share the clipboard (off by default) |

The page and the window are in English and Vietnamese, following the browser and the system.

## Security

- Getting in takes **a device approved at the computer** and **the password**. One exception: the first sign-in right after pairing by a link asks for no password.
- LAN and VPN addresses only, encrypted only. **Do not open the ports to the Internet.**
- A link is as good as a key for ten minutes, until it is used: send it to nobody else, and allow only when the six digits are the same.
- The page comes from GitHub Pages: whoever controls GitHub, or the account this repository belongs to, could change it and use the session of who opens it. If you do not want to trust that, use **Other ways**, which needs nothing outside the two computers.
- The page computer A serves itself has a self-signed certificate, so browsers warn the first time, and its fingerprint is compared before there is a link. If the browser warns **again** after that: stop, and do not type the password.
- Whoever is in control can do what the person at the computer can, including adding devices.
- Windows: the web port is served by the service that runs as SYSTEM (not separated yet).
- There is no signing key yet, so there are no automatic updates.

Design and limits (in Vietnamese): [`docs/superpowers/specs`](docs/superpowers/specs/2026-11-30-pholink-easy-design.md).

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

The original author's commit history is kept in this repository. Please **do not report problems of PhoLink to the original author**.

Thanks to Nguyen Tien Huy, and to the projects Lunaris builds on: [RustDesk](https://rustdesk.com/), [Sunshine](https://github.com/LizardByte/Sunshine), [Moonlight](https://moonlight-stream.org/). Bundled components and ported code: [THIRD-PARTY-NOTICES](scripts/packaging/THIRD-PARTY-NOTICES.md).
