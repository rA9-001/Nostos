# network.tcp-autotuning-normal

**Group:** Performance & Gaming · **Improves:** Ping · **Risk:** Safe · **Evidence:** Plausible · **Scope:** Machine · **Reboot:** no

> Lets one download grow its TCP receive window to fill a fast line, as Windows does by default.

## What it changes

`netsh int tcp set global autotuninglevel=normal`

The receive window auto-tuning level lives in Windows' network store, not in a registry value, so
netsh (Windows' own tool for it) sets it. Capture reads the current level from
`netsh int tcp show global` and keeps it in the journal; revert sets that level again.

## Mechanism

TCP can only have one receive window of data in flight before it waits for an acknowledgement.
Throughput is therefore capped at window ÷ round-trip time. With auto-tuning at `normal`, Windows
grows the window as the connection shows it can take more. At `restricted` or `highlyrestricted`
it grows only a little, and at `disabled` it stays at 64 KB: at 20 ms that is about 26 Mbit/s for
a single download, however fast the line.

Old tuning guides recommended limiting it to work around broken routers of the Vista era. Those
routers are long gone; the cap is not.

## When the Network page offers it

When the level is anything other than `normal`. `restricted`, `highlyrestricted` and `disabled`
are a problem; `experimental` is a consideration, since it lets the window grow far past what a
home line needs.

## How much this is worth, honestly

`Plausible`. The arithmetic is exact; what it is worth on a given PC depends on how far the line
is from the cap. A PC already at `normal`, which is nearly all of them, gains nothing.

## Trade-off

None. `normal` is Windows' default.

## Revert

Click **Revert** on its row in the app, or undo it from the History tab.
