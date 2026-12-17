# privacy.website-language-off

**Group:** Windows · **Improves:** Telemetry & Privacy · **Risk:** Safe · **Evidence:** Plausible · **Scope:** User · **Reboot:** no

> Windows tells websites which languages you have installed so they can pick one. The list is unusual enough to help identify you across sites; off, they see only the browser's own setting.

## What it changes

`HKCU\Control Panel\International\User Profile`
`HttpAcceptLanguageOptOut` (REG_DWORD) -> `1`

This is the same switch as Settings > Privacy & security > General > Let websites show me locally relevant content by accessing my language list.

## Mechanism

A per-user setting Windows reads when the feature runs. Nostos writes the value the Settings
page writes, so Settings shows the change and can switch it back.

## How much this is worth, honestly

`Plausible`. There is no performance claim: this is about what leaves the PC, not about speed.
It is on the Privacy page because it is one of the switches Windows ships turned on that sends
or exposes something about you.

## Trade-off

A site that chose its language from the Windows list uses the browser's language instead, which is usually the same.

## Revert

Reverting it (the **Revert** button on its row in the app, or the History tab) puts back the values that were there before, or removes them where there were
none, which returns the setting to Windows' default.
