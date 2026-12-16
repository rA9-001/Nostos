# The Network page

Measure the connection first, then judge Windows' network settings against what was measured,
and change only what the measurement calls for. Every change is a tweak: recorded in History and
undone from there.

It is the same page as the System check, Security and Privacy, over its own rules
(`NetworkChecks` in `Nostos.Core`) and its own probe (`Nostos.Win32.Network`). Opening the page
measures; nothing is changed until a **Fix** or **Optimize** button is pressed.

## Why not just a TCP optimizer

Tools like SG TCP Optimizer set a list of values: MTU, TTL, window sizes, the congestion
provider, Nagle, QoS reservations. Most of that list dates from Windows XP. Since Vista, Windows
sizes the receive window itself and chooses most of the rest per connection, so the values are
now either Windows' default already, ignored, or pinned below what Windows would choose. And
none of them shortens the trip a packet takes to a game server.

So this page does what such tools do not:

- it **measures** where delay actually comes from: inside the home (ping to the router), on the
  line (ping to the internet, jitter, loss), when the line is busy (bufferbloat), or at lookup
  (DNS);
- it looks for what **old tools left behind** that now costs speed, and puts Windows' own
  default back;
- it changes a setting only when the measurement says the change pays: a DNS server is offered
  only when it is clearly faster here, not because a list says so.

## What it measures

Taking about three seconds, all at once, on every visit and on **Check again**:

| Row | How |
|---|---|
| Connection | The adapter the route to the internet leaves by (`GetBestInterface`), or under a VPN the physical one beneath it. Link speed; for Wi-Fi the signal and channel from the WLAN API; the adapter's Speed & Duplex and Energy Efficient Ethernet settings from its driver keys. |
| Ping to your router | 20 pings to the default gateway, 100 ms apart: median, jitter (the mean difference between consecutive replies), worst, loss. |
| Ping to the internet | The same to 1.1.1.1. |
| DNS server | The connection's first DNS server raced against Cloudflare, Google and Quad9: ten well-known names asked twice each over plain UDP, timed from send to answer, median. Windows' cache is not involved. |
| Largest packet (MTU) | Pings to 1.1.1.1 marked "don't fragment", halved toward the largest that gets through. |
| TCP receive window, congestion control, receive-side scaling | `netsh int tcp show global` and `show supplemental template=internet`. |
| Leftover TCP tuning | XP-era values under `Tcpip\Parameters`. |

### The speed test

Runs only on **Run speed test**, because it uses data: about nine seconds flat out each way
against Cloudflare's speed-test servers (`speed.cloudflare.com`), six connections at a time,
capped at 1.5 GB down. Ping to 1.1.1.1 is measured at rest first, then throughout the download
and the upload.

The number that matters is how much the ping rises while the line is full: **bufferbloat**. A
router or modem that queues packets instead of dropping them makes a game's packets wait behind
whatever is filling the line. It is graded on the scale the common bufferbloat tests use: A+
under 5 ms added, A under 30, B under 60, C under 200, D under 400, F beyond. Under 30 ms is
**Fine**, under 100 **Consider**, more a **Problem**.

No Windows setting fixes bufferbloat: the queue is in the router. The row says what does: Smart
Queue Management (SQM, Cake, fq_codel, Adaptive QoS) on the router, set to about 90 % of the
measured speeds.

## What it judges, and what it offers

| Row | Consider or Problem when | Fix |
|---|---|---|
| Connection | a cable at 100 Mbit/s or less; Speed & Duplex set by hand; Wi-Fi under 50 % signal or on 2.4 GHz | advice: a cable, the port, the band |
| Ping to your router | any loss; over 5 ms (cable) or 15 ms (Wi-Fi), or jittery | advice |
| Ping to the internet | loss (two in twenty is a problem); jitter over 10 ms; over 60 ms to the nearest server | advice |
| Speed and lag under load | over 30 ms added under load | advice for the router |
| DNS server | the fastest public resolver is at least 15 ms faster **and** under two thirds of the time; or the current one fails | `network.dns-cloudflare` / `-google` / `-quad9`, whichever was fastest |
| Largest packet | never: information only (see below) | — |
| TCP receive window | auto-tuning below `normal` (problem) or `experimental` | `network.tcp-autotuning-normal` |
| TCP congestion control | anything but CUBIC: CTCP, NewReno, DCTCP, BBR2 | `network.congestion-cubic` |
| Receive-side scaling | off | `network.rss-on` |
| Leftover TCP tuning | any present | `network.legacy-tcp-cleanup` |
| Network card power saving | Energy Efficient Ethernet or Green Ethernet on, on a cable | `network.energy-efficient-ethernet-off` |

**Fix** applies the tweak through the same path as the Tweaks tab, and the page measures again
afterwards. **Optimize (n)** at the top applies every fix on the page, one tweak at a time. All
of them are machine-wide, so they need the service or an elevated window.

What is **never** second-guessed:

- a DNS server on the home network that is not the router: a Pi-hole, a company's, one set up on
  purpose;
- anything about DNS while a VPN carries the traffic: the VPN owns it;
- the MTU. A smaller path MTU (1492 on DSL with PPPoE, less under a VPN) is normal, and Windows
  finds it on its own. Setting the PC's MTU by hand, as TCP Optimizer does, also shrinks every
  packet on the home network, so the page shows the number and leaves it.

## The tweaks it uses

Each has its own page under [tweaks/](tweaks/), with the mechanism and the evidence:

- [network.tcp-autotuning-normal](tweaks/network.tcp-autotuning-normal.md)
- [network.congestion-cubic](tweaks/network.congestion-cubic.md)
- [network.rss-on](tweaks/network.rss-on.md)
- [network.legacy-tcp-cleanup](tweaks/network.legacy-tcp-cleanup.md)
- [network.dns-cloudflare](tweaks/network.dns-cloudflare.md), [network.dns-google](tweaks/network.dns-google.md), [network.dns-quad9](tweaks/network.dns-quad9.md)
- [network.energy-efficient-ethernet-off](tweaks/network.energy-efficient-ethernet-off.md)

The netsh settings keep no history of their own, so each tweak records the value it replaced in
the journal, and revert sets exactly that value again.

The latency tweaks that trade something away (interrupt moderation, receive coalescing, flow
control, Nagle) stay on the Tweaks tab. They are choices, not fixes, and this page does not
press them on anyone.
