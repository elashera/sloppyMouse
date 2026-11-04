//! Presence-only follow signals from IOKit registry services, never keyboard input.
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
pub fn follow_access() -> crate::keyboard::FollowAccess {
    // IOHIDLib.h: ListenEvent = 1; Granted = 0. Unknown remains denied.
    let input_monitoring = unsafe { IOHIDCheckAccess(1) == 0 };
    let secure_input = unsafe { IsSecureEventInputEnabled() != 0 };
    let session = Owned(unsafe { CGSessionCopyCurrentDictionary() }.cast());
    let logged_in_console = !session.0.is_null()
        && ["kCGSSessionOnConsoleKey", "kCGSessionLoginDoneKey"]
            .iter()
            .all(|key| {
                let key = string(key);
                let value = unsafe { CFDictionaryGetValue(session.0.cast(), key.0) };
                !value.is_null()
                    && unsafe {
                        CFGetTypeID(value) == CFBooleanGetTypeID()
                            && CFBooleanGetValue(value.cast())
                    }
            });
    crate::keyboard::FollowAccess {
        input_monitoring,
        logged_in_console,
        secure_input,
    }
}
fn follow_access_allowed() -> bool {
    follow_access().source_allowed()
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
    devices: HashSet<u64>,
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

    /// Recheck session and clock safety before accepting registry presence.
    fn safety_sample(&mut self) -> Option<(Duration, Duration, Instant)> {
        if self.unhealthy || self.stop.load(Ordering::Acquire) {
            return None;
        }
        if !follow_access_allowed() {
            self.send(NativeSignal::SessionSuspended);
            self.unhealthy = true;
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

    fn reconcile(
        &mut self,
        devices: HashSet<u64>,
        topology_changed: bool,
        absolute: Duration,
        continuous: Duration,
    ) {
        let identity_changed = self.devices != devices;
        if self.ready && (topology_changed || identity_changed) {
            self.guard.topology_changed(absolute);
            self.send(NativeSignal::Discontinuity {
                epoch: self.guard.epoch(),
            });
        }
        self.devices = devices;
        let changed = self
            .guard
            .presence(self.devices.len(), absolute, continuous);
        if !self.ready || changed || topology_changed || identity_changed {
            self.presence();
        }
        self.ready = true;
    }
}

pub fn observe_follow(
    binding: &Keyboard,
    duration: Duration,
    signals: SyncSender<NativeSignal>,
    stop: Arc<AtomicBool>,
) -> Result<()> {
    if !follow_access_allowed() {
        let _ = signals.try_send(NativeSignal::SessionSuspended);
        anyhow::bail!(
            "follow observation requires granted Input Monitoring and a logged-in console session; no permission or session bypass attempted"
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
    let mut state = Box::new(FollowState {
        devices: HashSet::new(),
        guard: FollowGuard::new(absolute, continuous),
        clock,
        signals,
        stop,
        ready: false,
        unhealthy: false,
    });
    let mut watcher = registry::Watcher::new(binding)?;
    while start.elapsed() < duration && !state.unhealthy && !state.stop.load(Ordering::Acquire) {
        if state.safety_sample().is_none() {
            break;
        }
        unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.1, 0) };
        let observed = watcher
            .take_changed()
            .and_then(|changed| registry::snapshot(binding).map(|devices| (changed, devices)));
        let (changed, devices) = match observed {
            Ok(snapshot) => snapshot,
            Err(_) => {
                state.unavailable();
                break;
            }
        };
        let Some((absolute, continuous, observed_at)) = state.safety_sample() else {
            break;
        };
        state.reconcile(devices, changed, absolute, continuous);
        state.send(NativeSignal::Heartbeat {
            count: state.guard.count(),
            epoch: state.guard.epoch(),
            observed_at,
        });
        if state.guard.stable_presence(absolute) && follow_access().destination_allowed() {
            state.send(NativeSignal::StablePresence {
                epoch: state.guard.epoch(),
                observed_at,
            });
        }
    }
    drop(watcher);
    ensure!(
        !state.unhealthy,
        "follow observer unavailable or signal channel overflow/disconnection"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{TryRecvError, sync_channel};

    fn state(signals: SyncSender<NativeSignal>) -> FollowState {
        FollowState {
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
    #[test]
    fn snapshots_reject_ambiguity_and_invalidate_identity_replacement_without_activity() {
        let (tx, rx) = sync_channel(32);
        let mut state = state(tx);
        state.ready = false;
        let at = |ms| Duration::from_millis(ms);
        state.reconcile(HashSet::from([11]), false, at(0), at(0));
        state.reconcile(HashSet::from([11]), false, at(1000), at(1000));
        state.reconcile(HashSet::from([11]), false, at(2000), at(2000));
        assert!(state.guard.stable_presence(at(2000)));
        let epoch = state.guard.epoch();
        state.reconcile(HashSet::from([12]), false, at(2100), at(2100));
        assert!(state.guard.epoch() > epoch);
        assert!(!state.guard.stable_presence(at(2100)));
        let epoch = state.guard.epoch();
        // A remove/re-add of the same service between snapshots is not continuity.
        state.reconcile(HashSet::from([12]), true, at(2200), at(2200));
        assert!(state.guard.epoch() > epoch);
        state.reconcile(HashSet::from([12, 13]), false, at(2300), at(2300));
        assert_eq!(state.guard.count(), 2);
        assert!(!state.guard.stable_presence(at(5000)));
        state.reconcile(HashSet::new(), false, at(2400), at(2400));
        assert!(!state.guard.stable_presence(at(5000)));
        assert!(rx.try_iter().all(|signal| matches!(
            signal,
            NativeSignal::Presence { .. } | NativeSignal::Discontinuity { .. }
        )));
    }
}
