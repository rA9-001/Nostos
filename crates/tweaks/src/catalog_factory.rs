//! Puts the catalog together: the data files, the tweaks that are code, and the ones no longer
//! offered.

use std::sync::Arc;

use nostos_core::Result;
use nostos_core::engine::TweakRegistry;
use nostos_core::tweak::Tweak;

use crate::declarative::registry_tweak::RegistryTweak;
use crate::declarative::{native_tweak_definitions, registry_tweak_definition};
use crate::native::app_made_changes;
use crate::native::dns_provider_tweak::DnsProviderTweak;
use crate::native::game_process_tuning_tweak::GameProcessTuningTweak;
use crate::native::image_priority_tweak::ImagePriorityTweak;
use crate::native::legacy_tcp_cleanup_tweak::LegacyTcpCleanupTweak;
use crate::native::network_adapter_tweak::NetworkAdapterTweak;
use crate::native::tcp_global_tweak::TcpGlobalTweak;
use crate::native::tcp_latency_tweak::TcpLatencyTweak;
use crate::native::ultimate_performance_tweak::UltimatePerformanceTweak;
use crate::native::windows_service_tweak::WindowsServiceTweak;
use crate::retired_tweak::RetiredTweak;

/// Taken out of the catalog. They stay defined, so a PC that applied one can still read and undo
/// it, but they are never offered, never part of a profile and never put back when Windows changes
/// them. docs/tweaks/retired.md says why each one went.
pub const RETIRED_IDS: &[&str] = &[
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
];

/// Every definition there is, in the order the files have them. The retired ones are marked so.
pub fn everything() -> Result<Vec<Arc<dyn Tweak>>> {
    let mut tweaks: Vec<Arc<dyn Tweak>> = Vec::with_capacity(128);
    fn add(tweaks: &mut Vec<Arc<dyn Tweak>>, tweak: impl Tweak + 'static) {
        let retired = RETIRED_IDS.iter().any(|id| id.eq_ignore_ascii_case(&tweak.metadata().id));
        tweaks.push(if retired { Arc::new(RetiredTweak::new(tweak)) } else { Arc::new(tweak) });
    }
    let list = &mut tweaks;

    for definition in registry_tweak_definition::load_embedded()? {
        add(list, RegistryTweak::new(definition));
    }
    for definition in native_tweak_definitions::load_services()? {
        add(list, WindowsServiceTweak::new(definition)?);
    }
    for definition in native_tweak_definitions::load_adapters()? {
        add(list, NetworkAdapterTweak::new(definition));
    }

    // Not data: each of these reverts to something it has to read when it is applied.
    add(list, UltimatePerformanceTweak::default());
    add(list, GameProcessTuningTweak::default());
    add(list, ImagePriorityTweak::default());
    add(list, TcpLatencyTweak::default());

    // The Network page's fixes.
    add(list, TcpGlobalTweak::auto_tuning());
    add(list, TcpGlobalTweak::rss());
    add(list, TcpGlobalTweak::congestion());
    add(list, LegacyTcpCleanupTweak::default());
    for provider in DnsProviderTweak::all() {
        add(list, provider);
    }
    Ok(tweaks)
}

/// What the catalog offers.
pub fn create_all() -> Result<Vec<Arc<dyn Tweak>>> {
    Ok(everything()?.into_iter().filter(|t| !t.metadata().retired).collect())
}

/// The catalog, the retired tweaks that can only be undone, and the changes the window makes, which
/// are found by id and never listed. Those are in here and not in the window because every process
/// that can revert has to find them.
pub fn create_registry() -> Result<TweakRegistry> {
    let (retired, offered) = everything()?.into_iter().partition(|t| t.metadata().retired);
    TweakRegistry::new(offered)?.with_resolver(app_made_changes::try_create).with_retired(retired)
}
