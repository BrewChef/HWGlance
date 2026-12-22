//! Reads /proc, /sys and the udev database. Needs neither root nor other programs
//! (except nvidia-smi for NVIDIA cards, when present).
use crate::lang::{date, dec, tr, trf};
use crate::model::*;
use pci_ids::FromId as _;
use usb_ids::FromId as _;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

/// HWGLANCE_ROOT points to an alternative root tree for testing.
fn root() -> String {
    std::env::var("HWGLANCE_ROOT").unwrap_or_default()
}
fn path(p: &str) -> PathBuf {
    PathBuf::from(format!("{}{p}", root()))
}
fn read(p: impl AsRef<Path>) -> Option<String> {
    let b = fs::read(p).ok()?;
    let s = String::from_utf8_lossy(&b).trim_matches(['\0', ' ', '\n', '\t']).to_string();
    (!s.is_empty()).then_some(s)
}
fn read_num<T: std::str::FromStr>(p: impl AsRef<Path>) -> Option<T> {
    read(p)?.parse().ok()
}
fn read_hex(p: impl AsRef<Path>) -> Option<u32> {
    u32::from_str_radix(read(p)?.trim_start_matches("0x"), 16).ok()
}
/// Directory contents in natural order (cpu2 before cpu10).
fn dir(p: impl AsRef<Path>) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> =
        fs::read_dir(p).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    v.sort_by_key(|p| natural(&name(p)));
    v
}
fn natural(s: &str) -> Vec<(String, u64)> {
    let mut out = vec![];
    let (mut t, mut n) = (String::new(), String::new());
    for c in s.chars() {
        if c.is_ascii_digit() {
            n.push(c);
        } else {
            if !n.is_empty() {
                out.push((std::mem::take(&mut t), n.parse().unwrap_or(0)));
                n.clear();
            }
            t.push(c);
        }
    }
    out.push((t, n.parse().unwrap_or(0)));
    out
}
fn name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}
fn link_name(p: impl AsRef<Path>) -> Option<String> {
    fs::read_link(p).ok().map(|l| name(&l))
}
fn udev(id: &str) -> HashMap<String, String> {
    read(path(&format!("/run/udev/data/{id}")))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix("E:")?.split_once('='))
        .map(|(k, v)| (k.to_string(), v.trim().to_string()))
        .collect()
}
/// Vendors often leave placeholder text in the BIOS.
fn genuine(s: String) -> Option<String> {
    let l = s.trim().to_lowercase();
    let junk = ["to be filled by o.e.m.", "default string", "system product name",
        "system manufacturer", "system version", "system serial number", "not specified",
        "not applicable", "none", "unknown", "n/a", "o.e.m.", "x.x", "0123456789", "123456789"];
    (!l.is_empty() && !junk.contains(&l.as_str())).then_some(s)
}

pub fn collect() -> Vec<Section> {
    vec![
        system(), processor(), motherboard(), memory(), graphics(), displays(), storage(),
        network(), audio(), battery(), usb(), pci(),
    ]
    .into_iter()
    .filter(|s| !s.devices.is_empty())
    .collect()
}

// ───────────────────────── System ─────────────────────────

fn duration(secs: f64) -> String {
    let m = (secs / 60.0) as u64;
    let (d, t, m) = (m / 1440, m / 60 % 24, m % 60);
    match (d, t) {
        (0, 0) => trf("{} min", &[&m]),
        (0, _) => trf("{} h {} min", &[&t, &m]),
        _ => trf("{} d {} h {} min", &[&d, &t, &m]),
    }
}

pub fn uptime() -> Option<String> {
    read(path("/proc/uptime"))?.split(' ').next()?.parse().ok().map(duration)
}

/// Local (date, time).
pub fn clock() -> Option<(String, String)> {
    // SAFETY: tm is valid, writable memory, and localtime_r is thread-safe.
    let t = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() { return None; }
        tm
    };
    Some((date(t.tm_year + 1900, t.tm_mon + 1, t.tm_mday),
        format!("{:02}:{:02}:{:02}", t.tm_hour, t.tm_min, t.tm_sec)))
}

/// The app's own usage: (memory in bytes, percent of the whole CPU).
#[derive(Default)]
pub struct SelfUsage {
    previous: Option<(std::time::Instant, f64)>,
}
impl SelfUsage {
    pub fn read(&mut self) -> Option<(u64, f64)> {
        // PSS: shared libraries are split between the programs using them.
        let pss: u64 = read("/proc/self/smaps_rollup")?.lines()
            .find_map(|l| l.strip_prefix("Pss:")?.trim().strip_suffix(" kB")?.trim().parse().ok())?;
        let stat = read("/proc/self/stat")?;
        // Fields 14-17: own time plus finished child processes (nvidia-smi).
        let ticks: f64 = stat.rsplit_once(')')?.1.split_whitespace().skip(11).take(4)
            .filter_map(|x| x.parse::<f64>().ok()).sum();
        // SAFETY: sysconf has no preconditions.
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64;
        let (now, secs) = (std::time::Instant::now(), ticks / hz);
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
        let cpu = self.previous.map_or(0.0, |(t, s)|
            (secs - s) / now.duration_since(t).as_secs_f64().max(0.001) / cores * 100.0);
        self.previous = Some((now, secs));
        Some((pss * 1024, cpu))
    }
}

fn system() -> Section {
    let os = read(path("/etc/os-release")).unwrap_or_default();
    let os_field = |k: &str| {
        os.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).map(|v| v.trim_matches('"').to_string())
    };
    let dist = os_field("PRETTY_NAME").unwrap_or("Linux".into());
    let mut e = Device::new("System");
    e.add("Distribution", &dist);
    e.add_opt("Kernel", read(path("/proc/sys/kernel/osrelease")));
    e.add("Architecture", std::env::consts::ARCH);
    e.add_opt("Hostname", read(path("/proc/sys/kernel/hostname")));
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").ok();
    e.add_opt("Desktop", desktop);
    e.add_opt("Display protocol", std::env::var("XDG_SESSION_TYPE").ok().filter(|t| t != "tty"));
    e.add("Boot mode", if path("/sys/firmware/efi").exists() { "UEFI" } else { "BIOS (legacy)" });
    e.add_opt("Uptime", uptime());
    Section { name: tr("System").into(), summary: dist, devices: vec![e] }
}

// ───────────────────────── CPU ─────────────────────────

fn mhz(khz: u64) -> String {
    format!("{:.2} GHz", khz as f64 / 1e6).replace('.', dec())
}

/// "0-7,16" → 9
fn count_in_list(s: &str) -> usize {
    s.split(',')
        .filter_map(|d| match d.split_once('-') {
            Some((a, b)) => Some(b.trim().parse::<usize>().ok()? + 1 - a.trim().parse::<usize>().ok()?),
            None => d.trim().parse::<usize>().ok().map(|_| 1),
        })
        .sum()
}

