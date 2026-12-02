//! Experimental user-session follower. Network carries metadata, never input.
use crate::{
    agent_config::{AgentConfig, random_id, read_key},
    agent_recovery::{Completion, MouseWorker},
    config::Config,
    follow::{Action, Control, Core, Outcome, Request, Snapshot},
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
fn valid_transfer_id(id: &str) -> bool {
    id.len() <= 96
        && id.rsplit_once(':').is_some_and(|(session, counter)| {
            session.len() == 32
                && session.bytes().all(|b| b.is_ascii_hexdigit())
                && counter.parse::<u64>().is_ok_and(|n| n > 0)
        })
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
                    && valid_transfer_id(&r.id),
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

#[derive(Clone)]
pub(crate) struct SessionLifetime {
    deadline: Option<Instant>,
    #[cfg(unix)]
    owner: Option<Arc<std::fs::File>>,
}

impl SessionLifetime {
    pub(crate) fn until(deadline: Instant) -> Self {
        Self {
            deadline: Some(deadline),
            #[cfg(unix)]
            owner: None,
        }
    }

    #[cfg(unix)]
    fn owned(pipe: std::fs::File) -> Result<Self> {
        use std::os::unix::fs::FileTypeExt;
        ensure!(
            pipe.metadata()?.file_type().is_fifo(),
            "saved pair session requires the owning app's stdin pipe"
        );
        Ok(Self {
            deadline: None,
            owner: Some(Arc::new(pipe)),
        })
    }

    pub(crate) fn active(&self, now: Instant) -> bool {
        if self.deadline.is_some_and(|deadline| now >= deadline) {
            return false;
        }
        #[cfg(unix)]
        if let Some(pipe) = &self.owner {
            use std::os::fd::AsRawFd;
            // The parent sends no data. EOF, data and errors all revoke ownership.
            let mut fd = libc::pollfd {
                fd: pipe.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            return unsafe { libc::poll(&mut fd, 1, 0) } == 0;
        }
        true
    }

    fn remaining(&self) -> Duration {
        self.deadline.map_or(Duration::MAX, |d| {
            d.saturating_duration_since(Instant::now())
        })
    }
}

pub(crate) trait SavedSession {
    fn peer_address(&self) -> Result<std::net::SocketAddr>;
    fn pending(&self) -> Result<Option<Request>>;
    fn record(&self, request: &Request) -> Result<()>;
    fn clear(&self, id: &str) -> Result<()>;
}

pub fn run(c: &AgentConfig, binding: &Config, execute: bool, seconds: u64) -> Result<()> {
    let session = SessionLifetime::until(Instant::now() + Duration::from_secs(seconds));
    run_session(c, binding, execute, session, read_key(&c.key)?, None)
}

#[cfg(unix)]
pub fn run_saved_pair(execute: bool, path: &std::path::Path) -> Result<()> {
    run_saved_pair_with_interval(execute, path, 30)
}

#[cfg(unix)]
pub fn run_saved_pair_with_interval(
    execute: bool,
    path: &std::path::Path,
    retry_minutes: u64,
) -> Result<()> {
    use std::os::fd::AsFd;
    ensure!(
        (1..=60).contains(&retry_minutes),
        "retry interval must be 1 to 60 minutes"
    );
    let pipe = std::io::stdin().as_fd().try_clone_to_owned()?.into();
    let session = SessionLifetime::owned(pipe)?;
    let profile = crate::pairing::ManagedSession::open(path)?;
    let (c, binding, key) = profile.settings();
    run_session(
        &c,
        &binding,
        execute,
        session,
        key,
        Some((Box::new(profile), retry_minutes)),
    )
}

fn reconnect_delay(failures: u32, minutes: Option<u64>) -> Duration {
    if failures >= 6
        && let Some(minutes) = minutes
    {
        return Duration::from_secs(minutes * 60);
    }
    Duration::from_millis(match failures {
        0 | 1 => 200,
        2 => 400,
        3 => 800,
        _ => 1000,
    })
}

fn run_session(
    c: &AgentConfig,
    binding: &Config,
    execute: bool,
    session: SessionLifetime,
    key: [u8; 32],
    saved: Option<(Box<dyn SavedSession>, u64)>,
) -> Result<()> {
    ensure!(
        cfg!(target_os = "macos"),
        "experimental follower currently supports macOS only"
    );
    let (saved, retry_minutes) = saved.unzip();
    let started = Instant::now();

    let local = usize::from(binding.local_host > c.peer_host);
    let mut hosts = [binding.local_host.clone(), c.peer_host.clone()];
    hosts.sort();
    // Process identity and policy history outlive every transport connection.
    // Saved app sessions also restore a source-side hold before the first exchange.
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
    let mut core = Core::new(
        binding.group.clone(),
        hosts.clone(),
        local,
        hello.session.clone(),
    );
    if let Some(saved) = &saved
        && let Some(request) = saved.pending()?
    {
        ensure!(
            request.group == hello.group
                && request.destination == hello.peer
                && valid_transfer_id(&request.id),
            "invalid saved source transfer"
        );
        core.restore_source_transfer(request);
    }
    // Covers the bounded connect + Noise handshake interval at native 100ms cadence.
    let (tx, rx) = mpsc::sync_channel(256);
    let stop = Arc::new(AtomicBool::new(false));
    let observe_binding = binding.keyboard.clone();
    let observer_stop = stop.clone();
    let observation_session = session.clone();
    let observer = thread::spawn(move || {
        // Observation restarts are local; their unavailable interval never tears
        // down authentication/heartbeats or fabricates a keyboard reconnection.
        while observation_session.active(Instant::now()) && !observer_stop.load(Ordering::Acquire) {
            let _ = keyboard::observe_follow(
                &observe_binding,
                observation_session.remaining(),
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
        core,
        saved,
        observed: Observed::default(),
        mouse: MouseWorker::new(
            binding.clone(),
            c.local_channel,
            c.peer_channel,
            session.clone(),
            stop.clone(),
        ),
        rx,
        local,
        hosts,
        started,
        session: session.clone(),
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
        let mut failures = 0u32;
        while session.active(Instant::now()) {
            runtime.refresh()?;
            let saved_listener = runtime.saved.is_some() && local == 1;
            let connection = if saved_listener {
                let mut announced = false;
                peer::listen_saved(&binding.local_host, &c.peer_host, c.listen, &key, || {
                    if !announced {
                        event(json!({"event":"peer_listening"}))?;
                        announced = true;
                    }
                    runtime.observed.drain(&runtime.rx)?;
                    Ok(session.active(Instant::now()))
                })
            } else {
                let address = match &runtime.saved {
                    Some(saved) => saved.peer_address()?,
                    None => c.peer,
                };
                peer::connect_pair(&binding.local_host, &c.peer_host, c.listen, address, &key)
            };
            let exchange = connection.and_then(|mut link| {
                let bytes = match link.exchange(&serde_json::to_vec(&hello)?) {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        runtime.interrupt("handshake_interrupted")?;
                        return Err(error);
                    }
                };
                Ok((link, bytes))
            });
            let (mut link, hello_bytes) = match exchange {
                Ok(pair) => pair,
                Err(_) => {
                    failures = failures.saturating_add(1);
                    let delay =
                        reconnect_delay(failures, retry_minutes.filter(|_| !saved_listener));
                    let slow = delay >= Duration::from_secs(60);
                    if saved_listener {
                        event(json!({"event":"peer_listener_retry"}))?;
                    } else {
                        event(
                            json!({"event":"peer_unavailable","reason":"authenticated_link_unavailable",
                            "retry_minutes":slow.then_some(delay.as_secs()/60)}),
                        )?;
                    }
                    let deadline = Instant::now() + delay;
                    let mut lookup_pending = slow;
                    while session.active(Instant::now()) {
                        let remaining = deadline.saturating_duration_since(Instant::now());
                        if remaining.is_zero() {
                            break;
                        }
                        // Refresh Bonjour before the dial so DHCP changes need no extra retry interval.
                        if lookup_pending && remaining <= Duration::from_secs(25) {
                            event(json!({"event":"reconnecting"}))?;
                            lookup_pending = false;
                        }
                        runtime.observed.drain(&runtime.rx)?;
                        thread::sleep(remaining.min(Duration::from_millis(250)));
                    }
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
            failures = 0;
            runtime.mouse.probe();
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
    saved: Option<Box<dyn SavedSession>>,
    observed: Observed,
    mouse: MouseWorker,
    rx: Receiver<NativeSignal>,
    local: usize,
    hosts: [String; 2],
    started: Instant,
    session: SessionLifetime,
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
                    if !matches!(outcome, Outcome::Unknown | Outcome::Written)
                        && let Some(saved) = &self.saved
                    {
                        saved.clear(&id)?;
                    }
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
        let mut last_wait = None;
        let mut previous_tick = Instant::now();
        let mut previous_wall = SystemTime::now();
        while self.session.active(Instant::now()) {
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
            let reset = actions.iter().any(|a| matches!(a, Action::Reset));
            for action in actions {
                match action {
                    Action::Baseline(owner) => event(
                        json!({"event":"baseline_ready","owner":self.hosts[owner],"next":"switch keyboard profile; following begins after connection settles"}),
                    )?,
                    Action::Switch(request) => {
                        // Core has consumed this transfer before it enters the actor.
                        if hello.execute
                            && let Some(saved) = &self.saved
                        {
                            saved.record(&request)?;
                        }
                        if !self.mouse.switch(request.id.clone(), hello.execute) {
                            // No command entered the actor, so no physical write exists.
                            if let Some(saved) = &self.saved {
                                saved.clear(&request.id)?;
                            }
                            self.core.attempt(&request.id, Outcome::CanceledBeforeWrite);
                            self.mouse.invalidate();
                        } else {
                            event(
                                json!({"event":"switch_queued","request_id":request.id,"peer_exchange_ms":roundtrip.as_millis()}),
                            )?;
                        }
                    }
                    Action::Arrived { id, destination } => {
                        if destination != self.local
                            && let Some(saved) = &self.saved
                        {
                            saved.clear(&id)?;
                        }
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
            // Queue a transfer before unrelated readiness work on the same HID actor.
            self.mouse.probe();
            let wait = if self.core.recovering()
                && (self.recovery_announced || self.core.owner().is_none())
            {
                Some("mouse_arrival")
            } else if self.core.owner().is_some() {
                None
            } else if self.observed.snapshot.count.is_none() {
                Some(if self.access_state.is_some_and(|access| !access.0) {
                    "local_access"
                } else {
                    "local_observer"
                })
            } else if samples[1 - self.local].count.is_none() {
                Some("peer_observer")
            } else if samples.iter().any(|s| s.count.is_some_and(|n| n > 1))
                || samples.iter().all(|s| s.count == Some(1))
            {
                Some("keyboard_ambiguous")
            } else if samples.iter().all(|s| !s.mouse) {
                Some("mouse_unverified")
            } else if samples.iter().all(|s| s.mouse) {
                Some("mouse_ambiguous")
            } else {
                None
            };
            if wait != last_wait || (reset && wait.is_some()) {
                if let Some(reason) = wait {
                    event(json!({"event":"evidence_wait","reason":reason}))?;
                }
                last_wait = wait;
            }
            let split = samples.iter().any(|s| s.count == Some(1) && !s.mouse);
            thread::sleep(Duration::from_millis(if split || self.core.recovering() {
                40
            } else {
                100
            }));
        }
        Ok(())
    }
}

#[cfg(test)]
mod presence_tests {
    use super::*;

    #[test]
    fn only_saved_dialer_slows_after_six_failures() {
        for attempt in 1..6 {
            assert!(reconnect_delay(attempt, Some(30)) <= Duration::from_secs(1));
        }
        for attempt in [6, 7, u32::MAX] {
            assert_eq!(
                reconnect_delay(attempt, Some(30)),
                Duration::from_secs(1800)
            );
            assert_eq!(reconnect_delay(attempt, Some(5)), Duration::from_secs(300));
            assert_eq!(reconnect_delay(attempt, None), Duration::from_secs(1));
        }
    }

    #[cfg(unix)]
    #[test]
    fn owning_app_pipe_outlives_twelve_hours_and_eof_revokes_the_lease() {
        use std::os::fd::FromRawFd;
        let mut fds = [0; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        let read = unsafe { std::fs::File::from_raw_fd(fds[0]) };
        let write = unsafe { std::fs::File::from_raw_fd(fds[1]) };
        let lifetime = SessionLifetime::owned(read).unwrap();
        assert!(lifetime.active(Instant::now() + Duration::from_secs(13 * 3600)));
        drop(write);
        assert!(!lifetime.active(Instant::now()));
    }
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
