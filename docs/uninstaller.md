# The Apps page

Everything installed on this PC, in one list, with a Remove button on each row.

## What it lists

Six sources, merged, with duplicates taken out:

| Source | Where it is read from |
|---|---|
| Machine-wide programs | `HKLM\…\CurrentVersion\Uninstall` |
| Machine-wide, 32-bit | the same key as a 32-bit program sees it |
| Per-user | `HKCU\…\CurrentVersion\Uninstall`: Discord, most launchers |
| Microsoft Store / MSIX | Windows' package repository |
| scoop | `~\scoop\apps` |
| Chocolatey | `%ProgramData%\chocolatey\lib` |

Patch records, system components and shared runtime packages are left out by Windows' own rules.

**A program that was never installed is not listed.** A game unzipped into `D:\Games` and run from there
registers nothing, so there is nothing to find. The page says so at the bottom.

## How big it is, and where

Each row shows the program's folder under its name, and how much space it takes on the right. Clicking the
folder opens it in Explorer.

- **The folder** is the one the installer recorded, or a Store package's own folder. Many installers record
  none; then it is worked out from the program's own file and, failing that, from where its uninstaller sits.
  The tooltip says which. A folder many programs share is never used: Program Files itself, the Windows folder,
  Common Files, the installer caches, the temp folder, a drive root. A program without any says "Install folder
  not recorded".
- **The size** is measured by adding up the files in that folder, once the page is opened. Until then, and for a
  program with no folder, it is the installer's own estimate and labelled as such: a launcher that downloaded
  80 GB of game afterwards may have claimed 2 MB. Junctions are not followed. Another listed program's folder
  inside this one is not counted, so Steam's size is not that of every game in it. Counting stops at 400,000
  files, and the row then says "at least".
- **Largest first** sorts by that size. The count at the top carries the total of what is showing, with a folder
  two entries share counted once.
- **Search** matches name, publisher and folder, so `D:\Games` finds what is installed there.

## The Storage view

*Storage*, beside *List*, shows what a drive is full of.

**A bar per drive**, split into parts. The figures under it are buttons, and choose what the table below shows:

| Part | What is in it |
| --- | --- |
| Programs & games | The folders of the programs in the list |
| Windows | The Windows folder, the paging file and the hibernation file |
| Your files | Desktop, Documents, Downloads, Music, Pictures, Videos |
| Program data | `AppData` and `ProgramData`, without any program installed inside them |
| Other | Everything else, including what could not be read |

