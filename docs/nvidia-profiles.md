# The NVIDIA page

Beside **Games**, and shown only on a PC with an NVIDIA driver. It opens on **Suggested**: the few settings with
evidence behind them, applied to the global profile or to one game's. **All settings** shows everything the driver keeps
per game, the way [NVIDIA Profile Inspector](https://github.com/Orbmu2k/nvidiaProfileInspector) does: pick a profile, see
every setting stored on it and where each value in force comes from, and change one. You can also make a profile for a
game NVIDIA has never heard of, or attach another program to one.

It edits the same database the NVIDIA Control Panel and Profile Inspector edit, `%ProgramData%\NVIDIA Corporation\Drs`,
through NVIDIA's documented interface, the driver settings functions (`NvAPI_DRS_*`) in `nvapi64.dll`, which comes with
the driver. Nothing touches a running game. Games read their profile when they start, so a change shows up on the next
launch.

## What it shows

**The profiles that matter here.** The global profile, the profiles of the games installed on this PC (matched by their
programs or by name), and any profile created or changed, with the number of changed values on its row. The thousands of
others NVIDIA ships are behind *Show all*. The search box always looks at all of them, by name and by program, so
`cs2.exe` finds *Counter-strike 2*. The global profile is the one the driver reports as current, normally its *Base
Profile*. When the two differ, both are listed.

A value somebody changed is often why one game behaves oddly: a launcher, an overlay or an old tweak guide left it there.
On the base profile, the driver reports every value as set by the user, NVIDIA's included, so there a value counts as
changed when it differs from the driver's documented default. The row then says *Not the driver default* instead of *Not
NVIDIA's value*.

**Common settings, on top.** Eight settings people look for are listed first on every profile, whether or not it stores
them, each with a note on what it does and costs: power management mode, maximum pre-rendered frames, the frame rate
limiter, vertical sync, G-SYNC, preferred refresh rate, texture filtering quality and the shader cache. All of them are
documented in NVIDIA's SDK.

**Four views of a profile's settings**, under *Show*:

| View | Lists |
| --- | --- |
| Stored on this profile | What the profile stores, plus the common settings. The default. |
| Every setting | Every setting the driver knows, as this profile resolves it. |
| Not NVIDIA's values | Only values NVIDIA did not put there. |
| Differs from global | Only values this profile stores that differ from what the global profile would give. |

**Where each value comes from.** The driver looks in the game's own profile, then in the global profile, then in its
built-in defaults. Each row says which one answered:

| Label | Meaning |
| --- | --- |
| Set on this profile | Somebody stored this value here: you, the Control Panel, another tool, or Nostos. |
| NVIDIA's value for this profile | NVIDIA ships this profile with this value, and nobody has changed it. |
| From the global profile | Not stored here. The global profile's value applies. |
| Driver default | Not stored anywhere. The driver's built-in default applies. |

**Names.** They come from the driver and from `NvApiDriverSettings.h` in NVIDIA's public
[NVAPI SDK](https://github.com/NVIDIA/nvapi), which is MIT-licensed (see
[THIRD-PARTY-NOTICES.md](../THIRD-PARTY-NOTICES.md)). A setting that takes a number, such as frames per second, is shown
and typed in decimal; one that takes a code is shown in hex, as NVIDIA writes it. A value without a name is shown as its
number, and a setting without one as *Undocumented setting* with its id. Most of what NVIDIA predefines for a game is
undocumented. Profile Inspector ships its own names for these; Nostos does not, because a name nobody can check is worse
than a number.

## Why the settings are not rated

Every tweak in the catalog carries an evidence rating and a page saying what it is worth. The raw driver settings have
neither, and the page says so. Whether *Maximum pre-rendered frames = 1* helps depends on the game, the engine and where
the bottleneck is. The notes on the common settings say what they do and cost, not that they help. The few with evidence
behind them are under *Suggested*.

## Suggested

Three changes with evidence behind them, for whichever profile is open. Each card says what it does, when it helps, what
it costs and where the evidence is; shows whether it is already in force on that profile and what its settings are now;
and is applied and undone like any other change. Only what is not already in force is written, and undoing puts back only
what Nostos changed.

**None of them raises average FPS.** What they improve is input lag and smoothness, and only in the conditions each one
gives. In a game that has NVIDIA Reflex, turning Reflex on in the game does more than any of them.

### Low Latency Mode: On (measured)

Writes *Maximum pre-rendered frames* = 1: the CPU may prepare one frame ahead of the GPU. This is what the NVIDIA Control
Panel's Low Latency Mode "On" sets.

**How much this is worth, honestly.** It lowers input lag when the GPU is the bottleneck, which is when frames queue up
waiting for it; NVIDIA documents it and latency testers have reproduced it. When the CPU is the bottleneck the queue is
already empty and it does nothing. A game using Reflex overrides it. The cost is a little smoothness when the CPU is close
to being the bottleneck, because there is no queued frame to absorb a slow one.

The Control Panel's "Ultra" setting is not offered: it adds a frame-rate cap through an undocumented companion setting,
and a suggestion only writes settings NVIDIA documents.

Sources: [NVIDIA, system latency optimization guide](https://www.nvidia.com/en-us/geforce/guides/system-latency-optimization-guide);
[Blur Busters, G-SYNC 101](https://blurbusters.com/gsync/gsync101-input-lag-tests-and-settings/14/).

### G-SYNC with V-Sync and a frame cap (measured)

Three settings, applied and undone together: *Vertical Sync* on in the driver, *G-SYNC* allowed for the profile, and the
*Frame Rate Limiter* set below the refresh rate. The cap is prefilled with the display's refresh rate less 3 (141 at
144 Hz) and can be changed. A cap at or above the refresh rate is refused, because it would not keep the frame rate inside
the G-SYNC range.

**How much this is worth, honestly.** On a G-SYNC or G-SYNC Compatible display this is Blur Busters' measured
recommendation: no tearing, with input lag close to V-Sync off. The cap matters most: without it, reaching the refresh
rate brings V-Sync's lag back. On a display without G-SYNC it is plain V-Sync and adds input lag, so skip it. Where the
game has its own frame limiter, use that at the same cap instead: Blur Busters measured in-game limiters as lower latency
than external ones. G-SYNC itself has to be enabled in the Control Panel's display settings, which this does not change.

Sources: [Blur Busters, G-SYNC 101: optimal settings](https://blurbusters.com/gsync/gsync101-input-lag-tests-and-settings/14/);
[in-game vs. external FPS limiters](https://www.blurbusters.com/gsync/gsync101-input-lag-tests-and-settings/11/).

### Power management: Prefer maximum performance (plausible)

Keeps the GPU's clocks up instead of letting them drop when there is little to do.

**How much this is worth, honestly.** The mechanism is real: in a game that loads the GPU lightly or unevenly, clocks that
drop between frames can show up as frametime spikes. But no controlled frametime study of it turned up, only explanations
and anecdotes, so it is rated plausible. In a CPU-bound game, or one that already keeps the GPU busy, it changes nothing.
It costs power and heat, which is why the card warns when the open profile is the global one: set it on a game's profile
instead.

Source: [NVIDIA Control Panel reference, Manage 3D Settings](https://www.nvidia.com/content/Control-Panel-Help/vLatest/en-us/mergedProjects/nv3d/Manage_3D_Settings_(reference).htm).

### Left out, and why

- **Shader cache size.** A larger cache plausibly means fewer recompiles, but NVIDIA does not document the units of the
  size setting, so there is no honest value to write.
- **Texture filtering quality: High performance.** A negligible gain on a modern GPU, for a small cost in image quality.
- **Threaded optimization.** Game-dependent in both directions.
- **Forcing Resizable BAR through the profile.** Gains in some games, losses in others, and it uses undocumented settings.

## Changing things

**A setting.** Pick a value from the list, or type one (`0x00000001` or `1`). A number that NVIDIA neither names nor allows
for that setting, such as 2000 for a limiter that ends at 1023, is refused before anything is written, with the range in
the message.

**Reset.** On a value that is not NVIDIA's, the editor offers to put NVIDIA's own state back. The button says what that
means here:

- *Reset to NVIDIA's value*: NVIDIA ships this profile with a value for the setting.
- *Remove from this profile*: it does not, so the value is removed and the game inherits again.
- *Reset to driver default*: on the base profile, where removing the value leaves the default.

A reset is a change like any other: journaled first, and undoable.

**A new profile.** *New profile* takes a name and a program together, because the driver finds a game's profile by its
program. The program is a bare file name ending in `.exe`, without a folder. The driver lets a program belong to only one
profile, so one that already has a profile is refused, and the message names it.

**Another program on a profile.** *Add program* attaches one more. The global and base profiles take none, since every
game inherits from them already. Only programs Nostos attached can be taken off: one NVIDIA attached can carry matching
rules that adding it again by name would lose.

## Changes are tweaks underneath

Each change goes through the same engine as everything else. The page builds an id for what it is changing, and
`crates/tweaks/src/native/nvidia_changes.rs` turns the id into a tweak, so none of these are listed in the catalog:

```
nvidia:<profile name>:<setting id in hex>          a setting
nvidia:Base Profile:1057EB71

nvidia-app:<profile name>|<program>                a program on a profile
nvidia-app:My Game|mygame.exe
```

- **The earlier state goes to the journal before the driver is touched.** For a setting, that is the value and whether it
  was inherited, NVIDIA's own, or stored by somebody. For a program, it is whether the profile existed before.
- **Undo puts back that state.** An inherited setting is removed from the profile so it inherits again, NVIDIA's own value
  is restored as such, and a stored one gets its old value back. A program is taken off again, and a profile Nostos created
  goes with it once nothing is left on it.
- **Changing the same setting twice still undoes to the original.**
- **Revert everything includes these changes,** newest first, and History lists them.
- **Undoing the program that created a profile** first undoes any other program Nostos put on it. A program somebody else
  attached is never touched, and keeps the profile.

**The window makes these changes, not the service.** The driver accepts them from the signed-in user, as it does from the
NVIDIA Control Panel. Whether it does the same for a service running as SYSTEM has not been established, so the service
refuses them, and *Revert everything* leaves them to the window.

**They are never re-applied behind your back.** The service re-applies catalog tweaks that a Windows update has reset, but
not these. When a driver setting changes, the likely cause is that you changed it in the NVIDIA Control Panel.

**The database is read once and kept** while its files have the size and time they had when it was read. Anything that
saves (the Control Panel, Profile Inspector, a driver update) changes them, and the next question reads it again. Every
write and every failure discards the copy, so nothing ever sees edits that were not saved.

## Limits

- **Only number (DWORD) settings can be changed.** String and binary settings are shown but read-only.
- **No checkboxes for bit-flag settings.** NVIDIA documents two, and one of them packs larger fields into a single number,
  so a checkbox per bit would misdescribe it. Their named values are in the list like any other setting's.
- **Profiles cannot be renamed or deleted, except one Nostos created**, which goes when its program is undone. A deleted
  profile could not be put back.
- `nvapi64.dll` is loaded from the System32 folder only, never from beside the program.

## Regenerating the value names

```
curl -L -o NvApiDriverSettings.h https://raw.githubusercontent.com/NVIDIA/nvapi/main/NvApiDriverSettings.h
python scripts/gen-nvidia-labels.py NvApiDriverSettings.h
```

This rewrites `crates/games/src/nvidia/driver-settings.json`, which is built into the program: each setting's name, its
named values, its default and, where the SDK declares one, the range of numbers it takes. The script reads the header as
text and runs nothing from it.
