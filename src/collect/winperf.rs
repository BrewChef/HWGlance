//! Windows performance counters (PDH) and the list of graphics adapters (DXGI).
//! Both are what Task Manager uses, and neither needs administrator rights or a driver.
use std::collections::HashMap;
use std::sync::OnceLock;
use windows_sys::Win32::System::Performance::*;

/// Lets "% Processor Performance" go above 100 when the processor boosts.
const NOCAP100: u32 = 0x8000;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// # Safety
/// `p` must be null or point to a NUL-terminated UTF-16 string.
unsafe fn from_wide(p: *const u16) -> String {
    if p.is_null() { return String::new(); }
    let mut n = 0;
    // SAFETY: the caller promises a terminating NUL.
    while unsafe { *p.add(n) } != 0 { n += 1; }
    // SAFETY: the n characters before the NUL are readable.
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n) })
}

/// One PDH query with a fixed set of counters, sampled once per call to `sample`.
pub struct Pdh {
    query: PDH_HQUERY,
    counters: Vec<PDH_HCOUNTER>,
}

// SAFETY: PDH handles are not tied to the thread that made them, and we only use them from one thread at a time.
unsafe impl Send for Pdh {}

impl Pdh {
    /// Counter paths use English names, so they work in every Windows language.
    pub fn new(paths: &[&str]) -> Option<Self> {
        let mut query = std::ptr::null_mut();
        // SAFETY: a null data source means "live data"; query receives the handle.
        if unsafe { PdhOpenQueryW(std::ptr::null(), 0, &mut query) } != 0 { return None; }
        let counters = paths.iter().map(|p| {
            let mut h = std::ptr::null_mut();
            let w = wide(p);
            // SAFETY: w is NUL-terminated and outlives the call; a counter that does not exist just fails.
            if unsafe { PdhAddEnglishCounterW(query, w.as_ptr(), 0, &mut h) } == 0 { h } else { std::ptr::null_mut() }
        }).collect();
        // Rates are differences, so take the first sample now.
        // SAFETY: query is a valid handle.
        unsafe { PdhCollectQueryData(query) };
        Some(Self { query, counters })
    }

    pub fn sample(&mut self) {
        // SAFETY: query is a valid handle until drop.
        unsafe { PdhCollectQueryData(self.query) };
    }

    /// A counter with a single value, such as one of the Memory counters.
    pub fn value(&self, i: usize) -> Option<f64> {
        let &h = self.counters.get(i).filter(|h| !h.is_null())?;
        let mut v = PDH_FMT_COUNTERVALUE::default();
        // SAFETY: v is a valid place for the result; the type pointer may be null.
        if unsafe { PdhGetFormattedCounterValue(h, PDH_FMT_DOUBLE, std::ptr::null_mut(), &mut v) } != 0 { return None; }
        if v.CStatus != PDH_CSTATUS_VALID_DATA && v.CStatus != PDH_CSTATUS_NEW_DATA { return None; }
        // SAFETY: PDH_FMT_DOUBLE fills doubleValue.
        Some(unsafe { v.Anonymous.doubleValue })
    }

    /// Every instance of counter number `i` as (instance name, value).
    pub fn values(&self, i: usize) -> Vec<(String, f64)> {
        let Some(&h) = self.counters.get(i).filter(|h| !h.is_null()) else { return vec![] };
        let fmt = PDH_FMT_DOUBLE | NOCAP100;
        // Instances come and go (one per program using the graphics card), so the size can change between calls.
        for _ in 0..3 {
            let (mut size, mut count) = (0u32, 0u32);
            // SAFETY: a null buffer asks only for the size.
            let r = unsafe { PdhGetFormattedCounterArrayW(h, fmt, &mut size, &mut count, std::ptr::null_mut()) };
            if r != PDH_MORE_DATA || size == 0 { return vec![]; }
            let mut buf = vec![0u64; (size as usize).div_ceil(8)]; // u64 keeps the items aligned
            let items = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            // SAFETY: buf holds at least `size` bytes, as PDH asked for.
            let r = unsafe { PdhGetFormattedCounterArrayW(h, fmt, &mut size, &mut count, items) };
            if r == PDH_MORE_DATA { continue; }
            if r != 0 { return vec![]; }
            // SAFETY: PDH wrote `count` items at the start of buf; their names point into buf too.
            let items = unsafe { std::slice::from_raw_parts(items, count as usize) };
            return items.iter()
                .filter(|it| it.FmtValue.CStatus == PDH_CSTATUS_VALID_DATA || it.FmtValue.CStatus == PDH_CSTATUS_NEW_DATA)
                // SAFETY: PDH_FMT_DOUBLE fills doubleValue; szName is NUL-terminated.
                .map(|it| (unsafe { from_wide(it.szName) }, unsafe { it.FmtValue.Anonymous.doubleValue }))
                .collect();
        }
        vec![]
    }
}

impl Drop for Pdh {
    fn drop(&mut self) {
        // SAFETY: closing also frees the counters; the handle is not used again.
        unsafe { PdhCloseQuery(self.query) };
    }
}

// ───────────────────────── Memory ─────────────────────────

/// Standby memory is what Windows keeps as a cache: files and programs it can hand back at once.
pub const MEM_STANDBY: [&str; 3] = [
    r"\Memory\Standby Cache Core Bytes",
    r"\Memory\Standby Cache Normal Priority Bytes",
    r"\Memory\Standby Cache Reserve Bytes",
];
/// Memory holding nothing at all.
pub const MEM_FREE: &str = r"\Memory\Free & Zero Page List Bytes";

// ───────────────────────── Processor ─────────────────────────

