# The Watcher page and the background watcher

What went wrong on this PC in the last two weeks, while nobody was looking: the internet dropping out
during a game, a program crashing, a blue screen overnight. Each problem says what it means and offers
the one action that helps. Once installed, the watcher also tries quick fixes on its own (see
[Fixing on its own](#fixing-on-its-own)); otherwise nothing is changed until a button is pressed.

The watcher is optional: a small helper that you install from the Watcher page, or when Nostos asks on
first launch. Nothing runs in the background until you do, and "Not now" is remembered. Without it, the
page still lists what Windows recorded. With it, the page also shows the latest figures (ping against
what is normal for the line, packet loss over ten minutes, memory in use, free space on the Windows
drive) and a bar for each look in the last hour, red where nothing answered.

The rules behind the list are in `crates/checks/src/system_check/problem_checks.rs` and
`crates/checks/src/watch`.

## Where problems come from

**Windows' own event log**, read when the page opens. Windows keeps these records whether or not any
program is watching, and an ordinary account can read them. Nothing comes from the Security log.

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
| Drive almost full | Under 20 GB free on the system drive, the same line the System check draws. |
| Memory full | Over 95 % for three looks in a row, with the program holding the most. |
| Drive got worse | Every six hours, each drive's own health report against its last kept reading: it now says it is failing, more sectors it cannot read, spare blocks below its maker's threshold, or more sectors replaced with spares. Stays open three days, and across a restart. |

## The watcher

`nostos-watch.exe` is a separate program that `Nostos.exe` carries inside itself. **Install** writes it to
a `watch` folder beside its log (`%LocalAppData%\Nostos\watch`, or `data\watch` in a portable copy) and
adds "Nostos Watch" to this account's `Run` key, so it is listed on the Startup page like everything else
that starts with Windows. It has no window, and runs with Windows' low-power hint. It holds about
2 MB of memory.

- **How often:** once a minute, every five minutes on battery, and fifteen seconds after Windows reports
  that the network changed. In between it sleeps and uses no processor time.
- **What a look costs:** three 32-byte pings and one DNS question. Only when the pings fail does it look
  further, to say where the connection broke. The drive is looked at every fifteen minutes; memory every
  minute, and the list of programs only when memory is full.
- **What it writes:** `watch.json` in `%LocalAppData%\Nostos` (in a portable copy's `data` folder): the
  problems it saw, what it fixed, its latest figures, the last hour of pings and each day's average ping.
  Problems and fixes older than 30 days are dropped, daily averages after three weeks.
- **What it reads:** `watch-settings.json` beside it, on every look: whether to alert, how far it may fix,
  and the language of the alerts. The Watcher page writes it.
- **False alarms it avoids:** the first look waits 90 seconds after it starts, while the network comes up;
  the look straight after waking from sleep is skipped; a failure must still be there ten seconds later; a
  problem left open when the PC shut down is closed at that point.

**Remove** stops it, takes the entry away and deletes the `watch` folder. The log stays, so the list keeps
what was seen. The app never installs the watcher on its own. Once it is installed, the app replaces it with
the version it carries after an update, registers it again if the app has moved, and starts it when it is not
running. Removing Nostos removes it too.

A plain `cargo build` carries no watcher. Such a build says so on the page and shows the event-log problems
only.

## Fixing on its own

When a problem starts, the watcher tries the fixes you allowed, once per problem, mildest first. A network
problem gets a minute to clear by itself first, because most dropouts do. After each step it checks whether
the problem is gone and stops at the first that helped. Each attempt is a row on the page, "Automatic fix":
what it did, and whether it helped. When nothing helped, the problem's own row says what to do next.

| Problem | Quick fixes (the default) | Deeper fixes (only when allowed) |
| --- | --- | --- |
| Websites do not load (DNS) | Clear the DNS cache | Switch to the fastest public DNS server, as the DNS tweak, so History lists it and can undo it |
| No address from the router | Ask the router for a new address | Restart the network card (the connection drops for a few seconds) |
| The router does not answer | (none) | Restart the network card |
| Drive almost full | Empty your temp folder (files older than a day) and old error reports | Clear shader caches, game launcher caches and thumbnails, which are rebuilt when next needed |

Nothing is tried for what a PC cannot fix by itself (no cable or Wi-Fi, the provider's line down) or what only
you can decide (which program to close when memory is full, a slow or lossy line). Steps that need
administrator rights go through the background service; without it they are recorded as not possible.

The page has the choice: **Try quick fixes** (the default), **Try quick fixes, then deeper ones**, or **Only
write it down**. Under the deeper fixes, **Including switching DNS server** (on) can be unticked on its own, to
keep the DNS server your router, school or employer sets.

## Wi-Fi

On Wi-Fi, every dropout, loss or lag problem carries the signal (0 to 100, as Windows shows it) and the band at
the time. With three or more in the last two weeks, one row says what they share. Two thirds or more at a signal
under 40 %: it does not reach (move closer, fewer walls, a cable or a mesh point). Two thirds or more at 60 % or
better on 2.4 GHz: the band is crowded (use the router's 5 GHz network, or a cable).

## Weekly checkup

Once a week, and not in the first quarter of an hour, the watcher measures what the Cleanup page would empty
without administrator rights and what Worth a look lists. From 10 GB it is a row on the Watcher page (replaced by
the next checkup); from 20 GB it is also an alert.

With **Clean caches every week** on (off by default) it first empties temporary files, error reports, thumbnails
and launcher caches. Shader caches stay, because games rebuild those while being played, which stutters. Your own
files are only ever counted.

## Why it crashed

A crash row says what most likely caused it, from what Windows recorded
(`crates/checks/src/watch/crash_causes.rs`):

- **A program:** the file it stopped in. The NVIDIA, AMD or Intel graphics driver, Windows' graphics layer
  (DirectX, Vulkan: usually the driver underneath), an overlay drawing on top of it (Steam, Discord, RivaTuner,
  OBS and others), sound, the Visual C++ runtime, .NET, a core Windows file (the program handed it something
  broken), the program's own code, or a file from another program or plugin. An "illegal instruction" exception
  points at an unstable overclock or undervolt, whichever file it happened in.
- **A blue screen:** the stop code, by its documented name, in seven groups: a driver, the graphics driver,
  memory, hardware (WHEA, clock watchdog), the drive, power state changes, and a critical Windows process. Each
  has its own advice.

Neither is proof. A program can crash inside the driver and still be at fault, and which driver caused a blue
screen is in a memory dump only an administrator may read.

**Common cause.** One row above the crashes appears when several share a cause no single row can see: three or more
crashes from at least two sources (programs crashing in the graphics driver, driver resets, graphics blue screens)
involving the graphics driver, or two or more memory or hardware blue screens.

## Alerts

Off unless you turn on **Alert me** on the Watcher page. An alert appears only for problems you can act on and that
are still there after a while and after the watcher's own fixes:

| Problem | Alerts after | Then quiet for |
| --- | --- | --- |
| No address from the router, the router not answering, the internet down beyond it | 2 minutes | 1 hour |
| Websites not loading (DNS) | 3 minutes | 1 hour |
| Packet loss, lag | 15 minutes | 1 day |
| Drive almost full | at once, but only below 10 GB free (the page warns at 20) | 1 day |
| A drive reporting new damage | at once | 1 day |
| The weekly checkup found 20 GB or more to clear | at once | 1 week |

Never: memory filling up (a game doing that is normal, and it passes), a cable pulled out or Wi-Fi switched off,
crashes and the other problems Windows records itself, and anything the watcher fixed. Each alert names what to do
("Restart the router. On Wi-Fi, move closer to it or use a cable.") and what the watcher already tried. **Show an
example** shows one at once.

The popup is Nostos's own window (`crates/system/src/notifications/popup_alert.rs`), so it appears even when
notifications are switched off in Windows. It never takes the keyboard, goes after ten seconds unless the mouse is
on it, and a right-click dismisses it. A click opens Nostos on the Watcher page. Popups do not go to Windows'
notification centre; the Watcher page keeps the list.

During a full-screen game or video, a presentation, or while the PC is locked, nothing is shown, because a popup can
knock an exclusive full-screen game out of full screen. The alert comes at the first look afterwards, if the problem
is still there. Windows' Do not disturb cannot be read through a public API and is not honoured.

## This week

While the watcher runs, the page compares the last seven days with the seven before: program crashes and blue screens
(from Windows' records, so they compare from the first day), internet dropouts, time offline, average ping and problems
fixed automatically. The watcher's own figures compare once it has a week behind it. Each comparison says Better or
Worse; a ping within 10 % of last week's is the same, and fewer fixes is neither.

## Fix my connection

The newest network problem has a **Fix my connection** button. It measures first, then works through the repairs for
the layer that is broken, mildest first, measuring after each step and stopping as soon as the internet works:

| Broken | Steps |
|---|---|
| No address from the router | ask the router for a new address (`ipconfig /renew`), then restart the network card |
| Router not answering | restart the network card (switching it back on is retried) |
| Names not resolving | clear the DNS cache, then switch to whichever public DNS server answers fastest right now, as the `network.dns-*` tweak, so History can undo it |
| No adapter, or the internet beyond the router | nothing on the PC can fix that; the report says what to do instead |

Steps that need administrator rights go through the background service; without it they are refused with a reason. The
report is the first row of the list afterwards: what was wrong, what was tried, what fixed it.

Renewing an address and restarting a card change no setting, so they are not in History.
