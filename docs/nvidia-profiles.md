# The NVIDIA page

Part of **Games**, shown only on a PC with an NVIDIA driver. It opens on **Suggested**: the few
settings with evidence behind them, applied to the global profile or to one game's.

NVIDIA driver profiles: the per-game settings the driver keeps, shown the way
[NVIDIA Profile Inspector](https://github.com/Orbmu2k/nvidiaProfileInspector) shows them. Pick a
profile, see every setting stored on it and where each value in force comes from, and change one.
Make a profile for a game NVIDIA has never heard of, or attach another program to one.

It edits the same database the NVIDIA Control Panel and Profile Inspector edit,
`%ProgramData%\NVIDIA Corporation\Drs`, through the same documented interface: NvAPI's driver
settings functions (`NvAPI_DRS_*`) in `nvapi64.dll`, which ships with the driver. Nothing touches
a running game. Games read their profile when they start, so a change shows up on the next launch.

## What it shows

**The profiles that matter here.** The global profile, the profiles of the games installed on
this PC (matched by their programs or by name), and any profile created or changed. The roughly
eight thousand others NVIDIA ships are behind *Show all*, and the search box always looks at all
of them. The global profile is what the Control Panel calls *Global Settings*: the
*current global profile* the driver reports, which is normally its *Base Profile*. When the two
differ, both are listed, the global one named as such. The search box matches profile names and
the executables attached to them, so `cs2.exe` finds *Counter-strike 2*.

**Which profiles hold changes.** *Only profiles with changes* narrows the list to profiles that
store values NVIDIA did not put there, with the count on each row. This is the view people open
Profile Inspector for: when one game behaves oddly, it is usually because something -- a launcher,
an overlay, an old tweak guide -- left a value on its profile. On the machine this was built on it
found ten, mostly FiveM's own profiles plus Steam's web helper and the Godot editor.

What counts as changed differs on the base profile. The driver reports every value there as
user-set, NVIDIA's included, so on the base profile a value counts as changed when it differs
from the driver's documented default. That is the closest honest reading, and the row says
*Not the driver default* rather than *Not NVIDIA's value* so the difference is visible.

**Common settings, pinned.** Eight settings people actually look for sit at the top of every
profile, whether or not that profile stores them, each with a short note on what it does and
what it costs: power management mode, maximum pre-rendered frames, the frame rate limiter,
vertical sync, G-SYNC, preferred refresh rate, texture filtering quality and the shader cache.
Only settings NVIDIA's SDK documents are pinned. The Control Panel's *Low Latency Mode* writes
pre-rendered frames plus an undocumented companion setting, and an id nobody publishes is not
something to put a note on.

**Four views of a profile's settings**, under *Show*:

| View | Lists |
| --- | --- |
| Stored on this profile | What the profile stores, plus the common settings. The default. |
| Every setting | Every setting the driver knows, as this profile resolves it. |
| Not NVIDIA's values | Only values NVIDIA did not put there. |
| Differs from global | Only values this profile stores that differ from what the global profile would give. |

**Where each value comes from.** The driver resolves a setting the way a game sees it: the
game's own profile, then the global profile, then the driver's built-in default. Each row says
which one answered:

| Label | Meaning |
| --- | --- |
| Set on this profile | Somebody stored this value here: you, the Control Panel, another tool, or Nostos. |
| NVIDIA's value for this profile | NVIDIA ships this profile with this value, and nobody has changed it. |
| From the global profile | Not stored here. The global profile's value applies. |
| Driver default | Not stored anywhere. The driver's compiled-in default applies. |

Values are named where NVIDIA names them. Those names come from `NvApiDriverSettings.h` in
NVIDIA's public [NVAPI SDK](https://github.com/NVIDIA/nvapi), which is MIT-licensed (see
[THIRD-PARTY-NOTICES.md](../THIRD-PARTY-NOTICES.md)). A setting that takes a number -- frames
per second, frames queued -- is shown and typed in decimal; one that takes a code is shown in
hex, as NVIDIA writes it. A value the SDK does not name is shown as its number, and so is a
setting the driver does not name.

Nothing is filled in from community lists. That is the one place this tab deliberately differs
from Profile Inspector, which ships its own names for undocumented settings: most of what NVIDIA
predefines for a game is undocumented, so a game's profile reads as hex ids here. A name nobody
can check is worse than a number, in a program whose point is that it can tell you what it did.

## Why the settings are not rated

Every tweak in the catalog carries an evidence rating and a docs page saying what it is worth.
The raw driver settings have neither, and the tab says so rather than inventing one. Whether
*Maximum pre-rendered frames = 1* helps depends on the game, the engine and where the bottleneck
is. The common settings get notes on what they do and what they cost, which is a different claim
from saying they help.

The few that do have evidence behind them are under *Suggested*, below, rated the way the
catalog rates tweaks.

## Suggested

*All settings* / *Suggested* at the top of the tab switches between the inspector and three
changes with evidence behind them, for whichever profile is open. Each card says what it does,
when it helps, what it costs and where the evidence is; shows whether it is already in force on
that profile, and what its settings are now; and is applied and undone like any other change.

