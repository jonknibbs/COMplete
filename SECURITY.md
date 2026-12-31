# Security policy

## Supported versions

Only the latest release on the [releases page](https://github.com/jonknibbs/COMplete/releases)
gets fixes. Please check a problem against it, or against `main`, before reporting it.

## Reporting a problem

Please report a vulnerability privately rather than in a public issue: use
**[Report a vulnerability](https://github.com/jonknibbs/COMplete/security/advisories/new)** on the
repository's Security tab. Describe what an attacker could do, and include the file, input or steps
that show it, if you can.

This is a hobby project, so there is no fixed response time. You should hear back within two weeks.
Once a fix is released, the advisory is published, crediting you unless you would rather not be named.

## What is in scope

COMplete is a desktop emulator that works offline. The parts that handle input someone else
could have crafted:

- **Files the user opens:** cartridges, save states, soft patches, colour packs, cheat lists and
  images. A file that crashes the app, hangs it, or makes it use unbounded memory is a bug worth
  reporting; one that runs code or reads or writes files it should not is a vulnerability.
- **Link play over the network:** while a player hosts or joins a link session, the other end can
  send link-cable messages (`emulator/crates/gc-link/src/protocol.rs`). Anything beyond spoiling
  that session is a vulnerability.
- **The update check:** the app reads only a version number from GitHub's reply
  (`emulator/crates/gc-desktop/src/update_check.rs`), over HTTPS with the built-in Mozilla root
  certificates. A reply that does more than offer a wrong version is a vulnerability.
- **The homebrew download:** the library's "Get homebrew games" button reads a list from this
  repository and downloads cartridges and colour packs from its owner's GitHub releases
  (`emulator/crates/gc-desktop/src/library/homebrew.rs`), over HTTPS. A list or download that writes
  anywhere but the games and colour pack folders, or replaces a file other than a cartridge with
  the same header title (which it first copies), is a vulnerability.
- **Release packages:** a download that differs from what the release workflow built.

Out of scope: what an emulated game does inside the emulated console, and problems that need an
attacker who can already change the user's files or settings.

## Checking a download

Each release from 0.2.2 on includes `SHA256SUMS` and a build provenance attestation. To check
a download:

```sh
sha256sum -c SHA256SUMS --ignore-missing           # the file is the one released
gh attestation verify <file> --repo jonknibbs/COMplete   # GitHub Actions built it from this repo
```

On Windows without `sha256sum`, compare `Get-FileHash <file>` (PowerShell) with the line in
`SHA256SUMS`.
