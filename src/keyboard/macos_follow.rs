//! Content-free native signals; every callback rechecks safety before activity.
use super::*;
use crate::keyboard::{FollowGuard, NativeSignal};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::SyncSender,
};

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOHIDCheckAccess(request_type: u32) -> u32;
    fn IOHIDValueGetTimeStamp(value: Hid) -> u64;
}
#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn IsSecureEventInputEnabled() -> u8;
}
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGSessionCopyCurrentDictionary() -> CFDictionaryRef;
}
#[repr(C)]
struct Timebase {
    numer: u32,
    denom: u32,
}
unsafe extern "C" {
    fn mach_absolute_time() -> u64;
    fn mach_continuous_time() -> u64;
    fn mach_timebase_info(info: *mut Timebase) -> i32;
}

/// Public session keys establish console login, not the screen's lock state.
pub fn follow_access_allowed() -> bool {
    // IOHIDLib.h: ListenEvent = 1; Granted = 0. Unknown is denied here.
    if unsafe { IOHIDCheckAccess(1) != 0 || IsSecureEventInputEnabled() != 0 } {
        return false;
    }
    let session = Owned(unsafe { CGSessionCopyCurrentDictionary() }.cast());
    if session.0.is_null() {
        return false;
    }
    ["kCGSSessionOnConsoleKey", "kCGSessionLoginDoneKey"]
        .iter()
        .all(|key| {
            let key = string(key);
            let value = unsafe { CFDictionaryGetValue(session.0.cast(), key.0) };
            !value.is_null()
                && unsafe {
                    CFGetTypeID(value) == CFBooleanGetTypeID() && CFBooleanGetValue(value.cast())
                }
        })
}

impl Timebase {
    fn duration(&self, ticks: u64) -> Option<Duration> {
        if self.denom == 0 || self.numer == 0 {
            return None;
        }
        let ns = u128::from(ticks) * u128::from(self.numer) / u128::from(self.denom);
        Some(Duration::from_nanos(u64::try_from(ns).ok()?))
    }

    fn sample(&self) -> Option<(Duration, Duration, Instant)> {
        let absolute = self.duration(unsafe { mach_absolute_time() })?;
        let continuous = self.duration(unsafe { mach_continuous_time() })?;
        Some((absolute, continuous, Instant::now()))
    }
}

struct FollowState {
    binding: Keyboard,
    devices: HashSet<usize>,
    guard: FollowGuard,
    clock: Timebase,
    signals: SyncSender<NativeSignal>,
    stop: Arc<AtomicBool>,
    ready: bool,
    unhealthy: bool,
}

impl FollowState {
    fn send(&mut self, signal: NativeSignal) {
        if !self.unhealthy && self.signals.try_send(signal).is_err() {
            // Dropping this sender on exit makes lost presence visible as failure.
            self.unhealthy = true;
        }
    }

    fn unavailable(&mut self) {
        self.send(NativeSignal::Unavailable);
        self.unhealthy = true;
    }

    fn presence(&mut self) {
        self.send(NativeSignal::Presence {
            count: self.guard.count(),
            epoch: self.guard.epoch(),
        });
    }

    /// Runs in both callbacks and the loop, before consuming queued input.
    fn safety_sample(&mut self) -> Option<(Duration, Duration, Instant)> {
        if self.unhealthy || self.stop.load(Ordering::Acquire) {
            return None;
        }
        if !follow_access_allowed() {
            self.unavailable();
            return None;
        }
        let Some((absolute, continuous, instant)) = self.clock.sample() else {
            self.unavailable();
            return None;
        };
        if self.guard.sample(absolute, continuous) && self.ready {
            self.send(NativeSignal::Discontinuity {
                epoch: self.guard.epoch(),
            });
            self.presence();
        }
        (!self.unhealthy).then_some((absolute, continuous, instant))
    }

    fn changed(&mut self, absolute: Duration, continuous: Duration) {
        if self
            .guard
            .presence(self.devices.len(), absolute, continuous)
            && self.ready
        {
            self.presence();
        }
    }
}