fn processor() -> Section {
    let info = read(path("/proc/cpuinfo")).unwrap_or_default();
    let blocks: Vec<HashMap<&str, &str>> = info
        .split("\n\n")
        .map(|b| b.lines().filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim(), v.trim())).collect())
        .collect();
    let mut sockets: BTreeMap<String, Vec<&HashMap<&str, &str>>> = BTreeMap::new();
    for b in blocks.iter().filter(|b| b.contains_key("processor")) {
        sockets.entry(b.get("physical id").unwrap_or(&"0").to_string()).or_default().push(b);
    }
    let mut devices = vec![];
    let mut summary = String::new();
    let cpu0 = path("/sys/devices/system/cpu/cpu0");
    for (nr, threads) in &sockets {
        let f = threads[0];
        let model = f.get("model name").copied().unwrap_or(tr("Unknown processor"));
        let model = model.split_whitespace().collect::<Vec<_>>().join(" ")
            .replace("(R)", "").replace("(TM)", "");
        let mut e = Device::new(&model);
        let mut cores: Vec<_> = threads.iter().filter_map(|t| t.get("core id")).collect();
        cores.sort();
        cores.dedup();
        let nk = if cores.is_empty() { threads.len() } else { cores.len() };
        e.add("Model", &model);
        if sockets.len() > 1 {
            e.add("Socket", nr.as_str());
        }
        e.add("Cores / threads", format!("{nk} / {}", threads.len()));
        let hybrid = |p: &str| read(path(p)).map(|s| count_in_list(&s));
        if let (Some(p), Some(a)) = (hybrid("/sys/devices/cpu_core/cpus"), hybrid("/sys/devices/cpu_atom/cpus")) {
            e.add("Hybrid", trf("{} threads on P-cores, {} on E-cores", &[&p, &a]));
        }
        e.add_opt("Base frequency", read_num(cpu0.join("cpufreq/base_frequency")).map(mhz));
        // Highest value across all cores: P- and E-cores have different limits.
        let max = dir(path("/sys/devices/system/cpu")).iter()
            .filter_map(|c| read_num::<u64>(c.join("cpufreq/cpuinfo_max_freq"))).max();
        e.add_opt("Max frequency", max.map(mhz));
        e.add_opt("Min frequency", read_num(cpu0.join("cpufreq/cpuinfo_min_freq")).map(mhz));
        e.add_opt("Frequency driver", read(cpu0.join("cpufreq/scaling_driver")));
        e.add_opt("Frequency governor", read(cpu0.join("cpufreq/scaling_governor")));

        // Every core sharing a cache block lists it; count each block once.
        let mut cache: BTreeMap<(u32, String), (Vec<String>, u64)> = BTreeMap::new();
        for t in threads {
            let c = path(&format!("/sys/devices/system/cpu/cpu{}/cache", t["processor"]));
            for i in dir(c).iter().filter(|p| name(p).starts_with("index")) {
                let (Some(level), Some(kind), Some(size), Some(shared)) =
                    (read_num::<u32>(i.join("level")), read(i.join("type")), read(i.join("size")),
                     read(i.join("shared_cpu_list"))) else { continue };
                let kb: u64 = size.trim_end_matches('K').parse().unwrap_or(0);
                let p = cache.entry((level, kind)).or_default();
                if !p.0.contains(&shared) {
                    p.0.push(shared);
                    p.1 += kb;
                }
            }
        }
        for ((level, kind), (blocks, kb)) in &cache {
            let t = match kind.as_str() { "Data" => tr(" data"), "Instruction" => tr(" instruction"), _ => "" };
            let b = if blocks.len() > 1 { trf(" ({} blocks)", &[&blocks.len()]) } else { String::new() };
            e.add(&trf("L{}{} cache", &[&level, &t]), format!("{}{b}", gib(kb * 1024)));
        }
        if let (Some(a), Some(b), Some(c)) = (f.get("cpu family"), f.get("model"), f.get("stepping")) {
            e.add("Family / model / stepping", format!("{a} / {b} / {c}"));
        }
        e.add_opt("Microcode", f.get("microcode").map(|s| s.to_string()));
        let flags: Vec<&str> = f.get("flags").map(|s| s.split(' ').collect()).unwrap_or_default();
        let has = |x: &str| flags.contains(&x);
        let sets: Vec<&str> = [("sse4_2", "SSE4.2"), ("avx", "AVX"), ("avx2", "AVX2"), ("avx512f", "AVX-512"),
            ("avx_vnni", "AVX-VNNI"), ("amx_tile", "AMX"), ("aes", "AES"), ("sha_ni", "SHA"), ("fma", "FMA3")]
            .iter().filter(|(k, _)| has(k)).map(|(_, n)| *n).collect();
        e.add("Instruction sets", sets.join(", "));
        e.add("Virtualization", tr(if has("svm") { "AMD-V" } else if has("vmx") { "Intel VT-x" }
            else if has("hypervisor") { "Running in a virtual machine" } else { "Not available, or disabled in BIOS" }));
        summary = format!("{}{}", if sockets.len() > 1 { format!("{} × ", sockets.len()) } else { String::new() },
            trf("{} ({} cores / {} threads)", &[&model, &nk, &threads.len()]));
        devices.push(e);
    }
    Section { name: tr("Processor").into(), summary, devices }
}

// ───────────────────────── Motherboard and memory ─────────────────────────

fn motherboard() -> Section {
    let d = |f: &str| read(path(&format!("/sys/class/dmi/id/{f}"))).and_then(genuine);
    let mut board = Device::new("Motherboard");
    board.add_opt("Manufacturer", d("board_vendor"));
    board.add_opt("Model", d("board_name"));
    board.add_opt("Version", d("board_version"));
    board.private("Serial number", d("board_serial"));
    let mut b = Device::new("BIOS / UEFI");
    b.add_opt("Manufacturer", d("bios_vendor"));
    b.add_opt("Version", d("bios_version"));
    b.add_opt("Date", d("bios_date").map(|s| {
        let v: Vec<&str> = s.split('/').collect(); // SMBIOS uses mm/dd/yyyy
        if v.len() == 3 { match (v[2].parse(), v[0].parse(), v[1].parse()) {
            (Ok(y), Ok(m), Ok(d)) => date(y, m, d),
            _ => s.clone(),
        } } else { s.clone() }
    }));
    b.add_opt("Firmware version", d("bios_release"));
    let mut m = Device::new("Machine");
    m.add_opt("Manufacturer", d("sys_vendor"));
    m.add_opt("Model", d("product_name"));
    m.add_opt("Version", d("product_version"));
    m.private("Serial number", d("product_serial"));
    let summary = [d("board_vendor"), d("board_name")].into_iter().flatten().collect::<Vec<_>>().join(" ");
    let summary = if summary.is_empty() {
        [d("sys_vendor"), d("product_name")].into_iter().flatten().collect::<Vec<_>>().join(" ")
    } else { summary };
    Section {
        name: tr("Motherboard and BIOS").into(),
        summary,
        devices: [Some(board), Some(b), memory_slots(), Some(m)].into_iter().flatten()
            .filter(|e| !e.fields.is_empty()).collect(),
    }
}

fn meminfo() -> HashMap<String, u64> {
    read(path("/proc/meminfo")).unwrap_or_default().lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            Some((k.to_string(), v.trim().trim_end_matches(" kB").parse::<u64>().ok()? * 1024))
        })
        .collect()
}

/// One memory slot as the BIOS describes it, and the module in it, if any.
struct Dimm { slot: String, bios_name: Option<String>, pos: Option<(char, u32)>, size: u64, field: HashMap<String, String> }

/// "DIMM 1" + "P0 CHANNEL A" → ('A', 2), printed as A2: the name on the board itself.
/// Asus, MSI, Gigabyte and ASRock number the slots in each channel this way.
fn board_slot(locator: Option<&String>, bank: Option<&String>) -> Option<(char, u32)> {
    let n: u32 = locator?.trim().strip_prefix("DIMM")?.trim().parse().ok()?;
    let c = bank?.to_uppercase().split("CHANNEL").nth(1)?.trim().chars().next()?;
    c.is_ascii_alphabetic().then_some((c, n + 1))
}

/// "DIMM 0" + "P0 CHANNEL A" → "DIMM 0 / Channel A". Other vendors' labels pass through.
fn slot_label(locator: Option<String>, bank: Option<String>) -> Option<String> {
    let bank = bank.map(|b| {
        let b = b.split_once(' ').filter(|(p, _)| p.len() <= 3 && p.starts_with('P') && p[1..].chars().all(|c| c.is_ascii_digit()))
            .map(|(_, rest)| rest.to_string()).unwrap_or(b);
        b.replace("CHANNEL", "Channel")
    });
    let l = [locator, bank].into_iter().flatten().collect::<Vec<_>>().join(" / ");
    (!l.is_empty()).then_some(l)
}

fn dimms() -> (Vec<Dimm>, HashMap<String, String>) {
    // systemd/udev reads SMBIOS as root at boot and leaves module data readable here.
    let u = udev("+dmi:id");
    let count: usize = u.get("MEMORY_ARRAY_NUM_DEVICES").and_then(|s| s.parse().ok()).unwrap_or(0);
    let list = (0..count).map(|i| {
        let prefix = format!("MEMORY_DEVICE_{i}_");
        let field: HashMap<String, String> = u.iter()
            .filter_map(|(k, v)| Some((k.strip_prefix(&prefix)?.to_string(), genuine(v.clone())?))).collect();
        let bios_name = slot_label(field.get("LOCATOR").cloned(), field.get("BANK_LOCATOR").cloned());
        let pos = board_slot(field.get("LOCATOR"), field.get("BANK_LOCATOR"));
        let slot = pos.map(|(c, n)| format!("{c}{n}")).or(bios_name.clone())
            .unwrap_or_else(|| trf("Slot {}", &[&(i + 1)]));
        let size = field.get("SIZE").and_then(|s| s.parse().ok()).unwrap_or(0);
        Dimm { slot, bios_name, pos, size, field }
    }).collect();
    (list, u)
}

