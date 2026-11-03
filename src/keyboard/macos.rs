//! IOHID callbacks stay on one run loop. No seizure, key code extraction, or injection.
#[path = "macos_follow.rs"]
mod follow;
#[path = "macos_registry.rs"]
mod registry;
use super::{Gate, emit};
use crate::{
    config::Keyboard,
    inventory::{Device, Transport},
};
use anyhow::{Result, ensure};
use core_foundation_sys::{base::*, dictionary::*, number::*, runloop::*, string::*};
pub use follow::{follow_access_allowed, observe_follow};
use std::{
    collections::HashSet,
    ffi::{CString, c_void},
    ptr,
    time::{Duration, Instant, SystemTime},
};

type Hid = *mut c_void;
type DeviceCallback = unsafe extern "C" fn(*mut c_void, i32, *mut c_void, Hid);
#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOHIDManagerCreate(allocator: CFAllocatorRef, options: u32) -> Hid;
    fn IOHIDManagerSetDeviceMatching(manager: Hid, matching: CFDictionaryRef);
    fn IOHIDManagerOpen(manager: Hid, options: u32) -> i32;
    fn IOHIDManagerClose(manager: Hid, options: u32) -> i32;
    fn IOHIDManagerScheduleWithRunLoop(manager: Hid, run_loop: CFRunLoopRef, mode: CFStringRef);
    fn IOHIDManagerUnscheduleFromRunLoop(manager: Hid, run_loop: CFRunLoopRef, mode: CFStringRef);
    fn IOHIDManagerRegisterDeviceMatchingCallback(
        manager: Hid,
        callback: Option<DeviceCallback>,
        context: *mut c_void,
    );
    fn IOHIDManagerRegisterDeviceRemovalCallback(
        manager: Hid,
        callback: Option<DeviceCallback>,
        context: *mut c_void,
    );
    fn IOHIDManagerRegisterInputValueCallback(
        manager: Hid,
        callback: Option<DeviceCallback>,
        context: *mut c_void,
    );
    fn IOHIDDeviceGetProperty(device: Hid, key: CFStringRef) -> CFTypeRef;
    fn IOHIDDeviceGetService(device: Hid) -> u32;
    fn IORegistryEntryGetRegistryEntryID(entry: u32, id: *mut u64) -> i32;
    fn IOHIDValueGetElement(value: Hid) -> Hid;
    fn IOHIDValueGetIntegerValue(value: Hid) -> isize;
    fn IOHIDElementGetDevice(element: Hid) -> Hid;
    fn IOHIDElementGetUsagePage(element: Hid) -> u32;
}

struct Owned(CFTypeRef);
impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) }
        }
    }
}
fn string(value: &str) -> Owned {
    let c = CString::new(value).expect("static/property text has no NUL");
    Owned(
        unsafe { CFStringCreateWithCString(ptr::null(), c.as_ptr(), kCFStringEncodingUTF8) }.cast(),
    )
}
unsafe fn property(device: Hid, key: &str) -> CFTypeRef {
    let key = string(key);
    unsafe { IOHIDDeviceGetProperty(device, key.0.cast()) }
}
unsafe fn text_property(device: Hid, key: &str) -> Option<String> {
    let value = unsafe { property(device, key) };
    if value.is_null() || unsafe { CFGetTypeID(value) != CFStringGetTypeID() } {
        return None;
    }
    let mut bytes = [0i8; 512];
    if unsafe {
        CFStringGetCString(
            value.cast(),
            bytes.as_mut_ptr(),
            bytes.len() as isize,
            kCFStringEncodingUTF8,
        )
    } == 0
    {
        return None;
    }
    Some(
        unsafe { std::ffi::CStr::from_ptr(bytes.as_ptr()) }
            .to_string_lossy()
            .into_owned(),
    )
}
unsafe fn number_property(device: Hid, key: &str) -> u16 {
    let value = unsafe { property(device, key) };
    let mut number: i64 = 0;
    if !value.is_null() && unsafe { CFGetTypeID(value) == CFNumberGetTypeID() } {
        unsafe {
            CFNumberGetValue(
                value.cast(),
                kCFNumberSInt64Type,
                (&mut number as *mut i64).cast(),
            )
        };
    }
    u16::try_from(number).unwrap_or(0)
}
unsafe fn identity(device: Hid) -> Option<Device> {
    let mut id = 0;
    if unsafe { IORegistryEntryGetRegistryEntryID(IOHIDDeviceGetService(device), &mut id) } != 0 {
        return None;
    }
    let transport = unsafe { text_property(device, "Transport") }?;
    Some(Device {
        path: format!("DevSrvsID:{id}"),
        vendor_id: unsafe { number_property(device, "VendorID") },
        product_id: unsafe { number_property(device, "ProductID") },
        serial: unsafe { text_property(device, "SerialNumber") },
        product: None,
        transport: if transport.starts_with("Bluetooth") {
            Transport::Bluetooth
        } else {
            Transport::Unknown
        },
        usage_page: unsafe { number_property(device, "PrimaryUsagePage") },
        usage: unsafe { number_property(device, "PrimaryUsage") },
        interface_number: -1,
    })
}

