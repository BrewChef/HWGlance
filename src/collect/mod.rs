//! One collector per operating system, all exposing the same functions.
mod common;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{SelfUsage, Sensors, Usage, clock, collect, helper, hints, uptime};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
mod winperf;
#[cfg(windows)]
pub use windows::{SelfUsage, Sensors, Usage, clock, collect, helper, hints, uptime};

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
pub use other::{SelfUsage, Sensors, Usage, clock, collect, helper, hints, uptime};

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

#[cfg(target_os = "linux")]
pub const POWER_ACCESS: PowerAccess = PowerAccess::Admin;
#[cfg(windows)]
pub const POWER_ACCESS: PowerAccess = PowerAccess::Driver;
#[cfg(not(any(target_os = "linux", windows)))]
pub const POWER_ACCESS: PowerAccess = PowerAccess::Unavailable;

/// Shown on the sensor page when the system keeps sensors from ordinary programs.
pub fn sensor_note() -> Option<&'static str> {
    if cfg!(windows) {
        Some("Windows only gives the processor temperature, fan speeds and voltages to programs with their own kernel driver. HWGlance does not include one yet.")
    } else {
        None
    }
}
