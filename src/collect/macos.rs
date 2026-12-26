//! Reads macOS: the device tree (iokit.rs), Apple's own system_profiler and the kernel's values.
//! Needs no password. The sensors come through macmon on Apple Silicon and from the
//! System Management Controller (smc.rs) in Macs with an Intel processor.
use super::common::*;
use super::iokit;
use crate::lang::{date, dec, tr, trf};
use crate::model::*;
use serde_json::Value;
use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
pub use super::common::SelfUsage;
use sysinfo::{Disks, Networks, ProcessesToUpdate, System};
use usb_ids::FromId as _;

// ───────────────────────── Sources ─────────────────────────

fn run(program: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(program).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    Some(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// The reports used from system_profiler, Apple's own overview of the Mac.
const REPORTS: [&str; 12] = ["SPHardwareDataType", "SPSoftwareDataType", "SPMemoryDataType", "SPDisplaysDataType",
    "SPNVMeDataType", "SPSerialATADataType", "SPStorageDataType", "SPAudioDataType", "SPPowerDataType",
    "SPBluetoothDataType", "SPiBridgeDataType", "SPPCIDataType"];

/// Some versions of macOS print a line of text before the JSON.
fn parse_report(out: &str, kind: &str) -> Vec<Value> {
    let Some(start) = out.find('{') else { return vec![] };
    let first = serde_json::Deserializer::from_str(&out[start..]).into_iter::<Value>().next();
    first.and_then(Result::ok).and_then(|mut v| Some(std::mem::take(v.get_mut(kind)?.as_array_mut()?))).unwrap_or_default()
}

/// One report. They take a second or so each, so all are read at once, the first time one is needed.
fn report(kind: &str) -> &'static [Value] {
    static ALL: OnceLock<HashMap<&str, Vec<Value>>> = OnceLock::new();
    ALL.get_or_init(|| std::thread::scope(|s| {
        let running = REPORTS.map(|kind| (kind, s.spawn(move || {
            run("/usr/sbin/system_profiler", &["-json", kind]).map(|o| parse_report(&o, kind)).unwrap_or_default()
        })));
        running.into_iter().map(|(kind, t)| (kind, t.join().unwrap_or_default())).collect()
    })).get(kind).map_or(&[], Vec::as_slice)
}

fn text(v: &Value, k: &str) -> Option<String> {
    let s = match &v[k] {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    genuine(s)
}

fn list<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v[k].as_array().map_or(&[], Vec::as_slice)
}

fn sysctl(name: &str) -> Option<Vec<u8>> {
    let name = std::ffi::CString::new(name).ok()?;
    let mut data = vec![0u8; 4096];
    let mut size = data.len();
    // SAFETY: the name is NUL-terminated, and size is the length of the buffer.
    let r = unsafe { libc::sysctlbyname(name.as_ptr(), data.as_mut_ptr().cast(), &mut size, std::ptr::null_mut(), 0) };
    data.truncate(size);
    (r == 0).then_some(data)
}

fn sysctl_text(name: &str) -> Option<String> {
    let b = sysctl(name)?;
    genuine(String::from_utf8_lossy(&b).trim_matches(['\0', ' ']).to_string())
}

fn sysctl_number(name: &str) -> Option<u64> {
    let b = sysctl(name)?;
    match b.len() {
        4 => Some(u32::from_le_bytes(b.try_into().ok()?) as u64),
        8 => Some(u64::from_le_bytes(b.try_into().ok()?)),
        _ => None,
    }
}

fn virtual_machine() -> bool {
    sysctl_number("kern.hv_vmm_present") == Some(1)
}

fn apple_silicon() -> bool {
    cfg!(target_arch = "aarch64")
}

fn decimal(v: f64, digits: usize) -> String {
    format!("{v:.digits$}").replace('.', dec())
}

/// "spdisplays_yes", "TRUE" and "attrib_on" all mean yes.
fn yes(v: &Value, k: &str) -> bool {
    text(v, k).is_some_and(|t| { let t = t.to_lowercase(); t == "true" || t.ends_with("yes") || t.ends_with("_on") })
}

pub fn collect() -> Vec<Section> {
    vec![system(), security(), processor(), machine(), memory(), graphics(), displays(), storage(), network(), bluetooth(), audio(), battery(), usb(), pci()]
        .into_iter().filter(|s| !s.devices.is_empty()).collect()
}

pub fn uptime() -> Option<String> {
    System::uptime().ok().map(|s| duration(s as f64))
}

/// Local (date, time).
pub fn clock() -> Option<(String, String)> {
    // SAFETY: both functions only write the structs they are given.
    let t = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut t: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut t).is_null() { return None; }
        t
    };
    Some((date(t.tm_year + 1900, t.tm_mon + 1, t.tm_mday), format!("{:02}:{:02}:{:02}", t.tm_hour, t.tm_min, t.tm_sec)))
}

/// Nothing on a Mac needs the administrator helper.
pub fn helper() {}

pub fn disks_need_admin() -> bool {
    false
}

// ───────────────────────── System, security, processor ─────────────────────────

fn system() -> Section {
    let mut e = Device::new("System");
    let r = report("SPSoftwareDataType").first().unwrap_or(&Value::Null);
    let name = text(r, "os_version").or_else(|| sysctl_text("kern.osproductversion").map(|v| format!("macOS {v}"))).unwrap_or("macOS".into());
    e.add("Version", name.as_str());
    e.add_opt("Kernel", text(r, "kernel_version"));
    e.add("Architecture", if apple_silicon() { "Apple Silicon (arm64)" } else { "Intel (x86_64)" });
    e.add_opt("Startup disk", text(r, "boot_volume"));
    e.add_opt("Hostname", sysctl_text("kern.hostname"));
    if virtual_machine() { e.add("Virtualization", tr("Running in a virtual machine")); }
    e.add_opt("Uptime", uptime());
    Section { name: tr("System").into(), summary: name, devices: vec![e] }
}

fn on_off(on: bool) -> &'static str {
    tr(if on { "On" } else { "Off" })
}

/// What protects the Mac and the files on it.
fn security() -> Section {
    let mut e = Device::new("Security");
    let mut summary = vec![];
    let mut state = |name: &str, out: Option<String>, on: &str, off: &str| {
        let out = out.unwrap_or_default().to_lowercase();
        let value = if out.contains(on) { on_off(true) } else if out.contains(off) { on_off(false) } else { return };
        e.add(name, value);
        summary.push(format!("{}: {}", tr(name), value.to_lowercase()));
    };
    state("FileVault (disk encryption)", run("/usr/bin/fdesetup", &["status"]), "filevault is on", "filevault is off");
    state("System Integrity Protection", run("/usr/bin/csrutil", &["status"]), "status: enabled", "status: disabled");
    state("Gatekeeper (checks apps)", run("/usr/sbin/spctl", &["--status"]), "assessments enabled", "assessments disabled");
    state("Firewall", run("/usr/libexec/ApplicationFirewall/socketfilterfw", &["--getglobalstate"]), "enabled", "disabled");
    if let Some(r) = report("SPiBridgeDataType").first() {
        e.add_opt("Security chip", text(r, "ibridge_model_name"));
        e.add_opt("Secure Boot", text(r, "ibridge_secure_boot"));
    }
    let summary = summary.into_iter().take(2).collect::<Vec<_>>().join(", ");
    Section { name: tr("Security").into(), summary, devices: if e.fields.is_empty() { vec![] } else { vec![e] } }
}