/// Distinguishes a device held exclusively by another process from a permission denial.
fn open_failure(status: i32) -> String {
    // IOReturn.h: kIOReturnExclusiveAccess = 0xe00002c5, kIOReturnNotPermitted = 0xe00002e2.
    let hint = match status as u32 {
        0xe000_02c5 => {
            "; exclusive access: another process has seized the keyboard (for example Karabiner-Elements with Modify events enabled for it). Release it in that tool; this is not a permission denial"
        }
        0xe000_02e2 => {
            "; not permitted: check Input Monitoring for the launching app/binary, then restart. Do not bypass corporate policy"
        }
        _ => "",
    };
    format!("IOHIDManagerOpen failed ({:#x}){hint}", status as u32)
}

struct State {
    binding: Keyboard,
    devices: HashSet<usize>,
    gate: Gate,
    start: Instant,
    io_failed: bool,
}
impl State {
    fn now(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }
    fn presence(&mut self) {
        if let Some(event) = self.gate.presence(self.now(), self.devices.len() == 1) {
            self.io_failed |= emit(&self.binding, "iohid_device", event, self.now()).is_err();
        }
    }
}
unsafe extern "C" fn added(context: *mut c_void, result: i32, _: *mut c_void, device: Hid) {
    if result != 0 || device.is_null() {
        return;
    }
    let state = unsafe { &mut *context.cast::<State>() };
    let Some(id) = (unsafe { identity(device) }) else {
        return;
    };
    if !state.binding.selector.matches(&id) || !state.devices.insert(device as usize) {
        return;
    }
    unsafe {
        CFRetain(device.cast());
    }
    state.presence();
}
unsafe extern "C" fn removed(context: *mut c_void, _: i32, _: *mut c_void, device: Hid) {
    let state = unsafe { &mut *context.cast::<State>() };
    if state.devices.remove(&(device as usize)) {
        unsafe {
            CFRelease(device.cast());
        }
        state.presence();
    }
}
unsafe extern "C" fn input(context: *mut c_void, result: i32, _: *mut c_void, value: Hid) {
    if result != 0 || value.is_null() {
        return;
    }
    let state = unsafe { &mut *context.cast::<State>() };
    let element = unsafe { IOHIDValueGetElement(value) };
    if element.is_null() || state.devices.len() != 1 {
        return;
    }
    let device = unsafe { IOHIDElementGetDevice(element) };
    if !state.devices.contains(&(device as usize)) {
        return;
    }
    if unsafe { IOHIDElementGetUsagePage(element) } != 7 {
        return;
    }
    if unsafe { IOHIDValueGetIntegerValue(value) } == 0 {
        return;
    }
    // Check only keyboard page and nonzero activity; never extract the key usage/code.
    if state.gate.activity(state.now()) {
        state.io_failed |= emit(&state.binding, "iohid_value", "activity", state.now()).is_err();
    }
}

