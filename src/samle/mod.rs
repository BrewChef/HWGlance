//! Én innsamler per operativsystem, samme funksjoner ut.
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{Egen, Sensorer, klokke, oppetid, samle};

#[cfg(not(target_os = "linux"))]
mod annet {
    use crate::modell::*;
    pub fn samle() -> Vec<Seksjon> {
        vec![Seksjon {
            navn: "System".into(),
            kort: "Innsamler for dette systemet er ikke laget ennå".into(),
            enheter: vec![],
        }]
    }
    pub fn oppetid() -> Option<String> {
        None
    }
    pub fn klokke() -> Option<(String, String)> {
        None
    }
    #[derive(Default)]
    pub struct Egen;
    impl Egen {
        pub fn les(&mut self) -> Option<(u64, f64)> {
            None
        }
    }
    #[derive(Default)]
    pub struct Sensorer;
    impl Sensorer {
        pub fn les(&mut self) -> Vec<Avlesning> {
            vec![]
        }
    }
}
#[cfg(not(target_os = "linux"))]
pub use annet::{Egen, Sensorer, klokke, oppetid, samle};
