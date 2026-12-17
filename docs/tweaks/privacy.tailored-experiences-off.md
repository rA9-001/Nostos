# privacy.tailored-experiences-off

**Group:** Windows · **Improves:** Telemetry & Privacy · **Risk:** Safe · **Evidence:** Plausible · **Scope:** User · **Reboot:** no

> Tailored experiences: Microsoft uses the diagnostic data it already collects to pick the tips, offers and recommendations it shows you. Off, the data is still sent at whatever level is set, but no longer used to target you.

## What it changes

`HKCU\Software\Microsoft\Windows\CurrentVersion\Privacy`
`TailoredExperiencesWithDiagnosticDataEnabled` (REG_DWORD) -> `0`

This is the same switch as Settings > Privacy & security > Diagnostics & feedback > Tailored experiences.

## Mechanism

A per-user setting Windows reads when the feature runs. Nostos writes the value the Settings
page writes, so Settings shows the change and can switch it back.

## How much this is worth, honestly

`Plausible`. There is no performance claim: this is about what leaves the PC, not about speed.
It is on the Privacy page because it is one of the switches Windows ships turned on that sends
or exposes something about you.

## Trade-off

Recommendations in Windows become generic. Nothing stops working.

## Revert

Reverting it (the **Revert** button on its row in the app, or the History tab) puts back the values that were there before, or removes them where there were
none, which returns the setting to Windows' default.
