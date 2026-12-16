# Updating programs

The **Updates** view of the Apps page lists the programs that have a newer version and updates
them: the ones you tick, or all of them at once.

## Where the versions come from

[winget](https://learn.microsoft.com/windows/package-manager/winget/), Windows' own package
manager, which comes with Windows 11 as part of App Installer. Nostos runs
`winget upgrade --source winget` and reads its table. Only winget's own source is asked, because
that is the one whose installers winget checks against a published hash.

Nothing is asked until **Check for updates** is pressed, because the check goes to the internet.

## How an update runs

One program at a time, with `winget upgrade --id <id> --exact --silent` and the agreements
accepted, so no installer window asks anything. **Stop after this one** lets the update under way
finish and starts no other: an installer stopped half way leaves a program half old and half new.

A program installed for every user needs administrator rights to update, and one installed for
a single account must be updated without them: winget refuses that outright. So Nostos, running
normally, updates the second kind itself, and hands the first kind to a copy of itself started as
administrator, which updates all of them in turn. That is one Windows prompt for the whole batch.
The copy opens no window, writes a line per program to a file in Temp that the window follows, and
exits. It runs winget from its own folder under Program Files, where only an administrator can
write, and never the `winget` on the PATH, which is a link in a folder your account owns.

Started as administrator itself, Nostos does the same the other way round: programs installed
for every user it updates directly, without a prompt, and programs installed for one account go to a
copy started with the desktop's ordinary rights, copied from Explorer the way Windows starts
programs for you, so winget accepts them. No prompt either way.

## Checking that it took

An installer can report success and change nothing, and a program can update itself without
telling Windows: Rockstar Games Launcher's files go to the new version while its entry in the list
of installed programs keeps the old one, so winget offers the same update for ever. After a run,
Nostos asks winget again. A program still listed at its old version has its own files read: if they
carry the new version it is up to date, the row says so, and Nostos stops listing it until a newer
version comes out; if not, the update is reported as failed rather than done.

## When an update fails

The reason is under the program, in words where it can be: winget's own codes for a program that
is open or another installation running, and an installer's log where the installer wrote down
which processes held it up (Inno Setup does). Otherwise it is the installer's own exit code, and
**Open log** opens the log winget kept.

A failed program keeps two ways forward on its row. **Try with installer window** runs the update
again with the program's own installer showing, for an installer that wants something answered or
refuses to start hidden. Where winget says the installed edition is a different kind from the new
one, Nostos first looks for the publisher's MSI edition under the same id with `.MSI` after it
(ImageGlass has one). Installing that over an older MSI is Windows Installer's own in-place
upgrade, so nothing is removed and nothing is asked. Only where there is no such edition does the
row offer **Replace with new version**, which removes it and installs the new one. That is only done on that click, and the install
is not tried if the removal failed.

Where winget lists a newer version but has no installer that fits this copy, most often because
the newer one only installs for every user and this copy is installed for one account (Docker
Desktop is the usual case), the row says so. Nostos remembers that refusal for that version, in
`app-updates-refused.txt` in its data folder, and the next check shows the row with the reason and
unticked instead of offering it again. A newer version is tried afresh. Such a row offers
**Reinstall for every user**: the copy is removed and the new version installed for every user, so
winget can update it from then on. That, and **Replace with new version**, both remove a program,
so both ask twice, and say between the clicks which folders they keep.

The data is kept. Before the removal Nostos closes the program, and a WSL engine named after it
(Docker Desktop's `docker-desktop`), then moves its data folders aside: the ones in your profile
named after it, `AppData\Local`, `AppData\Roaming`, `LocalLow` and a `.name` folder in your user
folder, which for Docker Desktop are `AppData\Local\Docker` with its disk image of containers and
images, `AppData\Roaming\Docker` and `.docker`. Moved, not copied: next to where they were, under
a name ending `.nostos-saved-` and the time, which is a rename on the same drive, instant and
needing no free space. After the install the program is closed again, since installers often start
what they installed, and the folders go back; a fresh one the installer made goes to the Recycle Bin.

A folder in use stops it before anything is removed, with whatever was already moved put back.
Data that could not be put back stays where it was saved and is named in the message, and the next
**Check for updates** puts it back wherever its place is still free, which also covers a reinstall
cut short by a crash or a power cut.

Some installers are not silent however they are asked. Tesseract's, for one, opens the old
version's uninstaller with a window before installing the new one. Nostos cannot answer that
window; cancelling it fails that update and leaves the program as it was.

Programs winget lists apart, as needing to be named to be updated, are left out. They are ones
that update themselves when they start (Discord, launchers), so a row for one would only be noise,
and winget's update can clash with their own.

## In History

Every update is a line in History: what was updated, to which version, or why it failed. An update
cannot be undone from Nostos, because the older version is gone once the newer one is installed, so
**Revert everything** leaves these lines alone.

## Installing programs

The **Install** view sits beside Updates: common programs in categories, and a search of
everything else winget has. Programs already installed are marked, however they got there.

They are installed so that Nostos can look after them afterwards:

- **From winget's own source, by exact id**, so winget recognises the program again for every
  update, and the edition mix-up described above cannot start.
- **For every user wherever the program offers that.** winget is asked first, per program, whether
  it has an installer for every user; a copy for one account is what winget could not update for
  Docker Desktop. A program that only installs for one account (Discord, Spotify) is installed for
  it, with ordinary rights.
- **The same way updates run:** one Windows prompt for everything that needs administrator rights,
  progress in the activity panel, and a line in History for each.

Afterwards winget is asked again, and a program is only shown as installed when winget sees it.

## Windows' own apps

The **Windows apps** view lists the apps Microsoft ships with Windows, in four groups: Windows' own
useful tools (Calculator, Photos, Snipping Tool, Terminal and the like), apps that are safe to
remove (promotions, trials, and apps Microsoft has discontinued), apps that are a matter of taste
(Copilot, the new Outlook, Teams, Phone Link), and the Xbox apps that Game Pass and games signing in
with Xbox need.

A fixed list, not everything Microsoft signed: the list is the judgement, and a package not on it
is not offered, so nothing here can take away part of Windows itself.

Removing one is what Settings does: `Remove-AppxPackage` for this account. Windows itself is not
changed, and the app is not taken out of the Windows image, so it can always come back. **Get it
back** installs it from the Microsoft Store through winget, by its Store id. Four on the list can no
longer be installed from the Store (Tips, Solitaire, Maps and Cortana) and say so instead, though
the Store still has their logos. A big
Windows update may put some removed apps back; removing them again is one click.

Each app shows its own logo: from its package when it is installed, otherwise the Microsoft
Store's, fetched once in a single request that carries only the Store ids (and one more for
Teams, a desktop program the Store describes elsewhere) and kept in
`store-icons` under the data folder for two months. Offline, an app shows its initial instead.

Every group has **Get all back** for its missing apps, and the top of the page has **Get everything
back** for all of them. **Safe to remove** and **Your choice** also have **Remove all**; Windows'
useful tools and the Xbox apps do not, because removing those is a decision to make one app at a
time.
Each change is a line in History.
