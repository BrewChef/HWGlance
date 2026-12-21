//! Spør GitHub én gang ved oppstart om det finnes en nyere utgave.
//! Ingenting lastes ned eller installeres av appen selv.
use std::time::Duration;

const ADRESSE: &str = "https://api.github.com/repos/BrewChef/maskinblikk/releases/latest";

pub struct Ny {
    pub versjon: String,
    pub side: String,
}

fn tall(v: &str) -> Option<[u32; 3]> {
    let mut d = v.trim_start_matches('v').split('.').map(|x| x.parse().ok());
    let t = [d.next()??, d.next()??, d.next()??];
    d.next().is_none().then_some(t)
}

fn nyere(ute: &str, min: &str) -> bool {
    matches!((tall(ute), tall(min)), (Some(u), Some(m)) if u > m)
}

/// None både når appen er oppdatert og når nettet eller GitHub ikke svarer.
pub fn sjekk() -> Option<Ny> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10))).build().into();
    let svar = agent.get(ADRESSE)
        .header("User-Agent", concat!("maskinblikk/", env!("CARGO_PKG_VERSION")))
        .call().ok()?.body_mut().read_to_string().ok()?;
    tolk(&svar, env!("CARGO_PKG_VERSION"))
}

fn tolk(svar: &str, min: &str) -> Option<Ny> {
    let j: serde_json::Value = serde_json::from_str(svar).ok()?;
    let merke = j["tag_name"].as_str()?;
    let side = j["html_url"].as_str().filter(|s| s.starts_with("https://github.com/BrewChef/maskinblikk/"))?;
    nyere(merke, min).then(|| Ny { versjon: merke.trim_start_matches('v').into(), side: side.into() })
}

#[cfg(test)]
mod test {
    use super::*;
    #[test]
    fn sammenligner_som_tall() {
        assert!(nyere("v0.10.0", "0.9.3"));
        assert!(!nyere("v0.3.0", "0.3.0"));
        assert!(!nyere("v0.2.9", "0.3.0"));
        assert!(!nyere("tull", "0.3.0"));
    }
    #[test]
    fn tolker_svaret() {
        let s = r#"{"tag_name":"v0.4.0","html_url":"https://github.com/BrewChef/maskinblikk/releases/tag/v0.4.0"}"#;
        assert_eq!(tolk(s, "0.3.0").unwrap().versjon, "0.4.0");
        assert!(tolk(s, "0.4.0").is_none());
        assert!(tolk(r#"{"message":"Not Found"}"#, "0.3.0").is_none());
        assert!(tolk(&s.replace("github.com/BrewChef", "example.com/x"), "0.3.0").is_none());
    }
}
