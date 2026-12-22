//! Shared data model. The interface and the reports build on this alone,
//! so each operating system only needs its own collector.
use crate::lang::{dec, tr};
use serde::Serialize;

#[derive(Clone, Serialize)]
pub struct Field {
    pub name: String,
    pub value: String,
    /// Serial number, MAC address etc. Hidden until the user asks to see them.
    pub private: bool,
}

#[derive(Clone, Serialize, Default)]
pub struct Device {
    pub name: String,
    pub fields: Vec<Field>,
}

impl Device {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: tr(&name.into()).to_string(), fields: vec![] }
    }
    pub fn add(&mut self, name: &str, value: impl Into<String>) {
        let value = value.into();
        if !value.trim().is_empty() {
            self.fields.push(Field { name: tr(name).into(), value, private: false });
        }
    }
    pub fn add_opt(&mut self, name: &str, value: Option<String>) {
        if let Some(v) = value {
            self.add(name, v);
        }
    }
    pub fn private(&mut self, name: &str, value: Option<String>) {
        if let Some(v) = value.filter(|v| !v.trim().is_empty()) {
            self.fields.push(Field { name: tr(name).into(), value: v, private: true });
        }
    }
}

#[derive(Clone, Serialize)]
pub struct Section {
    pub name: String,
    /// One line for the overview page.
    pub summary: String,
    pub devices: Vec<Device>,
}

/// Something the user can fix, such as a missing driver.
#[derive(Clone, Serialize, PartialEq)]
pub struct Hint {
    pub text: String,
    pub command: Option<String>,
}

#[derive(Clone, Serialize)]
pub struct Reading {
    pub group: String,
    pub name: String,
    pub value: f64,
    pub unit: &'static str,
    /// Critical limit reported by the hardware itself, if any.
    pub limit: Option<f64>,
}

impl Reading {
    pub fn format(&self, v: f64) -> String {
        match self.unit {
            "V" => format!("{v:.3} V"),
            "RPM" | "MHz" => format!("{v:.0} {}", self.unit),
            e => format!("{v:.1} {e}"),
        }
        .replace('.', dec())
    }
}

/// Memory modules are whole GiB; avoid "16.0 GiB".
pub fn gib_whole(byte: u64) -> String {
    if byte > 0 && byte % (1 << 30) == 0 { format!("{} GiB", byte >> 30) } else { gib(byte) }
}

/// Binary units, as commonly used for memory.
pub fn gib(byte: u64) -> String {
    gib_raw(byte).replace('.', dec())
}
fn gib_raw(byte: u64) -> String {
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

/// Decimal units, the way disk vendors state sizes.
pub fn gb(byte: u64) -> String {
    let b = byte as f64;
    let t = if b >= 1e12 { format!("{:.2} TB", b / 1e12) } else if b < 1e9 { format!("{:.0} MB", b / 1e6) } else { format!("{:.0} GB", b / 1e9) };
    t.replace('.', dec())
}

pub const THREAD_LOAD: &str = "Load per thread";
pub const THREAD_FREQ: &str = "Frequency per thread";

/// What the machine is doing right now, for the Usage page.
#[derive(Clone, Default)]
pub struct UsageSnapshot {
    pub mem_total: u64,
    pub mem_used: u64,
    pub mem_cache: u64,
    pub mem_free: u64,
    pub swap_total: u64,
    pub swap_used: u64,
    pub disks: Vec<DiskIo>,
    /// Mount point, total and free bytes.
    pub filesystems: Vec<(String, u64, u64)>,
    pub nets: Vec<NetIo>,
    pub processes: Vec<Process>,
    /// Sensor group of each graphics card and its total memory.
    pub vram_total: Vec<(String, u64)>,
}

#[derive(Clone)]
pub struct DiskIo {
    pub name: String,
    /// Bytes per second.
    pub read: f64,
    pub write: f64,
}

#[derive(Clone)]
pub struct NetIo {
    pub name: String,
    pub down: f64,
    pub up: f64,
}

#[derive(Clone)]
pub struct Process {
    pub name: String,
    /// Share of the whole processor.
    pub cpu: f64,
    pub memory: u64,
}
