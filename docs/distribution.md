# Distribution and code signing

Releases are unsigned for now, and there is a plan to change that without paying for a certificate.
"Edits HKLM, stops services, opens a LocalSystem control pipe" also describes malware. This project
will be flagged, and the answer is transparency.

## What signing buys

Less than it used to. Microsoft removed EV certificates' automatic SmartScreen reputation and says
so in its documentation.

| | Signed | Unsigned |
| --- | --- | --- |
| First-download SmartScreen warning | Yes | Yes |
| Publisher name in the dialog | Shown | "Unknown publisher" |
| Reputation carries to the next release | Yes, via the certificate | **No, every release starts at zero** |
| Windows 11 Smart App Control | Passes | Blocked until reputation exists |
| Enterprise policy blocks | Can be allowed | Often hard-blocked |

The third row is the one that hurts a program with frequent updates, and the reason to pursue
signing at all.

## The plan: SignPath Foundation

[SignPath Foundation](https://signpath.org/terms.html) issues genuine OV code-signing certificates to
open-source projects for free, with the key on their HSM and signing wired into CI. Their conditions:

| Condition | Status |
| --- | --- |
| OSI-approved licence, no dual-licensing | MIT |
| No proprietary components | none |
| Actively maintained | must be demonstrated over time |
| **Already released in the form to be signed** | needs a release history first |
| **No malware or potentially unwanted programs** | the real risk |

Signing files that behave like unwanted programs gives the *certificate* a bad reputation, so
SignPath screens seriously, and a "Windows optimizer" is exactly what gets classified that way. The
defence is what the program is: no kernel driver, no process injection, no telemetry, no bundled
offers, every change journaled and revertible, every tweak documented with an honest evidence rating.

**Sequence:** ship unsigned, build up a release history and users, apply, then sign everything with a
stable identity.

## What to do in the meantime, and permanently

**Package managers.** A manifest in [winget-pkgs](https://github.com/microsoft/winget-pkgs) is free and
the natural channel for this audience; Scoop (`extras`) and Chocolatey too. The hash is pinned in a
manifest anyone can audit, and there is no browser Mark-of-the-Web dialog.

**Give the heuristics nothing.** For this category this matters more than SmartScreen:

- **No installer.** A single file looks more ordinary to a scanner than any installer. If one ever
  becomes necessary, it must be a **WiX MSI**: a hand-rolled `.exe` that writes files and registers a
  service is the exact shape being scanned for. See [releasing.md](releasing.md#what-a-release-contains).
- **No UPX, no packers, no obfuscation.**
- **Nothing is unpacked to run.** `Nostos.exe` is one ordinary native executable that needs no runtime
  and loads no libraries of its own from a temporary folder.
- **Boring startup code.** The unusual behaviour belongs in the catalog.

**Provenance.** Every release carries `SHA256SUMS.txt` with the hash of the download, a signature over
it, and a build attestation. `gh attestation verify Nostos.exe --repo rA9-001/Nostos` ties the file to
the exact workflow run and commit. For this audience that is stronger evidence than a certificate.

**False-positive reports on every release, before announcing it.** VirusTotal, then
[Microsoft's Security Intelligence portal](https://www.microsoft.com/en-us/wdsi/filesubmission) and the
forms of whatever else flags it. Free, usually 1 to 3 days. It is on the
[release checklist](releasing.md#after-it-publishes).

**Building from source.** `git clone` and `cargo build` produce a program with no Mark-of-the-Web at
all, so no SmartScreen and no warning. For a tool that asks to run as LocalSystem, "build it yourself
and read what it does" is a legitimate way to get it.

**Set expectations in the README.** Say that the warning appears and why, and how to check the download.

## The two programs inside

`Nostos.exe` carries two more plain native executables. Neither runs from a scratch folder:

- **The background service** is written to `C:\Program Files\Nostos` on first launch, behind the one
  administrator prompt. It runs as LocalSystem, so its file must not lie where the user, or anything the
  user runs, could replace it.
- **The background watcher** is written to the user's own data folder when the user installs it from the
  Watcher page. It runs as the user.

A portable copy installs no service, so it never asks for administrator rights on startup.

## What not to do

- **Self-signed certificates.** Windows treats them like unsigned files, and telling users to import a
  root certificate trains exactly the behaviour that gets people compromised.
- **Sigstore/cosign alone.** Good supply-chain hygiene, but Windows does not recognise it for
  Authenticode.
- **Microsoft Store.** The only path without warnings, but a LocalSystem service that rewrites HKLM will
  not survive certification.
- **"Just add an exclusion" or "disable Defender".** The fastest way to become the thing users are warned
  about.

## Smart App Control

On clean Windows 11 installs, Smart App Control can be on. It blocks unsigned programs without
reputation outright, wherever they come from and with no "Run anyway". Windows switches it off by itself
on machines it does not suit, so most people never meet it, but for some the app simply does not launch.

Its state is in
`HKLM\SYSTEM\CurrentControlSet\Control\CI\Policy\VerifiedAndReputablePolicyState`. Nostos reads it, and a
banner says when it is enforced.

## Sources

- [SmartScreen reputation for Windows app developers, Microsoft Learn](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation)
- [SignPath Foundation conditions for open-source projects](https://signpath.org/terms.html)
- [Code signing options for Windows app developers, Microsoft Learn](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/code-signing-options)
