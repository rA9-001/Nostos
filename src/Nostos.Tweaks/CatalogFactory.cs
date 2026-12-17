using Nostos.Core.Abstractions;
using Nostos.Core.Engine;
using Nostos.Tweaks.Declarative;
using Nostos.Tweaks.Native;

namespace Nostos.Tweaks;

/// <summary>
/// Assembles the full catalog.
///
/// Almost all of it is data: registry tweaks, service tweaks and per-adapter network settings
/// are JSON files under Catalog\, embedded in this assembly. What is left here is the handful
/// of tweaks that genuinely need code -- because they call an API, or because their revert is
/// something other than putting an old registry value back.
///
/// That split is the contributor surface. Adding a tweak should be a JSON object and a docs
/// page; needing to write a class is the signal that a tweak is doing something unusual, and
/// the friction is deliberate.
/// </summary>
public static class CatalogFactory
{
    /// <summary>
    /// Entries taken out of the catalog. They stay defined, so a PC that applied one can still
    /// read and undo it, but they are never offered, never part of a preset, and never put back
    /// when Windows changes them. See docs/tweaks/retired.md for why each one went.
    /// </summary>
    public static readonly IReadOnlySet<string> RetiredIds = new HashSet<string>(StringComparer.OrdinalIgnoreCase)
    {
        // ---- 0.7.1
        // Goes stale: a pinned version stops getting security updates once it is out of
        // service. "Wait a year before the big Windows upgrade" does the job without that.
        "update.pin-windows-version",

        // ---- 0.8.0: the catalog cut to what does something a person can notice.

        // Nothing measurable on a current Windows: values the scheduler, the memory manager or
        // NTFS already handle, or that only matter on hardware nobody games on any more.
        "mmcss.system-responsiveness",
        "mmcss.network-throttling-off",
        "mmcss.games-task-priority",
        "network.qos-reserved-bandwidth",
        "network.tcp-latency",
        "input.device-queue-size",
        "cpu.priority-separation",
        "memory.paging-executive",
        "memory.prefetch-tuning",
        "memory.svchost-split-threshold",
        "storage.ntfs-last-access-off",
        "storage.ntfs-8dot3-off",
        "power.throttling-off",
        "process.game-tuning",
        "process.persistent-priority",

        // The same as another entry, or one click in Windows' own Settings.
        "gamedvr.policy-off",
        "services.delivery-optimization",
        "shell.notifications-off",
        "shell.transparency-off",
        "update.active-hours",
        "update.no-restart-notifications",

        // Costs more than it gives: hides what should be seen, holds back security fixes,
        // or breaks sleep, games or the network on some PCs.
        "graphics.fullscreen-optimizations-off",
        "gpu.tdr-delay",
        "stability.no-restart-on-bluescreen",
        "power.modern-standby-off",
        "network.ipv6-components",
        "update.notify-before-download",
        "update.store-auto-download-off",
        "network.receive-coalescing-off",
        "network.flow-control-off",

        // Services Windows does not start on its own anyway (Manual or trigger start), so
        // "stop it starting at boot" changes nothing; or that other parts of Windows need.
        "services.error-reporting",
        "services.diagnostic-policy",
        "services.program-compatibility",
        "services.remote-registry",
        "services.fax",
        "services.bluetooth",
        "services.touch-keyboard",
        "services.payments-nfc",
        "services.geolocation",
        "services.downloaded-maps",
        "services.retail-demo",
        "services.windows-insider",
        "services.xbox-accessory",
        "services.xbox-live-auth",
        "services.xbox-game-save",
        "services.xbox-networking",
        "services.push-notifications",
        "services.printer-notifications",
        "services.smart-card",
        "services.sensors",
        "services.phone",
        "services.wallet",
        "services.parental-controls",
        "services.offline-files",
        "services.windows-backup",
        "services.wmp-network-sharing",
        "services.internet-sharing",
        "services.netbios-helper",
        "services.link-tracking",
        "services.alljoyn-router",
    };

    /// <summary>What the catalog offers.</summary>
    public static IReadOnlyList<ITweak> CreateAll()
        => [.. Everything().Where(t => !RetiredIds.Contains(t.Metadata.Id))];

    /// <summary>What it no longer offers, still able to be undone.</summary>
    public static IReadOnlyList<ITweak> CreateRetired()
        => [.. Everything().Where(t => RetiredIds.Contains(t.Metadata.Id)).Select(t => new RetiredTweak(t))];

    /// <summary>Every definition there is, offered or retired.</summary>
    public static IReadOnlyList<ITweak> Everything()
    {
        var tweaks = new List<ITweak>();

        foreach (var definition in RegistryTweakCatalog.LoadEmbedded())
            tweaks.Add(new RegistryTweak(definition));

        foreach (var definition in ServiceTweakCatalog.LoadEmbedded())
            tweaks.Add(definition.ToTweak());

        foreach (var definition in AdapterTweakCatalog.LoadEmbedded())
            tweaks.Add(definition.ToTweak());

        // The four that are not data. Each one reverts to something it had to go and read at
        // apply time: a power scheme GUID, a process's previous priority class, every permanent
        // image priority on the machine, the TCP parameters of whichever interface is carrying
        // the default route.
        tweaks.Add(new UltimatePerformanceTweak());
        tweaks.Add(new GameProcessTuningTweak());
        tweaks.Add(new ImagePriorityTweak());
        tweaks.Add(new TcpLatencyTweak());

        // The Network page's fixes. Windows' own TCP defaults, put back with netsh, which keeps
        // no history -- so each one journals the value it replaced. And a DNS provider per
        // adapter, through the same call Settings makes.
        tweaks.Add(TcpGlobalTweak.AutoTuning());
        tweaks.Add(TcpGlobalTweak.Rss());
        tweaks.Add(TcpGlobalTweak.Congestion());
        tweaks.Add(new LegacyTcpCleanupTweak());
        tweaks.AddRange(DnsProviderTweak.All());

        return tweaks;
    }

    /// <summary>
    /// The catalog, plus NVIDIA driver settings resolved on demand by id. Those are never listed
    /// -- see <see cref="DriverSettingTweak"/> -- but every process that can revert has to be
    /// able to find them, which is why they are wired in here rather than in the window.
    /// </summary>
    public static TweakRegistry CreateRegistry() => new(CreateAll(), AppMadeChanges.TryCreate, CreateRetired());
}
