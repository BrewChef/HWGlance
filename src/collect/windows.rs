//! Reads Windows Management Instrumentation (WMI) and Windows' own counters.
//! Needs no administrator rights. Processor temperature, fans and voltages are not available:
//! Windows only gives them to programs that install their own kernel driver.
use super::common::*;
use super::product_key::{self, Installed};
use super::winperf::{self, Pdh};
use crate::lang::{date, dec, tr, trf};
use crate::model::*;
use pci_ids::FromId as _;
use std::collections::HashMap;
use sysinfo::{Disks, Networks, ProcessesToUpdate, System};
use usb_ids::FromId as _;
use wmi::{Variant, WMIConnection};

type Row = HashMap<String, Variant>;

fn query_in(namespace: Option<&str>, q: &str) -> Vec<Row> {
    let con = match namespace {
        Some(n) => WMIConnection::with_namespace_path(n),
        None => WMIConnection::new(),
    };
    con.ok().and_then(|c| c.raw_query(q).ok()).unwrap_or_default()
}

fn query(q: &str) -> Vec<Row> {
    query_in(None, q)
}

fn text(r: &Row, k: &str) -> Option<String> {
    let s = match r.get(k)? {
        Variant::String(s) => s.trim().to_string(),
        Variant::Bool(b) => b.to_string(),
        // Monitor names come as arrays of character codes.
        Variant::Array(a) => a.iter().filter_map(|v| match v {
            Variant::UI1(c) => Some(*c as u32),
            Variant::UI2(c) => Some(*c as u32),
            Variant::I4(c) => Some(*c as u32),
            _ => None,
        }).filter(|c| *c != 0).filter_map(char::from_u32).collect::<String>().trim().to_string(),
        v => num_of(v)?.to_string(),
    };
    genuine(s)
}

fn num_of(v: &Variant) -> Option<u64> {
    match v {
        Variant::UI1(n) => Some(*n as u64),
        Variant::UI2(n) => Some(*n as u64),
        Variant::UI4(n) => Some(*n as u64),
        Variant::UI8(n) => Some(*n),
        Variant::I1(n) => u64::try_from(*n).ok(),
        Variant::I2(n) => u64::try_from(*n).ok(),
        Variant::I4(n) => u64::try_from(*n).ok(),
        Variant::I8(n) => u64::try_from(*n).ok(),
        // Large counters are sometimes strings.
        Variant::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn num(r: &Row, k: &str) -> Option<u64> {
    num_of(r.get(k)?)
}

/// "20250921000000.000000+000" → a date in the user's format.
fn wmi_date(s: &str) -> Option<String> {
    let y = s.get(0..4)?.parse().ok()?;
    let m = s.get(4..6)?.parse().ok()?;
    let d = s.get(6..8)?.parse().ok()?;
    Some(date(y, m, d))
}

fn ghz(mhz: u64) -> String {
    format!("{:.2} GHz", mhz as f64 / 1000.0).replace('.', dec())
}

pub fn collect() -> Vec<Section> {
    // Windows' license service can take seconds to wake up, so it is asked while the rest is read.
    let license = std::thread::spawn(license);
    let mut all = vec![system(), processor(), motherboard(), memory(), graphics(), displays(), storage(), network(), audio(), battery(), usb(), pci()];
    if let Ok(l) = license.join() { all[0].devices[0].fields.extend(l.fields); }
    all.into_iter()
        .filter(|s| !s.devices.is_empty())
        .collect()
}

pub fn uptime() -> Option<String> {
    System::uptime().ok().map(|s| duration(s as f64))
}

/// Local (date, time).
pub fn clock() -> Option<(String, String)> {
    // SAFETY: GetLocalTime only writes the struct it is given.
    let t = unsafe {
        let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
        t
    };
    Some((date(t.wYear as i32, t.wMonth as i32, t.wDay as i32), format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond)))
}

/// The privileged helper is Linux only so far.
/// Started as administrator by the window (see elevate.rs). Writes only to the window's own pipe.
pub fn helper() {
    let Some(name) = std::env::args().nth(2).filter(|n| n.starts_with(r"\\.\pipe\hwglance-")) else { return };
    let Ok(pipe) = std::fs::OpenOptions::new().write(true).open(&name) else { return };
    super::pawnio::helper(pipe);
}

// ───────────────────────── System and processor ─────────────────────────

fn system() -> Section {
    let os = query("SELECT Caption, Version, BuildNumber, OSArchitecture, CSName FROM Win32_OperatingSystem");
    let mut e = Device::new("System");
    let name = os.first().and_then(|r| text(r, "Caption")).unwrap_or("Windows".into());
    e.add("Distribution", name.as_str());
    if let Some(r) = os.first() {
        e.add_opt("Version", text(r, "Version"));
        e.add_opt("Architecture", text(r, "OSArchitecture"));
        e.add_opt("Hostname", text(r, "CSName"));
    }
    e.add_opt("Uptime", uptime());
    Section { name: tr("System").into(), summary: name, devices: vec![e] }
}

fn registry(key: &str, value: &str, kind: u32) -> Option<Vec<u8>> {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RegGetValueW};
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (key, value) = (wide(key), wide(value));
    let mut data = vec![0u8; 4096];
    let mut size = data.len() as u32;
    // SAFETY: the names are NUL-terminated, and size is the length of the buffer.
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), value.as_ptr(), kind, std::ptr::null_mut(), data.as_mut_ptr().cast(), &mut size) };
    data.truncate(size as usize);
    (r == 0).then_some(data)
}

