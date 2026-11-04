use anyhow::{Result, bail};
use sloppymouse::{
    agent::{MouseControl, execute_guarded},
    follow::Outcome,
};
#[derive(Default)]
struct Fake {
    prepared: usize,
    writes: usize,
    fail_write: bool,
}
impl MouseControl for Fake {
    fn controllable(&mut self) -> Result<bool> {
        Ok(true)
    }
    fn prepare(&mut self) -> Result<()> {
        self.prepared += 1;
        Ok(())
    }
    fn write_once(&mut self) -> Result<()> {
        self.writes += 1;
        if self.fail_write {
            bail!("disconnected")
        }
        Ok(())
    }
}
#[test]
fn execution_rechecks_after_probe_and_never_retries_uncertain_write() {
    let mut f = Fake::default();
    let mut checks = 0;
    assert_eq!(
        execute_guarded(&mut f, true, &mut || {
            checks += 1;
            if checks == 2 {
                bail!("stale observer")
            }
            Ok(())
        }),
        Outcome::Refused
    );
    assert_eq!(f.prepared, 1);
    assert_eq!(f.writes, 0);
    f.fail_write = true;
    assert_eq!(
        execute_guarded(&mut f, true, &mut || Ok(())),
        Outcome::Unknown
    );
    assert_eq!(f.writes, 1);
}
#[test]
fn dry_run_preserves_hardware_and_permission_denial_precedes_probe() {
    let mut f = Fake::default();
    assert_eq!(
        execute_guarded(&mut f, false, &mut || Ok(())),
        Outcome::DryRun
    );
    assert_eq!(f.writes, 0);
    let before = f.prepared;
    assert_eq!(
        execute_guarded(&mut f, true, &mut || bail!("blocked")),
        Outcome::Refused
    );
    assert_eq!(f.prepared, before);
}
#[test]
fn runtime_rejects_sleep_clock_divergence_and_long_gaps() {
    use std::time::Duration as D;
    assert!(sloppymouse::agent::runtime_time_safe(
        D::from_millis(100),
        D::from_millis(100)
    ));
    assert!(!sloppymouse::agent::runtime_time_safe(
        D::from_millis(100),
        D::from_secs(20)
    ));
    assert!(!sloppymouse::agent::runtime_time_safe(
        D::from_secs(3),
        D::from_secs(3)
    ));
}
#[test]
fn authenticated_hello_still_requires_group_identity_and_channel_agreement() {
    use sloppymouse::agent::Hello;
    let a = Hello {
        version: 3,
        session: "a".repeat(32),
        group: "desk".into(),
        host: "a".into(),
        peer: "b".into(),
        keyboard: "k".into(),
        mouse: "m".into(),
        unit: "12345678".into(),
        channel: 1,
        peer_channel: 2,
        execute: false,
    };
    let mut b = Hello {
        version: 3,
        session: "b".repeat(32),
        group: "desk".into(),
        host: "b".into(),
        peer: "a".into(),
        keyboard: "k".into(),
        mouse: "m".into(),
        unit: "12345678".into(),
        channel: 2,
        peer_channel: 1,
        execute: false,
    };
    assert!(a.validate_peer(&b).is_ok());
    b.version = 1;
    assert!(
        a.validate_peer(&b).is_err(),
        "old typing peer must not join connection mode"
    );
    b.version = 2;
    assert!(
        a.validate_peer(&b).is_err(),
        "protocol 2 cannot share recovery semantics"
    );
    b.version = 3;
    b.group = "other".into();
    assert!(a.validate_peer(&b).is_err());
    b.group = "desk".into();
    b.unit = "87654321".into();
    assert!(a.validate_peer(&b).is_err());
    b.unit = "12345678".into();
    b.channel = 3;
    assert!(a.validate_peer(&b).is_err());
    b.channel = 2;
    b.execute = true;
    assert!(a.validate_peer(&b).is_err());
    b.execute = false;
    b.session = a.session.clone();
    assert!(a.validate_peer(&b).is_err());
}
