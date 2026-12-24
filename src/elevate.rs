//! Values that need administrator rights. A small helper runs as root and only ever reads a
//! fixed list of values, while the window keeps running as the user. The helper accepts no
//! instructions from the window, so it cannot be used to read anything else.
use crate::lang::tr;
use std::collections::HashMap;
#[cfg(any(target_os = "linux", windows))]
use std::io::{BufRead, BufReader};
#[cfg(target_os = "linux")]
use std::process::ChildStdin;
#[cfg(target_os = "linux")]
use std::process::{Command, Stdio};
use std::sync::Mutex;

#[derive(Clone, PartialEq)]
pub enum State {
    Off,
    Asking,
    On,
    Failed(String),
}

static STATE: Mutex<State> = Mutex::new(State::Off);
static VALUES: Mutex<Option<HashMap<String, f64>>> = Mutex::new(None);
/// Why the helper runs without the processor's sensors, if it does.
static MISSING: Mutex<Option<String>> = Mutex::new(None);
/// Kept open while the window runs; the helper stops when it closes.
#[cfg(target_os = "linux")]
static LIFELINE: Mutex<Option<ChildStdin>> = Mutex::new(None);

pub fn state() -> State {
    STATE.lock().map(|s| s.clone()).unwrap_or(State::Off)
}

fn set(s: State) {
    if let Ok(mut g) = STATE.lock() { *g = s; }
}

pub fn cpu_missing() -> Option<String> {
    MISSING.lock().ok()?.as_ref().map(|m| tr(m).to_string())
}

/// Whether the helper has read the disks.
pub fn disks_ready() -> bool {
    VALUES.lock().is_ok_and(|g| g.as_ref().is_some_and(|g| g.contains_key("disks ready")))
}

/// Processor power in watts: the sum of the package zones.
pub fn cpu_power() -> Option<f64> {
    let g = VALUES.lock().ok()?;
    let v: Vec<f64> = g.as_ref()?.iter().filter(|(k, _)| k.starts_with("power package")).map(|(_, v)| *v).collect();
    (!v.is_empty()).then(|| v.iter().sum())
}

/// Processor temperature in °C: the package sensor, or else the hottest one.
pub fn cpu_temp() -> Option<f64> {
    let g = VALUES.lock().ok()?;
    let g = g.as_ref()?;
    g.get("temp package").copied()
        .or_else(|| g.iter().filter(|(k, _)| k.starts_with("temp ")).map(|(_, v)| *v).reduce(f64::max))
}

/// Everything the helper reports, as (kind, name, value), sorted by name.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn values() -> Vec<(String, String, f64)> {
    let Ok(g) = VALUES.lock() else { return vec![] };
    let mut v: Vec<(String, String, f64)> = g.iter().flatten().filter_map(|(k, v)| {
        let (kind, name) = k.split_once(' ')?;
        Some((kind.to_string(), name.to_string(), *v))
    }).collect();
    v.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    v
}

/// Reads the helper's lines until it stops. Ok(true) if any value came, Err with the reason it gave.
#[cfg(any(target_os = "linux", windows))]
fn follow(out: impl std::io::Read, repaint: &dyn Fn()) -> Result<bool, State> {
    let mut got_any = false;
    for line in BufReader::new(out).lines().map_while(Result::ok) {
        let mut parts = line.rsplitn(2, ' ');
        let (Some(v), Some(k)) = (parts.next(), parts.next()) else { continue };
        if k == "error" {
            return Err(State::Failed(tr(v.replace('-', " ").as_str()).into()));
        }
        if k == "missing" {
            if let Ok(mut m) = MISSING.lock() { *m = Some(v.replace('-', " ")); }
            continue;
        }
        let Ok(v) = v.parse::<f64>() else { continue };
        if let Ok(mut g) = VALUES.lock() { g.get_or_insert_with(HashMap::new).insert(k.to_string(), v); }
        if !got_any { got_any = true; set(State::On); }
        repaint();
    }
    Ok(got_any)
}

/// Asks for the password through the system's own dialog and starts the helper.
pub fn start(repaint: impl Fn() + Send + 'static) {
    if matches!(state(), State::Asking | State::On) { return; }
    set(State::Asking);
    std::thread::spawn(move || {
        set(run(&repaint));
        repaint();
    });
}

