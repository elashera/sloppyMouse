//! Bounded HID actor. The coordination thread never waits for device queries.
use crate::{
    agent::{MouseControl, SessionLifetime},
    config::Config,
    follow::{Outcome, PRESENCE_TTL_MS, Snapshot},
    inventory, keyboard, logitech,
};
use anyhow::{Context, Result, ensure};
use hidapi::{HidApi, HidDevice};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};

#[derive(Clone)]
struct Permit {
    generation: u64,
    source_epoch: u64,
    destination_epoch: u64,
    destination_arrival: u64,
    expires: Instant,
    created: Instant,
    wall: SystemTime,
}
#[derive(Default)]
struct Safety {
    generation: u64,
    source_epoch: u64,
    destination_epoch: u64,
    destination_arrival: u64,
    source_absent: bool,
    expires: Option<Instant>,
}
impl Safety {
    fn permits(
        &self,
        permit: &Permit,
        now: Instant,
        session: &SessionLifetime,
        stopped: bool,
    ) -> bool {
        !stopped
            && session.active(now)
            && now < permit.expires
            && self.expires.is_some_and(|expires| now < expires)
            && self.source_absent
            && self.generation == permit.generation
            && self.source_epoch == permit.source_epoch
            && self.destination_epoch == permit.destination_epoch
            && self.destination_arrival == permit.destination_arrival
    }
}
#[derive(Debug)]
struct CanceledBeforeWrite;
impl std::fmt::Display for CanceledBeforeWrite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("volatile control lease canceled before write")
    }
}
impl std::error::Error for CanceledBeforeWrite {}
fn ensure_current(current: bool) -> Result<()> {
    ensure!(current, CanceledBeforeWrite);
    Ok(())
}
fn refusal(error: anyhow::Error) -> Outcome {
    if error.is::<CanceledBeforeWrite>() {
        Outcome::CanceledBeforeWrite
    } else {
        Outcome::Refused
    }
}
/// Only a typed volatile cancellation may re-arm coordination. Preparation,
/// permission and identity failures stay permanent; submitted writes never retry.
fn execute_recoverable(
    mouse: &mut impl MouseControl,
    execute: bool,
    guard: &mut impl FnMut() -> Result<()>,
) -> Outcome {
    if let Err(error) = guard() {
        return refusal(error);
    }
    if mouse.prepare().is_err() {
        // Preparation writes nothing. A concurrent link invalidation can still
        // prove cancellation; a generic query/identity failure cannot.
        return guard().err().map(refusal).unwrap_or(Outcome::Refused);
    }
    if let Err(error) = guard() {
        return refusal(error);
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
struct LocalMouse {
    binding: Config,
    local: u8,
    target: u8,
    connection: Option<(String, logitech::VerifiedControl<HidDevice>)>,
}
impl LocalMouse {
    fn invalidate(&mut self) {
        self.connection = None;
    }
    fn control(&mut self) -> Result<&mut logitech::VerifiedControl<HidDevice>> {
        let api = HidApi::new()?;
        let m = &self.binding.mouse;
        let device = inventory::select(&api, &m.selector)?;
        if self
            .connection
            .as_ref()
            .is_none_or(|(path, control)| *path != device.path || !control.is_valid())
        {
            self.connection = Some((
                device.path.clone(),
                logitech::VerifiedControl::new(logitech::open(
                    &api,
                    &device,
                    m.device_index,
                    m.report_id,
                )?),
            ));
        }
        Ok(&mut self
            .connection
            .as_mut()
            .context("missing control connection")?
            .1)
    }
}
impl MouseControl for LocalMouse {
    fn controllable(&mut self) -> Result<bool> {
        let (m, local, target) = (self.binding.mouse.clone(), self.local, self.target);
        self.control()?.verify_from(&m, local, target)?;
        Ok(true)
    }
    fn prepare(&mut self) -> Result<()> {
        let (m, local, target) = (self.binding.mouse.clone(), self.local, self.target);
        self.control()?.prepare_from(&m, local, target)
    }
    fn write_once(&mut self) -> Result<()> {
        // Do not call control(): it enumerates and could replace a prepared handle.
        self.connection
            .as_mut()
            .context("no prepared connection")?
            .1
            .write_once()
    }
}
enum Command {
    Probe(u64),
    Switch {
        id: String,
        permit: Permit,
        execute: bool,
    },
}
pub(crate) enum Completion {
    Probe {
        generation: u64,
        started: Instant,
        elapsed: Duration,
        ready: bool,
    },
    Attempt {
        id: String,
        outcome: Outcome,
        elapsed: Duration,
    },
}
pub(crate) struct MouseWorker {
    commands: Option<SyncSender<Command>>,
    results: Receiver<Completion>,
    safety: Arc<Mutex<Safety>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    generation: u64,
    outstanding: usize,
    ready_since: Option<Instant>,
}
impl MouseWorker {
    pub(crate) fn new(
        binding: Config,
        local: u8,
        target: u8,
        session: SessionLifetime,
        stop: Arc<AtomicBool>,
    ) -> Self {
        let (commands, rx) = mpsc::sync_channel(2);
        let (tx, results) = mpsc::sync_channel(4);
        let safety = Arc::new(Mutex::new(Safety::default()));
        let shared = safety.clone();
        let stopped = stop.clone();
        let thread = thread::spawn(move || {
            let mut mouse = LocalMouse {
                binding,
                local,
                target,
                connection: None,
            };
            let mut generation = 0;
            while !stopped.load(Ordering::Acquire) && session.active(Instant::now()) {
                let command = match rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(command) => command,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                let requested_generation = match &command {
                    Command::Probe(g) => *g,
                    Command::Switch { permit, .. } => permit.generation,
                };
                if generation != requested_generation {
                    mouse.invalidate();
                    generation = requested_generation;
                }
                let started = Instant::now();
                let result = match command {
                    Command::Probe(generation) => {
                        let ready = keyboard::follow_access_allowed()
                            && mouse.controllable().unwrap_or(false);
                        if !ready {
                            mouse.invalidate();
                        }
                        Completion::Probe {
                            generation,
                            started,
                            elapsed: started.elapsed(),
                            ready,
                        }
                    }
                    Command::Switch {
                        id,
                        permit,
                        execute,
                    } => {
                        let keyboard = mouse.binding.keyboard.clone();
                        let outcome = execute_recoverable(&mut mouse, execute, &mut || {
                            ensure_current(
                                shared
                                    .lock()
                                    .map_err(|_| anyhow::anyhow!("control safety unavailable"))?
                                    .permits(
                                        &permit,
                                        Instant::now(),
                                        &session,
                                        stopped.load(Ordering::Acquire),
                                    ),
                            )?;
                            ensure_current(permit.wall.elapsed().is_ok_and(|wall| {
                                crate::agent::runtime_time_safe(permit.created.elapsed(), wall)
                            }))?;
                            ensure!(
                                keyboard::follow_access_allowed(),
                                "source permission/session unavailable"
                            );
                            let api = HidApi::new()?;
                            ensure!(
                                !inventory::enumerate(&api, true)
                                    .iter()
                                    .any(|d| keyboard.selector.matches(d)),
                                "source keyboard enumerated; absence is ambiguous"
                            );
                            // Enumeration itself is allowed to take time, never extend a lease.
                            ensure_current(
                                shared
                                    .lock()
                                    .map_err(|_| anyhow::anyhow!("control safety unavailable"))?
                                    .permits(
                                        &permit,
                                        Instant::now(),
                                        &session,
                                        stopped.load(Ordering::Acquire),
                                    ),
                            )?;
                            ensure_current(permit.wall.elapsed().is_ok_and(|wall| {
                                crate::agent::runtime_time_safe(permit.created.elapsed(), wall)
                            }))?;
                            ensure!(
                                keyboard::follow_access_allowed(),
                                "source session changed during final enumeration"
                            );
                            Ok(())
                        });
                        mouse.invalidate();
                        Completion::Attempt {
                            id,
                            outcome,
                            elapsed: started.elapsed(),
                        }
                    }
                };
                if tx.try_send(result).is_err() {
                    break;
                }
            }
        });
        Self {
            commands: Some(commands),
            results,
            safety,
            stop,
            thread: Some(thread),
            generation: 0,
            outstanding: 0,
            ready_since: None,
        }
    }
    pub(crate) fn invalidate(&mut self) {
        self.generation = self.generation.saturating_add(1);
        self.ready_since = None;
        if let Ok(mut safety) = self.safety.lock() {
            safety.generation = self.generation;
            safety.source_absent = false;
            safety.expires = None;
        }
    }
    pub(crate) fn ready_age_ms(&self) -> Option<u64> {
        self.ready_since
            .map(|since| since.elapsed().as_millis().min(u128::from(u64::MAX)) as u64)
    }
    pub(crate) fn ready(&self) -> bool {
        self.ready_since
            .is_some_and(|since| since.elapsed() <= Duration::from_millis(PRESENCE_TTL_MS))
    }
    pub(crate) fn poll(&mut self) -> Vec<Completion> {
        let mut completed = Vec::new();
        while let Ok(result) = self.results.try_recv() {
            self.outstanding = self.outstanding.saturating_sub(1);
            match &result {
                Completion::Probe {
                    generation,
                    started,
                    ready,
                    ..
                } if *generation == self.generation => {
                    self.ready_since = ready.then_some(*started);
                }
                Completion::Attempt { .. } => {
                    self.ready_since = None;
                }
                _ => {}
            }
            completed.push(result);
        }
        completed
    }
    pub(crate) fn probe(&mut self) {
        // Leave idle time between successful HID queries for an arriving
        // switch. Invalidations and failed probes remain eligible immediately.
        if self
            .ready_since
            .is_none_or(|t| t.elapsed() >= Duration::from_millis(350))
            && self.outstanding == 0
            && self
                .commands
                .as_ref()
                .is_some_and(|tx| tx.try_send(Command::Probe(self.generation)).is_ok())
        {
            self.outstanding += 1;
        }
    }
    pub(crate) fn evidence(
        &mut self,
        source: &Snapshot,
        destination: &Snapshot,
        source_allowed: bool,
    ) {
        if let Ok(mut safety) = self.safety.lock() {
            safety.generation = self.generation;
            safety.source_epoch = source.epoch;
            safety.destination_epoch = destination.epoch;
            safety.destination_arrival = destination.arrival;
            safety.source_absent =
                source_allowed && source.count == Some(0) && destination.count == Some(1);
            safety.expires = destination
                .presence_age_ms
                .filter(|age| *age < PRESENCE_TTL_MS)
                .map(|age| Instant::now() + Duration::from_millis(PRESENCE_TTL_MS - age));
        }
    }
    pub(crate) fn switch(&mut self, id: String, execute: bool) -> bool {
        let Ok(safety) = self.safety.lock() else {
            return false;
        };
        let Some(expires) = safety.expires else {
            return false;
        };
        let permit = Permit {
            generation: self.generation,
            source_epoch: safety.source_epoch,
            destination_epoch: safety.destination_epoch,
            destination_arrival: safety.destination_arrival,
            expires,
            created: Instant::now(),
            wall: SystemTime::now(),
        };
        let queued = self.commands.as_ref().is_some_and(|tx| {
            tx.try_send(Command::Switch {
                id,
                permit,
                execute,
            })
            .is_ok()
        });
        if queued {
            self.outstanding += 1;
            self.ready_since = None;
        }
        queued
    }
}
impl Drop for MouseWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.commands.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_queued_slow_probe_pause_deadline_and_reconnect_never_authorize_write() {
        let now = Instant::now();
        let permit = Permit {
            generation: 1,
            source_epoch: 2,
            destination_epoch: 3,
            destination_arrival: 4,
            expires: now + Duration::from_secs(1),
            created: now,
            wall: SystemTime::now(),
        };
        let mut safety = Safety {
            generation: 1,
            source_epoch: 2,
            destination_epoch: 3,
            destination_arrival: 4,
            source_absent: true,
            expires: Some(permit.expires),
        };
        let deadline = now + Duration::from_secs(2);
        assert!(safety.permits(&permit, now, &SessionLifetime::until(deadline), false));
        assert!(
            !safety.permits(&permit, now, &SessionLifetime::until(deadline), true),
            "Pause cancels queued work"
        );
        assert!(
            !safety.permits(&permit, deadline, &SessionLifetime::until(deadline), false),
            "runtime deadline never renews"
        );
        assert!(
            !safety.permits(
                &permit,
                permit.expires,
                &SessionLifetime::until(deadline),
                false
            ),
            "slow preparation cannot renew its original lease"
        );
        safety.generation += 1;
        assert!(
            !safety.permits(&permit, now, &SessionLifetime::until(deadline), false),
            "reconnect invalidates in-flight preparation"
        );
        safety.generation -= 1;
        safety.destination_arrival += 1;
        assert!(
            !safety.permits(&permit, now, &SessionLifetime::until(deadline), false),
            "a new destination connection is not the old transfer"
        );
        safety.destination_arrival -= 1;
        safety.source_absent = false;
        assert!(
            !safety.permits(&permit, now, &SessionLifetime::until(deadline), false),
            "unknown/source-present is never absence"
        );
    }
    #[derive(Default)]
    struct FakeMouse {
        prepared: usize,
        writes: usize,
        fail_prepare: bool,
        fail_write: bool,
    }
    impl MouseControl for FakeMouse {
        fn controllable(&mut self) -> Result<bool> {
            Ok(true)
        }
        fn prepare(&mut self) -> Result<()> {
            self.prepared += 1;
            ensure!(!self.fail_prepare, "identity not verified");
            Ok(())
        }
        fn write_once(&mut self) -> Result<()> {
            self.writes += 1;
            ensure!(!self.fail_write, "write completion unknown");
            Ok(())
        }
    }
    fn policy_pair() -> [crate::follow::Core; 2] {
        [0, 1].map(|local| {
            crate::follow::Core::new(
                "desk".into(),
                ["a".into(), "b".into()],
                local,
                format!("s{local}"),
            )
        })
    }
    fn split_samples() -> [Snapshot; 2] {
        [0, 1].map(|i| Snapshot {
            epoch: 1,
            count: Some(u8::from(i == 1)),
            arrival: 1,
            mouse: i == 0,
            presence_age_ms: Some(0),
            ..Snapshot::default()
        })
    }
    fn pump(
        cores: &mut [crate::follow::Core; 2],
        samples: &[Snapshot; 2],
        start: u64,
        count: u64,
    ) -> Vec<crate::follow::Request> {
        let mut queued = Vec::new();
        for tick in start..start + count {
            let sent = [cores[0].control(), cores[1].control()];
            for i in 0..2 {
                for action in cores[i].step(tick * 100, samples, &sent[1 - i]) {
                    if let crate::follow::Action::Switch(request) = action {
                        queued.push(request);
                    }
                }
            }
        }
        queued
    }
    fn permit_and_safety(samples: &[Snapshot; 2]) -> (Permit, Safety, Instant) {
        let now = Instant::now();
        let permit = Permit {
            generation: 1,
            source_epoch: samples[0].epoch,
            destination_epoch: samples[1].epoch,
            destination_arrival: samples[1].arrival,
            expires: now + Duration::from_secs(1),
            created: now,
            wall: SystemTime::now(),
        };
        let safety = Safety {
            generation: 1,
            source_epoch: samples[0].epoch,
            destination_epoch: samples[1].epoch,
            destination_arrival: samples[1].arrival,
            source_absent: true,
            expires: Some(permit.expires),
        };
        (permit, safety, now + Duration::from_secs(2))
    }
    #[test]
    fn queued_interruption_cancels_before_write_then_fresh_reconnect_permits_exactly_one_write() {
        let mut cores = policy_pair();
        let mut samples = split_samples();
        let initial = pump(&mut cores, &samples, 0, 8);
        assert_eq!(initial.len(), 1);
        let (permit, mut safety, deadline) = permit_and_safety(&samples);
        let (queue, commands) = mpsc::sync_channel(2);
        queue
            .send(Command::Switch {
                id: initial[0].id.clone(),
                permit,
                execute: true,
            })
            .unwrap();
        // The actor has not dequeued the transfer when transport invalidates its generation.
        for core in &mut cores {
            core.interrupt();
        }
        safety.generation += 1;
        let mut mouse = FakeMouse::default();
        let Command::Switch {
            id,
            permit,
            execute,
        } = commands.recv().unwrap()
        else {
            panic!("expected queued transfer")
        };
        let outcome = execute_recoverable(&mut mouse, execute, &mut || {
            ensure_current(safety.permits(
                &permit,
                permit.created,
                &SessionLifetime::until(deadline),
                false,
            ))
        });
        assert_eq!(outcome, Outcome::CanceledBeforeWrite);
        assert_eq!(mouse.writes, 0);
        assert_eq!(mouse.prepared, 0);
        cores[0].attempt(&id, outcome);
        // Cancellation is not fresh destination evidence and does not authorize an immediate write.
        samples[1].presence_age_ms = Some(PRESENCE_TTL_MS + 1);
        assert!(pump(&mut cores, &samples, 8, 6).is_empty());
        samples[1].presence_age_ms = Some(0);
        let renewed = pump(&mut cores, &samples, 14, 8);
        assert_eq!(renewed.len(), 1);
        assert_ne!(
            renewed[0].id, id,
            "the canceled request itself is never replayed as a write"
        );
        let (permit, safety, deadline) = permit_and_safety(&samples);
        let outcome = execute_recoverable(&mut mouse, true, &mut || {
            ensure_current(safety.permits(
                &permit,
                permit.created,
                &SessionLifetime::until(deadline),
                false,
            ))
        });
        assert_eq!(outcome, Outcome::Written);
        assert_eq!(mouse.writes, 1);
        cores[0].attempt(&renewed[0].id, outcome);
        assert!(pump(&mut cores, &samples, 22, 4).is_empty());
        samples[0].mouse = false;
        samples[1].mouse = true;
        assert!(pump(&mut cores, &samples, 26, 6).is_empty());
        assert_eq!(cores[0].owner(), Some(1));
        assert_eq!(cores[1].owner(), Some(1));
        assert_eq!(mouse.writes, 1);
    }
    #[test]
    fn queued_unknown_write_never_rearms_the_same_connection_after_reconnect() {
        let mut cores = policy_pair();
        let samples = split_samples();
        let initial = pump(&mut cores, &samples, 0, 8);
        assert_eq!(initial.len(), 1);
        let (permit, safety, deadline) = permit_and_safety(&samples);
        let mut mouse = FakeMouse {
            fail_write: true,
            ..FakeMouse::default()
        };
        let outcome = execute_recoverable(&mut mouse, true, &mut || {
            ensure_current(safety.permits(
                &permit,
                permit.created,
                &SessionLifetime::until(deadline),
                false,
            ))
        });
        assert_eq!(outcome, Outcome::Unknown);
        assert_eq!(mouse.writes, 1);
        cores[0].attempt(&initial[0].id, outcome);
        for core in &mut cores {
            core.interrupt();
        }
        assert!(pump(&mut cores, &samples, 8, 120).is_empty());
        assert!(cores.iter().all(|core| core.recovering()));
        assert_eq!(mouse.writes, 1);
    }
    #[test]
    fn preparation_permission_and_explicit_dry_run_are_not_retryable_cancellations() {
        let mut mouse = FakeMouse {
            fail_prepare: true,
            ..FakeMouse::default()
        };
        assert_eq!(
            execute_recoverable(&mut mouse, true, &mut || Ok(())),
            Outcome::Refused
        );
        mouse.fail_prepare = false;
        assert_eq!(
            execute_recoverable(&mut mouse, true, &mut || anyhow::bail!("permission denied")),
            Outcome::Refused
        );
        assert_eq!(
            execute_recoverable(&mut mouse, false, &mut || Ok(())),
            Outcome::DryRun
        );
        assert_eq!(mouse.writes, 0);
    }
}
