# Architecture

## The shape

Two processes with one privilege boundary between them.

```
Nostos.exe            the window, as the signed-in user, never elevated
      │
      │  named pipe, open to SYSTEM, Administrators and the installing account
      ▼
Nostos.Service.exe    LocalSystem, starts with Windows
      ├── engine      apply / revert / verify
      ├── journal     append-only, in %ProgramData%\Nostos
      └── drift       re-applies what Windows has reset
```

The split exists so that **applying a tweak does not raise a UAC prompt every time**: Windows asks
once, when the service is installed. The service is optional. Without it the window drives the same
engine in its own process.

A third program, `nostos-watch.exe`, is the optional background watcher. It runs as the user and
has nothing to do with tweaks; see [problems.md](problems.md).

A release is one file: `Nostos.exe` carries the other two inside and writes them out when they are
installed.

## The crates

| Crate | What is in it | Uses |
| --- | --- | --- |
| `core` | Engine, journal, presets, safety, settings, texts, the pipe's messages and client, update checks and signatures. **No Windows**, and no crates besides `serde` and `serde_json`: what decides over your machine can be read and tested anywhere. | |
| `checks` | The rules behind the System check, Watcher, Network, Privacy and Security pages: what a reading means and what to do about it. No Windows either. | `core` |
| `sys` | The basics of talking to Windows: registry, processes, HTTP, crypto, COM, known folders. | `core` |
| `system` | Installing and removing the service, putting updates in place, Windows Update, the popup in the corner. | `sys`, `checks` |
| `machine` | Startup entries, services, power plans, restore points, readings for the System check. | `system` |
| `apps` | Installed programs, uninstalling, winget, the storage view, cleanup, icons. | `machine` |
| `games` | Installed games, Windows' per-game graphics settings, NVIDIA driver profiles. | `apps` |
| `net` | Measuring and repairing the connection, the event log, registering the watcher. | `sys`, `checks` |
| `tweaks` | The catalog, `catalog/*.json`, and the tweaks that need code, `src/native`. | `games`, `net` |
| `service` | `Nostos.Service.exe`. | `tweaks` |
| `watch` | `nostos-watch.exe`. | `games`, `net` |
| `ui` | The window toolkit. Knows nothing about Nostos. | only the `windows` crates |
| `app` | `Nostos.exe`: the pages, their state, starting up, talking to the service. | `tweaks`, `ui` |

A crate may also use what the crates in its last column use.

`tools/release` signs releases and is never shipped.

CI builds and tests `core` and `checks` on Linux as well, which keeps Windows out of them.

## The engine

A tweak is anything that implements the `Tweak` trait (`crates/core/src/tweak.rs`): `read`, `capture`,
`apply`, `revert`, `verify` and `check_applicability`. `TweakEngine`
(`crates/core/src/engine/tweak_engine.rs`) is the only thing that calls them, in this order:

1. **Elevation and applicability.** Not enough rights, wrong Windows build, wrong hardware: the
   tweak is skipped with a reason, never half attempted.
2. **Read.** Already applied? Then do nothing and say so.
3. **Capture** the value that is there now, including "there is none".
4. **Journal the intent** with that snapshot, written through to the disk.
5. **Apply.**
6. **On failure, revert** from the snapshot. If that fails too, say so and name the journal file.
7. **Verify** by reading back. A change that did not stick is reported as unverified.
8. **Journal the result.**

Step 4 comes before step 5, and the design rests on that: a crash or a blue screen in the middle of
a change still leaves a record of what was there before.

Two conflicting tweaks in one batch, or a restore point that cannot be made, stop the whole batch
before the first change.

## The journal

`%ProgramData%\Nostos\journal.jsonl`, one JSON object per line, only ever appended to. A torn line
is skipped without losing the others, and the file can be read with `type` on a machine whose
window will not open.

What is outstanding is worked out by replaying the file; there is no second file with the "current
state" that could be wrong. Reverting uses the **oldest** snapshot since the last revert, so a tweak
applied twice still goes back to what the machine had before Nostos. A failed apply or a failed
revert leaves the tweak outstanding, because either may have changed something.

Startup switches, uninstalled programs and updates are recorded in the same file for the History
page. They carry no snapshot, so **Revert everything** leaves them alone.

## Safety

**A System Restore point** is created before a batch that contains a machine-wide tweak which is
`Risky` or worse, or needs a restart (`crates/machine/src/services/system_restore_safety_gate.rs`).
If Windows cannot make one, the batch is refused. A restore point can be reached from the recovery
environment, which is where you are when a machine comes back without a picture.

