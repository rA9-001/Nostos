# Nostos

> *nóstos* (νόστος) — the homecoming. The Greek word for the journey back, and the root of
> *nostalgia*.

A Windows utility that does the whole job: makes a PC faster, safer, quieter and easier to look after.
One native program of about 9 MB, written in Rust, whose window is there in under a tenth of a second.

It tells you what each change is worth, writes down what was there before it touches anything,
and can undo its changes wherever Windows allows it.

| | |
| --- | --- |
| **Optimize** | A catalog of tweaks for performance, input lag, network and boot, with a Recommended preset; what starts with Windows; a network check that measures the line and fixes what old tuning tools left behind |
| **Protect** | A security check of the PC -- antivirus, firewall, encryption, Secure Boot, remote access -- and hardening you can switch on and off |
| **Gaming** | Per-game graphics settings for every installed game, and NVIDIA driver profiles |
| **Windows** | Updates installed from one place, a table of what fills your drives, programs removed with what they leave behind, disk space reclaimed, a history of every change |
| **Overview** | A welcome page that says how the PC is doing, and a system check for what no setting can fix: a monitor at 60 Hz, memory below its rated speed, a card in the wrong slot |

[![build](https://github.com/rA9-001/Nostos/actions/workflows/ci.yml/badge.svg)](https://github.com/rA9-001/Nostos/actions/workflows/ci.yml)
[![release](https://img.shields.io/github/v/release/rA9-001/Nostos?sort=semver)](https://github.com/rA9-001/Nostos/releases/latest)
[![licence](https://img.shields.io/github/license/rA9-001/Nostos)](LICENSE)

## Install

**[Download the latest release](https://github.com/rA9-001/Nostos/releases/latest)** and run
`Nostos.exe` — the whole application in one file. There is no installer and nothing appears in
Programs and Features. On first launch it asks once for administrator rights, to set up its
background service, so machine-wide changes apply without a prompt each time after that; and
it asks whether you want the optional background watcher. Both travel inside `Nostos.exe`, so
there is nothing else to download, and nothing to unpack. Updates install themselves, the
background service included, with no prompt.

The version, and whether a newer release is out, are always in the window's header. Click it
for where this copy runs from, where its history is kept, and which build the service is.

Windows warns on first run because the build is not code-signed yet. Every release publishes
SHA-256 hashes and a build attestation:

```
gh attestation verify Nostos.exe --repo rA9-001/Nostos
```

## How it is different

- **Every change is captured before it is made.** The prior value goes to an append-only
  journal on disk *before* the machine is touched, so a crash, a bluescreen or a power cut
  still leaves **Revert everything** able to undo every tweak. What cannot be undone -- an
  installed update, a deleted cache -- says so before you do it.
- **Every tweak carries an honest evidence rating** — `Measured` or `Plausible` — and the ones
  that did nothing measurable on a current Windows were taken out rather than left in to pad the
  list. Where one is still applied from an older version, the Tweaks page offers to undo it.
- **Nothing touches a running game's memory.** No kernel driver, no injection, no hooking —
  only documented Win32 APIs from outside the process, so there is nothing for EAC, BattlEye or
  Vanguard to object to.
- **Nothing runs while you play.** No process watcher, nothing reacting to a game starting. The
  one background helper, the watcher, is optional, installed only if you ask for it, and only
  fixes what you allowed it to.
- **It never trades your security for speed.** No tweak turns off Defender, SmartScreen, account
  control or a processor mitigation, and a test in CI keeps it that way.
- **Performance, security and Windows changes are kept apart.** Turning off the print spooler is a
  reasonable thing to do and a dishonest thing to sell as a framerate tweak.
- **Risky changes take a System Restore point first**, and services move to *Manual* rather than
  Disabled, so anything that turns out to need one still works.
- **A System check for what no tweak can fix**: a monitor left at 60 Hz, one memory stick,
  memory below its rated speed, a graphics card in the wrong slot. Read from the machine,
  nothing changed by looking, each with what to do.
- **Per-game settings for every installed game**, from Steam, Epic, GOG, Ubisoft, Battle.net,
  Riot, Rockstar and the EA app: which GPU it runs on, windowed and fullscreen optimizations, and
  its NVIDIA profile, each change journalled and undoable.
- **NVIDIA driver profiles, inspected and edited** the way Profile Inspector shows them, through
  the same journal, so they are undone with everything else.

## Status

Early, but usable end to end. The engine, journal, safety machinery, a catalog of about 50
tweaks, the LocalSystem service and the desktop app are all done, with more than 750 tests and
no manual steps in CI.

## Building

Requires [Rust](https://rustup.rs) and Visual Studio's C++ build tools.

```powershell
cargo test --workspace     # everything, a few seconds once it is built
.\scripts\dev.ps1          # run what you changed, beside an installed copy
.\scripts\publish.ps1      # dist\Nostos.exe, the way a release is built
```

More in [docs/internals.md](docs/internals.md); how to add a tweak is in
[CONTRIBUTING.md](CONTRIBUTING.md).

## Docs

| | |
| --- | --- |
| [internals.md](docs/internals.md) | Install detail, how a tweak works, layout, roadmap |
| [architecture.md](docs/architecture.md) | Engine, journal, service, drift reconciliation |
| [games.md](docs/games.md) | The Games tab: finding games, picking the program, the settings it changes |
| [security.md](docs/security.md) | The Security page: what it reads, how it judges, and the hardening tweaks |
| [problems.md](docs/problems.md) | The Watcher tab and the optional background watcher: what went wrong while you were away, live figures, and Fix my connection |
| [network.md](docs/network.md) | The Network page: ping, DNS, bufferbloat, and Windows' TCP settings checked against them |
| [privacy.md](docs/privacy.md) | The Privacy page: who used the camera, microphone and location, and what Windows shares |
| [app-updates.md](docs/app-updates.md) | Updating programs through winget from the Apps page |
| [system-check.md](docs/system-check.md) | The System check (under Home): what it reads, and how it judges |
| [nvidia-profiles.md](docs/nvidia-profiles.md) | The NVIDIA page (under Games): driver profiles, and how changes to them are undone |
| [distribution.md](docs/distribution.md) | Code signing, attestation, releases |
| [uninstall.md](docs/uninstall.md) | Removing it, including by hand |
| [SECURITY.md](SECURITY.md) | What the program does and does not do |

## License

MIT. See [LICENSE](LICENSE). NVIDIA's setting names come from its MIT-licensed NVAPI SDK; see
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
