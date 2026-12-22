//! Asks GitHub once at startup whether a newer release exists.
//! The app itself never downloads or installs anything.
use std::time::Duration;

const URL: &str = "https://api.github.com/repos/BrewChef/hwglance/releases/latest";

pub struct Release {
    pub version: String,
    pub page: String,
}

fn parse(v: &str) -> Option<[u32; 3]> {
    let mut parts = v.trim_start_matches('v').split('.').map(|x| x.parse().ok());
    let version = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(version)
}

fn newer(theirs: &str, ours: &str) -> bool {
    matches!((parse(theirs), parse(ours)), (Some(t), Some(o)) if t > o)
}

/// None both when up to date and when the network or GitHub does not answer.
pub fn check() -> Option<Release> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10))).build().into();
    let reply = agent.get(URL)
        .header("User-Agent", concat!("hwglance/", env!("CARGO_PKG_VERSION")))
        .call().ok()?.body_mut().read_to_string().ok()?;
    interpret(&reply, env!("CARGO_PKG_VERSION"))
}

fn interpret(reply: &str, ours: &str) -> Option<Release> {
    let j: serde_json::Value = serde_json::from_str(reply).ok()?;
    let tag = j["tag_name"].as_str()?;
    // GitHub ignores case in owner and repository names, so compare without it.
    let page = j["html_url"].as_str()
        .filter(|s| s.to_lowercase().starts_with("https://github.com/brewchef/hwglance/"))?;
    newer(tag, ours).then(|| Release { version: tag.trim_start_matches('v').into(), page: page.into() })
}

#[cfg(test)]
mod test {
    use super::*;
    #[test]
    fn compares_as_numbers() {
        assert!(newer("v0.10.0", "0.9.3"));
        assert!(!newer("v0.3.0", "0.3.0"));
        assert!(!newer("v0.2.9", "0.3.0"));
        assert!(!newer("junk", "0.3.0"));
    }
    #[test]
    fn interprets_the_reply() {
        let s = r#"{"tag_name":"v0.4.0","html_url":"https://github.com/BrewChef/hwglance/releases/tag/v0.4.0"}"#;
        assert_eq!(interpret(s, "0.3.0").unwrap().version, "0.4.0");
        assert!(interpret(s, "0.4.0").is_none());
        assert!(interpret(r#"{"message":"Not Found"}"#, "0.3.0").is_none());
        assert!(interpret(&s.replace("github.com/BrewChef", "example.com/x"), "0.3.0").is_none());
        assert!(interpret(&s.replace("hwglance", "HWGlance"), "0.3.0").is_some());
    }
}
