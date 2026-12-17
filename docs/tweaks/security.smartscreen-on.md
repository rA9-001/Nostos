# security.smartscreen-on

**Group:** Security · **Improves:** Security · **Risk:** Safe · **Evidence:** Plausible · **Scope:** Machine · **Reboot:** no

> Closes a way into this PC that most people never use, or turns on a protection Windows has and leaves off. Costs no speed and gains none.

## What it changes

- `HKLM\SOFTWARE\Policies\Microsoft\Windows\System`
  `EnableSmartScreen` (REG_DWORD) -> `1`
- `HKLM\SOFTWARE\Policies\Microsoft\Windows\System`
  `ShellSmartScreenLevel` (REG_SZ) -> `Warn`

## Why

Checks a program downloaded from the internet against Microsoft's reputation list before it runs, and warns about ones it does not know. Pinned by policy, so nothing can switch it off quietly.

## Mechanism

The policy behind Windows Components > Windows Defender SmartScreen > Explorer. `Warn` shows the blue
"Windows protected your PC" screen, which can still be passed with *Run anyway*. The stricter
`Block` removes that button and is not used here, because it also stops small legitimate programs
-- this one included, which is not code-signed yet.

## How much this is worth, honestly

`Plausible`: the mechanism is documented by Microsoft, and what it prevents cannot be measured on
one PC. It makes one kind of attack harder. It does not replace updates, an antivirus or care
about what you run, and it changes nothing about speed.

## Trade-off

The SmartScreen switch in Windows Security is greyed out while the policy is set. Windows sends
the file's hash and address to Microsoft to check it, as it does by default.

## Revert

Reverting it (the **Revert** button on its row in the app, or the History tab) puts back what was there before, including "not set".
