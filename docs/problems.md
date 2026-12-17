# The Watcher tab and the background watcher

What went wrong on this PC in the last two weeks, while nobody was looking: the internet
dropping out during a game, a program crashing, a blue screen overnight. Each problem says what
it means and offers the one action that helps. Once installed, the watcher also tries quick fixes
on its own (see [Fixing on its own](#fixing-on-its-own)); otherwise nothing is changed until a
button is pressed.

The watcher is optional. Nostos is one app; the watcher is a small helper beside it that the
user installs from the Watcher tab, or from the question the Welcome page asks on first launch,
and nothing runs in the background until they do. "Not now" is remembered, and the question is
not asked again. Without
it, the tab offers to install it, with what it does and what it costs, and still lists what
Windows recorded, since reading that costs nothing. With it, the tab shows that it is running,
its latest figures (ping against what is normal for the line, packet loss over ten minutes,
memory in use, free space on the Windows drive) and a bar for each look in the last hour, red
where nothing answered. While the tab is open, the figures are re-read every 20 seconds.

The list is the System check's page over its own rules (`ProblemChecks` in `Nostos.Core`), with
the watcher's panel above it. The Welcome page shows the list's count on its first card.

## Where problems come from

Two sources, chosen so that nothing runs that does not have to.

**Windows' own event log**, read when the page opens. Windows records these whether or not any
program is watching, so nothing needs to run in the background for them. Readable by an ordinary
account; nothing from the Security log.

| Problem | Event |
|---|---|
| Program crashed | Application Error 1000, grouped per program per day, with the file it crashed in and the exception code |
| Blue screen | WER-SystemErrorReporting 1001, with its stop code |
| Unexpected shutdown | Kernel-Power 41 / EventLog 6008, one per incident, none when a blue screen explains it; says when the power button was held |
| Graphics driver reset | Display 4101 |
| Drive errors | disk 7, 51, 153 and Ntfs 55, grouped per day |
| Update failed | WindowsUpdateClient 20, with title and error code |

**The background watcher**, once installed, for what Windows keeps no record of:

| Problem | Rule |
|---|---|
| Internet dropped out | Three pings to 1.1.1.1 all fail, still failing ten seconds later. Named by the first layer that failed: no adapter, no address from the router, router not answering, or the internet beyond the router. One problem for as long as it lasts. |
| Websites did not load | The internet answers, the connection's DNS server does not (asked twice). |
| Packet loss | 10 % or more of the last 30 pings (ten minutes) lost; closed below 3 %. A single lost ping never counts. |
| Lag spike | The median ping above twice the line's normal plus 30 ms for three looks in a row. "Normal" is learned from the calm looks of the last hour, and nothing is reported before it has ten of them. |
| Drive almost full | Under 20 GB free on the system drive: the same line the System check draws. |
| Memory full | Over 95 % for three looks in a row, with the program holding the most. |
| Drive got worse | Every six hours, each drive's own health report against its last kept reading: it now says it is failing, more sectors it cannot read, spare blocks below its maker's threshold, or more sectors replaced with spares. Wear and temperature are not on the list; they move slowly or back and forth. Stays open three days, and across a restart, since damage does not undo itself. |

## The watcher

`nostos-watch.exe`, a separate program. `Nostos.exe` carries it inside itself, in both
downloads, so there is one thing to download and no second program lying beside the app;
**Install** writes it out to a `watch` folder beside its log (`%LocalAppData%\Nostos\watch`, or
`data\watch` in a portable copy) and runs it from there. Not the app: it has no window and no
interface library, and is compiled ahead of time with the smallest garbage collector, so it holds
about **4 MB** of its own memory (about 12 MB with the Windows libraries every program shares).
Measured on a desktop: 0.03 seconds of processor time in two minutes.

- **How often:** once a minute, every five minutes on battery. And at once (after fifteen seconds
  to settle) when Windows reports that the network changed. Between looks it waits on one event
  and uses no processor time.
- **What a look costs:** three 32-byte pings and one DNS question, well under a kilobyte. Only
  when the pings fail does it look further, to say where the connection broke. The drive is
  looked at every fifteen minutes; memory every minute, and the list of programs only when
  memory is full.
- **What it writes:** `watch.json`, the problems it saw, what it fixed, its latest figures, the
  last hour of pings and each day's average ping (three weeks of days), in
  `%LocalAppData%\Nostos` (beside a portable copy, in its `data` folder). A few kilobytes,
  written whole through a temporary file after every look. Problems and fixes older than 30 days
  are dropped.
- **What it reads:** `watch-settings.json` beside it, on every look: whether to alert, how far it
  may fix, and the app's language for the alerts' wording. The Watcher tab writes it.
- **False alarms it avoids:** the first look waits 90 seconds after sign-in, while the network
  comes up; waking from sleep is not an outage (the look straight after a clock jump is skipped);
  a failure must still be there ten seconds later; a problem left open when the PC shut down is
  closed at that point rather than continued.

**Install** on the Watcher tab adds "Nostos Watch" to this account's `Run` key and starts it, so
it is listed on the Startup page with its memory like everything else that starts with Windows.
**Remove** stops it and takes the entry away. It is off until installed: the app never installs
it on its own. Once installed, the app registers it again each time it starts (the app may have
moved or been updated) and starts it if it is not running. Uninstalling Nostos stops it and
removes the entry.

When the app updates itself, the new version carries the new watcher. The next time the app
starts, it compares the installed copy with the one it carries, and if they differ it stops the
old one, writes the new one and starts it. **Remove** deletes the `watch` folder; the log stays,
so the list keeps what was seen.

A build made without the watcher (a framework-dependent developer build) says so on the tab and
shows the event-log problems only.

## Fixing on its own

When a problem starts, the watcher tries the fixes the user allowed, once per problem, mildest
first. A network problem is given a minute to clear by itself first: most dropouts do (Wi-Fi
reconnecting, the router restarting), and acting on one that would have gone anyway only gets in
the way. They are the first steps Windows' own network troubleshooter takes; asking for a new
address only happens when the PC has none, so nothing working is interrupted. It checks after each step whether the problem is gone (half a minute for the connection
to come back; the free space after a clean) and stops at the first that helped. Each attempt is a
row on the tab, "Automatic fix": what it did, and whether it helped. When nothing helped, the
problem's own row says what to do next, as it always did.

| Problem | Quick fixes (the default) | Deeper fixes (only when allowed) |
| --- | --- | --- |
| Websites do not load (DNS) | Clear the DNS cache | Switch to the fastest public DNS server, as the DNS tweak, so History lists it and can undo it |
| No address from the router | Ask the router for a new address | Restart the network card (the connection drops for a few seconds) |
| The router does not answer | (none) | Restart the network card |
| Drive almost full | Empty the user's temp folder (files older than a day) and old error reports | Clear shader caches, game launcher caches and thumbnails, which are rebuilt when next needed |

Nothing is tried for what a PC cannot fix by itself (no cable or Wi-Fi, the provider's line
down) or what only the user can decide (which program to close when memory is full, a slow or
lossy line). Steps that need administrator rights go to the background service over the same
pipe as Fix my connection; without the service they are recorded as not possible, never tried
another way. Switching DNS is journalled with the origin "watcher".

The tab has the choice: **Try quick fixes** (the default), **Try quick fixes, then deeper ones**,
or **Only write it down**. Under the deeper fixes, **Including switching DNS server** (on) can be
unticked on its own, for anyone who keeps the DNS server their router, school or employer sets.

## Wi-Fi

On Wi-Fi, every dropout, loss or lag problem carries the signal (0 to 100, as Windows shows it)
and the band at the time. With three or more in the last two weeks, one row says what they share:
two thirds or more at a signal under 40 % is a signal that does not reach (move closer, fewer
walls, a cable or a mesh point); two thirds or more at 60 % or better on 2.4 GHz is a crowded band
(the router's 5 GHz network, or a cable).

## Weekly checkup

Once a week, and not in the first quarter of an hour after sign-in, the watcher measures what the
Cleanup page would empty without administrator rights and what Worth a look lists. From 10 GB it
is a row on the Watcher tab (replaced by the next checkup); from 20 GB an alert, at most weekly.
With **Clean caches every week** on (off by default) it first empties temporary files, crash
reports, thumbnails and launcher caches. Not shader caches: games rebuild those while being played, which stutters. The user's own files are only ever counted.

## Why it crashed

A crash row says what most likely caused it, from what Windows recorded (`CrashCauses`):

- **A program:** the file it stopped in. The NVIDIA, AMD or Intel graphics driver, Windows'
  graphics layer (DirectX, Vulkan: usually the driver underneath), an overlay drawing on top of
  it (Steam, Discord, RivaTuner, OBS, ...), sound, the Visual C++ runtime, .NET, a core Windows
  file (the program handed it something broken), the program's own code, or a file from another
  program or plugin. An "illegal instruction" exception points at an unstable overclock or
  undervolt, whichever file it happened in.
- **A blue screen:** the stop code, by its documented name, in seven groups: a driver, the
  graphics driver, memory, hardware (WHEA, clock watchdog), the drive, power state changes, and a
  critical Windows process. Each has its own advice. An unknown code keeps the general advice.

Neither is proof: a program can crash inside the driver and still be at fault, and the driver at
fault in a blue screen is in a memory dump only an administrator may read. But it narrows
"something" to the one or two things worth trying first.

**Common cause.** One row above the crashes when several share a cause no single row can see:
three or more crashes from at least two sources (programs crashing in the graphics driver, driver
resets, graphics blue screens) involving the graphics driver, or two or more memory or hardware
blue screens.

## Alerts

Off unless the user turns on **Alert me** on the Watcher tab. An alert has to be worth the
interruption: when one appears, something needs the user, and it says what to do. So only
problems that are still there after a while and after the watcher's own fixes, and only those
the user can act on (`WatchAlerts.Rule`):

| Problem | Alerts after | Then quiet for |
| --- | --- | --- |
| No address from the router, the router not answering, the internet down beyond it | 2 minutes | 1 hour |
| Websites not loading (DNS) | 3 minutes | 1 hour |
| Packet loss, lag | 15 minutes | 1 day |
| Drive almost full | at once, but only below 10 GB free (the tab warns at 20) | 1 day |
| A drive reporting new damage | at once | 1 day |

Never: memory filling up (a game doing that is normal, and it passes), a cable pulled out or
Wi-Fi switched off (the user knows), crashes and the other problems Windows records itself,
and anything the watcher fixed, since a fixed problem has ended. Each alert names what to do
("Restart the router. On Wi-Fi, move closer to it or use a cable."), and what the watcher
already tried. **Show an example** shows one at once.

The popup is Nostos's own window (`PopupAlert` in `Nostos.Win32`), not a Windows notification,
so it appears whether or not notifications are switched on in Windows; the tweak "Turn off
notification toasts" switches those off, and turning on **Alert me** is the user asking for
these. Plain Win32 and GDI, so the watcher needs no interface library for it. It never takes
the keyboard (shown without activating, and a click does not activate it either), goes after
nine seconds unless the mouse is on it, and a right-click dismisses it. A click opens Nostos on
the Watcher tab (`--open-watcher`), or brings the open window forward. The app writes its own
path into `watch-settings.json` for that. Popups do not go to Windows' notification centre;
the Watcher tab keeps the list.

A popup over an exclusive full-screen game can knock it out of full screen, so during a
full-screen game or video, a presentation, or while the PC is locked
(`SHQueryUserNotificationState`), nothing is shown. The alert comes at the first look
afterwards, if the problem is still there; one that ended in the meantime is never shown. Windows' Do not
disturb is not detectable through a public API and is not honoured.

## This week

Above the settings, while the watcher runs: the last seven days against the seven before.
Program crashes and blue screens (from Windows' records, which reach back two weeks, so they
compare from the first day), internet dropouts, time offline, average ping and problems fixed
automatically. The watcher's own figures compare only once it has a week behind it; until then
the tile says there is nothing to compare yet. Each comparison says Better or Worse in words,
with a dot beside it; the number itself is never coloured. A ping within 10% of last week's is
the same. Fewer fixes is neither better nor worse, so that tile has no verdict.

## Fix my connection

The newest network problem has a **Fix my connection** button. It measures first, then works
through the repairs for the layer that is broken, mildest first, measuring after each step and
stopping as soon as the internet works:

| Broken | Steps |
|---|---|
| No address from the router | ask the router for a new address (`ipconfig /renew`), then restart the network card |
| Router not answering | restart the network card (`netsh interface set interface … admin=disabled/enabled`; switching it back on is retried) |
| Names not resolving | clear the DNS cache, then switch to whichever public DNS server answers fastest right now, as the `network.dns-*` tweak, so History can undo it |
| No adapter, or the internet beyond the router | nothing on the PC can fix that; the report says what to do instead |

Steps that need administrator rights go through the background service, like every other
machine-wide change; without it they are refused with a reason, and the report says so. The
report is the first row of the list afterwards: what was wrong, what was tried, what fixed it.

Renewing an address and restarting a card change no setting, so they are not in History.