struct CoreKind { name: String, cores: u64, l2: Option<u64> }

/// Fast and economical cores, the fastest first. Empty on Intel.
fn core_kinds() -> Vec<CoreKind> {
    (0..sysctl_number("hw.nperflevels").unwrap_or(0)).filter_map(|i| Some(CoreKind {
        name: sysctl_text(&format!("hw.perflevel{i}.name"))?,
        cores: sysctl_number(&format!("hw.perflevel{i}.physicalcpu"))?,
        l2: sysctl_number(&format!("hw.perflevel{i}.l2cachesize")).filter(|s| *s > 0),
    })).collect()
}

fn core_label(name: &str) -> String {
    match name {
        "Performance" => tr("Performance cores").into(),
        "Efficiency" => tr("Efficiency cores").into(),
        "Super" => tr("Super cores").into(),
        n => n.into(),
    }
}

fn processor() -> Section {
    let r = report("SPHardwareDataType").first().unwrap_or(&Value::Null);
    let model = sysctl_text("machdep.cpu.brand_string").or(text(r, "chip_type")).or(text(r, "cpu_type")).unwrap_or(tr("Unknown processor").into());
    let model = model.replace("(R)", "").replace("(TM)", "");
    let (c, t) = (sysctl_number("hw.physicalcpu").unwrap_or(0), sysctl_number("hw.logicalcpu").unwrap_or(0));
    let mut e = Device::new(&model);
    e.add("Model", model.as_str());
    e.add("Cores / threads", format!("{c} / {t}"));
    let kinds = core_kinds();
    if kinds.len() > 1 {
        let top = top_frequencies();
        for k in &kinds {
            let ghz = top.iter().find(|(l, _)| k.name.starts_with(l.as_str())).map(|(_, m)| trf(", up to {} GHz", &[&decimal(*m as f64 / 1000.0, 2)]));
            e.add(&core_label(&k.name), format!("{}{}", k.cores, ghz.unwrap_or_default()));
        }
    }
    e.add_opt("Base frequency", sysctl_number("hw.cpufrequency").filter(|f| *f > 0).map(|f| format!("{} GHz", decimal(f as f64 / 1e9, 2))));
    if kinds.len() > 1 && kinds.iter().any(|k| k.l2.is_some()) {
        let l2: Vec<String> = kinds.iter().filter_map(|k| Some(format!("{}: {}", core_label(&k.name), gib(k.l2?)))).collect();
        e.add("L2 cache", l2.join(", "));
    } else {
        e.add_opt("L2 cache", sysctl_number("hw.l2cachesize").filter(|s| *s > 0).map(gib));
    }
    e.add_opt("L3 cache", sysctl_number("hw.l3cachesize").filter(|s| *s > 0).map(gib));
    e.add("Instruction sets", instruction_sets().join(", "));
    let summary = trf("{} ({} cores / {} threads)", &[&model, &c, &t]);
    Section { name: tr("Processor").into(), summary, devices: vec![e] }
}

/// The highest clock speed of each kind of core, by its first letter (P, E or S).
fn top_frequencies() -> Vec<(String, u32)> {
    #[cfg(target_arch = "aarch64")]
    if let Ok(soc) = macmon::SocInfo::new() {
        return soc.cpu_tiers.iter().filter_map(|t| Some((t.label.clone(), *t.freqs.iter().max()?))).filter(|(_, f)| *f > 0).collect();
    }
    vec![]
}

fn instruction_sets() -> Vec<&'static str> {
    [("NEON", "hw.optional.neon"), ("AES", "hw.optional.arm.FEAT_AES"), ("SHA-256", "hw.optional.arm.FEAT_SHA256"), ("SHA-512", "hw.optional.arm.FEAT_SHA512"),
        ("DotProd", "hw.optional.arm.FEAT_DotProd"), ("FP16", "hw.optional.arm.FEAT_FP16"), ("BF16", "hw.optional.arm.FEAT_BF16"),
        ("I8MM", "hw.optional.arm.FEAT_I8MM"), ("SME", "hw.optional.arm.FEAT_SME"),
        ("SSE4.2", "hw.optional.sse4_2"), ("AVX", "hw.optional.avx1_0"), ("AVX2", "hw.optional.avx2_0"), ("AVX-512", "hw.optional.avx512f"),
        ("AES", "hw.optional.aes"), ("FMA3", "hw.optional.fma")]
        .into_iter().filter(|(_, k)| sysctl_number(k) == Some(1)).map(|(n, _)| n).collect()
}

// ───────────────────────── Machine and memory ─────────────────────────

/// "MacBook Air (13-inch, M1, 2020)" when macOS knows it, otherwise "MacBook Air".
fn machine_name(r: &Value) -> Option<String> {
    #[cfg(target_arch = "aarch64")]
    if let Some(n) = macmon::SocInfo::new().ok().map(|s| s.mac_name).filter(|n| !n.is_empty()) { return Some(n); }
    text(r, "machine_name").or(sysctl_text("hw.model"))
}

fn machine() -> Section {
    let r = report("SPHardwareDataType").first().unwrap_or(&Value::Null);
    let name = machine_name(r).unwrap_or("Mac".into());
    let mut e = Device::new("Machine");
    e.add("Manufacturer", "Apple");
    e.add("Model", name.as_str());
    e.add_opt("Model identifier", sysctl_text("hw.model"));
    e.add_opt("Part number", text(r, "model_number"));
    e.add_opt("Firmware version", text(r, "boot_rom_version"));
    e.private("Serial number", text(r, "serial_number"));
    e.private("Hardware UUID", text(r, "platform_UUID"));
    Section { name: tr("Machine").into(), summary: name, devices: vec![e] }
}