fn module_name(n: usize, d: &Dimm) -> String {
    let f = |k: &str| d.field.get(k).cloned().unwrap_or_default();
    trf("Module {}: {}", &[&n, &[gib_whole(d.size), f("TYPE"), f("MANUFACTURER")].iter()
        .filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" ")])
}

/// The motherboard's side: which slots exist and what is in them.
fn memory_slots() -> Option<Device> {
    let (list, u) = dimms();
    if list.is_empty() { return None; }
    let mut e = Device::new("Memory slots");
    let mut n = 0;
    for d in &list {
        if d.size > 0 {
            n += 1;
            e.add(&d.slot, module_name(n, d));
        } else {
            e.add(&d.slot, tr("Empty"));
        }
    }
    e.add_opt("Maximum capacity", u.get("MEMORY_ARRAY_MAX_CAPACITY").and_then(|s| s.parse().ok()).map(gib_whole));
    e.add_opt("Error correction", u.get("MEMORY_ARRAY_EC_TYPE").cloned());
    Some(e)
}

fn memory() -> Section {
    let m = meminfo();
    let total = m.get("MemTotal").copied().unwrap_or(0);
    // Same name as the section, so it shows as the section's own page rather than a sub-item.
    let mut e = Device::new("Memory");
    e.add("Available to the system", gib(total));
    e.add("Swap", match m.get("SwapTotal") { Some(0) | None => tr("None").into(), Some(s) => gib(*s) });
    let (list, _) = dimms();
    let mut devices = vec![];
    let (mut installed, mut kind, mut speed) = (0u64, String::new(), String::new());
    for d in list.iter().filter(|d| d.size > 0) {
        let f = |k: &str| d.field.get(k).cloned();
        installed += d.size;
        let mut e = Device::new(module_name(devices.len() + 1, d));
        e.add("Size", gib_whole(d.size));
        e.add("Installed in", d.slot.as_str());
        if d.pos.is_some() { e.add_opt("Slot name in BIOS", d.bios_name.clone()); }
        e.add_opt("Type", f("TYPE"));
        e.add_opt("Form factor", f("FORM_FACTOR"));
        e.add_opt("Manufacturer", f("MANUFACTURER"));
        e.add_opt("Part number", f("PART_NUMBER"));
        e.add_opt("Rated speed", f("SPEED_MTS").map(|s| format!("{s} MT/s")));
        e.add_opt("Running at", f("CONFIGURED_SPEED_MTS").map(|s| format!("{s} MT/s")));
        e.add_opt("Voltage", f("CONFIGURED_VOLTAGE").map(|s| format!("{} V", s.trim_end_matches([' ', 'V']).replace('.', dec()))));
        e.add_opt("Rank", f("RANK"));
        e.private("Serial number", f("SERIAL_NUMBER"));
        kind = f("TYPE").unwrap_or_default();
        speed = f("CONFIGURED_SPEED_MTS").or(f("SPEED_MTS")).map(|s| format!("-{s}")).unwrap_or_default();
        devices.push(e);
    }
    let (used, count) = (devices.len(), list.len());
    let summary = if used > 0 {
        e.add("Installed", gib_whole(installed));
        e.add("Slots in use", trf("{} of {}", &[&used, &count]));
        trf("{} {}{} ({} of {} slots)", &[&gib_whole(installed), &kind, &speed, &used, &count])
    } else {
        e.add("Memory modules", tr("Not reported by the system. Try: sudo dmidecode -t memory"));
        gib(total)
    };
    devices.insert(0, e);
    Section { name: tr("Memory").into(), summary, devices }
}

// ───────────────────────── PCI and graphics ─────────────────────────

struct Pci { path: PathBuf, address: String, class: u32, vendor: u16, device: u16 }

fn pci_list() -> Vec<Pci> {
    let mut v = dir(path("/sys/bus/pci/devices"));
    v.sort();
    v.into_iter().filter_map(|p| Some(Pci {
        address: name(&p),
        class: read_hex(p.join("class"))?,
        vendor: read_hex(p.join("vendor"))? as u16,
        device: read_hex(p.join("device"))? as u16,
        path: p,
    })).collect()
}
/// "Realtek Semiconductor Co., Ltd." → "Realtek".
fn short_vendor(n: &str) -> String {
    let mut n = n.to_string();
    for x in [", Inc.", " Inc.", " Co., Ltd.", " Co.,Ltd.", " Ltd.", " Corporation", " Corp.", " Semiconductor", " Technology", " Electronics", " International"] {
        n = n.replace(x, "");
    }
    n.trim_end_matches([',', ' ']).to_string()
}

fn vendor_name(id: u16) -> String {
    let n = pci_ids::Vendor::from_id(id).map(|v| v.name().to_string()).unwrap_or(format!("{} {id:04x}", tr("Vendor")));
    // The short form in brackets is the familiar one: "Advanced Micro Devices, Inc. [AMD/ATI]".
    match (n.find('['), n.find(']')) {
        (Some(a), Some(b)) if a < b => n[a + 1..b].to_string(),
        _ => short_vendor(&n),
    }
}
impl Pci {
    fn device_name(&self) -> String {
        pci_ids::Device::from_vid_pid(self.vendor, self.device).map(|d| d.name().to_string())
            .unwrap_or(format!("{} {:04x}:{:04x}", tr("Unknown device"), self.vendor, self.device))
    }
    fn class_name(&self) -> String {
        let (k, u) = ((self.class >> 16) as u8, (self.class >> 8) as u8);
        pci_ids::Subclass::from_cid_sid(k, u).map(|s| s.name().to_string())
            .or(pci_ids::Class::from_id(k).map(|c| c.name().to_string()))
            .unwrap_or(tr("Other").into())
    }
    fn driver(&self) -> Option<String> {
        link_name(self.path.join("driver"))
    }
    fn common_fields(&self, e: &mut Device) {
        e.add("Manufacturer", vendor_name(self.vendor));
        e.add("Driver", self.driver().unwrap_or(tr("No driver loaded").into()));
        e.add_opt("PCIe link", link(&self.path));
        e.add("PCI address", self.address.as_str());
        e.add("Device ID", format!("{:04x}:{:04x}", self.vendor, self.device));
    }
}
fn link(p: &Path) -> Option<String> {
    let one = |which: &str| {
        let s = read(p.join(format!("{which}_link_speed")))?;
        let b = read(p.join(format!("{which}_link_width")))?;
        let generation = match s.split(' ').next()? {
            "2.5" => 1, "5.0" | "5" => 2, "8.0" | "8" => 3, "16.0" | "16" => 4, "32.0" | "32" => 5, "64.0" | "64" => 6,
            _ => return None,
        };
        (b != "0" && b != "255").then(|| format!("PCIe {generation}.0 x{b}"))
    };
    let (now, max) = (one("current")?, one("max"));
    Some(match max { Some(m) if m != now => trf("{} now (max {})", &[&now, &m]), _ => now })
}

/// Live values for every NVIDIA card. One call serves both the sensors and the Usage page.
const NVIDIA_LIVE: &str = "name,temperature.gpu,utilization.gpu,power.draw,fan.speed,memory.used,clocks.gr,memory.total";

fn nvidia_live() -> Vec<Vec<String>> {
    static CACHE: std::sync::Mutex<Option<(std::time::Instant, Vec<Vec<String>>)>> = std::sync::Mutex::new(None);
    let Ok(mut c) = CACHE.lock() else { return nvidia_smi(NVIDIA_LIVE) };
    if let Some((t, v)) = c.as_ref() && t.elapsed().as_millis() < 800 { return v.clone(); }
    let v = nvidia_smi(NVIDIA_LIVE);
    *c = Some((std::time::Instant::now(), v.clone()));
    v
}

