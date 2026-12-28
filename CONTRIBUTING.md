# Contributing

[docs/architecture.md](docs/architecture.md) explains how the program is put together,
[docs/internals.md](docs/internals.md) how to build it.

## Adding a tweak

Most tweaks are data: an entry in `crates/tweaks/catalog/registry.json` and a page at
`docs/tweaks/<id>.md`. **Both are required.** The tests fail when the page is missing or does not
state the evidence rating, the category and the group the catalog claims
(`crates/tweaks/src/catalog_tests.rs`).

The page must cover:

1. **Which category it belongs to and why**, in the header line (`**Group:** … · **Improves:** …`).
2. **Exactly what changes**: hive, key, value name, type, old and new value.
3. **The mechanism**: which part of Windows reads this value and what it does differently.
   "It makes things faster" is not a mechanism.
4. **Why the evidence rating is what it is.**
5. **The trade-off.** If you cannot name the cost, you have not finished investigating.
6. **What revert does.**

[docs/internals.md](docs/internals.md#the-catalog-files) lists the fields of an entry.

## Picking a category

`category` is a claim about the result, whatever part of Windows you edited. If you cannot
describe in one sentence how the change reaches the game, it belongs under Windows or Security,
like most of the catalog.

| Group | Id | Shown as | Pick it when the tweak… |
| --- | --- | --- | --- |
| Performance & Gaming | `performance` | Performance | frees CPU or GPU time the game can then use |
| Performance & Gaming | `input-lag` | Input Lag & Aim | shortens or steadies mouse and keyboard → screen |
| Performance & Gaming | `ping` | Ping | removes network delay, or delay Windows adds |
| Performance & Gaming | `stability` | Crashes & Freezes | fixes a fault you hit while playing: a hang, a black screen, flicker |
| Security | `security` | Security | closes a way in, or turns a protection on |
| Windows | `interruptions` | Interruptions | stops something appearing over what you do, or restarting the PC |
| Windows | `telemetry` | Telemetry & Privacy | stops Windows collecting or uploading what you do |
| Windows | `startup` | Startup & Boot | shortens the time from sign-in to a ready PC |

The rule for hard cases: **would somebody who filtered to this category and applied everything in
it feel misled?** If a tweak helps two categories, pick the one you can defend with a mechanism:
`graphics.hags` is under `input-lag` because its latency argument has one and its framerate
argument mostly does not.

The tests refuse an unknown category, a category without a tweak, and a tweak that turns a
protection off.

## Tweaks with options

If several values are defensible, offer them as `choices`, as `shell.game-mode` does. The tweak's
own `values` are written under every option; each option adds its own. The tests require at least
two options, a `default` that exists, at most one `recommended`, and a description of at least 40
characters. Say what an option **costs**, and put the options on the docs page as a table.

## Evidence ratings

The part of the project that matters most. Be conservative.

| Rating | Bar |
| --- | --- |
| `Measured` | Frametime data on real hardware, linked from the docs page. Or a mechanism whose cost is directly observable, such as a background workload that stops existing. |
| `Plausible` | Documented mechanism, plausible effect, **no data yet**. Most good tweaks start here. |

Ratings are meant to move: frametime data for an entry is one of the most valuable pull requests
you can send. If a tweak probably does little, its page says so under *How much this is worth,
honestly*. One shown to do nothing on a current Windows is
[retired](docs/tweaks/retired.md).

## Risk ratings

| Rating | Meaning |
| --- | --- |
| `Safe` | Reversible, no boot impact, no hardware interaction. |
| `Moderate` | Reversible but noticeable: battery life, background apps, needs a restart. |
| `Risky` | Can leave the machine unbootable or without a picture. |
| `Experimental` | Unproven and potentially destabilising. |

Anything that needs a restart is at least `Moderate`. Nothing reverts on its own, so say on the
page what a failure looks like and how to get out of it from a machine in that state.

## Adding a service tweak

This is where tools like this do their worst damage. A service is an entry in
`crates/tweaks/catalog/services.json` plus its page. Answer these in the pull request:

1. **What does somebody notice?** That decides the category. "It uses some RAM" is no reason for
   one under Performance & Gaming.
2. **What breaks?** Every service matters to somebody. Name what stops working near the top of
   the page.
3. **Is it protected?** `crates/machine/src/services/windows_services.rs` refuses services
   needed for boot, sign-in, networking, sound and security.

`manual` is always the default: a service that something asks for can still start. A service
belongs in a preset only if what it breaks is invisible to somebody who read one description.

## Tweaks that need code

If a tweak has to call an API, or its revert is more than putting the old value back, implement
`Tweak` in `crates/tweaks/src/native/` and add it in `catalog_factory.rs`.

- `capture` records enough to restore the machine **exactly**, including "this did not exist". If
  that is impossible, the tweak does not belong in the catalog.
- `revert` can run twice and copes with a stale snapshot. `ultimate_performance_tweak.rs` handles
  a previous power plan that has been deleted since.
- Reverting removes everything the tweak created.

## Adding text that people read

Texts live in `crates/core/src/localization/en.json` and `de.json`, under the same key, and code
reads them with `t("key")` or `tf!("key", value)`. **Add both languages in the same commit**: the
tests fail when a key is missing from either file or the `{0}` placeholders differ. The German
titles and summaries of tweaks are in `crates/tweaks/catalog/de.json`; those are optional, and
the English shows until they exist.

## Hard constraints

**No kernel drivers. No process injection. No API hooking. No reading or writing another
process's memory.** This keeps the project compatible with EAC, BattlEye and Vanguard, and
distinguishable from a cheat. Every tweak works through documented Win32 APIs from outside.

**No bundled extras.** No telemetry and no offers. See
[docs/distribution.md](docs/distribution.md).

**Few crates.** The product uses Microsoft's `windows` crates, `serde` and `serde_json`. Code that
runs privileged has to stay short enough to read, so a new dependency needs a very good reason.
`crates/core` and `crates/checks` stay free of Windows; CI builds them on Linux.

## Building and testing

```powershell
cargo test --workspace
.\scripts\dev.ps1              # run what you changed; add -Elevated for machine-wide tweaks
```

CI also runs `cargo fmt --all --check` and `cargo clippy` with warnings as errors.

Changes to the engine need tests in `crates/core`, above all for failures: apply fails halfway,
revert fails too, a torn journal line, drift after a Windows update.

## Testing the service path

When the window can reach the service, **the service supplies the catalog**: a new window talking
to last week's service shows last week's tweaks, with no hint that anything is wrong. `dev.ps1`
runs in portable mode, which ignores the service and keeps its journal beside the build.

For changes to the service itself, `.\scripts\update-install.ps1` builds everything and replaces
the installed service behind one administrator prompt. Then start `dist\Nostos.exe`.

## Testing tweaks on a real machine

Use a VM with a checkpoint if you can. Then, in the app:

1. Apply the tweak on the Tweaks page and check that its row reads back as applied.
2. Click **Revert** on the row and check that the machine is back to what it was.

A tweak whose revert does not restore the original state is as bad as one that causes a blue
screen.