**None of them raises average FPS.** What they improve is input lag and smoothness, and only in
the conditions each one gives. In a game that has NVIDIA Reflex, turning Reflex on in the game
does more than any of them.

### Low Latency Mode: On -- measured

Writes *Maximum pre-rendered frames* = 1: the CPU may prepare one frame ahead of the GPU. This is
what the NVIDIA Control Panel's Low Latency Mode "On" sets.

**How much this is worth, honestly.** It lowers input lag when the GPU is the bottleneck, which
is when frames queue up waiting for it; NVIDIA documents it and latency testers have reproduced
it. When the CPU is the bottleneck the queue is already empty and it does nothing. A game using
Reflex overrides it whatever it is set to. The cost is a little smoothness when the CPU is close
to being the bottleneck, because there is no queued frame to absorb a slow one.

The Control Panel's "Ultra" setting is not offered: it adds a frame-rate cap through an
undocumented companion setting, and this tab writes only settings NVIDIA documents.

Sources: [NVIDIA, system latency optimization guide](https://www.nvidia.com/en-us/geforce/guides/system-latency-optimization-guide);
[Blur Busters, G-SYNC 101](https://blurbusters.com/gsync/gsync101-input-lag-tests-and-settings/14/).

### G-SYNC with V-Sync and a frame cap -- measured

Three settings, applied and undone together: *Vertical Sync* on in the driver, *G-SYNC* allowed
for the profile, and the *Frame Rate Limiter* set below the refresh rate. The cap is prefilled
with the primary display's refresh rate less 3 (141 at 144 Hz) and can be changed; a cap at or
above the refresh rate is refused, because it would not keep the frame rate inside the G-SYNC
range. Only what is not already in force is written: G-SYNC is allowed by default, so on most
profiles that part is left alone rather than copied.

**How much this is worth, honestly.** On a G-SYNC or G-SYNC Compatible display this is Blur
Busters' measured recommendation: no tearing, with input lag close to V-Sync off. The cap is the
part that matters most -- without it, reaching the refresh rate brings V-Sync's lag back. On a
display without G-SYNC it is plain V-Sync and adds input lag, so skip it. Where the game has its
own frame limiter, use that at the same cap instead: Blur Busters measured in-game limiters as
lower latency than external ones. G-SYNC itself has to be enabled in the Control Panel's display
settings, which this does not change.

Sources: [Blur Busters, G-SYNC 101: optimal settings](https://blurbusters.com/gsync/gsync101-input-lag-tests-and-settings/14/);
[in-game vs. external FPS limiters](https://www.blurbusters.com/gsync/gsync101-input-lag-tests-and-settings/11/).

### Power management: Prefer maximum performance -- plausible

Keeps the GPU's clocks up instead of letting them drop when there is little to do.

**How much this is worth, honestly.** The mechanism is real: in a game that loads the GPU lightly
or unevenly, clocks that drop between frames can show up as frametime spikes. But no controlled
frametime study of it turned up, only explanations and anecdotes, so it is rated plausible. In a
CPU-bound game, or one that already keeps the GPU busy, it changes nothing. It costs power and
heat, which is why the card warns when the open profile is the global one: set it on a game's
profile instead.

Source: [NVIDIA Control Panel reference, Manage 3D Settings](https://www.nvidia.com/content/Control-Panel-Help/vLatest/en-us/mergedProjects/nv3d/Manage_3D_Settings_(reference).htm).

### Left out, and why

- **Shader cache size.** A larger cache plausibly means fewer recompiles, but NVIDIA does not
  document the units of the size setting, so there is no honest value to write.
- **Texture filtering quality: High performance.** A negligible gain on a modern GPU, for a small
  cost in image quality.
- **Threaded optimization.** Game-dependent in both directions.
- **Forcing Resizable BAR through the profile.** Gains in some games, losses in others, and it
  uses undocumented settings.

## Changing things

**A setting.** Pick a value from the list, or type one (`0x00000001` or `1`). A number outside
the range NVIDIA documents for that setting -- 2000 for a limiter that tops out at 1023 -- is
refused before anything is written, with the range in the message.

**Reset.** On a value that is not NVIDIA's, the editor offers to put NVIDIA's own state back.
What that means depends on the profile, and the button says which:

- *Reset to NVIDIA's value* -- NVIDIA ships this profile with a value for the setting.
- *Remove from this profile* -- it does not, so the value is removed and the game inherits again.
- *Reset to driver default* -- on the base profile, where removing the value leaves the default.

A reset is a change like any other: journaled first, and undoable. On the base profile it is
offered only for a value that differs from a default the driver documents, because the driver
reports every base-profile value as user-set, NVIDIA's own included.

**Undocumented settings.** A setting neither the driver nor NVIDIA's SDK names is listed as
*Undocumented setting* with its id underneath, after the named ones, and the editor says that
what it does is not public. The base profile carries one (`0x207514C5`); most of what NVIDIA
predefines for a game is like that. Nostos does not guess at names for them.

**A new profile.** *New profile* takes a name and a program, both at once, because the driver
matches games to profiles by program and a profile without one does nothing. The program is a
bare file name ending in `.exe`, never a path. The driver lets a program belong to only one
profile, and a path and a bare name for the same file are exactly where its own bookkeeping is
known to go wrong; Profile Inspector carries a workaround for it. A program already in another
profile is refused, and the message names that profile.

**Another program on a profile.** *Add program* in a profile's header attaches one more. Not on
the global or base profile, which every game already inherits from.

## Changes are tweaks underneath

Each change goes through the same engine as everything else. The tab builds an id for what it
is changing, and the registry resolves it on demand (`NvidiaChanges.TryCreate`), so none of
these are listed in the catalog:

```
nvidia:<profile name>:<setting id in hex>          a setting
nvidia:Base Profile:1057EB71

nvidia-app:<profile name>|<program>                a program on a profile
nvidia-app:My Game|mygame.exe
```

From that point each is an ordinary tweak:

- **The prior state goes to the journal before the driver is touched.** For a setting that is
  the value and which of three states it was in: inherited, NVIDIA's predefined value, or a
  value somebody stored. For a program, whether the profile existed before.
- **Undo puts back that state, not just the number.** An inherited setting is deleted from the
  profile so it inherits again. A predefined one is restored with
  `NvAPI_DRS_RestoreProfileDefaultSetting`. A stored one gets its old value back. A program is
  taken off again, and a profile Nostos created goes with it once nothing is left on it.
- **Changing the same setting twice still undoes to the original.** The journal keeps the
  oldest snapshot.
- ***Revert everything* includes these changes,** newest first, so
  settings changed on a profile Nostos created are put back before the profile goes. History
  lists them as *NVIDIA: Power management mode (Base Profile)* and *NVIDIA: mygame.exe on 'My
  Game'*, and they count towards the window's *changes managed by this app*.
- **Undoing the program that created a profile** from the tab first undoes any other program
  Nostos put on that profile, so the profile does not outlive the change that made it. A program
  somebody else attached keeps the profile, and is never touched.

Only programs Nostos attached can be taken off. A program NVIDIA attached can carry matching
rules (a launcher, a file that must sit beside it) that a re-add by name would lose, so there is
no honest way to put it back.

### Run by the app, not the service

The driver accepts these writes from the signed-in user, as it does from the NVIDIA Control
Panel, so the window makes them itself: `SplitBackend` routes every NVIDIA id locally. The
service refuses them, and leaves them out of its half of *Revert everything* -- the app reverts
them straight afterwards. Whether NvAPI's settings functions behave the same for SYSTEM in
session 0 has not been established, and a revert that half-works there would be worse than one
that is never attempted. It also means these work with an installed service built before the
tab existed.

### Never re-applied behind your back

The service re-applies catalog tweaks that Windows Update has reset. It does not re-apply these
(`ReappliesOnDrift = false`). When a driver setting drifts, the likely cause is that you changed
it in the NVIDIA Control Panel, and putting the old value back every half hour would overrule
that decision.

### One loaded session, checked against the files

Loading the database takes about a quarter of a second, and one change used to load it five
times: read, capture, apply, verify, read back. `DriverProfiles` now keeps one session loaded and
reuses it while the database files (`nvdrsdb0.bin`, `nvdrsdb1.bin`, `nvdrssel.bin`) have the same
size and last-write time they had when it was loaded. Anything that saves -- the Control Panel,
Profile Inspector, a driver update -- changes them, and the next call loads again. Every write,
and every call that fails, discards the session afterwards, so nothing ever sees edits that were
not saved. A change now takes about 0.35 s instead of 1.8 s.

## Limits

- **Only number (DWORD) settings can be changed.** String and binary settings are shown, so the
  profile is described completely, but are read-only, and cannot be reset: there is no way to
  put a string value back that this program could vouch for.
- **No checkboxes for bit-flag settings.** NVIDIA documents two, and one of them packs multi-bit
  fields into a single number, so a checkbox per bit would misdescribe it. Their named values
  are in the picker like any other setting's.
- **Profiles cannot be renamed or deleted, except one Nostos created**, which goes when its
  program is undone. Deleting somebody else's profile has no prior state a revert could restore.
- **Without an NVIDIA driver,** the tab says why (usually that `nvapi64.dll` is missing) and
  shows nothing else. The DLL is loaded from System32 only, never from beside the executable.

## Regenerating the value names

```
curl -L -o NvApiDriverSettings.h https://raw.githubusercontent.com/NVIDIA/nvapi/main/NvApiDriverSettings.h
python scripts/gen-nvidia-labels.py NvApiDriverSettings.h
```

This rewrites `src/Nostos.Win32/Nvidia/driver-settings.json`, which is embedded in the build. It
records each setting's name, its named values, its default and, where the SDK declares one, the
range of numbers it takes; bit-mask and shift members of packed fields are left out. The script
reads the header as text and executes nothing from it.