fn nvidia_smi(fields: &str) -> Vec<Vec<String>> {
    if !path("/proc/driver/nvidia").exists() { return vec![]; }
    std::process::Command::new("nvidia-smi")
        .args([&format!("--query-gpu={fields}"), "--format=csv,noheader,nounits"]).output().ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).lines()
            .map(|l| l.split(',').map(|s| s.trim().to_string()).collect()).collect())
        .unwrap_or_default()
}

fn graphics() -> Section {
    let nv = nvidia_smi("pci.bus_id,name,memory.total,driver_version,vbios_version");
    let mut devices = vec![];
    for p in pci_list().iter().filter(|p| p.class >> 16 == 3) {
        let card = p.address.split_once(':').map(|x| x.1.to_lowercase()).unwrap_or_default();
        let n = nv.iter().find(|r| r.len() == 5 && r[0].to_lowercase().ends_with(&card));
        let mut e = Device::new(n.map(|r| r[1].clone()).unwrap_or_else(|| {
            let d = p.device_name();
            let d = match (d.find('['), d.rfind(']')) { (Some(a), Some(b)) if a < b => d[a + 1..b].to_string(), _ => d };
            let l = vendor_name(p.vendor);
            format!("{} {d}", l.split('/').next().unwrap_or(&l))
        }));
        e.add("Chip", p.device_name());
        if let Some(r) = n {
            e.add_opt("Graphics memory", r[2].parse::<u64>().ok().map(|m| gib(m << 20)));
            e.add("Driver version", r[3].as_str());
            e.add("VBIOS", r[4].as_str());
        }
        e.add_opt("Graphics memory", read_num(p.path.join("mem_info_vram_total")).map(gib));
        e.add_opt("VBIOS", read(p.path.join("vbios_version")));
        p.common_fields(&mut e);
        devices.push(e);
    }
    let summary = devices.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join(", ");
    Section { name: tr("Graphics").into(), summary, devices }
}

fn pci() -> Section {
    let devices: Vec<Device> = pci_list().iter().map(|p| {
        let mut e = Device::new(format!("{} {}", vendor_name(p.vendor), p.device_name()));
        e.add("Type", p.class_name());
        p.common_fields(&mut e);
        e
    }).collect();
    Section { name: tr("PCI devices").into(), summary: trf("{} devices", &[&devices.len()]), devices }
}

// ───────────────────────── Displays ─────────────────────────

struct Edid { name: Option<String>, maker: String, cm: (u8, u8), year: u32, mode: Option<String>, serial: Option<String> }

fn edid(b: &[u8]) -> Option<Edid> {
    if b.len() < 128 || b[..8] != [0, 255, 255, 255, 255, 255, 255, 0] { return None; }
    let id = u16::from_be_bytes([b[8], b[9]]);
    let maker = [10, 5, 0].iter().map(|s| (((id >> s) & 31) as u8 + 64) as char).collect();
    let text = |t: u8| (0..4).map(|i| &b[54 + i * 18..72 + i * 18])
        .find(|d| d[..3] == [0, 0, 0] && d[3] == t)
        .map(|d| String::from_utf8_lossy(&d[5..]).split('\n').next().unwrap_or("").trim().to_string())
        .filter(|s| !s.is_empty());
    let d = &b[54..72];
    let clock = u16::from_le_bytes([d[0], d[1]]) as f64 * 10_000.0;
    let par = |low: usize, high: usize| (d[low] as u32 | ((d[high] as u32 >> 4) << 8), d[low + 1] as u32 | ((d[high] as u32 & 15) << 8));
    let ((ha, hb), (va, vb)) = (par(2, 4), par(5, 7));
    let mode = (clock > 0.0 && ha > 0 && va > 0)
        .then(|| trf("{} × {} at {} Hz", &[&ha, &va, &(clock / ((ha + hb) * (va + vb)) as f64).round()]));
    Some(Edid { name: text(0xFC).or(text(0xFE)), maker, cm: (b[21], b[22]), year: b[17] as u32 + 1990, mode, serial: text(0xFF) })
}

fn displays() -> Section {
    let mut devices = vec![];
    for p in dir(path("/sys/class/drm")) {
        if read(p.join("status")).as_deref() != Some("connected") { continue; }
        let n = name(&p);
        let port = n.split_once('-').map(|x| x.1.to_string()).unwrap_or(n);
        let ed = fs::read(p.join("edid")).ok().and_then(|b| edid(&b));
        let mut e = Device::new(ed.as_ref().and_then(|e| e.name.clone()).unwrap_or(trf("Display on {}", &[&port])));
        e.add("Connection", port);
        if let Some(d) = ed {
            e.add("Manufacturer code", d.maker);
            e.add_opt("Preferred resolution", d.mode);
            if d.cm.0 > 0 && d.cm.1 > 0 {
                let t = (d.cm.0 as f64).hypot(d.cm.1 as f64) / 2.54;
                e.add("Size", trf("{} inch ({} × {} cm)", &[&format!("{t:.1}").replace('.', dec()), &d.cm.0, &d.cm.1]));
            }
            e.add("Year of manufacture", d.year.to_string());
            e.private("Serial number", d.serial);
        }
        devices.push(e);
    }
    let summary = devices.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join(", ");
    Section { name: tr("Displays").into(), summary, devices }
}

// ───────────────────────── Storage ─────────────────────────

fn fs_space(mount_point: &str) -> Option<(u64, u64)> {
    let c = std::ffi::CString::new(mount_point).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: c is a valid C string and s is valid, writable memory.
    (unsafe { libc::statvfs(c.as_ptr(), &mut s) } == 0)
        .then(|| (s.f_blocks as u64 * s.f_frsize as u64, s.f_bavail as u64 * s.f_frsize as u64))
}

/// The maker from a disk's model string, which is often only a part number.
fn disk_maker(model: &str) -> Option<String> {
    let m = model.to_uppercase();
    let known = [("CT", "Crucial"), ("WDC", "WD"), ("WD", "WD"), ("ST", "Seagate"), ("KINGSTON", "Kingston"),
        ("SAMSUNG", "Samsung"), ("CRUCIAL", "Crucial"), ("SANDISK", "SanDisk"), ("TOSHIBA", "Toshiba"),
        ("HGST", "HGST"), ("INTEL", "Intel"), ("MICRON", "Micron"), ("SK HYNIX", "SK hynix"), ("HYNIX", "SK hynix"),
        ("CORSAIR", "Corsair"), ("SEAGATE", "Seagate"), ("ADATA", "ADATA"), ("TEAM", "Team"), ("LEXAR", "Lexar"),
        ("PNY", "PNY"), ("SABRENT", "Sabrent"), ("PATRIOT", "Patriot"), ("KIOXIA", "Kioxia"), ("HITACHI", "Hitachi")];
    known.iter().find(|(p, _)| m.starts_with(p) && (p.len() > 3 || m[p.len()..].starts_with(|c: char| c.is_ascii_digit() || c == ' ')))
        .map(|(_, n)| n.to_string())
}

/// "SATA port 3" or "USB" for disks that are not NVMe.
fn connection(p: &Path, bus: Option<&str>) -> Option<String> {
    if bus == Some("usb") { return Some("USB".into()); }
    let real = fs::canonicalize(p.join("device")).ok()?;
    let port = real.iter().filter_map(|c| c.to_str()?.strip_prefix("ata")?.parse::<u32>().ok()).last()?;
    Some(trf("SATA port {}", &[&port]))
}

