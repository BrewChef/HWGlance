//! The System Management Controller in Macs with an Intel processor: temperatures, fans and power.
//! Only reads. Macs with Apple's own processor are read through the macmon library instead.

/// Turns the chip's bytes into a number. `kind` is the type the chip gives, such as "sp78":
/// signed, 7 bits before the point and 8 after.
pub fn decode(kind: &str, b: &[u8]) -> Option<f64> {
    let point = || kind.as_bytes().get(3).and_then(|c| (*c as char).to_digit(16)).map(|n| 2f64.powi(n as i32));
    Some(match (kind, b) {
        ("flt ", [a, b, c, d]) => f32::from_le_bytes([*a, *b, *c, *d]) as f64,
        ("ui8 ", [a]) => *a as f64,
        ("ui16", [a, b]) => u16::from_be_bytes([*a, *b]) as f64,
        ("ui32", [a, b, c, d]) => u32::from_be_bytes([*a, *b, *c, *d]) as f64,
        (k, [a, b]) if k.starts_with("sp") => i16::from_be_bytes([*a, *b]) as f64 / point()?,
        (k, [a, b]) if k.starts_with("fp") => u16::from_be_bytes([*a, *b]) as f64 / point()?,
        _ => return None,
    })
}

#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
pub use chip::Smc;

#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
mod chip {
    use std::ffi::c_void;

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        #[link_name = "mach_task_self_"]
        static TASK: u32;
        fn IOServiceOpen(service: u32, task: u32, kind: u32, connection: *mut u32) -> i32;
        fn IOServiceClose(connection: u32) -> i32;
        fn IOConnectCallStructMethod(connection: u32, selector: u32, input: *const c_void, input_size: usize, output: *mut c_void, output_size: *mut usize) -> i32;
    }

    /// The layout the driver expects: 80 bytes.
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct Message {
        key: u32,
        version: [u16; 3],
        limits: [u32; 4],
        size: u32,
        kind: u32,
        attributes: u8,
        padding: [u8; 3],
        result: u8,
        status: u8,
        command: u8,
        index: u32,
        bytes: [u8; 32],
    }
    const _: () = assert!(std::mem::size_of::<Message>() == 80);

    const READ: u8 = 5;
    const INFO: u8 = 9;

    pub struct Smc(u32);

    impl Smc {
        pub fn open() -> Option<Self> {
            let service = super::super::iokit::all("AppleSMC").into_iter().next()?;
            let mut connection = 0;
            // SAFETY: the service is valid, and the connection is written on success.
            (unsafe { IOServiceOpen(service.raw(), TASK, 0, &mut connection) } == 0).then_some(Self(connection))
        }

        fn call(&self, m: Message) -> Option<Message> {
            let mut out = Message::default();
            let mut size = std::mem::size_of::<Message>();
            // SAFETY: both structs have the size that is given.
            let r = unsafe { IOConnectCallStructMethod(self.0, 2, (&raw const m).cast(), size, (&raw mut out).cast(), &mut size) };
            (r == 0 && out.result == 0).then_some(out)
        }

        pub fn read(&self, key: &str) -> Option<f64> {
            let key = u32::from_be_bytes(key.as_bytes().try_into().ok()?);
            let info = self.call(Message { key, command: INFO, ..Default::default() })?;
            let v = self.call(Message { key, size: info.size, command: READ, ..Default::default() })?;
            let kind = info.kind.to_be_bytes();
            super::decode(std::str::from_utf8(&kind).ok()?, v.bytes.get(..info.size as usize)?).filter(|v| v.is_finite())
        }
    }

    impl Drop for Smc {
        fn drop(&mut self) {
            // SAFETY: the connection is ours and is closed once.
            unsafe { IOServiceClose(self.0) };
        }
    }
}

#[cfg(test)]
mod test {
    use super::decode;
    #[test]
    fn numbers_from_the_chip() {
        assert_eq!(decode("sp78", &[0x3c, 0x80]), Some(60.5));
        assert_eq!(decode("sp78", &[0xff, 0x00]), Some(-1.0));
        assert_eq!(decode("fpe2", &[0x12, 0xc0]), Some(1200.0));
        assert_eq!(decode("sp96", &[0x05, 0x40]), Some(21.0));
        assert_eq!(decode("flt ", &1200f32.to_le_bytes()), Some(1200.0));
        assert_eq!(decode("ch8*", &[1, 2]), None);
    }
}
