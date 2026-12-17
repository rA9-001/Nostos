# security.remote-desktop-off

**Group:** Security · **Improves:** Security · **Risk:** Moderate · **Evidence:** Plausible · **Scope:** Machine · **Reboot:** no

> Closes a way into this PC that most people never use, or turns on a protection Windows has and leaves off. Costs no speed and gains none.

## What it changes

- `HKLM\SYSTEM\CurrentControlSet\Control\Terminal Server`
  `fDenyTSConnections` (REG_DWORD) -> `1`

## Why

Stops this PC accepting Remote Desktop connections. Off on a normal PC already; worth making sure of, because an open Remote Desktop is among the most attacked things on the internet.

## Mechanism

The Settings > System > Remote Desktop switch. Connecting *from* this PC to another one is
unaffected.

## How much this is worth, honestly

`Plausible`: the mechanism is documented by Microsoft, and what it prevents cannot be measured on
one PC. It makes one kind of attack harder. It does not replace updates, an antivirus or care
about what you run, and it changes nothing about speed.

## Trade-off

If you connect to this PC with Remote Desktop, you will be locked out until you are back in
front of it. It is not part of the Security profile for that reason.

## Revert

Reverting it (the **Revert** button on its row in the app, or the History tab) puts back what was there before, including "not set".