pub const CPU_PERF: &str = r"\Processor Information(*)\% Processor Performance";
pub const CPU_FREQ: &str = r"\Processor Information(*)\Processor Frequency";

/// The real clock of each thread in MHz: the rated frequency times how hard the processor is working right now.
pub fn cpu_mhz(p: &Pdh, perf: usize, freq: usize) -> Vec<f64> {
    let rated: HashMap<String, f64> = p.values(freq).into_iter().collect();
    let mut v: Vec<((u32, u32), f64)> = p.values(perf).into_iter().filter_map(|(n, pct)| {
        // Instances are "group,number"; the "_Total" ones are skipped.
        let (g, c) = n.split_once(',')?;
        Some(((g.parse().ok()?, c.parse().ok()?), rated.get(&n)? * pct / 100.0))
    }).collect();
    v.sort_by_key(|(k, _)| *k);
    v.into_iter().map(|(_, m)| m).collect()
}

// ───────────────────────── Graphics ─────────────────────────

pub const GPU_ENGINE: &str = r"\GPU Engine(*)\Utilization Percentage";
pub const GPU_DEDICATED: &str = r"\GPU Adapter Memory(*)\Dedicated Usage";
pub const GPU_SHARED: &str = r"\GPU Adapter Memory(*)\Shared Usage";

pub const NVIDIA: u32 = 0x10DE;
const MICROSOFT: u32 = 0x1414;

pub struct Adapter {
    pub name: String,
    pub vendor: u32,
    luid: (u32, u32),
    dedicated: u64,
    shared: u64,
}

impl Adapter {
    /// Built into the processor: it borrows ordinary memory, as Task Manager also counts it.
    fn integrated(&self) -> bool {
        self.dedicated < 512 << 20
    }
    pub fn memory_total(&self) -> u64 {
        if self.integrated() { self.dedicated + self.shared } else { self.dedicated }
    }
}

/// The real graphics adapters, read once.
pub fn adapters() -> &'static [Adapter] {
    static LIST: OnceLock<Vec<Adapter>> = OnceLock::new();
    LIST.get_or_init(dxgi)
}

fn dxgi() -> Vec<Adapter> {
    use windows::Win32::Graphics::Dxgi::*;
    // SAFETY: plain COM calls; the interfaces release themselves when dropped.
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else { return vec![] };
    let mut out: Vec<Adapter> = vec![];
    for i in 0.. {
        // SAFETY: EnumAdapters1 fails when i is past the last adapter.
        let Ok(a) = (unsafe { factory.EnumAdapters1(i) }) else { break };
        // SAFETY: as above.
        let Ok(d) = (unsafe { a.GetDesc1() }) else { continue };
        // Skip software rendering and Microsoft's stand-in adapters (no driver, or a virtual machine): Task Manager hides them too.
        if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 || d.VendorId == MICROSOFT { continue; }
        let luid = (d.AdapterLuid.HighPart as u32, d.AdapterLuid.LowPart);
        if out.iter().any(|x| x.luid == luid) { continue; }
        let n = d.Description.iter().position(|c| *c == 0).unwrap_or(d.Description.len());
        out.push(Adapter {
            name: String::from_utf16_lossy(&d.Description[..n]).trim().to_string(),
            vendor: d.VendorId,
            luid,
            dedicated: d.DedicatedVideoMemory as u64,
            shared: d.SharedSystemMemory as u64,
        });
    }
    out
}

/// "…luid_0x00000000_0x0000D1B5_…" → (0, 0xD1B5)
fn luid_of(name: &str) -> Option<(u32, u32)> {
    let rest = &name[name.find("luid_0x")? + 7..];
    let (high, rest) = rest.split_once("_0x")?;
    Some((u32::from_str_radix(high, 16).ok()?, u32::from_str_radix(rest.get(..8)?, 16).ok()?))
}

pub struct GpuNow {
    pub adapter: &'static Adapter,
    pub load: f64,
    pub used: u64,
}

/// Load is the busiest engine type (3D, video, copy …), summed over programs: the figure Task Manager shows.
pub fn gpus(p: &Pdh, engine: usize, dedicated: usize, shared: usize) -> Vec<GpuNow> {
    let mut load: HashMap<((u32, u32), String), f64> = HashMap::new();
    for (n, v) in p.values(engine) {
        if let Some(l) = luid_of(&n) {
            let kind = n.rsplit_once("engtype_").map_or("", |x| x.1).to_string();
            *load.entry((l, kind)).or_default() += v;
        }
    }
    let sum = |i| {
        let mut m: HashMap<(u32, u32), u64> = HashMap::new();
        for (n, v) in p.values(i) {
            if let Some(l) = luid_of(&n) { *m.entry(l).or_default() += v as u64; }
        }
        m
    };
    let (ded, shr) = (sum(dedicated), sum(shared));
    adapters().iter().map(|a| GpuNow {
        adapter: a,
        load: load.iter().filter(|((l, _), _)| *l == a.luid).map(|(_, v)| *v).fold(0.0, f64::max).min(100.0),
        used: ded.get(&a.luid).copied().unwrap_or(0) + if a.integrated() { shr.get(&a.luid).copied().unwrap_or(0) } else { 0 },
    }).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn luid_from_instance_name() {
        assert_eq!(super::luid_of("pid_1234_luid_0x00000000_0x0000D1B5_phys_0_eng_0_engtype_3D"), Some((0, 0xD1B5)));
        assert_eq!(super::luid_of("luid_0x00000001_0x0000ABCD_phys_0"), Some((1, 0xABCD)));
        assert_eq!(super::luid_of("_Total"), None);
    }
}
