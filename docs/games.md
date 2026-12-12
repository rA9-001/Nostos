# The Games tab

The games on this PC, and the settings Windows keeps for each one:

- **Graphics processor**: which GPU the game runs on. The same setting as Settings › System ›
  Display › Graphics. It matters on laptops and on desktops with both integrated graphics and a
  graphics card.
- **Optimizations for windowed games**: lets a game in a window or borderless window present
  frames the way fullscreen does, which lowers latency and allows variable refresh rate.
  Windows 11 version 22H2 and later.
- **Fullscreen optimizations**: the switch on the program's Properties › Compatibility tab. On
  by default and best left on for most games; turning it off is for an older game that
  stutters, alt-tabs badly or ignores its refresh rate in fullscreen.

And the game's **NVIDIA profile**: which driver profile the driver applies to it, with a button
that opens that profile on the NVIDIA tab. The profile is edited there, not here.

**Every change is journalled.** The prior value is written down before anything is touched,
the row says "Changed by Nostos" with an Undo button, and History and Revert everything include
it. Undo puts back exactly what was there before, including "nothing set".

## Which games it finds

| Launcher | Read from |
| --- | --- |
| Steam | `libraryfolders.vdf` and each library's `appmanifest_*.acf` |
| Epic | `%ProgramData%\Epic\EpicGamesLauncher\Data\Manifests\*.item` (engines, plug-ins and unfinished installs are left out) |
| GOG | `HKLM\SOFTWARE\WOW6432Node\GOG.com\Games` (DLC is left out) |
| Ubisoft Connect | `HKLM\SOFTWARE\WOW6432Node\Ubisoft\Launcher\Installs` |
| Battle.net, Riot, Rockstar, EA app | Windows' own list of installed programs, by publisher, with the launchers themselves left out |

Anything else, or a game copied in by hand, is added with **Add a game…** by picking its
program, and remembered. A game two sources list is one row.

## Which program is the game

Windows keeps these settings per program, keyed by the program's full path, and a launcher
does not say which program draws the frames. So the tab looks at every program in the game's
folder and picks:

1. An Unreal Engine **Shipping** build (`Binaries\Win64\Name-Win64-Shipping.exe`). The program at
   the top of an Unreal game's folder is a small bootstrap that starts this one, and a setting on
   the bootstrap does nothing.
2. Otherwise the program the launcher names, when it names one (Epic, GOG).
3. Otherwise the best guess: the largest program, named after the game, not too deep in the
   folder. Installers, uninstallers, crash reporters, anti-cheat, redistributables and web
   helpers sink to the bottom.

The pick is shown, and the list beside it holds every other program in the folder, so a wrong
guess is one click to correct. The correction is remembered.

## How the settings are stored

Both are shared strings, so the tab only ever changes its own part:

```
HKCU\Software\Microsoft\DirectX\UserGpuPreferences
    C:\...\game.exe = "GpuPreference=2;SwapEffectUpgradeEnable=1;"

HKCU\Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers
    C:\...\game.exe = "~ DISABLEDXMAXIMIZEDWINDOWEDMODE"
```

`GpuPreference` is 0 or absent for "let Windows decide", 1 for power saving, 2 for high
performance; `SwapEffectUpgradeEnable` is 1 for on and 0 for off. Other compatibility flags in
the second value belong to whatever set them and are left alone. A value left empty is removed,
which is how Windows stores "nothing set".

These are the signed-in user's own settings, so the window makes the change itself. The
background service, running as SYSTEM, would write into its own registry hive instead, so it
refuses these and leaves them out when it reverts everything; the window reverts them.

## From the command line

```
nos games                                         # every game, its program, what is set, and the ids
nos apply "game:gpu:C:\...\game.exe" --set value=2
nos revert "game:gpu:C:\...\game.exe"
```

Values: `gpu` 1 or 2, `windowed` 1 or 0, `fullscreen` 1 (fullscreen optimizations off); any of
them `default` to let Windows decide.

## What it does not do

- **Microsoft Store and Xbox games.** Their programs live under `WindowsApps`, where the
  per-program settings are keyed differently; Settings › Display › Graphics handles them.
- **Machine-wide compatibility flags** (the same `Layers` key under HKLM) are not read or changed:
  they apply to every user and need administrator rights.
- **Launch options and in-game settings.** Those belong to the launcher and the game.
