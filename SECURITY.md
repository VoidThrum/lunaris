# Security policy

PhoLink gives full control of a computer, so please report anything that weakens who gets in or what they can do.

## Supported versions

Only the [latest release](https://github.com/VoidThrum/pholink/releases) gets security fixes. There are no fixes for older versions: install the new one. PhoLink does not update itself, so watch the releases of this repository if you use it.

The Windows version is experimental: it has never run on a real computer. Releases before 0.9.5 were pre-releases.

## Reporting a vulnerability

Use [Report a vulnerability](https://github.com/VoidThrum/pholink/security/advisories/new) on the Security tab. The report is private: only you and the maintainer see it.

If that page is not available to you, contact [@VoidThrum](https://github.com/VoidThrum) and ask for a private way to report it. Do not post the details in public (pull requests, commits, forks) before there is a fix.

Please include:

- the version (`pholink --version`) and the operating system
- what somebody can do with it, and what they need first (the same network, a paired device, the password, an account on the computer)
- the steps, or a small program that shows it
- logs, with passwords, links and addresses taken out

There is no promised response time and no reward. A confirmed problem is fixed in a new release, whose notes say what it was.

Test only on computers that belong to you, or whose owner agreed. Do not test against the page on GitHub or other people's computers.

## What counts

Examples of what to report:

- getting in without a device approved at the computer, or without the password (the first sign-in right after pairing by a link is meant to need none, and a passkey allowed at the computer stands in for it for 30 days)
- using a passkey without its person being verified, after it ended, or at a computer that did not allow it; using a session's token without the browser's key
- controlling, seeing or listening after the device was removed, the password was changed, or "Disconnect" was clicked
- reading the password, a link's secret or the session, or sending them to another computer
- opening a terminal, typing into one or reading one without being the device in control, or without it being allowed at the computer
- a terminal that goes on after "Disconnect", after the device was removed or after its session ended
- taking control without the warning on the controlled computer while the PhoLink icon is running
- a device that was paired only to look getting its mouse, keys, clipboard or sound through, opening a terminal, or sending a file
- a file that arrives without being accepted at the computer, lands outside `Downloads/PhoLink`, or replaces a file that was there
- making a computer send Wake-on-LAN packets while "Wake other computers" is off, or to anything but the private networks of its own network cards
- a connection from outside the LAN or VPN being accepted
- crashing PhoLink, or locking its owner out, from the network
- a user of the computer who is not its administrator managing the Windows service's devices or password
- the page at `voidthrum.github.io/pholink` sending something to GitHub or anyone else, or running code from elsewhere
- a problem in the packages, the build or the published files

These are known limits, described in the [README](README.md):

- whoever controls the computer has its mouse and keyboard, and can do what its user can, including closing the warning or PhoLink itself
- a device that is allowed a terminal can run any command as the computer's user, and start programs that outlive the terminal: through a service (Docker, `systemd-run`), in another cgroup, inside a zellij or tmux session that was started elsewhere, or, where the shell has no cgroup of its own, as root or by leaving the session and hiding their environment
- whoever can publish to this repository can change the page on GitHub; "Other ways" in the window avoids it
- a changed page can use the session of a person who signs in there, and register a passkey of its own when the password is typed
- a device that was paired before 0.9.6 keeps that pairing until it is paired again: somebody who could change its link on the way, and was on the same network, may stand in between
- on a LAN, the self-signed page is only safe if the fingerprint is compared
- the warning does not appear on Windows, or with the system service on Linux, while the PhoLink icon is closed
- there is no release signing key yet; releases have checksums and GitHub attestations
- opening the ports to the Internet is not supported

## Problems that come from Lunaris

PhoLink is an unofficial fork of [Lunaris](https://github.com/collyn/lunaris). If the problem is also in Lunaris, please report it to its author as well, and privately. The author of Lunaris does not maintain PhoLink, so do not report problems there that exist only here.
