//! Conservative two-host policy. No HID, clocks, networking or key contents here.
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

pub const PRESENCE_TTL_MS: u64 = 2_000;
pub const TRANSITION_TTL_MS: u64 = 10_000;
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub epoch: u64,
    /// None means unavailable/untrusted, not absence. Only exactly 0 or 1 is safe.
    pub count: Option<u8>,
    pub arrival: u64,
    pub activity: u64,
    pub activity_age_ms: Option<u64>,
    /// Age of native confirmation after connection settling; not key activity.
    pub presence_age_ms: Option<u64>,
    /// A fresh unit/type/channel-verified control probe, not enumeration.
    pub mouse: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub id: String,
    pub group: String,
    pub destination: String,
    pub epoch: u64,
    pub arrival: u64,
    pub activity: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Written,
    Unknown,
    /// The actor proved a volatile lease/generation cancellation before any write.
    CanceledBeforeWrite,
    Refused,
    DryRun,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attempt {
    pub id: String,
    pub outcome: Outcome,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Control {
    pub request: Option<Request>,
    pub attempt: Option<Attempt>,
    pub arrival: Option<String>,
    /// An in-flight/uncertain transfer, retained across authenticated link changes.
    pub recovery: Option<Request>,
}
#[derive(Clone, Debug)]
pub enum Action {
    Baseline(usize),
    Switch(Request),
    Arrived { id: String, destination: usize },
    Reset,
}
#[derive(Clone)]
struct Pending {
    request: Request,
    target: usize,
    since: u64,
    protected: bool,
    in_flight: bool,
}
struct ConsumedConnection {
    arrival: u64,
    request: String,
}
pub struct Core {
    group: String,
    hosts: [String; 2],
    local: usize,
    session: String,
    next_id: u64,
    owner: Option<usize>,
    epochs: Option<[u64; 2]>,
    pending: Option<Pending>,
    consumed: VecDeque<String>,
    resolved: VecDeque<String>,
    consumed_connections: [Option<ConsumedConnection>; 2],
    output: Control,
}
impl Core {
    pub fn new(group: String, hosts: [String; 2], local: usize, session: String) -> Self {
        assert!(local < 2 && hosts[0] != hosts[1]);
        Self {
            group,
            hosts,
            local,
            session,
            next_id: 0,
            owner: None,
            epochs: None,
            pending: None,
            consumed: VecDeque::new(),
            resolved: VecDeque::new(),
            consumed_connections: [None, None],
            output: Control::default(),
        }
    }
    pub fn owner(&self) -> Option<usize> {
        self.owner
    }
    pub fn control(&self) -> Control {
        self.output.clone()
    }
    /// Invalidate volatile evidence without forgetting a possibly submitted write.
    pub fn interrupt(&mut self) {
        self.owner = None;
        self.epochs = None;
        self.output.request = None;
        if let Some(pending) = &self.pending {
            if pending.protected {
                self.output.recovery = Some(pending.request.clone());
            }
            // An unacknowledged destination keeps the SAME request. The source
            // either accepts it once, or returns its retained transfer evidence.
        } else {
            self.output.recovery = None;
        }
    }
    /// A peer process gets fresh connection counters, never fresh write authority.
    pub fn peer_restarted(&mut self) {
        if let Some(pending) = &mut self.pending {
            // The old source could have submitted a write before losing its ledger.
            pending.protected = true;
        }
        self.interrupt();
        self.consumed_connections[1 - self.local] = None;
    }
    pub(crate) fn restore_source_transfer(&mut self, request: Request) {
        self.output.recovery = Some(request.clone());
        self.pending = Some(Pending {
            request,
            target: 1 - self.local,
            since: 0,
            protected: true,
            in_flight: false,
        });
    }
    pub fn recovering(&self) -> bool {
        self.pending.as_ref().is_some_and(|p| p.protected)
    }
    pub fn reset(&mut self, s: &[Snapshot; 2]) {
        if !self.recovering() {
            self.pending = None;
            self.output.request = None;
        }
        self.interrupt();
        self.epochs = Some([s[0].epoch, s[1].epoch]);
    }
    fn finish(&mut self, pending: Pending, s: &[Snapshot; 2]) -> Vec<Action> {
        self.resolved.push_back(pending.request.id.clone());
        if self.resolved.len() > 128 {
            self.resolved.pop_front();
        }
        self.owner = Some(pending.target);
        self.pending = None;
        self.epochs = Some([s[0].epoch, s[1].epoch]);
        self.consumed_connections[pending.target] = Some(ConsumedConnection {
            arrival: s[pending.target].arrival,
            request: pending.request.id.clone(),
        });
        self.output = Control {
            arrival: Some(pending.request.id.clone()),
            ..Default::default()
        };
        vec![Action::Arrived {
            id: pending.request.id,
            destination: pending.target,
        }]
    }
    fn fresh(s: &Snapshot) -> bool {
        s.presence_age_ms.is_some_and(|age| age <= PRESENCE_TTL_MS)
    }
    fn transition(&self, s: &[Snapshot; 2], target: usize) -> bool {
        self.owner == Some(1 - target)
            && s[target].count == Some(1)
            && s[1 - target].count == Some(0)
            && self.consumed_connections[target]
                .as_ref()
                .is_none_or(|used| s[target].arrival > used.arrival)
            && Self::fresh(&s[target])
    }
    fn remember(&mut self, id: String) {
        self.consumed.push_back(id);
        if self.consumed.len() > 128 {
            self.consumed.pop_front();
        }
    }
    /// Definite zero-write cancellation re-arms only the exact consumed request,
    /// even if volatile destination pending state expired before its receipt.
    fn cancel_before_write(&mut self, id: &str, target: usize) {
        if self.consumed_connections[target]
            .as_ref()
            .is_some_and(|used| used.request == id)
        {
            self.consumed_connections[target] = None;
            if !self.resolved.iter().any(|resolved| resolved == id) {
                self.resolved.push_back(id.into());
                if self.resolved.len() > 128 {
                    self.resolved.pop_front();
                }
            }
        }
    }
    /// Called only after a single guarded write attempt (or explicit dry-run/refusal).
    pub fn attempt(&mut self, id: &str, outcome: Outcome) {
        if self.pending.as_ref().is_some_and(|p| p.request.id == id) {
            if let Some(pending) = &mut self.pending {
                pending.protected = matches!(outcome, Outcome::Written | Outcome::Unknown);
                pending.in_flight = false;
                self.output.recovery = pending.protected.then(|| pending.request.clone());
            }
            self.output.attempt = Some(Attempt {
                id: id.into(),
                outcome,
            });
        }
    }
    pub fn step(&mut self, now: u64, s: &[Snapshot; 2], peer: &Control) -> Vec<Action> {
        // A source may cancel its own write; peer cancellation can only re-arm
        // requests created by this destination. Old IDs cannot clear a newer token.
        if let Some(a) = self
            .output
            .attempt
            .clone()
            .filter(|a| a.outcome == Outcome::CanceledBeforeWrite)
        {
            self.cancel_before_write(&a.id, 1 - self.local);
        }
        if let Some(a) = peer
            .attempt
            .as_ref()
            .filter(|a| a.outcome == Outcome::CanceledBeforeWrite)
        {
            self.cancel_before_write(&a.id, self.local);
        }
        // Recovery is evidence, not a second request. A surviving process carries
        // this hold to a restarted peer before either may issue another write.
        if let Some(r) = peer
            .recovery
            .as_ref()
            .filter(|r| !self.resolved.contains(&r.id))
        {
            if r.group != self.group
                || !self.hosts.contains(&r.destination)
                || r.id.is_empty()
                || r.id.len() > 96
            {
                return vec![];
            }
            // A restarted destination may have advertised a new request before
            // receiving the source's retained record. Only the source can have
            // queued the physical write. Adopt its hold and withdraw ours.
            if self.pending.as_ref().is_some_and(|p| {
                !p.protected
                    && p.target == self.local
                    && r.destination == self.hosts[self.local]
                    && p.request.id != r.id
            }) {
                self.pending = None;
                self.output = Control::default();
            }
            if let Some(p) = &mut self.pending {
                if p.request.id != r.id
                    || p.request.destination != r.destination
                    || p.request.arrival != r.arrival
                {
                    self.interrupt();
                    return vec![];
                }
                // Only the source can have written. Its recorded epoch wins over
                // a renewed advertisement of that exact ID and arrival, including
                // when both peers already hold the transfer after a process restart.
                if p.target == self.local {
                    p.request.epoch = r.epoch;
                }
                p.protected = true;
                self.output.request = None;
                self.output.recovery = Some(p.request.clone());
            } else if self.output.arrival.as_deref() != Some(&r.id) {
                let target = usize::from(r.destination == self.hosts[1]);
                self.pending = Some(Pending {
                    request: r.clone(),
                    target,
                    since: now,
                    protected: true,
                    in_flight: false,
                });
                self.output = Control {
                    recovery: Some(r.clone()),
                    ..Default::default()
                };
                self.owner = None;
            }
        }
        if let Some(p) = &mut self.pending {
            let attempt = if p.target == self.local {
                peer.attempt.as_ref()
            } else {
                self.output.attempt.as_ref()
            };
            if let Some(a) = attempt.filter(|a| a.id == p.request.id) {
                if matches!(
                    a.outcome,
                    Outcome::CanceledBeforeWrite | Outcome::Refused | Outcome::DryRun
                ) {
                    self.resolved.push_back(p.request.id.clone());
                    if self.resolved.len() > 128 {
                        self.resolved.pop_front();
                    }
                    let completed = a.clone();
                    self.pending = None;
                    // Keep a definite cancellation/refusal/dry-run across reconnect so
                    // the destination can release its conservative unknown hold.
                    self.output = Control {
                        attempt: Some(completed),
                        ..Default::default()
                    };
                    self.owner = None;
                    self.epochs = Some([s[0].epoch, s[1].epoch]);
                    return vec![Action::Reset];
                }
                p.protected = true;
                self.output.recovery = Some(p.request.clone());
            }
        }
        let epochs = [s[0].epoch, s[1].epoch];
        let healthy = s.iter().all(|s| matches!(s.count, Some(0 | 1)))
            && !(s[0].count == Some(1) && s[1].count == Some(1))
            && !(s[0].mouse && s[1].mouse);
        // Readiness is always fresh unit/type/channel verification. Arrival can
        // resolve an old uncertain transfer even after its keyboard/deadline changed.
        if let Some(p) = self.pending.clone()
            && !p.in_flight
            && healthy
            && s[p.target].mouse
            && !s[1 - p.target].mouse
        {
            return self.finish(p, s);
        }
        // Transport can return before either observer has a baseline. Suspend the
        // destination's advertisement, but keep its original ID and arrival so
        // the same source can deduplicate it if it already entered the actor.
        if let Some(p) = &mut self.pending
            && p.target == self.local
            && !p.protected
            && p.request.arrival == s[self.local].arrival
            && s[self.local].count != Some(0)
        {
            if healthy
                && s[self.local].count == Some(1)
                && s[1 - self.local].count == Some(0)
                && s[1 - self.local].mouse
                && Self::fresh(&s[self.local])
            {
                if self.output.request.is_none() || p.request.epoch != s[self.local].epoch {
                    p.since = now;
                    p.request.epoch = s[self.local].epoch;
                }
                // Revalidate the same unacknowledged ID each round. A continuously
                // unanswered advertisement expires and must collect fresh evidence.
                if now.saturating_sub(p.since) > TRANSITION_TTL_MS {
                    self.output.request = None;
                    self.owner = None;
                    return vec![Action::Reset];
                }
                self.output.request = Some(p.request.clone());
                self.epochs = Some(epochs);
                self.owner = Some(1 - self.local);
            } else {
                let advertised = self.output.request.take().is_some();
                self.owner = None;
                self.epochs = None;
                return if advertised {
                    vec![Action::Reset]
                } else {
                    vec![]
                };
            }
        }
        if !healthy || self.epochs != Some(epochs) {
            let was_active = self.owner.is_some()
                || self.output.request.is_some()
                || self.epochs.is_some_and(|previous| previous != epochs);
            self.reset(s);
            return if was_active {
                vec![Action::Reset]
            } else {
                vec![]
            };
        }
        if let Some(p) = self.pending.clone() {
            if now.saturating_sub(p.since) > TRANSITION_TTL_MS
                || s[p.target].count != Some(1)
                || s[1 - p.target].count != Some(0)
                || s[p.target].arrival != p.request.arrival
                || !Self::fresh(&s[p.target])
            {
                // Losing an acknowledgement is not proof that no write happened.
                // Stop advertising the request, retain only the reconciliation hold.
                let was_active = self.owner.is_some() || self.output.request.is_some();
                self.reset(s);
                return if was_active {
                    vec![Action::Reset]
                } else {
                    vec![]
                };
            }
            return vec![];
        }
        if self.owner.is_none() {
            for i in 0..2 {
                if s[i].mouse && !s[1 - i].mouse {
                    self.owner = Some(i);
                    return vec![Action::Baseline(i)];
                }
            }
            return vec![];
        }
        if self.owner.is_some_and(|owner| !s[owner].mouse) {
            self.reset(s);
            return vec![Action::Reset];
        }
        // Destination creates the request. The source never acts on disappearance alone.
        if self.transition(s, self.local) && s[1 - self.local].mouse && !s[self.local].mouse {
            self.next_id += 1;
            let r = Request {
                id: format!("{}:{}", self.session, self.next_id),
                group: self.group.clone(),
                destination: self.hosts[self.local].clone(),
                epoch: s[self.local].epoch,
                arrival: s[self.local].arrival,
                activity: s[self.local].activity,
            };
            self.consumed_connections[self.local] = Some(ConsumedConnection {
                arrival: r.arrival,
                request: r.id.clone(),
            });
            self.output = Control {
                request: Some(r.clone()),
                ..Default::default()
            };
            self.pending = Some(Pending {
                request: r,
                target: self.local,
                since: now,
                protected: false,
                in_flight: false,
            });
        } else if let Some(r) = &peer.request {
            let target = 1 - self.local;
            if r.id.len() <= 96
                && !r.id.is_empty()
                && !self.consumed.contains(&r.id)
                && r.group == self.group
                && r.destination == self.hosts[target]
                && r.epoch == s[target].epoch
                && r.arrival == s[target].arrival
                && self.transition(s, target)
                && s[self.local].mouse
                && !s[target].mouse
            {
                self.consumed_connections[target] = Some(ConsumedConnection {
                    arrival: r.arrival,
                    request: r.id.clone(),
                });
                self.remember(r.id.clone());
                self.output = Control::default();
                self.pending = Some(Pending {
                    request: r.clone(),
                    target,
                    since: now,
                    protected: true,
                    in_flight: true,
                });
                self.output.recovery = Some(r.clone());
                return vec![Action::Switch(r.clone())];
            }
        }
        vec![]
    }
}
