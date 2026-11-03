//! Read-only IOService notifications and snapshots. Never opens a keyboard or reads input.
use super::{Keyboard, Owned, string};
use crate::inventory::{Device, Transport};
use anyhow::{Context, Result, ensure};
use core_foundation_sys::{array::*, base::*, dictionary::*, number::*, runloop::*, string::*};
use std::{
    collections::HashSet,
    ffi::{CStr, c_char, c_void},
    ptr,
};

const MAX_SERVICES: usize = 128;
const MAX_USAGE_PAIRS: isize = 128;
type NotificationPort = *mut c_void;
type MatchingCallback = unsafe extern "C" fn(*mut c_void, u32);
#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> CFMutableDictionaryRef;
    fn IOServiceGetMatchingServices(
        port: u32,
        matching: CFDictionaryRef,
        iterator: *mut u32,
    ) -> i32;
    fn IOIteratorNext(iterator: u32) -> u32;
    fn IOIteratorIsValid(iterator: u32) -> u32;
    fn IOObjectRelease(object: u32) -> i32;
    fn IORegistryEntryGetRegistryEntryID(entry: u32, id: *mut u64) -> i32;
    fn IORegistryEntryCreateCFProperties(
        entry: u32,
        properties: *mut CFMutableDictionaryRef,
        allocator: CFAllocatorRef,
        options: u32,
    ) -> i32;
    fn IONotificationPortCreate(port: u32) -> NotificationPort;
    fn IONotificationPortDestroy(port: NotificationPort);
    fn IONotificationPortGetRunLoopSource(port: NotificationPort) -> CFRunLoopSourceRef;
    fn IOServiceAddMatchingNotification(
        port: NotificationPort,
        kind: *const c_char,
        matching: CFDictionaryRef,
        callback: MatchingCallback,
        context: *mut c_void,
        notification: *mut u32,
    ) -> i32;
}

struct IoObject(u32);
impl Drop for IoObject {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                IOObjectRelease(self.0);
            }
        }
    }
}

// Do not constrain primary usage: hidapi also exposes secondary DeviceUsagePairs.
fn matching(binding: &Keyboard) -> Result<Owned> {
    let dictionary = Owned(unsafe { IOServiceMatching(c"IOHIDDevice".as_ptr()) }.cast());
    ensure!(
        !dictionary.0.is_null(),
        "cannot create registry matching dictionary"
    );
    let properties = Owned(
        unsafe {
            CFDictionaryCreateMutable(
                ptr::null(),
                0,
                &kCFTypeDictionaryKeyCallBacks,
                &kCFTypeDictionaryValueCallBacks,
            )
        }
        .cast(),
    );
    ensure!(
        !properties.0.is_null(),
        "cannot create registry property match"
    );
    for (key, value) in [
        ("VendorID", binding.selector.vendor_id),
        ("ProductID", binding.selector.product_id),
    ] {
        let key = string(key);
        let value = i32::from(value);
        let number = Owned(
            unsafe {
                CFNumberCreate(
                    ptr::null(),
                    kCFNumberSInt32Type,
                    (&value as *const i32).cast(),
                )
            }
            .cast(),
        );
        ensure!(!number.0.is_null(), "cannot create registry match number");
        unsafe {
            CFDictionarySetValue(properties.0.cast_mut().cast(), key.0, number.0);
        }
    }
    let key = string("IOPropertyMatch");
    unsafe {
        CFDictionarySetValue(dictionary.0.cast_mut().cast(), key.0, properties.0);
    }
    Ok(dictionary)
}

// Both matching APIs consume one reference, including when they fail.
fn consumed_matching(binding: &Keyboard) -> Result<CFDictionaryRef> {
    let dictionary = matching(binding)?;
    let pointer = dictionary.0.cast();
    std::mem::forget(dictionary);
    Ok(pointer)
}