/// The Windows license in use: (activated, last five characters of the key, channel).
fn license_in_use() -> Option<(bool, String, String)> {
    // The ID is that of Windows itself; Office uses the same service.
    let r = query("SELECT LicenseStatus, PartialProductKey, ProductKeyChannel FROM SoftwareLicensingProduct WHERE ApplicationID = '55c92734-d682-4d71-983e-d6ec3f16059f' AND PartialProductKey IS NOT NULL");
    let activated = |r: &Row| num(r, "LicenseStatus") == Some(1);
    let r = r.iter().find(|r| activated(r)).or(r.first())?;
    Some((activated(r), text(r, "PartialProductKey")?, text(r, "ProductKeyChannel").unwrap_or_default()))
}

fn stored_key() -> Option<String> {
    use windows_sys::Win32::System::Registry::RRF_RT_REG_BINARY;
    product_key::decode(&registry(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "DigitalProductId", RRF_RT_REG_BINARY)?)
}

/// What the owner needs to know before reinstalling Windows.
fn license() -> Device {
    use windows_sys::Win32::System::Registry::RRF_RT_REG_SZ;
    let mut e = Device::new("System");
    let mut shown = String::new();
    if let Some((activated, ending, channel)) = license_in_use() {
        e.add("Windows activation", tr(if activated { "Activated" } else { "Not activated" }));
        match product_key::installed(stored_key(), &ending, &channel) {
            Installed::Own(k) => {
                shown = k.clone();
                e.private("Windows product key", Some(k));
            }
            Installed::General => {
                e.add("Windows product key", trf("General key ending in {}. It cannot activate Windows, so there is no need to keep it.", &[&ending]));
                if activated && !channel.starts_with("Volume") {
                    e.add("When reinstalling", tr("The license is digital and belongs to this PC. Install the same edition, choose \"I don't have a product key\", and Windows activates itself online."));
                }
            }
            Installed::EndingOnly => e.add("Windows product key", trf("Ends in {}. Windows has not kept the rest.", &[&ending])),
        }
    }
    let firmware = query("SELECT OA3xOriginalProductKey FROM SoftwareLicensingService").first().and_then(|r| text(r, "OA3xOriginalProductKey"));
    // Windows' own copy can be a key from before an upgrade, which a digital license has since replaced.
    let backup = registry(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\SoftwareProtectionPlatform", "BackupProductKeyDefault", RRF_RT_REG_SZ)
        .map(|b| String::from_utf16_lossy(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).trim_matches(['\0', ' ']).to_string())
        .filter(|k| k.len() == 29 && !product_key::is_general(k) && *k != shown && Some(k) != firmware.as_ref());
    if firmware.as_ref() != Some(&shown) { e.private("Product key from the PC maker", firmware); }
    e.private("Other key stored in Windows", backup);
    e
}

fn processor() -> Section {
    let mut devices = vec![];
    let mut summary = String::new();
    for r in query("SELECT Name, NumberOfCores, NumberOfLogicalProcessors, MaxClockSpeed, L2CacheSize, L3CacheSize, Caption, SocketDesignation, VirtualizationFirmwareEnabled FROM Win32_Processor") {
        let model = text(&r, "Name").unwrap_or(tr("Unknown processor").into());
        let model = model.split_whitespace().collect::<Vec<_>>().join(" ").replace("(R)", "").replace("(TM)", "");
        let (c, t) = (num(&r, "NumberOfCores").unwrap_or(0), num(&r, "NumberOfLogicalProcessors").unwrap_or(0));
        let mut e = Device::new(&model);
        e.add("Model", model.as_str());
        e.add_opt("Socket", text(&r, "SocketDesignation"));
        e.add("Cores / threads", format!("{c} / {t}"));
        e.add_opt("Base frequency", num(&r, "MaxClockSpeed").map(ghz));
        e.add_opt("L2 cache", num(&r, "L2CacheSize").filter(|k| *k > 0).map(|k| gib(k * 1024)));
        e.add_opt("L3 cache", num(&r, "L3CacheSize").filter(|k| *k > 0).map(|k| gib(k * 1024)));
        e.add_opt("Family / model / stepping", text(&r, "Caption"));
        e.add_opt("Virtualization", text(&r, "VirtualizationFirmwareEnabled")
            .map(|v| tr(if v == "true" { "Enabled" } else { "Not available, or disabled in BIOS" }).to_string()));
        summary = trf("{} ({} cores / {} threads)", &[&model, &c, &t]);
        devices.push(e);
    }
    Section { name: tr("Processor").into(), summary, devices }
}

// ───────────────────────── Motherboard and memory ─────────────────────────

struct Module { slot: String, pos: Option<(char, u32)>, bios_name: Option<String>, row: Row }

fn modules() -> (Vec<Module>, Option<u64>, Option<u64>) {
    let list = query("SELECT Capacity, DeviceLocator, BankLabel, Manufacturer, PartNumber, SerialNumber, Speed, ConfiguredClockSpeed, SMBIOSMemoryType, FormFactor, ConfiguredVoltage, Attributes FROM Win32_PhysicalMemory")
        .into_iter().map(|row| {
            let (loc, bank) = (text(&row, "DeviceLocator"), text(&row, "BankLabel"));
            let pos = board_slot(loc.as_ref(), bank.as_ref());
            let bios_name = slot_label(loc, bank);
            let slot = pos.map(|(c, n)| format!("{c}{n}")).or(bios_name.clone()).unwrap_or_default();
            Module { slot, pos, bios_name, row }
        }).collect();
    let array = query("SELECT MemoryDevices, MaxCapacityEx FROM Win32_PhysicalMemoryArray");
    let slots = array.iter().filter_map(|r| num(r, "MemoryDevices")).sum::<u64>();
    let max = array.iter().filter_map(|r| num(r, "MaxCapacityEx")).max().map(|k| k * 1024);
    (list, (slots > 0).then_some(slots), max)
}

fn memory_type(code: u64) -> Option<&'static str> {
    Some(match code { 20 => "DDR", 21 => "DDR2", 24 => "DDR3", 26 => "DDR4", 34 => "DDR5", 35 => "LPDDR5", 30 => "LPDDR4", _ => return None })
}

