use objc2::rc::{Retained, autoreleasepool};
use objc2_foundation::{NSDictionary, NSNumber, NSString};
use serde::Serialize;
use std::{
    ffi::{CStr, c_char, c_void},
    mem::{MaybeUninit, size_of},
    ptr::{NonNull, null},
    sync::OnceLock,
    time::{Duration, Instant},
};

type Cf = *const c_void;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: Cf);
    fn CFGetTypeID(object: Cf) -> usize;
    fn CFDictionaryGetTypeID() -> usize;
    fn CFDictionaryGetValue(dict: Cf, key: Cf) -> Cf;
    fn CFNumberGetTypeID() -> usize;
    fn CFNumberGetValue(number: Cf, kind: isize, value: *mut c_void) -> u8;
    fn CFArrayGetTypeID() -> usize;
    fn CFArrayGetCount(array: Cf) -> isize;
    fn CFArrayGetValueAtIndex(array: Cf, index: isize) -> Cf;
    fn CFStringGetTypeID() -> usize;
    fn CFStringGetCString(value: Cf, buffer: *mut c_char, size: isize, encoding: u32) -> u8;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> *mut c_void;
    fn IOServiceGetMatchingServices(port: u32, matching: Cf, iterator: *mut u32) -> i32;
    fn IOIteratorNext(iterator: u32) -> u32;
    fn IOObjectRelease(object: u32) -> i32;
    fn IORegistryEntryCreateCFProperty(entry: u32, key: Cf, allocator: Cf, options: u32) -> Cf;
}

struct IoObject(u32);

impl Drop for IoObject {
    fn drop(&mut self) {
        // SAFETY: This is an owned, nonzero iterator or service returned by IOKit.
        unsafe { IOObjectRelease(self.0) };
    }
}

// shortcut: the utilization property is driver-specific, add a calibrated source if it disappears.
pub(super) fn gpu_utilization() -> Option<f64> {
    let property = NSString::from_str("PerformanceStatistics");
    let key = NSString::from_str("Device Utilization %");
    // SAFETY: IOKit consumes the matching dictionary and returns owned nonzero handles.
    // The property key bridges to CFString, and Create returns an owned CF object or null.
    unsafe {
        let matching = IOServiceMatching(c"IOAccelerator".as_ptr());
        if matching.is_null() {
            return None;
        }
        let mut iterator = 0;
        if IOServiceGetMatchingServices(0, matching, &mut iterator) != 0 || iterator == 0 {
            return None;
        }
        let iterator = IoObject(iterator);
        std::iter::from_fn(|| {
            let service = IOIteratorNext(iterator.0);
            (service != 0).then(|| IoObject(service))
        })
        .filter_map(|service| {
            let stats = Owned::new(IORegistryEntryCreateCFProperty(
                service.0,
                Retained::as_ptr(&property).cast(),
                null(),
                0,
            ))?;
            utilization(&stats, &key)
        })
        .reduce(f64::max)
    }
}

fn utilization(stats: &Owned, key: &NSString) -> Option<f64> {
    const CF_NUMBER_FLOAT64: isize = 6;
    // SAFETY: stats is retained, key bridges to CFString, and the borrowed value is checked
    // before CFNumberGetValue writes the requested Float64 to the writable f64 buffer.
    unsafe {
        if CFGetTypeID(stats.as_ptr()) != CFDictionaryGetTypeID() {
            return None;
        }
        let number = CFDictionaryGetValue(stats.as_ptr(), std::ptr::from_ref(key).cast());
        if number.is_null() || CFGetTypeID(number) != CFNumberGetTypeID() {
            return None;
        }
        let mut value = 0.0_f64;
        let converted = CFNumberGetValue(
            number,
            CF_NUMBER_FLOAT64,
            std::ptr::from_mut(&mut value).cast(),
        ) != 0;
        (converted && (0.0..=100.0).contains(&value) && value.fract() == 0.0).then_some(value)
    }
}

struct Owned(NonNull<c_void>);

