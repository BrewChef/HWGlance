//! Felles datamodell. Alt av grensesnitt og rapporter bygger bare på denne,
//! slik at hvert operativsystem kun trenger sin egen innsamler.
use serde::Serialize;

#[derive(Clone, Serialize)]
pub struct Felt {
    pub navn: String,
    pub verdi: String,
    /// Serienummer, MAC-adresse o.l. Skjules til brukeren ber om å se dem.
    pub privat: bool,
}

#[derive(Clone, Serialize, Default)]
pub struct Enhet {
    pub navn: String,
    pub felt: Vec<Felt>,
}

impl Enhet {
    pub fn ny(navn: impl Into<String>) -> Self {
        Self { navn: navn.into(), felt: vec![] }
    }
    pub fn med(&mut self, navn: &str, verdi: impl Into<String>) {
        let verdi = verdi.into();
        if !verdi.trim().is_empty() {
            self.felt.push(Felt { navn: navn.into(), verdi, privat: false });
        }
    }
    pub fn kanskje(&mut self, navn: &str, verdi: Option<String>) {
        if let Some(v) = verdi {
            self.med(navn, v);
        }
    }
    pub fn privat(&mut self, navn: &str, verdi: Option<String>) {
        if let Some(v) = verdi.filter(|v| !v.trim().is_empty()) {
            self.felt.push(Felt { navn: navn.into(), verdi: v, privat: true });
        }
    }
}

#[derive(Clone, Serialize)]
pub struct Seksjon {
    pub navn: String,
    /// Én linje til oversiktssiden.
    pub kort: String,
    pub enheter: Vec<Enhet>,
}

#[derive(Clone, Serialize)]
pub struct Avlesning {
    pub gruppe: String,
    pub navn: String,
    pub verdi: f64,
    pub enhet: &'static str,
    /// Kritisk grense oppgitt av maskinvaren selv, hvis den finnes.
    pub grense: Option<f64>,
}

impl Avlesning {
    pub fn format(&self, v: f64) -> String {
        match self.enhet {
            "V" => format!("{v:.3} V"),
            "RPM" | "MHz" => format!("{v:.0} {}", self.enhet),
            e => format!("{v:.1} {e}"),
        }
        .replace('.', ",")
    }
}

/// Binære enheter, som HWiNFO bruker for minne.
pub fn gib(byte: u64) -> String {
    gib_punktum(byte).replace('.', ",")
}
fn gib_punktum(byte: u64) -> String {
    let b = byte as f64;
    let k = 1024f64;
    if b >= k.powi(4) {
        format!("{:.2} TiB", b / k.powi(4))
    } else if b >= k.powi(3) {
        format!("{:.1} GiB", b / k.powi(3))
    } else if b >= k.powi(2) {
        format!("{:.0} MiB", b / k.powi(2))
    } else {
        format!("{:.0} KiB", b / k)
    }
}

/// Desimale enheter, slik diskprodusentene oppgir størrelsen.
pub fn gb(byte: u64) -> String {
    let b = byte as f64;
    let t = if b >= 1e12 { format!("{:.2} TB", b / 1e12) } else if b < 1e9 { format!("{:.0} MB", b / 1e6) } else { format!("{:.0} GB", b / 1e9) };
    t.replace('.', ",")
}

pub const TRAADLAST: &str = "Belastning per tråd";
pub const TRAADFREKVENS: &str = "Frekvens per tråd";
