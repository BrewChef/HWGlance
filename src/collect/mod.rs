//! One collector per operating system, all exposing the same functions.
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{SelfUsage, Sensors, clock, collect, hints, uptime};

#[cfg(not(target_os = "linux"))]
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
#[cfg(not(target_os = "linux"))]
pub use other::{SelfUsage, Sensors, clock, collect, hints, uptime};
