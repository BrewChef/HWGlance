//! Interface language. English is the source text; other languages are lookup tables.
//! To add one: copy `lang/nb.rs`, translate the right-hand side, and list it in `Lang`.
use std::collections::HashMap;
use std::fmt::Display;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

mod nb;

#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(u8)]
pub enum Lang {
    En = 0,
    Nb = 1,
}
pub const ALL: [(Lang, &str, &str); 2] = [(Lang::En, "en", "English"), (Lang::Nb, "nb", "Norsk")];

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn get() -> Lang {
    if CURRENT.load(Ordering::Relaxed) == Lang::Nb as u8 { Lang::Nb } else { Lang::En }
}
pub fn set(l: Lang) {
    CURRENT.store(l as u8, Ordering::Relaxed);
}

pub fn from_code(code: &str) -> Option<Lang> {
    match code.trim().split(['_', '.', '-', '@']).next()?.to_lowercase().as_str() {
        "nb" | "no" | "nn" => Some(Lang::Nb),
        "en" => Some(Lang::En),
        _ => None,
    }
}

fn settings_file() -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = var("XDG_CONFIG_HOME").or_else(|| var("APPDATA")).or_else(|| Some(var("HOME")?.join(".config")))?;
    Some(base.join("hwglance").join("language"))
}

/// Saved choice first, then the system language, otherwise English.
pub fn detect() -> Lang {
    let saved = settings_file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|s| from_code(&s));
    let system = || ["LC_ALL", "LC_MESSAGES", "LANG"].iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty())).and_then(|v| from_code(&v));
    // Windows and macOS do not use LANG; ask the system instead.
    #[cfg(not(target_os = "linux"))]
    let system = || system().or_else(|| sys_locale::get_locale().and_then(|l| from_code(&l)));
    saved.or_else(system).unwrap_or(Lang::En)
}

pub fn save(l: Lang) -> std::io::Result<()> {
    let Some(file) = settings_file() else { return Ok(()) };
    if let Some(dir) = file.parent() { std::fs::create_dir_all(dir)?; }
    std::fs::write(file, ALL[l as usize].1)
}

fn table() -> &'static HashMap<&'static str, &'static str> {
    static T: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    T.get_or_init(|| nb::TEXT.iter().copied().collect())
}

/// Translate. Unknown text (such as product names) is returned unchanged.
pub fn tr(s: &str) -> &str {
    match get() {
        Lang::En => s,
        Lang::Nb => table().get(s).copied().unwrap_or(s),
    }
}

/// Translate a template and fill each `{}` in order. Floats get the local decimal separator.
pub fn trf(template: &str, values: &[&dyn Display]) -> String {
    let mut out = String::new();
    let mut values = values.iter();
    for (i, part) in tr(template).split("{}").enumerate() {
        if i > 0 && let Some(v) = values.next() { out += &v.to_string(); }
        out += part;
    }
    out
}

pub fn dec() -> &'static str {
    if get() == Lang::Nb { "," } else { "." }
}

pub fn date(y: i32, m: i32, d: i32) -> String {
    if get() == Lang::Nb { format!("{d:02}.{m:02}.{y}") } else { format!("{y}-{m:02}-{d:02}") }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn language_codes() {
        assert_eq!(from_code("nb_NO.UTF-8"), Some(Lang::Nb));
        assert_eq!(from_code("en_US.UTF-8"), Some(Lang::En));
        assert_eq!(from_code("C.UTF-8"), None);
    }

    /// Every translatable literal in the source must exist in the table.
    #[test]
    fn nothing_untranslated() {
        let mut missing = vec![];
        for src in [include_str!("collect/linux.rs"), include_str!("collect/windows.rs"), include_str!("collect/macos.rs"), include_str!("report.rs"), include_str!("window.rs")] {
            for call in ["tr(\"", "trf(\"", ".add(\"", ".add_opt(\"", ".private(\"", "Device::new(\""] {
                // An escaped quote is part of the text, not its end.
                for part in src.replace("\\\"", "\u{1}").split(call).skip(1) {
                    let text = part.split('"').next().unwrap().replace('\u{1}', "\"");
                    if !table().contains_key(text.as_str()) { missing.push(text); }
                }
            }
        }
        assert!(missing.is_empty(), "missing in lang/nb.rs: {missing:?}");
    }

    #[test]
    fn same_number_of_placeholders() {
        for (en, nb) in nb::TEXT {
            assert_eq!(en.matches("{}").count(), nb.matches("{}").count(), "{en}");
        }
    }
}
