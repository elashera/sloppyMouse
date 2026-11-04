//! Experimental user-session follower. Network carries metadata, never input.
use crate::{
    agent_config::{AgentConfig, random_id, read_key},
    config::Config,
    follow::{Action, Control, Core, Outcome, Snapshot},
    hidpp::Client,
    inventory,
    keyboard::{self, NativeSignal},
    logitech,
    peer::{self, PeerLink},
};
use anyhow::{Context, Result, ensure};
use hidapi::{HidApi, HidDevice};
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
struct LocalMouse<'a> {
    binding: &'a Config,
    local: u8,
    target: u8,
    prepared: Option<(Client<HidDevice>, u8)>,
}
impl MouseControl for LocalMouse<'_> {
    fn controllable(&mut self) -> Result<bool> {
        let api = HidApi::new()?;
        let d = inventory::select(&api, &self.binding.mouse.selector)?;
        let m = &self.binding.mouse;
        let caps = logitech::probe(&mut logitech::open(&api, &d, m.device_index, m.report_id)?)?;
        logitech::authorize_from(&caps, m, self.local, self.target)?;
        Ok(true)
    }
    fn prepare(&mut self) -> Result<()> {
        self.prepared = None;
        let api = HidApi::new()?;
        let m = &self.binding.mouse;
        let d = inventory::select(&api, &m.selector)?;
        let mut client = logitech::open(&api, &d, m.device_index, m.report_id)?;
        let caps = logitech::probe(&mut client)?;
        let index = logitech::authorize_from(&caps, m, self.local, self.target)?;
        self.prepared = Some((client, index));
        Ok(())
    }
    fn write_once(&mut self) -> Result<()> {
        let (mut client, index) = self.prepared.take().context("no prepared mouse control")?;
        client.switch_once(index, self.target - 1)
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
            p.version == 2
                && self.version == 2
                && p.host == self.peer
                && p.peer == self.host
                && p.group == self.group
                && p.keyboard == self.keyboard
                && p.mouse == self.mouse
                && p.unit.eq_ignore_ascii_case(&self.unit)
                && p.channel == self.peer_channel
                && p.peer_channel == self.channel
                && p.execute == self.execute,
            "authenticated peer mismatch: update both Macs to connection-following protocol 2; check group, identity, channels and execution mode"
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
}
#[derive(Default)]
struct Observed {
    snapshot: Snapshot,
    last_activity: Option<Instant>,
    last_presence: Option<Instant>,
    last_count: Option<usize>,
}
impl Observed {
    fn drain(&mut self, rx: &Receiver<NativeSignal>) -> Result<()> {
        loop {
            match rx.try_recv() {
                Ok(NativeSignal::Presence { count, epoch }) => {
                    if self.snapshot.epoch != epoch {
                        self.snapshot.count = None;
                        self.last_activity = None;
                    }
                    if count == 1 && (self.last_count == Some(0) || self.snapshot.arrival == 0) {
                        self.snapshot.arrival = self.snapshot.arrival.saturating_add(1);
                    }
                    self.last_count = Some(count);
                    self.last_presence = None;
                    self.snapshot.epoch = epoch;
                    self.snapshot.count = Some(u8::try_from(count).unwrap_or(255));
                }
                Ok(NativeSignal::Activity { epoch, observed_at }) => {
                    if epoch == self.snapshot.epoch && self.snapshot.count == Some(1) {
                        self.snapshot.activity += 1;
                        self.last_activity = Some(observed_at);
                    }
                }
                Ok(NativeSignal::StablePresence { epoch, observed_at }) => {
                    if epoch == self.snapshot.epoch && self.snapshot.count == Some(1) {
                        self.last_presence = Some(observed_at);
                    }
                }
                Ok(NativeSignal::Discontinuity { epoch }) => {
                    self.snapshot.epoch = epoch;
                    self.snapshot.count = None;
                    self.last_activity = None;
                    self.last_presence = None;
                }
                Ok(NativeSignal::SessionSuspended) => {
                    self.snapshot.count = None;
                    return Err(Interrupted.into());
                }
                Ok(NativeSignal::Unavailable) | Err(TryRecvError::Disconnected) => {
                    self.snapshot.count = None;
                    anyhow::bail!("keyboard observer unavailable; no automatic switch authorized");
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        self.snapshot.presence_age_ms = self
            .last_presence
            .map(|t| t.elapsed().as_millis().min(u128::from(u64::MAX)) as u64);
        self.snapshot.activity_age_ms = self
            .last_activity
            .map(|t| t.elapsed().as_millis().min(u128::from(u64::MAX)) as u64);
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
    ensure!(
        keyboard::follow_access_allowed(),
        "keyboard observation unavailable: check Input Monitoring, secure input and user session; corporate policy may forbid access; no bypass attempted"
    );
    let key = read_key(&c.key)?;
    let started = Instant::now();
    let duration = Duration::from_secs(seconds);
    event(
        json!({"event":"agent_start","mode":"follow_on_connection","execute":execute,"host":binding.local_host,"requires_fresh_baseline":true}),
    )?;
    // Connection attempts, not switch retries. Every new link starts with no owner.
    let mut recovering = false;
    loop {
        if started.elapsed() >= duration {
            return Ok(());
        }
        if !keyboard::follow_access_allowed() {
            recovering = true;
            event(json!({"event":"session_suspended"}))?;
            thread::sleep(Duration::from_secs(1));
            continue;
        }
        let link = peer::connect_pair(&binding.local_host, &c.peer_host, c.listen, c.peer, &key);
        let mut link = match link {
            Ok(link) => link,
            Err(_) => {
                event(json!({"event":"peer_unavailable"}))?;
                thread::sleep(Duration::from_secs(1));
                continue;
            }
        };
        let hello = Hello {
            version: 2,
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
        let hello_bytes = match link.exchange(&serde_json::to_vec(&hello)?) {
            Ok(bytes) => bytes,
            Err(_) => {
                recovering = true;
                event(json!({"event":"reconnecting"}))?;
                thread::sleep(Duration::from_secs(1));
                continue;
            }
        };
        let remote: Hello = serde_json::from_slice(&hello_bytes)?;
        hello.validate_peer(&remote)?;
        event(
            json!({"event":"peer_authenticated","mode":"follow_on_connection","next":"wait for stable keyboard connection; no typing required"}),
        )?;
        let (tx, rx) = mpsc::sync_channel(64);
        let stop = Arc::new(AtomicBool::new(false));
        let observe_binding = binding.keyboard.clone();
        let observer_stop = stop.clone();
        let remaining = duration.saturating_sub(started.elapsed());
        let observer = thread::spawn(move || {
            keyboard::observe_follow(&observe_binding, remaining, tx, observer_stop)
        });
        let result = run_link(
            c, binding, execute, started, duration, &hello, &remote, &mut link, &rx, recovering,
        );
        stop.store(true, Ordering::Release);
        let observer_result = observer
            .join()
            .map_err(|_| anyhow::anyhow!("keyboard observer thread failed"))?;
        if result.is_ok() {
            observer_result?;
            return Ok(());
        }
        if result
            .as_ref()
            .err()
            .is_some_and(|error| error.is::<Interrupted>())
        {
            // A new link must establish aligned peripherals before any further write.
            recovering = true;
            event(json!({"event":"reconnecting"}))?;
            thread::sleep(Duration::from_secs(1));
            continue;
        }
        // Fail closed rather than silently reusing an uncertain physical transfer.
        event(
            json!({"event":"link_or_observer_failed","ownership":"unknown","automatic_retry":false,"recovery":"restore both peripherals manually, then restart both agents"}),
        )?;
        return result;
    }
}
#[allow(clippy::too_many_arguments)]
fn run_link(
    c: &AgentConfig,
    binding: &Config,
    execute: bool,
    started: Instant,
    duration: Duration,
    hello: &Hello,
    remote: &Hello,
    link: &mut PeerLink,
    rx: &Receiver<NativeSignal>,
    mut recovering: bool,
) -> Result<()> {
    let local = usize::from(binding.local_host > c.peer_host);
    let mut hosts = [binding.local_host.clone(), c.peer_host.clone()];
    hosts.sort();
    let mut core = Core::new(
        binding.group.clone(),
        hosts.clone(),
        local,
        hello.session.clone(),
    );
    let mut observed = Observed::default();
    let mut mouse = LocalMouse {
        binding,
        local: c.local_channel,
        target: c.peer_channel,
        prepared: None,
    };
    let mut seq = 0;
    let mut last_peer = 0;
    let mut previous_tick = Instant::now();
    let mut previous_wall = SystemTime::now();
    let mut requested_at: Option<Instant> = None;
    let mut attempt_seen_at: Option<Instant> = None;
    while started.elapsed() < duration {
        if !keyboard::follow_access_allowed() {
            return Err(Interrupted.into());
        }
        ensure!(
            runtime_time_safe(previous_tick.elapsed(), previous_wall.elapsed()?),
            Interrupted
        );
        previous_tick = Instant::now();
        previous_wall = SystemTime::now();
        observed.drain(rx)?;
        let probe_start = Instant::now();
        observed.snapshot.mouse = mouse.controllable().unwrap_or(false);
        ensure!(probe_start.elapsed() < Duration::from_secs(1), Interrupted);
        observed.drain(rx)?;
        seq += 1;
        let frame = Frame {
            session: hello.session.clone(),
            seq,
            snapshot: observed.snapshot.clone(),
            control: core.control(),
        };
        let exchange_start = Instant::now();
        let bytes = link
            .exchange(&serde_json::to_vec(&frame)?)
            .map_err(|_| Interrupted)?;
        let roundtrip = exchange_start.elapsed();
        ensure!(
            runtime_time_safe(previous_tick.elapsed(), previous_wall.elapsed()?),
            Interrupted
        );
        ensure!(roundtrip < Duration::from_secs(1), Interrupted);
        let mut incoming: Frame = serde_json::from_slice(&bytes)?;
        ensure!(
            incoming.session == remote.session && incoming.seq == last_peer + 1,
            "stale or reordered peer frame"
        );
        last_peer = incoming.seq;
        if let Some(r) = &incoming.control.request {
            let prefix = format!("{}:", remote.session);
            ensure!(
                r.id.strip_prefix(&prefix)
                    .and_then(|n| n.parse::<u64>().ok())
                    .is_some_and(|n| n > 0),
                "request does not belong to this authenticated session"
            );
        }
        if let Some(age) = incoming.snapshot.presence_age_ms.as_mut() {
            *age = age.saturating_add(roundtrip.as_millis() as u64);
        }
        if let Some(age) = incoming.snapshot.activity_age_ms.as_mut() {
            *age = age.saturating_add(roundtrip.as_millis() as u64);
        }
        observed.drain(rx)?;
        let mut samples = [Snapshot::default(), Snapshot::default()];
        samples[local] = observed.snapshot.clone();
        samples[1 - local] = incoming.snapshot;
        if recovering {
            let aligned = (0..2).any(|i| {
                samples[i].count == Some(1)
                    && samples[1 - i].count == Some(0)
                    && samples[i].mouse
                    && !samples[1 - i].mouse
                    && samples[i]
                        .presence_age_ms
                        .is_some_and(|age| age <= crate::follow::PRESENCE_TTL_MS)
            });
            if !aligned {
                event(json!({"event":"recovery_waiting"}))?;
                thread::sleep(Duration::from_millis(100));
                continue;
            }
            recovering = false;
        }
        let actions = core.step(milliseconds(started), &samples, &incoming.control);
        if core.control().request.is_some() && requested_at.is_none() {
            requested_at = Some(Instant::now());
            attempt_seen_at = None;
            event(
                json!({"event":"follow_requested","group":binding.group,"destination":binding.local_host,
    "request_id":core.control().request.as_ref().map(|r|&r.id),"presence_confirmation_age_ms":observed.snapshot.presence_age_ms,"peer_exchange_ms":roundtrip.as_millis()}),
            )?;
        }
        if incoming.control.attempt.is_some() && requested_at.is_some() && attempt_seen_at.is_none()
        {
            attempt_seen_at = Some(Instant::now());
            event(
                json!({"event":"source_attempt_observed","request_to_attempt_ms":requested_at.map(milliseconds)}),
            )?;
        }
        for action in actions {
            match action {
                Action::Baseline(owner) => {
                    event(
                        json!({"event":"baseline_ready","owner":hosts[owner],"next":"switch keyboard profile; following begins after connection settles"}),
                    )?;
                }
                Action::Switch(request) => {
                    let before = Instant::now();
                    let expected_epoch = samples[local].epoch;
                    let peer_remaining = crate::follow::PRESENCE_TTL_MS
                        .saturating_sub(samples[1 - local].presence_age_ms.unwrap_or(u64::MAX));
                    let outcome = execute_guarded(&mut mouse, execute, &mut || {
                        observed.drain(rx)?;
                        ensure!(
                            runtime_time_safe(previous_tick.elapsed(), previous_wall.elapsed()?),
                            "runtime discontinuity before write"
                        );
                        ensure!(
                            observed.snapshot.epoch == expected_epoch
                                && observed.snapshot.count == Some(0),
                            "source keyboard state changed"
                        );
                        ensure!(
                            before.elapsed().as_millis() <= u128::from(peer_remaining),
                            "destination presence expired while probing"
                        );
                        ensure!(keyboard::follow_access_allowed(), "source session unsafe");
                        let api = HidApi::new()?;
                        ensure!(
                            !inventory::enumerate(&api, true)
                                .iter()
                                .any(|d| binding.keyboard.selector.matches(d)),
                            "source keyboard is enumerated; refusing ambiguous absence"
                        );
                        Ok(())
                    });
                    core.attempt(&request.id, outcome);
                    event(
                        json!({"event":"switch_attempt","request_id":request.id,"outcome":outcome,"prepare_and_write_ms":before.elapsed().as_millis(),"arrival_confirmed":false,"automatic_retry":false}),
                    )?;
                }
                Action::Arrived { id, destination } => {
                    event(
                        json!({"event":"mouse_arrival_confirmed","request_id":id,"destination":hosts[destination],
     "locally_verified":destination==local,"request_to_arrival_ms":requested_at.map(milliseconds),
     "attempt_observed_to_arrival_ms":attempt_seen_at.map(milliseconds)}),
                    )?;
                    requested_at = None;
                    attempt_seen_at = None;
                }
                Action::Reset => {
                    event(
                        json!({"event":"evidence_reset","next":"restore peripherals manually if needed; reconnect keyboard to request again"}),
                    )?;
                    requested_at = None;
                    attempt_seen_at = None;
                }
            }
        }
        thread::sleep(Duration::from_millis(100));
    }
    Ok(())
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
}
