//! Leser /proc, /sys og udev-databasen. Krever verken root eller andre programmer
//! (unntatt nvidia-smi for NVIDIA-kort, hvis det finnes).
use crate::modell::*;
use pci_ids::FromId as _;
use usb_ids::FromId as _;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

/// MASKINBLIKK_ROT peker til et annet rottre ved testing.
fn rot() -> String {
    std::env::var("MASKINBLIKK_ROT").unwrap_or_default()
}
fn sti(p: &str) -> PathBuf {
    PathBuf::from(format!("{}{p}", rot()))
}
fn les(p: impl AsRef<Path>) -> Option<String> {
    let b = fs::read(p).ok()?;
    let s = String::from_utf8_lossy(&b).trim_matches(['\0', ' ', '\n', '\t']).to_string();
    (!s.is_empty()).then_some(s)
}
fn les_tall<T: std::str::FromStr>(p: impl AsRef<Path>) -> Option<T> {
    les(p)?.parse().ok()
}
fn les_hex(p: impl AsRef<Path>) -> Option<u32> {
    u32::from_str_radix(les(p)?.trim_start_matches("0x"), 16).ok()
}
/// Innholdet i en mappe, sortert med tall i riktig rekkefølge (cpu2 før cpu10).
fn mappe(p: impl AsRef<Path>) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> =
        fs::read_dir(p).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    v.sort_by_key(|p| naturlig(&navn(p)));
    v
}
fn naturlig(s: &str) -> Vec<(String, u64)> {
    let mut ut = vec![];
    let (mut t, mut n) = (String::new(), String::new());
    for c in s.chars() {
        if c.is_ascii_digit() {
            n.push(c);
        } else {
            if !n.is_empty() {
                ut.push((std::mem::take(&mut t), n.parse().unwrap_or(0)));
                n.clear();
            }
            t.push(c);
        }
    }
    ut.push((t, n.parse().unwrap_or(0)));
    ut
}
fn navn(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}
fn lenkenavn(p: impl AsRef<Path>) -> Option<String> {
    fs::read_link(p).ok().map(|l| navn(&l))
}
fn udev(id: &str) -> HashMap<String, String> {
    les(sti(&format!("/run/udev/data/{id}")))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix("E:")?.split_once('='))
        .map(|(k, v)| (k.to_string(), v.trim().to_string()))
        .collect()
}
/// Produsentene lar ofte malteksten stå igjen i BIOS.
fn ekte(s: String) -> Option<String> {
    let l = s.trim().to_lowercase();
    let tull = ["to be filled by o.e.m.", "default string", "system product name",
        "system manufacturer", "system version", "system serial number", "not specified",
        "not applicable", "none", "unknown", "n/a", "o.e.m.", "x.x", "0123456789", "123456789"];
    (!l.is_empty() && !tull.contains(&l.as_str())).then_some(s)
}

pub fn samle() -> Vec<Seksjon> {
    vec![
        system(), prosessor(), hovedkort(), minne(), grafikk(), skjermer(), lagring(),
        nettverk(), lyd(), batteri(), usb(), pci(),
    ]
    .into_iter()
    .filter(|s| !s.enheter.is_empty())
    .collect()
}

// ───────────────────────── System ─────────────────────────

fn varighet(sek: f64) -> String {
    let m = (sek / 60.0) as u64;
    let (d, t, m) = (m / 1440, m / 60 % 24, m % 60);
    match (d, t) {
        (0, 0) => format!("{m} min"),
        (0, _) => format!("{t} t {m} min"),
        _ => format!("{d} d {t} t {m} min"),
    }
}

pub fn oppetid() -> Option<String> {
    les(sti("/proc/uptime"))?.split(' ').next()?.parse().ok().map(varighet)
}

/// Lokal (dato, klokkeslett).
pub fn klokke() -> Option<(String, String)> {
    // SAFETY: tm er gyldig, skrivbart minne, og localtime_r er trådsikker.
    let t = unsafe {
        let nå = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&nå, &mut tm).is_null() { return None; }
        tm
    };
    Some((format!("{:02}.{:02}.{}", t.tm_mday, t.tm_mon + 1, t.tm_year + 1900),
        format!("{:02}:{:02}:{:02}", t.tm_hour, t.tm_min, t.tm_sec)))
}

/// Appens eget forbruk: (minne i byte, prosent av hele prosessoren).
#[derive(Default)]
pub struct Egen {
    forrige: Option<(std::time::Instant, f64)>,
}
impl Egen {
    pub fn les(&mut self) -> Option<(u64, f64)> {
        // PSS: delte biblioteker regnes forholdsmessig mellom programmene som bruker dem.
        let pss: u64 = les("/proc/self/smaps_rollup")?.lines()
            .find_map(|l| l.strip_prefix("Pss:")?.trim().strip_suffix(" kB")?.trim().parse().ok())?;
        let stat = les("/proc/self/stat")?;
        // Felt 14-17: egen tid pluss avsluttede underprosesser (nvidia-smi).
        let tikk: f64 = stat.rsplit_once(')')?.1.split_whitespace().skip(11).take(4)
            .filter_map(|x| x.parse::<f64>().ok()).sum();
        // SAFETY: sysconf har ingen forutsetninger.
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64;
        let (na, sek) = (std::time::Instant::now(), tikk / hz);
        let kjerner = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
        let cpu = self.forrige.map_or(0.0, |(t, s)|
            (sek - s) / na.duration_since(t).as_secs_f64().max(0.001) / kjerner * 100.0);
        self.forrige = Some((na, sek));
        Some((pss * 1024, cpu))
    }
}

fn system() -> Seksjon {
    let os = les(sti("/etc/os-release")).unwrap_or_default();
    let osfelt = |k: &str| {
        os.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).map(|v| v.trim_matches('"').to_string())
    };
    let dist = osfelt("PRETTY_NAME").unwrap_or("Linux".into());
    let mut e = Enhet::ny("System");
    e.med("Distribusjon", &dist);
    e.kanskje("Kjerne", les(sti("/proc/sys/kernel/osrelease")));
    e.med("Arkitektur", std::env::consts::ARCH);
    e.kanskje("Maskinnavn", les(sti("/proc/sys/kernel/hostname")));
    let miljo = std::env::var("XDG_CURRENT_DESKTOP").ok();
    e.kanskje("Skrivebord", miljo);
    e.kanskje("Skjermprotokoll", std::env::var("XDG_SESSION_TYPE").ok().filter(|t| t != "tty"));
    e.med("Oppstart", if sti("/sys/firmware/efi").exists() { "UEFI" } else { "BIOS (legacy)" });
    e.kanskje("Oppetid", oppetid());
    Seksjon { navn: "System".into(), kort: dist, enheter: vec![e] }
}