fn module_name(n: usize, m: &Module) -> String {
    let size = num(&m.row, "Capacity").unwrap_or(0);
    let kind = num(&m.row, "SMBIOSMemoryType").and_then(memory_type).unwrap_or("");
    let maker = text(&m.row, "Manufacturer").unwrap_or_default();
    trf("Module {}: {}", &[&n, &[gib_whole(size), kind.into(), maker].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" ")])
}

/// Windows lists only filled slots. A four-slot board with channels A and B has A1, A2, B1 and B2.
fn all_slots(list: &[Module], count: Option<u64>) -> Vec<SlotInfo> {
    let mut out: Vec<SlotInfo> = list.iter().map(|m| SlotInfo { slot: m.slot.clone(), pos: m.pos, used: true }).collect();
    let channels: Vec<char> = list.iter().filter_map(|m| Some(m.pos?.0)).collect();
    if count == Some(4) && !channels.is_empty() && channels.iter().all(|c| *c == 'A' || *c == 'B') {
        for c in ['A', 'B'] {
            for n in [1, 2] {
                if !out.iter().any(|s| s.pos == Some((c, n))) {
                    out.push(SlotInfo { slot: format!("{c}{n}"), pos: Some((c, n)), used: false });
                }
            }
        }
        out.sort_by_key(|s| s.pos);
    }
    out
}

fn motherboard() -> Section {
    let mut board = Device::new("Motherboard");
    let b = query("SELECT Manufacturer, Product, Version, SerialNumber FROM Win32_BaseBoard");
    let mut summary = String::new();
    if let Some(r) = b.first() {
        board.add_opt("Manufacturer", text(r, "Manufacturer"));
        board.add_opt("Model", text(r, "Product"));
        board.add_opt("Version", text(r, "Version"));
        board.private("Serial number", text(r, "SerialNumber"));
        summary = [text(r, "Manufacturer"), text(r, "Product")].into_iter().flatten().collect::<Vec<_>>().join(" ");
    }
    let mut bios = Device::new("BIOS / UEFI");
    if let Some(r) = query("SELECT Manufacturer, SMBIOSBIOSVersion, ReleaseDate FROM Win32_BIOS").first() {
        bios.add_opt("Manufacturer", text(r, "Manufacturer"));
        bios.add_opt("Version", text(r, "SMBIOSBIOSVersion"));
        bios.add_opt("Date", text(r, "ReleaseDate").and_then(|d| wmi_date(&d)));
    }
    let (list, count, max) = modules();
    let mut slots = Device::new("Memory slots");
    let mut n = 0;
    for s in all_slots(&list, count) {
        if let Some(m) = list.iter().find(|m| m.slot == s.slot && s.used) {
            n += 1;
            slots.add(&s.slot, module_name(n, m));
        } else {
            slots.add(&s.slot, tr("Empty"));
        }
    }
    if let Some(c) = count { slots.add("Slots in use", trf("{} of {}", &[&list.len(), &c])); }
    slots.add_opt("Maximum capacity", max.map(gib_whole));
    let mut machine = Device::new("Machine");
    if let Some(r) = query("SELECT Manufacturer, Model FROM Win32_ComputerSystem").first() {
        machine.add_opt("Manufacturer", text(r, "Manufacturer"));
        machine.add_opt("Model", text(r, "Model"));
    }
    Section {
        name: tr("Motherboard and BIOS").into(),
        summary,
        devices: [board, bios, slots, machine].into_iter().filter(|e| !e.fields.is_empty()).collect(),
    }
}

fn memory() -> Section {
    let total = System::new().ok().map(|mut sys| { sys.refresh_memory(); sys.total_memory() }).unwrap_or(0);
    let mut e = Device::new("Memory");
    e.add("Available to the system", gib(total));
    let (list, count, _) = modules();
    let mut devices = vec![];
    let (mut installed, mut kind, mut speed) = (0u64, String::new(), String::new());
    for (i, m) in list.iter().enumerate() {
        let r = &m.row;
        let size = num(r, "Capacity").unwrap_or(0);
        installed += size;
        let mut d = Device::new(module_name(i + 1, m));
        d.add("Size", gib_whole(size));
        d.add("Installed in", m.slot.as_str());
        if m.pos.is_some() { d.add_opt("Slot name in BIOS", m.bios_name.clone()); }
        d.add_opt("Type", num(r, "SMBIOSMemoryType").and_then(memory_type).map(String::from));
        d.add_opt("Form factor", num(r, "FormFactor").and_then(|f| match f { 8 => Some("DIMM".to_string()), 12 => Some("SODIMM".to_string()), _ => None }));
        d.add_opt("Manufacturer", text(r, "Manufacturer"));
        d.add_opt("Part number", text(r, "PartNumber"));
        d.add_opt("Rated speed", num(r, "Speed").filter(|s| *s > 0).map(|s| format!("{s} MT/s")));
        d.add_opt("Running at", num(r, "ConfiguredClockSpeed").filter(|s| *s > 0).map(|s| format!("{s} MT/s")));
        d.add_opt("Voltage", num(r, "ConfiguredVoltage").filter(|v| *v > 0).map(|v| format!("{} V", format!("{:.2}", v as f64 / 1000.0).replace('.', dec()))));
        d.add_opt("Rank", num(r, "Attributes").filter(|a| *a > 0).map(|a| a.to_string()));
        d.private("Serial number", text(r, "SerialNumber"));
        kind = num(r, "SMBIOSMemoryType").and_then(memory_type).unwrap_or("").into();
        speed = num(r, "ConfiguredClockSpeed").filter(|s| *s > 0).or(num(r, "Speed").filter(|s| *s > 0)).map(|s| format!("-{s}")).unwrap_or_default();
        devices.push(d);
    }
    let used = devices.len();
    let total_slots = count.unwrap_or(used as u64);
    let summary = if used > 0 {
        e.add("Installed", gib_whole(installed));
        e.add("Slots in use", trf("{} of {}", &[&used, &total_slots]));
        trf("{} {}{} ({} of {} slots)", &[&gib_whole(installed), &kind, &speed, &used, &total_slots])
    } else {
        gib(total)
    };
    devices.insert(0, e);
    Section { name: tr("Memory").into(), summary, devices }
}

