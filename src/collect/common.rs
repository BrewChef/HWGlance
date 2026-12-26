//! Logic shared by the collectors of every operating system.
use crate::lang::trf;
use crate::model::Hint;

/// Vendors often leave placeholder text in the BIOS.
pub fn genuine(s: String) -> Option<String> {
    let l = s.trim().to_lowercase();
    let junk = ["to be filled by o.e.m.", "default string", "system product name",
        "system manufacturer", "system version", "system serial number", "not specified",
        "not applicable", "none", "unknown", "n/a", "o.e.m.", "x.x", "0123456789", "123456789"];
    (!l.is_empty() && !junk.contains(&l.as_str())).then_some(s)
}

pub fn duration(secs: f64) -> String {
    let m = (secs / 60.0) as u64;
    let (d, t, m) = (m / 1440, m / 60 % 24, m % 60);
    match (d, t) {
        (0, 0) => trf("{} min", &[&m]),
        (0, _) => trf("{} h {} min", &[&t, &m]),
        _ => trf("{} d {} h {} min", &[&d, &t, &m]),
    }
}

/// "DIMM 1" + "P0 CHANNEL A" → ('A', 2), printed as A2: the name on the board itself.
/// Asus, MSI, Gigabyte and ASRock number the slots in each channel this way.
pub fn board_slot(locator: Option<&String>, bank: Option<&String>) -> Option<(char, u32)> {
    let n: u32 = locator?.trim().strip_prefix("DIMM")?.trim().parse().ok()?;
    let c = bank?.to_uppercase().split("CHANNEL").nth(1)?.trim().chars().next()?;
    c.is_ascii_alphabetic().then_some((c, n + 1))
}

/// "DIMM 0" + "P0 CHANNEL A" → "DIMM 0 / Channel A". Other vendors' labels pass through.
pub fn slot_label(locator: Option<String>, bank: Option<String>) -> Option<String> {
    let bank = bank.map(|b| {
        let b = b.split_once(' ').filter(|(p, _)| p.len() <= 3 && p.starts_with('P') && p[1..].chars().all(|c| c.is_ascii_digit()))
            .map(|(_, rest)| rest.to_string()).unwrap_or(b);
        b.replace("CHANNEL", "Channel")
    });
    let l = [locator, bank].into_iter().flatten().collect::<Vec<_>>().join(" / ");
    (!l.is_empty()).then_some(l)
}

/// "Realtek Semiconductor Co., Ltd." → "Realtek".
pub fn short_vendor(n: &str) -> String {
    let mut n = n.to_string();
    for x in [", Inc.", " Inc.", " Co., Ltd.", " Co.,Ltd.", " Ltd.", " Corporation", " Corp.", " Semiconductor", " Technology", " Electronics", " International"] {
        n = n.replace(x, "");
    }
    n.trim_end_matches([',', ' ']).to_string()
}

/// The maker from a disk's model string, which is often only a part number.
pub fn disk_maker(model: &str) -> Option<String> {
    let m = model.to_uppercase();
    let known = [("CT", "Crucial"), ("WDC", "WD"), ("WD", "WD"), ("ST", "Seagate"), ("KINGSTON", "Kingston"),
        ("SAMSUNG", "Samsung"), ("CRUCIAL", "Crucial"), ("SANDISK", "SanDisk"), ("TOSHIBA", "Toshiba"),
        ("HGST", "HGST"), ("INTEL", "Intel"), ("MICRON", "Micron"), ("SK HYNIX", "SK hynix"), ("HYNIX", "SK hynix"),
        ("CORSAIR", "Corsair"), ("SEAGATE", "Seagate"), ("ADATA", "ADATA"), ("TEAM", "Team"), ("LEXAR", "Lexar"),
        ("PNY", "PNY"), ("SABRENT", "Sabrent"), ("PATRIOT", "Patriot"), ("KIOXIA", "Kioxia"), ("HITACHI", "Hitachi")];
    known.iter().find(|(p, _)| m.starts_with(p) && (p.len() > 3 || m[p.len()..].starts_with(|c: char| c.is_ascii_digit() || c == ' ')))
        .map(|(_, n)| n.to_string())
}

/// Live values for every NVIDIA card. One call serves both the sensors and the Usage page.
pub const NVIDIA_LIVE: &str = "name,temperature.gpu,utilization.gpu,power.draw,fan.speed,memory.used,clocks.gr,memory.total";

/// `present` is false when the system shows no NVIDIA driver, so nothing is started.
pub fn nvidia_live(present: bool) -> Vec<Vec<String>> {
    if !present { return vec![]; }
    static CACHE: std::sync::Mutex<Option<(std::time::Instant, Vec<Vec<String>>)>> = std::sync::Mutex::new(None);
    let Ok(mut c) = CACHE.lock() else { return nvidia_smi(NVIDIA_LIVE) };
    if let Some((t, v)) = c.as_ref() && t.elapsed().as_millis() < 800 { return v.clone(); }
    let v = nvidia_smi(NVIDIA_LIVE);
    *c = Some((std::time::Instant::now(), v.clone()));
    v
}

pub fn nvidia_smi(fields: &str) -> Vec<Vec<String>> {
    let mut cmd = std::process::Command::new("nvidia-smi");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flashing every second
    }
    cmd.args([&format!("--query-gpu={fields}"), "--format=csv,noheader,nounits"]).output().ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).lines()
            .map(|l| l.split(',').map(|s| s.trim().to_string()).collect()).collect())
        .unwrap_or_default()
}

/// One memory slot: its board name (A2), channel and number, and whether a module sits in it.
pub struct SlotInfo { pub slot: String, pub pos: Option<(char, u32)>, pub used: bool }

/// Two modules placed so they lose bandwidth or stability. Only when the BIOS names the channels.
pub fn memory_hints(list: &[SlotInfo]) -> Vec<Hint> {
    let used: Vec<&SlotInfo> = list.iter().filter(|d| d.used).collect();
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

/// The app's own usage: (memory in bytes, percent of the whole CPU).
#[cfg(not(target_os = "linux"))]
#[derive(Default)]
pub struct SelfUsage {
    sys: Option<sysinfo::System>,
}

#[cfg(not(target_os = "linux"))]
impl SelfUsage {
    pub fn read(&mut self) -> Option<(u64, f64)> {
        let pid = sysinfo::get_current_pid().ok()?;
        if self.sys.is_none() { self.sys = sysinfo::System::new().ok(); }
        let sys = self.sys.as_mut()?;
        sys.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
        let p = sys.process(pid)?;
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
        Some((p.memory(), p.cpu_usage() as f64 / cores))
    }
}

/// The five programs that use the processor the most, as a share of the whole processor.
#[cfg(not(target_os = "linux"))]
pub fn most_active(sys: &sysinfo::System) -> Vec<crate::model::Process> {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
    let mut list: Vec<crate::model::Process> = sys.processes().values()
        .filter(|p| p.memory() > 0)
        .map(|p| crate::model::Process { name: p.name().to_string_lossy().trim_end_matches(".exe").to_string(), cpu: p.cpu_usage() as f64 / cores, memory: p.memory() })
        .collect();
    list.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.memory.cmp(&a.memory)));
    list.truncate(5);
    list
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
    fn placeholder_text_is_removed() {
        assert!(genuine("To Be Filled By O.E.M.".into()).is_none());
        assert!(genuine("B650 TOMAHAWK".into()).is_some());
    }
}