fn memory() -> Section {
    let total = sysctl_number("hw.memsize").unwrap_or(0);
    let mut e = Device::new("Memory");
    e.add("Installed", gib_whole(total));
    let r = report("SPMemoryDataType");
    let mut devices = vec![];
    let mut kind = String::new();
    // Macs with memory slots list them; the others describe the built-in memory as a whole.
    for slot in r.iter().flat_map(|b| list(b, "_items")) {
        let size = text(slot, "dimm_size").filter(|s| !s.eq_ignore_ascii_case("empty"));
        let place = text(slot, "_name").unwrap_or_default();
        let Some(size) = size else { e.add(&place, tr("Empty")); continue };
        let mut d = Device::new(format!("{place}: {}", size.replace(" GB", " GiB")));
        d.add("Size", size.replace(" GB", " GiB"));
        d.add_opt("Type", text(slot, "dimm_type"));
        d.add_opt("Running at", text(slot, "dimm_speed"));
        d.add_opt("Manufacturer", text(slot, "dimm_manufacturer"));
        d.add_opt("Part number", text(slot, "dimm_part_number"));
        d.private("Serial number", text(slot, "dimm_serial_number"));
        kind = text(slot, "dimm_type").unwrap_or(kind);
        devices.push(d);
    }
    if devices.is_empty() && let Some(m) = r.first() {
        kind = text(m, "dimm_type").unwrap_or_default();
        e.add("Type", kind.as_str());
        e.add_opt("Manufacturer", text(m, "dimm_manufacturer"));
    }
    if apple_silicon() { e.add("Shared memory", tr("The processor and the graphics share all of it, and it cannot be upgraded")); }
    devices.insert(0, e);
    Section { name: tr("Memory").into(), summary: format!("{} {kind}", gib_whole(total)).trim().into(), devices }
}

// ───────────────────────── Graphics and displays ─────────────────────────

/// system_profiler gives some values as codes: "spdisplays_metal4" → "Metal 4".
/// Families of features ("spdisplays_metalfeaturesetfamily11") are not versions.
fn metal(code: &str) -> Option<String> {
    let n: u32 = code.split("metal").nth(1)?.parse().ok()?;
    Some(format!("Metal {n}"))
}

fn graphics() -> Section {
    let mut devices = vec![];
    let mut summary = vec![];
    for r in report("SPDisplaysDataType") {
        let Some(name) = text(r, "sppci_model").or(text(r, "_name")) else { continue };
        let mut e = Device::new(&name);
        let cores = text(r, "sppci_cores");
        e.add_opt("Graphics cores", cores.clone());
        let own = text(r, "spdisplays_vram").or(text(r, "_spdisplays_vram"));
        match own.or(text(r, "spdisplays_vram_shared")) {
            Some(m) => e.add("Graphics memory", m),
            None if apple_silicon() => e.add("Graphics memory", tr("Shared with the processor")),
            None => {}
        }
        e.add_opt("Metal", ["spdisplays_mtlgpufamilysupport", "spdisplays_metal"].iter().find_map(|k| metal(&text(r, k)?)));
        e.add_opt("Connected to", text(r, "sppci_bus").filter(|b| !b.starts_with("spdisplays")));
        e.add_opt("Device ID", text(r, "spdisplays_device-id"));
        summary.push(match cores { Some(c) => trf("{} ({} cores)", &[&name, &c]), None => name });
        devices.push(e);
    }
    Section { name: tr("Graphics").into(), summary: summary.join(", "), devices }
}

fn displays() -> Section {
    let mut devices = vec![];
    for d in report("SPDisplaysDataType").iter().flat_map(|g| list(g, "spdisplays_ndrvs")) {
        let internal = text(d, "spdisplays_connection_type").is_some_and(|c| c.ends_with("internal"));
        let name = text(d, "_name").filter(|n| !n.starts_with("spdisplays")).unwrap_or(tr("Display").into());
        let mut e = Device::new(if internal { tr("Built-in display").to_string() } else { name });
        if internal { e.add("Connection", tr("Built-in")); }
        e.add_opt("Panel resolution", text(d, "_spdisplays_pixels").map(|p| p.replace(" x ", " × ")));
        e.add_opt("Resolution now", text(d, "_spdisplays_resolution").map(|p| p.replace(" x ", " × ").replace(".00Hz", " Hz")));
        e.add_opt("Year of manufacture", text(d, "_spdisplays_display-year").filter(|y| y != "0"));
        if yes(d, "spdisplays_main") { e.add("Main display", tr("Yes")); }
        e.private("Serial number", text(d, "_spdisplays_display-serial-number").filter(|s| s != "0"));
        devices.push(e);
    }
    let summary = devices.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join(", ");
    Section { name: tr("Displays").into(), summary, devices }
}

// ───────────────────────── Storage ─────────────────────────

#[derive(Debug, PartialEq)]
struct Disk {
    /// "disk0", as macOS calls it.
    id: String,
    model: String,
    size: u64,
    bus: String,
    internal: bool,
    solid_state: Option<bool>,
}

impl Disk {
    /// None for disk images and other disks that are not hardware.
    fn read(driver: &iokit::Entry) -> Option<Self> {
        let protocol = driver.above("Protocol Characteristics");
        let about = driver.above("Device Characteristics");
        let bus = text(&protocol, "Physical Interconnect").unwrap_or_default();
        let model = [text(&about, "Vendor Name"), text(&about, "Product Name")].into_iter().flatten().collect::<Vec<_>>().join(" ");
        if model.contains("Disk Image") || bus == "Virtual Interface" && !virtual_machine() { return None; }
        Some(Self {
            id: driver.below("BSD Name").as_str()?.to_string(),
            model,
            size: driver.below("Size").as_u64().filter(|s| *s > 0)?,
            internal: text(&protocol, "Physical Interconnect Location").as_deref() == Some("Internal"),
            solid_state: text(&about, "Medium Type").map(|m| m == "Solid State"),
            bus,
        })
    }

    fn kind(&self) -> &'static str {
        match (self.bus.as_str(), self.solid_state) {
            ("USB", _) => "USB storage",
            ("Secure Digital", _) => "Memory card",
            (_, Some(true)) | ("Apple Fabric" | "PCI-Express", _) => "SSD",
            (_, Some(false)) => "Hard disk",
            _ => "Disk",
        }
    }

    /// "disk0: Apple 500 GB SSD"
    fn name(&self) -> String {
        let maker = disk_maker(&self.model).or(self.model.to_uppercase().starts_with("APPLE").then(|| "Apple".into())).unwrap_or_default();
        let label = [maker, gb(self.size), tr(self.kind()).to_string()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
        format!("{}: {label}", self.id)
    }
}

/// macOS' own verdict on each disk ("Verified" or "Failing"), with its other details.
fn disk_report(id: &str) -> Option<&'static Value> {
    ["SPNVMeDataType", "SPSerialATADataType"].iter().flat_map(|k| report(k)).flat_map(|c| list(c, "_items"))
        .find(|d| text(d, "bsd_name").as_deref() == Some(id))
}

fn failing(r: &Value) -> Option<bool> {
    match text(r, "smart_status")?.to_lowercase().as_str() {
        "verified" => Some(false),
        "failing" | "failed" => Some(true),
        _ => None,
    }
}