fn storage() -> Section {
    let mounts: Vec<(String, String, String)> = read(path("/proc/mounts")).unwrap_or_default().lines()
        .filter_map(|l| {
            let mut d = l.split(' ');
            Some((d.next()?.strip_prefix("/dev/")?.to_string(), d.next()?.replace("\\040", " "), d.next()?.to_string()))
        }).collect();
    let mut devices = vec![];
    let mut summary = vec![];
    for p in dir(path("/sys/block")) {
        let n = name(&p);
        if ["loop", "ram", "zram", "dm-", "md", "nbd"].iter().any(|x| n.starts_with(x)) { continue; }
        let size = read_num::<u64>(p.join("size")).unwrap_or(0) * 512;
        let optical = n.starts_with("sr");
        if size == 0 && !optical { continue; } // empty card reader
        let u = read(p.join("dev")).map(|d| udev(&format!("b{d}"))).unwrap_or_default();
        let model = read(p.join("device/model")).or(u.get("ID_MODEL").map(|m| m.replace('_', " "))).unwrap_or(n.clone());
        let nvme = n.starts_with("nvme");
        let bus = u.get("ID_BUS").map(String::as_str);
        let kind = tr(if optical { "Optical drive" }
            else if nvme { "NVMe SSD" }
            else if bus == Some("usb") { "USB storage" }
            else if n.starts_with("mmcblk") { "Memory card / eMMC" }
            else if n.starts_with("vd") || n.starts_with("xvd") { "Virtual disk" }
            else if read(p.join("queue/rotational")).as_deref() == Some("0") { "SSD (SATA/SAS)" }
            else { "Hard disk" });
        let short = tr(if optical { "Optical drive" } else if nvme { "NVMe" } else if bus == Some("usb") { "USB" }
            else if n.starts_with("mmcblk") { "Memory card" } else if n.starts_with("vd") || n.starts_with("xvd") { "Virtual disk" }
            else if read(p.join("queue/rotational")).as_deref() == Some("0") { "SSD" } else { "HDD" });
        let maker = disk_maker(&model);
        let label = [maker.unwrap_or_default(), if optical { String::new() } else { gb(size) }, short.to_string()]
            .into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ");
        let mut e = Device::new(format!("{n}: {label}"));
        e.add("Model", model.as_str());
        e.add("Type", kind);
        e.add_opt("Connected to", if nvme { link(&p.join("device/device")) }
            else { connection(&p, bus) });
        if !optical {
            e.add("Size", format!("{} ({})", gb(size), gib(size)));
            summary.push(format!("{} {kind}", gb(size)));
        }
        e.add("Device file", format!("/dev/{n}"));
        e.add_opt("Rotation speed", u.get("ID_ATA_ROTATION_RATE_RPM").filter(|r| *r != "0").map(|r| format!("{r} RPM")));
        e.add_opt("Firmware", read(p.join("device/firmware_rev")).or(read(p.join("device/rev"))));
        e.private("Serial number", read(p.join("device/serial")).or(u.get("ID_SERIAL_SHORT").cloned()));
        let parts = dir(&p).into_iter().filter(|d| d.join("partition").exists()).map(|d| (name(&d), d));
        for (d, ds) in parts.chain([(n.clone(), p.clone())]) {
            // Encrypted disk/LVM: follow "holders" to the mounted dm device.
            let mut names = vec![d.clone()];
            for h in dir(ds.join("holders")) {
                names.extend(read(h.join("dm/name")).map(|m| format!("mapper/{m}")));
                for h2 in dir(h.join("holders")) {
                    names.extend(read(h2.join("dm/name")).map(|m| format!("mapper/{m}")));
                }
            }
            let hit = mounts.iter().filter(|m| names.contains(&m.0))
                .find(|m| !m.1.starts_with("/snap") && !m.1.starts_with("/var/snap"));
            let s = read_num::<u64>(ds.join("size")).unwrap_or(0) * 512;
            match hit {
                Some((_, mount_point, fs)) => {
                    let free = fs_space(mount_point).map(|(t, l)| trf(", {} free of {}", &[&gib(l), &gib(t)])).unwrap_or_default();
                    e.add(&d, format!("{mount_point} ({fs}){free}"));
                }
                None if d != n => {
                    let t = read(ds.join("dev")).map(|d| udev(&format!("b{d}")))
                        .and_then(|u| u.get("ID_FS_TYPE").cloned()).map(|t| format!(", {t}")).unwrap_or_default();
                    e.add(&d, trf("{}{}, not mounted", &[&gib(s), &t]));
                }
                None => {}
            }
        }
        devices.push(e);
    }
    let mut grouped: Vec<(String, usize)> = vec![];
    for k in summary {
        match grouped.iter_mut().find(|l| l.0 == k) { Some(l) => l.1 += 1, None => grouped.push((k, 1)) }
    }
    let summary = grouped.into_iter().map(|(k, n)| if n > 1 { format!("{n} × {k}") } else { k }).collect::<Vec<_>>().join(" + ");
    Section { name: tr("Storage").into(), summary, devices }
}

// ───────────────────────── Network, audio, battery, USB ─────────────────────────

fn network() -> Section {
    let address = if root().is_empty() { if_addrs::get_if_addrs().unwrap_or_default() } else { vec![] };
    let mut devices = vec![];
    let mut summary = vec![];
    for p in dir(path("/sys/class/net")) {
        let n = name(&p);
        if !p.join("device").exists() { continue; } // physical adapters only
        let wireless = p.join("wireless").exists() || p.join("phy80211").exists();
        let kind = if wireless { tr("Wireless (Wi-Fi)") } else { tr("Wired") };
        let d = p.join("device");
        let model = read_hex(d.join("vendor")).zip(read_hex(d.join("device")))
            .and_then(|(v, e)| pci_ids::Device::from_vid_pid(v as u16, e as u16)
                .map(|e| format!("{} {}", vendor_name(v as u16), e.name())))
            // USB adapters: the product name is on the device above the interface.
            .or_else(|| read(fs::canonicalize(&d).ok()?.parent()?.join("product")));
        let mut e = Device::new(model.unwrap_or(trf("{} network adapter", &[&kind])));
        e.add("Type", kind);
        e.add("Interface", n.as_str());
        let up = read(p.join("operstate")).as_deref() == Some("up");
        e.add("Status", tr(if up { "Connected" } else { "Not connected" }));
        let speed = read_num::<i64>(p.join("speed")).filter(|f| *f > 0 && up)
            .map(|f| if f >= 1000 { format!("{} Gbit/s", f as f64 / 1000.0).replace('.', dec()) } else { format!("{f} Mbit/s") });
        e.add_opt("Speed", speed.clone());
        for a in address.iter().filter(|a| a.name == n) {
            match a.ip() {
                std::net::IpAddr::V4(i) => e.private("IPv4", Some(i.to_string())),
                std::net::IpAddr::V6(i) if i.segments()[0] & 0xffc0 != 0xfe80 => e.private("IPv6", Some(i.to_string())),
                _ => {}
            }
        }
        e.private("MAC address", read(p.join("address")));
        e.add_opt("Driver", link_name(d.join("driver")));
        e.add_opt("PCIe link", link(&d));
        if up {
            summary.push(format!("{kind}{}", speed.map(|f| format!(" {f}")).unwrap_or_default()));
        }
        devices.push(e);
    }
    let summary = if summary.is_empty() { tr("Not connected").into() } else { summary.join(", ") };
    Section { name: tr("Network").into(), summary, devices }
}

fn audio() -> Section {
    let t = read(path("/proc/asound/cards")).unwrap_or_default();
    let lines: Vec<&str> = t.lines().collect();
    let mut devices = vec![];
    for l in lines.chunks(2) {
        let Some((nr, rest)) = l[0].split_once('[') else { continue };
        let Some((_, r)) = rest.split_once("]: ") else { continue };
        let (driver_name, n) = r.split_once(" - ").unwrap_or(("", r));
        let card = path(&format!("/proc/asound/card{}", nr.trim()));
        let mut e = Device::new(n.trim());
        e.add("Audio driver", driver_name);
        let codec: Vec<String> = dir(&card).iter().filter(|p| name(p).starts_with("codec#"))
            .filter_map(|p| read(p)?.lines().next()?.strip_prefix("Codec: ").map(String::from)).collect();
        e.add("Audio codec", codec.join(", "));
        e.add_opt("Details", l.get(1).map(|s| s.trim().to_string()));
        devices.push(e);
    }
    let summary = devices.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join(", ");
    Section { name: tr("Audio").into(), summary, devices }
}

