//! The PawnIO driver (pawnio.eu), which Windows needs before a program may read the processor's
//! own temperature and energy counters. The driver only runs signed modules, and those modules
//! only allow a fixed list of registers. HWGlance uses it from a helper that runs as administrator
//! and only reads; see `elevate.rs`.
use std::arch::x86_64::__cpuid;
use std::io::Write;
use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY, RegGetValueW};
use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};

/// Signed modules from the official PawnIO.Modules release; see packaging/windows/pawnio.
const AMD: &[u8] = include_bytes!("../../packaging/windows/pawnio/AMDFamily17.bin");
const INTEL: &[u8] = include_bytes!("../../packaging/windows/pawnio/IntelMSR.bin");
const LPC: &[u8] = include_bytes!("../../packaging/windows/pawnio/LpcIO.bin");

const DEVICE_TYPE: u32 = 41394 << 16;
const LOAD_BINARY: u32 = DEVICE_TYPE | (0x821 << 2);
const EXECUTE: u32 = DEVICE_TYPE | (0x841 << 2);
const NAME_LENGTH: usize = 32;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Whether the PawnIO driver is installed. Its installer registers it like any other program.
pub fn installed() -> bool {
    let key = wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO");
    let value = wide("DisplayVersion");
    let mut size = 0u32;
    // SAFETY: a null buffer asks only whether the value exists and how large it is.
    unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            std::ptr::null_mut(), std::ptr::null_mut(), &mut size) == 0
    }
}

/// One open connection to the driver, with one module loaded into it.
struct PawnIo(HANDLE);

impl PawnIo {
    fn open(module: &[u8]) -> Result<Self, &'static str> {
        let path = wide(r"\\?\GLOBALROOT\Device\PawnIO");
        // SAFETY: path is NUL-terminated; the result is checked below.
        let h = unsafe {
            CreateFileW(path.as_ptr(), GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(), OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, std::ptr::null_mut())
        };
        if h == INVALID_HANDLE_VALUE || h.is_null() { return Err("PawnIO-is-not-running"); }
        let me = Self(h);
        let mut ret = 0u32;
        // SAFETY: the module bytes are read only during the call.
        let ok = unsafe {
            DeviceIoControl(me.0, LOAD_BINARY, module.as_ptr().cast(), module.len() as u32,
                std::ptr::null_mut(), 0, &mut ret, std::ptr::null_mut())
        };
        if ok == 0 { return Err("PawnIO-did-not-accept-the-module"); }
        Ok(me)
    }

    /// Calls a function that gives back one value.
    fn call(&self, name: &str, input: &[u64]) -> Option<u64> {
        self.run(name, input, true)
    }

    /// Calls a function that gives back nothing; true if it succeeded.
    fn act(&self, name: &str, input: &[u64]) -> bool {
        self.run(name, input, false).is_some()
    }

    /// Calls a function in the module: its name, then the arguments, each 64 bits.
    fn run(&self, name: &str, input: &[u64], wants_value: bool) -> Option<u64> {
        let mut buf = vec![0u8; NAME_LENGTH + input.len() * 8];
        let n = name.len().min(NAME_LENGTH - 1);
        buf[..n].copy_from_slice(&name.as_bytes()[..n]);
        for (i, v) in input.iter().enumerate() {
            buf[NAME_LENGTH + i * 8..NAME_LENGTH + i * 8 + 8].copy_from_slice(&v.to_le_bytes());
        }
        let mut out = 0u64;
        let mut ret = 0u32;
        // SAFETY: both buffers are valid for the sizes given.
        let ok = unsafe {
            DeviceIoControl(self.0, EXECUTE, buf.as_ptr().cast(), buf.len() as u32,
                (&mut out as *mut u64).cast(), 8, &mut ret, std::ptr::null_mut())
        };
        (ok != 0 && (!wants_value || ret >= 8)).then_some(out)
    }

    fn msr(&self, register: u32) -> Option<u64> {
        self.call("ioctl_read_msr", &[register as u64])
    }

    fn smn(&self, offset: u32) -> Option<u32> {
        self.call("ioctl_read_smn", &[offset as u64]).map(|v| v as u32)
    }
}

