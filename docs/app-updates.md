# Updating and installing programs

The **Updates** view of the Apps page lists the programs that have a newer version and updates them: the ones you tick, or
all of them at once.

## Where the versions come from

[winget](https://learn.microsoft.com/windows/package-manager/winget/), Windows' own package manager, which comes with
Windows 11 as part of App Installer. Nostos runs `winget upgrade --source winget` and reads its table. Only winget's own
source is asked, because that is the one whose installers winget checks against a published hash.

Nothing is asked until **Check for updates** is pressed, because the check goes to the internet.

## How an update runs

One program at a time, with `winget upgrade --id <id> --exact --silent` and the agreements accepted, so no installer window
asks anything. **Stop after this one** lets the update under way finish and starts no other: an installer stopped half way
leaves a program half old and half new.

A program installed for every user needs administrator rights to update, and one installed for a single account must be
updated without them, because winget refuses it otherwise. So Nostos updates the kind its own rights suit and hands the
other kind to a copy of itself:

- **Running normally**, it starts the copy as administrator. That is one Windows prompt for the whole batch.
- **Started as administrator**, it starts the copy with the desktop's ordinary rights, borrowed from Explorer. No prompt.

The copy opens no window, writes a line per program to a file in Temp that the window follows, and exits. winget is run from
its own folder under Program Files, where only an administrator can write, and never through the `winget` on the PATH, which
is a link in a folder your account owns.

## Leaving programs out

**Exclude** at the end of a row leaves that program out, and **Exclude selected** all the ticked ones at once: for a day, a week,
30 or 90 days, permanently, or for any number of days up to ten years. An excluded program is not counted, cannot be ticked, and
**Update all** passes it by.

The excluded ones are listed below the updates, and before the first check below its button, each with the day it comes back. That
day can be changed there, and **Include again** ends it at once. When the time is up, the program is offered again the next time the
Updates view is opened or a check is run.

This is Nostos' own list, `ExcludedUpdates` in `settings.json` in its data folder, by winget id. Nothing is pinned in winget, and a
program that updates itself still does.

## Checking that it took

An installer can report success and change nothing, and a program can update itself without telling Windows: Rockstar Games
Launcher's files go to the new version while its entry in the list of installed programs keeps the old one, so winget offers
the same update for ever. After a run, Nostos asks winget again. A program still listed at its old version has its own files
read: if they carry the new version it is up to date, the row says so, and Nostos stops listing it until a newer version comes
out. If not, the update is reported as failed.

## When an update fails

The reason is under the program, in words where it can be: winget's own codes for a program that is open or another
installation running, and which processes held it up where the installer's log says so. Otherwise it is the installer's own
exit code, and **Open log** opens the log winget kept.

A failed program keeps two ways forward on its row:

- **Try with installer window** runs the update again with the program's own installer showing, for an installer that wants
  something answered or refuses to start hidden.
- **Replace with new version**, where winget says the installed edition is a different kind from the new one: it removes the
  program and installs the new one, and does not try the install if the removal failed. Before offering that, Nostos looks for
  the publisher's MSI edition under the same id with `.MSI` after it (ImageGlass has one), which upgrades an older MSI in place
  with nothing removed.

Where winget lists a newer version but has no installer that fits this copy, most often because the newer one only installs for
every user and this copy is installed for one account (Docker Desktop is the usual case), the row says so. Nostos remembers that
for this version, in `app-updates-refused.txt` in its data folder, and the next check shows the row unticked with the reason. A
newer version is tried afresh. Such a row offers **Reinstall for every user**: the copy is removed and the new version installed
for every user, so winget can update it from then on.

**Replace** and **Reinstall** both remove a program, so both ask twice, and say in between which folders they keep.

**The data is kept.** Before the removal Nostos closes the program, and a WSL engine named after it (Docker Desktop's
`docker-desktop`), then moves aside the data folders named after it in your profile: under `AppData\Local`, `AppData\Roaming`,
`LocalLow` and as a `.name` folder in your user folder. For Docker Desktop those are `AppData\Local\Docker` with its disk image of
containers and images, `AppData\Roaming\Docker` and `.docker`. They are renamed where they are, to a name ending in `.nostos-saved-`
and the time, which takes no time and no space. After the install the program is closed again, since installers often start what
they installed, and the folders go back; a fresh one the installer made goes to the Recycle Bin.

A folder in use stops it before anything is removed, with whatever was already moved put back. Data that could not be put back
stays where it was saved and is named in the message, and the next **Check for updates** puts it back wherever its place is still
free. That also covers a reinstall cut short by a crash or a power cut.

Some installers are not silent however they are asked. Tesseract's opens the old version's uninstaller with a window before
installing the new one. Nostos cannot answer that window; cancelling it fails that update and leaves the program as it was.

Programs winget lists apart, as needing to be named to be updated, are left out. They update themselves when they start (Discord,
launchers), and winget's update can clash with their own.

## In History

Every update is a line in History: what was updated, to which version, or why it failed. An update cannot be undone from Nostos,
because the older version is gone once the newer one is installed, so **Revert everything** leaves these lines alone.

## Installing programs

The **Install** view sits beside Updates: common programs in categories, each with [its own logo](app-icons.md), and a search of
everything else winget has. Programs already installed are marked, however they got there.

They are installed so that Nostos can look after them afterwards:

- **From winget's own source, by exact id**, so winget recognises the program again for every update.
- **For every user wherever the program offers that.** winget is asked first, per program, whether it has an installer for every
  user. A program that only installs for one account (Discord, Spotify) is installed for it, with ordinary rights.
- **The same way updates run:** one Windows prompt for everything that needs administrator rights, progress in the activity panel,
  and a line in History for each.

Afterwards winget is asked again, and a program is only shown as installed when winget sees it.

## Windows' own apps

The **Windows apps** view lists the apps Microsoft ships with Windows, in four groups: Windows' own useful tools (Calculator, Photos,
Snipping Tool, Terminal and the like), apps that are safe to remove (promotions, trials, and apps Microsoft has discontinued), apps that
are a matter of taste (Copilot, the new Outlook, Teams, Phone Link), and the Xbox apps that Game Pass and games signing in with Xbox need.

It is a fixed list. A package not on it is not offered, so nothing here can take away part of Windows itself.

Removing one is what Settings does: `Remove-AppxPackage` for this account. The app stays in the Windows image, so it can come back.
**Get it back** installs it from the Microsoft Store through winget, by its Store id. Four on the list can no longer be installed from the
Store (Tips, Solitaire, Maps and Cortana) and say so. A big Windows update may put some removed apps back.

Each app shows its own logo: from its package when it is installed, otherwise the Microsoft Store's, fetched in a request that carries only
Store ids and kept in `store-icons` under the data folder for two months. Offline, an app shows its initial.

Every group has **Get all back** for its missing apps, and the top of the page has **Get everything back** for all of them. **Safe to remove**
and **Your choice** also have **Remove all**; the other two groups do not, because removing those is a decision to make one app at a time. Each
change is a line in History.
