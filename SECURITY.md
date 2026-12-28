# Security

This program edits `HKLM`, changes service start types, and runs a background service as
LocalSystem that accepts commands over a named pipe. A great deal of malware fits the same
description, so the security properties are written down here.

## Reporting a vulnerability

Use **[GitHub's private vulnerability reporting](https://github.com/rA9-001/Nostos/security/advisories/new)**.
It is on for this repository, so a report is visible only to the maintainers until it is fixed.

Please do not open a public issue for anything that would let one user of a machine gain
privilege over another, or let a remote party reach the control pipe.

There is no bounty. This is a hobby project maintained by one person; expect a first response
within a week.

## The parts worth attacking

These are the places where a mistake would matter most:

| Where | Why |
| --- | --- |
| `crates/service/src/control_pipe_server.rs` | An unprivileged caller talking to a LocalSystem process. Requests are size-capped, remote clients are rejected, and `access_rules` builds the pipe's DACL from an explicit SID list. A broad group there would be a local privilege escalation. |
| `crates/system/src/service_control/service_configuration.rs` | Reads and writes that SID list, `service.json`. |
| `crates/core/src/updates/release_integrity.rs` | Decides whether downloaded code is installed. |
| `crates/system/src/updates/update_installer.rs` | Unpacks an archive and replaces executables. |
| `crates/service/src/apply_update.rs` | Runs elevated and overwrites an installation directory. |
| `crates/service/src/self_updater.rs` | The service downloading and installing a release over itself, on a request from the pipe. |
| `crates/app/src/startup/embedded_service.rs` | Runs elevated, writes the service to `C:\Program Files\Nostos` and registers it. |
| `crates/games/src/nvidia/nv_api.rs` | Calls into `nvapi64.dll` through function pointers, with structure layouts written out by hand. The DLL is loaded from System32 only, so a planted copy beside the executable is never picked up. |

`unsafe` is used to call Windows and that DLL. `crates/core`, `crates/checks` and `crates/tweaks`,
which decide what happens to the machine, contain none.

## Deliberate properties

These are design commitments. A change that breaks one is a bug even if everything still works.

**Nothing touches a running process.** No kernel driver, no DLL injection, no API hooking, no
reading or writing another process's memory. Every change goes through documented Win32 APIs from
outside. This is why the program is safe to run alongside anti-cheat software, and it is not
negotiable for a performance gain.

**The control pipe is never opened to a broad group.** Not `Users`, not `Authenticated Users`,
not `Everyone`. The DACL holds SYSTEM, Administrators and the SIDs recorded at install time, which
is the account that installed it. Anything else would hand every account on the machine a way to
rewrite `HKLM`.

**The app never elevates itself.** The manifest of all three programs is `asInvoker`
(`tools/windows_resource.rs`) and stays that way. When something needs administrator rights, a
separate process gets them, behind a UAC prompt, for that one job:

- setting up, repairing or replacing the background service;
- applying an update to a folder installation whose service is too old to do it itself;
- **Remove Nostos from this PC**, for the service and the data folder;
- updating programs through winget that are installed for every user, one prompt for all of them.

Uninstallers of other programs bring their own prompt.

**The service does not watch what you run.** It never enumerates processes and never reacts to a
game starting. A LocalSystem process that watches your programs is hard to tell apart from
something malicious, and the feature is not worth that.

**Every change is captured before it is made.** The prior value is journaled to disk before the
machine is touched, so a crash mid-apply still leaves **Revert everything** able to undo it.

**Nothing is undone automatically.** No timer reverts changes. What the program applies stays
applied until a person reverts it.

## Updates

The updater fetches and installs code, and some of that code runs as LocalSystem, so here is what
protects it.

Each release publishes `SHA256SUMS.txt` and `SHA256SUMS.txt.sig`, an ECDSA P-256 signature over
that file's exact bytes. The public half of the key is compiled into the application. To install
an update, **both** must hold: the signature verifies against that key, and the downloaded
file's SHA-256 matches its line in the signed file.

It fails closed. No key compiled in, no signature published, a signature that does not verify, or
a file missing from the list all refuse the update and change nothing. Download URLs from the
API response are also checked to be `https` on a GitHub host before anything is fetched.

**The service updates itself, with no prompt** (the `self-update` pipe command,
`self_updater.rs`). What a caller on the pipe controls is one version string. The service asks
GitHub for the latest release itself and goes ahead only when that release is exactly the version
named and is newer than the service (`release_version::refusal_for`): no downgrade, no reinstall,
nothing but the newest release. It downloads and verifies exactly as above, into a new folder
under LocalSystem's own profile created with an ACL of SYSTEM and Administrators only, so the
verified files cannot be swapped before they are copied. The new build's `apply-update` then runs
from that folder and refuses any target but the folder the registered service runs from. So the
most anybody allowed on the pipe can do is install the newest genuine release sooner than they
would have.

The app installs a release found at launch on its own unless that is switched off in Settings,
and never where a prompt would be needed: such a copy shows the banner and waits for a click. A
build stamped 0.0.0, built from source, never installs anything on its own.

**What this does not protect against:** the signing key currently lives in a repository secret,
so somebody who takes over the GitHub account can sign a malicious release. Signing offline, on a
machine that is not the build machine, closes that gap; `tools/release` can be used that way and
[docs/releasing.md](docs/releasing.md#signing-offline-later) describes it. Until then, the
account's own security is part of this program's security.

Every release is also attested with
[build provenance](https://docs.github.com/actions/security-guides/using-artifact-attestations),
so anyone can tie a downloaded file to the commit and workflow run that produced it:

```
gh attestation verify Nostos.exe --repo rA9-001/Nostos
```

## Code signing

Releases are **not** Authenticode-signed yet, so Windows shows a SmartScreen warning and names
the publisher as unknown. [docs/distribution.md](docs/distribution.md) explains what signing would
buy, why the plan is SignPath Foundation, and what is being done in the meantime.

Never work around it by telling anyone to add an antivirus exclusion or turn off Defender.
