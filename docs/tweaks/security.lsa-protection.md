# security.lsa-protection

**Group:** Security · **Improves:** Security · **Risk:** Moderate · **Evidence:** Plausible · **Scope:** Machine · **Reboot:** yes

> Closes a way into this PC that most people never use, or turns on a protection Windows has and leaves off. Costs no speed and gains none.

## What it changes

- `HKLM\SYSTEM\CurrentControlSet\Control\Lsa`
  `RunAsPPL` (REG_DWORD) -> `2`

## Why

Runs the part of Windows that holds your sign-in secrets as a protected process, so malware with administrator rights cannot simply read them out of memory. Needs a restart.

## Mechanism

Local Security Authority protection. `2` is "enabled without UEFI lock", honoured from Windows 11
22H2. The other value, `1`, can also store the setting in the PC's firmware, where putting the
registry back does not undo it -- so it is not used here. New Windows 11 installations often have
this on already.

## How much this is worth, honestly

`Plausible`: the mechanism is documented by Microsoft, and what it prevents cannot be measured on
one PC. It makes one kind of attack harder. It does not replace updates, an antivirus or care
about what you run, and it changes nothing about speed.

## Trade-off

Old smart card drivers and sign-in add-ons that are not signed by Microsoft stop loading.

## Revert

Reverting it (the **Revert** button on its row in the app, or the History tab) puts back what was there before, including "not set".
