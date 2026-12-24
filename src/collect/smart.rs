//! What a disk says about its own health, read from the raw bytes it answers with.
//! NVMe disks have one standard log. SATA disks have a table of numbered attributes, where each
//! maker decides what some of the numbers mean.
use std::collections::BTreeMap;

/// The key is one of: temp (°C), used (percent of the rated life), spare and spare-min (percent),
/// hours, starts, written (bytes), cuts (sudden power losses), errors, reallocated, pending,
/// uncorrectable, alarms (the NVMe warning bits).
pub type Health = BTreeMap<String, f64>;

fn put(h: &mut Health, key: &str, v: f64) {
    h.insert(key.to_string(), v);
}

/// The NVMe SMART / Health Information log (log page 2).
pub fn nvme(b: &[u8]) -> Option<Health> {
    // The counters are 128 bits; the low 64 are far more than any disk reaches.
    let big = |at: usize| Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?) as f64);
    let kelvin = u16::from_le_bytes([*b.get(1)?, *b.get(2)?]);
    // A log of only zeros is a driver that answers without knowing.
    if b.len() < 176 || kelvin == 0 && b.iter().all(|x| *x == 0) { return None; }
    let mut h = Health::new();
    put(&mut h, "alarms", b[0] as f64);
    let t = kelvin as f64 - 273.0;
    if (1.0..=150.0).contains(&t) { put(&mut h, "temp", t); }
    put(&mut h, "spare", b[3] as f64);
    put(&mut h, "spare-min", b[4] as f64);
    put(&mut h, "used", b[5] as f64);
    // One unit is 1000 blocks of 512 bytes.
    put(&mut h, "written", big(48)? * 512_000.0);
    put(&mut h, "starts", big(112)?);
    put(&mut h, "hours", big(128)?);
    put(&mut h, "cuts", big(144)?);
    put(&mut h, "errors", big(160)?);
    Some(h)
}

