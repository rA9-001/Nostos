# The Windows Update page

Everything this program can do about Windows Update, in two views: **Updates**, for what is waiting to be
installed, and **How it behaves**, for how Windows Update goes about things.

## Updates, installed from here

This view lists what Windows Update is offering this PC, the same list Settings shows, and installs what you tick.

- **The list** comes from the interface Windows' own Settings page uses. It is read only when you press *Check for
  updates* or *Check again*: a search contacts Microsoft and can take a minute. Searching needs no special rights.
- **Drivers are listed apart and not ticked**, the way Windows lists them under optional updates. A driver from
  Windows Update is not always newer than the one the hardware maker's own tool installed. To stop Windows from
  installing them by itself, there is `stability.driver-search-off` on this page.
- **Installing** takes each ticked update in turn and says which one it is on. Some updates, drivers mostly, carry a
  licence that has to be accepted first; it is accepted as Settings does when you press Install.
- **A restart Windows is waiting for** is shown, with a *Restart* button that asks again, because a restart closes
  every other program.
- **Sizes are not shown.** Windows Update reports a maximum covering every variant of a package, which can be many
  times what is really downloaded.

### Who installs it

Installing needs administrator rights; Windows Update refuses anything else.

| Running as | Installs |
| --- | --- |
| With the background service | The service does it, without a prompt. |
| Started as administrator | Nostos does it itself. |
| Neither | Nothing. The page says why, and *Open Windows Update* leads to Settings, which can install. |

The service is told only an update id. It accepts nothing else, and searches for that id itself, so a program without
rights can only choose among the updates Windows Update is already offering this PC. A service from an older Nostos
that cannot install updates is named as such.

### History, and why it is not undone

Each install, and each failure, appears in History, for example *Windows update installed — KB5132061*. Installed
updates are **not** part of *Revert everything*. There is no earlier value to put back: some updates cannot be
uninstalled at all, and the others are uninstalled by Windows, under Settings > Windows Update > Update history. The
History line says so.

## The tweaks on this page

They sit in **three different categories**, on purpose:

| Tweak | Category |
|---|---|
| `stability.driver-search-off` | Crashes & Freezes |
| `update.delay-feature-updates` | Interruptions |
| `update.delay-monthly-updates` | Interruptions |
| `update.no-auto-restart` | Interruptions |
| `update.delivery-optimization-off` | Ping |

A category is a claim about what a tweak does for the player, and "which part of Windows it writes to" is not one. A
driver replaced underneath you is a crash waiting to happen, a restart is an interruption, and a background upload
competing for your connection is a ping problem. This page is a second way in, for somebody who arrives thinking
"Windows Update keeps interrupting me".

Everything here is an ordinary tweak, also listed on the Tweaks page, applied and reverted the same way and recorded in
History. A tweak joins the page through the `windows-update` tag, and a test holds that everything whose id begins
`update.` carries it. Five more were [retired](tweaks/retired.md), because they went stale, hid something that should
be seen, or held back security fixes.

A switch applies the tweak if it is off and **reverts it if it is on**, which puts back the value that was there before.

## Three cards

The view opens with three cards, and picking one sets everything:

| Card | What it does |
|---|---|
| **Windows default** | Undoes everything on this page, the advanced settings included. |
| **No surprises** (recommended) | Updates as usual, with no restart while somebody is signed in and no uploading to other PCs. |
| **Security updates only** | The same, plus: monthly updates four days late, the yearly upgrade a year late, no drivers through Windows Update. Needs Windows Pro, because Home ignores the delays. |

"Security updates only" is as close to the name as Windows allows: the security fixes come in one monthly update
together with the ordinary ones, so that update is kept and the rest held back.

The card that matches the PC is marked. Settings that are in no card are left alone, except by Windows default, and the
page says how many are on. There is no card for turning updates off, for the reasons
[below](#what-this-page-will-not-do).

Going back restores the values Nostos recorded. A setting that something else turned on has no recorded value, so it
stays on, and the page says so.

## The single settings, in three groups

Folded away under **Choose each setting yourself**, with a name and one sentence per row in plain words. What a setting
costs, what it is set to and its risk and evidence are behind **Details**, and **More options** opens the same tweak on
the Tweaks page.

| Group | What is in it |
|---|---|
| **Recommended** | What suits almost every PC: the same two the Recommended preset turns on. |
| **Optional** | Safe, and worth it only to somebody the thing bothers. |
| **Advanced** | Folded away. Can leave a PC without updates or drivers it needed, or does nothing on most PCs. |

A tweak nobody has placed goes under Advanced.

## What this page will not do

There is no "disable Windows Update" button, and there will not be one.

The usual recipe sets `NoAutoUpdate=1`, disables `wuauserv`, `BITS` and `UsoSvc` and the UpdateOrchestrator and WaaSMedic
scheduled tasks, and **deletes `C:\Windows\SoftwareDistribution`**. Two of those steps rule it out here, before anyone
argues about whether it is a good idea:

- **The delete cannot be undone.** Every change this program makes is recorded before it is made, so it can be put back.
  A deleted folder cannot.
- **WaaSMedic exists to repair update tampering**, on its own schedule. Windows would undo the service half of the recipe
  within days, and Nostos would report the tweak as drifted for ever.

What is offered instead works and stays working: **keep the security patches, stop the parts that interrupt you.**

## Editions

**Windows Home ignores** the policies behind `update.delay-feature-updates` and `update.delay-monthly-updates`. They are
marked `proOnly` in the catalog and report themselves as not applicable on Home. Written there, the values would sit in the
registry and look applied while doing nothing.
