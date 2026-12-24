//! Direct questions to devices and to Windows' device list, where WMI has no answer.
//! Everything here only reads, and works without administrator rights unless stated.
use super::smart::{self, Health};
use std::fs::File;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
use windows_sys::Win32::Devices::Display::*;
use windows_sys::Win32::Foundation::{DEVPROPKEY, GENERIC_READ, GENERIC_WRITE};
use windows_sys::Win32::Storage::FileSystem::{BusTypeAta, BusTypeNvme, BusTypeSata, FILE_SHARE_READ, FILE_SHARE_WRITE};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::*;
use windows_sys::Win32::System::Power::*;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn narrow(w: &[u16]) -> String {
    String::from_utf16_lossy(&w[..w.iter().position(|c| *c == 0).unwrap_or(w.len())]).trim().to_string()
}

/// Opens a device. Access 0 only allows questions about it, which needs no rights.
fn open(path: &str, access: u32) -> Option<File> {
    std::fs::OpenOptions::new().access_mode(access).share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE).open(path).ok()
}

/// Sends one request; `out` receives the answer. Returns the number of bytes in it.
fn ask(f: &File, code: u32, input: &[u8], out: &mut [u8]) -> Option<usize> {
    let mut n = 0u32;
    // SAFETY: both buffers are valid for the lengths given, and the handle is open.
    let ok = unsafe {
        DeviceIoControl(f.as_raw_handle(), code, input.as_ptr().cast(), input.len() as u32,
            out.as_mut_ptr().cast(), out.len() as u32, &mut n, std::ptr::null_mut())
    };
    (ok != 0).then_some(n as usize)
}

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

