//! Tweaks that need code: they call an API, find their target on the machine, or undo themselves
//! by something other than writing an old registry value back.

pub mod app_made_changes;
pub mod dns_provider_tweak;
pub mod driver_app_tweak;
pub mod driver_setting_tweak;
pub mod game_changes;
pub mod game_process_tuning_tweak;
pub mod game_setting_tweak;
pub mod image_priority_tweak;
pub mod legacy_tcp_cleanup_tweak;
pub mod network_adapter_tweak;
pub mod nvidia_changes;
pub mod tcp_global_tweak;
pub mod tcp_latency_tweak;
pub mod ultimate_performance_tweak;
pub mod windows_service_tweak;

/// Under HKLM: one subkey per network interface, named `{GUID}`.
const INTERFACES: &str = r"SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces";
