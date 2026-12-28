# Cleanup

Under **Apps & storage**.

Space taken by files that programs rebuild on their own: shader caches, scratch folders, launcher
caches, crash reports. It is usually several gigabytes, and the graphics driver's compiled shaders are
usually the largest part.

## The rule that makes it safe

**A fixed list of named places, never a search for folders that look like caches.**

`Steam\steamapps\downloading`, for example, can hold a paused update of 100 GB or more, in a folder
whose name and contents look exactly like something nobody needs. A cleaner that goes by looks would
take it. So every location is written down, with what it is and what you lose. There are 22 of them, in
`crates/apps/src/cleanup/cleanup_targets.rs`.

### Why these are deleted

Everywhere else in this program, folders go to the Recycle Bin and registry keys are exported before
they are removed. Here files are deleted outright, because **everything on the list regenerates**: a
shader cache on the next launch, a thumbnail on the next folder view, a log on the next run. Recycling
them would free no space until the bin is emptied, and the bin is where the undo for uninstalls is.

The rule for adding a location follows from that: **if it does not regenerate, it does not belong on this
list.**

## What it will not touch

| Refused | Why |
|---|---|
| `steamapps\downloading` | a paused or interrupted download |
| `steamapps\workshop` | mod content somebody chose to install |
| `%USERPROFILE%\Downloads` | files a person put there on purpose |
| `C:\Windows\Prefetch` | Windows uses it to start programs faster and rebuilds it slowly |
| `C:\Windows.old` | the way back to the previous Windows; Windows removes it on its own schedule |
| `pagefile.sys`, `hiberfil.sys` | not caches; their size is a power and memory setting |
| browser profiles | cookies, sessions and saved passwords live beside the cache |
| the Recycle Bin | it is the undo for this program's own removals |

## The rules inside a sweep

- **The folder itself survives.** Only its contents go. Some programs create their cache folder once, when
  they are installed, and assume it from then on.
- **Links are never followed.** A junction or symbolic link under Temp can point anywhere on the machine,
  and following one would turn "empty a cache" into "delete my documents". Every file is deleted through the
  folder that is already open, so a folder swapped for a link half way changes nothing either.
- **A file in use is skipped.** That is the normal case in Temp. The row says how many were left.
- **The two Temp folders have an age rule.** Only what has been untouched for a day is taken, because what is
  there right now may belong to a running installer. The row says how many files are too recent.
- **Shader caches have no age rule.** Clearing one is the standard fix for stutter after a driver update, and
  having to wait a day would defeat that.

## Administrator rights

Windows' own Temp, the Windows Update download cache, the update sharing cache and machine-wide error reports
are outside your profile. Nostos never elevates itself, so without administrator rights these are measured and
left alone. The page says how much more an elevated launch would reach, each affected row carries a **Needs
administrator** badge, and its **Clean** button says what would make it work.

The background service does not do this work: walking a user's folders is nothing a LocalSystem service should do.

## Worth a look

The Cleanup page empties caches that rebuild themselves. The storage view of the Apps page also lists leftovers
among your own files that can be named with confidence, each with why and one button:

| Item | Rule | Button |
|---|---|---|
| A second copy of a download | "name (1).ext" beside "name.ext" of exactly the same size, 1 MB or more | Recycle Bin |
| An installer for a program that is installed | The installer's product name, or the first word of its file name, names a program on the Apps page; downloaded at least 3 days ago, 5 MB or more | Recycle Bin |
| An archive already unpacked | A .zip, .7z, .rar, .tar or .gz beside a folder of the same name, 1 MB or more | Recycle Bin |
| An old installer | .exe, .msi, .msix or .appx in Downloads for a month, 20 MB or more | Recycle Bin |
| A large old download | Anything else of 500 MB or more in Downloads for three months | Recycle Bin |
| A game not played | Steam's own "last played", three months ago, 5 GB or more | Uninstall in Steam (Steam asks) |
| Driver installer leftovers | `C:\NVIDIA`, `C:\AMD`, 50 MB or more | Open in Explorer; deleting them needs administrator rights |
| A program not opened for six months | Windows' Prefetch records, 200 MB or more | Uninstall in Apps |
| The previous Windows | `C:\Windows.old`, 50 MB or more | Disk Cleanup |
| Blue screen memory dumps | `MEMORY.DMP` and `Minidump` in the Windows folder, 50 MB or more | Disk Cleanup |

**Programs not opened** go by the newest Prefetch record of any `.exe` in the program's folder. Without any
record, the row says "not opened since at least" the oldest one Prefetch holds, and only when the program was
installed before that. With fewer than 50 records nothing is said at all. Prefetch is read by the service.
Runtimes, drivers, launchers, security and backup software never count.

Only the top of Downloads is read: a folder there is your own filing. Archives and disk images are never called
installers, since one may hold anything. Each file is listed once, for its most certain reason, and the list holds
the 50 largest.

What only an administrator may remove opens Windows' Disk Cleanup, whose "Clean up system files" covers both.
**Move all to Recycle Bin** asks first and takes only what is certain: second copies, installers of installed
programs, and unpacked archives.