unsafe extern "C" fn follow_added(context: *mut c_void, result: i32, _: *mut c_void, device: Hid) {
    let state = unsafe { &mut *context.cast::<FollowState>() };
    let Some((absolute, continuous, _)) = state.safety_sample() else {
        return;
    };
    if result != 0 || device.is_null() {
        state.unavailable();
        return;
    }
    let Some(id) = (unsafe { identity(device) }) else {
        // An unidentifiable manager match cannot safely count as clean absence.
        state.unavailable();
        return;
    };
    if !state.binding.selector.matches(&id) || !state.devices.insert(device as usize) {
        return;
    }
    unsafe {
        CFRetain(device.cast());
    }
    state.changed(absolute, continuous);
}

unsafe extern "C" fn follow_removed(
    context: *mut c_void,
    result: i32,
    _: *mut c_void,
    device: Hid,
) {
    let state = unsafe { &mut *context.cast::<FollowState>() };
    let sample = state.safety_sample();
    if result != 0 {
        state.unavailable();
    }
    if state.devices.remove(&(device as usize)) {
        unsafe {
            CFRelease(device.cast());
        }
        if let Some((absolute, continuous, _)) = sample {
            state.changed(absolute, continuous);
        }
    }
}

unsafe extern "C" fn follow_input(context: *mut c_void, result: i32, _: *mut c_void, value: Hid) {
    let state = unsafe { &mut *context.cast::<FollowState>() };
    let Some((absolute, _, instant)) = state.safety_sample() else {
        return;
    };
    if result != 0 || value.is_null() {
        state.unavailable();
        return;
    }
    if !state.ready || state.guard.count() != 1 {
        return;
    }
    let element = unsafe { IOHIDValueGetElement(value) };
    if element.is_null() {
        return;
    }
    let device = unsafe { IOHIDElementGetDevice(element) };
    // Only check page and whether this is nonzero physical activity. Key usage,
    // text and key values never enter the owned signal or leave this callback.
    if !state.devices.contains(&(device as usize))
        || unsafe {
            IOHIDElementGetUsagePage(element) != 7 || IOHIDValueGetIntegerValue(value) == 0
        }
    {
        return;
    }
    let Some(timestamp) = state
        .clock
        .duration(unsafe { IOHIDValueGetTimeStamp(value) })
    else {
        state.unavailable();
        return;
    };
    if state.guard.activity(timestamp, absolute) {
        let Some(observed_at) = instant.checked_sub(absolute.saturating_sub(timestamp)) else {
            state.unavailable();
            return;
        };
        state.send(NativeSignal::Activity {
            epoch: state.guard.epoch(),
            observed_at,
        });
    }
}

fn matching(binding: &Keyboard) -> Owned {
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
    Owned(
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
    )
}