fn battery() -> Section {
    let mut devices = vec![];
    let mut summary = String::new();
    for p in dir(path("/sys/class/power_supply")) {
        if read(p.join("type")).as_deref() != Some("Battery") || read(p.join("scope")).as_deref() == Some("Device") { continue; }
        let f = |k: &str| read(p.join(k));
        let mut e = Device::new(f("model_name").unwrap_or(name(&p)));
        e.add_opt("Manufacturer", f("manufacturer"));
        e.add_opt("Charge level", f("capacity").map(|c| format!("{c} %")));
        e.add_opt("Status", f("status").map(|s| match s.as_str() {
            "Charging" => tr("Charging").into(), "Discharging" => tr("Discharging").into(), "Full" => tr("Fully charged").into(),
            "Not charging" => tr("Not charging").into(), _ => s,
        }));
        e.add_opt("Chemistry", f("technology"));
        for (pre, en) in [("energy", "Wh"), ("charge", "Ah")] {
            let (Some(full), Some(new)) = (read_num::<f64>(p.join(format!("{pre}_full"))),
                read_num::<f64>(p.join(format!("{pre}_full_design")))) else { continue };
            if new <= 0.0 { continue; }
            e.add("Capacity now / new", format!("{:.1} / {:.1} {en}", full / 1e6, new / 1e6).replace('.', dec()));
            e.add("Battery health", format!("{:.0} %", full / new * 100.0));
            summary = trf("{} % of original capacity", &[&(full / new * 100.0).round()]);
            break;
        }
        e.add_opt("Charge cycles", f("cycle_count").filter(|c| c != "0"));
        e.private("Serial number", f("serial_number"));
        devices.push(e);
    }
    Section { name: tr("Battery").into(), summary, devices }
}

fn usb() -> Section {
    let mut devices = vec![];
    for p in dir(path("/sys/bus/usb/devices")) {
        let (Some(v), Some(d)) = (read_hex(p.join("idVendor")), read_hex(p.join("idProduct"))) else { continue };
        if v == 0x1d6b { continue; } // the kernel's own root hubs
        let (v, d) = (v as u16, d as u16);
        let maker = read(p.join("manufacturer")).or(usb_ids::Vendor::from_id(v).map(|v| v.name().to_string()));
        let n = read(p.join("product")).or(usb_ids::Device::from_vid_pid(v, d).map(|d| d.name().to_string()));
        let mut e = Device::new(n.unwrap_or(format!("{} {v:04x}:{d:04x}", tr("USB device"))));
        e.add_opt("Manufacturer", maker);
        e.add_opt("Speed", read(p.join("speed")).map(|s| match s.as_str() {
            "1.5" | "12" => format!("{s} Mbit/s (USB 1.1)"),
            "480" => "480 Mbit/s (USB 2.0)".into(),
            _ => s.parse::<f64>().map(|f| trf("{} Gbit/s (USB 3 or newer)", &[&(f / 1000.0)])).unwrap_or(s),
        }));
        e.add_opt("Max current", read(p.join("bMaxPower")));
        e.add("Port", name(&p));
        e.add("Device ID", format!("{v:04x}:{d:04x}"));
        e.private("Serial number", read(p.join("serial")));
        devices.push(e);
    }
    Section { name: tr("USB devices").into(), summary: trf("{} devices", &[&devices.len()]), devices }
}

// ───────────────────────── Sensors ─────────────────────────

#[derive(Default)]
pub struct Sensors {
    previous_cpu: HashMap<String, (u64, u64)>,
}

fn chip_name(p: &Path) -> String {
    let n = read(p.join("name")).unwrap_or_default();
    let model = read(p.join("device/model"));
    match n.as_str() {
        "coretemp" | "k10temp" | "zenpower" => format!("{} ({n})", tr("Processor")),
        "nvme" | "drivetemp" => {
            let blocks = dir(p.join("device/block")).first().map(|b| name(b));
            let file = blocks.or(link_name(p.join("device"))).unwrap_or_default();
            format!("{} {file}: {}", tr("Disk"), model.unwrap_or(n))
        }
        "amdgpu" | "nouveau" | "radeon" | "i915" | "xe" => format!("{} ({n})", tr("Graphics")),
        "spd5118" | "jc42" => {
            // I2C addresses 0x50-0x57 are memory modules 1-8.
            let address = link_name(p.join("device")).and_then(|l| u32::from_str_radix(l.rsplit('-').next()?, 16).ok());
            match address { Some(a @ 0x50..=0x57) => format!("{} {}", tr("Memory module"), a - 0x4f), _ => tr("Memory module").into() }
        }
        x if x.starts_with("r8169") => tr("Network adapter (Realtek)").into(),
        "acpitz" => format!("{} (ACPI)", tr("Motherboard")),
        "iwlwifi_1" | "mt7921_phy0" | "mt7925_phy0" => format!("Wi-Fi ({n})"),
        x if ["nct", "it8", "w83", "f71", "asus", "gigabyte"].iter().any(|s| x.starts_with(s)) => format!("{} ({n})", tr("Motherboard")),
        x if x.starts_with("BAT") => format!("{} ({n})", tr("Battery")),
        _ => n,
    }
}

impl Sensors {
    pub fn read(&mut self) -> Vec<Reading> {
        let mut out = vec![];
        self.load(&mut out);
        let mut new = |g: &str, n: &str, v: f64, e: &'static str, gr: Option<f64>| out.push(Reading {
            group: tr(g).into(), name: tr(n).into(), value: v, unit: e, limit: gr,
        });

        let m = meminfo();
        if let (Some(&t), Some(&l)) = (m.get("MemTotal"), m.get("MemAvailable")) {
            new("Load", "Memory in use", (t.saturating_sub(l)) as f64 / (1u64 << 30) as f64, "GiB", None);
            new("Load", "Memory", t.saturating_sub(l) as f64 / t as f64 * 100.0, "%", None);
        }
        let mut seen: HashMap<String, usize> = HashMap::new();
        for p in dir(path("/sys/class/hwmon")) {
            let mut g = chip_name(&p);
            let nr = seen.entry(g.clone()).or_insert(0);
            *nr += 1;
            if *nr > 1 { g = format!("{g} #{nr}"); }
            for f in dir(&p) {
                let file = name(&f);
                // power uses _average on some chips (AMD cards among others)
                let Some(id) = file.strip_suffix("_input")
                    .or(file.strip_suffix("_average").filter(|i| !p.join(format!("{i}_input")).exists())) else { continue };
                let (kind, number) = id.split_at(id.find(|c: char| c.is_ascii_digit()).unwrap_or(id.len()));
                let (scale, unit, std) = match kind {
                    "temp" => (1e3, "°C", "Temperature"), "fan" => (1.0, "RPM", "Fan"),
                    "in" => (1e3, "V", "Voltage"), "power" => (1e6, "W", "Power"),
                    "curr" => (1e3, "A", "Current"), "freq" => (1e6, "MHz", "Frequency"), _ => continue,
                };
                let Some(v) = read_num::<f64>(&f).map(|v| v / scale) else { continue };
                // Unconnected probes typically report -128, 0 or 255 °C.
                if kind == "temp" && (v <= -40.0 || v == 0.0 || v >= 200.0) { continue; }
                let label = read(p.join(format!("{id}_label"))).unwrap_or(format!("{} {number}", tr(std)));
                let gr = (kind == "temp").then(|| ["crit", "max"].iter()
                    .find_map(|k| read_num::<f64>(p.join(format!("{id}_{k}")))).map(|g| g / 1e3)
                    .filter(|g| *g > 30.0 && *g < 150.0)).flatten();
                new(&g, &label, v, unit, gr);
            }
        }
        for p in pci_list().iter().filter(|p| p.class >> 16 == 3) {
            let g = format!("{} ({})", tr("Graphics"), p.driver().unwrap_or_default());
            if let Some(v) = read_num(p.path.join("gpu_busy_percent")) { new(&g, "Load", v, "%", None); }
            if let Some(v) = read_num::<f64>(p.path.join("mem_info_vram_used")) {
                new(&g, "Graphics memory in use", v / (1u64 << 30) as f64, "GiB", None);
            }
        }
        if let Some(w) = crate::elevate::cpu_power() { new("Processor", "Power", w, "W", None); }
        for r in nvidia_live() {
            let g = format!("{}: {}", tr("Graphics"), r[0]);
            for (i, n, e, s) in [(1, "Temperature", "°C", 1.0), (2, "Load", "%", 1.0), (3, "Power", "W", 1.0),
                (4, "Fan", "%", 1.0), (5, "Graphics memory in use", "GiB", 1024.0), (6, "Clock speed", "MHz", 1.0)] {
                if let Some(v) = r.get(i).and_then(|v| v.parse::<f64>().ok()) { new(&g, n, v / s, e, None); }
            }
        }
        // Merge groups that arrived in several passes, otherwise keeping the order.
        let mut order: Vec<String> = vec![];
        for a in &out { if !order.contains(&a.group) { order.push(a.group.clone()); } }
        // Long per-thread lists go last.
        out.sort_by_key(|a| (a.group == tr(THREAD_LOAD) || a.group == tr(THREAD_FREQ), order.iter().position(|g| *g == a.group)));
        out
    }

    fn load(&mut self, out: &mut Vec<Reading>) {
        let mut frequencies = vec![];
        for l in read(path("/proc/stat")).unwrap_or_default().lines().filter(|l| l.starts_with("cpu")) {
            let mut d = l.split_whitespace();
            let k = d.next().unwrap_or("").to_string();
            let t: Vec<u64> = d.take(8).filter_map(|x| x.parse().ok()).collect();
            if t.len() < 5 { continue; }
            let (total, free) = (t.iter().sum::<u64>(), t[3] + t[4]);
            let nr = k.trim_start_matches("cpu").to_string();
            if let Some((ft, fl)) = self.previous_cpu.insert(k, (total, free)) {
                let dt = total.saturating_sub(ft);
                if dt > 0 {
                    let v = 100.0 * (1.0 - free.saturating_sub(fl) as f64 / dt as f64);
                    out.push(Reading { group: tr(if nr.is_empty() { "Load" } else { THREAD_LOAD }).into(), unit: "%", limit: None, value: v.clamp(0.0, 100.0),
                        name: if nr.is_empty() { tr("Processor").into() } else { trf("Thread {}", &[&nr]) } });
                }
            }
            if nr.is_empty() { continue; }
            if let Some(f) = read_num::<f64>(path(&format!("/sys/devices/system/cpu/cpu{nr}/cpufreq/scaling_cur_freq"))) {
                frequencies.push(Reading { group: tr(THREAD_FREQ).into(), name: trf("Thread {}", &[&nr]),
                    value: f / 1e3, unit: "MHz", limit: None });
            }
        }
        out.extend(frequencies);
    }
}

