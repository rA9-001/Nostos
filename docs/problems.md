# The Watcher tab and the background watcher

What went wrong on this PC in the last two weeks, while nobody was looking: the internet
dropping out during a game, a program crashing, a blue screen overnight. Each problem says what
it means and offers the one action that helps. Nothing is changed until a button is pressed.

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
| Program crashed | Application Error 1000, grouped per program per day |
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
- **What it writes:** `watch.json`, the problems it saw, its latest figures and the last hour
  of pings, in `%LocalAppData%\Nostos` (beside a portable copy, in its `data` folder). A few
  kilobytes, written whole through a temporary file after every look. Problems older than 30
  days are dropped.
- **What it never does:** change anything. It does not repair, does not notify, does not talk to
  the app. The app reads its file.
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