// ───────────────────────── CPU ─────────────────────────

fn mhz(khz: u64) -> String {
    format!("{:.2} GHz", khz as f64 / 1e6).replace('.', ",")
}

/// «0-7,16» → 9
fn antall_i_liste(s: &str) -> usize {
    s.split(',')
        .filter_map(|d| match d.split_once('-') {
            Some((a, b)) => Some(b.trim().parse::<usize>().ok()? + 1 - a.trim().parse::<usize>().ok()?),
            None => d.trim().parse::<usize>().ok().map(|_| 1),
        })
        .sum()
}

fn prosessor() -> Seksjon {
    let info = les(sti("/proc/cpuinfo")).unwrap_or_default();
    let blokker: Vec<HashMap<&str, &str>> = info
        .split("\n\n")
        .map(|b| b.lines().filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim(), v.trim())).collect())
        .collect();
    let mut sokler: BTreeMap<String, Vec<&HashMap<&str, &str>>> = BTreeMap::new();
    for b in blokker.iter().filter(|b| b.contains_key("processor")) {
        sokler.entry(b.get("physical id").unwrap_or(&"0").to_string()).or_default().push(b);
    }
    let mut enheter = vec![];
    let mut kort = String::new();
    let cpu0 = sti("/sys/devices/system/cpu/cpu0");
    for (nr, traader) in &sokler {
        let f = traader[0];
        let modell = f.get("model name").copied().unwrap_or("Ukjent prosessor");
        let modell = modell.split_whitespace().collect::<Vec<_>>().join(" ")
            .replace("(R)", "").replace("(TM)", "");
        let mut e = Enhet::ny(&modell);
        let mut kjerner: Vec<_> = traader.iter().filter_map(|t| t.get("core id")).collect();
        kjerner.sort();
        kjerner.dedup();
        let nk = if kjerner.is_empty() { traader.len() } else { kjerner.len() };
        e.med("Modell", &modell);
        if sokler.len() > 1 {
            e.med("Sokkel", nr.as_str());
        }
        e.med("Kjerner / tråder", format!("{nk} / {}", traader.len()));
        let hybrid = |p: &str| les(sti(p)).map(|s| antall_i_liste(&s));
        if let (Some(p), Some(a)) = (hybrid("/sys/devices/cpu_core/cpus"), hybrid("/sys/devices/cpu_atom/cpus")) {
            e.med("Hybrid", format!("{p} tråder på P-kjerner, {a} på E-kjerner"));
        }
        e.kanskje("Grunnfrekvens", les_tall(cpu0.join("cpufreq/base_frequency")).map(mhz));
        // Høyeste verdi over alle kjerner: P- og E-kjerner har ulik grense.
        let maks = mappe(sti("/sys/devices/system/cpu")).iter()
            .filter_map(|c| les_tall::<u64>(c.join("cpufreq/cpuinfo_max_freq"))).max();
        e.kanskje("Maks frekvens", maks.map(mhz));
        e.kanskje("Laveste frekvens", les_tall(cpu0.join("cpufreq/cpuinfo_min_freq")).map(mhz));
        e.kanskje("Frekvensdriver", les(cpu0.join("cpufreq/scaling_driver")));
        e.kanskje("Frekvensstyring", les(cpu0.join("cpufreq/scaling_governor")));

        // Samme cache-blokk vises av alle kjerner som deler den; tell hver én gang.
        let mut cache: BTreeMap<(u32, String), (Vec<String>, u64)> = BTreeMap::new();
        for t in traader {
            let c = sti(&format!("/sys/devices/system/cpu/cpu{}/cache", t["processor"]));
            for i in mappe(c).iter().filter(|p| navn(p).starts_with("index")) {
                let (Some(niv), Some(typ), Some(str), Some(delt)) =
                    (les_tall::<u32>(i.join("level")), les(i.join("type")), les(i.join("size")),
                     les(i.join("shared_cpu_list"))) else { continue };
                let kb: u64 = str.trim_end_matches('K').parse().unwrap_or(0);
                let p = cache.entry((niv, typ)).or_default();
                if !p.0.contains(&delt) {
                    p.0.push(delt);
                    p.1 += kb;
                }
            }
        }
        for ((niv, typ), (blokk, kb)) in &cache {
            let t = match typ.as_str() { "Data" => " data", "Instruction" => " instruksjon", _ => "" };
            let b = if blokk.len() > 1 { format!(" ({} blokker)", blokk.len()) } else { String::new() };
            e.med(&format!("L{niv}-cache{t}"), format!("{}{b}", gib(kb * 1024)));
        }
        if let (Some(a), Some(b), Some(c)) = (f.get("cpu family"), f.get("model"), f.get("stepping")) {
            e.med("Familie / modell / stepping", format!("{a} / {b} / {c}"));
        }
        e.kanskje("Mikrokode", f.get("microcode").map(|s| s.to_string()));
        let flagg: Vec<&str> = f.get("flags").map(|s| s.split(' ').collect()).unwrap_or_default();
        let har = |x: &str| flagg.contains(&x);
        let utv: Vec<&str> = [("sse4_2", "SSE4.2"), ("avx", "AVX"), ("avx2", "AVX2"), ("avx512f", "AVX-512"),
            ("avx_vnni", "AVX-VNNI"), ("amx_tile", "AMX"), ("aes", "AES"), ("sha_ni", "SHA"), ("fma", "FMA3")]
            .iter().filter(|(k, _)| har(k)).map(|(_, n)| *n).collect();
        e.med("Instruksjonssett", utv.join(", "));
        e.med("Virtualisering", if har("svm") { "AMD-V" } else if har("vmx") { "Intel VT-x" }
            else if har("hypervisor") { "Kjører i en virtuell maskin" } else { "Ikke tilgjengelig eller slått av i BIOS" });
        kort = format!("{}{modell} ({nk} kjerner / {} tråder)",
            if sokler.len() > 1 { format!("{} × ", sokler.len()) } else { String::new() }, traader.len());
        enheter.push(e);
    }
    Seksjon { navn: "Prosessor".into(), kort, enheter }
}