impl Owned {
    // SAFETY: ptr is either null or a Core Foundation object returned with a +1 ownership.
    unsafe fn new(ptr: Cf) -> Option<Self> {
        NonNull::new(ptr.cast_mut()).map(Self)
    }

    fn as_ptr(&self) -> Cf {
        self.0.as_ptr()
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: Owned holds exactly one Core Foundation reference and excludes null.
        unsafe { CFRelease(self.as_ptr()) };
    }
}

type CopyGroup = unsafe extern "C" fn(Cf, Cf, u64, u64, u64) -> Cf;
type Subscribe = unsafe extern "C" fn(Cf, Cf, *mut Cf, u64, Cf) -> Cf;
type CreateSample = unsafe extern "C" fn(Cf, Cf, Cf) -> Cf;
type ChannelString = unsafe extern "C" fn(Cf) -> Cf;
type Format = unsafe extern "C" fn(Cf) -> i32;
type IntegerValue = unsafe extern "C" fn(Cf, i32) -> i64;

macro_rules! symbol {
    ($handle:expr, $name:literal, $signature:ty) => {{
        let address = unsafe { libc::dlsym($handle, $name.as_ptr()) };
        if address.is_null() {
            return None;
        }
        unsafe { std::mem::transmute::<*mut c_void, $signature>(address) }
    }};
}

struct ReportApi {
    copy_group: CopyGroup,
    subscribe: Subscribe,
    create_sample: CreateSample,
    channel_name: ChannelString,
    unit_label: ChannelString,
    format: Format,
    integer_value: IntegerValue,
}

impl ReportApi {
    fn load() -> Option<Self> {
        // SAFETY: This fixed system dylib stays mapped via RTLD_NODELETE. Each resolved
        // symbol is null-checked and cast to its IOReport C ABI before use.
        unsafe {
            let handle = libc::dlopen(
                c"/usr/lib/libIOReport.dylib".as_ptr(),
                libc::RTLD_LAZY | libc::RTLD_LOCAL | libc::RTLD_NODELETE,
            );
            if handle.is_null() {
                return None;
            }
            let api = Self::bind(handle);
            libc::dlclose(handle);
            api
        }
    }

    // SAFETY: The handle belongs to the loaded IOReport library.
    unsafe fn bind(handle: *mut c_void) -> Option<Self> {
        Some(Self {
            copy_group: symbol!(handle, c"IOReportCopyChannelsInGroup", CopyGroup),
            subscribe: symbol!(handle, c"IOReportCreateSubscription", Subscribe),
            create_sample: symbol!(handle, c"IOReportCreateSamples", CreateSample),
            channel_name: symbol!(handle, c"IOReportChannelGetChannelName", ChannelString),
            unit_label: symbol!(handle, c"IOReportChannelGetUnitLabel", ChannelString),
            format: symbol!(handle, c"IOReportChannelGetFormat", Format),
            integer_value: symbol!(handle, c"IOReportSimpleGetIntegerValue", IntegerValue),
        })
    }