fn property(properties: CFDictionaryRef, name: &str) -> CFTypeRef {
    let key = string(name);
    unsafe { CFDictionaryGetValue(properties, key.0) }
}
fn number(properties: CFDictionaryRef, name: &str) -> Result<Option<u16>> {
    let value = property(properties, name);
    if value.is_null() {
        return Ok(None);
    }
    ensure!(
        unsafe { CFGetTypeID(value) == CFNumberGetTypeID() },
        "invalid registry number"
    );
    let mut result: i64 = 0;
    ensure!(
        unsafe {
            CFNumberGetValue(
                value.cast(),
                kCFNumberSInt64Type,
                (&mut result as *mut i64).cast(),
            )
        },
        "unreadable registry number"
    );
    Ok(Some(
        u16::try_from(result).context("registry number out of range")?,
    ))
}
fn text(properties: CFDictionaryRef, name: &str) -> Result<Option<String>> {
    let value = property(properties, name);
    if value.is_null() {
        return Ok(None);
    }
    ensure!(
        unsafe { CFGetTypeID(value) == CFStringGetTypeID() },
        "invalid registry text"
    );
    let mut bytes = [0i8; 1024];
    ensure!(
        unsafe {
            CFStringGetCString(
                value.cast(),
                bytes.as_mut_ptr(),
                bytes.len() as isize,
                kCFStringEncodingUTF8,
            )
        } != 0,
        "unreadable registry text"
    );
    let value = unsafe { CStr::from_ptr(bytes.as_ptr()) }
        .to_str()?
        .to_owned();
    Ok((!value.is_empty()).then_some(value))
}

fn contains_usage(properties: CFDictionaryRef, page: u16, usage: u16) -> Result<bool> {
    let primary = (
        number(properties, "PrimaryUsagePage")?,
        number(properties, "PrimaryUsage")?,
    );
    let mut found = primary == (Some(page), Some(usage));
    let pairs = property(properties, "DeviceUsagePairs");
    if pairs.is_null() {
        ensure!(
            primary.0.is_some() && primary.1.is_some(),
            "registry usage unavailable"
        );
        return Ok(found);
    }
    ensure!(
        unsafe { CFGetTypeID(pairs) == CFArrayGetTypeID() },
        "invalid registry usage array"
    );
    let count = unsafe { CFArrayGetCount(pairs.cast()) };
    ensure!(
        (0..=MAX_USAGE_PAIRS).contains(&count),
        "excessive registry usage array"
    );
    for index in 0..count {
        let pair = unsafe { CFArrayGetValueAtIndex(pairs.cast(), index) };
        ensure!(
            !pair.is_null() && unsafe { CFGetTypeID(pair) == CFDictionaryGetTypeID() },
            "invalid registry usage pair"
        );
        let p =
            number(pair.cast(), "DeviceUsagePage")?.context("registry usage page unavailable")?;
        let u = number(pair.cast(), "DeviceUsage")?.context("registry usage unavailable")?;
        found |= (p, u) == (page, usage);
    }
    Ok(found)
}

fn identity(properties: CFDictionaryRef, id: u64, binding: &Keyboard) -> Result<Option<Device>> {
    let vendor_id = number(properties, "VendorID")?.context("registry vendor unavailable")?;
    let product_id = number(properties, "ProductID")?.context("registry product unavailable")?;
    let transport = text(properties, "Transport")?.context("registry transport unavailable")?;
    // Physical Bluetooth services only: no USB, receiver or virtual keyboard fallback.
    if vendor_id != binding.selector.vendor_id
        || product_id != binding.selector.product_id
        || !transport.starts_with("Bluetooth")
    {
        return Ok(None);
    }
    if !contains_usage(
        properties,
        binding.selector.usage_page,
        binding.selector.usage,
    )? {
        return Ok(None);
    }
    Ok(Some(Device {
        path: format!("DevSrvsID:{id}"),
        vendor_id,
        product_id,
        serial: text(properties, "SerialNumber")?,
        product: None,
        transport: Transport::Bluetooth,
        usage_page: binding.selector.usage_page,
        usage: binding.selector.usage,
        interface_number: -1,
    }))
}

// IOKitLib.h permits success with a null iterator when no services match.
// A failed query, including a failed query with a null iterator, is never absence.
fn empty_snapshot(status: i32, iterator: u32) -> Result<bool> {
    ensure!(status == 0, "registry enumeration unavailable");
    Ok(iterator == 0)
}

