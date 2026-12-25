use serde::Serialize;
use std::ffi::{c_char, c_void};

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> *mut c_void;
    fn IOServiceGetMatchingService(port: u32, matching: *mut c_void) -> u32;
    fn IOObjectRelease(object: u32) -> i32;
    fn IOServiceOpen(service: u32, task: u32, kind: u32, connection: *mut u32) -> i32;
    fn IOServiceClose(connection: u32) -> i32;
    fn IOConnectCallStructMethod(
        connection: u32,
        method: u32,
        input: *const u8,
        input_size: usize,
        output: *mut u8,
        output_size: *mut usize,
    ) -> i32;
}

struct Connection(u32);
impl Drop for Connection {
    fn drop(&mut self) {
        // SAFETY: The owned send right was obtained by IOServiceOpen.
        unsafe { IOServiceClose(self.0) };
    }
}

const MESSAGE_SIZE: usize = 80;
const KEY_SIZE: usize = 28;
const KEY_TYPE: usize = 32;
const RESULT: usize = 40;
const OPERATION: usize = 42;
const PAYLOAD: usize = 48;

impl Connection {
    #[allow(deprecated)]
    fn open() -> Option<Self> {
        // SAFETY: IOKit consumes the matching dictionary and returns an owned service right.
        // The writable connection output is used only on success, and the service is released once.
        unsafe {
            let matching = IOServiceMatching(c"AppleSMC".as_ptr());
            if matching.is_null() {
                return None;
            }
            let service = IOServiceGetMatchingService(0, matching);
            if service == 0 {
                return None;
            }
            let mut connection = 0;
            let result = IOServiceOpen(service, libc::mach_task_self(), 0, &mut connection);
            IOObjectRelease(service);
            (result == 0 && connection != 0).then(|| Self(connection))
        }
    }

    fn call(&self, input: &[u8; MESSAGE_SIZE]) -> Option<[u8; MESSAGE_SIZE]> {
        let mut output = [0; MESSAGE_SIZE];
        let mut size = output.len();
        // SAFETY: Both buffers have the AppleSMC method's 80-byte layout and stay live
        // throughout the synchronous call. We require the full reply and a successful SMC result.
        let result = unsafe {
            IOConnectCallStructMethod(
                self.0,
                2,
                input.as_ptr(),
                input.len(),
                output.as_mut_ptr(),
                &mut size,
            )
        };
        (result == 0 && size == output.len() && output[RESULT] == 0).then_some(output)
    }

    fn read(&self, key: [u8; 4]) -> Option<([u8; 4], [u8; 32], usize)> {
        let mut input = [0; MESSAGE_SIZE];
        input[..4].copy_from_slice(&u32::from_be_bytes(key).to_ne_bytes());
        input[OPERATION] = 9; // Read key metadata.
        let info = self.call(&input)?;
        let size_bytes = info[KEY_SIZE..][..4].try_into().ok()?;
        let size = u32::from_ne_bytes(size_bytes) as usize;
        if !(1..=32).contains(&size) {
            return None;
        }
        let kind = u32::from_ne_bytes(info[KEY_TYPE..][..4].try_into().ok()?).to_be_bytes();
        input[KEY_SIZE..][..4].copy_from_slice(&size_bytes);
        input[OPERATION] = 5; // Read the value.
        Some((kind, self.call(&input)?[PAYLOAD..].try_into().ok()?, size))
    }
}

#[derive(Clone, Copy, Serialize)]
pub struct Fans {
    pub count: u8,
    pub rpm: Option<f64>,
}

// shortcut: AppleSMC is an undocumented read-only source, add another collector if the ABI or keys change.
pub(super) fn fans() -> Option<Fans> {
    let connection = Connection::open()?;
    let (kind, count, size) = connection.read(*b"FNum")?;
    if kind != *b"ui8 " || size != 1 || count[0] > 8 {
        return None;
    }
    let count = count[0];
    let rpm = (0..count)
        .filter_map(|fan| {
            let (kind, value, size) = connection.read([b'F', b'0' + fan, b'A', b'c'])?;
            decode_rpm(kind, &value[..size])
        })
        .reduce(f64::max);
    Some(Fans { count, rpm })
}

fn decode_rpm(kind: [u8; 4], bytes: &[u8]) -> Option<f64> {
    let rpm = match &kind {
        b"flt " => f64::from(f32::from_le_bytes(bytes.try_into().ok()?)),
        b"fpe2" => f64::from(u16::from_be_bytes(bytes.try_into().ok()?)) / 4.,
        _ => return None,
    };
    (0. ..=30_000.).contains(&rpm).then_some(rpm)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_fan_speed_without_treating_invalid_data_as_zero() {
        assert_eq!(decode_rpm(*b"flt ", &1350.5f32.to_le_bytes()), Some(1350.5));
        assert_eq!(decode_rpm(*b"fpe2", &5402u16.to_be_bytes()), Some(1350.5));
        assert_eq!(decode_rpm(*b"flt ", &f32::NAN.to_le_bytes()), None);
        assert_eq!(decode_rpm(*b"fpe2", &[0]), None);
    }
}