// ───────────────────────── Usage ─────────────────────────

/// Byte counters from the previous second, to turn them into rates.
#[derive(Default)]
pub struct Usage {
    disks: HashMap<String, (u64, u64)>,
    nets: HashMap<String, (u64, u64)>,
    procs: HashMap<u32, u64>,
    cpu_total: u64,
    last: Option<std::time::Instant>,
}

impl Usage {
    /// Reading every process costs a little, so it is done only while the page is shown.
    pub fn read(&mut self, processes: bool) -> UsageSnapshot {
        let now = std::time::Instant::now();
        let secs = self.last.map(|t| now.duration_since(t).as_secs_f64()).filter(|s| *s > 0.05);
        self.last = Some(now);
        let m = meminfo();
        let g = |k: &str| m.get(k).copied().unwrap_or(0);
        let mut u = UsageSnapshot {
            mem_total: g("MemTotal"),
            mem_used: g("MemTotal").saturating_sub(g("MemAvailable")),
            mem_cache: (g("Cached") + g("Buffers") + g("SReclaimable")).saturating_sub(g("Shmem")),
            mem_free: g("MemFree"),
            swap_total: g("SwapTotal"),
            swap_used: g("SwapTotal").saturating_sub(g("SwapFree")),
            ..Default::default()
        };
        // Disks: sectors of 512 bytes, whole disks only.
        let wanted: Vec<String> = dir(path("/sys/block")).iter().map(|p| name(p))
            .filter(|n| !["loop", "ram", "zram", "dm-", "md", "nbd", "sr"].iter().any(|x| n.starts_with(x))).collect();
        for l in read(path("/proc/diskstats")).unwrap_or_default().lines() {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() < 10 || !wanted.iter().any(|w| w == f[2]) { continue; }
            let (r, w) = (f[5].parse::<u64>().unwrap_or(0) * 512, f[9].parse::<u64>().unwrap_or(0) * 512);
            let before = self.disks.insert(f[2].to_string(), (r, w));
            let model = read(path(&format!("/sys/block/{}/device/model", f[2])));
            let label = model.as_deref().map(|m| disk_maker(m).unwrap_or(m.to_string())).unwrap_or_default();
            let (rr, ww) = match (before, secs) {
                (Some((pr, pw)), Some(s)) => (r.saturating_sub(pr) as f64 / s, w.saturating_sub(pw) as f64 / s),
                _ => (0.0, 0.0),
            };
            u.disks.push(DiskIo { name: format!("{} {label}", f[2]).trim().to_string(), read: rr, write: ww });
        }
        let mut seen = vec![];
        for l in read(path("/proc/mounts")).unwrap_or_default().lines() {
            let mut d = l.split(' ');
            let (Some(dev), Some(mp)) = (d.next(), d.next()) else { continue };
            if !dev.starts_with("/dev/") || mp.starts_with("/snap") || mp.starts_with("/var/snap") || seen.contains(&dev) { continue; }
            seen.push(dev);
            let mp = mp.replace("\\040", " ");
            if let Some((t, f)) = fs_space(&mp).filter(|(t, _)| *t > 1 << 30) { u.filesystems.push((mp, t, f)); }
        }
        for l in read(path("/proc/net/dev")).unwrap_or_default().lines().skip(2) {
            let Some((n, rest)) = l.split_once(':') else { continue };
            let n = n.trim();
            if !path(&format!("/sys/class/net/{n}/device")).exists() { continue; }
            let f: Vec<u64> = rest.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            if f.len() < 9 { continue; }
            let before = self.nets.insert(n.to_string(), (f[0], f[8]));
            let (d, up) = match (before, secs) {
                (Some((pd, pu)), Some(s)) => (f[0].saturating_sub(pd) as f64 / s, f[8].saturating_sub(pu) as f64 / s),
                _ => (0.0, 0.0),
            };
            u.nets.push(NetIo { name: n.to_string(), down: d, up });
        }
        for p in pci_list().iter().filter(|p| p.class >> 16 == 3) {
            if let Some(t) = read_num::<u64>(p.path.join("mem_info_vram_total")) {
                u.vram_total.push((format!("{} ({})", tr("Graphics"), p.driver().unwrap_or_default()), t));
            }
        }
        for r in nvidia_live() {
            if let (Some(n), Some(t)) = (r.first(), r.get(7).and_then(|t| t.parse::<u64>().ok())) {
                u.vram_total.push((format!("{}: {n}", tr("Graphics")), t << 20));
            }
        }
        if processes { u.processes = self.processes(); }
        u
    }

    fn processes(&mut self) -> Vec<Process> {
        let total: u64 = read(path("/proc/stat")).and_then(|s| s.lines().next().map(|l|
            l.split_whitespace().skip(1).take(8).filter_map(|x| x.parse::<u64>().ok()).sum())).unwrap_or(0);
        let dt = total.saturating_sub(self.cpu_total);
        self.cpu_total = total;
        // SAFETY: sysconf has no preconditions.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as u64;
        let mut seen = HashMap::new();
        let mut out = vec![];
        for p in dir(path("/proc")) {
            let Ok(pid) = name(&p).parse::<u32>() else { continue };
            let Some(stat) = read(p.join("stat")) else { continue };
            let Some((head, rest)) = stat.rsplit_once(')') else { continue };
            let comm = head.split_once('(').map(|x| x.1).unwrap_or("").to_string();
            let f: Vec<&str> = rest.split_whitespace().collect();
            let ticks = f.get(11).zip(f.get(12)).and_then(|(a, b)| Some(a.parse::<u64>().ok()? + b.parse::<u64>().ok()?)).unwrap_or(0);
            let rss = read(p.join("statm")).and_then(|s| s.split_whitespace().nth(1)?.parse::<u64>().ok()).unwrap_or(0) * page;
            let cpu = match self.procs.get(&pid) {
                Some(prev) if dt > 0 => ticks.saturating_sub(*prev) as f64 / dt as f64 * 100.0,
                _ => 0.0,
            };
            seen.insert(pid, ticks);
            if rss > 0 { out.push(Process { name: comm, cpu, memory: rss }); }
        }
        self.procs = seen;
        out.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.memory.cmp(&a.memory)));
        out.truncate(5);
        out
    }
}