// ───────────────────────── Hovedkort og minne ─────────────────────────

fn hovedkort() -> Seksjon {
    let d = |f: &str| les(sti(&format!("/sys/class/dmi/id/{f}"))).and_then(ekte);
    let mut hk = Enhet::ny("Hovedkort");
    hk.kanskje("Produsent", d("board_vendor"));
    hk.kanskje("Modell", d("board_name"));
    hk.kanskje("Versjon", d("board_version"));
    hk.privat("Serienummer", d("board_serial"));
    let mut b = Enhet::ny("BIOS / UEFI");
    b.kanskje("Produsent", d("bios_vendor"));
    b.kanskje("Versjon", d("bios_version"));
    b.kanskje("Dato", d("bios_date").map(|s| {
        let v: Vec<&str> = s.split('/').collect(); // SMBIOS bruker mm/dd/åååå
        if v.len() == 3 { format!("{}.{}.{}", v[1], v[0], v[2]) } else { s.clone() }
    }));
    b.kanskje("Fastvareversjon", d("bios_release"));
    let mut m = Enhet::ny("Maskin");
    m.kanskje("Produsent", d("sys_vendor"));
    m.kanskje("Modell", d("product_name"));
    m.kanskje("Versjon", d("product_version"));
    m.privat("Serienummer", d("product_serial"));
    let kort = [d("board_vendor"), d("board_name")].into_iter().flatten().collect::<Vec<_>>().join(" ");
    let kort = if kort.is_empty() {
        [d("sys_vendor"), d("product_name")].into_iter().flatten().collect::<Vec<_>>().join(" ")
    } else { kort };
    Seksjon {
        navn: "Hovedkort og BIOS".into(),
        kort,
        enheter: [hk, b, m].into_iter().filter(|e| !e.felt.is_empty()).collect(),
    }
}

fn meminfo() -> HashMap<String, u64> {
    les(sti("/proc/meminfo")).unwrap_or_default().lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            Some((k.to_string(), v.trim().trim_end_matches(" kB").parse::<u64>().ok()? * 1024))
        })
        .collect()
}

fn minne() -> Seksjon {
    let m = meminfo();
    let tot = m.get("MemTotal").copied().unwrap_or(0);
    let mut e = Enhet::ny("Oversikt");
    e.med("Tilgjengelig for systemet", gib(tot));
    e.med("Vekselminne (swap)", match m.get("SwapTotal") { Some(0) | None => "Ingen".into(), Some(s) => gib(*s) });

    // systemd/udev leser SMBIOS som root ved oppstart og legger brikkedata lesbart her.
    let u = udev("+dmi:id");
    let ant: usize = u.get("MEMORY_ARRAY_NUM_DEVICES").and_then(|s| s.parse().ok()).unwrap_or(0);
    let mut enheter = vec![];
    let (mut installert, mut brukt, mut typ, mut fart) = (0u64, 0, String::new(), String::new());
    for i in 0..ant {
        let f = |k: &str| u.get(&format!("MEMORY_DEVICE_{i}_{k}")).cloned().and_then(ekte);
        let plass = [f("LOCATOR"), f("BANK_LOCATOR")].into_iter().flatten().collect::<Vec<_>>().join(" / ");
        let plass = if plass.is_empty() { format!("Spor {}", i + 1) } else { plass };
        let Some(str) = f("SIZE").and_then(|s| s.parse::<u64>().ok()).filter(|s| *s > 0) else {
            let mut e = Enhet::ny(format!("{plass}: ledig"));
            e.med("Status", "Ledig spor");
            enheter.push(e);
            continue;
        };
        installert += str;
        brukt += 1;
        let mut e = Enhet::ny(format!("{plass}: {}", gib(str).replace(",0", "")));
        e.med("Størrelse", gib(str).replace(",0", ""));
        e.kanskje("Type", f("TYPE"));
        e.kanskje("Format", f("FORM_FACTOR"));
        e.kanskje("Produsent", f("MANUFACTURER"));
        e.kanskje("Delenummer", f("PART_NUMBER"));
        e.kanskje("Merket hastighet", f("SPEED_MTS").map(|s| format!("{s} MT/s")));
        e.kanskje("Kjører nå på", f("CONFIGURED_SPEED_MTS").map(|s| format!("{s} MT/s")));
        e.kanskje("Spenning", f("CONFIGURED_VOLTAGE").map(|s| format!("{} V", s.trim_end_matches([' ', 'V']).replace('.', ","))));
        e.kanskje("Rangering (rank)", f("RANK"));
        e.privat("Serienummer", f("SERIAL_NUMBER"));
        typ = f("TYPE").unwrap_or_default();
        fart = f("CONFIGURED_SPEED_MTS").or(f("SPEED_MTS")).map(|s| format!("-{s}")).unwrap_or_default();
        enheter.push(e);
    }
    let kort;
    if brukt > 0 {
        e.med("Installert", gib(installert).replace(",0", ""));
        e.med("Spor i bruk", format!("{brukt} av {ant}"));
        e.kanskje("Hovedkortets maksimum", u.get("MEMORY_ARRAY_MAX_CAPACITY")
            .and_then(|s| s.parse().ok()).map(|b| gib(b).replace(",0", "")));
        e.kanskje("Feilretting", u.get("MEMORY_ARRAY_EC_TYPE").cloned());
        kort = format!("{} {typ}{fart} ({brukt} av {ant} spor)", gib(installert).replace(",0", ""));
    } else {
        e.med("Minnebrikker", "Ikke oppgitt av systemet. Prøv «sudo dmidecode -t memory».");
        kort = gib(tot);
    }
    enheter.insert(0, e);
    Seksjon { navn: "Minne".into(), kort, enheter }
}

