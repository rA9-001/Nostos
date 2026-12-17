# Retired tweaks

Entries taken out of the catalog. Nostos no longer offers them, never puts them in a preset, and
never re-applies them when Windows changes them back. Their definitions stay in the catalog files
so that a PC that applied one can still undo it to exactly what was there before: the Tweaks page
shows a card listing any that are still applied, with one button to undo them all.

The list is `CatalogFactory.RetiredIds`. A retired id must keep its definition; a test fails if
one is deleted.

## 0.7.1

- `update.pin-windows-version`: goes stale. A pinned version stops getting security updates
  once it is out of service. *Wait a year before the big Windows upgrade* does the same job
  without that.

## 0.8.0: the catalog cut to what a person can notice

**Nothing measurable on a current Windows.** Values the scheduler, the memory manager or NTFS
already handle well, or that only mattered on hardware nobody uses any more:
`mmcss.system-responsiveness`, `mmcss.network-throttling-off`, `mmcss.games-task-priority`,
`network.qos-reserved-bandwidth`, `network.tcp-latency`, `input.device-queue-size`,
`cpu.priority-separation`, `memory.paging-executive`, `memory.prefetch-tuning`,
`memory.svchost-split-threshold`, `storage.ntfs-last-access-off`, `storage.ntfs-8dot3-off`,
`power.throttling-off`, `process.game-tuning`, `process.persistent-priority`.

**The same as another entry, or one click in Windows' own Settings.** `gamedvr.policy-off` (the
same as `gamedvr.user-capture-off`), `services.delivery-optimization` (the same as
`update.delivery-optimization-off`), `shell.notifications-off` (Do not disturb),
`shell.transparency-off`, `update.active-hours` (Windows adjusts active hours itself, and
`update.no-auto-restart` covers the rest), `update.no-restart-notifications`.

**Costs more than it gives.** Hides what should be seen, holds back security fixes, or breaks
sleep, games or the network on some PCs: `graphics.fullscreen-optimizations-off`,
`gpu.tdr-delay`, `stability.no-restart-on-bluescreen` (Nostos reads the stop code from the event
log anyway), `power.modern-standby-off`, `network.ipv6-components`,
`update.notify-before-download`, `update.store-auto-download-off`,
`network.receive-coalescing-off`, `network.flow-control-off`.

**Services Windows does not start on its own** (Manual or trigger start), so "stop it starting at
boot" changed nothing; or that other parts of Windows need: `services.error-reporting`,
`services.diagnostic-policy`, `services.program-compatibility`, `services.remote-registry`,
`services.fax`, `services.bluetooth`, `services.touch-keyboard`, `services.payments-nfc`,
`services.geolocation`, `services.downloaded-maps`, `services.retail-demo`,
`services.windows-insider`, `services.xbox-accessory`, `services.xbox-live-auth`,
`services.xbox-game-save`, `services.xbox-networking`, `services.push-notifications`,
`services.printer-notifications`, `services.smart-card`, `services.sensors`, `services.phone`,
`services.wallet`, `services.parental-controls`, `services.offline-files`,
`services.windows-backup`, `services.wmp-network-sharing`, `services.internet-sharing`,
`services.netbios-helper`, `services.link-tracking`, `services.alljoyn-router`.

The three presets Basic, Intermediate and Expert went with them: most of what the upper two added
is in the lists above. One **Recommended** preset replaces them, beside **Security**. A preset file
the user edited stays as their own.
