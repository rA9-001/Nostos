# network.congestion-cubic

**Group:** Performance & Gaming · **Improves:** Ping · **Risk:** Safe · **Evidence:** Plausible · **Scope:** Machine · **Reboot:** no

> Uses CUBIC, Windows' own choice for a PC, to decide how fast TCP sends when the line is full.

## What it changes

`netsh int tcp set supplemental template=internet congestionprovider=cubic`

Only the `Internet` template, which is the one Windows uses for connections to the internet.
Capture reads the provider from `netsh int tcp show supplemental template=internet`; revert sets
it back.

## Mechanism

Congestion control decides how much a connection sends before it hears back, how hard it backs
off when a packet is lost, and how fast it grows again. Microsoft made CUBIC the default for
Windows clients in Windows 10 (version 1709); servers default to DCTCP. CUBIC grows back to full
speed faster after a loss on lines with a long round trip than the older algorithms.

SG TCP Optimizer and many guides set CTCP, the choice for Windows 7. NewReno is older still.
BBR2 is offered by Windows 11 as experimental, and users have reported problems with it on some
builds.

## When the Network page offers it

When the Internet template uses anything other than CUBIC (or `default`, which is CUBIC on a PC).

## How much this is worth, honestly

`Plausible`. The difference shows on long, lossy paths, such as a download from a server on another
continent. For a game's own traffic, which is mostly UDP, it changes nothing.

## Trade-off

None known. It is Windows' default.

## Revert

Click **Revert** on its row in the app, or undo it from the History tab.
