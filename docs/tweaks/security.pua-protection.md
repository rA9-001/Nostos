# security.pua-protection

**Group:** Security · **Improves:** Security · **Risk:** Safe · **Evidence:** Plausible · **Scope:** Machine · **Reboot:** no

> Closes a way into this PC that most people never use, or turns on a protection Windows has and leaves off. Costs no speed and gains none.

## What it changes

- `HKLM\SOFTWARE\Policies\Microsoft\Windows Defender`
  `PUAProtection` (REG_DWORD) -> `1`

## Why

Tells Microsoft Defender to block adware, bundled toolbars and fake optimizers as well as viruses. Does nothing while another antivirus is in charge.

## Mechanism

The "Configure detection for potentially unwanted applications" policy of Microsoft Defender, set
to Block.

## How much this is worth, honestly

`Plausible`: the mechanism is documented by Microsoft, and what it prevents cannot be measured on
one PC. It makes one kind of attack harder. It does not replace updates, an antivirus or care
about what you run, and it changes nothing about speed.

## Trade-off

Defender may quarantine something you installed on purpose, such as a download manager that
bundles offers. It can be allowed from Protection history.

## Revert

Reverting it (the **Revert** button on its row in the app, or the History tab) puts back what was there before, including "not set".