    fn counters(&self) -> Option<[Option<Energy>; 2]> {
        let group = NSString::from_str("Energy Model");
        let key = NSString::from_str("IOReportChannels");
        // SAFETY: NSString toll-free bridges to CFString. Copy/Create and the subscribed
        // out-parameter return owned CF objects. Borrowed collection items remain valid
        // until the sample is released. Check dictionary, array and simple channel types.
        unsafe {
            let desired = Owned::new((self.copy_group)(
                Retained::as_ptr(&group).cast(),
                null(),
                0,
                0,
                0,
            ))?;
            let mut subscribed = null();
            let subscription = Owned::new((self.subscribe)(
                null(),
                desired.as_ptr(),
                &mut subscribed,
                0,
                null(),
            ));
            let subscribed = Owned::new(subscribed);
            let subscribed = subscribed?;
            let subscription = subscription?;
            let sample = Owned::new((self.create_sample)(
                subscription.as_ptr(),
                subscribed.as_ptr(),
                null(),
            ))?;
            if CFGetTypeID(sample.as_ptr()) != CFDictionaryGetTypeID() {
                return None;
            }
            let rows = CFDictionaryGetValue(sample.as_ptr(), Retained::as_ptr(&key).cast());
            if rows.is_null() || CFGetTypeID(rows) != CFArrayGetTypeID() {
                return None;
            }
            let count = CFArrayGetCount(rows);
            if !(0..=4096).contains(&count) {
                return None;
            }
            let mut result = [None, None];
            let mut seen = [false, false];
            for index in 0..count {
                let row = CFArrayGetValueAtIndex(rows, index);
                if row.is_null()
                    || CFGetTypeID(row) != CFDictionaryGetTypeID()
                    || (self.format)(row) != 1
                {
                    continue;
                }
                let mut name = [0; 64];
                let component = match read_string((self.channel_name)(row), &mut name) {
                    Some(b"CPU Energy") => 0,
                    Some(b"GPU Energy") => 1,
                    _ => continue,
                };
                if std::mem::replace(&mut seen[component], true) {
                    result[component] = None;
                    continue;
                }
                let mut unit = [0; 16];
                result[component] = read_string((self.unit_label)(row), &mut unit)
                    .and_then(|unit| Energy::new((self.integer_value)(row, 0), unit));
            }
            Some(result)
        }
    }
}

// SAFETY: value is either null or a live CF object borrowed from the current sample.
unsafe fn read_string(value: Cf, bytes: &mut [u8]) -> Option<&[u8]> {
    const UTF8: u32 = 0x0800_0100;
    if value.is_null()
        || unsafe { CFGetTypeID(value) != CFStringGetTypeID() }
        || unsafe {
            CFStringGetCString(value, bytes.as_mut_ptr().cast(), bytes.len() as isize, UTF8)
        } == 0
    {
        return None;
    }
    Some(CStr::from_bytes_until_nul(bytes).ok()?.to_bytes())
}

type CreateHid = unsafe extern "C" fn(Cf) -> Cf;
type SetMatching = unsafe extern "C" fn(Cf, Cf) -> i32;
type CopyServices = unsafe extern "C" fn(Cf) -> Cf;
type CopyProperty = unsafe extern "C" fn(Cf, Cf) -> Cf;
type CopyEvent = unsafe extern "C" fn(Cf, i64, i32, i64) -> Cf;
type GetFloat = unsafe extern "C" fn(Cf, i32) -> f64;

struct HidApi {
    create: CreateHid,
    set_matching: SetMatching,
    services: CopyServices,
    property: CopyProperty,
    event: CopyEvent,
    float: GetFloat,
}

impl HidApi {
    fn load() -> Option<Self> {
        // SAFETY: These fixed symbols are looked up in the linked IOKit framework.
        // A missing or renamed entry point disables this collector.
        let handle = libc::RTLD_DEFAULT;
        Some(Self {
            create: symbol!(handle, c"IOHIDEventSystemClientCreate", CreateHid),
            set_matching: symbol!(handle, c"IOHIDEventSystemClientSetMatching", SetMatching),
            services: symbol!(handle, c"IOHIDEventSystemClientCopyServices", CopyServices),
            property: symbol!(handle, c"IOHIDServiceClientCopyProperty", CopyProperty),
            event: symbol!(handle, c"IOHIDServiceClientCopyEvent", CopyEvent),
            float: symbol!(handle, c"IOHIDEventGetFloatValue", GetFloat),
        })
    }