impl Drop for PawnIo {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and not used again.
        unsafe { CloseHandle(self.0) };
    }
}

/// (vendor, family, model) from the processor itself.
fn cpu_id() -> (String, u32, u32) {
    // CPUID leaves 0 and 1 exist on every x86-64 processor.
    let (l0, l1) = (__cpuid(0), __cpuid(1));
    let vendor: Vec<u8> = [l0.ebx, l0.edx, l0.ecx].iter().flat_map(|r| r.to_le_bytes()).collect();
    let base = (l1.eax >> 8) & 0xF;
    let family = base + if base == 0xF { (l1.eax >> 20) & 0xFF } else { 0 };
    let model = ((l1.eax >> 4) & 0xF) | (((l1.eax >> 16) & 0xF) << 4);
    (String::from_utf8_lossy(&vendor).into_owned(), family, model)
}

/// Turns an energy counter that wraps at 32 bits into watts.
struct Energy {
    unit: f64,
    last: Option<(std::time::Instant, u32)>,
}

impl Energy {
    fn new(unit_register: Option<u64>) -> Option<Self> {
        Some(Self { unit: 0.5f64.powi(((unit_register? >> 8) & 0x1F) as i32), last: None })
    }
    fn watts(&mut self, counter: Option<u64>) -> Option<f64> {
        let (now, c) = (std::time::Instant::now(), counter? as u32);
        let (t, before) = self.last.replace((now, c))?;
        let secs = now.duration_since(t).as_secs_f64();
        (secs > 0.0).then(|| c.wrapping_sub(before) as f64 * self.unit / secs)
    }
}

/// A lock shared by every monitoring program on the machine (HWiNFO, LibreHardwareMonitor,
/// motherboard tools …), so two of them never talk to the same chip at the same moment.
struct Shared(HANDLE);

impl Shared {
    fn new(name: &str) -> Option<Self> {
        let w = wide(name);
        // SAFETY: w is NUL-terminated; opening an existing mutex of that name is the point.
        let h = unsafe { CreateMutexW(std::ptr::null(), 0, w.as_ptr()) };
        (!h.is_null()).then_some(Self(h))
    }
    /// Runs `f` while holding the lock; None if another program holds it too long.
    fn with<T>(&self, f: impl FnOnce() -> T) -> Option<T> {
        // SAFETY: the handle is ours; 0 is "got it", 0x80 "got it, previous owner quit".
        let r = unsafe { WaitForSingleObject(self.0, 100) };
        if r != 0 && r != 0x80 { return None; }
        let v = f();
        // SAFETY: we hold the mutex.
        unsafe { ReleaseMutex(self.0) };
        Some(v)
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and not used again.
        unsafe { CloseHandle(self.0) };
    }
}

/// The processor's own sensors.
enum Cpu {
    Amd { p: PawnIo, ccd: Option<u32>, energy: Option<Energy>, pci: Option<Shared> },
    Intel { p: PawnIo, tj_max: f64, energy: Option<Energy> },
}

