//! One collector per operating system, all exposing the same functions.
#[cfg_attr(target_os = "macos", allow(dead_code))]
mod common;
#[cfg(any(windows, test))]
mod product_key;
#[cfg(any(windows, test))]
mod smart;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{SelfUsage, Sensors, Usage, clock, collect, disks_need_admin, helper, hints, uptime};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
mod winperf;
#[cfg(windows)]
mod pawnio;
#[cfg(windows)]
mod device;
#[cfg(windows)]
pub use windows::{SelfUsage, Sensors, Usage, clock, collect, disks_need_admin, helper, hints, uptime};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
mod iokit;
#[cfg(any(all(target_os = "macos", target_arch = "x86_64"), test))]
mod smc;
#[cfg(target_os = "macos")]
pub use macos::{SelfUsage, Sensors, Usage, clock, collect, disks_need_admin, helper, hints, uptime};

/// How the processor's power use can be read on this system.
#[derive(PartialEq)]
#[allow(dead_code)]
pub enum PowerAccess {
    /// Through the helper, after the administrator password.
    Admin,
    /// Only with a kernel driver HWGlance does not include.
    Driver,
    /// Among the ordinary sensors, for everyone.
    Open,
}

/// Linux asks for the administrator password. Windows needs the PawnIO driver first, and then
/// asks for approval in the same way. A Mac lets every program read it.
pub fn power_access() -> PowerAccess {
    #[cfg(target_os = "linux")]
    return PowerAccess::Admin;
    #[cfg(windows)]
    {
        static INSTALLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        return if *INSTALLED.get_or_init(pawnio::installed) { PowerAccess::Admin } else { PowerAccess::Driver };
    }
    #[cfg(target_os = "macos")]
    return PowerAccess::Open;
}

/// Shown on the sensor page when the system keeps sensors from ordinary programs.
pub fn sensor_note() -> Option<&'static str> {
    if !cfg!(windows) { return None; }
    Some(match power_access() {
        PowerAccess::Admin => "Processor temperature and power come through the PawnIO driver: press Show on the Usage page.",
        _ => "Windows only gives the processor temperature, fan speeds and voltages to programs with a kernel driver. Install the free PawnIO driver from pawnio.eu to see them.",
    })
}
