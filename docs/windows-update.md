# The Windows Update tab

Everything this program can do about Windows Update, on two pages: **Updates**, for what is
waiting to be installed, and **How it behaves**, a switch on each row for how Windows Update goes
about things.

## Available updates, installed from here

The *Updates* page lists what Windows Update is offering this PC -- the same list Settings shows
-- and installs what you tick, without opening Settings.

- **The list** comes from the Windows Update Agent API, the COM interface Windows' own Settings
  page and every management tool use. It is read only when you press *Check for updates*
  (and *Check again* after that), never just because the tab was opened: a search contacts
  Microsoft and can take a minute. Searching needs no privilege, so the window does it itself, in any mode.
- **Drivers are listed apart and not ticked**, the way Windows lists them under optional
  updates. A driver from Windows Update is not always newer than the one the hardware maker's own
  tool installed, and replacing a GPU driver behind somebody's back is the problem
  `stability.driver-search-off` on this same tab exists to solve.
- **Installing** downloads and installs each ticked update in turn, one at a time, saying which
  it is on. Some updates, drivers mostly, carry a licence that has to be accepted first; it is
  accepted the same way Settings accepts it when you press Install.
- **A restart Windows is waiting for** is shown, with a *Restart* button that asks twice: a
  restart closes every other program.
- **Sizes are not shown.** Windows Update reports a maximum download size covering every variant
  of a package -- 92 GB for a monthly security update, on the machine this was built on -- which
  is not what gets downloaded. Settings does not show them either.

### Who installs it

Installing needs administrator rights; Windows Update refuses anything else.

| Running as | Installs |
| --- | --- |
| Folder install with the background service | The service does it, as LocalSystem. No prompt. |
| Started as administrator | This process does it. |
| Neither (the portable single file, unelevated) | Nothing. The tab says why, and *Open Windows Update* hands over to Settings, which can install without asking. |

Each update is its own request to the service, over a connection of its own, so the window keeps
refreshing while a long install runs and can say which update it is on. The service is told only
an update id, and only a GUID is accepted. It searches for that id itself, so an unprivileged
caller can only ever choose among the updates Windows Update is already offering this PC.

A service built before this answers "unknown command", and the tab says the service is an older
build rather than showing the error.

### History, and why it is not undone

Each install, and each failure, appears in History as *Windows update installed -- KB5132061*.
Installed updates are **not** part of *Revert everything*. There is no prior value to capture:
some updates cannot be uninstalled at all, and the ones that can are uninstalled by Windows, from
Settings > Windows Update > Update history, not by restoring a snapshot. The History line says so.

## Why it is a tab and not a category

The tweaks on this page sit in **three different categories**, on purpose:

| Tweak | Category |
|---|---|
| `stability.driver-search-off` | Crashes & Freezes |
| `update.active-hours` | Interruptions |
| `update.no-restart-notifications` | Interruptions |
| `update.pin-windows-version` | Interruptions |
| `update.delay-feature-updates` | Interruptions |
| `update.delay-monthly-updates` | Interruptions |
| `update.no-auto-restart` | Interruptions |
| `update.notify-before-download` | Interruptions |
| `update.delivery-optimization-off` | Ping |
| `update.store-auto-download-off` | Ping |
| `services.delivery-optimization` | Background Services |
| `services.windows-insider` | Background Services |

That spread is not an accident to be tidied up. A category in this program is **a claim about
what a tweak does for the player** — `nos categories` prints what each one promises — and "which
part of Windows it writes to" is not one of those claims. A driver getting swapped underneath you
is a crash you have not had yet. A restart toast is an interruption. A background download
competing for your uplink is a ping problem, and it is the same ping problem whether the
download came from Windows Update or from the Store.

Adding a `windows-update` category would have made the catalog worse in exactly the way
`background` did before it was split: a bucket named after a mechanism, whose promise has to be
vague enough to cover a GPU driver and a Store download at once.

So the categories stay as they are, and this tab is **a second way in** — for a reader who
arrived thinking "Windows Update keeps interrupting me" rather than thinking "ping".

