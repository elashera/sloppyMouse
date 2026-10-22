//! Conservative two-host policy. No HID, clocks, networking or key contents here.
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

pub const ACTIVITY_TTL_MS: u64 = 2_000;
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
}
pub struct Core {
    group: String,
    hosts: [String; 2],
    local: usize,
    session: String,
    next_id: u64,
    owner: Option<usize>,
    baseline: [Snapshot; 2],
    epochs: Option<[u64; 2]>,
    pending: Option<Pending>,
    consumed: VecDeque<String>,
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
            baseline: Default::default(),
            epochs: None,
            pending: None,
            consumed: VecDeque::new(),
            output: Control::default(),
        }
    }
    pub fn owner(&self) -> Option<usize> {
        self.owner
    }
    pub fn control(&self) -> Control {
        self.output.clone()
    }
    pub fn reset(&mut self, s: &[Snapshot; 2]) {
        self.owner = None;
        self.pending = None;
        self.output = Control::default();
        self.baseline = s.clone();
        self.epochs = Some([s[0].epoch, s[1].epoch]);
    }
    fn fresh(s: &Snapshot) -> bool {
        s.activity_age_ms.is_some_and(|age| age <= ACTIVITY_TTL_MS)
    }
    fn transition(&self, s: &[Snapshot; 2], target: usize) -> bool {
        self.owner == Some(1 - target)
            && s[target].count == Some(1)
            && s[1 - target].count == Some(0)
            && s[target].arrival > self.baseline[target].arrival
            && s[target].activity > self.baseline[target].activity
            && Self::fresh(&s[target])
    }
    fn remember(&mut self, id: String) {
        self.consumed.push_back(id);
        if self.consumed.len() > 128 {
            self.consumed.pop_front();
        }
    }
    /// Called only after a single guarded write attempt (or explicit dry-run/refusal).
    pub fn attempt(&mut self, id: &str, outcome: Outcome) {
        if self.pending.as_ref().is_some_and(|p| p.request.id == id) {
            self.output.attempt = Some(Attempt {
                id: id.into(),
                outcome,
            });
        }
    }
    pub fn step(&mut self, now: u64, s: &[Snapshot; 2], peer: &Control) -> Vec<Action> {
        let epochs = [s[0].epoch, s[1].epoch];
        let healthy = s.iter().all(|s| matches!(s.count, Some(0 | 1)))
            && !(s[0].count == Some(1) && s[1].count == Some(1))
            && !(s[0].mouse && s[1].mouse);
        if !healthy || self.epochs != Some(epochs) {
            let was_active = self.owner.is_some() || self.pending.is_some();
            self.reset(s);
            return if was_active {
                vec![Action::Reset]
            } else {
                vec![]
            };
        }
        if let Some(p) = self.pending.clone() {
            let target = p.target;
            if now.saturating_sub(p.since) > TRANSITION_TTL_MS
                || s[target].count != Some(1)
                || s[1 - target].count != Some(0)
            {
                self.reset(s);
                return vec![Action::Reset];
            }
            let attempt = if target == self.local {
                peer.attempt.as_ref()
            } else {
                self.output.attempt.as_ref()
            };
            if let Some(a) = attempt.filter(|a| a.id == p.request.id) {
                if matches!(a.outcome, Outcome::Refused | Outcome::DryRun) {
                    self.reset(s);
                    return vec![Action::Reset];
                }
                let arrived = if target == self.local {
                    s[target].mouse && !s[1 - target].mouse
                } else {
                    peer.arrival.as_deref() == Some(&p.request.id)
                        && s[target].mouse
                        && !s[1 - target].mouse
                };
                if arrived {
                    self.owner = Some(target);
                    self.baseline = s.clone();
                    self.pending = None;
                    self.output = Control::default();
                    if target == self.local {
                        self.output.arrival = Some(p.request.id.clone());
                    }
                    return vec![Action::Arrived {
                        id: p.request.id,
                        destination: target,
                    }];
                }
            }
            return vec![];
        }
        if self.owner.is_none() {
            for i in 0..2 {
                if s[i].count == Some(1)
                    && s[1 - i].count == Some(0)
                    && s[i].mouse
                    && !s[1 - i].mouse
                    && s[i].activity > self.baseline[i].activity
                    && Self::fresh(&s[i])
                {
                    self.owner = Some(i);
                    self.baseline = s.clone();
                    self.output = Control::default();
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
            self.output = Control {
                request: Some(r.clone()),
                ..Default::default()
            };
            self.pending = Some(Pending {
                request: r,
                target: self.local,
                since: now,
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
                // Continued typing may advance the snapshot after this request was created.
                // It must still refer to activity newer than the armed baseline.
                && r.activity > self.baseline[target].activity
                && r.activity <= s[target].activity
                && self.transition(s, target)
                && s[self.local].mouse
                && !s[target].mouse
            {
                self.remember(r.id.clone());
                self.output = Control::default();
                self.pending = Some(Pending {
                    request: r.clone(),
                    target,
                    since: now,
                });
                return vec![Action::Switch(r.clone())];
            }
        }
        vec![]
    }
}
