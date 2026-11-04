//! Diagnostic signals only. Activity is not proof of an intentional profile change.
use crate::config::Keyboard;
use anyhow::Result;
use serde::Serialize;
use std::{
    sync::{Arc, atomic::AtomicBool, mpsc::SyncSender},
    time::{Duration, Instant},
};

mod follow;
pub use follow::FollowGuard;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[derive(Debug, Serialize)]
pub struct Event<'a> {
    pub event: &'a str,
    pub logical_device: &'a str,
    pub source: &'a str,
    pub reliability: &'a str,
    pub elapsed_ms: u64,
    pub automatic_switch_eligible: bool,
}

/// A conservative diagnostic debounce, NOT the future coordination state machine.
#[derive(Default)]
pub struct Gate {
    presence: Option<bool>,
    quiet_until: u64,
    last_activity: Option<u64>,
}
impl Gate {
    pub fn presence(&mut self, now: u64, present: bool) -> Option<&'static str> {
        if self.presence == Some(present) {
            return None;
        }
        let first = self.presence.is_none();
        self.presence = Some(present);
        self.discontinuity(now);
        Some(match (first, present) {
            (true, true) => "baseline_present",
            (true, false) => "baseline_unavailable",
            (false, true) => "appeared",
            (false, false) => "disappeared",
        })
    }
    pub fn discontinuity(&mut self, now: u64) {
        self.quiet_until = now + 2000;
    }
    pub fn activity(&mut self, now: u64) -> bool {
        if self.presence != Some(true)
            || now < self.quiet_until
            || self
                .last_activity
                .is_some_and(|last| now.saturating_sub(last) < 1000)
        {
            return false;
        }
        self.last_activity = Some(now);
        true
    }
}

fn emit(binding: &Keyboard, source: &str, event: &str, elapsed_ms: u64) -> std::io::Result<()> {
    use std::io::Write;
    let value = Event {
        event,
        logical_device: &binding.logical_id,
        source,
        reliability: if event == "activity" {
            "device_input_not_profile_intent"
        } else {
            "enumeration_not_activation"
        },
        elapsed_ms,
        automatic_switch_eligible: false,
    };
    let mut out = std::io::stdout().lock();
    serde_json::to_writer(&mut out, &value)?;
    writeln!(out)?;
    out.flush()
}

pub fn observe(binding: &Keyboard, seconds: u64) -> Result<()> {
    binding.selector.validate()?;
    #[cfg(target_os = "macos")]
    return macos::observe(binding, Duration::from_secs(seconds));
    #[cfg(target_os = "windows")]
    return windows::observe(binding, Duration::from_secs(seconds));
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    anyhow::bail!("native observation is implemented only for macOS and Windows");
}

/// Owned, content-free signals for the connection-follow runtime.
/// Activity remains a compatibility/diagnostic field; registry following emits no input.
#[derive(Debug)]
pub enum NativeSignal {
    Presence {
        count: usize,
        epoch: u64,
    },
    Activity {
        epoch: u64,
        observed_at: Instant,
    },
    StablePresence {
        epoch: u64,
        observed_at: Instant,
    },
    Discontinuity {
        epoch: u64,
    },
    Heartbeat {
        count: usize,
        epoch: u64,
        observed_at: Instant,
    },
    Unavailable,
    SessionSuspended,
}

/// Presence/control eligibility is separate from input-related destination safety.
#[derive(Clone, Copy, Debug)]
pub struct FollowAccess {
    pub input_monitoring: bool,
    pub logged_in_console: bool,
    pub secure_input: bool,
}
impl FollowAccess {
    pub fn source_allowed(self) -> bool {
        self.input_monitoring && self.logged_in_console
    }
    pub fn destination_allowed(self) -> bool {
        self.source_allowed() && !self.secure_input
    }
}
/// Checks public permission/session APIs without requesting permission.
/// Secure Input never authorizes a destination, but is not a blanket source ban.
pub fn follow_access() -> FollowAccess {
    #[cfg(target_os = "macos")]
    return macos::follow_access();
    #[cfg(not(target_os = "macos"))]
    FollowAccess {
        input_monitoring: false,
        logged_in_console: false,
        secure_input: true,
    }
}
pub fn follow_access_allowed() -> bool {
    follow_access().source_allowed()
}

/// Runs on its owning observer thread; callbacks never block or use the network.
/// Full/disconnected channels terminate observation rather than losing evidence.
pub fn observe_follow(
    binding: &Keyboard,
    duration: Duration,
    signals: SyncSender<NativeSignal>,
    stop: Arc<AtomicBool>,
) -> Result<()> {
    binding.selector.validate()?;
    #[cfg(target_os = "macos")]
    return macos::observe_follow(binding, duration, signals, stop);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (duration, signals, stop);
        anyhow::bail!("experimental follow observation is implemented only for macOS")
    }
}
