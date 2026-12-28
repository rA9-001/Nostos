# The Startup page

Everything that starts with Windows, in one list, with a switch on each row: programs, scheduled
tasks and other software's services. Above it, how long the last start of Windows took; on each
row, what the entry costs now that it is running.

On a gaming PC this is usually the largest background load on the machine, and more than any tweak
reclaims: Razer Synapse, an EA launcher, a Discord updater, an NVIDIA tray icon.

## Why it is not a tweak

A tweak has a page, a risk rating and an evidence claim. Startup entries have none, because **the
catalog cannot know what is installed on your machine**. Razer Synapse is essential if you have a
Razer mouse whose DPI you set in software, and pure background load if you do not. So the page shows
what is there and makes no claim about frames.

## Nothing is deleted

Switching a program off writes the same record Task Manager's Startup tab writes:

```
HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run
HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run
HKLM\SOFTWARE\...\StartupApproved\Run32
HKCU\SOFTWARE\...\StartupApproved\StartupFolder
```

The Run value or the shortcut itself is never touched. So turning it back on restores exactly what
was there, Task Manager and Nostos always agree, and removing Nostos leaves nothing behind that
Windows cannot manage on its own.

In that record, **bit 0 of the first byte is the disabled flag**: `0x02` and `0x06` are on, `0x03`
and `0x07` are off. Nostos flips that bit and keeps the others as they are.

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

What is switched on comes first and what is off after it, each by name. A filter above the list
narrows it to programs, scheduled tasks or services.

### Scheduled tasks

Plenty of software starts from a scheduled task: updaters, overlays, vendor tools that want
administrator rights without a prompt. Task Manager does not show these, which makes them the part
of a slow start people cannot find.

They are read from the Task Scheduler. Listed are tasks with an active sign-in or start-up trigger
that run a program, except everything under `\Microsoft\`, which is Windows itself. Switching one
off is Task Scheduler's own *Disable*. Without administrator rights Windows shows only the tasks
this account may read, so the list can be shorter there.

### Services

Other software's services set to start automatically: updaters (Google, Brave, Edge), launcher
helpers, VPNs, vendor tools. Drivers, everything under the Windows folder, protected services and
Nostos's own service are not listed. For Windows' own services there are tweaks, one considered
change at a time.

Switching one off sets it to **start when needed** (manual), so a program that asks for its service
still gets it. A mark (`NostosStartedAutomatically`) in the service's own registry key keeps it on
the list as *off* and remembers whether its start was delayed, so switching it back on restores
exactly the start it had.

## How long Windows takes to start

The card above the list splits the last start into three parts, from records Windows keeps and any
account can read:

| Part | From |
|---|---|
| Firmware, before Windows | `FwPOSTTime` under `Session Manager\Power`, Task Manager's "Last BIOS time" |
| Windows, until you signed in | System log: Kernel-General 12 (the kernel's own start time) to Winlogon 7001 for this account |
| After sign-in | the entries below that are running, their memory, and when the last of them started |

The card says whether it was a full start, Fast Startup or a resume (Kernel-Boot 27). After Fast
Startup, drivers and services did not start fresh.

The time to sign-in includes however long the sign-in screen waited, and the card says so. The
average over the recent starts leaves out those where sign-in came more than five minutes later,
which is somebody who walked away.

**Over time.** Every start still in the log is remembered (up to 200), so the chart under the card
reaches back further than the log does. It shows one bar per start, the last 30, and a sentence
comparing the typical (median) start this week with the four weeks before. A difference of less than
five seconds or less than a fifth is not called a change.

With the watcher installed, the chart shows **ready after sign-in** once it has measured three
starts: the watcher starts at sign-in and notes when the processor has been mostly idle (under 15 %)
for five seconds in a row, up to five minutes. That is the part the entries on this page cost,
without the wait at the sign-in screen. It also notes which programs were set to start, so a slower
week can name what was added since.

**Proof.** When programs stop starting at sign-in, the card compares up to five starts on either
side of the change, at least two, and says how much sooner the PC was ready if it is at least three
seconds and a tenth.

**Start later.** This account's own Run entries can start a minute after sign-in: a scheduled task in
`\Nostos\Start later\`, running as this account with its normal rights, and the Run entry switched
off the usual way. Neither needs an administrator prompt, and the task runs without Nostos. **At
sign-in again** deletes the task and switches the entry back on, and so does the row's switch.
Removing Nostos through Settings puts all of them back.

Windows also keeps a more detailed boot log and the figures behind Task Manager's "Startup impact".
Only administrators may read those, and recent builds often leave them empty.

### What each entry costs

Each row that is switched on says when its program started and how much memory it holds now, counting
every copy of the program together: "Started 9.9 s after sign-in · 18 MB in use now". Without
administrator rights most services show their memory but no start time, because Windows does not tell.

A program started more than five minutes after sign-in was opened by somebody and is not credited to
the start. An entry that is switched off shows nothing, even when its program happens to be running.

Each row carries the program's own icon. Store apps such as Teams get the generic one, because
Windows gives no icon for their start file.

## Who does the writing

- **Per-user entries** are written by the window, in your own session. Inside the LocalSystem service
  `HKCU` belongs to SYSTEM, so the write would succeed and change nothing you would ever see.
- **Machine-wide entries**, tasks and services go to the service, or need Nostos to be started as
  administrator.

The pipe carries "switch the entry called `machine-run:Portmaster`", never a registry path. The service
looks that id up on the machine and refuses anything that is not already a startup entry, so nobody
can use this to reach the rest of the registry.

If the write is refused, the reason appears above the list and **the row shows what the machine really
has.**

## History, and why Revert everything leaves it alone

Every switch is recorded on the History page ("Startup off — KeePassXC"), whether the window or the
service made it.

**Revert everything** does not touch these entries. Otherwise undoing an unrelated tweak months later
would silently turn Razer Synapse back on. Undoing a switch is one click on the page that made it.