fn storage() -> Section {
    let mut disks: Vec<Disk> = iokit::all("IOBlockStorageDriver").iter().filter_map(Disk::read).collect();
    disks.sort_by(|a, b| a.id.len().cmp(&b.id.len()).then(a.id.cmp(&b.id)));
    let volumes = report("SPStorageDataType");
    let mut devices = vec![];
    let mut summary = vec![];
    for d in &disks {
        let mut e = Device::new(d.name());
        e.add("Model", d.model.as_str());
        e.add("Type", tr(d.kind()));
        e.add("Size", format!("{} ({})", gb(d.size), gib(d.size)));
        let place = if d.internal { tr("built in") } else { tr("external") };
        e.add("Connected to", if d.bus.is_empty() { place.to_string() } else { format!("{} ({place})", d.bus) });
        if let Some(r) = disk_report(&d.id) {
            e.add_opt("Firmware", text(r, "device_revision"));
            e.private("Serial number", text(r, "device_serial"));
            e.add_opt("Health", failing(r).map(|f| tr(if f { "Failing. Copy your files to another disk now." } else { "macOS reports no problems" }).to_string()));
        }
        for v in volumes {
            let mount = text(v, "mount_point").unwrap_or_default();
            // macOS keeps helper volumes of its own under /System.
            if mount.is_empty() || mount.starts_with("/System/") || !on_disk(v, d, &disks) { continue; }
            let (Some(free), Some(size)) = (v["free_space_in_bytes"].as_u64(), v["size_in_bytes"].as_u64()) else { continue };
            let system = text(v, "file_system").map(|f| format!("{f}, ")).unwrap_or_default();
            e.add(&text(v, "_name").unwrap_or(mount), format!("{system}{}", trf("{} free of {}", &[&gib(free), &gib(size)])));
        }
        summary.push(format!("{} {}", gb(d.size), tr(d.kind())));
        devices.push(e);
    }
    Section { name: tr("Storage").into(), summary: summary.join(" + "), devices }
}

/// Which disk a volume is on. APFS volumes are on a disk of their own ("disk3s1"), so they are matched by model.
fn on_disk(volume: &Value, d: &Disk, all: &[Disk]) -> bool {
    let id = text(volume, "bsd_name").unwrap_or_default();
    let whole = |s: &str| id == s || id.strip_prefix(s).is_some_and(|r| r.starts_with('s'));
    if all.iter().any(|d| whole(&d.id)) { return whole(&d.id); }
    if text(&volume["physical_drive"], "protocol").as_deref() == Some("Disk Image") { return false; }
    let model = text(&volume["physical_drive"], "device_name").unwrap_or_default();
    let same = |d: &Disk| !model.is_empty() && d.model.contains(&model);
    if all.iter().any(same) { all.iter().find(|d| same(d)) == Some(d) } else { all.len() == 1 }
}

// ───────────────────────── Network, Bluetooth, audio, battery, USB, PCI ─────────────────────────

/// (name, interface): ("Wi-Fi", "en0").
fn parse_ports(out: &str) -> Vec<(String, String)> {
    let mut name = None;
    let mut ports = vec![];
    for l in out.lines() {
        if let Some(n) = l.strip_prefix("Hardware Port: ") { name = Some(n.trim().to_string()); }
        if let Some(d) = l.strip_prefix("Device: ") && let Some(n) = name.take() { ports.push((n, d.trim().to_string())); }
    }
    ports
}

fn ports() -> &'static [(String, String)] {
    static PORTS: OnceLock<Vec<(String, String)>> = OnceLock::new();
    PORTS.get_or_init(|| run("/usr/sbin/networksetup", &["-listallhardwareports"]).map(|o| parse_ports(&o)).unwrap_or_default())
}

#[derive(Default, Debug, PartialEq)]
struct Link { up: bool, mac: Option<String>, ipv4: Vec<String>, ipv6: Vec<String>, speed: Option<String> }

/// What ifconfig says about each interface.
fn parse_links(out: &str) -> HashMap<String, Link> {
    let mut links: HashMap<String, Link> = HashMap::new();
    let mut now = String::new();
    for l in out.lines() {
        if !l.starts_with(char::is_whitespace) {
            now = l.split(':').next().unwrap_or_default().into();
            continue;
        }
        let link = links.entry(now.clone()).or_default();
        let mut words = l.split_whitespace();
        let (key, value) = (words.next().unwrap_or_default(), words.next().unwrap_or_default().to_string());
        match key {
            "ether" => link.mac = Some(value),
            "inet" => link.ipv4.push(value),
            "inet6" if !value.starts_with("fe80") => link.ipv6.push(value),
            "status:" => link.up = value == "active",
            // "media: autoselect (1000baseT <full-duplex>)"
            "media:" => link.speed = l.split_once('(').and_then(|(_, m)| speed(m)),
            _ => {}
        }
    }
    links
}

/// "1000baseT" → "1 Gbit/s", "10Gbase-T" → "10 Gbit/s"
fn speed(media: &str) -> Option<String> {
    let (n, _) = media.to_lowercase().split_once("base").map(|(n, r)| (n.to_string(), r.to_string()))?;
    let mbit = match n.strip_suffix('g') { Some(g) => g.parse::<f64>().ok()? * 1000.0, None => n.parse().ok()? };
    Some(if mbit >= 1000.0 { format!("{} Gbit/s", (mbit / 1000.0).to_string().replace('.', dec())) } else { format!("{mbit} Mbit/s") })
}

/// (standard, speed right now, channel) of the Wi-Fi connection.
fn wifi() -> Option<(Option<&'static str>, String, Option<isize>)> {
    use objc2_core_wlan::CWWiFiClient;
    // SAFETY: plain property reads on Apple's shared client; none of them needs a permission.
    unsafe {
        let w = CWWiFiClient::sharedWiFiClient().interface()?;
        let rate = w.transmitRate();
        if rate <= 0.0 { return None; }
        let standard = match w.activePHYMode().0 { 1 => Some("802.11a"), 2 => Some("802.11b"), 3 => Some("802.11g"),
            4 => Some("Wi-Fi 4 (802.11n)"), 5 => Some("Wi-Fi 5 (802.11ac)"), 6 => Some("Wi-Fi 6 (802.11ax)"), 7 => Some("Wi-Fi 7 (802.11be)"), _ => None };
        Some((standard, format!("{rate:.0} Mbit/s"), w.wlanChannel().map(|c| c.channelNumber())))
    }
}

