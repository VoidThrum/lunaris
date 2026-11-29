# Release signing

PhoLink has no release signing key and does not update itself. `updater/src/verify.rs` holds a placeholder (`UNSET-RELEASE-SIGNING-PUBLIC-KEY`) in place of a public key, and a build with the placeholder installs no update. The release workflow does not sign `SHA256SUMS`.

Until there is a key, people check a download with the checksums on the release page, or with GitHub's attestation, which names the commit and workflow that built the file:

```sh
sha256sum --ignore-missing -c SHA256SUMS
gh attestation verify <file> --repo VoidThrum/pholink
```

## Rules for a future key

The key is Ed25519. The maintainer makes it on a trusted computer, outside the repository, and keeps the private half offline. It is never committed, and no agent reads it. The key of the original Lunaris project must not be used here.

`updater/src/verify.rs` expects `SHA256SUMS.sig` to be a raw 64-byte signature over the exact bytes of `SHA256SUMS`, and the first line of that list to name the version. The name in that line is checked there too, so that an old signed list cannot be published again under a newer tag.
