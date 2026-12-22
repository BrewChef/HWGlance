//! Gives the Windows program its icon and version details. Does nothing elsewhere.
fn main() {
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("packaging/windows/hwglance.ico");
        res.set("FileDescription", "HWGlance");
        res.set("ProductName", "HWGlance");
        res.compile().expect("Windows resources");
    }
}
