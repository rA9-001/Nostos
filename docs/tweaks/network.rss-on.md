# network.rss-on

**Group:** Performance & Gaming · **Improves:** Ping · **Risk:** Safe · **Evidence:** Plausible · **Scope:** Machine · **Reboot:** no

> Lets the network card spread incoming traffic over several processor cores, as Windows does by default.

## What it changes

`netsh int tcp set global rss=enabled`

Capture reads the current state from `netsh int tcp show global`; revert sets it back.

## Mechanism

With receive-side scaling, the network card hashes each connection to one of several receive
queues, and each queue's work runs on its own core. Off, one core does all of it. On a fast line,
or with a busy core, that core becomes the limit and packets wait for it.

Some old guides turned it off to work around driver bugs from around 2008.

## When the Network page offers it

When it is off.

## How much this is worth, honestly

`Plausible`. It matters on fast lines and busy CPUs; on a 100 Mbit/s line with an idle CPU,
one core keeps up either way.

## Trade-off

None. On is Windows' default. A network card that does not support RSS ignores the setting.

## Revert

Click **Revert** on its row in the app, or undo it from the History tab.
