use crate::modell::*;
use std::fmt::Write;

pub const SKJULT: &str = "(skjult)";
pub fn vis(f: &Felt, private: bool) -> &str {
    if f.privat && !private { SKJULT } else { &f.verdi }
}

fn tidspunkt() -> String {
    crate::samle::klokke().map(|(d, k)| format!("{d} kl. {k}")).unwrap_or_default()
}

pub fn tekst(s: &[Seksjon], a: &[Avlesning], private: bool) -> String {
    let mut u = format!("Maskinblikk {}\n", tidspunkt());
    for s in s {
        let _ = writeln!(u, "\n━━ {} ━━", s.navn.to_uppercase());
        for e in &s.enheter {
            let _ = writeln!(u, "  {}", e.navn);
            for f in &e.felt {
                let _ = writeln!(u, "    {:<28} {}", f.navn, vis(f, private));
            }
        }
    }
    let _ = writeln!(u, "\n━━ SENSORER ━━");
    let mut g = "";
    for a in a {
        if a.gruppe != g {
            g = &a.gruppe;
            let _ = writeln!(u, "  {g}");
        }
        let _ = writeln!(u, "    {:<28} {}", a.navn, a.format(a.verdi));
    }
    u
}

pub fn json(s: &[Seksjon], a: &[Avlesning], private: bool) -> String {
    let mut s = s.to_vec();
    if !private {
        for f in s.iter_mut().flat_map(|s| &mut s.enheter).flat_map(|e| &mut e.felt).filter(|f| f.privat) {
            f.verdi = SKJULT.into();
        }
    }
    serde_json::to_string_pretty(&serde_json::json!({ "tidspunkt": tidspunkt(), "maskinvare": s, "sensorer": a })).unwrap_or_default()
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

pub fn html(s: &[Seksjon], a: &[Avlesning], private: bool) -> String {
    let mut u = String::from(r#"<!DOCTYPE html><html lang="nb"><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>Maskinblikk</title>
<style>:root{color-scheme:light dark}body{font:16px/1.5 system-ui,sans-serif;max-width:60rem;margin:2rem auto;padding:0 1rem}
h2{margin:2.5rem 0 .5rem;border-bottom:2px solid #2a9d8f;padding-bottom:.25rem}h3{font-size:1rem;margin:1.25rem 0 .25rem}
table{border-collapse:collapse;width:100%}td{padding:.2rem .5rem .2rem 0;border-bottom:1px solid #8883;vertical-align:top;overflow-wrap:anywhere}td:first-child{width:16rem;opacity:.75}</style><h1>Maskinblikk</h1>"#);
    let _ = write!(u, "<p>{}</p><table>", tidspunkt());
    for s in s { let _ = write!(u, "<tr><td>{}<td>{}", esc(&s.navn), esc(&s.kort)); }
    let _ = write!(u, "</table>");
    for s in s {
        let _ = write!(u, "<h2>{}</h2>", esc(&s.navn));
        for e in &s.enheter {
            let _ = write!(u, "<h3>{}</h3><table>", esc(&e.navn));
            for f in &e.felt { let _ = write!(u, "<tr><td>{}<td>{}", esc(&f.navn), esc(vis(f, private))); }
            let _ = write!(u, "</table>");
        }
    }
    let _ = write!(u, "<h2>Sensorer</h2><table>");
    for a in a { let _ = write!(u, "<tr><td>{}: {}<td>{}", esc(&a.gruppe), esc(&a.navn), a.format(a.verdi)); }
    u + "</table></html>\n"
}