// ───────────────────────── PCI og grafikk ─────────────────────────

struct Pci { sti: PathBuf, adr: String, klasse: u32, lev: u16, dev: u16 }

fn pci_liste() -> Vec<Pci> {
    let mut v = mappe(sti("/sys/bus/pci/devices"));
    v.sort();
    v.into_iter().filter_map(|p| Some(Pci {
        adr: navn(&p),
        klasse: les_hex(p.join("class"))?,
        lev: les_hex(p.join("vendor"))? as u16,
        dev: les_hex(p.join("device"))? as u16,
        sti: p,
    })).collect()
}
fn leverandor(id: u16) -> String {
    let n = pci_ids::Vendor::from_id(id).map(|v| v.name().to_string()).unwrap_or(format!("Leverandør {id:04x}"));
    // Kortformen i klammer er den folk kjenner: «Advanced Micro Devices, Inc. [AMD/ATI]».
    match (n.find('['), n.find(']')) {
        (Some(a), Some(b)) if a < b => n[a + 1..b].to_string(),
        _ => n.replace(" Corporation", "").replace(" Co., Ltd.", "").replace(", Inc.", "").replace(" Inc.", ""),
    }
}
impl Pci {
    fn enhet(&self) -> String {
        pci_ids::Device::from_vid_pid(self.lev, self.dev).map(|d| d.name().to_string())
            .unwrap_or(format!("Ukjent enhet {:04x}:{:04x}", self.lev, self.dev))
    }
    fn klassenavn(&self) -> String {
        let (k, u) = ((self.klasse >> 16) as u8, (self.klasse >> 8) as u8);
        pci_ids::Subclass::from_cid_sid(k, u).map(|s| s.name().to_string())
            .or(pci_ids::Class::from_id(k).map(|c| c.name().to_string()))
            .unwrap_or("Annet".into())
    }
    fn driver(&self) -> Option<String> {
        lenkenavn(self.sti.join("driver"))
    }
    fn felles(&self, e: &mut Enhet) {
        e.med("Produsent", leverandor(self.lev));
        e.med("Driver", self.driver().unwrap_or("Ingen driver lastet".into()));
        e.kanskje("PCIe-kobling", kobling(&self.sti));
        e.med("PCI-adresse", self.adr.as_str());
        e.med("Enhets-ID", format!("{:04x}:{:04x}", self.lev, self.dev));
    }
}
fn kobling(p: &Path) -> Option<String> {
    let en = |hvilken: &str| {
        let s = les(p.join(format!("{hvilken}_link_speed")))?;
        let b = les(p.join(format!("{hvilken}_link_width")))?;
        let generasjon = match s.split(' ').next()? {
            "2.5" => 1, "5.0" | "5" => 2, "8.0" | "8" => 3, "16.0" | "16" => 4, "32.0" | "32" => 5, "64.0" | "64" => 6,
            _ => return None,
        };
        (b != "0" && b != "255").then(|| format!("PCIe {generasjon}.0 x{b}"))
    };
    let (na, maks) = (en("current")?, en("max"));
    Some(match maks { Some(m) if m != na => format!("{na} nå (maks {m})"), _ => na })
}

fn nvidia_smi(felt: &str) -> Vec<Vec<String>> {
    if !sti("/proc/driver/nvidia").exists() { return vec![]; }
    std::process::Command::new("nvidia-smi")
        .args([&format!("--query-gpu={felt}"), "--format=csv,noheader,nounits"]).output().ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).lines()
            .map(|l| l.split(',').map(|s| s.trim().to_string()).collect()).collect())
        .unwrap_or_default()
}

fn grafikk() -> Seksjon {
    let nv = nvidia_smi("pci.bus_id,name,memory.total,driver_version,vbios_version");
    let mut enheter = vec![];
    for p in pci_liste().iter().filter(|p| p.klasse >> 16 == 3) {
        let kort = p.adr.split_once(':').map(|x| x.1.to_lowercase()).unwrap_or_default();
        let n = nv.iter().find(|r| r.len() == 5 && r[0].to_lowercase().ends_with(&kort));
        let mut e = Enhet::ny(n.map(|r| r[1].clone()).unwrap_or_else(|| {
            let d = p.enhet();
            let d = match (d.find('['), d.rfind(']')) { (Some(a), Some(b)) if a < b => d[a + 1..b].to_string(), _ => d };
            let l = leverandor(p.lev);
            format!("{} {d}", l.split('/').next().unwrap_or(&l))
        }));
        e.med("Brikke", p.enhet());
        if let Some(r) = n {
            e.kanskje("Grafikkminne", r[2].parse::<u64>().ok().map(|m| gib(m << 20)));
            e.med("Driverversjon", r[3].as_str());
            e.med("VBIOS", r[4].as_str());
        }
        e.kanskje("Grafikkminne", les_tall(p.sti.join("mem_info_vram_total")).map(gib));
        e.kanskje("VBIOS", les(p.sti.join("vbios_version")));
        p.felles(&mut e);
        enheter.push(e);
    }
    let kort = enheter.iter().map(|e| e.navn.as_str()).collect::<Vec<_>>().join(", ");
    Seksjon { navn: "Grafikk".into(), kort, enheter }
}

fn pci() -> Seksjon {
    let enheter: Vec<Enhet> = pci_liste().iter().map(|p| {
        let mut e = Enhet::ny(format!("{} {}", leverandor(p.lev), p.enhet()));
        e.med("Type", p.klassenavn());
        p.felles(&mut e);
        e
    }).collect();
    Seksjon { navn: "PCI-enheter".into(), kort: format!("{} enheter", enheter.len()), enheter }
}

// ───────────────────────── Skjermer ─────────────────────────

struct Edid { navn: Option<String>, prod: String, cm: (u8, u8), aar: u32, modus: Option<String>, serie: Option<String> }

