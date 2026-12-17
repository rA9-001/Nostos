# update.delay-monthly-updates

**Group:** Windows · **Improves:** Interruptions · **Risk:** Moderate · **Evidence:** Measured · **Scope:** Machine · **Reboot:** no

> Stops things appearing over what you are doing, stealing focus, or restarting the machine at a moment you did not choose.

## What it changes

`HKLM\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate`
`DeferQualityUpdates` (REG_DWORD) -> `1`
`DeferQualityUpdatesPeriodInDays` (REG_DWORD) -> `4`

This is the Windows Update for Business policy for receiving quality updates late. It allows up to
30 days; four is enough for the point of it.

## Mechanism

Once a month Windows ships one cumulative update with security fixes and ordinary fixes together.
Now and then one breaks something, and that usually comes out within days, after which Microsoft
pauses or replaces it. Waiting four days lets that happen before the update reaches this PC.

## Why "Measured"

Documented policy with a yes-or-no outcome: the update is not offered until the days have passed.
How often the wait spares a given PC a bad update is not claimed.

## Trade-off, and why this one is Moderate

**Security fixes arrive four days later too.** They are in the same update and cannot be had
without it. Once a fix is public, so is the hole it closes, and those four days are spent without
it. For most home PCs that is a fair trade; for one that opens unknown files or is reachable from
the internet it is not.

## Editions

**Pro, Enterprise and Education only.** Windows Home does not read this policy. Nostos checks the
edition and reports the tweak as not applicable there.

## Revert

Reverting it (the **Revert** button on its row in the app, or the History tab) puts both values back as they were, which normally means removing them.

**Machine-scoped**, so it needs elevation: through the background service that costs no prompt,
from a portable copy it needs an elevated launch.
