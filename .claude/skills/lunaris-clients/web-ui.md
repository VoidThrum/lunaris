# Web UI

## App.tsx

One component (no router, no store), state in `useState`. What is shown:

1. `selectedSource` or `selectedHost` set: `StreamPlayer` replaces everything.
2. No `token`: `SetupPage` (server without accounts), else sign-in, with a second step for two-factor.
3. Else the dashboard: tabs `devices`, `users`, `groups`, `turn_servers`, `install_tokens`, `server` (all but the first for administrators).

| Thing | Where |
|---|---|
| Computers | `fetchHosts` every 5 s, `fetchSources` after it; merged into cards by `buildCards` (`computerCards.ts`) |
| One card, several ways to connect | `methodOf`, `pickMethod`, `connectWith` |
| Add / edit a computer | one dialog for install, address and every connector; its fields come from `/api/connectors` |
| Pairing (PIN) | `sourceSetup`, asked once a second, cancelled on close and `pagehide` |
| Stream settings | defaults and per computer (`streamPrefs.ts`); only differences are kept |
| Native client | `openInDesktopApp`: ticket, then `lunaris://connect?...`; a new parameter also goes into `deeplink.rs` |
| Newer build of the page | `freshPage.ts`: reloads, never during a session |

- `userRole` only hides things. The server decides.
- Server address: `getBackendHost`, `getBackendProtocol` (also in `StreamPlayer.tsx`: two copies). Never build a URL without them; ids go through `encodeURIComponent`.
- A 401 calls `handleLogout`. Errors of writes through `writeErrorText` (JSON or plain text).
- Older servers answer 404 for newer endpoints: treat as "not there".
- Settings are `localStorage` keys `lunaris_*`: rename only with a migration. Storage can throw (private mode).
- Pages hold a token in `localStorage`: no third-party scripts, no raw HTML.

## CSS (App.css, 5700 lines)

- Two layers: old rules first, then "Modern refresh" at about line 3290, which overrides them. Find ALL rules of a class before changing one; the last wins.
- Colours only by the tokens at the top (`--bg`, `--surface`, `--text`, `--accent`, ...). Old names (`--bg-primary`, `--accent-cyan`) are aliases.
- A token has FOUR places: `:root` (dark), `prefers-color-scheme: light`, `data-theme="light"`, and `.stream-container.is-live` (always dark). The same tokens are in `client-qml/qml/Theme.qml`.
- Transparent colours: `rgb(var(--ink-rgb) / 0.08)`.
- Widths in use: 1024, 900, 768, 720, 640, 480, 400 px. Phones have their own stream controls (sheet, key bar).
- Keep `prefers-reduced-motion` and `:focus-visible`.

## Texts

`t('English %1', arg)`. English and Vietnamese in one file; changing the language reloads the page. Texts of the server and agent are translated by their English text: changing a message there loses its translation.

## Check in a browser

Dark, light, live stream; a phone width; as administrator and as a user without rights; Vietnamese.