fn edid(b: &[u8]) -> Option<Edid> {
    if b.len() < 128 || b[..8] != [0, 255, 255, 255, 255, 255, 255, 0] { return None; }
    let id = u16::from_be_bytes([b[8], b[9]]);
    let prod = [10, 5, 0].iter().map(|s| (((id >> s) & 31) as u8 + 64) as char).collect();
    let tekst = |t: u8| (0..4).map(|i| &b[54 + i * 18..72 + i * 18])
        .find(|d| d[..3] == [0, 0, 0] && d[3] == t)
        .map(|d| String::from_utf8_lossy(&d[5..]).split('\n').next().unwrap_or("").trim().to_string())
        .filter(|s| !s.is_empty());
    let d = &b[54..72];
    let klokke = u16::from_le_bytes([d[0], d[1]]) as f64 * 10_000.0;
    let par = |lav: usize, hoy: usize| (d[lav] as u32 | ((d[hoy] as u32 >> 4) << 8), d[lav + 1] as u32 | ((d[hoy] as u32 & 15) << 8));
    let ((ha, hb), (va, vb)) = (par(2, 4), par(5, 7));
    let modus = (klokke > 0.0 && ha > 0 && va > 0)
        .then(|| format!("{ha} × {va} ved {:.0} Hz", klokke / ((ha + hb) * (va + vb)) as f64));
    Some(Edid { navn: tekst(0xFC).or(tekst(0xFE)), prod, cm: (b[21], b[22]), aar: b[17] as u32 + 1990, modus, serie: tekst(0xFF) })
}

fn skjermer() -> Seksjon {
    let mut enheter = vec![];
    for p in mappe(sti("/sys/class/drm")) {
        if les(p.join("status")).as_deref() != Some("connected") { continue; }
        let n = navn(&p);
        let port = n.split_once('-').map(|x| x.1.to_string()).unwrap_or(n);
        let ed = fs::read(p.join("edid")).ok().and_then(|b| edid(&b));
        let mut e = Enhet::ny(ed.as_ref().and_then(|e| e.navn.clone()).unwrap_or(format!("Skjerm på {port}")));
        e.med("Tilkobling", port);
        if let Some(d) = ed {
            e.med("Produsentkode", d.prod);
            e.kanskje("Foretrukket oppløsning", d.modus);
            if d.cm.0 > 0 && d.cm.1 > 0 {
                let t = (d.cm.0 as f64).hypot(d.cm.1 as f64) / 2.54;
                e.med("Størrelse", format!("{} tommer ({} × {} cm)", format!("{t:.1}").replace('.', ","), d.cm.0, d.cm.1));
            }
            e.med("Produksjonsår", d.aar.to_string());
            e.privat("Serienummer", d.serie);
        }
        enheter.push(e);
    }
    let kort = enheter.iter().map(|e| e.navn.as_str()).collect::<Vec<_>>().join(", ");
    Seksjon { navn: "Skjermer".into(), kort, enheter }
}

// ───────────────────────── Lagring ─────────────────────────

fn plass(punkt: &str) -> Option<(u64, u64)> {
    let c = std::ffi::CString::new(punkt).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: c er en gyldig C-streng og s er gyldig, skrivbart minne.
    (unsafe { libc::statvfs(c.as_ptr(), &mut s) } == 0)
        .then(|| (s.f_blocks as u64 * s.f_frsize as u64, s.f_bavail as u64 * s.f_frsize as u64))
}

fn lagring() -> Seksjon {
    let monteringer: Vec<(String, String, String)> = les(sti("/proc/mounts")).unwrap_or_default().lines()
        .filter_map(|l| {
            let mut d = l.split(' ');
            Some((d.next()?.strip_prefix("/dev/")?.to_string(), d.next()?.replace("\\040", " "), d.next()?.to_string()))
        }).collect();
    let mut enheter = vec![];
    let mut kort = vec![];
    for p in mappe(sti("/sys/block")) {
        let n = navn(&p);
        if ["loop", "ram", "zram", "dm-", "md", "nbd"].iter().any(|x| n.starts_with(x)) { continue; }
        let str = les_tall::<u64>(p.join("size")).unwrap_or(0) * 512;
        let optisk = n.starts_with("sr");
        if str == 0 && !optisk { continue; } // tom kortleser
        let u = les(p.join("dev")).map(|d| udev(&format!("b{d}"))).unwrap_or_default();
        let modell = les(p.join("device/model")).or(u.get("ID_MODEL").map(|m| m.replace('_', " "))).unwrap_or(n.clone());
        let nvme = n.starts_with("nvme");
        let buss = u.get("ID_BUS").map(String::as_str);
        let typ = if optisk { "Optisk stasjon" }
            else if nvme { "NVMe SSD" }
            else if buss == Some("usb") { "USB-lagring" }
            else if n.starts_with("mmcblk") { "Minnekort / eMMC" }
            else if n.starts_with("vd") || n.starts_with("xvd") { "Virtuell disk" }
            else if les(p.join("queue/rotational")).as_deref() == Some("0") { "SSD (SATA/SAS)" }
            else { "Harddisk" };
        let mut e = Enhet::ny(if modell == n { format!("{typ} {n}") } else { modell });
        e.med("Type", typ);
        if !optisk {
            e.med("Størrelse", format!("{} ({})", gb(str), gib(str)));
            kort.push(format!("{} {typ}", gb(str)));
        }
        e.med("Enhetsfil", format!("/dev/{n}"));
        e.kanskje("Omdreiningstall", u.get("ID_ATA_ROTATION_RATE_RPM").filter(|r| *r != "0").map(|r| format!("{r} RPM")));
        e.kanskje("PCIe-kobling", if nvme { kobling(&p.join("device/device")) } else { None });
        e.kanskje("Fastvare", les(p.join("device/firmware_rev")).or(les(p.join("device/rev"))));
        e.privat("Serienummer", les(p.join("device/serial")).or(u.get("ID_SERIAL_SHORT").cloned()));
        let deler = mappe(&p).into_iter().filter(|d| d.join("partition").exists()).map(|d| (navn(&d), d));
        for (d, ds) in deler.chain([(n.clone(), p.clone())]) {
            // Kryptert disk/LVM: følg «holders» til den monterte dm-enheten.
            let mut navnene = vec![d.clone()];
            for h in mappe(ds.join("holders")) {
                navnene.extend(les(h.join("dm/name")).map(|m| format!("mapper/{m}")));
                for h2 in mappe(h.join("holders")) {
                    navnene.extend(les(h2.join("dm/name")).map(|m| format!("mapper/{m}")));
                }
            }
            let treff = monteringer.iter().filter(|m| navnene.contains(&m.0))
                .find(|m| !m.1.starts_with("/snap") && !m.1.starts_with("/var/snap"));
            let s = les_tall::<u64>(ds.join("size")).unwrap_or(0) * 512;
            match treff {
                Some((_, punkt, fs)) => {
                    let ledig = plass(punkt).map(|(t, l)| format!(", {} ledig av {}", gib(l), gib(t))).unwrap_or_default();
                    e.med(&d, format!("{punkt} ({fs}){ledig}"));
                }
                None if d != n => {
                    let t = les(ds.join("dev")).map(|d| udev(&format!("b{d}")))
                        .and_then(|u| u.get("ID_FS_TYPE").cloned()).map(|t| format!(", {t}")).unwrap_or_default();
                    e.med(&d, format!("{}{t}, ikke montert", gib(s)));
                }
                None => {}
            }
        }
        enheter.push(e);
    }
    // To like disker må kunne skilles fra hverandre i menyen.
    let navnene: Vec<String> = enheter.iter().map(|e| e.navn.clone()).collect();
    for e in &mut enheter {
        if navnene.iter().filter(|n| **n == e.navn).count() > 1 {
            let fil = e.felt.iter().find(|f| f.navn == "Enhetsfil").map(|f| f.verdi.replace("/dev/", ""));
            e.navn = format!("{} ({})", e.navn, fil.unwrap_or_default());
        }
    }
    let mut like: Vec<(String, usize)> = vec![];
    for k in kort {
        match like.iter_mut().find(|l| l.0 == k) { Some(l) => l.1 += 1, None => like.push((k, 1)) }
    }
    let kort = like.into_iter().map(|(k, n)| if n > 1 { format!("{n} × {k}") } else { k }).collect::<Vec<_>>().join(" + ");
    Seksjon { navn: "Lagring".into(), kort, enheter }
}

