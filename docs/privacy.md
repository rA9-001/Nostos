# The Privacy page

Two questions, answered from what Windows itself records: which apps have used the camera,
microphone and location, and which Windows settings share what you do with Microsoft, apps and
websites.

It is the same page as Security and the System check, over its own rules
(`PrivacyChecks` in `Nostos.Core`). Reading changes nothing.

## Who used the camera, microphone and location

Windows keeps a record for Settings' own "recent activity" list: one key per app under
`HKCU\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\<capability>`,
Store apps by package name and desktop programs (under `NonPackaged`) by path, each with the
times it last started and stopped using it. A stop time of zero after a start is an app using it
right now.

The row lists the apps that used it in the last 30 days, most recent first, by the name the
program gives itself ("OBS Studio", not `obs64`). This is information, not a judgement — the
row is **Fine** — except when something is using it right now, which is worth a look
(**Consider**). The button opens Windows' own page for that permission, where an app's access is
switched off.

## What Windows shares

Each of these is a setting Windows ships turned on. One that is on is **Consider**, with a
**Turn off** button; **Turn all off** at the top does every one at once.

| Row | Read from | Turned off by |
|---|---|---|
| Diagnostic data | the `AllowTelemetry` policy, else the level Settings chose | `privacy.telemetry-policy` |
| Tailored experiences | `Privacy\TailoredExperiencesWithDiagnosticDataEnabled` | `privacy.tailored-experiences-off` |
| Advertising ID | the `AdvertisingInfo` policy, else the per-user switch | `privacy.advertising-id-off` |
| Activity history | the `PublishUserActivities` / `UploadUserActivities` policies | `privacy.activity-history-off` |
| Suggestions and promoted apps | `ContentDeliveryManager` | `shell.suggestions-off` |
| Online speech recognition | `OnlineSpeechPrivacy\HasAccepted` | `privacy.online-speech-off` |
| Typing and inking data | `InputPersonalization\RestrictImplicitTextCollection` | `privacy.typing-data-off` |
| Language list for websites | `User Profile\HttpAcceptLanguageOptOut` | `privacy.website-language-off` |
| Feedback requests | `Siuf\Rules\NumberOfSIUFInPeriod` | `privacy.feedback-requests-off` |

**Turn off applies the tweak**, through the same path as the Tweaks tab: it is recorded in
History and undone from there, and the page is read again afterwards so the row says what the
machine says now. Diagnostic data, the advertising ID and activity history are machine-wide
policies and need the service or an elevated window; the rest are this account's own settings.

Each tweak has its own page under [tweaks/](tweaks/).
