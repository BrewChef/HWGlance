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

/// Signed modules from the official PawnIO.Modules release; see packaging/windows/pawnio.
const AMD: &[u8] = include_bytes!("../../packaging/windows/pawnio/AMDFamily17.bin");
const INTEL: &[u8] = include_bytes!("../../packaging/windows/pawnio/IntelMSR.bin");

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

    /// Calls a function in the module: its name, then the arguments, each 64 bits.
    fn call(&self, name: &str, input: &[u64]) -> Option<u64> {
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
        (ok != 0 && ret >= 8).then_some(out)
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
    // SAFETY: CPUID leaves 0 and 1 exist on every x86-64 processor.
    let (l0, l1) = unsafe { (__cpuid(0), __cpuid(1)) };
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

/// Runs as administrator: reads the processor's temperature and power once a second and writes
/// them to the window as "temp <name> <°C>" and "power <name> <W>" lines. Takes no instructions.
pub fn helper(mut out: impl Write) {
    let (vendor, family, model) = cpu_id();
    let fail = |out: &mut dyn Write, why: &str| { let _ = writeln!(out, "error {why}"); };
    match vendor.as_str() {
        "AuthenticAMD" if (0x17..=0x1A).contains(&family) => {
            let p = match PawnIo::open(AMD) { Ok(p) => p, Err(e) => return fail(&mut out, e) };
            // Where each chiplet (CCD) reports its own temperature; from Linux' k10temp driver.
            let ccd = match (family, model) {
                (0x17, 0x31) | (0x17, 0x71) | (0x19, 0x21) => Some(0x59954),
                (0x19, 0x61) | (0x1A, 0x44) => Some(0x59b08),
                _ => None,
            };
            let mut energy = Energy::new(p.msr(0xC001_0299));
            loop {
                let mut lines = vec![];
                if let Some(raw) = p.smn(0x59800) {
                    let mut t = (raw >> 21) as f64 * 0.125;
                    if raw & 0x80000 != 0 || raw & 0x30000 == 0x30000 { t -= 49.0; }
                    lines.push(format!("temp package {t:.1}"));
                }
                for i in 0..8 * ccd.is_some() as u32 {
                    let Some(raw) = ccd.and_then(|base| p.smn(base + i * 4)) else { continue };
                    let t = ((raw & 0xFFF) as f64 * 125.0 - 305_000.0) / 1000.0;
                    if raw & 0xFFF > 0 && t < 125.0 { lines.push(format!("temp CCD{} {t:.1}", i + 1)); }
                }
                if let Some(w) = energy.as_mut().and_then(|e| e.watts(p.msr(0xC001_029B))) {
                    lines.push(format!("power package {w:.2}"));
                }
                if !send(&mut out, &lines) { return; }
            }
        }
        "GenuineIntel" => {
            let p = match PawnIo::open(INTEL) { Ok(p) => p, Err(e) => return fail(&mut out, e) };
            let tj_max = p.msr(0x1A2).map(|v| ((v >> 16) & 0xFF) as f64).filter(|t| *t > 0.0).unwrap_or(100.0);
            let mut energy = Energy::new(p.msr(0x606));
            loop {
                let mut lines = vec![];
                if let Some(v) = p.msr(0x1B1).filter(|v| v & (1 << 31) != 0) {
                    lines.push(format!("temp package {:.1}", tj_max - ((v >> 16) & 0x7F) as f64));
                }
                if let Some(w) = energy.as_mut().and_then(|e| e.watts(p.msr(0x611))) {
                    lines.push(format!("power package {w:.2}"));
                }
                if !send(&mut out, &lines) { return; }
            }
        }
        _ => fail(&mut out, "Not-available-on-this-machine"),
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