fn word(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

// ───────────────────────── Disks ─────────────────────────

fn drive(n: u32) -> String {
    format!(r"\\.\PhysicalDrive{n}")
}

fn nvme_log(f: &File) -> Option<Health> {
    const DESCRIPTOR: usize = 8; // version and size, before the protocol part
    const PROTOCOL: usize = 40;
    // Some drivers answer for the disk, others only for its controller.
    [StorageDeviceProtocolSpecificProperty, StorageAdapterProtocolSpecificProperty].into_iter().find_map(|property| {
        let mut q = bytes(&[property as u32, PropertyStandardQuery as u32,
            ProtocolTypeNvme as u32, NVMeDataTypeLogPage as u32, 2, 0, PROTOCOL as u32, 512]);
        q.resize(DESCRIPTOR + PROTOCOL + 512, 0);
        let mut out = vec![0u8; q.len()];
        ask(f, IOCTL_STORAGE_QUERY_PROPERTY, &q, &mut out)?;
        let (at, size) = (word(&out, DESCRIPTOR + 16)? as usize, word(&out, DESCRIPTOR + 20)? as usize);
        if size < 512 { return None; }
        smart::nvme(out.get(DESCRIPTOR + at..DESCRIPTOR + at + 512)?)
    })
}

/// Health of an NVMe disk.
pub fn nvme_health(disk: u32) -> Option<Health> {
    nvme_log(&open(&drive(disk), 0)?)
}

/// The temperature at which the disk itself says it is too hot.
pub fn disk_limit(disk: u32) -> Option<f64> {
    let q = bytes(&[StorageDeviceTemperatureProperty as u32, PropertyStandardQuery as u32, 0]);
    let mut out = [0u8; 256];
    let n = ask(&open(&drive(disk), 0)?, IOCTL_STORAGE_QUERY_PROPERTY, &q, &mut out)?;
    if n < 12 { return None; }
    let limit = |at: usize| Some(i16::from_le_bytes([out[at], out[at + 1]]) as f64).filter(|t| (40.0..=120.0).contains(t));
    limit(8).or(limit(10))
}

/// (bus type, model) of a disk.
fn describe(f: &File) -> Option<(i32, String)> {
    let q = bytes(&[StorageDeviceProperty as u32, PropertyStandardQuery as u32, 0]);
    let mut out = [0u8; 1024];
    let n = ask(f, IOCTL_STORAGE_QUERY_PROPERTY, &q, &mut out)?;
    // STORAGE_DEVICE_DESCRIPTOR holds offsets to zero-terminated texts further out.
    let text = |at: usize| {
        let from = word(&out, at)? as usize;
        let part = out.get(from..n).filter(|_| from > 0)?;
        Some(String::from_utf8_lossy(part.split(|c| *c == 0).next()?).trim().to_string())
    };
    let model = [text(12), text(16)].into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
    Some((word(&out, 28)? as i32, model))
}

/// Health of a SATA disk. Windows only passes this question on for administrators.
fn sata_health(disk: u32, model: &str) -> Option<Health> {
    let f = open(&drive(disk), GENERIC_READ | GENERIC_WRITE)?;
    // SENDCMDINPARAMS: the buffer size, the ATA command "SMART READ DATA", the disk number.
    let mut q = bytes(&[512]);
    q.extend([0xD0, 1, 1, 0x4F, 0xC2, 0xA0, 0xB0, 0]);
    q.push(disk as u8);
    q.resize(33, 0);
    const HEADER: usize = 16;
    let mut out = [0u8; HEADER + 512];
    let n = ask(&f, SMART_RCV_DRIVE_DATA, &q, &mut out)?;
    // The byte after the size is the disk's own error code.
    if out[4] != 0 { return None; }
    smart::sata(out.get(HEADER..n)?, model)
}

/// Everything the administrator helper can add, as "disk <number>/<what> <value>" lines.
pub fn helper_disks() -> Vec<String> {
    let mut lines = vec![];
    for n in 0..32 {
        let Some((bus, model)) = open(&drive(n), 0).and_then(|f| describe(&f)) else { continue };
        let health = match bus {
            b if b == BusTypeSata || b == BusTypeAta => sata_health(n, &model),
            b if b == BusTypeNvme => nvme_health(n),
            _ => None,
        };
        lines.extend(health.into_iter().flatten().map(|(k, v)| format!("disk {n}/{k} {v}")));
    }
    lines
}

// ───────────────────────── PCI Express ─────────────────────────

fn node(id: &str) -> Option<u32> {
    let mut n = 0;
    // SAFETY: the ID is NUL-terminated and n is valid memory.
    (unsafe { CM_Locate_DevNodeW(&mut n, wide(id).as_ptr(), CM_LOCATE_DEVNODE_NORMAL) } == CR_SUCCESS).then_some(n)
}

fn number(node: u32, key: &DEVPROPKEY) -> Option<u32> {
    let (mut kind, mut v, mut size) = (0, [0u8; 4], 4u32);
    // SAFETY: v has room for the size given.
    let r = unsafe { CM_Get_DevNode_PropertyW(node, key, &mut kind, v.as_mut_ptr(), &mut size, 0) };
    (r == CR_SUCCESS && size == 4).then(|| u32::from_le_bytes(v))
}

/// The device's own link, or that of the controller it sits behind (an NVMe disk):
/// ((generation, lanes) now, the same at most).
pub fn pcie_link(id: &str) -> Option<((u32, u32), (u32, u32))> {
    use windows_sys::Win32::NetworkManagement::WiFi::*;
    let mut n = node(id)?;
    for _ in 0..3 {
        let get = |k| number(n, k).filter(|v| *v > 0);
        if let (Some(speed), Some(lanes)) = (get(&DEVPKEY_PciDevice_CurrentLinkSpeed), get(&DEVPKEY_PciDevice_CurrentLinkWidth)) {
            let max = (get(&DEVPKEY_PciDevice_MaxLinkSpeed).unwrap_or(speed), get(&DEVPKEY_PciDevice_MaxLinkWidth).unwrap_or(lanes));
            return (speed <= 7 && lanes <= 32).then_some(((speed, lanes), max));
        }
        // A PCI device without a link of its own must not borrow the one above it.
        if id.to_uppercase().starts_with("PCI\\") { return None; }
        let mut up = 0;
        // SAFETY: up is valid memory.
        if unsafe { CM_Get_Parent(&mut up, n, 0) } != CR_SUCCESS { return None; }
        n = up;
    }
    None
}

// ───────────────────────── Displays ─────────────────────────

pub struct Screen {
    /// The device path as WMI spells it: DISPLAY\MAKER\INSTANCE, in capitals.
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub hz: f64,
    /// The highest refresh rate Windows offers at this resolution.
    pub max_hz: u32,
    pub connection: Option<&'static str>,
}

/// `\\?\DISPLAY#GSM5B7F#5&1a&0&UID4352#{…}` → `DISPLAY\GSM5B7F\5&1A&0&UID4352`
fn wmi_id(path: &str) -> String {
    let p = path.trim_start_matches(r"\\?\");
    p.split("#{").next().unwrap_or(p).replace('#', "\\").to_uppercase()
}

fn max_hz(gdi_name: &[u16], width: u32, height: u32) -> u32 {
    use windows_sys::Win32::Graphics::Gdi::{DEVMODEW, EnumDisplaySettingsW};
    let mut best = 0;
    for i in 0..10_000 {
        let mut m = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
        // SAFETY: the name comes NUL-terminated from Windows and m has its size filled in.
        if unsafe { EnumDisplaySettingsW(gdi_name.as_ptr(), i, &mut m) } == 0 { break; }
        if (m.dmPelsWidth, m.dmPelsHeight) == (width, height) { best = best.max(m.dmDisplayFrequency); }
    }
    best
}

/// The displays in use, with how Windows drives them.
pub fn screens() -> Vec<Screen> {
    let (mut np, mut nm) = (0, 0);
    // SAFETY: only writes the two counts.
    if unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) } != 0 { return vec![]; }
    let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
    let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
    // SAFETY: the arrays have the lengths given.
    if unsafe { QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), std::ptr::null_mut()) } != 0 { return vec![]; }
    paths.truncate(np as usize);
    modes.truncate(nm as usize);
    paths.iter().filter_map(|p| {
        // SAFETY: without the "virtual mode" flag, the union holds a plain index.
        let i = unsafe { p.sourceInfo.Anonymous.modeInfoIdx } as usize;
        let m = modes.get(i).filter(|m| m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE)?;
        // SAFETY: infoType says that this is a source mode.
        let (width, height) = unsafe { (m.Anonymous.sourceMode.width, m.Anonymous.sourceMode.height) };
        let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
        target.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, size: std::mem::size_of_val(&target) as u32,
            adapterId: p.targetInfo.adapterId, id: p.targetInfo.id,
        };
        let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
        source.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, size: std::mem::size_of_val(&source) as u32,
            adapterId: p.sourceInfo.adapterId, id: p.sourceInfo.id,
        };
        // SAFETY: the header gives the kind and size of the struct it starts.
        if unsafe { DisplayConfigGetDeviceInfo(&mut target.header) } != 0 { return None; }
        // SAFETY: as above.
        let named = unsafe { DisplayConfigGetDeviceInfo(&mut source.header) } == 0;
        let r = p.targetInfo.refreshRate;
        Some(Screen {
            id: wmi_id(&narrow(&target.monitorDevicePath)),
            width, height,
            hz: r.Numerator as f64 / r.Denominator.max(1) as f64,
            max_hz: if named { max_hz(&source.viewGdiDeviceName, width, height) } else { 0 },
            connection: match target.outputTechnology {
                DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI => Some("HDMI"),
                DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EXTERNAL => Some("DisplayPort"),
                DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_USB_TUNNEL => Some("USB-C"),
                DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DVI => Some("DVI"),
                DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HD15 => Some("VGA"),
                DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
                    | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS => Some("Built-in"),
                DISPLAYCONFIG_OUTPUT_TECHNOLOGY_MIRACAST => Some("Miracast"),
                _ => None,
            },
        })
    }).collect()
}

