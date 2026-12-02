# PhoLink

PhoLink lets you control a computer from a web browser on the same LAN or VPN. You install it on the computer you want to control. The other device needs only a browser, and there is no server or account to set up.

> PhoLink is an unofficial, independent fork of [Lunaris](https://github.com/collyn/lunaris) 0.8.10 by Nguyen Tien Huy ([@collyn](https://github.com/collyn)). The original author wrote what makes it work underneath: the screen capture, encoding, streaming, input and the Windows and Linux services. The original author neither releases nor maintains PhoLink.

## Lunaris and PhoLink

[Lunaris](https://github.com/collyn/lunaris) is a remote desktop for many computers and users, with a server that manages them. It works over the Internet, has a native client made for games, and shows computers of other types as well (RDP, VNC, Sunshine, RustDesk). If that is what you need, use Lunaris.

PhoLink is for one person and their own computers on a LAN or VPN. It started from Lunaris 0.8.10 and has gone its own way since.

From Lunaris it has the part that does the hard work: capture and encoding ([lunaris-media](https://github.com/collyn/lunaris-media)), the WebRTC streaming with its pacing and quality control, mouse and keyboard input, the Windows service, the Wayland capture service and the channel between the agent and the window. Most of that code is still the original author's, changed where PhoLink needed it.

PhoLink's own code is the page in the browser, pairing and signing in, the direct connection from the page on GitHub, passkeys, the terminal, the log, devices that only look, waking other computers, receiving files, and nearly all of the window. Lunaris's server, web client, native client, connectors, file transfer and game controllers are not in PhoLink.

| | Lunaris 0.8.12 | PhoLink |
|---|---|---|
| Made for | many computers and users, also games | your own computers |
| To install | server + agent, client optional | one package on the controlled computer |
| Viewer | web, native client | browser |
| Reach | LAN, VPN, Internet (TURN) | LAN, VPN |
| Getting in | account on the server (two-factor possible), direct password, invite link | a device approved at the computer **and** a password, or a passkey |
| Several computers | yes, managed on the server | a list in the browser |
| Users and groups | yes | no |
| Access log | yes, on the server | yes, on the controlled computer |
| Text chat, touch controls for phones | yes | yes |
| Waking a black screen | by itself when a session starts (Linux) | a button |
| Wake-on-LAN | yes | through another PhoLink computer on that network (Linux) |
| Restarting the computer | yes | no |
| Terminal in the browser | no | yes, on Linux, off by default |
| File transfer | yes | small files to the controlled computer (Linux), each accepted there |
| Game controllers | yes | no |
| RDP, VNC, Sunshine, RustDesk | yes | no |
| Updating the agents from the web page | yes | no |
| License | AGPL-3.0-or-later since 0.8.11 | GPL-3.0-or-later |

## Usage

1. Install PhoLink on the computer you want to control, from the [releases](https://github.com/VoidThrum/pholink/releases). On Ubuntu 24.04+, Mint 22+ or Debian 13+: `sudo apt install ./pholink_<version>_amd64.deb`. On Windows, run the `.exe` installer. Nobody has tried the Windows version on a real computer yet.
2. Open PhoLink from the menu and click "Let another device control this computer". Windows asks for an administrator first. The link is now on your clipboard.

   <img src="docs/images/1-ready.png" width="300" alt="The PhoLink window, ready"> <img src="docs/images/2-link.png" width="300" alt="The window after the link is copied">

3. Send the link to the other device by chat or mail and open it there in Chrome. Allow access to the local network if the browser asks. The device then shows six digits.

   <img src="docs/images/3-number.png" width="220" alt="Six digits on the other device">

4. If the window on the first computer shows the same digits, click "Allow" there. Then say on the device that you did and that they were the same.

   <img src="docs/images/4-allow.png" width="300" alt="The window asks whether to allow the device">

The window says who is in control. You can write to that device there, or end its session with "Disconnect".

<img src="docs/images/5-controlled.png" width="300" alt="The window while a device is in control">

After that, open [voidthrum.github.io/pholink](https://voidthrum.github.io/pholink/) on the other device, choose the computer and type its password.

<img src="docs/images/9-computers.png" width="220" alt="The list of computers"> <img src="docs/images/10-password.png" width="220" alt="The page asks for the password">

### A fingerprint in place of the password

On the page on GitHub a device can be remembered for 30 days. Open PhoLink on the controlled computer and, under that device, turn on "Fingerprint in place of the password". Then type the password on the device once with "Remember this device" ticked. The browser makes a passkey, and from then on you choose the computer and touch the sensor (or use the face or the screen lock).

<img src="docs/images/14-remember.png" width="220" alt="The password form offers to remember the device">

One passkey works for all your computers, but each of them has to allow it and counts its own 30 days from the last time the password was typed there. "Disconnect", "Sign out", a new password and turning it off end it at once. A computer also asks for the device's own key, so a passkey that was copied to another phone does not open anything by itself.

The page a computer serves itself at `https://<address>:6868` has no passkeys, because they need a domain name.

### You are told when somebody is in control

When a device takes control, the waves of the PhoLink icon in the tray blink for as long as it lasts, and a yellow banner appears at the top left of the controlled computer's screen. The banner gives the name and the IP address of the device and has a "Disconnect" button. It appears at every connection, goes after 15 seconds or when you close it, and comes back every 15 minutes. PhoLink draws it itself. It is not a desktop notification, so it also appears when those are off.

<img src="docs/images/11-warning.png" width="380" alt="The banner on the controlled computer">

Whoever is in control has the mouse, so they can close the banner too. The icon goes on blinking.

The tray icon has to run for this. If you close it, on Linux the agent sends a normal desktop notification instead (with `notify-send`, package `libnotify-bin`), which the desktop may hide; on Windows, and with the system service on Linux, there is none. On Wayland the desktop decides where the banner goes. A locked screen covers it.

### On a phone

Drag one finger to move the pointer and tap to click. The bar at the bottom has the keyboard, the chat and the picture settings. Its ⋮ button switches between touchpad and direct touch, and lists the gestures.

<img src="docs/images/6-phone.png" width="220" alt="A computer controlled from a phone"> <img src="docs/images/7-phone-controls.png" width="220" alt="The controls behind the ⋮ button"> <img src="docs/images/8-phone-chat.png" width="220" alt="The chat on a phone">

The pictures are of an emulated phone and an example computer ([how they are made](docs/images/make/run.sh)).

### A terminal in the browser (Linux)

A device can open a shell of the controlled computer as text, which is easier to use on a phone than the picture of a terminal window. It is off for every device.

1. On the controlled computer, open PhoLink and find the device in the list. Under "Terminal", choose "Ask each time" or "Always" and confirm. You can only allow more while nobody is in control. "Always" also works while nobody is at the computer, so use it for your own devices.

   <img src="docs/images/17-terminal-allow.png" width="300" alt="The device in the list, with the terminal choices off, ask each time and always">

2. On the other device, connect as usual and press the terminal button in the bar.

   <img src="docs/images/18-terminal-button.png" width="300" alt="The bar on a phone, with a ring around the terminal button">

3. If you chose "Ask each time", the controlled computer asks. Click "Accept" there with the mouse within 30 seconds. With "Always" nothing is asked.

   <img src="docs/images/20-terminal-waiting.png" width="220" alt="The phone waits for the terminal to be allowed"> <img src="docs/images/19-terminal-ask.png" width="300" alt="The window asks whether to allow the terminal">

4. Type in the terminal. The row at the bottom has the keys a phone lacks, and "Compose" lets you write a whole text before you send it. "Close" only hides the terminal; "End" ends the shell.

   <img src="docs/images/12-terminal.png" width="220" alt="A terminal on a phone"> <img src="docs/images/13-terminal-window.png" width="300" alt="The window while a terminal is open">

It is an ordinary shell of the user PhoLink runs as. You can run any program in it. PhoLink does not read or type anything there by itself, and knows nothing of what you run.

While a terminal is open, the window says so and shows what is on it, and you can close it there. "Disconnect", removing the device, the end of the session and another device taking over kill the shell and what it started. After a lost connection the shell waits two minutes. The session ends after 30 minutes without input, also while a program in the terminal is still busy.

With the packaged service the shell runs in a cgroup of its own, and closing it kills everything in it at once, also what was started with `sudo`. So do not run a long upgrade in it without zellij or tmux (below): a lost connection would cut it off after two minutes.

Programs started through a service such as Docker or `systemd-run`, or moved to another cgroup, keep running after the shell is closed. Without a cgroup, so do programs that run as root, and programs that hide their environment and leave the session.

A terminal is offered only where your login shell is listed in `/etc/shells`, and never to the account of `pholink-system`.

A zellij or tmux session that was started elsewhere outlives it, too. For long work, start the session in a terminal on the computer itself and attach to it here (`zellij attach <name>`): what runs in it goes on when the phone is gone. A session that is started inside this terminal ends with it. This also means that "Disconnect", removing the device and a new password do not stop what was typed into such a session. If you suspect somebody else used it, end it as well (`zellij kill-session <name>`, `tmux kill-session -t <name>`).

### A device that may only look

When a device asks to be paired, choose "Allow, only to look" in the window, or run `pholink pair --view`. A device that is paired already has "Only look" in the list of devices; what it has open ends at once.

Such a device sees the screen and can chat. The controlled computer ignores its mouse and keyboard and gives it no clipboard, sound, terminal or wake button, and it always signs in with the password. It cannot take over from a device that controls, and a device that controls takes over from it without a question. Only one device at a time can watch or control, so nobody else gets in while it watches.

To let it control again, remove it and pair it anew. A PhoLink older than 0.9.8 does not know such devices and refuses them, so going back to an older version does not let them control.

### Turning on a computer that is off

Say B is off and A, another PhoLink computer on the same network, is running. On A, open PhoLink and turn on "Wake other computers" under Settings (or `pholink set wake-others on`). Sign in once to B while it runs, so that the browser learns its network cards, and once to A, so that it learns that A wakes others.

After that, when you choose B on the [PhoLink page](https://voidthrum.github.io/pholink/) and it does not answer, the page offers "Turn on through A". You sign in to A, and A sends the Wake-on-LAN signal. Nobody takes control of A for this, but A's window shows a notice and its log gets a line.

B needs Wake-on-LAN turned on in its BIOS and its network card, and usually a cable. A takes nothing but hardware addresses from the browser, and sends only to the private networks of its own network cards. Both computers have to run Linux for now. A test saw the signal leave A; nobody has woken a real computer with it yet.

### Sending a file to the computer (Linux)

Turn on "May send files" for a device in the window. While that device controls the computer, "Send a file" is in the ☰ menu. The person at the computer sees the name, the size and the device, and accepts each file with the mouse. If nobody is there, no file arrives. While the question is up, the remote mouse and keyboard do nothing.

The file goes to `Downloads/PhoLink` in the home folder, under its name or that name with a number. It is readable by that user only and is not opened. A file can be up to 50 MB, at most 20 files arrive in an hour, and PhoLink leaves at least 500 MB of the disk free. A file that does not arrive whole is deleted.

A device cannot list, read or delete anything this way. `Downloads` has to be a real folder in the home folder; a link is refused. The system service has no files.

### The log

"Log" in the window, or `pholink log`, lists who was paired, signed in, controlled or only watched and for how long, wrong passwords, opened terminals, received files, computers that were woken, and changes of what a device may do. It is kept for 90 days at most and can only be read on that computer. What was typed, chatted, copied or run in a terminal is not in it.

Whoever controls the computer can change these files, so they show you what happened but prove nothing.

### The screen is black

A computer that switched its screen off often shows a black picture, or none, until somebody presses a key there and the picture is fetched again. "Wake the screen", at the top of the "Send keys" menu and offered over a black picture, does both: it presses Shift, moves the pointer by one pixel, and gets the picture anew without reloading the page. It tries three times. You can also send any key from the menu and then press F5.

It does not unlock the computer, and it cannot wake one that is asleep.

<img src="docs/images/15-wake.png" width="220" alt="A black picture, with the button that wakes the screen"> <img src="docs/images/16-keys.png" width="220" alt="The menu that sends keys">

### Sending keys

The "Send keys" menu has the keys and combinations that a browser keeps for itself or a phone does not have, such as Ctrl+Alt+Del, Alt+Tab, the Windows key, F1 to F12 and the Linux consoles. You can put your own together and save them in the browser. Those that close or lock something ask for a second press. On Windows, Ctrl+Alt+Del from here does not reach the security screen.

### If something does not work

If the computer's address changes, click "Copy" beside "Copy link to new address" in its window and open that link in the paired browser.

If the link does not work in your browser, click "Other ways" in the window. You then use a page that computer A serves itself at `https://<address>:6868`, and compare its certificate once.

| Browser | By link |
|---|---|
| Chrome | works (tried: 156 on Linux) |
| Firefox | does not work (tried: 158); use "Other ways" |
| Chrome on Android | connects (tried over Tailscale); the controls were checked only on an emulated phone |
| Edge, Safari, other browsers on phones | not tried |

PhoLink uses TCP 6868 and UDP 6868-6888. If ufw is on, the window offers to open them, or run `sudo ufw allow pholink`. On Windows the installer opens them for private and domain networks only, so a Wi-Fi marked "Public" stays closed.

| Command | What it does |
|---|---|
| `pholink pair` | add a device by a link (`--code`, `--link`: for the page the computer serves itself) |
| `pholink devices`, `revoke <id>` | list, remove devices |
| `pholink address` | a link that tells a paired browser the new address |
| `pholink password [--random]` | change the password, sign every device out |
| `pholink status` | addresses and state |
| `pholink set clipboard on` | share the clipboard (off by default) |

The page and the window are in English and Vietnamese, depending on the language of the browser and the system.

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

Video and input go directly between the two computers.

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

GitHub serves the page. The browser then connects to computer A over the LAN or VPN; GitHub does not see the link's secret, the password or the session.

### What voidthrum.github.io/pholink does

The page is the viewer: it shows computer A's screen in your browser and sends your mouse and keys to it. It is the files in [agent/src/web/page](agent/src/web/page), published by [this workflow](.github/workflows/pages.yml), and it has no server of its own.

It never asks for a Google, GitHub or Microsoft account. The only password it asks for is the PhoLink password that was set on computer A. That password is sent to computer A only, and the page does not save it (your browser may offer to). It has no ads or trackers.

The browser keeps the names and addresses of the computers you added, and one key for each. The key cannot be exported. GitHub sees your IP address when the page loads, as any website does.

Before you type a password, check that the address is `voidthrum.github.io/pholink`. If you would rather not use the page on GitHub, click "Other ways" in the window: computer A then serves the same page itself.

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

Only one device controls the computer at a time. If a second one tries, the person at computer A is asked. Removing a device or changing the password ends its session immediately.

## Security

To get in, a device has to be approved at the computer, and the person has to know the password. There are two exceptions: the first sign-in after pairing by a link asks for no password, and a device you allowed a passkey uses that for 30 days.

PhoLink accepts connections from LAN and VPN addresses only and encrypts all of them. Do not open its ports to the Internet.

Whoever has an unused link can ask to be let in for ten minutes. Send it only to your own device, and click "Allow" only if both screens show the same six digits.

The link opens a page on GitHub Pages. Anyone who takes over GitHub or the account that owns this repository could change that page and misuse the session of a person who opens it. "Other ways" avoids GitHub.

Both the digits and everything the browser signs later rest on one pairing: the link's certificates, the browser's key, and a random number from each side, of which the computer commits to its own first. Somebody who can change the link on its way has one guess in a million. Devices that were paired before 0.9.6 do not have this. Pair them again: the old link could be relayed, and both screens would have shown the same digits.

A passkey does not protect against a changed page: that page can wait until you touch the sensor and then use your session, or register a key of its own in place of yours when you type the password. It keeps out somebody who has your device but not your finger or screen lock.

The session of the page on GitHub belongs to the browser's key. Its token alone, taken out of the page, opens nothing.

On Wayland the desktop asks the person at the computer before the screen is shown. A root service that avoids the question comes with the package and is off; [its page](docs/linux-capture-service.md) says how to turn it on, and what it lets other programs of the same user do. X11 does not need it.

The page that computer A serves has a self-signed certificate, so the browser warns you the first time. You compare the fingerprint before a link is made. If the browser warns you again later, stop, and do not type the password.

Some other things to know:

- A terminal that is set to "Always" lets that device run any command as the computer's user. Stealing the device and knowing the password is then enough.
- Whoever is in control can do anything the person at the computer can, including adding devices.
- On Windows the service that runs as SYSTEM also serves the port. Separating the two is not done yet.
- PhoLink does not update itself. There is no release signing key yet.

The design is described, in Vietnamese, in [`docs/superpowers/specs`](docs/superpowers/specs/2026-11-30-pholink-easy-design.md).

To report a vulnerability, see [SECURITY.md](SECURITY.md).

## Building

For Linux, run `scripts/packaging/linux/build-packages.sh <output dir>` in an `ubuntu:24.04` container. For Windows, start the Build workflow by hand. [`lunaris-build-test`](.claude/skills/lunaris-build-test/SKILL.md) has the details.

## Origin and credits

| | |
|---|---|
| Original project | [Lunaris](https://github.com/collyn/lunaris) |
| Original author | Nguyen Tien Huy ([@collyn](https://github.com/collyn)) |
| Capture and encoding | [lunaris-media](https://github.com/collyn/lunaris-media), same author, revision `1dc3e66` (GPL-3.0-or-later), kept in [media](media) with security fixes ([what was changed](media/PHOLINK.md)) |
| Forked from | Lunaris 0.8.10, commit [`6f588f2`](https://github.com/collyn/lunaris/commit/6f588f20d3977396477e33369c940fcff698a624), modified since 2026-11-29 |
| Fork by | [VoidThrum](https://github.com/VoidThrum), with the help of an AI assistant |
| License | GPL-3.0-or-later, the license of Lunaris 0.8.10: [LICENSE](LICENSE). Nothing from later, AGPL-licensed versions is in here |
| Copyright | Lunaris and lunaris-media: © 2026 Nguyen Tien Huy. The changes and additions of PhoLink: © 2026 VoidThrum |

The repository keeps the original author's commit history. Please report problems with PhoLink here, and do not send them to the original author.

Thanks to Nguyen Tien Huy, and to the projects Lunaris builds on: [RustDesk](https://rustdesk.com/), [Sunshine](https://github.com/LizardByte/Sunshine), [Moonlight](https://moonlight-stream.org/). [THIRD-PARTY-NOTICES](scripts/packaging/THIRD-PARTY-NOTICES.md) lists the bundled components and ported code.