/// Fresh currently matched services, not cached Bluetooth pairing records.
/// Errors are unknown presence, never an empty successful snapshot.
pub(super) fn snapshot(binding: &Keyboard) -> Result<HashSet<u64>> {
    let mut iterator = IoObject(0);
    let status =
        unsafe { IOServiceGetMatchingServices(0, consumed_matching(binding)?, &mut iterator.0) };
    if empty_snapshot(status, iterator.0)? {
        return Ok(HashSet::new());
    }
    let mut matches = HashSet::new();
    let mut visited = 0;
    loop {
        let service = IoObject(unsafe { IOIteratorNext(iterator.0) });
        if service.0 == 0 {
            break;
        }
        visited += 1;
        ensure!(visited <= MAX_SERVICES, "excessive registry services");
        let mut raw = ptr::null_mut();
        let status =
            unsafe { IORegistryEntryCreateCFProperties(service.0, &mut raw, ptr::null(), 0) };
        let properties = Owned(raw.cast());
        ensure!(
            status == 0 && !properties.0.is_null(),
            "registry properties unavailable"
        );
        let mut id = 0;
        ensure!(
            unsafe { IORegistryEntryGetRegistryEntryID(service.0, &mut id) } == 0 && id != 0,
            "registry identity unavailable"
        );
        if let Some(device) = identity(properties.0.cast(), id, binding)?
            && binding.selector.matches(&device)
        {
            matches.insert(id);
        }
    }
    ensure!(
        unsafe { IOIteratorIsValid(iterator.0) } != 0,
        "registry enumeration invalidated"
    );
    Ok(matches)
}

#[derive(Default)]
struct Changes {
    dirty: bool,
    invalid: bool,
}
unsafe extern "C" fn changed(context: *mut c_void, iterator: u32) {
    let changes = unsafe { &mut *context.cast::<Changes>() };
    // Drain the iterator to arm notifications. Excessive work fails closed instead
    // of blocking the run loop indefinitely or silently losing a topology change.
    for _ in 0..=MAX_SERVICES {
        let service = IoObject(unsafe { IOIteratorNext(iterator) });
        if service.0 == 0 {
            changes.invalid |= unsafe { IOIteratorIsValid(iterator) } == 0;
            return;
        }
        changes.dirty = true;
    }
    changes.invalid = true;
}

