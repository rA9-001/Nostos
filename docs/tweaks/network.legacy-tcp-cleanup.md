# network.legacy-tcp-cleanup

**Group:** Performance & Gaming · **Improves:** Ping · **Risk:** Moderate · **Evidence:** Plausible · **Scope:** Machine · **Reboot:** yes

> Removes TCP values that tuning tools for Windows XP left in the registry, so Windows uses its own again.

## What it changes

Under `HKLM\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters`, deletes whichever of
these exist:

| Value | What it pinned |
| --- | --- |
| `TcpWindowSize` | the receive window |
| `GlobalMaxTcpWindowSize` | the largest receive window |
| `DefaultTTL` | how many hops a packet may make |
| `SackOpts` | selective acknowledgements |
| `TcpMaxDupAcks` | when a lost packet is resent |
| `EnablePMTUDiscovery` | only when `0`, which turns path MTU discovery off |

None of them exists on a clean install. Each removed value is captured first, so revert writes
it back exactly.

## Mechanism

Since Vista, Windows has sized the receive window itself and decided the rest per connection.
The values above are either ignored now or pin a number below what Windows would choose. With
`EnablePMTUDiscovery` at `0`, Windows sends every packet to a remote network at 576 bytes.

`Tcp1323Opts` is deliberately not on the list. netsh's own timestamp setting writes it, so it
can be there without any old tool having been near the PC.

## Why Moderate

Removing them returns Windows' defaults, but the TCP driver only reads them when it starts, so
the effect is not visible until after a restart. Everything here that needs one is rated
Moderate.

## Trade-off

None, unless one of these was set on purpose, for example a TTL a network administrator chose.

## Revert

Click **Revert** on its row in the app, or undo it from the History tab.
