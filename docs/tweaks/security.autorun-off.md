# security.autorun-off

**Group:** Security · **Improves:** Security · **Risk:** Safe · **Evidence:** Plausible · **Scope:** Machine · **Reboot:** no

> Closes a way into this PC that most people never use, or turns on a protection Windows has and leaves off. Costs no speed and gains none.

## What it changes

- `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Explorer`
  `NoDriveTypeAutoRun` (REG_DWORD) -> `255`
- `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Explorer`
  `NoAutorun` (REG_DWORD) -> `1`

## Why

Turns AutoRun and AutoPlay off for every kind of drive, so plugging something in never starts anything on it or asks to.

## Mechanism

The two AutoPlay policies: `255` covers every drive type, and `NoAutorun = 1` tells Windows not to
execute any autorun command.

## How much this is worth, honestly

`Plausible`: the mechanism is documented by Microsoft, and what it prevents cannot be measured on
one PC. It makes one kind of attack harder. It does not replace updates, an antivirus or care
about what you run, and it changes nothing about speed.

## Trade-off

A camera or stick no longer opens a window when plugged in; open it from Explorer.

## Revert

Reverting it (the **Revert** button on its row in the app, or the History tab) puts back what was there before, including "not set".
