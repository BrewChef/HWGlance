#![cfg_attr(windows, windows_subsystem = "windows")]
mod collect;
mod elevate;
mod lang;
mod model;
mod report;
mod update;
mod window;

use lang::tr;

const HELP: &str = "HWGlance - a tidy overview of your hardware

  hwglance                 open the window
  hwglance --text          print the overview in the terminal (works over SSH)
  hwglance --html          print an HTML report
  hwglance --json          print JSON
  --show-private           include serial numbers, product keys, MAC and IP addresses
  --lang en|nb             use this language, just this once
  --offline                do not look for a new version at startup
  --version                print the version number";

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--helper") {
        collect::helper();
        return;
    }
    // A window program on Windows has no console; borrow the terminal it was started from.
    #[cfg(windows)]
    if std::env::args().len() > 1 {
        // SAFETY: AttachConsole has no preconditions; failure only means there is no console.
        unsafe { windows_sys::Win32::System::Console::AttachConsole(windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS) };
    }
    lang::set(lang::detect());
    let mut flags = vec![];
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--text" | "--html" | "--json" | "--show-private" | "--offline" => flags.push(a),
            "--lang" => match args.next().as_deref().and_then(lang::from_code) {
                Some(l) => lang::set(l),
                None => usage(2),
            },
            "--version" => {
                println!("hwglance {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            "--help" | "-h" => usage(0),
            _ => usage(2),
        }
    }
    let has = |f: &str| flags.iter().any(|x| x == f);
    if has("--text") || has("--html") || has("--json") {
        let mut sensors = collect::Sensors::default();
        sensors.read(); // CPU load is a difference and needs two samples
        std::thread::sleep(std::time::Duration::from_millis(500));
        let (hw, readings, p) = (collect::collect(), sensors.read(), has("--show-private"));
        let out = if has("--html") { report::html(&hw, &readings, p) }
            else if has("--json") { report::json(&hw, &readings, p) }
            else { report::text(&hw, &readings, p) };
        // Do not panic when the output is cut short, e.g. by "| head".
        let _ = std::io::Write::write_all(&mut std::io::stdout(), out.as_bytes());
        return;
    }
    if let Err(e) = window::start(!has("--offline")) {
        eprintln!("{}: {e}\n{}", tr("Could not open a window"), tr("Without a desktop (e.g. over SSH), run: hwglance --text"));
        std::process::exit(1);
    }
}

fn usage(code: i32) -> ! {
    println!("{HELP}");
    std::process::exit(code)
}