pub fn observe_follow(
    binding: &Keyboard,
    duration: Duration,
    signals: SyncSender<NativeSignal>,
    stop: Arc<AtomicBool>,
) -> Result<()> {
    if !follow_access_allowed() {
        let _ = signals.try_send(NativeSignal::Unavailable);
        anyhow::bail!(
            "follow observation requires granted Input Monitoring, no secure input, and an interactive console session; run unlocked and respect corporate policy"
        );
    }
    let mut clock = Timebase { numer: 0, denom: 0 };
    ensure!(
        unsafe { mach_timebase_info(&mut clock) } == 0,
        "cannot read monotonic timebase"
    );
    let (absolute, continuous, start) = clock
        .sample()
        .ok_or_else(|| anyhow::anyhow!("invalid monotonic timebase"))?;
    let manager = Owned(unsafe { IOHIDManagerCreate(ptr::null(), 0) }.cast());
    ensure!(!manager.0.is_null(), "cannot create IOHIDManager");
    let manager_ptr = manager.0.cast_mut();
    let matching = matching(binding);
    ensure!(
        !matching.0.is_null(),
        "cannot create HID matching dictionary"
    );
    let mut state = Box::new(FollowState {
        binding: binding.clone(),
        devices: HashSet::new(),
        guard: FollowGuard::new(absolute, continuous),
        clock,
        signals,
        stop,
        ready: false,
        unhealthy: false,
    });
    let context = (&mut *state as *mut FollowState).cast();
    unsafe {
        IOHIDManagerSetDeviceMatching(manager_ptr, matching.0.cast());
        IOHIDManagerRegisterDeviceMatchingCallback(manager_ptr, Some(follow_added), context);
        IOHIDManagerRegisterDeviceRemovalCallback(manager_ptr, Some(follow_removed), context);
        IOHIDManagerRegisterInputValueCallback(manager_ptr, Some(follow_input), context);
    }
    ensure!(
        follow_access_allowed(),
        "follow observation access is unavailable"
    );
    let status = unsafe { IOHIDManagerOpen(manager_ptr, 0) };
    ensure!(status == 0, "{}", open_failure(status));
    let run_loop = unsafe { CFRunLoopGetCurrent() };
    unsafe { IOHIDManagerScheduleWithRunLoop(manager_ptr, run_loop, kCFRunLoopDefaultMode) };
    while start.elapsed() < duration && !state.unhealthy && !state.stop.load(Ordering::Acquire) {
        if state.safety_sample().is_none() {
            break;
        }
        unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.1, 0) };
        let Some((absolute, _, observed_at)) = state.safety_sample() else {
            break;
        };
        if !state.ready {
            // Drain initial matching callbacks before reporting baseline count.
            // Initial presence is a connection token, not a fabricated key press.
            state.ready = true;
            state.presence();
        }
        if state.guard.stable_presence(absolute) {
            state.send(NativeSignal::StablePresence {
                epoch: state.guard.epoch(),
                observed_at,
            });
        }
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
    ensure!(
        !state.unhealthy,
        "follow observer unavailable or signal channel overflow/disconnection"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::Selector;
    use std::sync::mpsc::{TryRecvError, sync_channel};

    fn state(signals: SyncSender<NativeSignal>) -> FollowState {
        FollowState {
            binding: Keyboard {
                logical_id: "test-keyboard".into(),
                selector: Selector {
                    vendor_id: 0x3434,
                    product_id: 1,
                    transport: Transport::Bluetooth,
                    usage_page: 1,
                    usage: 6,
                    serial: Some("test-only".into()),
                    path: None,
                },
            },
            devices: HashSet::new(),
            guard: FollowGuard::new(Duration::ZERO, Duration::ZERO),
            clock: Timebase { numer: 1, denom: 1 },
            signals,
            stop: Arc::new(AtomicBool::new(false)),
            ready: true,
            unhealthy: false,
        }
    }

    #[test]
    fn open_failure_names_exclusive_access_and_permission_separately() {
        let exclusive = open_failure(0xe00002c5_u32 as i32);
        assert!(exclusive.starts_with("IOHIDManagerOpen failed (0xe00002c5)"));
        assert!(exclusive.contains("exclusive access"));
        assert!(exclusive.contains("Karabiner"));
        assert!(!exclusive.contains("Input Monitoring"));
        let denied = open_failure(0xe00002e2_u32 as i32);
        assert!(denied.contains("not permitted"));
        assert!(denied.contains("Input Monitoring"));
        let other = open_failure(0xe00002bc_u32 as i32);
        assert!(other.starts_with("IOHIDManagerOpen failed (0xe00002bc)"));
    }

    #[test]
    fn signal_overflow_terminates_instead_of_silently_losing_presence() {
        let (tx, rx) = sync_channel(1);
        let mut state = state(tx);
        state.presence();
        state.send(NativeSignal::Discontinuity { epoch: 2 });
        assert!(state.unhealthy);
        assert!(matches!(
            rx.try_recv(),
            Ok(NativeSignal::Presence { count: 0, .. })
        ));
        state.send(NativeSignal::Activity {
            epoch: 2,
            observed_at: Instant::now(),
        });
        assert!(matches!(rx.try_recv(), Err(TryRecvError::Empty)));
        drop(state);
        assert!(matches!(rx.try_recv(), Err(TryRecvError::Disconnected)));
    }

    #[test]
    fn unavailable_and_disconnected_channels_stop_observation() {
        let (tx, rx) = sync_channel(1);
        let mut unavailable = state(tx);
        unavailable.unavailable();
        assert!(unavailable.unhealthy);
        assert!(matches!(rx.try_recv(), Ok(NativeSignal::Unavailable)));
        unavailable.presence();
        assert!(matches!(rx.try_recv(), Err(TryRecvError::Empty)));
        let (tx, rx) = sync_channel(1);
        drop(rx);
        let mut disconnected = state(tx);
        disconnected.presence();
        assert!(disconnected.unhealthy);
    }
}