// ───────────────────────── Battery ─────────────────────────

pub struct Battery {
    pub name: String,
    pub maker: String,
    pub chemistry: String,
    /// (now, new) in mWh.
    pub capacity: Option<(u32, u32)>,
    pub cycles: u32,
}

/// The batteries that run the PC, straight from their driver.
pub fn batteries() -> Vec<Battery> {
    let mut size = 0;
    // SAFETY: asks only for the length of the list.
    if unsafe { CM_Get_Device_Interface_List_SizeW(&mut size, &GUID_DEVICE_BATTERY, std::ptr::null(), CM_GET_DEVICE_INTERFACE_LIST_PRESENT) } != CR_SUCCESS { return vec![]; }
    let mut list = vec![0u16; size as usize];
    // SAFETY: the list has the length given.
    if unsafe { CM_Get_Device_Interface_ListW(&GUID_DEVICE_BATTERY, std::ptr::null(), list.as_mut_ptr(), size, CM_GET_DEVICE_INTERFACE_LIST_PRESENT) } != CR_SUCCESS { return vec![]; }
    list.split(|c| *c == 0).filter(|p| !p.is_empty()).filter_map(|p| battery(&String::from_utf16_lossy(p))).collect()
}

fn battery(path: &str) -> Option<Battery> {
    let f = open(path, GENERIC_READ | GENERIC_WRITE)?;
    // The tag identifies the battery now in the slot; 0 means that the slot is empty.
    let mut tag = [0u8; 4];
    ask(&f, IOCTL_BATTERY_QUERY_TAG, &[0; 4], &mut tag)?;
    let tag = u32::from_le_bytes(tag);
    if tag == 0 { return None; }
    let query = |level: i32, out: &mut [u8]| ask(&f, IOCTL_BATTERY_QUERY_INFORMATION, &bytes(&[tag, level as u32, 0]), out);
    let text = |level| {
        let mut b = [0u8; 256];
        let n = query(level, &mut b).unwrap_or(0);
        narrow(&b[..n].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
    };
    let mut b = [0u8; std::mem::size_of::<BATTERY_INFORMATION>()];
    query(BatteryInformation, &mut b)?;
    let caps = word(&b, 0)?;
    if caps & BATTERY_IS_SHORT_TERM != 0 { return None; } // a UPS
    let (new, now) = (word(&b, 12)?, word(&b, 16)?);
    // Some batteries count in percent instead of mWh, and all-ones means unknown.
    let real = caps & BATTERY_CAPACITY_RELATIVE == 0 && ![new, now].iter().any(|v| *v == 0 || *v == u32::MAX);
    Some(Battery {
        name: text(BatteryDeviceName),
        maker: text(BatteryManufactureName),
        chemistry: String::from_utf8_lossy(&b[8..12]).trim_matches(['\0', ' ']).to_string(),
        capacity: real.then_some((now, new)),
        cycles: word(&b, 32)?,
    })
}

// ───────────────────────── Security ─────────────────────────

/// The version of the security chip: "2.0" or "1.2".
pub fn tpm() -> Option<&'static str> {
    use windows_sys::Win32::System::TpmBaseServices::*;
    let mut i = TPM_DEVICE_INFO { structVersion: 1, ..Default::default() };
    let size = std::mem::size_of::<TPM_DEVICE_INFO>() as u32;
    // SAFETY: i has the size given.
    if unsafe { Tbsi_GetDeviceInfo(size, (&mut i as *mut TPM_DEVICE_INFO).cast()) } != 0 { return None; }
    match i.tpmVersion { 2 => Some("2.0"), 1 => Some("1.2"), _ => None }
}