// ───────────────────────── Graphics, displays, storage ─────────────────────────

/// "PCI\\VEN_10DE&DEV_2782&SUBSYS..." → (0x10de, 0x2782)
fn pci_ids_of(id: &str) -> Option<(u16, u16)> {
    let up = id.to_uppercase();
    let v = u16::from_str_radix(up.split("VEN_").nth(1)?.get(0..4)?, 16).ok()?;
    let d = u16::from_str_radix(up.split("DEV_").nth(1)?.get(0..4)?, 16).ok()?;
    Some((v, d))
}

fn vendor_name(id: u16) -> String {
    let n = pci_ids::Vendor::from_id(id).map(|v| v.name().to_string()).unwrap_or(format!("{} {id:04x}", tr("Vendor")));
    match (n.find('['), n.find(']')) {
        (Some(a), Some(b)) if a < b => n[a + 1..b].to_string(),
        _ => short_vendor(&n),
    }
}

fn graphics() -> Section {
    let nv = nvidia_smi("name,memory.total,driver_version,vbios_version");
    let mut devices = vec![];
    for r in query("SELECT Name, DriverVersion, AdapterRAM, PNPDeviceID, VideoProcessor FROM Win32_VideoController") {
        let name = text(&r, "Name").unwrap_or(tr("Unknown device").into());
        // Virtual display adapters from remote desktop tools are not hardware.
        let id = text(&r, "PNPDeviceID").unwrap_or_default();
        if !id.to_uppercase().starts_with("PCI\\") { continue; }
        let mut e = Device::new(&name);
        e.add_opt("Chip", text(&r, "VideoProcessor"));
        match nv.iter().find(|n| n.len() == 4 && n[0] == name) {
            Some(n) => {
                e.add_opt("Graphics memory", n[1].parse::<u64>().ok().map(|m| gib(m << 20)));
                e.add("Driver version", n[2].as_str());
                e.add("VBIOS", n[3].as_str());
            }
            None => {
                // AdapterRAM is a 32-bit value and wrong above 4 GiB, so only small values are shown.
                e.add_opt("Graphics memory", num(&r, "AdapterRAM").filter(|m| *m > 0 && *m < 4 << 30).map(gib));
                e.add_opt("Driver version", text(&r, "DriverVersion"));
            }
        }
        if let Some((v, d)) = pci_ids_of(&id) {
            e.add("Manufacturer", vendor_name(v));
            e.add("Device ID", format!("{v:04x}:{d:04x}"));
        }
        devices.push(e);
    }
    let summary = devices.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join(", ");
    Section { name: tr("Graphics").into(), summary, devices }
}

fn displays() -> Section {
    let mut devices = vec![];
    for r in query_in(Some("root\\WMI"), "SELECT UserFriendlyName, ManufacturerName, YearOfManufacture, SerialNumberID FROM WmiMonitorID") {
        let name = text(&r, "UserFriendlyName").unwrap_or(tr("Display").into());
        let mut e = Device::new(&name);
        e.add_opt("Manufacturer code", text(&r, "ManufacturerName"));
        e.add_opt("Year of manufacture", text(&r, "YearOfManufacture"));
        e.private("Serial number", text(&r, "SerialNumberID"));
        devices.push(e);
    }
    let summary = devices.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join(", ");
    Section { name: tr("Displays").into(), summary, devices }
}