/// The SATA attribute table: 30 entries of 12 bytes after a two-byte version.
pub fn sata(b: &[u8], model: &str) -> Option<Health> {
    if b.len() < 362 { return None; }
    let table: BTreeMap<u8, (u8, u64)> = b[2..362].chunks_exact(12).filter(|e| e[0] != 0)
        .map(|e| (e[0], (e[3], e[5..11].iter().rev().fold(0u64, |n, x| n << 8 | *x as u64)))).collect();
    if table.is_empty() { return None; }
    let raw = |id: u8, bits: u32| table.get(&id).map(|(_, r)| (r & ((1u64 << bits) - 1)) as f64);
    let mut h = Health::new();
    // The higher bytes of some raw values hold other things, such as the lowest and highest temperature.
    if let Some(t) = raw(194, 8).or(raw(190, 8)).filter(|t| (1.0..=120.0).contains(t)) { put(&mut h, "temp", t); }
    for (key, id, bits) in [("hours", 9, 24), ("starts", 12, 32), ("reallocated", 5, 16), ("pending", 197, 32), ("uncorrectable", 198, 32)] {
        if let Some(v) = raw(id, bits) { put(&mut h, key, v); }
    }
    let m = model.to_uppercase();
    let crucial = m.contains("CRUCIAL") || m.contains("MICRON") || m.starts_with("CT") && m.contains("SSD");
    let (samsung, kingston, intel) = (m.contains("SAMSUNG") && m.contains("SSD"), m.contains("KINGSTON"), m.contains("INTEL"));
    // These count down from 100 as the disk wears. Other makers use the same numbers for other things.
    let left = if crucial { Some(202) } else if samsung { Some(177) } else if kingston { Some(231) } else if intel { Some(233) } else { None };
    if let Some((left, _)) = left.and_then(|id| table.get(&id)).filter(|(v, _)| (0..=100).contains(v)) {
        put(&mut h, "used", 100.0 - *left as f64);
    }
    let written = if crucial { raw(246, 48) } else if samsung { raw(241, 48) } else { None };
    if let Some(blocks) = written { put(&mut h, "written", blocks * 512.0); }
    if let Some(n) = raw(174, 32).filter(|_| crucial || kingston) { put(&mut h, "cuts", n); }
    Some(h)
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Verdict {
    Good,
    /// The rated life is almost used up.
    Worn,
    /// The disk has lost data, or says that it is failing.
    Failing,
}

pub fn verdict(h: &Health, solid_state: bool) -> Verdict {
    let v = |k: &str| h.get(k).copied().unwrap_or(0.0);
    // Alarm bits: 1 spare capacity low, 4 unreliable, 8 read-only. Bit 2 is only the temperature.
    if v("alarms") as u8 & (1 | 4 | 8) != 0 { return Verdict::Failing; }
    // On SSDs these two are not trusted: Crucial MX500 reports a pending sector that comes and goes by itself.
    if !solid_state && (v("pending") > 0.0 || v("uncorrectable") > 0.0) { return Verdict::Failing; }
    if v("used") >= 90.0 { Verdict::Worn } else { Verdict::Good }
}

#[cfg(test)]
mod test {
    use super::*;

    fn nvme_log() -> Vec<u8> {
        let mut b = vec![0u8; 512];
        b[1..3].copy_from_slice(&(273u16 + 41).to_le_bytes());
        (b[3], b[4], b[5]) = (100, 10, 3);
        for (at, v) in [(48, 2_000_000u64), (112, 900), (128, 12_000), (144, 17), (160, 0)] {
            b[at..at + 8].copy_from_slice(&v.to_le_bytes());
        }
        b
    }

    #[test]
    fn nvme_values() {
        let h = nvme(&nvme_log()).unwrap();
        for (k, v) in [("temp", 41.0), ("spare", 100.0), ("used", 3.0), ("written", 1.024e12), ("starts", 900.0), ("hours", 12_000.0), ("cuts", 17.0)] {
            assert_eq!(h[k], v, "{k}");
        }
        assert_eq!(verdict(&h, true), Verdict::Good);
        assert!(nvme(&[0; 512]).is_none());
        assert!(nvme(&[]).is_none());
    }

    #[test]
    fn nvme_warnings() {
        let mut b = nvme_log();
        b[0] = 2; // too warm right now, not a failing disk
        assert_eq!(verdict(&nvme(&b).unwrap(), true), Verdict::Good);
        b[0] = 4;
        assert_eq!(verdict(&nvme(&b).unwrap(), true), Verdict::Failing);
        (b[0], b[5]) = (0, 104);
        assert_eq!(verdict(&nvme(&b).unwrap(), true), Verdict::Worn);
    }

    fn table(entries: &[(u8, u8, u64)]) -> Vec<u8> {
        let mut b = vec![0u8; 512];
        for (i, (id, value, raw)) in entries.iter().enumerate() {
            let at = 2 + i * 12;
            (b[at], b[at + 3]) = (*id, *value);
            b[at + 5..at + 11].copy_from_slice(&raw.to_le_bytes()[..6]);
        }
        b
    }

    #[test]
    fn crucial_ssd() {
        // The temperature also carries the lowest and highest so far in its upper bytes.
        let b = table(&[(5, 100, 0), (9, 100, 20_000), (12, 100, 500), (174, 100, 40), (194, 66, 0x0038_0011_0022), (197, 100, 1), (202, 92, 8), (246, 100, 1 << 31)]);
        let h = sata(&b, "CT1000MX500SSD1").unwrap();
        for (k, v) in [("temp", 34.0), ("hours", 20_000.0), ("used", 8.0), ("cuts", 40.0), ("written", 1_099_511_627_776.0)] {
            assert_eq!(h[k], v, "{k}");
        }
        assert_eq!(verdict(&h, true), Verdict::Good);
    }

    #[test]
    fn hard_disk() {
        // Attribute 202 means something else here, so it must not be shown as wear.
        let h = sata(&table(&[(9, 50, 40_000), (194, 110, 37), (197, 200, 8), (202, 60, 5)]), "WDC WD40EZRZ").unwrap();
        assert_eq!(h.get("used"), None);
        assert_eq!(verdict(&h, false), Verdict::Failing);
        assert!(sata(&[0; 512], "x").is_none());
    }
}