/// Runs as root when started through pkexec. Reads only the processor's energy counters,
/// takes no input from the window and stops when the window closes its end of the pipe.
pub fn helper() {
    use std::io::{Read, Write};
    std::thread::spawn(|| {
        let mut b = [0u8; 64];
        loop {
            if matches!(std::io::stdin().read(&mut b), Ok(0) | Err(_)) { std::process::exit(0); }
        }
    });
    let zones: Vec<(String, PathBuf)> = dir(path("/sys/class/powercap")).into_iter()
        .filter(|p| { let n = name(p); n.matches(':').count() == 1 && read(p.join("energy_uj")).is_some() })
        .filter_map(|p| Some((read(p.join("name"))?, p))).collect();
    let mut out = std::io::stdout();
    if zones.is_empty() {
        let _ = writeln!(out, "error Not-available-on-this-machine");
        return;
    }
    let mut prev: HashMap<String, (std::time::Instant, u64)> = HashMap::new();
    loop {
        for (n, p) in &zones {
            let (Some(e), max) = (read_num::<u64>(p.join("energy_uj")), read_num::<u64>(p.join("max_energy_range_uj"))) else { continue };
            let now = std::time::Instant::now();
            if let Some((t, pe)) = prev.insert(n.clone(), (now, e)) {
                // The counter wraps around at max_energy_range_uj.
                let d = if e >= pe { e - pe } else { max.unwrap_or(0).saturating_sub(pe) + e };
                let w = d as f64 / 1e6 / now.duration_since(t).as_secs_f64();
                if writeln!(out, "power {n} {w:.2}").is_err() { std::process::exit(0); }
            }
        }
        let _ = out.flush();
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

// ───────────────────────── Hints ─────────────────────────

/// Two modules placed so they lose bandwidth or stability. Only when the BIOS names the channels.
fn memory_hints() -> Vec<Hint> {
    let (list, _) = dimms();
    let used: Vec<&Dimm> = list.iter().filter(|d| d.size > 0).collect();
    let Some(pos) = used.iter().map(|d| d.pos).collect::<Option<Vec<_>>>() else { return vec![] };
    if pos.len() != 2 { return vec![]; }
    let mut channels: Vec<char> = list.iter().filter_map(|d| Some(d.pos?.0)).collect();
    channels.sort();
    channels.dedup();
    let (a, b) = (&used[0].slot, &used[1].slot);
    if pos[0].0 == pos[1].0 && channels.len() > 1 {
        return vec![Hint { text: trf("Both memory modules sit in channel {} ({} and {}), so the memory runs in single channel at about half the bandwidth. Move one of them to the other channel. The motherboard manual shows which slot.", &[&pos[0].0, a, b]), command: None }];
    }
    // The last slot in each channel ends the trace; most boards want two modules there.
    let last = |c: char| list.iter().filter_map(|d| d.pos).filter(|p| p.0 == c).map(|p| p.1).max();
    let best: Vec<String> = pos.iter().filter_map(|p| last(p.0).map(|n| format!("{}{n}", p.0))).collect();
    if pos.iter().zip(&best).any(|(p, b)| format!("{}{}", p.0, p.1) != *b) {
        return vec![Hint { text: trf("The memory modules sit in {} and {}. Most motherboards recommend {} and {} for two modules, which gives more stable memory, especially at high speeds. Check the motherboard manual.", &[a, b, &best[0], &best[1]]), command: None }];
    }
    vec![]
}

/// Missing drivers. Empty when all is well, so the user is not nagged.
pub fn hints() -> Vec<Hint> {
    let virtual_machine = read(path("/proc/cpuinfo")).is_some_and(|c| c.lines()
        .find(|l| l.starts_with("flags")).is_some_and(|l| l.split(' ').any(|f| f == "hypervisor")));
    if virtual_machine { return vec![]; }
    let os = read(path("/etc/os-release")).unwrap_or_default();
    let ubuntu = os.lines().any(|l| (l.starts_with("ID=") || l.starts_with("ID_LIKE=")) && l.contains("ubuntu"));
    let mut out = vec![];
    for p in pci_list() {
        let driver = p.driver();
        let (class, name) = ((p.class >> 16) as u8, p.device_name());
        if class == 3 && p.vendor == 0x10de && matches!(driver.as_deref(), None | Some("nouveau")) {
            let text = if driver.is_none() { "No graphics driver is loaded for {}." }
                else { "{} uses the basic nouveau driver. NVIDIA's own driver gives better performance and more sensors." };
            out.push(Hint { text: trf(text, &[&name]),
                command: ubuntu.then(|| "sudo apt install ubuntu-drivers-common && sudo ubuntu-drivers install".into()) });
        } else if driver.is_none() && class == 3 {
            out.push(Hint { text: trf("No graphics driver is loaded for {}.", &[&name]), command: None });
        } else if driver.is_none() && p.class >> 8 == 0x0200 || driver.is_none() && p.class >> 8 == 0x0280 {
            out.push(Hint { text: trf("No network driver is loaded for {}.", &[&name]), command: None });
        }
    }
    out.extend(memory_hints());
    // Laptops rarely expose such a chip, so only desktops get this one.
    let battery = dir(path("/sys/class/power_supply")).iter().any(|p| name(p).starts_with("BAT"));
    let board_chip = dir(path("/sys/class/hwmon")).iter().filter_map(|p| read(p.join("name")))
        .any(|n| ["nct", "it8", "w83", "f71"].iter().any(|s| n.starts_with(s)));
    if !battery && !board_chip {
        let maker = read(path("/sys/class/dmi/id/board_vendor")).unwrap_or_default().to_lowercase();
        // Gigabyte boards mostly use ITE chips, the other big makers mostly Nuvoton.
        let module = if maker.contains("gigabyte") { "it87" } else { "nct6775" };
        out.push(Hint {
            text: tr("Fans and voltages are missing: the driver for the motherboard's sensor chip is not loaded. This often helps:").into(),
            command: Some(format!("sudo modprobe {module}")),
        });
    }
    out
}

#[cfg(test)]
mod test {
    use super::*;
    #[test]
    fn board_slot_names() {
        let s = |l: &str, b: &str| board_slot(Some(&l.to_string()), Some(&b.to_string()));
        assert_eq!(s("DIMM 1", "P0 CHANNEL A"), Some(('A', 2)));
        assert_eq!(s("DIMM 0", "P0 CHANNEL B"), Some(('B', 1)));
        assert_eq!(s("ChannelA-DIMM0", "BANK 0"), None);
    }
    #[test]
    fn lists() {
        assert_eq!(count_in_list("0-7,16"), 9);
        assert!(natural("cpu2") < natural("cpu10"));
        assert!(natural("temp1_input") < natural("temp12_input"));
    }
    #[test]
    fn placeholder_text_is_removed() {
        assert!(genuine("To Be Filled By O.E.M.".into()).is_none());
        assert!(genuine("B650 TOMAHAWK".into()).is_some());
    }
    #[test]
    fn edid_1080p() {
        let mut b = vec![0u8; 128];
        b[..8].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0]);
        b[8..10].copy_from_slice(&[0x10, 0xAC]); // DEL
        b[17] = 30; b[21] = 53; b[22] = 30;
        // 148.5 MHz, 1920+280 × 1080+45
        b[54..62].copy_from_slice(&[0x02, 0x3A, 0x80, 0x18, 0x71, 0x38, 0x2D, 0x40]);
        b[75] = 0xFC;
        b[77..90].copy_from_slice(b"DELL U2419H\n ");
        let e = edid(&b).unwrap();
        assert_eq!((e.maker.as_str(), e.name.as_deref(), e.mode.as_deref(), e.year),
            ("DEL", Some("DELL U2419H"), Some("1920 × 1080 at 60 Hz"), 2020));
    }
}