fn storage() -> Section {
    let disks = query_in(Some("root\\Microsoft\\Windows\\Storage"),
        "SELECT DeviceId, FriendlyName, MediaType, BusType, Size, SerialNumber, FirmwareVersion FROM MSFT_PhysicalDisk");
    let parts = query_in(Some("root\\Microsoft\\Windows\\Storage"), "SELECT DiskNumber, DriveLetter, Size FROM MSFT_Partition");
    let volumes = Disks::new_with_refreshed_list().ok();
    let mut devices = vec![];
    let mut summary = vec![];
    let mut list: Vec<Row> = disks;
    list.sort_by_key(|r| text(r, "DeviceId").and_then(|d| d.parse::<u32>().ok()).unwrap_or(99));
    for r in list {
        let id = text(&r, "DeviceId").unwrap_or_default();
        let model = text(&r, "FriendlyName").unwrap_or_default();
        let size = num(&r, "Size").unwrap_or(0);
        let bus = num(&r, "BusType").unwrap_or(0);
        let media = num(&r, "MediaType").unwrap_or(0);
        let short = tr(match bus { 17 => "NVMe", 7 => "USB", _ if media == 4 => "SSD", _ if media == 3 => "HDD", _ => "Disk" });
        let kind = tr(match bus { 17 => "NVMe SSD", 7 => "USB storage", _ if media == 4 => "SSD (SATA/SAS)", _ if media == 3 => "Hard disk", _ => "Disk" });
        let label = [disk_maker(&model).unwrap_or_default(), gb(size), short.to_string()].into_iter()
            .filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ");
        let mut e = Device::new(trf("Disk {}: {}", &[&id, &label]));
        e.add("Model", model.as_str());
        e.add("Type", kind);
        e.add("Size", format!("{} ({})", gb(size), gib(size)));
        e.add_opt("Connected to", match bus { 17 => Some("NVMe".into()), 11 => Some("SATA".into()), 7 => Some("USB".into()), 8 => Some("RAID".into()), _ => None });
        e.add_opt("Firmware", text(&r, "FirmwareVersion"));
        e.private("Serial number", text(&r, "SerialNumber"));
        for p in parts.iter().filter(|p| text(p, "DiskNumber").as_deref() == Some(id.as_str())) {
            let letter = text(p, "DriveLetter").filter(|l| l.chars().next().is_some_and(|c| c.is_ascii_alphabetic()));
            let psize = num(p, "Size").unwrap_or(0);
            match letter {
                Some(l) => {
                    let mount = format!("{l}:\\");
                    let free = volumes.as_ref().and_then(|v| v.iter().find(|d| d.mount_point().to_string_lossy().eq_ignore_ascii_case(&mount)))
                        .map(|d| trf(", {} free of {}", &[&gib(d.available_space()), &gib(d.total_space())])).unwrap_or_default();
                    e.add(&format!("{l}:"), format!("{}{free}", gib(psize)));
                }
                None if psize > 0 => e.add(tr("Partition"), trf("{}, no drive letter", &[&gib(psize)])),
                None => {}
            }
        }
        summary.push(format!("{} {kind}", gb(size)));
        devices.push(e);
    }
    let mut grouped: Vec<(String, usize)> = vec![];
    for k in summary {
        match grouped.iter_mut().find(|l| l.0 == k) { Some(l) => l.1 += 1, None => grouped.push((k, 1)) }
    }
    let summary = grouped.into_iter().map(|(k, n)| if n > 1 { format!("{n} × {k}") } else { k }).collect::<Vec<_>>().join(" + ");
    Section { name: tr("Storage").into(), summary, devices }
}

// ───────────────────────── Network, audio, battery, USB, PCI ─────────────────────────

fn network() -> Section {
    let config = query("SELECT Index, IPAddress FROM Win32_NetworkAdapterConfiguration WHERE IPEnabled = TRUE");
    let mut devices = vec![];
    let mut summary = vec![];
    for r in query("SELECT Index, Name, NetConnectionID, NetConnectionStatus, Speed, MACAddress, PNPDeviceID FROM Win32_NetworkAdapter WHERE PhysicalAdapter = TRUE") {
        let id = text(&r, "PNPDeviceID").unwrap_or_default().to_uppercase();
        if !(id.starts_with("PCI\\") || id.starts_with("USB\\")) { continue; }
        let name = text(&r, "Name").unwrap_or_default();
        let low = name.to_lowercase();
        let wireless = ["wi-fi", "wifi", "wireless", "802.11", "wlan"].iter().any(|w| low.contains(w));
        let kind = tr(if wireless { "Wireless (Wi-Fi)" } else { "Wired" });
        let up = num(&r, "NetConnectionStatus") == Some(2);
        let mut e = Device::new(&name);
        e.add("Type", kind);
        e.add_opt("Interface", text(&r, "NetConnectionID"));
        e.add("Status", tr(if up { "Connected" } else { "Not connected" }));
        let speed = num(&r, "Speed").filter(|s| *s > 0 && up).map(|s| {
            let m = s / 1_000_000;
            if m >= 1000 { format!("{} Gbit/s", (m as f64 / 1000.0).to_string().replace('.', dec())) } else { format!("{m} Mbit/s") }
        });
        e.add_opt("Speed", speed.clone());
        let index = num(&r, "Index");
        for c in config.iter().filter(|c| num(c, "Index") == index) {
            if let Some(Variant::Array(a)) = c.get("IPAddress") {
                for ip in a.iter().filter_map(|v| if let Variant::String(s) = v { Some(s.clone()) } else { None }) {
                    let field = if ip.contains(':') { "IPv6" } else { "IPv4" };
                    if !ip.to_lowercase().starts_with("fe80") { e.private(field, Some(ip)); }
                }
            }
        }
        e.private("MAC address", text(&r, "MACAddress"));
        if up { summary.push(format!("{kind}{}", speed.map(|s| format!(" {s}")).unwrap_or_default())); }
        devices.push(e);
    }
    let summary = if summary.is_empty() { tr("Not connected").into() } else { summary.join(", ") };
    Section { name: tr("Network").into(), summary, devices }
}

fn audio() -> Section {
    let mut devices = vec![];
    for r in query("SELECT Name, Manufacturer FROM Win32_SoundDevice") {
        let mut e = Device::new(text(&r, "Name").unwrap_or_default());
        e.add_opt("Manufacturer", text(&r, "Manufacturer"));
        devices.push(e);
    }
    let summary = devices.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join(", ");
    Section { name: tr("Audio").into(), summary, devices }
}