fn network() -> Section {
    let links = run("/sbin/ifconfig", &["-a"]).map(|o| parse_links(&o)).unwrap_or_default();
    let mut devices = vec![];
    let mut summary = vec![];
    for (name, id) in ports() {
        let Some(link) = links.get(id) else { continue };
        // Thunderbolt ports and unused adapters count as network ports too, and would only be noise.
        if !link.up && (name.starts_with("Thunderbolt") || name.starts_with("Ethernet Adapter")) { continue; }
        let wireless = name == "Wi-Fi";
        let mut e = Device::new(name);
        let kind = tr(if wireless { "Wireless (Wi-Fi)" } else { "Wired" });
        e.add("Type", kind);
        e.add("Interface", id.as_str());
        e.add("Status", tr(if link.up { "Connected" } else { "Not connected" }));
        let mut now = link.speed.clone().filter(|_| link.up && !wireless);
        if wireless && link.up && let Some((standard, rate, channel)) = wifi() {
            e.add_opt("Standard", standard.map(String::from));
            e.add_opt("Channel", channel.map(|c| c.to_string()));
            now = Some(rate);
        }
        e.add_opt("Speed", now.clone());
        for ip in &link.ipv4 { e.private("IPv4", Some(ip.clone())); }
        for ip in &link.ipv6 { e.private("IPv6", Some(ip.clone())); }
        e.private("MAC address", link.mac.clone());
        if link.up { summary.push(format!("{kind}{}", now.map(|s| format!(" {s}")).unwrap_or_default())); }
        devices.push(e);
    }
    let summary = if summary.is_empty() { tr("Not connected").into() } else { summary.join(", ") };
    Section { name: tr("Network").into(), summary, devices }
}

fn bluetooth() -> Section {
    let mut devices = vec![];
    let mut on = false;
    for r in report("SPBluetoothDataType") {
        let c = &r["controller_properties"];
        on |= yes(c, "controller_state");
        let mut e = Device::new("Bluetooth");
        e.add_opt("Chip", text(c, "controller_chipset"));
        e.add_opt("Firmware", text(c, "controller_firmwareVersion"));
        e.private("Address", text(c, "controller_address"));
        if !e.fields.is_empty() { devices.push(e); }
        for (name, d) in list(r, "device_connected").iter().filter_map(Value::as_object).flatten() {
            let mut e = Device::new(name);
            e.add_opt("Type", text(d, "device_minorType"));
            for (key, label) in [("device_batteryLevelMain", "Battery"), ("device_batteryLevelLeft", "Battery, left"),
                ("device_batteryLevelRight", "Battery, right"), ("device_batteryLevelCase", "Battery, case")] {
                e.add_opt(tr(label), text(d, key).map(|b| b.replace('%', " %")));
            }
            e.add_opt("Firmware", text(d, "device_firmwareVersion"));
            e.private("Address", text(d, "device_address"));
            devices.push(e);
        }
    }
    let connected = devices.iter().filter(|e| e.name != "Bluetooth").count();
    let summary = if on { trf("On, {} connected", &[&connected]) } else { tr("Off").into() };
    Section { name: "Bluetooth".into(), summary, devices }
}

fn audio() -> Section {
    let mut devices = vec![];
    for r in report("SPAudioDataType").iter().flat_map(|r| list(r, "_items")) {
        let mut e = Device::new(text(r, "_name").unwrap_or_default());
        e.add_opt("Manufacturer", text(r, "coreaudio_device_manufacturer"));
        let sound = [("coreaudio_device_output", "Sound out"), ("coreaudio_device_input", "Microphone")];
        e.add("Type", sound.iter().filter(|(k, _)| !r[*k].is_null()).map(|(_, l)| tr(l)).collect::<Vec<_>>().join(", "));
        e.add_opt("Sample rate", r["coreaudio_device_srate"].as_f64().map(|h| format!("{} kHz", (h / 1000.0).to_string().replace('.', dec()))));
        devices.push(e);
    }
    let summary = devices.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join(", ");
    Section { name: tr("Audio").into(), summary, devices }
}

/// What macOS calls the battery's condition and how much of its capacity is left ("98%").
fn battery_report() -> &'static Value {
    report("SPPowerDataType").iter().map(|r| &r["sppower_battery_health_info"]).find(|h| h.is_object()).unwrap_or(&Value::Null)
}

fn worn_battery() -> bool {
    text(battery_report(), "sppower_battery_health").is_some_and(|h| ["fair", "poor", "check battery", "service recommended"].contains(&h.to_lowercase().as_str()))
}

fn battery() -> Section {
    let mut devices = vec![];
    let mut summary = String::new();
    for b in iokit::all("AppleSmartBattery") {
        if b.get("BatteryInstalled") != Value::Bool(true) { continue; }
        let n = |k: &str| b.get(k).as_f64().filter(|v| *v > 0.0);
        let on = |k: &str| b.get(k) == Value::Bool(true);
        let mut e = Device::new("Battery");
        // Percent on newer Macs, mAh with a separate maximum on older ones.
        if let (Some(now), Some(max)) = (n("CurrentCapacity"), n("MaxCapacity")) {
            summary = format!("{:.0} %", now / max * 100.0);
            e.add("Charge level", summary.as_str());
        }
        e.add("Status", tr(if on("FullyCharged") { "Fully charged" } else if on("IsCharging") { "Charging" } else if on("ExternalConnected") { "Not charging" } else { "Discharging" }));
        let now = n("NominalChargeCapacity").or(n("AppleRawMaxCapacity")).or(n("MaxCapacity").filter(|m| *m > 100.0));
        let new = n("DesignCapacity");
        if let (Some(now), Some(new)) = (now, new) { e.add("Capacity now / new", format!("{now:.0} / {new:.0} mAh")); }
        // Apple's own figure when there is one, so that it matches System Settings.
        let health = text(battery_report(), "sppower_battery_health_maximum_capacity").map(|h| h.trim_end_matches(['%', ' ']).to_string())
            .or(now.zip(new).map(|(now, new)| format!("{:.0}", (now / new * 100.0).min(100.0))));
        if let Some(h) = health {
            e.add("Battery health", format!("{h} %"));
            summary = [summary, trf("{} % of original capacity", &[&h])].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
        }
        if worn_battery() { e.add("Condition", tr("Service recommended")); }
        if let Some(c) = n("CycleCount") {
            e.add("Charge cycles", match n("DesignCycleCount9C") { Some(max) => trf("{} of {} the battery is made for", &[&c, &max]), None => c.to_string() });
        }
        e.add_opt("Power adapter", b.get("AdapterDetails")["Watts"].as_u64().filter(|w| *w > 0).map(|w| format!("{w} W")));
        e.private("Serial number", [b.get("Serial"), b.get("BatterySerialNumber")].iter().find_map(|s| s.as_str().map(String::from)));
        devices.push(e);
    }
    Section { name: tr("Battery").into(), summary, devices }
}

