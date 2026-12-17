# privacy.typing-data-off

**Group:** Windows · **Improves:** Telemetry & Privacy · **Risk:** Safe · **Evidence:** Plausible · **Scope:** User · **Reboot:** no

> Inking and typing personalisation: Windows builds a dictionary from what you type and handwrite, and can send it to Microsoft. Off, it stops collecting and clears the list it built.

## What it changes

`HKCU\Software\Microsoft\InputPersonalization`
`RestrictImplicitInkCollection` (REG_DWORD) -> `1`

`HKCU\Software\Microsoft\InputPersonalization`
`RestrictImplicitTextCollection` (REG_DWORD) -> `1`

`HKCU\Software\Microsoft\InputPersonalization\TrainedDataStore`
`HarvestContacts` (REG_DWORD) -> `0`

`HKCU\Software\Microsoft\Personalization\Settings`
`AcceptedPrivacyPolicy` (REG_DWORD) -> `0`

This is the same switch as Settings > Privacy & security > Inking & typing personalization.

## Mechanism

A per-user setting Windows reads when the feature runs. Nostos writes the value the Settings
page writes, so Settings shows the change and can switch it back.

## How much this is worth, honestly

`Plausible`. There is no performance claim: this is about what leaves the PC, not about speed.
It is on the Privacy page because it is one of the switches Windows ships turned on that sends
or exposes something about you.

## Trade-off

Handwriting and touch-keyboard suggestions no longer learn your words. Typing on a physical keyboard is unaffected.

## Revert

Reverting it (the **Revert** button on its row in the app, or the History tab) puts back the values that were there before, or removes them where there were
none, which returns the setting to Windows' default.
