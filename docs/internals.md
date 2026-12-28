# Nostos internals

What does not fit in the README: installing in detail, building, and the format of the catalog.
[architecture.md](architecture.md) explains how the program is put together.

## Installing

Download `Nostos.exe` from the
[latest release](https://github.com/rA9-001/Nostos/releases/latest) and run it. There is no
installer and nothing appears in Programs and Features.

On first launch the app:

1. creates its data folder,
2. writes the two built-in presets, Recommended and Security,
3. installs and starts the background service, behind **one administrator prompt**,
4. connects and loads the catalog.

If you decline the prompt, it carries on without the service and does not ask again. **Enable** in
the banner is there whenever you change your mind. To see the service, open `services.msc` and look
for **Nostos Windows Utility**.

Windows warns on first run because the build is not code-signed yet;
[distribution.md](distribution.md) says why, and [SECURITY.md](../SECURITY.md) what the program does
and does not do. To check a download:

```
gh attestation verify Nostos.exe --repo rA9-001/Nostos
```

### Where things are

| Place | What |
| --- | --- |
| `%ProgramData%\Nostos` | Journal, logs, presets, settings, `service.json` |
| `%LocalAppData%\Nostos` | The watcher and its log, health history |
| `C:\Program Files\Nostos` | The background service |

**Settings** › **Remove Nostos from this PC** undoes every change, deletes all three and names the
file that is left for you to delete. [uninstall.md](uninstall.md) has the details, including how to
do it by hand.

### Portable

Put an empty `portable.txt` next to `Nostos.exe`, or start it with `--portable`. Everything then
lives in a `data` folder beside it, and nothing is installed. A banner names the limits:

- **No background service**, so nothing is put back when a Windows update resets it.
- **Machine-wide tweaks need Nostos to be started as administrator.**
- **An installed service is ignored**, because it would keep its half of the record in
  `%ProgramData%`, where this folder does not take it along.

### Updating

The app checks GitHub on launch, installs a newer release and restarts into it, without a prompt.
**Settings** decides whether it checks at all, how often (every launch, daily, weekly), and whether
it installs on its own; if not, a banner offers the release. **Check now** is the one place where a
failed check is reported, because being offline is no news.

Every download must match a list of hashes signed with the release key, or nothing is written. See
[SECURITY.md](../SECURITY.md#updates).

If the service could not update itself (update checks are off, or there was no connection), the next
start asks it again and, failing that, replaces it behind one administrator prompt. A copy that
still consists of a folder, from before version 0.6, cannot update itself: download `Nostos.exe`
once.

## Building

You need [Rust](https://rustup.rs) and the MSVC build tools (Visual Studio Installer, "Desktop
development with C++").

```powershell
git clone https://github.com/rA9-001/Nostos
cd Nostos
cargo build
cargo test --workspace
```

`cargo build` leaves `target\debug\Nostos.exe`. It carries neither the service nor the watcher, so
it runs as a portable copy.

| Script | What it does |
| --- | --- |
| `scripts\dev.ps1` | Builds and starts the window in portable mode, so an installed copy is left alone. `-Elevated` starts it as administrator, `-Release` makes an optimised build. |
| `scripts\publish.ps1` | Builds `dist\Nostos.exe` the way a release is built: one file with the service and the watcher inside. `-Portable` puts a `portable.txt` beside it, `-Output` chooses the folder, `-Version` stamps a version. |
| `scripts\update-install.ps1` | Does that and replaces the installed service with the new one, behind one prompt. Start `dist\Nostos.exe` afterwards. |

If PowerShell refuses to run a script:
`powershell -ExecutionPolicy Bypass -File .\scripts\publish.ps1`.

A build of your own is version 0.0.0. It is told about every release and never installs one on its
own. To give it to somebody, send `dist\Nostos.exe`; that one file is everything.

## The catalog files

The catalog is in `crates/tweaks/catalog`. Comments (`//`) and trailing commas are allowed, and an
unknown field is an error.

**`registry.json`**, tweaks that write registry values:

```json
{
  "id": "shell.example",
  "title": "Human readable",
  "summary": "One sentence on what changes and what it costs.",
  "category": "interruptions",
  "scope": "User",
  "risk": "Safe",
  "evidence": "Plausible",
  "values": [
    { "hive": "HKCU", "key": "Software\\...", "name": "ValueName", "kind": "DWord", "value": "1" }
  ]
}
```

| Optional field | Meaning |
| --- | --- |
| `scope` | `Machine` (the default) or `User`, which may only touch `HKCU`. |
| `requiresReboot` | The change needs a restart. |
| `minBuild` | The setting does not exist on older Windows builds. |
| `desktopOnly` | It makes things worse on a machine with a battery. |
| `proOnly` | It is a policy that Windows Home stores and never reads. There the tweak would look applied and do nothing. |
| `overriddenBy` | The Group Policy that takes the setting over. While it is in force, Windows refuses every write. |
| `conflictsWith` | Ids of tweaks that cannot be applied together with this one. |
| `choices` | Options to pick from; see [CONTRIBUTING.md](../CONTRIBUTING.md#tweaks-with-options). |
| `tags` | Words another page looks for: `windows-update` also puts a tweak on the Windows Update page. |

A tweak that does not apply to a PC says why instead of failing.

**`services.json`**, one entry per Windows service:

```json
{
  "id": "services.example",
  "service": "ExampleSvc",
  "title": "Stop the example service starting at boot",
  "summary": "What it does, and what stops working without it.",
  "category": "startup",
  "evidence": "Plausible",
  "tags": ["service"]
}
```

**`adapters.json`**, settings of the network adapters. A keyword that an adapter does not have is
skipped and never created.

**`de.json`**, the German texts of all three.

## Not done yet

- Framerate and frametime measurements without injecting into a game, so that `Plausible` entries
  can become `Measured`; see [architecture.md](architecture.md#nothing-runs-while-you-play).
- User-scoped tweaks through the service, by impersonating the signed-in user.
- More than one outstanding change per tweak in the journal.
- Code signing through [SignPath Foundation](https://signpath.org/); see
  [distribution.md](distribution.md).
