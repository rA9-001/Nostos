# privacy.feedback-requests-off

**Group:** Windows · **Improves:** Telemetry & Privacy · **Risk:** Safe · **Evidence:** Plausible · **Scope:** User · **Reboot:** no

> Windows now and then pops up asking how it is doing, and sends the answer with diagnostic data. Off, it never asks; you can still send feedback yourself from the Feedback Hub.

## What it changes

`HKCU\Software\Microsoft\Siuf\Rules`
`NumberOfSIUFInPeriod` (REG_DWORD) -> `0`

This is the same switch as Settings > Privacy & security > Diagnostics & feedback > Feedback frequency: Never.

## Mechanism

A per-user setting Windows reads when the feature runs. Nostos writes the value the Settings
page writes, so Settings shows the change and can switch it back.

## How much this is worth, honestly

`Plausible`. There is no performance claim: this is about what leaves the PC, not about speed.
It is on the Privacy page because it is one of the switches Windows ships turned on that sends
or exposes something about you.

## Trade-off

None.

## Revert

Reverting it (the **Revert** button on its row in the app, or the History tab) puts back the values that were there before, or removes them where there were
none, which returns the setting to Windows' default.
