//! Experimental user-session follower. Network carries metadata, never input.
use crate::{
    agent_config::{AgentConfig, random_id, read_key},
    agent_recovery::{Completion, MouseWorker},
    config::Config,
    follow::{Action, Control, Core, Outcome, Snapshot},
    keyboard::{self, NativeSignal},
    peer::{self, PeerLink},
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

/// Wall/monotonic divergence conservatively invalidates wake or clock adjustment.
pub fn runtime_time_safe(monotonic: Duration, wall: Duration) -> bool {
    monotonic < Duration::from_secs(2) && monotonic.abs_diff(wall) < Duration::from_millis(10)
}

pub trait MouseControl {
    fn controllable(&mut self) -> Result<bool>;
    fn prepare(&mut self) -> Result<()>;
    fn write_once(&mut self) -> Result<()>;
}
/// No retries. Probe may block, so repeat all volatile checks after preparation.
pub fn execute_guarded(
    mouse: &mut impl MouseControl,
    execute: bool,
    guard: &mut impl FnMut() -> Result<()>,
) -> Outcome {
    if guard().is_err() || mouse.prepare().is_err() || guard().is_err() {
        return Outcome::Refused;
    }
    if !execute {
        return Outcome::DryRun;
    }
    if mouse.write_once().is_ok() {
        Outcome::Written
    } else {
        Outcome::Unknown
    }
}
#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Hello {
    pub version: u8,
    pub session: String,
    pub group: String,
    pub host: String,
    pub peer: String,
    pub keyboard: String,
    pub mouse: String,
    pub unit: String,
    pub channel: u8,
    pub peer_channel: u8,
    pub execute: bool,
}
impl Hello {
    pub fn validate_peer(&self, p: &Self) -> Result<()> {
        ensure!(
            p.version == 3
                && self.version == 3
                && p.host == self.peer
                && p.peer == self.host
                && p.group == self.group
                && p.keyboard == self.keyboard
                && p.mouse == self.mouse
                && p.unit.eq_ignore_ascii_case(&self.unit)
                && p.channel == self.peer_channel
                && p.peer_channel == self.channel
                && p.execute == self.execute,
            "authenticated peer mismatch: update both Macs to automatic-recovery protocol 3; check group, identity, channels and execution mode"
        );
        ensure!(
            p.session.len() == 32
                && p.session.bytes().all(|b| b.is_ascii_hexdigit())
                && p.session != self.session,
            "invalid peer session nonce"
        );
        Ok(())
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    session: String,
    seq: u64,
    snapshot: Snapshot,
    control: Control,
    mouse_age_ms: Option<u64>,
}
impl Frame {
    fn validate(
        &mut self,
        local: &Hello,
        remote: &Hello,
        last_peer: u64,
        roundtrip: Duration,
    ) -> Result<()> {
        ensure!(
            self.session == remote.session && last_peer.checked_add(1) == Some(self.seq),
            "stale or reordered peer frame"
        );
        if self.snapshot.mouse {
            ensure!(
                self.mouse_age_ms.is_some(),
                "missing mouse verification age"
            );
            self.snapshot.mouse = self.mouse_age_ms.is_some_and(|age| {
                age.saturating_add(roundtrip.as_millis() as u64) <= crate::follow::PRESENCE_TTL_MS
            });
        }
        if let Some(r) = &self.control.request {
            let prefix = format!("{}:", remote.session);
            ensure!(
                r.id.strip_prefix(&prefix)
                    .and_then(|n| n.parse::<u64>().ok())
                    .is_some_and(|n| n > 0),
                "request does not belong to authenticated process session"
            );
        }
        if let Some(r) = &self.control.recovery {
            ensure!(
                r.group == local.group
                    && (r.destination == local.host || r.destination == local.peer)
                    && r.id.len() <= 96
                    && r.id
                        .rsplit_once(':')
                        .is_some_and(|(session, counter)| session.len() == 32
                            && session.bytes().all(|b| b.is_ascii_hexdigit())
                            && counter.parse::<u64>().is_ok_and(|n| n > 0)),
                "invalid authenticated recovery transfer"
            );
        }
        for age in [
            &mut self.snapshot.presence_age_ms,
            &mut self.snapshot.activity_age_ms,
        ]
        .into_iter()
        .flatten()
        {
            *age = age.saturating_add(roundtrip.as_millis() as u64);
        }
        Ok(())
    }
}
#[derive(Default)]
struct Observed {
    snapshot: Snapshot,
    last_activity: Option<Instant>,
    last_presence: Option<Instant>,
    last_count: Option<usize>,
    native_epoch: Option<u64>,
    last_native: Option<Instant>,
}
impl Observed {
    fn unavailable(&mut self) {
        if self.snapshot.count.is_some() {
            self.snapshot.epoch = self.snapshot.epoch.saturating_add(1);
        }
        self.snapshot.count = None;
        self.last_activity = None;
        self.last_presence = None;
        self.last_native = None;
        self.native_epoch = None;
    }
    fn drain(&mut self, rx: &Receiver<NativeSignal>) -> Result<()> {
        loop {
            match rx.try_recv() {
                Ok(NativeSignal::Presence { count, epoch }) => {
                    if self.native_epoch != Some(epoch) {
                        self.snapshot.epoch = self.snapshot.epoch.saturating_add(1);
                        self.last_activity = None;
                    }
                    self.native_epoch = Some(epoch);
                    if count == 1 && (self.last_count == Some(0) || self.snapshot.arrival == 0) {
                        self.snapshot.arrival = self.snapshot.arrival.saturating_add(1);
                    }
                    self.last_count = Some(count);
                    self.last_presence = None;
                    self.snapshot.count = Some(u8::try_from(count).unwrap_or(255));
                    self.last_native = Some(Instant::now());
                }
                Ok(NativeSignal::Activity { epoch, observed_at }) => {
                    if self.native_epoch == Some(epoch) && self.snapshot.count == Some(1) {
                        self.snapshot.activity = self.snapshot.activity.saturating_add(1);
                        self.last_activity = Some(observed_at);
                    }
                }
                Ok(NativeSignal::StablePresence { epoch, observed_at }) => {
                    if self.native_epoch == Some(epoch) && self.snapshot.count == Some(1) {
                        self.last_presence = Some(observed_at);
                        self.last_native = Some(observed_at);
                    }
                }
                Ok(NativeSignal::Heartbeat {
                    count,
                    epoch,
                    observed_at,
                }) => {
                    if self.native_epoch != Some(epoch) {
                        self.snapshot.epoch = self.snapshot.epoch.saturating_add(1);
                        self.native_epoch = Some(epoch);
                        self.last_presence = None;
                    }
                    if count == 1 && (self.last_count == Some(0) || self.snapshot.arrival == 0) {
                        self.snapshot.arrival = self.snapshot.arrival.saturating_add(1);
                    }
                    self.last_count = Some(count);
                    self.snapshot.count = Some(u8::try_from(count).unwrap_or(255));
                    self.last_native = Some(observed_at);
                }
                Ok(NativeSignal::Discontinuity { epoch }) => {
                    self.snapshot.epoch = self.snapshot.epoch.saturating_add(1);
                    self.native_epoch = Some(epoch);
                    self.snapshot.count = None;
                    self.last_activity = None;
                    self.last_presence = None;
                }
                Ok(NativeSignal::SessionSuspended | NativeSignal::Unavailable) => {
                    self.unavailable()
                }
                Err(TryRecvError::Disconnected) => {
                    self.unavailable();
                    break;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        if self.last_native.is_none_or(|seen| {
            seen.elapsed() > Duration::from_millis(crate::follow::PRESENCE_TTL_MS)
        }) {
            self.unavailable();
        }
        self.snapshot.presence_age_ms = self.last_presence.map(milliseconds);
        self.snapshot.activity_age_ms = self.last_activity.map(milliseconds);
        Ok(())
    }
}
fn event(value: serde_json::Value) -> Result<()> {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    serde_json::to_writer(&mut out, &value)?;
    writeln!(out)?;
    out.flush()?;
    Ok(())
}
fn milliseconds(start: Instant) -> u64 {
    start.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}

#[derive(Debug)]
struct Interrupted;
impl std::fmt::Display for Interrupted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "connection interrupted; fresh baseline required")
    }
}
impl std::error::Error for Interrupted {}

pub fn run(c: &AgentConfig, binding: &Config, execute: bool, seconds: u64) -> Result<()> {
    ensure!(
        cfg!(target_os = "macos"),
        "experimental follower currently supports macOS only"
    );
    let key = read_key(&c.key)?;
    let started = Instant::now();
    let duration = Duration::from_secs(seconds);
    let deadline = started + duration;
    let local = usize::from(binding.local_host > c.peer_host);
    let mut hosts = [binding.local_host.clone(), c.peer_host.clone()];
    hosts.sort();
    // Process identity and policy history outlive every transport connection.
    // A full explicit process restart is not crash-persistent recovery.
    let hello = Hello {
        version: 3,
        session: random_id()?,
        group: binding.group.clone(),
        host: binding.local_host.clone(),
        peer: c.peer_host.clone(),
        keyboard: binding.keyboard.logical_id.clone(),
        mouse: binding.mouse.logical_id.clone(),
        unit: binding.mouse.expected_unit_id.clone(),
        channel: c.local_channel,
        peer_channel: c.peer_channel,
        execute,
    };
    // Covers the bounded connect + Noise handshake interval at native 100ms cadence.
    let (tx, rx) = mpsc::sync_channel(256);
    let stop = Arc::new(AtomicBool::new(false));
    let observe_binding = binding.keyboard.clone();
    let observer_stop = stop.clone();
    let observer = thread::spawn(move || {
        // Observation restarts are local; their unavailable interval never tears
        // down authentication/heartbeats or fabricates a keyboard reconnection.
        while Instant::now() < deadline && !observer_stop.load(Ordering::Acquire) {
            let _ = keyboard::observe_follow(
                &observe_binding,
                deadline.saturating_duration_since(Instant::now()),
                tx.clone(),
                observer_stop.clone(),
            );
            if !observer_stop.load(Ordering::Acquire) {
                let _ = tx.try_send(NativeSignal::Unavailable);
                thread::sleep(Duration::from_millis(250));
            }
        }
    });
    let mut runtime = Runtime {
        core: Core::new(
            binding.group.clone(),
            hosts.clone(),
            local,
            hello.session.clone(),
        ),
        observed: Observed::default(),
        mouse: MouseWorker::new(
            binding.clone(),
            c.local_channel,
            c.peer_channel,
            deadline,
            stop.clone(),
        ),
        rx,
        local,
        hosts,
        started,
        duration,
        remote_session: None,
        access_state: None,
        observation_epoch: 0,
        recovery_announced: false,
        requested_at: None,
        attempt_seen_at: None,
        probe_ready: None,
    };
    event(
        json!({"event":"agent_start","mode":"follow_on_connection","execute":execute,"host":binding.local_host,"protocol":3,"requires_fresh_baseline":true}),
    )?;
    let result = (|| -> Result<()> {
        while started.elapsed() < duration {
            runtime.refresh()?;
            let mut link = match peer::connect_pair(
                &binding.local_host,
                &c.peer_host,
                c.listen,
                c.peer,
                &key,
            ) {
                Ok(link) => link,
                Err(_) => {
                    event(
                        json!({"event":"peer_unavailable","reason":"authenticated_link_unavailable"}),
                    )?;
                    thread::sleep(Duration::from_secs(1));
                    continue;
                }
            };
            let hello_bytes = match link.exchange(&serde_json::to_vec(&hello)?) {
                Ok(bytes) => bytes,
                Err(_) => {
                    runtime.interrupt("handshake_interrupted")?;
                    continue;
                }
            };
            let remote: Hello = serde_json::from_slice(&hello_bytes)?;
            if remote.version != 3 {
                event(
                    json!({"event":"protocol_incompatible","local_version":3,"peer_version":remote.version}),
                )?;
            }
            hello.validate_peer(&remote)?;
            if runtime
                .remote_session
                .as_ref()
                .is_some_and(|session| session != &remote.session)
            {
                runtime.core.peer_restarted();
                runtime.mouse.invalidate();
            }
            runtime.remote_session = Some(remote.session.clone());
            event(
                json!({"event":"peer_authenticated","mode":"follow_on_connection","protocol":3,"next":"wait for fresh settled presence; no typing required"}),
            )?;
            if runtime.core.recovering() {
                runtime.recovery_announced = false;
                runtime.report_recovery()?;
            }
            match runtime.run_link(&hello, &remote, &mut link) {
                Ok(()) => return Ok(()),
                Err(error) if error.is::<Interrupted>() => {
                    runtime.interrupt("link_or_runtime_discontinuity")?
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    })();
    stop.store(true, Ordering::Release);
    runtime.mouse.invalidate();
    drop(runtime);
    observer
        .join()
        .map_err(|_| anyhow::anyhow!("keyboard observer thread failed"))?;
    result
}
struct Runtime {
    core: Core,
    observed: Observed,
    mouse: MouseWorker,
    rx: Receiver<NativeSignal>,
    local: usize,
    hosts: [String; 2],
    started: Instant,
    duration: Duration,
    remote_session: Option<String>,
    access_state: Option<(bool, bool)>,
    observation_epoch: u64,
    recovery_announced: bool,
    requested_at: Option<Instant>,
    attempt_seen_at: Option<Instant>,
    probe_ready: Option<bool>,
}
impl Runtime {
    fn interrupt(&mut self, reason: &str) -> Result<()> {
        self.core.interrupt();
        self.mouse.invalidate();
        event(
            json!({"event":"reconnecting","reason":reason,"retained_transfer":self.core.recovering(),"automatic_write_retry":false}),
        )?;
        self.report_recovery()?;
        thread::sleep(Duration::from_millis(100));
        Ok(())
    }
    fn report_recovery(&mut self) -> Result<()> {
        if self.core.recovering() && !self.recovery_announced {
            event(
                json!({"event":"recovery_waiting","reason":"transfer_outcome_uncertain","automatic_retry":false,"next":"waiting for verified mouse arrival; manual recovery only if arrival cannot be established"}),
            )?;
            self.recovery_announced = true;
        }
        Ok(())
    }
    fn refresh(&mut self) -> Result<()> {
        self.observed.drain(&self.rx)?;
        let access = keyboard::follow_access();
        let state = (access.source_allowed(), access.destination_allowed());
        if self.access_state != Some(state) {
            if !state.0 {
                event(
                    json!({"event":"session_suspended","reason":if !access.input_monitoring {"input_monitoring_not_granted"} else {"no_logged_in_console"}}),
                )?;
            } else if !state.1 {
                event(
                    json!({"event":"source_only","reason":"secure_input_active","source_control_allowed":true,"destination_allowed":false}),
                )?;
            }
            self.mouse.invalidate();
            self.access_state = Some(state);
        }
        if !state.0 {
            self.observed.unavailable();
        }
        if !state.1 {
            self.observed.last_presence = None;
            self.observed.snapshot.presence_age_ms = None;
        }
        if self.observation_epoch != self.observed.snapshot.epoch {
            self.observation_epoch = self.observed.snapshot.epoch;
            self.mouse.invalidate();
        }
        for result in self.mouse.poll() {
            match result {
                Completion::Probe { elapsed, ready, .. } => {
                    let fresh = ready && self.mouse.ready();
                    if elapsed > Duration::from_secs(1) {
                        event(
                            json!({"event":"control_probe_slow","reason":"bounded_hid_query","elapsed_ms":elapsed.as_millis(),"fresh_readiness":fresh}),
                        )?;
                    }
                    if self.probe_ready != Some(fresh) {
                        event(
                            json!({"event":"control_readiness","reason":if fresh { "identity_type_channel_verified" } else { "control_not_verified" },"ready":fresh,"elapsed_ms":elapsed.as_millis()}),
                        )?;
                        self.probe_ready = Some(fresh);
                    }
                }
                Completion::Attempt {
                    id,
                    outcome,
                    elapsed,
                } => {
                    self.core.attempt(&id, outcome);
                    event(
                        json!({"event":"switch_attempt","request_id":id,"outcome":outcome,"prepare_and_write_ms":elapsed.as_millis(),"arrival_confirmed":false,"automatic_retry":false}),
                    )?;
                    if outcome == Outcome::Unknown {
                        self.report_recovery()?;
                    }
                }
            }
        }
        self.observed.snapshot.mouse = state.0 && self.mouse.ready();
        Ok(())
    }
    fn run_link(&mut self, hello: &Hello, remote: &Hello, link: &mut PeerLink) -> Result<()> {
        let mut seq = 0;
        let mut last_peer = 0;
        let mut previous_tick = Instant::now();
        let mut previous_wall = SystemTime::now();
        while self.started.elapsed() < self.duration {
            if !previous_wall
                .elapsed()
                .is_ok_and(|wall| runtime_time_safe(previous_tick.elapsed(), wall))
            {
                self.observed.unavailable();
                return Err(Interrupted.into());
            }
            previous_tick = Instant::now();
            previous_wall = SystemTime::now();
            self.refresh()?;
            self.mouse.probe();
            seq += 1;
            let frame = Frame {
                session: hello.session.clone(),
                seq,
                snapshot: self.observed.snapshot.clone(),
                control: self.core.control(),
                mouse_age_ms: self.mouse.ready_age_ms(),
            };
            let exchange_start = Instant::now();
            let bytes = link
                .exchange(&serde_json::to_vec(&frame)?)
                .map_err(|_| Interrupted)?;
            let roundtrip = exchange_start.elapsed();
            ensure!(
                previous_wall
                    .elapsed()
                    .is_ok_and(|wall| runtime_time_safe(previous_tick.elapsed(), wall)),
                Interrupted
            );
            ensure!(roundtrip < Duration::from_secs(1), Interrupted);
            let mut incoming: Frame = serde_json::from_slice(&bytes)?;
            incoming.validate(hello, remote, last_peer, roundtrip)?;
            last_peer = incoming.seq;
            self.refresh()?;
            let mut samples = [Snapshot::default(), Snapshot::default()];
            samples[self.local] = self.observed.snapshot.clone();
            samples[1 - self.local] = incoming.snapshot;
            self.mouse.evidence(
                &samples[self.local],
                &samples[1 - self.local],
                self.access_state.is_some_and(|state| state.0),
            );
            let was_request = self.core.control().request.is_some();
            if incoming.control.attempt.is_some()
                && self.requested_at.is_some()
                && self.attempt_seen_at.is_none()
            {
                self.attempt_seen_at = Some(Instant::now());
                event(
                    json!({"event":"source_attempt_observed","request_to_attempt_ms":self.requested_at.map(milliseconds)}),
                )?;
            }
            let actions = self
                .core
                .step(milliseconds(self.started), &samples, &incoming.control);
            if !was_request && self.core.control().request.is_some() {
                self.requested_at = Some(Instant::now());
                self.attempt_seen_at = None;
                event(
                    json!({"event":"follow_requested","group":hello.group,"destination":hello.host,"request_id":self.core.control().request.as_ref().map(|r| &r.id),"presence_confirmation_age_ms":self.observed.snapshot.presence_age_ms,"peer_exchange_ms":roundtrip.as_millis()}),
                )?;
            }
            for action in actions {
                match action {
                    Action::Baseline(owner) => event(
                        json!({"event":"baseline_ready","owner":self.hosts[owner],"next":"switch keyboard profile; following begins after connection settles"}),
                    )?,
                    Action::Switch(request) => {
                        // Core has consumed this transfer before it enters the actor.
                        if !self.mouse.switch(request.id.clone(), hello.execute) {
                            // No command entered the actor, so no physical write exists.
                            self.core.attempt(&request.id, Outcome::CanceledBeforeWrite);
                            self.mouse.invalidate();
                        } else {
                            event(
                                json!({"event":"switch_queued","request_id":request.id,"peer_exchange_ms":roundtrip.as_millis()}),
                            )?;
                        }
                    }
                    Action::Arrived { id, destination } => {
                        event(
                            json!({"event":"mouse_arrival_confirmed","request_id":id,"destination":self.hosts[destination],"locally_verified":destination==self.local,"request_to_arrival_ms":self.requested_at.map(milliseconds),"attempt_observed_to_arrival_ms":self.attempt_seen_at.map(milliseconds)}),
                        )?;
                        if self.recovery_announced {
                            event(
                                json!({"event":"recovery_resolved","reason":"verified_mouse_arrival","locally_verified":destination==self.local}),
                            )?;
                        }
                        self.recovery_announced = false;
                        self.requested_at = None;
                        self.attempt_seen_at = None;
                    }
                    Action::Reset => {
                        event(
                            json!({"event":"evidence_reset","reason":"observation_changed_or_expired","retained_transfer":self.core.recovering(),"next":"waiting for fresh device evidence"}),
                        )?;
                        if self.recovery_announced && !self.core.recovering() {
                            event(
                                json!({"event":"recovery_resolved","reason":"definite_non_write","locally_verified":false}),
                            )?;
                            self.recovery_announced = false;
                        }
                        self.report_recovery()?;
                    }
                }
            }
            thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    }
}

#[cfg(test)]
mod presence_tests {
    use super::*;

    #[test]
    fn initial_connection_heartbeat_discontinuity_and_reconnect_tokens() {
        let (tx, rx) = mpsc::channel();
        let mut state = Observed::default();
        tx.send(NativeSignal::Presence { count: 1, epoch: 1 })
            .unwrap();
        state.drain(&rx).unwrap();
        assert_eq!(state.snapshot.arrival, 1);
        assert_eq!(state.snapshot.presence_age_ms, None);
        for _ in 0..3 {
            tx.send(NativeSignal::StablePresence {
                epoch: 1,
                observed_at: Instant::now(),
            })
            .unwrap();
            state.drain(&rx).unwrap();
            assert_eq!(state.snapshot.arrival, 1);
            assert!(state.snapshot.presence_age_ms.is_some());
        }
        tx.send(NativeSignal::Discontinuity { epoch: 2 }).unwrap();
        tx.send(NativeSignal::StablePresence {
            epoch: 1,
            observed_at: Instant::now(),
        })
        .unwrap();
        state.drain(&rx).unwrap();
        assert_eq!(state.snapshot.presence_age_ms, None);
        tx.send(NativeSignal::Presence { count: 1, epoch: 2 })
            .unwrap();
        state.drain(&rx).unwrap();
        assert_eq!(state.snapshot.arrival, 1, "wake is not a new connection");
        tx.send(NativeSignal::Presence { count: 0, epoch: 2 })
            .unwrap();
        tx.send(NativeSignal::Presence { count: 1, epoch: 2 })
            .unwrap();
        state.drain(&rx).unwrap();
        assert_eq!(state.snapshot.arrival, 2);
        assert_eq!(state.snapshot.presence_age_ms, None);
    }
    #[test]
    fn observation_restart_and_stale_heartbeat_preserve_connection_generation() {
        let (tx, rx) = mpsc::channel();
        let mut observed = Observed::default();
        tx.send(NativeSignal::Presence { count: 1, epoch: 1 })
            .unwrap();
        observed.drain(&rx).unwrap();
        let arrival = observed.snapshot.arrival;
        tx.send(NativeSignal::Unavailable).unwrap();
        observed.drain(&rx).unwrap();
        assert_eq!(observed.snapshot.count, None);
        // Observer restarted while the SAME keyboard connection remained present.
        tx.send(NativeSignal::Heartbeat {
            count: 1,
            epoch: 1,
            observed_at: Instant::now(),
        })
        .unwrap();
        observed.drain(&rx).unwrap();
        assert_eq!(observed.snapshot.arrival, arrival);
        assert_eq!(observed.snapshot.presence_age_ms, None);
        tx.send(NativeSignal::Heartbeat {
            count: 0,
            epoch: 1,
            observed_at: Instant::now() - Duration::from_secs(3),
        })
        .unwrap();
        observed.drain(&rx).unwrap();
        assert_eq!(
            observed.snapshot.count, None,
            "queued old absence is never current absence"
        );
        tx.send(NativeSignal::Heartbeat {
            count: 0,
            epoch: 1,
            observed_at: Instant::now(),
        })
        .unwrap();
        tx.send(NativeSignal::Presence { count: 1, epoch: 1 })
            .unwrap();
        observed.drain(&rx).unwrap();
        assert_eq!(observed.snapshot.arrival, arrival + 1);
    }
    fn peer(host: &str, other: &str) -> Hello {
        Hello {
            version: 3,
            session: host.repeat(32),
            group: "desk".into(),
            host: host.into(),
            peer: other.into(),
            keyboard: "k".into(),
            mouse: "m".into(),
            unit: "12345678".into(),
            channel: 1,
            peer_channel: 2,
            execute: false,
        }
    }
    fn frame(remote: &Hello) -> Frame {
        Frame {
            session: remote.session.clone(),
            seq: 1,
            snapshot: Snapshot {
                mouse: true,
                presence_age_ms: Some(100),
                ..Snapshot::default()
            },
            control: Control::default(),
            mouse_age_ms: Some(100),
        }
    }
    #[test]
    fn protocol_frames_reject_replay_malformed_recovery_and_missing_verification_age() {
        let (local, remote) = (peer("a", "b"), peer("b", "a"));
        let mut message = frame(&remote);
        assert!(
            message
                .validate(&local, &remote, 0, Duration::from_millis(10))
                .is_ok()
        );
        assert_eq!(message.snapshot.presence_age_ms, Some(110));
        assert!(
            message
                .validate(&local, &remote, 1, Duration::ZERO)
                .is_err()
        );
        let mut message = frame(&remote);
        message.session = local.session.clone();
        assert!(
            message
                .validate(&local, &remote, 0, Duration::ZERO)
                .is_err()
        );
        let mut message = frame(&remote);
        message.mouse_age_ms = None;
        assert!(
            message
                .validate(&local, &remote, 0, Duration::ZERO)
                .is_err()
        );
        let mut message = frame(&remote);
        message.mouse_age_ms = Some(1999);
        message
            .validate(&local, &remote, 0, Duration::from_millis(2))
            .unwrap();
        assert!(
            !message.snapshot.mouse,
            "round trip counts against physical readiness age"
        );
        let mut message = frame(&remote);
        message.control.recovery = Some(crate::follow::Request {
            id: format!("{}:1", remote.session),
            group: "other".into(),
            destination: local.host.clone(),
            epoch: 1,
            arrival: 1,
            activity: 0,
        });
        assert!(
            message
                .validate(&local, &remote, 0, Duration::ZERO)
                .is_err()
        );
        message.control.recovery.as_mut().unwrap().group = local.group.clone();
        message.control.recovery.as_mut().unwrap().destination = "outsider".into();
        assert!(
            message
                .validate(&local, &remote, 0, Duration::ZERO)
                .is_err()
        );
        let mut json = serde_json::to_value(frame(&remote)).unwrap();
        json["unexpected"] = serde_json::json!(true);
        assert!(serde_json::from_value::<Frame>(json).is_err());
    }
}
