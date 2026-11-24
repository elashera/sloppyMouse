//! Pure timing policy for the native follow observer, separate from diagnostics.
use std::time::Duration;

const CONNECTION_SETTLE: Duration = Duration::from_millis(500);
const QUARANTINE: Duration = Duration::from_secs(2);
const MAX_EVENT_AGE: Duration = Duration::from_millis(250);
// A tiny clock-sampling skew may conservatively restart quarantine under load;
// accepting a sleep/wake gap as healthy activity would be the unsafe tradeoff.
const MAX_CLOCK_SKEW: Duration = Duration::from_millis(1);
const ACTIVITY_INTERVAL: Duration = Duration::from_secs(1);

/// Uses durations in the platform's monotonic absolute and continuous domains.
/// Call `sample` in each callback *before* testing an input value: a wake or
/// blocked run loop must invalidate queued input before it can become activity.
pub struct FollowGuard {
    count: usize,
    epoch: u64,
    epoch_start: Duration,
    quiet_until: Duration,
    recovery_until: Duration,
    last_absolute: Duration,
    last_continuous: Duration,
    last_activity: Option<Duration>,
}

impl FollowGuard {
    pub fn new(absolute: Duration, continuous: Duration) -> Self {
        Self {
            count: 0,
            epoch: 1,
            epoch_start: absolute,
            quiet_until: absolute.saturating_add(QUARANTINE),
            recovery_until: absolute,
            last_absolute: absolute,
            last_continuous: continuous,
            last_activity: None,
        }
    }

    pub fn count(&self) -> usize {
        self.count
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    fn invalidate(&mut self, absolute: Duration) {
        self.epoch = self.epoch.saturating_add(1);
        self.quarantine(absolute);
    }

    fn quarantine(&mut self, absolute: Duration) {
        self.epoch_start = absolute;
        self.quiet_until = absolute.saturating_add(QUARANTINE);
        self.last_activity = None;
    }

    /// Returns true on a sleep-clock divergence, clock regression or runloop gap.
    pub fn sample(&mut self, absolute: Duration, continuous: Duration) -> bool {
        let discontinuity = match (
            absolute.checked_sub(self.last_absolute),
            continuous.checked_sub(self.last_continuous),
        ) {
            (Some(a), Some(c)) => a > QUARANTINE || a.abs_diff(c) > MAX_CLOCK_SKEW,
            _ => true,
        };
        self.last_absolute = absolute;
        self.last_continuous = continuous;
        if discontinuity {
            self.invalidate(absolute);
            self.recovery_until = self.quiet_until;
        }
        discontinuity
    }

    /// A registry topology event invalidates continuity even if a disconnect and
    /// reconnect finish between snapshots and the final matching count is unchanged.
    pub fn topology_changed(&mut self, absolute: Duration) {
        self.invalidate(absolute);
    }

    /// Clean absence/arrival preserves health continuity but restarts quarantine.
    /// Entering or leaving ambiguity invalidates the healthy epoch entirely.
    pub fn presence(&mut self, count: usize, absolute: Duration, continuous: Duration) -> bool {
        let discontinuity = self.sample(absolute, continuous);
        if self.count == count {
            return discontinuity;
        }
        let ambiguity = self.count > 1 || count > 1;
        self.count = count;
        if ambiguity && !discontinuity {
            self.invalidate(absolute);
        } else {
            self.quarantine(absolute);
        }
        if ambiguity {
            self.recovery_until = self.quiet_until;
        }
        true
    }

    /// Ordinary connections settle quickly; topology churn cannot clear a recovery hold.
    pub fn stable_presence(&self, absolute: Duration) -> bool {
        self.count == 1
            && absolute >= self.epoch_start.saturating_add(CONNECTION_SETTLE)
            && absolute >= self.recovery_until
    }

    /// `timestamp` is the OS input timestamp, not callback delivery time.
    pub fn activity(&mut self, timestamp: Duration, absolute: Duration) -> bool {
        if self.count != 1
            || timestamp.is_zero()
            || timestamp < self.epoch_start
            || timestamp < self.quiet_until
            || timestamp > absolute
            || absolute.saturating_sub(timestamp) > MAX_EVENT_AGE
            || self
                .last_activity
                .is_some_and(|last| timestamp.saturating_sub(last) < ACTIVITY_INTERVAL)
        {
            return false;
        }
        self.last_activity = Some(timestamp);
        true
    }
}