impl Cpu {
    fn open() -> Result<Self, &'static str> {
        let (vendor, family, model) = cpu_id();
        match vendor.as_str() {
            "AuthenticAMD" if (0x17..=0x1A).contains(&family) => {
                let p = PawnIo::open(AMD)?;
                // Where each chiplet (CCD) reports its own temperature; from Linux' k10temp driver.
                let ccd = match (family, model) {
                    (0x17, 0x31) | (0x17, 0x71) | (0x19, 0x21) => Some(0x59954),
                    (0x19, 0x61) | (0x1A, 0x44) => Some(0x59b08),
                    _ => None,
                };
                let energy = Energy::new(p.msr(0xC001_0299));
                Ok(Cpu::Amd { p, ccd, energy, pci: Shared::new(r"Global\Access_PCI") })
            }
            "GenuineIntel" => {
                let p = PawnIo::open(INTEL)?;
                let tj_max = p.msr(0x1A2).map(|v| ((v >> 16) & 0xFF) as f64).filter(|t| *t > 0.0).unwrap_or(100.0);
                let energy = Energy::new(p.msr(0x606));
                Ok(Cpu::Intel { p, tj_max, energy })
            }
            _ => Err("Not-available-on-this-machine"),
        }
    }

    fn read(&mut self, lines: &mut Vec<String>) {
        match self {
            Cpu::Amd { p, ccd, energy, pci } => {
                // Reads through the chipset's PCI window, which other programs use too.
                let (p, pci) = (&*p, pci.as_ref());
                let smn = |offset| match pci { Some(l) => l.with(|| p.smn(offset)).flatten(), None => p.smn(offset) };
                if let Some(raw) = smn(0x59800) {
                    let mut t = (raw >> 21) as f64 * 0.125;
                    if raw & 0x80000 != 0 || raw & 0x30000 == 0x30000 { t -= 49.0; }
                    lines.push(format!("temp package {t:.1}"));
                }
                for i in 0..8 * ccd.is_some() as u32 {
                    let Some(raw) = ccd.and_then(|base| smn(base + i * 4)) else { continue };
                    let t = ((raw & 0xFFF) as f64 * 125.0 - 305_000.0) / 1000.0;
                    if raw & 0xFFF > 0 && t < 125.0 { lines.push(format!("temp CCD{} {t:.1}", i + 1)); }
                }
                if let Some(w) = energy.as_mut().and_then(|e| e.watts(p.msr(0xC001_029B))) {
                    lines.push(format!("power package {w:.2}"));
                }
            }
            Cpu::Intel { p, tj_max, energy } => {
                if let Some(v) = p.msr(0x1B1).filter(|v| v & (1 << 31) != 0) {
                    lines.push(format!("temp package {:.1}", *tj_max - ((v >> 16) & 0x7F) as f64));
                }
                if let Some(w) = energy.as_mut().and_then(|e| e.watts(p.msr(0x611))) {
                    lines.push(format!("power package {w:.2}"));
                }
            }
        }
    }
}

/// The motherboard's monitoring chip (Super I/O): fans, voltages and board temperatures.
/// Nuvoton NCT6796D–NCT6799D, which share one register layout. Only reads, never changes a setting.
struct Board {
    p: PawnIo,
    base: u16,
    isa: Option<Shared>,
}

impl Board {
    fn open() -> Option<Self> {
        let p = PawnIo::open(LPC).ok()?;
        let isa = Shared::new(r"Global\Access_ISABUS.HTP.Method");
        let found = |p: &PawnIo| -> Option<u16> {
            for (slot, port) in [(0u64, 0x2Eu64), (1, 0x4E)] {
                if !p.act("ioctl_select_slot", &[slot]) { continue; }
                // Enter the chip's configuration mode, the standard way for Nuvoton chips.
                p.act("ioctl_pio_outb", &[port, 0x87]);
                p.act("ioctl_pio_outb", &[port, 0x87]);
                let id = p.call("ioctl_superio_inb", &[0x20]).unwrap_or(0);
                let rev = p.call("ioctl_superio_inb", &[0x21]).unwrap_or(0);
                let known = matches!((id, rev), (0xD8, 0x02) | (0xD4, 0x23) | (0xD4, 0x2A) | (0xD4, 0x2B) | (0xD4, 0x51));
                let mut base = 0;
                if known {
                    // Logical device 0x0B is the hardware monitor; its address is in 0x60.
                    p.act("ioctl_superio_outb", &[0x07, 0x0B]);
                    base = p.call("ioctl_superio_inw", &[0x60]).unwrap_or(0) as u16 & 0xFFF8;
                    // Lets the module allow reads from that address and nothing else.
                    p.act("ioctl_find_bars", &[]);
                }
                p.act("ioctl_pio_outb", &[port, 0xAA]);
                if base >= 0x100 { return Some(base); }
            }
            None
        };
        let base = match &isa { Some(l) => l.with(|| found(&p)).flatten(), None => found(&p) }?;
        let b = Board { p, base, isa };
        // A locked chip answers with something else than Nuvoton's vendor ID; then leave it alone.
        let vendor = b.locked(|b| Some((b.reg(0x80, 0x4F)? as u16) << 8 | b.reg(0, 0x4F)? as u16)).flatten();
        (vendor == Some(0x5CA3)).then_some(b)
    }

    fn locked<T>(&self, f: impl FnOnce(&Self) -> T) -> Option<T> {
        match &self.isa { Some(l) => l.with(|| f(self)), None => Some(f(self)) }
    }