fn usb() -> Section {
    let mut devices = vec![];
    for d in iokit::all("IOUSBHostDevice") {
        let id = |k: &str| d.get(k).as_u64().and_then(|v| u16::try_from(v).ok());
        let (Some(v), Some(p)) = (id("idVendor"), id("idProduct")) else { continue };
        let own = |k: &str| d.get(k).as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let listed = usb_ids::Device::from_vid_pid(v, p).map(|d| d.name().to_string());
        let name = own("USB Product Name").or(own("kUSBProductString")).or(listed).unwrap_or(tr("USB device").into());
        let mut e = Device::new(&name);
        e.add_opt("Manufacturer", usb_ids::Vendor::from_id(v).map(|x| x.name().to_string()).or(own("USB Vendor Name")).or(own("kUSBVendorString")));
        e.add_opt("Speed", d.get("Device Speed").as_u64().and_then(usb_speed));
        e.add("Device ID", format!("{v:04x}:{p:04x}"));
        e.private("Serial number", own("USB Serial Number").or(own("kUSBSerialNumberString")));
        devices.push(e);
    }
    Section { name: tr("USB devices").into(), summary: trf("{} devices", &[&devices.len()]), devices }
}

/// The numbers macOS uses for a USB device's speed.
fn usb_speed(code: u64) -> Option<String> {
    Some(match code {
        0 => format!("{} Mbit/s", decimal(1.5, 1)),
        1 => "12 Mbit/s".into(),
        2 => "480 Mbit/s".into(),
        3 => "5 Gbit/s".into(),
        4 => "10 Gbit/s".into(),
        5 => "20 Gbit/s".into(),
        _ => return None,
    })
}

fn pci() -> Section {
    let mut devices = vec![];
    for r in report("SPPCIDataType") {
        let mut e = Device::new(text(r, "_name").unwrap_or(tr("Unknown device").into()));
        e.add_opt("Slot", text(r, "sppci_slot_name"));
        e.add_opt("PCIe link", text(r, "sppci_link-speed").zip(text(r, "sppci_link-width")).map(|(s, w)| format!("{s} {w}")));
        e.add_opt("Device ID", text(r, "sppci_vendor-id").zip(text(r, "sppci_device-id")).map(|(v, d)| format!("{v}:{d}").replace("0x", "")));
        devices.push(e);
    }
    Section { name: tr("PCI devices").into(), summary: trf("{} devices", &[&devices.len()]), devices }
}

// ───────────────────────── Hints ─────────────────────────

pub fn hints() -> Vec<Hint> {
    let mut out = vec![];
    let disks = ["SPNVMeDataType", "SPSerialATADataType"].iter().flat_map(|k| report(k)).flat_map(|c| list(c, "_items"));
    for d in disks.filter(|d| failing(d) == Some(true)) {
        out.push(Hint { text: trf("{} is failing. Copy your files to another disk now, and replace it.", &[&text(d, "_name").unwrap_or(tr("Disk").into())]), command: None });
    }
    if worn_battery() {
        out.push(Hint { text: tr("macOS recommends service for the battery. It holds clearly less charge than when it was new, or does not work normally.").into(), command: None });
    }
    // 1 is normal, 2 a warning and 4 critical.
    if sysctl_number("kern.memorystatus_vm_pressure_level") == Some(4) {
        out.push(Hint { text: tr("The Mac is almost out of memory, which makes it slow. Close programs you do not need; the Usage page shows the most active ones.").into(), command: None });
    }
    out
}

// ───────────────────────── Live values ─────────────────────────

/// Graphics chips as macOS' own counters see them: (name, counters).
fn gpus() -> Vec<(String, Value, Option<u64>)> {
    iokit::all("IOAccelerator").iter().filter_map(|g| {
        let stats = g.get("PerformanceStatistics");
        if !stats.is_object() { return None; }
        // Without a name of its own, the nearest one above can be that of the whole Mac.
        let name = g.above("model").as_str().map(String::from).filter(|m| sysctl_text("hw.model").as_ref() != Some(m))
            .or_else(|| text(report("SPDisplaysDataType").first()?, "_name")).unwrap_or(tr("Built-in").into());
        let total = if apple_silicon() { sysctl_number("hw.memsize") } else { g.above("VRAM,totalMB").as_u64().map(|m| m << 20) };
        Some((format!("{}: {name}", tr("Graphics")), stats, total))
    }).collect()
}

/// Memory in bytes the way Activity Monitor counts it: (used, cached files).
fn memory_use() -> Option<(u64, u64)> {
    // SAFETY: the count matches the struct, and the kernel only writes that much.
    #[allow(deprecated)]
    let (v, page) = unsafe {
        let mut v: libc::vm_statistics64 = std::mem::zeroed();
        let mut count = (std::mem::size_of::<libc::vm_statistics64>() / std::mem::size_of::<libc::integer_t>()) as u32;
        // The port is the same one each time, but each call adds a reference to it, so it is asked for once.
        static HOST: OnceLock<libc::mach_port_t> = OnceLock::new();
        let host = *HOST.get_or_init(|| libc::mach_host_self());
        if libc::host_statistics64(host, libc::HOST_VM_INFO64, (&raw mut v).cast(), &mut count) != 0 { return None; }
        (v, libc::sysconf(libc::_SC_PAGESIZE) as u64)
    };
    let (internal, purgeable) = (v.internal_page_count as u64, v.purgeable_count as u64);
    let used = internal.saturating_sub(purgeable) + v.wire_count as u64 + v.compressor_page_count as u64;
    Some((used * page, (v.external_page_count as u64 + purgeable) * page))
}

#[derive(Default)]
pub struct Sensors {
    sys: Option<System>,
    chip: Chip,
}

fn reading(group: &str, name: impl Into<String>, value: f64, unit: &'static str) -> Reading {
    Reading { group: group.into(), name: name.into(), value, unit, limit: None }
}

