# The Startup tab

Everything that starts with Windows, in one list, with a switch on each row: programs, scheduled
tasks and other software's services. Above it, how long the last start of Windows took, and what
each entry costs once it is running.

On a gaming PC this is usually the largest background load on the machine and the one nothing
in the tweak catalog can touch: Razer Synapse, an EA launcher, a Discord updater, an NVIDIA tray
icon. Between them they outweigh anything a registry tweak reclaims.

## Why it is not a tweak

Every other change this program makes is a `ITweak` with a docs page, a risk rating and an
evidence claim. Startup entries are none of those, and forcing them into that shape would have
been dishonest, because **the catalog cannot know what is installed on your machine**. There is
no defensible risk rating for "Razer Synapse": it is essential if you have a Razer mouse whose
DPI you set in software, and pure background load if you do not. That is a fact about you.

So the tab shows what is actually there and gets out of the way. It makes no claim about frames.

## Nothing is deleted

Switching a row off writes the same record Task Manager's Startup tab writes:

```
HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run
HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run
HKLM\SOFTWARE\...\StartupApproved\Run32
HKCU\SOFTWARE\...\StartupApproved\StartupFolder
```

The Run value or the shortcut itself is never touched. This buys three things:

- **Turning it back on restores exactly what was there**, because it was never removed.
- **Task Manager and Nostos agree.** Change it in either one and the other shows the change.
  Two tools with two private notions of "disabled" is how a machine ends up in a state neither
  of them can explain.
- **Uninstalling Nostos leaves nothing behind** that Windows cannot manage on its own.

The alternative — delete the Run value, remember it in our own journal — is what most debloaters
do, and it is why uninstalling one of them can leave a machine that has quietly forgotten how to
start its own audio driver.

### The approval byte is a bitmask, not an enum

Worth writing down, because getting it wrong produces a list that looks right:

| First byte | Meaning |
|---|---|
| `0x02` | enabled, never touched |
| `0x06` | enabled, after being switched back on |
| `0x03` | disabled |
| `0x07` | disabled, with the upper bits set to something |

**Bit 0 is the disabled flag.** Reading the byte as a value — "2 means on, 3 means off" — works
on most machines and then silently reports one entry backwards on a machine that has an `0x06`
or an `0x07` in it. The machine this was developed on has an `0x07`: Windows Security's tray
icon, switched off.

Writing follows from the same fact. Nostos starts from whatever bytes are already there and
flips bit 0, rather than writing a constant, so the upper bits survive a round trip. Verified:
`07` → enable → `06` → disable → `07`.

## What it lists

