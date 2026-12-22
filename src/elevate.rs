//! Values that need administrator rights. A small helper runs as root and only ever reads a
//! fixed list of values, while the window keeps running as the user. The helper accepts no
//! instructions from the window, so it cannot be used to read anything else.
use crate::lang::tr;
use std::collections::HashMap;
#[cfg(target_os = "linux")]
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
/// Kept open while the window runs; the helper stops when it closes.
#[cfg(target_os = "linux")]
static LIFELINE: Mutex<Option<ChildStdin>> = Mutex::new(None);

pub fn state() -> State {
    STATE.lock().map(|s| s.clone()).unwrap_or(State::Off)
}

fn set(s: State) {
    if let Ok(mut g) = STATE.lock() { *g = s; }
}

/// Processor power in watts: the sum of the package zones.
pub fn cpu_power() -> Option<f64> {
    let g = VALUES.lock().ok()?;
    let v: Vec<f64> = g.as_ref()?.iter().filter(|(k, _)| k.starts_with("power package")).map(|(_, v)| *v).collect();
    (!v.is_empty()).then(|| v.iter().sum())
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
    let mut got_any = false;
    for line in BufReader::new(out).lines().map_while(Result::ok) {
        let mut parts = line.rsplitn(2, ' ');
        let (Some(v), Some(k)) = (parts.next(), parts.next()) else { continue };
        if k == "error" {
            let _ = child.kill();
            return State::Failed(tr(v.replace('-', " ").as_str()).into());
        }
        let Ok(v) = v.parse::<f64>() else { continue };
        if let Ok(mut g) = VALUES.lock() { g.get_or_insert_with(HashMap::new).insert(k.to_string(), v); }
        if !got_any { got_any = true; set(State::On); }
        repaint();
    }
    let code = child.wait().ok().and_then(|s| s.code());
    if let Ok(mut g) = VALUES.lock() { *g = None; }
    match code {
        Some(126) | Some(127) => State::Failed(tr("Cancelled, or the password was not accepted").into()),
        _ if got_any => State::Failed(tr("The helper stopped").into()),
        _ => State::Failed(tr("The helper did not start").into()),
    }
}

#[cfg(not(target_os = "linux"))]
fn run(_: &dyn Fn()) -> State {
    State::Failed(tr("Not available on this system yet").into())
}