impl Sensors {
    pub fn read(&mut self) -> Vec<Reading> {
        if self.sys.is_none() { self.sys = System::new().ok(); }
        let mut out = vec![];
        if let Some(sys) = self.sys.as_mut() {
            sys.refresh_cpu_usage();
            out.push(reading(tr("Load"), tr("Processor"), sys.global_cpu_usage() as f64, "%"));
        }
        if let (Some((used, _)), Some(total)) = (memory_use(), sysctl_number("hw.memsize")) {
            out.push(reading(tr("Load"), tr("Memory"), used as f64 / total as f64 * 100.0, "%"));
            out.push(reading(tr("Load"), tr("Memory in use"), used as f64 / (1u64 << 30) as f64, "GiB"));
        }
        let gpus = gpus();
        out.extend(self.chip.read(gpus.first().map(|g| g.0.as_str())));
        for (g, stats, _) in &gpus {
            let n = |keys: &[&str]| keys.iter().find_map(|k| stats[*k].as_f64());
            if let Some(v) = n(&["Device Utilization %", "GPU Activity(%)"]) { out.push(reading(g, tr("Load"), v, "%")); }
            if let Some(v) = n(&["In use system memory", "vramUsedBytes", "inUseVidMemoryBytes"]) {
                out.push(reading(g, tr("Graphics memory in use"), v / (1u64 << 30) as f64, "GiB"));
            }
            if let Some(v) = n(&["Temperature(C)"]).filter(|v| *v > 0.0) { out.push(reading(g, tr("Temperature"), v, "°C")); }
            if let Some(v) = n(&["Total Power(W)"]).filter(|v| *v > 0.0) { out.push(reading(g, tr("Power"), v, "W")); }
        }
        for b in iokit::all("AppleSmartBattery") {
            // Hundredths of a degree.
            if let Some(t) = b.get("Temperature").as_f64().map(|t| t / 100.0).filter(|t| (1.0..100.0).contains(t)) {
                out.push(Reading { limit: Some(60.0), ..reading(tr("Battery"), tr("Temperature"), t, "°C") });
            }
        }
        for (i, c) in self.sys.iter().flat_map(|s| s.cpus()).enumerate() {
            out.push(reading(tr(THREAD_LOAD), trf("Thread {}", &[&i]), c.usage() as f64, "%"));
        }
        out.extend(self.chip.clocks());
        // The chip and the graphics driver both tell about the graphics; each group is listed once.
        let mut groups: Vec<String> = vec![];
        for r in &out { if !groups.contains(&r.group) { groups.push(r.group.clone()); } }
        out.sort_by_key(|r| groups.iter().position(|g| *g == r.group));
        out
    }
}

/// Apple's own processors, through macmon.
#[cfg(target_arch = "aarch64")]
#[derive(Default)]
struct Chip { sampler: Option<macmon::Sampler>, tried: bool, last: Option<macmon::Metrics> }

#[cfg(target_arch = "aarch64")]
impl Chip {
    /// None in a virtual machine, which has no sensors, and when macOS refuses.
    fn sample(&mut self) -> Option<macmon::Metrics> {
        if !self.tried {
            self.tried = true;
            if !virtual_machine() { self.sampler = guarded(macmon::Sampler::new); }
        }
        let mut sampler = self.sampler.take()?;
        // One failed reading is skipped. After a panic the sampler is gone, and the rest of the window lives on.
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sampler.get_metrics_now().ok())) {
            Ok(m) => { self.sampler = Some(sampler); m }
            Err(_) => None,
        }
    }

    fn read(&mut self, gpu: Option<&str>) -> Vec<Reading> {
        self.last = self.sample();
        let Some(m) = &self.last else { return vec![] };
        let cpu = tr("Processor");
        let gpu = gpu.unwrap_or(tr("Graphics"));
        let mut out = vec![];
        let mut add = |group: &str, name: String, v: f32, unit| if v.is_finite() { out.push(reading(group, name, v as f64, unit)) };
        if let Some(t) = m.temp.cpu_temp_avg { add(cpu, tr("Temperature").into(), t, "°C"); }
        // The processor is never at 0 W while this runs: that is macOS keeping the counters to itself.
        let powered = m.cpu_power > 0.0;
        if powered { add(cpu, tr("Power").into(), m.cpu_power, "W"); }
        for t in &m.cpu_tiers {
            if t.freq_mhz > 0 { add(cpu, trf("Clock speed, {}", &[&core_label(kind_name(&t.label))]), t.freq_mhz as f32, "MHz"); }
        }
        if let Some(t) = m.temp.gpu_temp_avg { add(gpu, tr("Temperature").into(), t, "°C"); }
        if powered { add(gpu, tr("Power").into(), m.gpu_power, "W"); }
        if m.gpu_freq_mhz > 0 { add(gpu, tr("Clock speed").into(), m.gpu_freq_mhz as f32, "MHz"); }
        let other = tr("Power use");
        if m.sys_power > 0.0 { add(other, tr("The whole Mac").into(), m.sys_power, "W"); }
        if powered { add(other, tr("Neural Engine").into(), m.ane_power, "W"); }
        if m.ram_power > 0.0 { add(other, tr("Memory").into(), m.ram_power, "W"); }
        for (i, f) in m.fans.iter().enumerate() { add(tr("Fans"), trf("Fan {}", &[&(i + 1)]), f.rpm as f32, "RPM"); }
        out
    }

    fn clocks(&self) -> Vec<Reading> {
        self.last.iter().flat_map(|m| &m.cpu_tiers).flat_map(|t| t.cores.iter().enumerate().map(move |(i, c)| {
            reading(tr(THREAD_FREQ), format!("{} {}", t.label.trim_matches('_'), i + 1), c.freq_mhz as f64, "MHz")
        })).filter(|r| r.value > 0.0).collect()
    }
}

#[cfg(target_arch = "aarch64")]
fn kind_name(label: &str) -> &str {
    match label { "P" => "Performance", "E" => "Efficiency", "S" => "Super", l => l }
}

#[cfg(target_arch = "aarch64")]
fn guarded<T, E>(f: impl FnOnce() -> Result<T, E> + std::panic::UnwindSafe) -> Option<T> {
    std::panic::catch_unwind(f).ok()?.ok()
}

/// Intel processors, through the System Management Controller.
#[cfg(target_arch = "x86_64")]
#[derive(Default)]
struct Chip { smc: Option<super::smc::Smc>, tried: bool }

#[cfg(target_arch = "x86_64")]
impl Chip {
    fn read(&mut self, gpu: Option<&str>) -> Vec<Reading> {
        if !self.tried {
            self.tried = true;
            self.smc = super::smc::Smc::open();
        }
        let Some(smc) = &self.smc else { return vec![] };
        let first = |keys: &[&str], low: f64, high: f64| keys.iter().find_map(|k| smc.read(k).filter(|v| *v > low && *v < high));
        let cpu = tr("Processor");
        let gpu = gpu.unwrap_or(tr("Graphics"));
        let mut out = vec![];
        // Which keys exist differs between models, so the most exact one comes first.
        if let Some(t) = first(&["TC0D", "TC0E", "TC0F", "TCXC", "TC0C", "TC0P"], 5.0, 125.0) { out.push(reading(cpu, tr("Temperature"), t, "°C")); }
        if let Some(w) = first(&["PCPT", "PCPC", "PC0C"], 0.0, 500.0) { out.push(reading(cpu, tr("Power"), w, "W")); }
        if let Some(t) = first(&["TG0D", "TGDD", "TCGC", "TG0P"], 5.0, 125.0) { out.push(reading(gpu, tr("Temperature"), t, "°C")); }
        if let Some(w) = first(&["PSTR"], 0.0, 2000.0) { out.push(reading(tr("Power use"), tr("The whole Mac"), w, "W")); }
        for i in 0..smc.read("FNum").unwrap_or(0.0).min(9.0) as u32 {
            if let Some(v) = smc.read(&format!("F{i}Ac")).filter(|v| (0.0..20000.0).contains(v)) { out.push(reading(tr("Fans"), trf("Fan {}", &[&(i + 1)]), v, "RPM")); }
        }
        out
    }