fn battery() -> Section {
    let mut devices = vec![];
    for r in query("SELECT Name, EstimatedChargeRemaining, BatteryStatus FROM Win32_Battery") {
        let mut e = Device::new(text(&r, "Name").unwrap_or(tr("Battery").into()));
        e.add_opt("Charge level", num(&r, "EstimatedChargeRemaining").map(|c| format!("{c} %")));
        e.add_opt("Status", num(&r, "BatteryStatus").map(|s| tr(match s { 2 => "Charging", 1 => "Discharging", 3 => "Fully charged", _ => "Not charging" }).to_string()));
        devices.push(e);
    }
    Section { name: tr("Battery").into(), summary: String::new(), devices }
}

fn usb() -> Section {
    let mut devices = vec![];
    for r in query("SELECT Name, Manufacturer, DeviceID FROM Win32_PnPEntity WHERE DeviceID LIKE 'USB\\\\VID%'") {
        let id = text(&r, "DeviceID").unwrap_or_default().to_uppercase();
        // Composite devices list each interface separately; show the device once.
        if id.contains("&MI_") { continue; }
        let vid = id.split("VID_").nth(1).and_then(|s| u16::from_str_radix(s.get(0..4)?, 16).ok());
        let pid = id.split("PID_").nth(1).and_then(|s| u16::from_str_radix(s.get(0..4)?, 16).ok());
        let listed = vid.zip(pid).and_then(|(v, p)| usb_ids::Device::from_vid_pid(v, p).map(|d| d.name().to_string()));
        let name = text(&r, "Name").filter(|n| !n.starts_with("USB Composite") && !n.starts_with("USB Input")).or(listed).unwrap_or(tr("USB device").into());
        let mut e = Device::new(&name);
        e.add_opt("Manufacturer", vid.and_then(|v| usb_ids::Vendor::from_id(v).map(|x| x.name().to_string())).or(text(&r, "Manufacturer")));
        if let (Some(v), Some(p)) = (vid, pid) { e.add("Device ID", format!("{v:04x}:{p:04x}")); }
        devices.push(e);
    }
    Section { name: tr("USB devices").into(), summary: trf("{} devices", &[&devices.len()]), devices }
}

fn pci() -> Section {
    let mut devices = vec![];
    for r in query("SELECT Name, DeviceID, PNPClass FROM Win32_PnPEntity WHERE DeviceID LIKE 'PCI\\\\%'") {
        let id = text(&r, "DeviceID").unwrap_or_default();
        let Some((v, d)) = pci_ids_of(&id) else { continue };
        let listed = pci_ids::Device::from_vid_pid(v, d).map(|x| x.name().to_string());
        let mut e = Device::new(format!("{} {}", vendor_name(v), listed.or(text(&r, "Name")).unwrap_or_default()));
        e.add_opt("Type", text(&r, "PNPClass"));
        e.add("Device ID", format!("{v:04x}:{d:04x}"));
        devices.push(e);
    }
    Section { name: tr("PCI devices").into(), summary: trf("{} devices", &[&devices.len()]), devices }
}

// ───────────────────────── Hints ─────────────────────────

/// Devices Windows has no working driver for, and badly placed memory modules.
pub fn hints() -> Vec<Hint> {
    let mut out = vec![];
    for r in query("SELECT Name, ConfigManagerErrorCode FROM Win32_PnPEntity WHERE ConfigManagerErrorCode <> 0").iter().take(5) {
        // 22 means the user disabled the device on purpose.
        if num(r, "ConfigManagerErrorCode") == Some(22) { continue; }
        // A device without a name gives the user nothing to act on.
        let Some(name) = text(r, "Name") else { continue };
        out.push(Hint { text: trf("Windows has no working driver for {}. Windows Update or the maker's website usually has one.", &[&name]), command: None });
    }
    let (list, count, _) = modules();
    out.extend(memory_hints(&all_slots(&list, count)));
    out
}

// ───────────────────────── Live values ─────────────────────────

/// The app's own usage: (memory in bytes, percent of the whole CPU).
#[derive(Default)]
pub struct SelfUsage {
    sys: Option<System>,
}

impl SelfUsage {
    pub fn read(&mut self) -> Option<(u64, f64)> {
        let pid = sysinfo::get_current_pid().ok()?;
        if self.sys.is_none() { self.sys = System::new().ok(); }
        let sys = self.sys.as_mut()?;
        sys.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
        let p = sys.process(pid)?;
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
        Some((p.memory(), p.cpu_usage() as f64 / cores))
    }
}

#[derive(Default)]
pub struct Sensors {
    sys: Option<System>,
    pdh: Option<Pdh>,
}

/// Asus boards wire the monitoring chip the same way across models (seen in LibreHardwareMonitor's
/// board tables for B650, A620 and X670 boards): which fan header is which, and the +5 V and +12 V dividers.
fn asus_board() -> bool {
    static ASUS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ASUS.get_or_init(|| query("SELECT Manufacturer FROM Win32_BaseBoard").iter()
        .any(|r| text(r, "Manufacturer").is_some_and(|m| m.to_uppercase().contains("ASUS"))))
}

