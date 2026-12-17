# security.llmnr-off

**Group:** Security · **Improves:** Security · **Risk:** Safe · **Evidence:** Plausible · **Scope:** Machine · **Reboot:** no

> Closes a way into this PC that most people never use, or turns on a protection Windows has and leaves off. Costs no speed and gains none.

## What it changes

- `HKLM\SOFTWARE\Policies\Microsoft\Windows NT\DNSClient`
  `EnableMulticast` (REG_DWORD) -> `0`

## Why

When a name is not found, Windows asks every device on the local network who it belongs to, and believes the first answer. Attackers on public Wi-Fi answer it to collect sign-in hashes.

## Mechanism

The "Turn off multicast name resolution" policy of the DNS client. Ordinary DNS is separate and
keeps working.

## How much this is worth, honestly

`Plausible`: the mechanism is documented by Microsoft, and what it prevents cannot be measured on
one PC. It makes one kind of attack harder. It does not replace updates, an antivirus or care
about what you run, and it changes nothing about speed.

## Trade-off

On a home network without a router that registers names, reaching another PC by name may stop
working; its address still does.

## Revert

Reverting it (the **Revert** button on its row in the app, or the History tab) puts back what was there before, including "not set".
