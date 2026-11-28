---
name: lunaris-release-security
description: Use when touching updater, signing keys, SHA256SUMS, install scripts (agent.sh, agent.ps1), remote update, release.yml, packaging, download addresses, or before publishing a Lunaris Mini release.
---

# Release and update security

Install scripts run as root / SYSTEM. Address and key are one unit: files come from `VoidThrum/lunaris-mini` and only Mini's key may vouch for them.

## Chain

```
release.yml signs SHA256SUMS (Ed25519, secret LUNARIS_RELEASE_SIGNING_KEY)
  -> updater/src/verify.rs  RELEASE_SIGNING_PUBLIC_KEY_B64
  -> agent/src/remote_update.rs   fetch_verified
  -> server/src/install/sums.rs   verified_sums, release_key_spki_b64
       -> rendered into agent.sh / agent.ps1 as pinned SHA-256
```

## Before editing

- Read the current key line in `verify.rs`. `PLACEHOLDER_PUBLIC_KEY` means nothing installs until Mini has its own key: intended. Never restore the original project's key.
- Check that `VoidThrum/lunaris-mini` exists before relying on an address.
- `release.yml` is started by hand only.
- `docs/release-signing.md` may still name `collyn/lunaris`: use Mini's repository in its commands.

## Rules

| Case | Must |
|---|---|
| Signature cannot be checked (no key, no OpenSSL 3, offline, no pin) | Stop. HTTPS alone is never enough |
| Address changes | Key changes in the same commit, or is the placeholder |
| Setting a real key | One line, exactly `pub const RELEASE_SIGNING_PUBLIC_KEY_B64: &str = "<44 chars>";` (release.yml reads it with sed) |
| Signed list | First line `# lunaris <version>` is checked, no downgrade |
| Private key | Made by the user, outside the repository, never read by an agent |
| Publishing, pushing tags, running the workflow, secrets | Only when the user asks for it |

## Check

`cargo test --locked -p updater -p server`, `bash -n server/src/install/agent.sh`, agent `remote_update` tests when it builds. Also `git grep -n "collyn/lunaris"`: credits, `lunaris-media` and notices stay; download and update addresses must not be among them.

## License

GPL-3.0-or-later; keep LICENSE, copyrights, credits and THIRD-PARTY-NOTICES. `agent/src/rustdesk.rs` says it is ported from AGPL-3.0 code: ask the user before a release that contains it or any other port of it.