// ───────────────────────── Nettverk, lyd, batteri, USB ─────────────────────────

fn nettverk() -> Seksjon {
    let adr = if rot().is_empty() { if_addrs::get_if_addrs().unwrap_or_default() } else { vec![] };
    let mut enheter = vec![];
    let mut kort = vec![];
    for p in mappe(sti("/sys/class/net")) {
        let n = navn(&p);
        if !p.join("device").exists() { continue; } // bare fysiske kort
        let tradlos = p.join("wireless").exists() || p.join("phy80211").exists();
        let slag = if tradlos { "Trådløst (Wi-Fi)" } else { "Kablet" };
        let d = p.join("device");
        let modell = les_hex(d.join("vendor")).zip(les_hex(d.join("device")))
            .and_then(|(v, e)| pci_ids::Device::from_vid_pid(v as u16, e as u16)
                .map(|e| format!("{} {}", leverandor(v as u16), e.name())))
            // USB-kort: produktnavnet ligger på enheten over grensesnittet.
            .or_else(|| les(fs::canonicalize(&d).ok()?.parent()?.join("product")));
        let mut e = Enhet::ny(modell.unwrap_or(format!("{slag} nettkort")));
        e.med("Type", slag);
        e.med("Grensesnitt", n.as_str());
        let oppe = les(p.join("operstate")).as_deref() == Some("up");
        e.med("Status", if oppe { "Tilkoblet" } else { "Ikke tilkoblet" });
        let fart = les_tall::<i64>(p.join("speed")).filter(|f| *f > 0 && oppe)
            .map(|f| if f >= 1000 { format!("{} Gbit/s", f as f64 / 1000.0).replace('.', ",") } else { format!("{f} Mbit/s") });
        e.kanskje("Hastighet", fart.clone());
        for a in adr.iter().filter(|a| a.name == n) {
            match a.ip() {
                std::net::IpAddr::V4(i) => e.privat("IPv4", Some(i.to_string())),
                std::net::IpAddr::V6(i) if i.segments()[0] & 0xffc0 != 0xfe80 => e.privat("IPv6", Some(i.to_string())),
                _ => {}
            }
        }
        e.privat("MAC-adresse", les(p.join("address")));
        e.kanskje("Driver", lenkenavn(d.join("driver")));
        e.kanskje("PCIe-kobling", kobling(&d));
        if oppe {
            kort.push(format!("{slag}{}", fart.map(|f| format!(" {f}")).unwrap_or_default()));
        }
        enheter.push(e);
    }
    let kort = if kort.is_empty() { "Ikke tilkoblet".into() } else { kort.join(", ") };
    Seksjon { navn: "Nettverk".into(), kort, enheter }
}

fn lyd() -> Seksjon {
    let t = les(sti("/proc/asound/cards")).unwrap_or_default();
    let linjer: Vec<&str> = t.lines().collect();
    let mut enheter = vec![];
    for l in linjer.chunks(2) {
        let Some((nr, resten)) = l[0].split_once('[') else { continue };
        let Some((_, r)) = resten.split_once("]: ") else { continue };
        let (drv, n) = r.split_once(" - ").unwrap_or(("", r));
        let kort = sti(&format!("/proc/asound/card{}", nr.trim()));
        let mut e = Enhet::ny(n.trim());
        e.med("Lyddriver", drv);
        let kodek: Vec<String> = mappe(&kort).iter().filter(|p| navn(p).starts_with("codec#"))
            .filter_map(|p| les(p)?.lines().next()?.strip_prefix("Codec: ").map(String::from)).collect();
        e.med("Lydbrikke (codec)", kodek.join(", "));
        e.kanskje("Detaljer", l.get(1).map(|s| s.trim().to_string()));
        enheter.push(e);
    }
    let kort = enheter.iter().map(|e| e.navn.as_str()).collect::<Vec<_>>().join(", ");
    Seksjon { navn: "Lyd".into(), kort, enheter }
}