Membership comes from the `windows-update` tag. Adding a tweak to this page is adding that tag,
and a test asserts that everything whose id begins `update.` carries it.

## The rows are the same rows

A row here is **the same view model object** the Tweaks tab shows — not a copy of it. Two view
models over one tweak is how a page ends up reading ON while the page beside it reads OFF, with
nothing on screen to say which is right.

A switch applies the tweak if it is off and **reverts it if it is on**. Revert rather than "apply
the opposite", because these have captured prior values, and putting the captured value back is the
only undo that restores what was actually there rather than what this program believes the default
to be.

## Three cards

Most people want to answer one question, not ten. So the page opens with three cards, and picking
one sets everything:

| Card | What it does |
|---|---|
| **Windows default** | Undoes everything on this page, the advanced settings included. |
| **No surprises** (recommended) | Updates as usual, with no restart while somebody is signed in and no uploading to other PCs. |
| **Security updates only** | The same, plus: monthly updates four days late, the yearly upgrade a year late, no drivers through Windows Update. Needs Windows Pro, because Home ignores the delays. |

"Security updates only" is as close to the name as Windows allows: the security fixes come in one
monthly update together with the ordinary ones, so that update is kept and the rest held back.

The card that matches the PC is marked. Settings that are in no card are left alone, except by
Windows default, and the page says how many are on. There is no card for turning updates off, for
the reasons [below](#what-this-page-will-not-do).

Going back restores the values Nostos recorded. A setting that something else turned on has no
recorded value, so it stays on, and the app says so.

## The single settings, in three groups

Folded away under **Choose each setting yourself**.

The page is read by people who have never heard of Delivery Optimization, so it has its own
wording: a name and one sentence per row. What it costs, what it is set to and the risk and
evidence ratings are behind **Details**, and **More options** opens the same tweak on the Tweaks
page.

| Group | What is in it |
|---|---|
| **Recommended** | What suits almost every PC: the same two the Basic profile turns on. |
| **Optional** | Safe, and worth it only to somebody the thing bothers. |
| **Advanced** | Folded away. Can leave a PC without updates or drivers it needed, or does nothing on most PCs. |

A tweak nobody has placed goes under Advanced, and a test holds everything not rated Safe there.

## What this page will not do

There is no "disable Windows Update" button, and there will not be one. Every other tool in this
space ships one; here is why this one does not.

The usual recipe sets `NoAutoUpdate=1`, disables `wuauserv`, `BITS` and `UsoSvc`, disables the
UpdateOrchestrator and WaaSMedic scheduled tasks, and **deletes `C:\Windows\SoftwareDistribution`**.

Two of those steps are disqualifying on their own terms, before anyone argues about whether it is
a good idea:

- **The delete cannot be captured**, so it cannot be reverted, so it cannot be an `ITweak` at
  all. Every change this program makes is captured before it is made; a step that has nothing to
  capture breaks that contract outright.
- **WaaSMedic exists to repair update tampering**, on its own schedule. The service half of the
  recipe would be undone by Windows within days, and `VerifyAsync` would report the tweak as
  drifted forever. A row that permanently reports itself broken is worse than an absent one.

What is offered instead is the half that works and stays working: **keep the security patches,
stop the parts that interrupt you.**

## Editions

Four of these are policies that **Windows Home ignores outright**: `update.pin-windows-version`,
`update.delay-feature-updates`, `update.delay-monthly-updates` and `update.store-auto-download-off`. They are marked `proOnly` in
the catalog and report themselves not applicable on Home rather than writing a value that would
sit in the registry doing nothing. `nos doctor` prints the edition.

See [update.pin-windows-version](tweaks/update.pin-windows-version.md) for why that matters more
than it sounds: those policies are the one class of registry value where every observable sign
says the change worked and nothing happened.

## On the command line

The tab is a view, not a mechanism. Everything on it is an ordinary tweak:

```
nos list --category interruptions
nos show update.active-hours
nos apply update.active-hours
nos revert update.pin-windows-version
```