/// Turns one line from the helper into a sensor reading, with a name and the right scale.
fn helper_reading(kind: &str, name: &str, v: f64) -> Option<Reading> {
    let r = |group: &str, name: String, value: f64, unit: &'static str| Some(Reading { group: group.into(), name, value, unit, limit: None });
    match kind {
        "temp" | "power" => {
            let (label, unit) = if kind == "temp" { (tr("Temperature"), "°C") } else { (tr("Power"), "W") };
            r(tr("Processor"), if name == "package" { label.to_string() } else { format!("{label} {name}") }, v, unit)
        }
        "board" => r(tr("Motherboard"), if name == "SYSTIN" { tr("Motherboard").to_string() } else { name.to_string() }, v, "°C"),
        "fan" => {
            let n: usize = name.parse().ok()?;
            let asus = ["Chassis fan 1", "CPU fan", "Chassis fan 2", "Chassis fan 3", "CPU optional fan", "AIO pump"];
            let label = match asus.get(n - 1) {
                Some(l) if asus_board() => tr(l).to_string(),
                _ => trf("Fan {}", &[&n]),
            };
            r(tr("Fans"), label, v, "RPM")
        }
        "volt" => {
            // Inputs with a fixed meaning: the chip halves these itself. +5 V and +12 V only where the board's divider is known.
            let (label, scale) = match name {
                "in0" => ("Processor core (Vcore)", 1.0),
                "in2" => ("AVSB", 2.0),
                "in3" => ("+3.3 V", 2.0),
                "in7" => ("+3.3 V standby", 2.0),
                "in8" => ("CMOS battery", 2.0),
                "in1" if asus_board() => ("+5 V", 5.0),
                "in4" if asus_board() => ("+12 V", 12.0),
                _ => return None,
            };
            r(tr("Voltages"), tr(label).to_string(), v * scale, "V")
        }
        _ => None,
    }
}

// Order of the counters in Sensors' PDH query.
const PERF: usize = 0;
const FREQ: usize = 1;
const ENGINE: usize = 2;
const DEDICATED: usize = 3;
const SHARED: usize = 4;

/// Graphics cards that Windows' own counters describe; NVIDIA cards are left to nvidia-smi, which knows more.
fn counter_gpus(nvidia: bool) -> impl Iterator<Item = &'static winperf::Adapter> {
    winperf::adapters().iter().filter(move |a| !(nvidia && a.vendor == winperf::NVIDIA))
}

impl Sensors {
    pub fn read(&mut self) -> Vec<Reading> {
        if self.sys.is_none() { self.sys = System::new().ok(); }
        let Some(sys) = self.sys.as_mut() else { return vec![] };
        sys.refresh_cpu_usage();
        sys.refresh_cpu_frequency();
        sys.refresh_memory();
        let sys = &*sys;
        if self.pdh.is_none() {
            self.pdh = Pdh::new(&[winperf::CPU_PERF, winperf::CPU_FREQ, winperf::GPU_ENGINE, winperf::GPU_DEDICATED, winperf::GPU_SHARED]);
        } else if let Some(p) = self.pdh.as_mut() {
            p.sample();
        }
        let mut out = vec![];
        let mut new = |g: &str, n: String, v: f64, unit: &'static str| out.push(Reading { group: tr(g).into(), name: n, value: v, unit, limit: None });
        new("Load", tr("Processor").into(), sys.global_cpu_usage() as f64, "%");
        let (t, a) = (sys.total_memory(), sys.available_memory());
        if t > 0 {
            new("Load", tr("Memory").into(), t.saturating_sub(a) as f64 / t as f64 * 100.0, "%");
            new("Load", tr("Memory in use").into(), t.saturating_sub(a) as f64 / (1u64 << 30) as f64, "GiB");
        }
        // Processor and motherboard sensors, once the PawnIO helper runs.
        out.extend(crate::elevate::values().into_iter().filter_map(|(kind, name, v)| helper_reading(&kind, &name, v)));
        let nv = nvidia_live(true);
        if let Some(p) = self.pdh.as_ref() {
            let skip = !nv.is_empty();
            for g in winperf::gpus(p, ENGINE, DEDICATED, SHARED) {
                if skip && g.adapter.vendor == winperf::NVIDIA { continue; }
                let name = format!("{}: {}", tr("Graphics"), g.adapter.name);
                out.push(Reading { group: name.clone(), name: tr("Load").into(), value: g.load, unit: "%", limit: None });
                out.push(Reading { group: name, name: tr("Graphics memory in use").into(), value: g.used as f64 / (1u64 << 30) as f64, unit: "GiB", limit: None });
            }
        }
        for r in nv {
            let g = format!("{}: {}", tr("Graphics"), r[0]);
            for (i, n, unit, s) in [(1, "Temperature", "°C", 1.0), (2, "Load", "%", 1.0), (3, "Power", "W", 1.0),
                (4, "Fan", "%", 1.0), (5, "Graphics memory in use", "GiB", 1024.0), (6, "Clock speed", "MHz", 1.0)] {
                if let Some(v) = r.get(i).and_then(|v| v.parse::<f64>().ok()) {
                    out.push(Reading { group: g.clone(), name: tr(n).into(), value: v / s, unit, limit: None });
                }
            }
        }
        for (i, c) in sys.cpus().iter().enumerate() {
            out.push(Reading { group: tr(THREAD_LOAD).into(), name: trf("Thread {}", &[&i]), value: c.usage() as f64, unit: "%", limit: None });
        }
        // Windows' own counters give the real clock; the system library only knows the rated one.
        let mut mhz = self.pdh.as_ref().map(|p| winperf::cpu_mhz(p, PERF, FREQ)).unwrap_or_default();
        if mhz.is_empty() { mhz = sys.cpus().iter().map(|c| c.frequency() as f64).collect(); }
        for (i, m) in mhz.into_iter().enumerate() {
            out.push(Reading { group: tr(THREAD_FREQ).into(), name: trf("Thread {}", &[&i]), value: m.round(), unit: "MHz", limit: None });
        }
        out
    }
}