fn batteri() -> Seksjon {
    let mut enheter = vec![];
    let mut kort = String::new();
    for p in mappe(sti("/sys/class/power_supply")) {
        if les(p.join("type")).as_deref() != Some("Battery") || les(p.join("scope")).as_deref() == Some("Device") { continue; }
        let f = |k: &str| les(p.join(k));
        let mut e = Enhet::ny(f("model_name").unwrap_or(navn(&p)));
        e.kanskje("Produsent", f("manufacturer"));
        e.kanskje("Ladenivå", f("capacity").map(|c| format!("{c} %")));
        e.kanskje("Status", f("status").map(|s| match s.as_str() {
            "Charging" => "Lader".into(), "Discharging" => "Utlades".into(), "Full" => "Fulladet".into(),
            "Not charging" => "Lader ikke".into(), _ => s,
        }));
        e.kanskje("Kjemi", f("technology"));
        for (pre, en) in [("energy", "Wh"), ("charge", "Ah")] {
            let (Some(full), Some(ny)) = (les_tall::<f64>(p.join(format!("{pre}_full"))),
                les_tall::<f64>(p.join(format!("{pre}_full_design")))) else { continue };
            if ny <= 0.0 { continue; }
            e.med("Kapasitet nå / ny", format!("{:.1} / {:.1} {en}", full / 1e6, ny / 1e6).replace('.', ","));
            e.med("Batterihelse", format!("{:.0} %", full / ny * 100.0));
            kort = format!("{:.0} % av opprinnelig kapasitet", full / ny * 100.0);
            break;
        }
        e.kanskje("Ladesykluser", f("cycle_count").filter(|c| c != "0"));
        e.privat("Serienummer", f("serial_number"));
        enheter.push(e);
    }
    Seksjon { navn: "Batteri".into(), kort, enheter }
}

fn usb() -> Seksjon {
    let mut enheter = vec![];
    for p in mappe(sti("/sys/bus/usb/devices")) {
        let (Some(v), Some(d)) = (les_hex(p.join("idVendor")), les_hex(p.join("idProduct"))) else { continue };
        if v == 0x1d6b { continue; } // kjernens egne rothuber
        let (v, d) = (v as u16, d as u16);
        let prod = les(p.join("manufacturer")).or(usb_ids::Vendor::from_id(v).map(|v| v.name().to_string()));
        let n = les(p.join("product")).or(usb_ids::Device::from_vid_pid(v, d).map(|d| d.name().to_string()));
        let mut e = Enhet::ny(n.unwrap_or(format!("USB-enhet {v:04x}:{d:04x}")));
        e.kanskje("Produsent", prod);
        e.kanskje("Hastighet", les(p.join("speed")).map(|s| match s.as_str() {
            "1.5" | "12" => format!("{s} Mbit/s (USB 1.1)"),
            "480" => "480 Mbit/s (USB 2.0)".into(),
            _ => s.parse::<f64>().map(|f| format!("{} Gbit/s (USB 3 eller nyere)", f / 1000.0)).unwrap_or(s),
        }));
        e.kanskje("Maks strøm", les(p.join("bMaxPower")));
        e.med("Port", navn(&p));
        e.med("Enhets-ID", format!("{v:04x}:{d:04x}"));
        e.privat("Serienummer", les(p.join("serial")));
        enheter.push(e);
    }
    Seksjon { navn: "USB-enheter".into(), kort: format!("{} enheter", enheter.len()), enheter }
}

// ───────────────────────── Sensorer ─────────────────────────

#[derive(Default)]
pub struct Sensorer {
    forrige_cpu: HashMap<String, (u64, u64)>,
}

fn brikkenavn(p: &Path) -> String {
    let n = les(p.join("name")).unwrap_or_default();
    let modell = les(p.join("device/model"));
    match n.as_str() {
        "coretemp" | "k10temp" | "zenpower" => format!("Prosessor ({n})"),
        "nvme" | "drivetemp" => {
            let blokk = mappe(p.join("device/block")).first().map(|b| navn(b));
            let fil = blokk.or(lenkenavn(p.join("device"))).unwrap_or_default();
            format!("Disk {fil}: {}", modell.unwrap_or(n))
        }
        "amdgpu" | "nouveau" | "radeon" | "i915" | "xe" => format!("Grafikk ({n})"),
        "spd5118" | "jc42" => {
            // I2C-adressene 0x50-0x57 er minnebrikke 1-8.
            let adr = lenkenavn(p.join("device")).and_then(|l| u32::from_str_radix(l.rsplit('-').next()?, 16).ok());
            match adr { Some(a @ 0x50..=0x57) => format!("Minnebrikke {}", a - 0x4f), _ => "Minnebrikke".into() }
        }
        x if x.starts_with("r8169") => "Nettkort (Realtek)".into(),
        "acpitz" => "Hovedkort (ACPI)".into(),
        "iwlwifi_1" | "mt7921_phy0" | "mt7925_phy0" => format!("Wi-Fi ({n})"),
        x if ["nct", "it8", "w83", "f71", "asus", "gigabyte"].iter().any(|s| x.starts_with(s)) => format!("Hovedkort ({n})"),
        x if x.starts_with("BAT") => format!("Batteri ({n})"),
        _ => n,
    }
}