**A table of the largest things**: programs, folders and files in one list, with the size, the share of the
drive, and a bar against the largest row. A click on a folder or a program shows what is inside it, and the path
above the table leads back up. *Show in Explorer* opens it there; *Manage* finds a program in the list, where it
can be removed. The Recycle Bin can be emptied from its row, after a question. Leftovers that are most likely
wasted space are listed under [Worth a look](cleanup.md#worth-a-look).

Emptying the bin deletes many files at once, the largest first, instead of one after the other as Windows does. How
much is in it hardly matters; how many files it is does. What Explorer does not show goes too: files that programs
moved into the bin without a note of where they came from. What you throw away while it is being emptied stays.

### Where the numbers come from

One scan of the drive, when Storage is first opened and again after *Refresh*. It reads names and sizes, never
contents. An SSD is read several folders at a time and a hard disk one at a time, which is the faster way for each.

Every byte is in exactly one row. A program inside Documents is a program, and a game inside Steam's folder is the
game. Used space that could not be read (restore points, other accounts, folders only an administrator may open) is
a row of its own, so the table always comes to what Windows says is used. Anything under 5 MB is gathered into one
row per folder.

*Windows* reads a little high, because Windows stores some files once under two names and adding up folders counts
both. Files OneDrive keeps online are left out, because they take no space.

## Icons

These are tried in turn, and the first hit wins:

1. The icon the publisher named in the registry, if that file still exists.
2. The icon Windows Installer cached when the program was installed.
3. For a Store app, the logo inside its package.
4. The program's own uninstaller, unless that belongs to Windows (`msiexec`, `rundll32` and the like).
5. The largest program in the install folder.
6. For an MSI package with none of these, such as the Visual C++ runtimes, the icon Windows uses for installer
   packages.

Anything else gets one or two letters on a coloured tile, the same colour every time.

## Why is this even listed?

A row exists because something registered it, almost always a key under `…\CurrentVersion\Uninstall`. That key is
not the program: an uninstaller that deletes the files and forgets its own key leaves an entry Windows still
believes in. **Details** shows whether that is the case.

**What put the row here**, in full and selectable, so a key can be pasted into regedit:

```
Registered at   HKEY_CURRENT_USER\SOFTWARE\…\Uninstall\Riot Game teamfighttactics.live
Uninstaller     C:\Riot Games\Riot Client\RiotClientServices.exe          still there
Icon            C:\ProgramData\Riot Games\Metadata\…\teamfighttactics.ico gone
```

**Whether it is still true.** Each path the entry records is checked, and the summary says whether all of them,
none, or some are still there.

**What it owns**: each folder and registry key found under its name, an icon file it records outside them, and the
entry itself, with sizes. Anything that looks like your own files is marked.

### Removing it, all of it or one piece of it

**Each thing on that list has its own Remove button**, and **Remove the entry and everything listed** takes all of
them, without running an uninstaller. That is for a program that is already gone: there `Remove` has no uninstaller
to run, or one that does nothing, and the entry stays. For a program that is still there, use `Remove`; the panel
says so.

- What the program owns is **read again from the machine before anything is removed, and the path has to be on that
  list.** Without this check, naming a program would be enough to recycle any folder.
- The uninstaller itself is never offered. Without it, a program that is still installed could no longer be removed
  properly.
- **Only a registry entry can be removed on its own.** A Store package, a scoop folder or a Chocolatey one is the
  program itself.
- **The entry goes last**, so if something fails half way the row is still there with the rest of it.
- Folders that look like saves or settings are kept, here too. Each can still be removed with its own button.

A machine-wide registry key, or a folder under Program Files, ProgramData or Windows, needs administrator rights.
Such a row says **Needs administrator** before anything is pressed.

## Removing something

**First, the program's own uninstaller runs**, the same one Windows would run. It runs unattended where that is
supported: a Store package, a scoop or Chocolatey package, an installer that registered a quiet uninstall command,
or an MSI. An MSI installed for all users shows a progress bar, because without any window Windows could not ask
for administrator rights. Everything else opens its own window and asks its questions. **The row says which it will
be**: "unattended" or "asks questions".

Nostos never elevates itself. An uninstaller that needs administrator rights raises its own prompt, as it would from
Windows Settings. Many hand over to a copy of themselves and end at once; Nostos waits for the copy as well. One
that is still running after ten minutes is left alone, and the row says so.

**Then the leftovers are swept up**: folders and registry keys that still bear the program's name.

## How leftovers are found, and what protects you

Finding leftovers is **name matching, and name matching is guesswork.** Knowing for certain what an installer
created would take a kernel driver that watched it, which this program will not ship. A great many games keep their
saves in `%LOCALAPPDATA%\<GameName>`, which looks like a leftover by every rule. So:

### Nothing is deleted

- **Folders go to the Recycle Bin**, where Windows can put them back.
- **Registry keys are exported to a `.reg` file first**, into `%ProgramData%\Nostos\removed\`, and only then
  removed. `reg import` puts one back.
- **A folder that looks like yours is kept**, and the row names it: one with saves, screenshots, profiles, replays
  or configuration in it.
- **A failure never turns into a delete.** If the Recycle Bin cannot take something, or a key cannot be exported, it
  stays where it is and the row says why. That includes network and removable drives, which have no Recycle Bin. For
  a folder too large for the bin, Windows itself asks before deleting it for good.

### The guessing is as narrow as it can be

- A folder must match the program's name **in full**. Matching part of a name is how uninstalling "Microsoft Teams"
  would propose `%LOCALAPPDATA%\Microsoft`, with Edge, OneDrive and Windows' own state in it.
- Only fixed places are looked in, directly or under the publisher's name: `%LOCALAPPDATA%` and its `Programs`,
  `%APPDATA%`, `%ProgramData%`, `Documents\My Games`, and the install folder the program recorded. The disk is never
  searched.
- The registry side is a fixed list too: `HKCU\Software`, `HKLM\SOFTWARE` and its 32-bit half, and the program's own
  uninstall entry. The publisher's own key is never proposed, since it usually holds settings for their other
  programs.
- A name shorter than three characters produces nothing.
- Some places are refused whatever the match says: a drive root, Windows and everything in it, Program Files,
  `ProgramData`, the AppData folders, the user profile, Desktop, Documents, and `Program Files\WindowsApps`.

**Only programs from classic installers are scanned.** Store packages, scoop and Chocolatey own their folders and
clean up themselves, so a scan would only find things that are not leftovers.

### The exit code is not the evidence

A Steam game's uninstaller hands the request to the Steam already running and **ends at once, reporting success**,
long before Steam has asked whether you meant it. Epic and other launchers do the same. A sweep that believed it
would recycle the game while you were still deciding, or after you pressed Cancel.

So after the uninstaller returns, Nostos looks at the machine again. If the program is still registered, nothing is
swept, and the row says so and suggests finishing in the launcher.

## In History

A removal is recorded once the program is really gone, with what the sweep did; a cancelled one is not. **Revert
everything** leaves removals alone: reverting a tweak must not try to reinstall Discord. The way back is the Recycle
Bin and `reg import`.

## Known limits

- **A machine-wide registry leftover needs administrator rights.** The uninstaller asks for its own, but the sweep
  runs in Nostos, so such a key stays unless Nostos was started as administrator.
- Many installers give no size, and a program without a folder then has none to show.