#[cfg(target_os = "linux")]
fn run(repaint: &dyn Fn()) -> State {
    let Ok(exe) = std::env::current_exe() else { return State::Failed(tr("Could not find the program file").into()) };
    // HWGLANCE_ELEVATE=none runs the helper without asking, for testing as root.
    let mut cmd = match std::env::var("HWGLANCE_ELEVATE").as_deref() {
        Ok("none") => Command::new(&exe),
        _ => {
            let mut c = Command::new("pkexec");
            c.arg(&exe);
            c
        }
    };
    let child = cmd.arg("--helper").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound =>
            return State::Failed(tr("pkexec is not installed. Install it with: sudo apt install pkexec").into()),
        Err(e) => return State::Failed(e.to_string()),
    };
    if let Ok(mut l) = LIFELINE.lock() { *l = child.stdin.take(); }
    let Some(out) = child.stdout.take() else { return State::Failed(tr("The helper did not start").into()) };
    let got_any = match follow(out, repaint) {
        Ok(g) => g,
        Err(e) => { let _ = child.kill(); return e; }
    };
    let code = child.wait().ok().and_then(|s| s.code());
    if let Ok(mut g) = VALUES.lock() { *g = None; }
    match code {
        Some(126) | Some(127) => State::Failed(tr("Cancelled, or the password was not accepted").into()),
        _ if got_any => State::Failed(tr("The helper stopped").into()),
        _ => State::Failed(tr("The helper did not start").into()),
    }
}

/// Windows: the helper is started through the system's own approval dialog (UAC) and talks back
/// through a named pipe that only this program created. When the window closes, the pipe breaks
/// and the helper stops.
#[cfg(windows)]
fn run(repaint: &dyn Fn()) -> State {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, GetLastError, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND};
    use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE};
    use windows_sys::Win32::System::Threading::{INFINITE, WaitForSingleObject};
    use windows_sys::Win32::UI::Shell::{SEE_MASK_NO_CONSOLE, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();

    let Ok(exe) = std::env::current_exe() else { return State::Failed(tr("Could not find the program file").into()) };
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    let name = format!(r"\\.\pipe\hwglance-{}-{nanos}", std::process::id());
    let wname = wide(&name);
    // SAFETY: wname is NUL-terminated; one instance, local clients only, data flows only to us.
    let pipe = unsafe {
        CreateNamedPipeW(wname.as_ptr(), PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS, 1, 4096, 4096, 0, std::ptr::null())
    };
    if pipe == INVALID_HANDLE_VALUE { return State::Failed(tr("The helper did not start").into()); }
    // SAFETY: the handle is a valid pipe we own; File closes it when dropped.
    let reader = unsafe { std::fs::File::from_raw_handle(pipe as _) };

    let (verb, file, params) = (wide("runas"), wide(&exe.to_string_lossy()), wide(&format!("--helper {name}")));
    // SAFETY: an all-zero SHELLEXECUTEINFOW is valid; the strings outlive the call.
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NO_CONSOLE;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = params.as_ptr();
    info.nShow = SW_HIDE;
    // SAFETY: info is filled in as the function expects.
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        // SAFETY: reads this thread's last error.
        return if unsafe { GetLastError() } == ERROR_CANCELLED {
            State::Failed(tr("Cancelled").into())
        } else {
            State::Failed(tr("The helper did not start").into())
        };
    }
    // If the helper ends without ever connecting, connect ourselves so the wait below ends.
    let process = info.hProcess as usize;
    std::thread::spawn(move || {
        // SAFETY: the process handle is ours; it is closed once, here.
        unsafe { WaitForSingleObject(process as HANDLE, INFINITE); CloseHandle(process as HANDLE); }
        let _ = std::fs::OpenOptions::new().write(true).open(&name);
    });
    // SAFETY: pipe is valid; "already connected" is also fine.
    unsafe { ConnectNamedPipe(pipe, std::ptr::null_mut()) };
    let got_any = match follow(reader, repaint) {
        Ok(g) => g,
        Err(e) => return e,
    };
    if let Ok(mut g) = VALUES.lock() { *g = None; }
    if got_any { State::Failed(tr("The helper stopped").into()) } else { State::Failed(tr("The helper did not start").into()) }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn run(_: &dyn Fn()) -> State {
    State::Failed(tr("Not available on this system yet").into())
}
