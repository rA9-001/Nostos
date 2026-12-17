# network.dns-cloudflare

**Group:** Performance & Gaming · **Improves:** Ping · **Risk:** Safe · **Evidence:** Plausible · **Scope:** Machine · **Reboot:** no

> Sets the DNS servers of the PC's Ethernet and Wi-Fi adapters to Cloudflare.

## What it changes

For every Ethernet and Wi-Fi adapter that is connected (virtual switches and VPN tunnels are
left out), sets the DNS servers:

- IPv4: 1.1.1.1, 1.0.0.1
- IPv6: 2606:4700:4700::1111, 2606:4700:4700::1001

It does this through `SetInterfaceDnsSettings`, the call Windows Settings makes, so the change is
live at once and shows in Settings. Then the DNS cache is flushed. Capture keeps each adapter's
previous servers, which for most PCs is none ("from the router"); revert puts exactly those back.

## When the Network page offers it

The page times the current DNS server against Cloudflare, Google and Quad9, with ten well-known
names asked twice each. It offers the fastest only when that one answers at least 15 ms sooner
**and** in under two thirds of the time. A smaller difference is noise.

It never offers a change when the current server is on the home network but is not the router
(a Pi-hole, a company's server), or when a VPN carries the traffic: those were chosen on purpose.

## How much this is worth, honestly

`Plausible`. DNS decides how fast a new connection starts: a page, a download, a game's login.
It has no effect on ping inside a game, which goes to an address already known.

## Privacy

Cloudflare says it never writes the querying address to disk and deletes its logs within 25 hours. Using any public resolver means that provider sees the names your PC looks up, instead of
your internet provider.

## Trade-off

Some internet providers and company networks resolve names of their own (a router's setup page,
an intranet) only through their DNS. Those names stop working until it is reverted.

## Revert

Click **Revert** on its row in the app, or undo it from the History tab.
