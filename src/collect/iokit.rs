//! Reads macOS' own device tree (the IORegistry). Needs no administrator rights.
//! Values are turned into JSON, so the rest of the collector never touches Apple's types.
use core_foundation::array::CFArray;
use core_foundation::base::{CFType, CFTypeRef, TCFType, kCFAllocatorDefault};
use core_foundation::boolean::CFBoolean;
use core_foundation::data::CFData;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef, CFMutableDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use serde_json::Value;
use std::ffi::{CString, c_char};

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> CFMutableDictionaryRef;
    fn IOServiceGetMatchingServices(port: u32, matching: CFDictionaryRef, iterator: *mut u32) -> i32;
    fn IOIteratorNext(iterator: u32) -> u32;
    fn IOObjectRelease(object: u32) -> i32;
    fn IORegistryEntryCreateCFProperty(entry: u32, key: CFStringRef, allocator: *const std::ffi::c_void, options: u32) -> CFTypeRef;
    fn IORegistryEntrySearchCFProperty(entry: u32, plane: *const c_char, key: CFStringRef, allocator: *const std::ffi::c_void, options: u32) -> CFTypeRef;
}

/// A device in the tree. Released when dropped.
pub struct Entry(u32);

impl Drop for Entry {
    fn drop(&mut self) {
        // SAFETY: the object is ours and is released once.
        unsafe { IOObjectRelease(self.0) };
    }
}

/// Every device of a class, subclasses included.
pub fn all(class: &str) -> Vec<Entry> {
    let Ok(name) = CString::new(class) else { return vec![] };
    let mut iterator = 0;
    // SAFETY: the name is NUL-terminated; IOServiceGetMatchingServices takes over the dictionary.
    unsafe {
        let matching = IOServiceMatching(name.as_ptr());
        if matching.is_null() || IOServiceGetMatchingServices(0, matching as CFDictionaryRef, &mut iterator) != 0 { return vec![]; }
        let list = std::iter::from_fn(|| Some(IOIteratorNext(iterator)).filter(|e| *e != 0).map(Entry)).collect();
        IOObjectRelease(iterator);
        list
    }
}

impl Entry {
    #[cfg_attr(target_arch = "aarch64", allow(dead_code))]
    pub fn raw(&self) -> u32 {
        self.0
    }

    pub fn get(&self, key: &str) -> Value {
        let key = CFString::new(key);
        // SAFETY: a returned value follows the create rule, so it is ours to release.
        unsafe { owned(IORegistryEntryCreateCFProperty(self.0, key.as_concrete_TypeRef(), kCFAllocatorDefault as _, 0)) }
    }

    /// The nearest value above this device in the tree, or on the device itself.
    pub fn above(&self, key: &str) -> Value {
        self.search(key, 1 | 2)
    }

    /// The nearest value below this device in the tree, or on the device itself.
    pub fn below(&self, key: &str) -> Value {
        self.search(key, 1)
    }

    fn search(&self, key: &str, options: u32) -> Value {
        let key = CFString::new(key);
        // SAFETY: the plane name is NUL-terminated; a returned value is ours to release.
        unsafe { owned(IORegistryEntrySearchCFProperty(self.0, c"IOService".as_ptr(), key.as_concrete_TypeRef(), kCFAllocatorDefault as _, options)) }
    }
}

/// SAFETY: `r` must be null or a value the caller owns.
unsafe fn owned(r: CFTypeRef) -> Value {
    if r.is_null() { return Value::Null; }
    // SAFETY: not null, and ours.
    json(&unsafe { CFType::wrap_under_create_rule(r) })
}

fn json(v: &CFType) -> Value {
    if let Some(s) = v.downcast::<CFString>() { return s.to_string().into(); }
    if let Some(b) = v.downcast::<CFBoolean>() { return bool::from(b).into(); }
    if let Some(n) = v.downcast::<CFNumber>() {
        return n.to_i64().map(Value::from).or(n.to_f64().map(Value::from)).unwrap_or(Value::Null);
    }
    if let Some(d) = v.downcast::<CFData>() {
        // Names are often stored as bytes with a NUL at the end.
        let b = d.bytes();
        let end = b.iter().rposition(|c| *c != 0).map_or(0, |i| i + 1);
        return match std::str::from_utf8(&b[..end]) {
            Ok(s) if !s.is_empty() && !s.contains(char::is_control) => s.into(),
            _ => Value::Null,
        };
    }
    if let Some(d) = v.downcast::<CFDictionary>() {
        let (keys, values) = d.get_keys_and_values();
        // SAFETY: property lists hold only CF objects, and the dictionary keeps them alive.
        return keys.iter().zip(values).filter_map(|(k, v)| unsafe {
            let k = CFType::wrap_under_get_rule(*k as CFTypeRef).downcast::<CFString>()?;
            Some((k.to_string(), json(&CFType::wrap_under_get_rule(v as CFTypeRef))))
        }).collect::<serde_json::Map<_, _>>().into();
    }
    if let Some(a) = v.downcast::<CFArray>() {
        // SAFETY: as above.
        return a.get_all_values().into_iter().map(|v| unsafe { json(&CFType::wrap_under_get_rule(v as CFTypeRef)) }).collect::<Vec<_>>().into();
    }
    Value::Null
}
