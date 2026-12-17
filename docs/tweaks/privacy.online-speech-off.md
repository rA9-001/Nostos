# privacy.online-speech-off

**Group:** Windows · **Improves:** Telemetry & Privacy · **Risk:** Safe · **Evidence:** Plausible · **Scope:** User · **Reboot:** no

> Online speech recognition sends what you say to Microsoft's cloud to turn it into text, for dictation and voice typing. Off, Windows uses only the recogniser on this PC.

## What it changes

`HKCU\Software\Microsoft\Speech_OneCore\Settings\OnlineSpeechPrivacy`
`HasAccepted` (REG_DWORD) -> `0`

This is the same switch as Settings > Privacy & security > Speech > Online speech recognition.

## Mechanism

A per-user setting Windows reads when the feature runs. Nostos writes the value the Settings
page writes, so Settings shows the change and can switch it back.

## How much this is worth, honestly

`Plausible`. There is no performance claim: this is about what leaves the PC, not about speed.
It is on the Privacy page because it is one of the switches Windows ships turned on that sends
or exposes something about you.

## Trade-off

Dictation (Win+H) and voice access fall back to the offline recogniser, which understands less. Apps with their own speech service are not affected.

## Revert

Reverting it (the **Revert** button on its row in the app, or the History tab) puts back the values that were there before, or removes them where there were
none, which returns the setting to Windows' default.