    /// One register: choose the bank, then the register, then read it.
    fn reg(&self, bank: u8, reg: u8) -> Option<u8> {
        let (addr, data) = (self.base as u64 + 5, self.base as u64 + 6);
        let ok = self.p.act("ioctl_pio_outb", &[addr, 0x4E]) && self.p.act("ioctl_pio_outb", &[data, bank as u64])
            && self.p.act("ioctl_pio_outb", &[addr, reg as u64]);
        if !ok { return None; }
        self.p.call("ioctl_pio_inb", &[data]).map(|v| v as u8)
    }

    fn read(&self, lines: &mut Vec<String>) {
        let got = self.locked(|b| {
            let mut out = vec![];
            // Voltage inputs in0–in15, 8 mV per step. What each input measures depends on the board.
            let battery_on = b.reg(0, 0x5D).is_some_and(|v| v & 1 == 1);
            for i in 0..16u8 {
                if i == 8 && !battery_on { continue; }
                if let Some(v) = b.reg(4, 0x80 + i).filter(|v| *v > 0) {
                    out.push(format!("volt in{i} {:.3}", v as f64 * 0.008));
                }
            }
            // Temperature inputs, whole degrees.
            for (reg, name) in [(0x90, "SYSTIN"), (0x91, "CPUTIN"), (0x92, "AUXTIN0"), (0x93, "AUXTIN1"), (0x94, "AUXTIN2"), (0x95, "AUXTIN3"), (0x96, "TSENSOR")] {
                if let Some(t) = b.reg(4, reg).map(|v| v as i8 as f64).filter(|t| (5.0..=115.0).contains(t)) {
                    out.push(format!("board {name} {t:.0}"));
                }
            }
            // Fan speed counters, 13 bits each.
            for i in 0..7u8 {
                let r = 0xB0 + i * 2 + if i == 6 { 0x10 } else { 0 };
                if let (Some(hi), Some(lo)) = (b.reg(4, r), b.reg(4, r + 1)) {
                    let count = (hi as u32) << 5 | (lo as u32 & 0x1F);
                    if (0x15..0x1FFF).contains(&count) { out.push(format!("fan {} {:.0}", i + 1, 1.35e6 / count as f64)); }
                }
            }
            let _ = b.reg(0, 0x4E); // leave bank 0 selected, as the firmware expects
            out
        });
        lines.extend(got.unwrap_or_default());
    }
}

/// Runs as administrator: reads the processor's and the motherboard's sensors once a second, and
/// the disks' health once a minute, and writes them to the window as "<kind> <name> <value>" lines.
/// Takes no instructions. The disks need no driver, so they are read without PawnIO too.
pub fn helper(mut out: impl Write) {
    let cpu = Cpu::open();
    let board = Board::open();
    let missing = cpu.as_ref().err().copied();
    let mut cpu = match (cpu, &board) {
        (Ok(c), _) => Some(c),
        (Err(_), Some(_)) => None,
        (Err(e), None) if super::device::helper_disks().is_empty() => { let _ = writeln!(out, "error {e}"); return; }
        (Err(_), None) => None,
    };
    if let Some(e) = missing && writeln!(out, "missing {e}").is_err() { return; }
    // A sleeping hard disk can take seconds to answer, so the disks get their own thread.
    let (tx, disks) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        while tx.send(super::device::helper_disks()).is_ok() { std::thread::sleep(std::time::Duration::from_secs(60)); }
    });
    loop {
        let mut lines = vec![];
        if let Ok(d) = disks.try_recv() {
            lines.extend(d);
            lines.push("disks ready 1".into());
        }
        if let Some(c) = cpu.as_mut() { c.read(&mut lines); }
        if let Some(b) = &board { b.read(&mut lines); }
        if !send(&mut out, &lines) { return; }
    }
}

/// Writes one round and waits a second. False when the window has closed.
fn send(out: &mut impl Write, lines: &[String]) -> bool {
    for l in lines {
        if writeln!(out, "{l}").is_err() { return false; }
    }
    if out.flush().is_err() { return false; }
    std::thread::sleep(std::time::Duration::from_secs(1));
    true
}
