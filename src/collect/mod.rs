//! One collector per operating system, all exposing the same functions.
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

#[cfg(not(any(target_os = "linux", windows)))]
mod other {
    use crate::lang::tr;
    use crate::model::*;
    pub fn collect() -> Vec<Section> {
        vec![Section {
            name: tr("System").into(),
            summary: tr("The collector for this system is not written yet").into(),
            devices: vec![],
        }]
    }
    pub fn hints() -> Vec<Hint> {
        vec![]
    }
    pub fn uptime() -> Option<String> {
        None
    }
    pub fn clock() -> Option<(String, String)> {
        None
    }
    pub fn helper() {}
    pub fn disks_need_admin() -> bool {
        false
    }
    #[derive(Default)]
    pub struct Usage;
    impl Usage {
        pub fn read(&mut self, _processes: bool) -> UsageSnapshot {
            UsageSnapshot::default()
        }
    }
    #[derive(Default)]
    pub struct SelfUsage;
    impl SelfUsage {
        pub fn read(&mut self) -> Option<(u64, f64)> {
            None
        }
    }
    #[derive(Default)]
    pub struct Sensors;
    impl Sensors {
        pub fn read(&mut self) -> Vec<Reading> {
            vec![]
        }
    }
}
#[cfg(not(any(target_os = "linux", windows)))]
pub use other::{SelfUsage, Sensors, Usage, clock, collect, disks_need_admin, helper, hints, uptime};

/// How the processor's power use can be read on this system.
#[derive(PartialEq)]
#[allow(dead_code)]
pub enum PowerAccess {
    /// Through the helper, after the administrator password.
    Admin,
    /// Only with a kernel driver HWGlance does not include.
    Driver,
    Unavailable,
}

/// Linux asks for the administrator password. Windows needs the PawnIO driver first, and then
/// asks for approval in the same way.
pub fn power_access() -> PowerAccess {
    #[cfg(target_os = "linux")]
    return PowerAccess::Admin;
    #[cfg(windows)]
    {
        static INSTALLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        return if *INSTALLED.get_or_init(pawnio::installed) { PowerAccess::Admin } else { PowerAccess::Driver };
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    return PowerAccess::Unavailable;
}

/// Shown on the sensor page when the system keeps sensors from ordinary programs.
pub fn sensor_note() -> Option<&'static str> {
    if !cfg!(windows) { return None; }
    Some(match power_access() {
        PowerAccess::Admin => "Processor temperature and power come through the PawnIO driver: press Show on the Usage page.",
        _ => "Windows only gives the processor temperature, fan speeds and voltages to programs with a kernel driver. Install the free PawnIO driver from pawnio.eu to see them.",
    })
}
