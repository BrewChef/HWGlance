use crate::lang::{tr, trf};
use crate::model::*;
use std::fmt::Write;

pub fn show(f: &Field, show_private: bool) -> &str {
    if f.private && !show_private { tr("(hidden)") } else { &f.value }
}

fn timestamp() -> String {
    crate::collect::clock().map(|(d, t)| trf("{} at {}", &[&d, &t])).unwrap_or_default()
}

pub fn text(sections: &[Section], readings: &[Reading], show_private: bool) -> String {
    let mut out = format!("HWGlance {}\n", timestamp());
    for s in sections {
        let _ = writeln!(out, "\n━━ {} ━━", s.name.to_uppercase());
        for d in &s.devices {
            let _ = writeln!(out, "  {}", d.name);
            for f in &d.fields {
                let _ = writeln!(out, "    {:<28} {}", f.name, show(f, show_private));
            }
        }
    }
    let hints = crate::collect::hints();
    if !hints.is_empty() {
        let _ = writeln!(out, "\n━━ {} ━━", tr("Hints").to_uppercase());
        for h in hints {
            let _ = writeln!(out, "  {}", h.text);
            if let Some(c) = h.command { let _ = writeln!(out, "    {c}"); }
        }
    }
    let _ = writeln!(out, "\n━━ {} ━━", tr("Sensors").to_uppercase());
    let mut group = "";
    for r in readings {
        if r.group != group {
            group = &r.group;
            let _ = writeln!(out, "  {group}");
        }
        let _ = writeln!(out, "    {:<28} {}", r.name, r.format(r.value));
    }
    out
}

pub fn json(sections: &[Section], readings: &[Reading], show_private: bool) -> String {
    let mut sections = sections.to_vec();
    if !show_private {
        for f in sections.iter_mut().flat_map(|s| &mut s.devices).flat_map(|d| &mut d.fields).filter(|f| f.private) {
            f.value = tr("(hidden)").into();
        }
    }
    serde_json::to_string_pretty(&serde_json::json!({
        "time": timestamp(), "hardware": sections, "sensors": readings
    })).unwrap_or_default()
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

pub fn html(sections: &[Section], readings: &[Reading], show_private: bool) -> String {
    let lang = crate::lang::ALL[crate::lang::get() as usize].1;
    let mut out = format!(r#"<!DOCTYPE html><html lang="{lang}"><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>HWGlance</title>"#);
    out += r#"
<style>:root{color-scheme:light dark}body{font:16px/1.5 system-ui,sans-serif;max-width:60rem;margin:2rem auto;padding:0 1rem}
h2{margin:2.5rem 0 .5rem;border-bottom:2px solid #2a9d8f;padding-bottom:.25rem}h3{font-size:1rem;margin:1.25rem 0 .25rem}
table{border-collapse:collapse;width:100%}td{padding:.2rem .5rem .2rem 0;border-bottom:1px solid #8883;vertical-align:top;overflow-wrap:anywhere}td:first-child{width:16rem;opacity:.75}</style><h1>HWGlance</h1>"#;
    let _ = write!(out, "<p>{}</p><table>", timestamp());
    for s in sections { let _ = write!(out, "<tr><td>{}<td>{}", esc(&s.name), esc(&s.summary)); }
    out += "</table>";
    for s in sections {
        let _ = write!(out, "<h2>{}</h2>", esc(&s.name));
        for d in &s.devices {
            let _ = write!(out, "<h3>{}</h3><table>", esc(&d.name));
            for f in &d.fields { let _ = write!(out, "<tr><td>{}<td>{}", esc(&f.name), esc(show(f, show_private))); }
            out += "</table>";
        }
    }
    let _ = write!(out, "<h2>{}</h2><table>", tr("Sensors"));
    for r in readings { let _ = write!(out, "<tr><td>{}: {}<td>{}", esc(&r.group), esc(&r.name), r.format(r.value)); }
    out + "</table></html>\n"
}