pub fn observe(binding: &Keyboard, duration: Duration) -> Result<()> {
    let manager = Owned(unsafe { IOHIDManagerCreate(ptr::null(), 0) }.cast());
    ensure!(!manager.0.is_null(), "cannot create IOHIDManager");
    let manager_ptr = manager.0.cast_mut();
    let entries = [
        ("VendorID", binding.selector.vendor_id),
        ("ProductID", binding.selector.product_id),
        ("DeviceUsagePage", 1),
        ("DeviceUsage", 6),
    ];
    let mut keys = Vec::new();
    let mut values = Vec::new();
    for (key, number) in entries {
        keys.push(string(key));
        let n = i32::from(number);
        values.push(Owned(
            unsafe { CFNumberCreate(ptr::null(), kCFNumberSInt32Type, (&n as *const i32).cast()) }
                .cast(),
        ));
    }
    if let Some(serial) = &binding.selector.serial {
        keys.push(string("SerialNumber"));
        values.push(string(serial));
    }
    let key_ptrs: Vec<_> = keys.iter().map(|x| x.0).collect();
    let value_ptrs: Vec<_> = values.iter().map(|x| x.0).collect();
    let matching = Owned(
        unsafe {
            CFDictionaryCreate(
                ptr::null(),
                key_ptrs.as_ptr(),
                value_ptrs.as_ptr(),
                keys.len() as isize,
                &kCFTypeDictionaryKeyCallBacks,
                &kCFTypeDictionaryValueCallBacks,
            )
        }
        .cast(),
    );
    ensure!(
        !matching.0.is_null(),
        "cannot create HID matching dictionary"
    );
    let mut state = Box::new(State {
        binding: binding.clone(),
        devices: HashSet::new(),
        gate: Gate::default(),
        start: Instant::now(),
        io_failed: false,
    });
    let context = (&mut *state as *mut State).cast();
    unsafe {
        IOHIDManagerSetDeviceMatching(manager_ptr, matching.0.cast());
        IOHIDManagerRegisterDeviceMatchingCallback(manager_ptr, Some(added), context);
        IOHIDManagerRegisterDeviceRemovalCallback(manager_ptr, Some(removed), context);
        IOHIDManagerRegisterInputValueCallback(manager_ptr, Some(input), context);
    }
    let status = unsafe { IOHIDManagerOpen(manager_ptr, 0) };
    ensure!(status == 0, "{}", open_failure(status));
    let run_loop = unsafe { CFRunLoopGetCurrent() };
    unsafe { IOHIDManagerScheduleWithRunLoop(manager_ptr, run_loop, kCFRunLoopDefaultMode) };
    eprintln!(
        "Diagnostic observer: 2s quarantine, at most 1 activity event/s; automatic switching disabled. Input Monitoring may be required. No events is not proof of permission or device inactivity."
    );
    let mut tick = SystemTime::now();
    while state.start.elapsed() < duration && !state.io_failed {
        let now = SystemTime::now();
        if now
            .duration_since(tick)
            .map_or(true, |d| d > Duration::from_secs(2))
        {
            state.gate.discontinuity(state.now());
        }
        tick = now;
        unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.1, 0) };
        state.presence();
    }
    unsafe {
        IOHIDManagerUnscheduleFromRunLoop(manager_ptr, run_loop, kCFRunLoopDefaultMode);
        IOHIDManagerRegisterDeviceMatchingCallback(manager_ptr, None, ptr::null_mut());
        IOHIDManagerRegisterDeviceRemovalCallback(manager_ptr, None, ptr::null_mut());
        IOHIDManagerRegisterInputValueCallback(manager_ptr, None, ptr::null_mut());
        for device in state.devices.drain() {
            CFRelease((device as Hid).cast());
        }
        IOHIDManagerClose(manager_ptr, 0);
    }
    ensure!(!state.io_failed, "observer output failed");
    Ok(())
}
