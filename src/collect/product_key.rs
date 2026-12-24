//! Makes sense of the Windows product key: decodes the stored form, and tells an owner's
//! own key from the general keys Windows installs together with a digital license.

const LETTERS: &[u8; 24] = b"BCDFGHJKMPQRTVWXY2346789";

/// Endings of the general keys Microsoft uses for each edition. They choose the edition,
/// but cannot activate Windows, so they are of no use to keep.
const GENERAL: &[&str] = &[
    "8HVX7", "WXCHW", "6F4BT", "8TYMD", // Home, N, Single Language, Country Specific
    "3V66T", "PKCKT", "2YV77", "WT2RQ", // Pro, N, for Workstations, for Workstations N
    "MHBPB", "QPF8P", "7CFBY", "DRR8H", // Pro Education, N, Education, N
    "8HV2C", "X766F", // Enterprise, N
];

/// The key in the registry value DigitalProductId, as Windows 8 and later store it.
pub fn decode(id: &[u8]) -> Option<String> {
    let mut n: [u8; 15] = id.get(52..67)?.try_into().ok()?;
    if n.iter().all(|b| *b == 0) { return None; }
    let has_n = n[14] & 8 != 0;
    n[14] &= !8;
    // One large little-endian number in base 24, least significant character first.
    let mut digits = [0usize; 25];
    for d in digits.iter_mut().rev() {
        let mut rest = 0;
        for b in n.iter_mut().rev() {
            let v = rest * 256 + *b as usize;
            *b = (v / 24) as u8;
            rest = v % 24;
        }
        *d = rest;
    }
    let mut key: Vec<char> = digits.iter().map(|d| LETTERS[*d] as char).collect();
    if has_n {
        // The first character is not part of the key; it says where the single N belongs.
        key.remove(0);
        key.insert(digits[0], 'N');
    }
    Some(key.chunks(5).map(|g| g.iter().collect::<String>()).collect::<Vec<_>>().join("-"))
}

pub fn is_general(key: &str) -> bool {
    GENERAL.iter().any(|e| key.ends_with(e))
}

/// What can be said about the key Windows uses now.
#[derive(Debug, PartialEq)]
pub enum Installed {
    /// The owner's key, in full.
    Own(String),
    /// A general key. The license is tied to the machine or an organization instead.
    General,
    /// Windows keeps only the last five characters.
    EndingOnly,
}

/// `ending` is what Windows itself reports, and decides whether the decoded key is the one in use.
pub fn installed(decoded: Option<String>, ending: &str, channel: &str) -> Installed {
    if is_general(ending) || channel.eq_ignore_ascii_case("Volume:GVLK") { return Installed::General; }
    match decoded.filter(|k| k.ends_with(ending)) {
        Some(k) => Installed::Own(k),
        None => Installed::EndingOnly,
    }
}

#[cfg(test)]
mod test {
    use super::*;

    /// The reverse of `decode`, for keys with one N.
    fn encode(key: &str) -> Vec<u8> {
        let mut c: Vec<char> = key.chars().filter(|c| *c != '-').collect();
        let at = c.iter().position(|c| *c == 'N').unwrap();
        c.remove(at);
        let mut n = at as u128;
        for c in c { n = n * 24 + LETTERS.iter().position(|l| *l as char == c).unwrap() as u128; }
        let mut id = vec![0u8; 164];
        id[52..67].copy_from_slice(&n.to_le_bytes()[..15]);
        id[66] |= 8;
        id
    }

    #[test]
    fn decodes_the_stored_form() {
        // Made-up keys, with the N first, in the middle and as late as it can be.
        for k in ["NBCDF-GHJKM-PQRTV-WXY23-46789", "BCDFG-HJKMP-QNRTV-WXY23-46789", "98764-32YXW-VTRQP-MKJHG-FDCNB"] {
            assert_eq!(decode(&encode(k)).as_deref(), Some(k));
        }
        assert_eq!(decode(&[0; 164]), None);
        assert_eq!(decode(&[1; 20]), None);
    }

    #[test]
    fn a_general_key_is_never_shown_as_the_owners() {
        let own = || Some("BCDFG-HJKMP-QNRTV-WXY23-46789".to_string());
        assert_eq!(installed(own(), "46789", "Retail"), Installed::Own(own().unwrap()));
        assert_eq!(installed(own(), "3V66T", "Retail"), Installed::General);
        assert_eq!(installed(own(), "46789", "Volume:GVLK"), Installed::General);
        // The registry can hold an older key than the one in use.
        assert_eq!(installed(own(), "BCDFG", "Volume:MAK"), Installed::EndingOnly);
        assert_eq!(installed(None, "BCDFG", "Retail"), Installed::EndingOnly);
    }
}