pub fn uefi() -> Option<bool> {
    use windows_sys::Win32::System::SystemInformation::*;
    let mut t = 0;
    // SAFETY: t is valid memory.
    if unsafe { GetFirmwareType(&mut t) } == 0 { return None; }
    [(FirmwareTypeUefi, true), (FirmwareTypeBios, false)].iter().find(|(k, _)| *k == t).map(|(_, uefi)| *uefi)
}

/// BitLocker state of each fixed drive, as File Explorer knows it: (drive letter, state).
pub fn bitlocker() -> Vec<(char, i32)> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::{IShellItem2, PropertiesSystem::PSGetPropertyKeyFromName, SHCreateItemFromParsingName};
    use windows::core::{HSTRING, w};
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    const FIXED: u32 = 3;
    // The shell wants a thread of its own kind, so it gets one.
    std::thread::spawn(|| {
        let mut out = vec![];
        // SAFETY: plain COM calls on this thread; the items are released before CoUninitialize.
        unsafe {
            if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() { return out; }
            let mut key = Default::default();
            if PSGetPropertyKeyFromName(w!("System.Volume.BitLockerProtection"), &mut key).is_ok() {
                let present = GetLogicalDrives();
                for (i, letter) in ('A'..='Z').enumerate() {
                    let root = format!("{letter}:\\");
                    if present & 1 << i == 0 || GetDriveTypeW(wide(&root).as_ptr()) != FIXED { continue; }
                    let item: Result<IShellItem2, _> = SHCreateItemFromParsingName(&HSTRING::from(root), None);
                    if let Ok(v) = item.and_then(|item| item.GetInt32(&key)) { out.push((letter, v)); }
                }
            }
            CoUninitialize();
        }
        out
    }).join().unwrap_or_default()
}

#[cfg(test)]
mod test {
    #[test]
    fn display_path_as_wmi_spells_it() {
        assert_eq!(super::wmi_id(r"\\?\DISPLAY#GSM5B7F#5&1a2b&0&UID4352#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}"), r"DISPLAY\GSM5B7F\5&1A2B&0&UID4352");
    }

    /// Runs every question on whatever machine the tests run on; none may crash.
    #[test]
    fn questions_do_not_crash() {
        println!("tpm {:?}, uefi {:?}, bitlocker {:?}", super::tpm(), super::uefi(), super::bitlocker());
        println!("{} displays, {} batteries", super::screens().len(), super::batteries().len());
        for l in super::helper_disks() { println!("{l}"); }
        println!("nvme {:?}, limit {:?}", super::nvme_health(0), super::disk_limit(0));
    }
}