    /// The real clock speed needs administrator rights on Intel, so it is left out.
    fn clocks(&self) -> Vec<Reading> {
        vec![]
    }
}

pub struct Usage {
    sys: Option<System>,
    nets: Option<Networks>,
    disks: Option<Disks>,
    last: Option<std::time::Instant>,
    /// Bytes read and written so far, per disk.
    counted: HashMap<String, (u64, u64)>,
}

impl Default for Usage {
    fn default() -> Self {
        Self { sys: System::new().ok(), nets: Networks::new_with_refreshed_list().ok(), disks: Disks::new_with_refreshed_list().ok(), last: None, counted: HashMap::new() }
    }
}

impl Usage {
    pub fn read(&mut self, processes: bool) -> UsageSnapshot {
        let now = std::time::Instant::now();
        let secs = self.last.map(|t| now.duration_since(t).as_secs_f64()).filter(|s| *s > 0.05).unwrap_or(1.0);
        self.last = Some(now);
        let mut u = UsageSnapshot { mem_total: sysctl_number("hw.memsize").unwrap_or(0), ..Default::default() };
        if let Some((used, cache)) = memory_use() {
            (u.mem_used, u.mem_cache) = (used, cache);
            u.mem_free = u.mem_total.saturating_sub(used + cache);
        }
        if let Some(sys) = self.sys.as_mut() {
            sys.refresh_memory();
            (u.swap_total, u.swap_used) = (sys.total_swap(), sys.used_swap());
        }
        let mut counted = HashMap::new();
        for driver in iokit::all("IOBlockStorageDriver") {
            let Some(d) = Disk::read(&driver) else { continue };
            let s = driver.get("Statistics");
            let total = (s["Bytes (Read)"].as_u64().unwrap_or(0), s["Bytes (Write)"].as_u64().unwrap_or(0));
            let old = self.counted.get(&d.id).copied().unwrap_or(total);
            u.disks.push(DiskIo { name: d.name(), read: total.0.saturating_sub(old.0) as f64 / secs, write: total.1.saturating_sub(old.1) as f64 / secs });
            counted.insert(d.id, total);
        }
        u.disks.sort_by(|a, b| a.name.cmp(&b.name));
        self.counted = counted;
        for d in self.disks.iter_mut().flat_map(|d| { d.refresh(true); d.iter() }) {
            let mount = d.mount_point().to_string_lossy();
            let shown = mount == "/" || mount.starts_with("/Volumes/");
            if shown && d.total_space() > 1 << 30 && !u.filesystems.iter().any(|f| f.0 == mount) {
                u.filesystems.push((mount.into_owned(), d.total_space(), d.available_space()));
            }
        }
        for (id, n) in self.nets.iter_mut().flat_map(|n| { n.refresh(true); n.iter() }) {
            let id = id.to_string_lossy();
            let Some((name, _)) = ports().iter().find(|(_, p)| *p == id) else { continue };
            if n.total_received() == 0 { continue; }
            u.nets.push(NetIo { name: format!("{name} ({id})"), down: n.received() as f64 / secs, up: n.transmitted() as f64 / secs });
        }
        u.nets.sort_by(|a, b| a.name.cmp(&b.name));
        u.vram_total = gpus().into_iter().filter_map(|(g, _, total)| Some((g, total?))).collect();
        if processes && let Some(sys) = self.sys.as_mut() {
            sys.refresh_processes(ProcessesToUpdate::All, true);
            u.processes = most_active(sys);
        }
        u
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use serde_json::json;

    #[test]
    fn reports_with_text_around_them() {
        let r = parse_report("2026-01-01 system_profiler: note\n{\"SPX\": [{\"_name\": \"a\"}]}\n\nmore", "SPX");
        assert_eq!(text(&r[0], "_name").as_deref(), Some("a"));
        assert!(parse_report("nothing", "SPX").is_empty());
    }

    #[test]
    fn network_details() {
        assert_eq!(parse_ports("\nHardware Port: Wi-Fi\nDevice: en0\nEthernet Address: aa\n\nHardware Port: USB LAN\nDevice: en7\n"),
            [("Wi-Fi".to_string(), "en0".to_string()), ("USB LAN".into(), "en7".into())]);
        let l = parse_links("en7: flags=8863<UP> mtu 1500\n\tether 00:11:22:33:44:55\n\tinet6 fe80::1%en7 prefixlen 64\n\tinet 10.0.0.2 netmask 0xffffff00\n\tmedia: autoselect (1000baseT <full-duplex>)\n\tstatus: active\nen8: flags=1\n\tmedia: autoselect (none)\n\tstatus: inactive\n");
        assert!(l["en7"].up && l["en7"].ipv4 == ["10.0.0.2"] && l["en7"].ipv6.is_empty());
        assert_eq!(l["en7"].speed.as_deref(), Some("1 Gbit/s"));
        assert_eq!((l["en8"].up, &l["en8"].speed), (false, &None));
        assert_eq!(speed("10Gbase-T <full-duplex>").as_deref(), Some("10 Gbit/s"));
    }

    #[test]
    fn volumes_find_their_disk() {
        let disk = |id: &str, model: &str| Disk { id: id.into(), model: model.into(), size: 1, bus: String::new(), internal: true, solid_state: None };
        let all = [disk("disk0", "APPLE SSD AP0512Q"), disk("disk4", "Samsung T7")];
        let apfs = json!({"bsd_name": "disk3s1s1", "physical_drive": {"device_name": "APPLE SSD AP0512Q"}});
        assert!(on_disk(&apfs, &all[0], &all) && !on_disk(&apfs, &all[1], &all));
        let usb = json!({"bsd_name": "disk4s2", "physical_drive": {"device_name": "T7"}});
        assert!(on_disk(&usb, &all[1], &all) && !on_disk(&usb, &all[0], &all));
        assert_eq!(all[0].name().split(' ').nth(1), Some("Apple"));
    }

    #[test]
    fn metal_versions() {
        assert_eq!(metal("spdisplays_metal4").as_deref(), Some("Metal 4"));
        assert_eq!(metal("spdisplays_metalfeaturesetfamily11"), None);
        assert_eq!(metal("spdisplays_supported"), None);
    }

    #[test]
    fn this_mac_answers() {
        assert!(!report("SPHardwareDataType").is_empty());
        let (used, _) = memory_use().unwrap();
        assert!(used > 1 << 28 && used < sysctl_number("hw.memsize").unwrap());
        assert!(!iokit::all("IOBlockStorageDriver").is_empty());
    }
}
