# security.remote-assistance-off

**Group:** Security · **Improves:** Security · **Risk:** Safe · **Evidence:** Plausible · **Scope:** Machine · **Reboot:** no

> Closes a way into this PC that most people never use, or turns on a protection Windows has and leaves off. Costs no speed and gains none.

## What it changes

- `HKLM\SYSTEM\CurrentControlSet\Control\Remote Assistance`
  `fAllowToGetHelp` (REG_DWORD) -> `0`

## Why

An old way for somebody else to view or control this PC by invitation. Replaced by Quick Assist, which this does not touch.

## Mechanism

The "Allow Remote Assistance connections to this computer" box in System Properties > Remote.

## How much this is worth, honestly

`Plausible`: the mechanism is documented by Microsoft, and what it prevents cannot be measured on
one PC. It makes one kind of attack harder. It does not replace updates, an antivirus or care
about what you run, and it changes nothing about speed.

## Trade-off

Remote Assistance invitations can no longer be sent from this PC.

## Revert

Reverting it (the **Revert** button on its row in the app, or the History tab) puts back what was there before, including "not set".