**Nothing reverts on its own.** An earlier version undid risky changes on a timer unless somebody
confirmed them, and mostly it removed settings people had chosen from machines that worked.

**Drift is repaired.** Windows updates silently reset several of these values. The service reads the
applied tweaks at start and every 30 minutes, and re-applies those that no longer hold, with the
options last used. Retired tweaks, NVIDIA settings, game settings and
[the user's own settings](#user-scoped-tweaks) are left as they are found.

## Nothing runs while you play

There is no process watcher. The service never lists processes, compares names with a list of games,
or reacts to a game starting. A background service that notices a game and then reaches into it looks
like the first stage of something worse, and anti-cheat systems look for that pattern. Saving one
click is not worth the risk to somebody's account.

So the model is: **optimise, then play.** The settings stay when the window is closed.

For the same reason there are no kernel drivers, no injected DLLs, no API hooks, and no reading or
writing another process's memory. Everything goes through documented Windows APIs from outside.

That is also why Nostos shows no framerate. Overlays get it by injecting into the game. The honest
way is consuming the graphics stack's ETW events, as Intel's PresentMon does; that is a large piece
of work, some anti-cheats block it, and it has not been started.

## The service

`crates/service`. It answers the pipe and repairs drift, and is asleep otherwise.
[service.md](service.md) covers installing and running it.

The pipe is the trust boundary. Its access rules name SYSTEM, Administrators and the accounts in
`service.json`; a pipe open to everybody would let any account rewrite `HKLM`. Requests are JSON
lines of at most 256 KB, remote clients are refused, and at most four clients are served at once.
The messages are in `crates/core/src/ipc`, with a protocol version that both sides compare first.

The account the service runs under needs full control of the pipe. Without it only the first
instance can be created, and every later one fails with "access denied".

### User-scoped tweaks

Some tweaks live in `HKCU`. For a service running as LocalSystem that is *SYSTEM's own hive*: writes
would achieve nothing and reads would give the wrong answer. The catalog marks these tweaks
`"scope": "User"`, a test makes sure they touch nothing but `HKCU`, and the window applies and reads
them itself, and undoes them itself. If one reaches the service anyway, it is refused.

## The window and the service

The pages know only the `Backend` trait (`crates/app/src/backends`):

- `LocalBackend` runs the engine in the window's process.
- `ServiceBackend` sends everything through the pipe.
- `SplitBackend` is what an installed copy uses. User-scoped tweaks, NVIDIA settings, game settings,
  uninstalling and cleaning up happen in the window; the rest goes to the service.

At startup `Bootstrapper` (`crates/app/src/startup`) creates the data folder, writes the two
built-in presets unless somebody edited them, sets up the service if needed, and connects. If the
service cannot be reached, the window uses `LocalBackend` and a banner says what is missing.

The window never elevates itself. Where rights are needed, a separate process gets them for that one
job; [SECURITY.md](../SECURITY.md#deliberate-properties) lists the cases.

## How the window is drawn

`crates/ui` is a small toolkit of its own on Direct2D and DirectWrite. The window is a function of
the program's state:

- `view(&state)` describes the window as a tree of `El`s (`el.rs`). The tree is laid out
  (`layout.rs`), painted (`paint.rs`) and thrown away. No widget holds a copy of the state that could
  go stale.
- Every element can carry handlers, which receive `&mut App` and a `Cx`. After an event the window
  is drawn again.
- **A frame is drawn when something changed or an animation is on screen, and at no other time.**
  In between, the thread sleeps in the message loop (`window.rs`).
- Lists whose length depends on the machine use `list(…)`, which builds only the rows on screen. A
  few fixed rows can be ordinary elements.
- Colours and sizes have names in `theme.rs`. Pages use those instead of numbers.
- `access.rs` tells screen readers what the last frame showed, through UI Automation. That list is
  built only when somebody asks for it. Behind an open dialog nothing can be reached.

`crates/app/src/app.rs` holds the state, `shell.rs` the frame around the pages, and `pages/` one
module per page with its state, what happens on it, and how it looks. `kit.rs` has the pieces pages
are made of.

### Threads

Everything that asks Windows is an ordinary blocking function; there is no async runtime. Handlers
run on the window's thread and must not block, so they hand work to `Cx::spawn`:

```rust
cx.spawn(
    move || backend.revert(&id),             // on a thread of its own
    move |app, cx, results| { /* … */ },     // back on the window's thread, with the state
);
```

`Cx::spawn_progress` also reports steps on the way, and `Cx::after` is a timer.

Work announces itself through `App::begin` (`activity.rs`). It shows up after 180 ms and then stays
for at least 650 ms, so quick work never flashes by.

The tweaks are read again every five seconds, because Windows Update, the service and the Settings
app change them too. That pauses while a change is running or the window is minimised.

## Categories are claims

A tweak's category names what somebody would notice if it worked. The set is closed; an unknown one
is an error. Each belongs to a group, because "will this help in a match?" and "do I need this part
of Windows at all?" are different questions.

| Group | Category | What filing a tweak there promises |
| --- | --- | --- |
| Performance & Gaming | `performance` | Gives the program in front of you the CPU and GPU time Windows spent on background work. Fewer dips on a busy or modest PC, not more FPS on a fast one. |
| | `input-lag` | Shortens or steadies the path from mouse and keyboard to the screen. |
| | `ping` | Cuts network latency, or stops Windows adding delay of its own. |
| | `stability` | Fixes a specific fault that shows up while playing: driver timeouts, black screens, flicker. |
| Security | `security` | Closes a way in, or turns on a protection. Costs no speed and gains none. |
| Windows | `interruptions` | Stops things appearing over what you are doing, stealing focus, or restarting the PC. |
| | `telemetry` | Stops Windows collecting, identifying and uploading what you do. Not about speed. |
| | `startup` | Shortens the gap between signing in and a PC that is ready. |

A promise has to be falsifiable: somebody who applies everything under Performance is owed changes
that plausibly do that. Rules for picking one are in
[CONTRIBUTING.md](../CONTRIBUTING.md#picking-a-category).

## Services are switched one at a time

Tools that turn off forty services from a forum list do the most damage in this field. Here every
service is a tweak of its own with a page that says what stops working. **Manual** is the default,
so whatever needs the service can still start it. `WindowsServices` refuses the services on its
protected list and every driver that loads at boot, whoever asks
(`crates/machine/src/services/windows_services.rs`).

## Tweaks with options

A tweak can offer a choice between several values. The selection travels in `TweakContext`:

- **Read** answers for the option you picked, so another option in force reads as "not applied".
- **Capture** records every value that any option could write, so a revert undoes them all.
- **An unknown option is an error.** Applying something else instead would be worse.

The journal holds one outstanding change per tweak. Declarative tweaks get around that by capturing
everything; a native tweak with options has to do so itself.

## Tweaks that are not in the catalog

The NVIDIA and Games pages change settings that exist once per game. Their ids carry everything
needed to undo them, such as `nvidia:Base Profile:1057EB71` or `game:gpu:C:\Games\Foo\foo.exe`, and
the registry of tweaks makes one from the id. So they go through the same engine and journal.

Tweaks that have been withdrawn stay in the catalog as retired: they are not offered, and a PC that
still has one applied can undo it. [tweaks/retired.md](tweaks/retired.md) says why each went.

## Portable copies

A copy is portable when it is started with `--portable`, when a `portable.txt` or a `data` folder
lies beside it, or when it carries no service and none lies beside it. It keeps everything in `data`
beside itself and never installs or uses the service, even if one is running: half the record of
its changes would otherwise live somewhere the folder does not carry with it. Machine-wide tweaks
then need Nostos to be started as administrator.

## Updates

The window asks GitHub for the latest release, on every launch by default. Every download must match
a list of hashes signed with the release key (`crates/core/src/updates/release_integrity.rs`), or
nothing is installed. The service goes first and replaces itself; then the window renames its own
file, puts the new one in its place and restarts. Both steps put the old build back when something
fails. [SECURITY.md](../SECURITY.md#updates) has the details, [releasing.md](releasing.md) the other
side of it.

## Testing

`cargo test --workspace` leaves the PC as it found it.

- **Engine:** failures that are hard to produce on real hardware, against fake tweaks: apply fails
  halfway, revert fails too, a torn journal line, drift.
- **Catalog:** `crates/tweaks/src/catalog_tests.rs` checks the rules every entry has to keep,
  including its docs page.
- **The window without a window:** `FakeBackend` and `App::for_test` (`crates/app/src/testing.rs`)
  drive the program's state. `Stage` (`crates/ui/src/stage.rs`) runs it whole, clicks on things and
  draws into a picture.
- **By eye:** `cargo run -p nostos-app --example pages -- <folder> [--en] [--small] [page…]` saves
  pictures of the real pages with this PC's data, without opening a window or changing anything.
  `crates/ui/examples/gallery.rs` shows the toolkit's pieces.