    fn temperatures(&self) -> Option<[Option<f64>; 2]> {
        const TEMPERATURE: i32 = 15;
        let matching = NSDictionary::from_slices(
            &[
                &*NSString::from_str("PrimaryUsagePage"),
                &*NSString::from_str("PrimaryUsage"),
            ],
            &[
                &*NSNumber::numberWithInt(0xff00),
                &*NSNumber::numberWithInt(5),
            ],
        );
        let product = NSString::from_str("Product");
        // SAFETY: The dictionary bridges to CFDictionary and stays alive during discovery.
        // Create/Copy results are owned, and service items are borrowed from the live array.
        // Only matched temperature services are queried with the temperature field.
        unsafe {
            let client = Owned::new((self.create)(null()))?;
            (self.set_matching)(client.as_ptr(), Retained::as_ptr(&matching).cast());
            let services = Owned::new((self.services)(client.as_ptr()))?;
            if CFGetTypeID(services.as_ptr()) != CFArrayGetTypeID() {
                return None;
            }
            let count = CFArrayGetCount(services.as_ptr());
            if !(0..=256).contains(&count) {
                return None;
            }
            let mut result: [Option<f64>; 2] = [None, None];
            for index in 0..count {
                let service = CFArrayGetValueAtIndex(services.as_ptr(), index);
                if service.is_null() {
                    continue;
                }
                let Some(name) =
                    Owned::new((self.property)(service, Retained::as_ptr(&product).cast()))
                else {
                    continue;
                };
                let mut buffer = [0; 96];
                let Some(component) =
                    read_string(name.as_ptr(), &mut buffer).and_then(sensor_component)
                else {
                    continue;
                };
                let Some(event) = Owned::new((self.event)(service, i64::from(TEMPERATURE), 0, 0))
                else {
                    continue;
                };
                let celsius = (self.float)(event.as_ptr(), TEMPERATURE << 16);
                if (1. ..=125.).contains(&celsius) {
                    result[component] =
                        Some(result[component].map_or(celsius, |before| before.max(celsius)));
                }
            }
            Some(result)
        }
    }
}

// shortcut: only explicitly labelled GPU and CPU-cluster sensors are mapped, add other names after hardware verification.
fn sensor_component(name: &[u8]) -> Option<usize> {
    if name.starts_with(b"pACC MTR Temp Sensor") || name.starts_with(b"eACC MTR Temp Sensor") {
        Some(0)
    } else if name.starts_with(b"GPU MTR Temp Sensor") {
        Some(1)
    } else {
        None
    }
}

pub(super) fn temperatures() -> [Option<f64>; 2] {
    static API: OnceLock<Option<HidApi>> = OnceLock::new();
    API.get_or_init(HidApi::load)
        .as_ref()
        .and_then(|api| autoreleasepool(|_| api.temperatures()))
        .unwrap_or_default()
}

#[derive(Clone, Copy)]
struct Energy {
    value: u64,
    joules_per_tick: f64,
}

impl Energy {
    fn new(value: i64, unit: &[u8]) -> Option<Self> {
        let joules_per_tick = match unit {
            b"J" => 1.,
            b"mJ" => 1e-3,
            b"uJ" => 1e-6,
            b"nJ" => 1e-9,
            _ => return None,
        };
        Some(Self {
            value: value.try_into().ok()?,
            joules_per_tick,
        })
    }

    fn watts_since(self, before: Self, elapsed: Duration) -> Option<f64> {
        if elapsed.is_zero() || self.joules_per_tick != before.joules_per_tick {
            return None;
        }
        let delta = self.value.checked_sub(before.value)?;
        Some(delta as f64 * self.joules_per_tick / elapsed.as_secs_f64())
    }
}

// shortcut: IOReport is an undocumented source, add verified channels if the aggregate
// names or ABI change. Keep only numeric baselines between snapshots.
#[derive(Default)]
pub(super) struct PowerSampler(Option<(Instant, [Option<Energy>; 2])>);