pub(super) struct Watcher {
    port: NotificationPort,
    source: CFRunLoopSourceRef,
    run_loop: CFRunLoopRef,
    added: IoObject,
    removed: IoObject,
    changes: Box<Changes>,
}
impl Watcher {
    pub(super) fn new(binding: &Keyboard) -> Result<Self> {
        let mut watcher = Self {
            port: unsafe { IONotificationPortCreate(0) },
            source: ptr::null_mut(),
            run_loop: unsafe { CFRunLoopGetCurrent() },
            added: IoObject(0),
            removed: IoObject(0),
            changes: Box::default(),
        };
        ensure!(
            !watcher.port.is_null(),
            "registry notifications unavailable"
        );
        watcher.source = unsafe { IONotificationPortGetRunLoopSource(watcher.port) };
        ensure!(
            !watcher.source.is_null(),
            "registry notification source unavailable"
        );
        let context = (&mut *watcher.changes as *mut Changes).cast();
        for (kind, iterator) in [
            (c"IOServiceFirstMatch", &mut watcher.added),
            (c"IOServiceTerminate", &mut watcher.removed),
        ] {
            ensure!(
                unsafe {
                    IOServiceAddMatchingNotification(
                        watcher.port,
                        kind.as_ptr(),
                        consumed_matching(binding)?,
                        changed,
                        context,
                        &mut iterator.0,
                    )
                } == 0
                    && iterator.0 != 0,
                "cannot subscribe to registry changes"
            );
            unsafe {
                changed(context, iterator.0);
            }
        }
        ensure!(
            !watcher.changes.invalid,
            "initial registry notifications invalid"
        );
        unsafe {
            CFRunLoopAddSource(watcher.run_loop, watcher.source, kCFRunLoopDefaultMode);
        }
        Ok(watcher)
    }
    pub(super) fn take_changed(&mut self) -> Result<bool> {
        ensure!(!self.changes.invalid, "registry notifications invalid");
        Ok(std::mem::take(&mut self.changes.dirty))
    }
}
impl Drop for Watcher {
    fn drop(&mut self) {
        // Same owning thread; remove callbacks before releasing their context.
        if !self.source.is_null() {
            unsafe {
                CFRunLoopRemoveSource(self.run_loop, self.source, kCFRunLoopDefaultMode);
            }
        }
        if !self.port.is_null() {
            unsafe {
                IONotificationPortDestroy(self.port);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::Selector;

    fn dictionary() -> Owned {
        Owned(
            unsafe {
                CFDictionaryCreateMutable(
                    ptr::null(),
                    0,
                    &kCFTypeDictionaryKeyCallBacks,
                    &kCFTypeDictionaryValueCallBacks,
                )
            }
            .cast(),
        )
    }
    fn put(dict: &Owned, key: &str, value: &Owned) {
        let key = string(key);
        unsafe {
            CFDictionarySetValue(dict.0.cast_mut().cast(), key.0, value.0);
        }
    }
    fn integer(value: i32) -> Owned {
        Owned(
            unsafe {
                CFNumberCreate(
                    ptr::null(),
                    kCFNumberSInt32Type,
                    (&value as *const i32).cast(),
                )
            }
            .cast(),
        )
    }
    fn fixture() -> (Owned, Keyboard) {
        let properties = dictionary();
        for (key, value) in [
            ("VendorID", 0x3434),
            ("ProductID", 1),
            ("PrimaryUsagePage", 1),
            ("PrimaryUsage", 6),
        ] {
            put(&properties, key, &integer(value));
        }
        put(&properties, "Transport", &string("Bluetooth Low Energy"));
        put(&properties, "SerialNumber", &string("fixture-only"));
        let binding = Keyboard {
            logical_id: "keyboard".into(),
            selector: Selector {
                vendor_id: 0x3434,
                product_id: 1,
                transport: Transport::Bluetooth,
                usage_page: 1,
                usage: 6,
                serial: Some("fixture-only".into()),
                path: Some("DevSrvsID:42".into()),
            },
        };
        (properties, binding)
    }
    #[test]
    fn successful_null_iterator_is_absence_but_api_failures_are_unknown() {
        assert!(empty_snapshot(0, 0).unwrap());
        assert!(!empty_snapshot(0, 42).unwrap());
        assert!(empty_snapshot(-1, 0).is_err());
        assert!(empty_snapshot(-1, 42).is_err());
    }

    #[test]
    fn identities_preserve_paths_serials_and_reject_virtual_transport() {
        let (properties, binding) = fixture();
        let device = identity(properties.0.cast(), 42, &binding)
            .unwrap()
            .unwrap();
        assert!(binding.selector.matches(&device));
        assert!(
            !binding.selector.matches(
                &identity(properties.0.cast(), 43, &binding)
                    .unwrap()
                    .unwrap()
            )
        );
        put(&properties, "SerialNumber", &string("another-unit"));
        assert!(
            !binding.selector.matches(
                &identity(properties.0.cast(), 42, &binding)
                    .unwrap()
                    .unwrap()
            )
        );
        put(&properties, "Transport", &string("Virtual"));
        assert!(
            identity(properties.0.cast(), 42, &binding)
                .unwrap()
                .is_none()
        );
        put(&properties, "Transport", &string("USB"));
        assert!(
            identity(properties.0.cast(), 42, &binding)
                .unwrap()
                .is_none()
        );
    }
    #[test]
    fn secondary_usage_is_supported_but_malformed_properties_are_not_absence() {
        let (properties, binding) = fixture();
        put(&properties, "PrimaryUsagePage", &integer(12));
        put(&properties, "PrimaryUsage", &integer(1));
        assert!(
            identity(properties.0.cast(), 42, &binding)
                .unwrap()
                .is_none()
        );
        let pair = dictionary();
        put(&pair, "DeviceUsagePage", &integer(1));
        put(&pair, "DeviceUsage", &integer(6));
        let values = [pair.0, pair.0];
        let array = Owned(
            unsafe { CFArrayCreate(ptr::null(), values.as_ptr(), 2, &kCFTypeArrayCallBacks) }
                .cast(),
        );
        put(&properties, "DeviceUsagePairs", &array);
        assert!(
            binding.selector.matches(
                &identity(properties.0.cast(), 42, &binding)
                    .unwrap()
                    .unwrap()
            )
        );
        put(&properties, "DeviceUsagePairs", &string("invalid"));
        assert!(identity(properties.0.cast(), 42, &binding).is_err());
        put(&properties, "Transport", &integer(1));
        assert!(identity(properties.0.cast(), 42, &binding).is_err());
    }
}