pub struct Usage {
    sys: Option<System>,
    nets: Option<Networks>,
    disks: Option<Disks>,
    last: Option<std::time::Instant>,
    pdh: Option<Pdh>,
    /// Disk number → maker, so the rows say which physical disk is which.
    makers: HashMap<String, String>,
}

impl Default for Usage {
    fn default() -> Self {
        Self {
            sys: System::new().ok(),
            nets: Networks::new_with_refreshed_list().ok(),
            disks: Disks::new_with_refreshed_list().ok(),
            last: None,
            pdh: Pdh::new(&[winperf::MEM_STANDBY[0], winperf::MEM_STANDBY[1], winperf::MEM_STANDBY[2], winperf::MEM_FREE]),
            makers: query_in(Some("root\\Microsoft\\Windows\\Storage"), "SELECT DeviceId, FriendlyName FROM MSFT_PhysicalDisk")
                .iter().filter_map(|r| {
                    let model = text(r, "FriendlyName")?;
                    Some((text(r, "DeviceId")?, disk_maker(&model).unwrap_or(model)))
                }).collect(),
        }
    }
}

impl Usage {
    pub fn read(&mut self, processes: bool) -> UsageSnapshot {
        let now = std::time::Instant::now();
        let secs = self.last.map(|t| now.duration_since(t).as_secs_f64()).filter(|s| *s > 0.05).unwrap_or(1.0);
        self.last = Some(now);
        let mut u = UsageSnapshot::default();
        if let Some(sys) = self.sys.as_mut() {
            sys.refresh_memory();
            u.mem_total = sys.total_memory();
            u.mem_used = sys.total_memory().saturating_sub(sys.available_memory());
            u.mem_free = sys.free_memory();
            u.swap_total = sys.total_swap();
            u.swap_used = sys.used_swap();
        }
        // The cache and the truly free memory come from Windows' own counters, as in Task Manager.
        if let Some(p) = self.pdh.as_mut() {
            p.sample();
            let standby: f64 = (0..3).filter_map(|i| p.value(i)).sum();
            if let Some(free) = p.value(3) {
                u.mem_cache = standby as u64;
                u.mem_free = free as u64;
            }
        }
        // Bytes per second straight from Windows' own disk counters.
        for r in query("SELECT Name, DiskReadBytesPersec, DiskWriteBytesPersec FROM Win32_PerfFormattedData_PerfDisk_PhysicalDisk") {
            let name = text(&r, "Name").unwrap_or_default();
            if name == "_Total" { continue; }
            // "2 C:" → disk number 2, which has drive C: on it.
            let maker = name.split_whitespace().next().and_then(|n| self.makers.get(n)).cloned().unwrap_or_default();
            u.disks.push(DiskIo {
                name: format!("{} {maker}", trf("Disk {}", &[&name])).trim().to_string(),
                read: num(&r, "DiskReadBytesPersec").unwrap_or(0) as f64,
                write: num(&r, "DiskWriteBytesPersec").unwrap_or(0) as f64,
            });
        }
        let disks = self.disks.iter_mut().flat_map(|d| { d.refresh(true); d.iter() });
        for d in disks {
            if d.total_space() > 1 << 30 {
                u.filesystems.push((d.mount_point().to_string_lossy().into_owned(), d.total_space(), d.available_space()));
            }
        }
        let nets = self.nets.iter_mut().flat_map(|n| { n.refresh(true); n.iter() });
        for (name, n) in nets {
            let name = name.to_string_lossy().into_owned();
            let low = name.to_lowercase();
            if low.contains("loopback") || low.starts_with("vethernet") || low.contains("teredo") || low.contains("isatap") || n.total_received() == 0 { continue; }
            u.nets.push(NetIo { name, down: n.received() as f64 / secs, up: n.transmitted() as f64 / secs });
        }
        u.nets.sort_by(|a, b| a.name.cmp(&b.name));
        let nv = nvidia_live(true);
        for a in counter_gpus(!nv.is_empty()) {
            u.vram_total.push((format!("{}: {}", tr("Graphics"), a.name), a.memory_total()));
        }
        for r in nv {
            if let (Some(n), Some(t)) = (r.first(), r.get(7).and_then(|t| t.parse::<u64>().ok())) {
                u.vram_total.push((format!("{}: {n}", tr("Graphics")), t << 20));
            }
        }
        if processes && let Some(sys) = self.sys.as_mut() {
            sys.refresh_processes(ProcessesToUpdate::All, true);
            let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
            let mut list: Vec<Process> = sys.processes().values()
                .filter(|p| p.memory() > 0)
                .map(|p| Process { name: p.name().to_string_lossy().trim_end_matches(".exe").to_string(), cpu: p.cpu_usage() as f64 / cores, memory: p.memory() })
                .collect();
            list.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.memory.cmp(&a.memory)));
            list.truncate(5);
            u.processes = list;
        }
        u
    }
}

#[cfg(test)]
mod test {
    use super::*;

    /// Windows reports the last five characters itself, which checks the decoding on a real installation.
    #[test]
    fn decoded_key_matches_windows() {
        let (Some((_, ending, channel)), Some(key)) = (license_in_use(), stored_key()) else { return println!("not compared: no key stored") };
        // Windows blanks the stored key for some volume licenses.
        if key.starts_with("BBBBB") { return println!("not compared: the stored key is blanked") }
        println!("compared with a {channel} key ending in {ending}");
        assert!(key.ends_with(&ending), "the decoded key does not end in {ending}");
    }
}
