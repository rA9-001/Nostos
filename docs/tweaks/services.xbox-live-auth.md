# services.xbox-live-auth

**Group:** Windows · **Improves:** Unused Features · **Risk:** Moderate · **Evidence:** Plausible · **Scope:** Machine · **Reboot:** no

> Turns off features this PC has but you do not use -- Bluetooth, printing, Xbox and Game Pass, Fax. You already know which of these you need; each one names what stops working.

## What it changes

The start type of the **`XblAuthManager`** service - Xbox Live Auth Manager - from `Manual` to
`Manual` (usually already the case) and stops the running instance. Where the machine has it on
`Automatic`, this moves it off.

## Mechanism

`XblAuthManager` signs the machine in to Xbox Live and issues the tokens that Microsoft Store
and Game Pass titles use to authenticate. Anything from the Xbox app, and a number of Microsoft
published games sold on Steam, calls into it.

A library that is entirely Steam, Epic or GOG never touches it.

## How much this is worth, honestly

No measured benefit. The service is demand-started, idles at nothing, and the claim that turning
it off buys frames is unsupported. Filed under **Background & Cleanup** with its neighbours because
that is where the "background services cause hitching" claim lives, and this page marks it
unproven.

## Trade-off

**Game Pass and Microsoft Store games stop launching.** So do a handful of Microsoft-published
Steam titles that still require an Xbox Live sign-in - *Sea of Thieves*, *Forza*, *Halo*, *Age
of Empires* and others - which is the case people forget, because they think of those as Steam
games.

On `manual` the service starts on demand when a title asks for a token, so in practice this is
recoverable. On `disabled` the sign-in fails and the game shows a generic network error.

## What "Manual" and "Disabled" actually mean

The radio buttons in the app.

| Option | Start type | What it means |
| --- | --- | --- |
| `manual` | `SERVICE_DEMAND_START` | **Default and recommended.** The service no longer starts at boot, but anything that asks for it can still start it. |
| `disabled` | `SERVICE_DISABLED` | The service cannot start at all. Anything that needs it fails. |

**Manual is a safety net.** If the reasoning on this page turns out to be wrong for your machine,
Manual means the service starts on demand and you never find out there was a problem. Disabled
means whatever needed it fails with an error naming neither the service nor this tool, weeks
after you ran it.

Pick `disabled` only after checking that the service keeps starting itself on Manual and
deciding you would rather it did not.

## What revert does

Reverting it (the **Revert** button on its row in the app, or the History tab) restores the **exact** start type captured before the change, including the
difference between `Automatic` and `Automatic (Delayed Start)` - two settings the SCM reports
identically and that a "restore defaults" would collapse into one.

The service is not restarted by revert. Its start type says what should happen at the next boot,
and starting a service that was deliberately stopped is a larger intervention than a revert was
asked to make.

**Machine-scoped**, so it needs elevation: through the background service that costs no prompt,
from a portable copy it needs an elevated launch.
