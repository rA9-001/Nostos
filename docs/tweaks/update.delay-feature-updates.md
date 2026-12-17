# update.delay-feature-updates

**Group:** Windows · **Improves:** Interruptions · **Risk:** Safe · **Evidence:** Measured · **Scope:** Machine · **Reboot:** no

> Stops things appearing over what you are doing, stealing focus, or restarting the machine at a moment you did not choose.

## What it changes

`HKLM\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate`
`DeferFeatureUpdates` (REG_DWORD) -> `1`
`DeferFeatureUpdatesPeriodInDays` (REG_DWORD) -> `365`

This is the Windows Update for Business policy for receiving feature updates late. 365 days is the
longest it allows.

## Mechanism

A **feature update** is the yearly one, 25H2 replacing 24H2: several gigabytes, a long restart, and
some settings back at their defaults. With this set, Windows offers each one 365 days after its
release. The monthly **quality updates**, which carry the security fixes, are not affected.

## Why "Measured"

Documented policy with a yes-or-no outcome: the update is not offered until the days have passed.
No performance claim is attached.

## Trade-off

New Windows features arrive up to a year later. Unlike
[update.pin-windows-version](update.pin-windows-version.md) there is no date to remember: the delay
runs out for each release by itself, well before the installed one stops being supported. If both
are on, the pinned version wins.

## Editions

**Pro, Enterprise and Education only.** Windows Home does not read this policy. Nostos checks the
edition and reports the tweak as not applicable there.

## Revert

Reverting it (the **Revert** button on its row in the app, or the History tab) puts both values back as they were, which normally means removing them.

**Machine-scoped**, so it needs elevation: through the background service that costs no prompt,
from a portable copy it needs an elevated launch.