impl PowerSampler {
    pub(super) fn sample(&mut self) -> [Option<f64>; 2] {
        static API: OnceLock<Option<ReportApi>> = OnceLock::new();
        let counters = API
            .get_or_init(ReportApi::load)
            .as_ref()
            .and_then(|api| autoreleasepool(|_| api.counters()));
        let current = counters.map(|counters| (Instant::now(), counters));
        let previous = std::mem::replace(&mut self.0, current);
        let Some(((now, current), (then, previous))) = current.zip(previous) else {
            return [None, None];
        };
        std::array::from_fn(|index| {
            current[index]?.watts_since(previous[index]?, now.duration_since(then))
        })
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareSnapshot {
    pub gpu: Option<f64>,
    pub swap_used: Option<u64>,
    pub memory_pressure: Option<&'static str>,
    pub cpu_celsius: Option<f64>,
    pub gpu_celsius: Option<f64>,
    pub cpu_watts: Option<f64>,
    pub gpu_watts: Option<f64>,
}

impl HardwareSnapshot {
    pub(super) fn sample(
        power: &mut PowerSampler,
        [cpu_celsius, gpu_celsius]: [Option<f64>; 2],
    ) -> Self {
        let [cpu_watts, gpu_watts] = power.sample();
        Self {
            gpu: gpu_utilization(),
            // SAFETY: Darwin returns xsw_usage and a C int for these exact named sysctls.
            swap_used: unsafe { sysctl::<libc::xsw_usage>(c"vm.swapusage") }
                .map(|swap| swap.xsu_used),
            memory_pressure: match unsafe { sysctl::<i32>(c"kern.memorystatus_vm_pressure_level") }
            {
                Some(1) => Some("Normal"),
                Some(2) => Some("Warning"),
                Some(4) => Some("Critical"),
                _ => None,
            },
            cpu_celsius,
            gpu_celsius,
            cpu_watts,
            gpu_watts,
        }
    }
}

// SAFETY: T must match the native layout of the named sysctl and accept every returned bit pattern.
unsafe fn sysctl<T: Copy>(name: &CStr) -> Option<T> {
    let mut value = MaybeUninit::<T>::uninit();
    let mut size = size_of::<T>();
    // SAFETY: Callers use the documented integer or xsw_usage layout for the named read-only sysctl.
    // The output buffer is writable and only read following success with the expected full size.
    unsafe {
        (libc::sysctlbyname(
            name.as_ptr(),
            value.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        ) == 0
            && size == size_of::<T>())
        .then(|| value.assume_init())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_utilization_preserves_zero_and_rejects_invalid_properties() {
        let key = NSString::from_str("Device Utilization %");
        for (number, expected) in [(0, Some(0.0)), (100, Some(100.0)), (-1, None), (101, None)] {
            let dictionary =
                NSDictionary::from_slices(&[&*key], &[&*NSNumber::numberWithInt(number)]);
            // SAFETY: into_raw transfers an owned NSDictionary reference, toll-free bridged to CF.
            let stats = unsafe { Owned::new(Retained::into_raw(dictionary).cast()).unwrap() };
            assert_eq!(utilization(&stats, &key), expected);
            assert_eq!(utilization(&stats, &NSString::from_str("missing")), None);
        }
    }

    #[test]
    fn assigns_only_component_specific_temperature_sensors() {
        assert_eq!(sensor_component(b"pACC MTR Temp Sensor2"), Some(0));
        assert_eq!(sensor_component(b"eACC MTR Temp Sensor3"), Some(0));
        assert_eq!(sensor_component(b"GPU MTR Temp Sensor1"), Some(1));
        assert_eq!(sensor_component(b"PMU2 tdie2"), None);
        assert_eq!(sensor_component(b"SOC MTR Temp Sensor1"), None);
    }

    #[test]
    fn converts_energy_deltas_without_inventing_a_value_on_reset_or_unit_change() {
        let elapsed = Duration::from_secs(2);
        for (unit, delta) in [(b"mJ", 1000), (b"uJ", 1_000_000), (b"nJ", 1_000_000_000)] {
            let before = Energy::new(100, unit).unwrap();
            let after = Energy::new(100 + delta, unit).unwrap();
            assert!((after.watts_since(before, elapsed).unwrap() - 0.5).abs() < 1e-9);
            assert_eq!(before.watts_since(after, elapsed), None);
            assert_eq!(after.watts_since(after, elapsed), Some(0.));
        }
        assert!(Energy::new(-1, b"mJ").is_none());
        assert!(Energy::new(0, b"unknown").is_none());
        assert_eq!(
            Energy::new(4, b"mJ")
                .unwrap()
                .watts_since(Energy::new(2, b"uJ").unwrap(), elapsed),
            None
        );
    }
}
