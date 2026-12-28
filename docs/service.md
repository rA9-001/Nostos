# The service

`Nostos.Service.exe` is the privileged half. It exists for one reason: **applying a tweak must not
raise a UAC prompt.** Windows asks once, when the service is installed; after that the window is an
ordinary unprivileged client.

## Install

Launching `Nostos.exe` installs and starts the service on first run, behind one administrator
prompt. `Nostos.exe` carries the service inside itself. It starts a second copy of itself,
elevated, with `--setup-service`; that copy opens no window, writes the service to
`C:\Program Files\Nostos\Nostos.Service.exe`, registers it and starts it. It goes into Program
Files because only administrators can write there, and the user must not be able to replace the
file of a LocalSystem service.

The service appears in `services.msc` as **Nostos Windows Utility** (its short name is `Nostos`).
It is registered as **LocalSystem** with **delayed automatic start**, which keeps it out of the way
while Windows boots, and **restarts after a failure** (after 5, 15 and 60 seconds), so that a crash
does not silently end the protection against drift.

Setup also records the SID of the account that asked for it in `%ProgramData%\Nostos\service.json`.
That account is the one allowed on the control pipe.

If you decline the prompt, the window works without the service and does not ask again; **Enable**
in the banner does it later. Portable copies never install or use the service.

At every launch the window checks where the service is registered:

- The registered file is gone, because somebody deleted the folder: the banner says so and offers
  **Repair**, which is the same setup again.
- It belongs to another copy of Nostos: the banner names that folder. Nothing changes; running a
  second copy is no reason to take the service away from the first.
- It is older than the one this `Nostos.exe` carries: it is updated, see below.

## Updates

The service updates itself with no prompt: it downloads the new release's `Nostos.exe` from GitHub,
checks it against the release key, starts it with `--extract-service` to take out the new service,
and swaps that in with `apply-update`. If that is not possible (update checks switched off, no
connection, a build that is not a release), the next launch replaces it the way the first one
installed it, with one prompt. [SECURITY.md](../SECURITY.md#updates) describes the checks.

## Commands

For doing it by hand, from an elevated prompt:

| Command | What it does |
| --- | --- |
| `setup [SID]` | Installs and starts in one step. Run again, it adds the account to those allowed on the pipe and points the registration at the file it was started from. |
| `install` | Registers without starting. |
| `start`, `stop`, `status` | Control the installed service, or report on it. |
| `uninstall` | Stops and deregisters. Tweaks stay applied and `%ProgramData%\Nostos` stays where it is. |
| `remove` | Deregisters and deletes the data folder and `C:\Program Files\Nostos`. **Remove Nostos from this PC** runs it after reverting everything. It takes no arguments on purpose; see [uninstall.md](uninstall.md). |
| `--console` | Runs in the foreground, for development; see below. |

## What it does

The window uses the service whenever it can reach it, so machine-wide tweaks apply from an
unelevated window. Without it, the window drives the same engine itself, and machine-wide tweaks
need Nostos to be started as administrator. Both write the same journal.

| Job | When | Purpose |
| --- | --- | --- |
| Control pipe | on request | `\\.\pipe\Nostos.control`, newline-delimited JSON, at most 4 clients at once |
| Drift | at start, then every 30 minutes | Re-applies machine-wide tweaks that Windows has reset |

**The service never undoes a change on its own.** It puts back what *this program* applied and
Windows reset, and never removes something you asked for.

**The service does not watch what you run.** It never enumerates processes and never reacts to a
game starting. [architecture.md](architecture.md#nothing-runs-while-you-play) says why.

## Configuration

`%ProgramData%\Nostos\service.json`:

```json
{
  "AllowedSids": ["S-1-5-21-..."],
  "ReconcileMinutes": 30
}
```

`AllowedSids` lists the accounts that may drive a LocalSystem process which can rewrite `HKLM`.
**Never put a broad group there**: not Users, not Authenticated Users, not Everyone. That would be a
local privilege escalation. SYSTEM and Administrators are always allowed and are not listed.

`ReconcileMinutes` can be anything from 1 to 1440.

If the file is missing or unreadable, the service still runs and only SYSTEM and administrators can
reach it.

## Development: console mode

```
Nostos.Service.exe --console
```

runs the same service in the foreground under your own account, with debug logging in the
terminal: no installation, no elevation. If `service.json` allows nobody, it lets the current user
on the pipe for that run. This is the first thing to try when something about the pipe goes wrong.

## Logs

`%ProgramData%\Nostos\logs\service-YYYYMMDD.log`, one per day (UTC), kept 14 days.

The log records what the service was *doing*, including decisions that produced no change. The
journal, `journal.jsonl`, records what actually *changed*. Look at both when something is wrong.

## Known limitations

**One outstanding change per tweak.** Applying a tweak twice with different options and no revert in
between leaves one snapshot, the older one. Catalog tweaks capture every value any option could
write, so a revert still puts all of them back; a tweak written in code has to see to that itself.

**User-scoped tweaks are refused over the pipe.** A LocalSystem process that writes to `HKCU` writes
to SYSTEM's own settings: the change would appear to succeed, the check afterwards would even pass,
and the user's setting would be untouched. The window applies, reads and undoes those itself, as the
signed-in user. See [architecture.md](architecture.md#user-scoped-tweaks).

## Troubleshooting

| Symptom | Cause |
| --- | --- |
| The window says the service is not running | Not installed, or stopped. Look in `services.msc`, or use **Enable** or **Repair** in the banner. |
| "refused this account" | The account is not in `AllowedSids`. From an elevated prompt, run `Nostos.Service.exe setup <SID>` with its SID (`whoami /user` shows it). |
| "Protocol mismatch" | The window and the service are different builds. Start the newer `Nostos.exe`; it replaces the service. |
| The service is gone after a restart | Its registered file no longer exists. Use **Repair**. |
| A new tweak does not show up | The service supplies the list, and it is an older build. |