| Source | Where |
|---|---|
| Machine-wide Run | `HKLM\...\CurrentVersion\Run` |
| Machine-wide Run, 32-bit | the same key as a 32-bit program sees it |
| Per-user Run | `HKCU\...\CurrentVersion\Run` |
| All-users Startup folder | `%ProgramData%\Microsoft\Windows\Start Menu\Programs\Startup` |
| Your Startup folder | `%AppData%\Microsoft\Windows\Start Menu\Programs\Startup` |
| Scheduled tasks | tasks with a sign-in or start-up trigger, outside `\Microsoft\` |
| Services | other software's services set to start automatically |

In the app, what is switched on comes first and what is off after it, each by name. A row that
is switched moves to the other half.

A filter above the list narrows it to programs, scheduled tasks or services.

### Scheduled tasks

Plenty of software starts itself from a scheduled task rather than a Run key: updaters, overlays,
vendor tools that want administrator rights without a prompt. Task Manager does not show these,
which makes them the part of a slow start people cannot find.

They are read with `schtasks /query /xml`, whose output is the tasks' own XML and so the same in
every language. Listed: tasks with an active sign-in or start-up trigger that run a program.
Not listed: everything under `\Microsoft\`, which is Windows itself. Switching one off is Task
Scheduler's own *Disable*; the task is never deleted. Without administrator rights Windows lists
only the tasks this account may read, so the list can be shorter there.

### Services

Other software's services set to start automatically: updaters (Google, Brave, Edge), launcher
helpers, VPNs, vendor tools. Windows' own services (anything under the Windows folder) are not
listed — switching those is what the tweaks are for, one considered change at a time — and
neither are Windows Defender, protected services or Nostos's own service.

Switching one off sets it to **start when needed** (manual), not *disabled*, so a program that
asks for its service still gets it. A mark (`NostosStartedAutomatically`) is left in the
service's own registry key so that it stays on the list as *off*, and so that switching it back on
restores exactly the start it had, delayed or not.

Tasks and services are machine-wide: they need the service or an elevated window to switch, the
same as the all-users Run keys.

## How long Windows takes to start

The card above the list splits the last start into the three parts a person could look into,
from records Windows keeps and any account can read:

| Part | From |
|---|---|
| Firmware, before Windows | `FwPOSTTime` under `Session Manager\Power` — Task Manager's "Last BIOS time" |
| Windows, until you signed in | System log: Kernel-General 12 (the kernel's own start time) to Winlogon 7001 for this account |
| After sign-in | the entries below that are running, their memory, and when the last of them started |

Kernel-Boot 27 says whether it was a full start, Fast Startup or a resume, and the card says so:
after Fast Startup, drivers and services did not start fresh.

The time to sign-in includes however long the sign-in screen waited, and the card says that in
words rather than guessing it away. An average over the recent starts sits underneath, leaving
out any where sign-in came more than five minutes later, which is someone who walked away rather
than a slow PC.

**Over time.** Every start still in the log goes into `health.json`, so the chart under the card
reaches back further than the log does (up to 200 starts). It shows one bar per start, the last
30, and a sentence comparing the typical (median) start this week with the four weeks before;
less than five seconds and a fifth either way is not called a change.

With the watcher installed, the chart shows **ready after sign-in** instead: the watcher starts at
sign-in and notes when the processor has been mostly idle (under 15 %) for five seconds in a row,
up to five minutes. That is the part the entries on this page cost, without the wait at the
sign-in screen. It also notes which programs were set to start, so a slower week can name what
was added since.

**Proof.** When programs stop starting at sign-in, the card compares up to five starts on either
side of the change and says how much sooner the PC was ready, when it is at least three seconds
and a tenth.

**Start later.** This account's own Run entries can start a minute after sign-in instead: a
scheduled task in `\Nostos\Start later\` with a sign-in trigger and a one-minute delay, running
as this account with its normal rights, and the Run entry switched off the usual way. Both are the
account's own, so no administrator prompt; the task keeps working if Nostos is removed. **At
sign-in again** deletes the task and switches the entry back on, and so does the row's switch.

Windows also keeps a more detailed boot log (Diagnostics-Performance) and the per-program
figures behind Task Manager's "Startup impact", but only administrators may read either, and
recent builds often leave them empty. A page built on them would be blank for most people.

### What each entry costs

Each row that is switched on says when its program started and how much memory it holds now —
"Started 9.9 s after sign-in · 18 MB in use now" — counting every copy of the program together.
The memory comes from the same snapshot Task Manager reads. The path and start time need the
process to answer, which Windows allows for nearly everything an account owns; system-owned
processes (most services) answer only to administrators, so without them a service is found by
its file name and shown with its memory but no start time.

A program started more than five minutes after sign-in was opened by someone, not by Windows, and
is not credited to the start. An entry that is switched off shows nothing, even when its program
happens to be running.

## Icons

Each row carries the program's own icon, read from the executable with `SHGetFileInfo` and
decoded straight out of the icon's bitmaps. It is the fastest way to recognise a program, and
the reason this list reads better than a column of registry value names.

Two cases are handled that a naive version gets wrong:

- **Icons older than 32-bit colour** carry no alpha channel and come back fully transparent —
  an invisible icon rather than a missing one, which looks like a bug in the list. The shape is
  taken from the icon's AND mask instead.
- **Store apps** launch through a zero-length reparse point under `WindowsApps` that the shell
  cannot open on the file's behalf, so it has no icon to give. The generic icon for the file
  type is used instead. Teams is exactly this case.

## Who does the writing

The same split as the tweaks, decided per entry:

- **Per-user entries** are written by the app, in your own session. `HKCU` inside the
  LocalSystem service is *SYSTEM's* hive — the write would succeed and change nothing you would
  ever see.
- **Machine-wide entries** go to the service, which is the only part of the program that can
  write `HKLM`.

The pipe carries "switch the entry called `machine-run:Portmaster`", never a registry path and a
payload. The service resolves that id against the live machine and refuses anything that is not
already a startup entry, so an unprivileged caller cannot use this to reach the rest of the
registry.

If the write is refused — no service installed, and the app not elevated — the row stays where it
was and the reason appears above the list. **The row never shows a state the machine does not
have.**

## It is in the History tab, but not in Revert everything

Every switch is recorded, so the History tab stays a complete account of what this program did:

```
▼  Startup off — KeePassXC
   It no longer runs when you sign in. Switch it back on in the Startup tab;
   nothing was deleted, so it is still listed there.
   KeePassXC → off
```

Both places that can switch an entry — the window and the service — write the same
line, so the tab tells one story wherever the switch was flicked.

**The line is a committed change with no preceding intent**, and that is load-bearing. The
outstanding set that **Revert everything** works from is built out of intents carrying a snapshot,
so a committed-only line is visible in the history and is never something revert goes looking
for. Without that, undoing an unrelated tweak months later would silently turn Razer Synapse
back on.

There is no snapshot because there is nothing to snapshot. Unlike a registry value, where "what
was it before?" genuinely needs a record, the prior state here is one bit, it is visible in Task
Manager, and undoing it is one click in the tab that did it.