impl Sensorer {
    pub fn les(&mut self) -> Vec<Avlesning> {
        let mut ut = vec![];
        self.last(&mut ut);
        let mut ny = |g: &str, n: &str, v: f64, e: &'static str, gr: Option<f64>| ut.push(Avlesning {
            gruppe: g.into(), navn: n.into(), verdi: v, enhet: e, grense: gr,
        });

        let m = meminfo();
        if let (Some(&t), Some(&l)) = (m.get("MemTotal"), m.get("MemAvailable")) {
            ny("Belastning", "Minne i bruk", (t.saturating_sub(l)) as f64 / (1u64 << 30) as f64, "GiB", None);
            ny("Belastning", "Minne", t.saturating_sub(l) as f64 / t as f64 * 100.0, "%", None);
        }
        let mut sett: HashMap<String, usize> = HashMap::new();
        for p in mappe(sti("/sys/class/hwmon")) {
            let mut g = brikkenavn(&p);
            let nr = sett.entry(g.clone()).or_insert(0);
            *nr += 1;
            if *nr > 1 { g = format!("{g} #{nr}"); }
            for f in mappe(&p) {
                let fil = navn(&f);
                // power bruker _average på noen brikker (bl.a. AMD-kort)
                let Some(id) = fil.strip_suffix("_input")
                    .or(fil.strip_suffix("_average").filter(|i| !p.join(format!("{i}_input")).exists())) else { continue };
                let (typ, nummer) = id.split_at(id.find(|c: char| c.is_ascii_digit()).unwrap_or(id.len()));
                let (skala, enhet, std) = match typ {
                    "temp" => (1e3, "°C", "Temperatur"), "fan" => (1.0, "RPM", "Vifte"),
                    "in" => (1e3, "V", "Spenning"), "power" => (1e6, "W", "Effekt"),
                    "curr" => (1e3, "A", "Strøm"), "freq" => (1e6, "MHz", "Frekvens"), _ => continue,
                };
                let Some(v) = les_tall::<f64>(&f).map(|v| v / skala) else { continue };
                // Ikke-tilkoblede følere gir typisk -128, 0 eller 255 °C.
                if typ == "temp" && (v <= -40.0 || v == 0.0 || v >= 200.0) { continue; }
                let etikett = les(p.join(format!("{id}_label"))).unwrap_or(format!("{std} {nummer}"));
                let gr = (typ == "temp").then(|| ["crit", "max"].iter()
                    .find_map(|k| les_tall::<f64>(p.join(format!("{id}_{k}")))).map(|g| g / 1e3)
                    .filter(|g| *g > 30.0 && *g < 150.0)).flatten();
                ny(&g, &etikett, v, enhet, gr);
            }
        }
        for p in pci_liste().iter().filter(|p| p.klasse >> 16 == 3) {
            let g = format!("Grafikk ({})", p.driver().unwrap_or_default());
            if let Some(v) = les_tall(p.sti.join("gpu_busy_percent")) { ny(&g, "Belastning", v, "%", None); }
            if let Some(v) = les_tall::<f64>(p.sti.join("mem_info_vram_used")) {
                ny(&g, "Grafikkminne i bruk", v / (1u64 << 30) as f64, "GiB", None);
            }
        }
        for r in nvidia_smi("name,temperature.gpu,utilization.gpu,power.draw,fan.speed,memory.used,clocks.gr") {
            let g = format!("Grafikk: {}", r[0]);
            for (i, n, e, s) in [(1, "Temperatur", "°C", 1.0), (2, "Belastning", "%", 1.0), (3, "Effekt", "W", 1.0),
                (4, "Vifte", "%", 1.0), (5, "Grafikkminne i bruk", "GiB", 1024.0), (6, "Klokkefrekvens", "MHz", 1.0)] {
                if let Some(v) = r.get(i).and_then(|v| v.parse::<f64>().ok()) { ny(&g, n, v / s, e, None); }
            }
        }
        // Samle grupper som kom i flere omganger, uten å endre rekkefølgen ellers.
        let mut orden: Vec<String> = vec![];
        for a in &ut { if !orden.contains(&a.gruppe) { orden.push(a.gruppe.clone()); } }
        // Lange lister per tråd kommer sist.
        ut.sort_by_key(|a| (a.gruppe == TRAADLAST || a.gruppe == TRAADFREKVENS, orden.iter().position(|g| *g == a.gruppe)));
        ut
    }

    fn last(&mut self, ut: &mut Vec<Avlesning>) {
        let mut frekvens = vec![];
        for l in les(sti("/proc/stat")).unwrap_or_default().lines().filter(|l| l.starts_with("cpu")) {
            let mut d = l.split_whitespace();
            let k = d.next().unwrap_or("").to_string();
            let t: Vec<u64> = d.take(8).filter_map(|x| x.parse().ok()).collect();
            if t.len() < 5 { continue; }
            let (tot, ledig) = (t.iter().sum::<u64>(), t[3] + t[4]);
            let nr = k.trim_start_matches("cpu").to_string();
            if let Some((ft, fl)) = self.forrige_cpu.insert(k, (tot, ledig)) {
                let dt = tot.saturating_sub(ft);
                if dt > 0 {
                    let v = 100.0 * (1.0 - ledig.saturating_sub(fl) as f64 / dt as f64);
                    ut.push(Avlesning { gruppe: if nr.is_empty() { "Belastning" } else { TRAADLAST }.into(), enhet: "%", grense: None, verdi: v.clamp(0.0, 100.0),
                        navn: if nr.is_empty() { "Prosessor".into() } else { format!("Tråd {nr}") } });
                }
            }
            if nr.is_empty() { continue; }
            if let Some(f) = les_tall::<f64>(sti(&format!("/sys/devices/system/cpu/cpu{nr}/cpufreq/scaling_cur_freq"))) {
                frekvens.push(Avlesning { gruppe: TRAADFREKVENS.into(), navn: format!("Tråd {nr}"),
                    verdi: f / 1e3, enhet: "MHz", grense: None });
            }
        }
        ut.extend(frekvens);
    }
}

#[cfg(test)]
mod test {
    use super::*;
    #[test]
    fn lister() {
        assert_eq!(antall_i_liste("0-7,16"), 9);
        assert!(naturlig("cpu2") < naturlig("cpu10"));
        assert!(naturlig("temp1_input") < naturlig("temp12_input"));
    }
    #[test]
    fn maltekst_fjernes() {
        assert!(ekte("To Be Filled By O.E.M.".into()).is_none());
        assert!(ekte("B650 TOMAHAWK".into()).is_some());
    }
    #[test]
    fn edid_1080p() {
        let mut b = vec![0u8; 128];
        b[..8].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0]);
        b[8..10].copy_from_slice(&[0x10, 0xAC]); // DEL
        b[17] = 30; b[21] = 53; b[22] = 30;
        // 148,5 MHz, 1920+280 × 1080+45
        b[54..62].copy_from_slice(&[0x02, 0x3A, 0x80, 0x18, 0x71, 0x38, 0x2D, 0x40]);
        b[75] = 0xFC;
        b[77..90].copy_from_slice(b"DELL U2419H\n ");
        let e = edid(&b).unwrap();
        assert_eq!((e.prod.as_str(), e.navn.as_deref(), e.modus.as_deref(), e.aar),
            ("DEL", Some("DELL U2419H"), Some("1920 × 1080 ved 60 Hz"), 2020));
    }
}
