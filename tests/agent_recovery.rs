//! Authenticated link recovery must never turn one transfer into another write.
use sloppymouse::follow::{Action, Control, Core, Outcome, Snapshot};

fn pair() -> [Core; 2] {
    [0, 1].map(|local| {
        Core::new(
            "desk".into(),
            ["a".into(), "b".into()],
            local,
            format!("s{local}"),
        )
    })
}
fn samples() -> [Snapshot; 2] {
    [0, 1].map(|i| Snapshot {
        epoch: 1,
        count: Some(u8::from(i == 1)),
        arrival: 1,
        presence_age_ms: Some(0),
        mouse: i == 0,
        ..Snapshot::default()
    })
}
fn prime(c: &mut [Core; 2], s: &[Snapshot; 2]) {
    for now in [0, 10, 20] {
        for core in &mut *c {
            core.step(now, s, &Control::default());
        }
    }
}
fn queued(c: &mut [Core; 2], s: &[Snapshot; 2]) -> String {
    prime(c, s);
    let actions = c[0].step(30, s, &c[1].control());
    let [Action::Switch(request)] = actions.as_slice() else {
        panic!("{actions:?}")
    };
    request.id.clone()
}
fn submitted(c: &mut [Core; 2], s: &[Snapshot; 2]) -> String {
    let id = queued(c, s);
    c[0].attempt(&id, Outcome::Unknown);
    id
}
#[test]
fn idle_link_loss_with_split_devices_recovers_without_manual_alignment() {
    let mut c = pair();
    let s = samples();
    // Destination has a request, but the source has not submitted any transfer.
    prime(&mut c, &s);
    let original = c[1].control().request.unwrap().id;
    for core in &mut c {
        core.interrupt();
    }
    prime(&mut c, &s);
    assert_eq!(c[1].control().request.unwrap().id, original);
    assert!(matches!(
        c[0].step(30, &s, &c[1].control()).as_slice(),
        [Action::Switch(_)]
    ));
}
#[test]
fn interrupted_unknown_write_survives_link_and_peer_restart_without_duplicate() {
    let mut c = pair();
    let mut s = samples();
    submitted(&mut c, &s);
    c[0].interrupt();
    c[0].peer_restarted();
    let [_, fresh_destination] = pair();
    c[1] = fresh_destination;
    // The fresh destination process can request, but the source retains the hold.
    for now in [100, 110, 120, 20_000] {
        c[1].step(now, &s, &Control::default());
        let actions = c[0].step(now, &s, &c[1].control());
        assert!(!actions.iter().any(|a| matches!(a, Action::Switch(_))));
    }
    assert!(c[0].recovering());
    // A clock/topology epoch change is not proof that the write failed.
    s[0].epoch += 1;
    c[0].step(21_000, &s, &Control::default());
    assert!(c[0].recovering());
}
#[test]
fn verified_arrival_reconciles_after_deadline_and_allows_a_later_connection() {
    let mut c = pair();
    let mut s = samples();
    let id = submitted(&mut c, &s);
    for core in &mut c {
        core.interrupt();
    }
    s[0].count = None;
    c[0].step(20_000, &s, &Control::default());
    assert!(c[0].recovering());
    s[0].count = Some(0);
    s[0].mouse = false;
    s[1].mouse = true;
    let arrived = c[0].step(21_000, &s, &Control::default());
    assert!(
        arrived
            .iter()
            .any(|a| matches!(a, Action::Arrived { id: got, destination: 1 } if got == &id))
    );
    assert!(!c[0].recovering());
    c[1].step(21_000, &s, &c[0].control());
    s[0].count = Some(1);
    s[1].count = Some(0);
    s[0].arrival += 1;
    for now in [22_000, 22_010, 22_020] {
        let p = c[1].control();
        c[0].step(now, &s, &p);
        let p = c[0].control();
        c[1].step(now, &s, &p);
    }
    assert!(
        c[1].recovering(),
        "the later independent transfer is admitted exactly once"
    );
}
#[test]
fn recovery_from_a_surviving_peer_blocks_a_new_process_until_verified_arrival() {
    let mut old = pair();
    let mut s = samples();
    submitted(&mut old, &s);
    old[0].interrupt();
    let recovery = old[0].control();
    let mut fresh = pair();
    fresh[1].step(100, &s, &recovery);
    assert!(fresh[1].recovering());
    assert!(fresh[1].control().request.is_none());
    s[0].mouse = false;
    s[1].mouse = true;
    assert!(
        fresh[1]
            .step(200, &s, &recovery)
            .iter()
            .any(|a| matches!(a, Action::Arrived { .. }))
    );
}
#[test]
fn recovery_rejects_wrong_group_unknown_destination_and_conflicting_transfers() {
    let mut c = pair();
    let s = samples();
    submitted(&mut c, &s);
    c[0].interrupt();
    let mut bad = c[0].control();
    bad.recovery.as_mut().unwrap().group = "other".into();
    let mut fresh = pair();
    fresh[1].step(100, &s, &bad);
    assert!(!fresh[1].recovering());
    bad.recovery.as_mut().unwrap().group = "desk".into();
    bad.recovery.as_mut().unwrap().destination = "outsider".into();
    fresh[1].step(110, &s, &bad);
    assert!(!fresh[1].recovering());
    let mut conflict = c[0].control();
    conflict.recovery.as_mut().unwrap().id = "other:1".into();
    assert!(
        !c[0]
            .step(120, &s, &conflict)
            .iter()
            .any(|a| matches!(a, Action::Switch(_)))
    );
    assert!(c[0].recovering());
}
#[test]
fn secure_input_is_source_only_and_missing_permission_or_login_denies_both() {
    use sloppymouse::keyboard::FollowAccess;
    let access = FollowAccess {
        input_monitoring: true,
        logged_in_console: true,
        secure_input: true,
    };
    assert!(access.source_allowed());
    assert!(!access.destination_allowed());
    for denied in [
        FollowAccess {
            input_monitoring: false,
            ..access
        },
        FollowAccess {
            logged_in_console: false,
            ..access
        },
    ] {
        assert!(!denied.source_allowed());
        assert!(!denied.destination_allowed());
    }
}

#[test]
fn queued_source_write_must_finish_before_arrival_can_release_its_hold() {
    let mut c = pair();
    let mut s = samples();
    prime(&mut c, &s);
    let actions = c[0].step(30, &s, &c[1].control());
    let [Action::Switch(request)] = actions.as_slice() else {
        panic!("expected source action")
    };
    let id = request.id.clone();
    s[0].mouse = false;
    s[1].mouse = true;
    assert!(
        !c[0]
            .step(40, &s, &Control::default())
            .iter()
            .any(|a| matches!(a, Action::Arrived { .. }))
    );
    c[0].attempt(&id, Outcome::Unknown);
    assert!(
        c[0].step(50, &s, &Control::default())
            .iter()
            .any(|a| matches!(a, Action::Arrived { .. }))
    );
}
#[test]
fn definite_no_write_is_retained_across_a_reconnect_and_releases_peer_uncertainty() {
    let mut c = pair();
    let s = samples();
    let id = submitted(&mut c, &s);
    let recovery = c[0].control();
    c[1].step(40, &s, &recovery);
    assert!(c[1].recovering());
    c[0].attempt(&id, Outcome::Refused);
    c[0].step(50, &s, &Control::default());
    c[0].interrupt();
    c[1].step(60, &s, &c[0].control());
    assert!(!c[1].recovering());
    assert!(c[1].control().request.is_none());
}

#[test]
fn cancellation_for_an_older_request_cannot_rearm_a_later_unknown_transfer() {
    let mut c = pair();
    let s = samples();
    let first = queued(&mut c, &s);
    c[0].attempt(&first, Outcome::CanceledBeforeWrite);
    let mut newer = None;
    for now in 40..60 {
        let sent = [c[0].control(), c[1].control()];
        for i in 0..2 {
            for action in c[i].step(now, &s, &sent[1 - i]) {
                if let Action::Switch(request) = action {
                    newer = Some(request.id);
                }
            }
        }
    }
    let second = newer.expect("fresh evidence should authorize a new request");
    assert_ne!(first, second);
    c[0].attempt(&second, Outcome::Unknown);
    let stale = Control {
        attempt: Some(sloppymouse::follow::Attempt {
            id: first,
            outcome: Outcome::CanceledBeforeWrite,
        }),
        ..Control::default()
    };
    for now in [100, 20_000, 21_000] {
        assert!(
            !c[1]
                .step(now, &s, &stale)
                .iter()
                .any(|a| matches!(a, Action::Switch(_)))
        );
        assert!(
            !c[0]
                .step(now, &s, &c[1].control())
                .iter()
                .any(|a| matches!(a, Action::Switch(_)))
        );
    }
    assert!(c[0].recovering());
}
#[test]
fn late_prewrite_cancellation_can_rearm_after_destination_dropped_volatile_pending() {
    let mut c = pair();
    let mut s = samples();
    let first = queued(&mut c, &s);
    // The destination did not receive the source's queued/uncertain record before observation went unavailable.
    s[1].count = None;
    c[1].step(40, &s, &Control::default());
    c[0].attempt(&first, Outcome::CanceledBeforeWrite);
    s[1].count = Some(1);
    let mut switched = 0;
    for now in 50..70 {
        let sent = [c[0].control(), c[1].control()];
        for i in 0..2 {
            switched += c[i]
                .step(now, &s, &sent[1 - i])
                .iter()
                .filter(|a| matches!(a, Action::Switch(_)))
                .count();
        }
    }
    assert_eq!(
        switched, 1,
        "late definite cancellation is correlated to its exact consumed request"
    );
}

#[test]
fn reconnect_with_temporarily_missing_observer_resumes_the_original_unsent_request() {
    let mut cores = pair();
    let mut s = samples();
    prime(&mut cores, &s);
    let id = cores[1].control().request.unwrap().id;
    for core in &mut cores {
        core.interrupt();
    }
    s[0].count = None;
    s[1].epoch += 1;
    s[1].presence_age_ms = None;
    for core in &mut cores {
        core.step(100, &s, &Control::default());
    }
    assert!(cores[1].control().request.is_none());
    s[0].count = Some(0);
    s[1].presence_age_ms = Some(0);
    let mut sent = Vec::new();
    for tick in 2..12 {
        let frames = [cores[0].control(), cores[1].control()];
        for i in 0..2 {
            for action in cores[i].step(20_000 + tick * 100, &s, &frames[1 - i]) {
                if let Action::Switch(r) = action {
                    sent.push(r.id);
                }
            }
        }
    }
    assert_eq!(sent, [id]);
}

#[test]
fn a_restarted_destination_adopts_the_surviving_sources_transfer() {
    let mut old = pair();
    let mut s = samples();
    let id = submitted(&mut old, &s);
    let mut fresh = Core::new("desk".into(), ["a".into(), "b".into()], 1, "new".into());
    for t in 0..4 {
        fresh.step(t, &s, &Control::default());
    }
    assert_ne!(fresh.control().request.unwrap().id, id);
    fresh.step(100, &s, &old[0].control());
    assert_eq!(fresh.control().recovery.map(|r| r.id), Some(id.clone()));
    assert!(fresh.control().request.is_none());
    s[0].mouse = false;
    s[1].mouse = true;
    assert!(
        matches!(fresh.step(200, &s, &old[0].control()).as_slice(), [Action::Arrived { id: got, .. }] if got == &id)
    );
}

#[test]
fn renewed_epoch_adopts_the_original_sources_outcome_without_a_second_write() {
    let mut c = pair();
    let mut s = samples();
    let original = submitted(&mut c, &s);
    // The write was attempted but the destination received no acknowledgement.
    c[1].interrupt();
    s[1].epoch += 1;
    c[1].step(30_000, &s, &Control::default());
    let renewed = c[1].control().request.unwrap();
    assert_eq!(renewed.id, original);
    assert_eq!(renewed.epoch, s[1].epoch);
    c[1].peer_restarted();
    for now in 30_001..30_020 {
        let sent = [c[0].control(), c[1].control()];
        for i in 0..2 {
            assert!(
                !c[i]
                    .step(now, &s, &sent[1 - i])
                    .iter()
                    .any(|a| matches!(a, Action::Switch(_)))
            );
        }
    }
    assert!(c.iter().all(Core::recovering));
    assert_eq!(c[1].control().recovery.unwrap().epoch, renewed.epoch - 1);
    s[0].mouse = false;
    s[1].mouse = true;
    let mut arrivals = 0;
    for now in 30_020..30_030 {
        let sent = [c[0].control(), c[1].control()];
        for i in 0..2 {
            for action in c[i].step(now, &s, &sent[1 - i]) {
                if matches!(action, Action::Arrived { .. }) {
                    arrivals += 1;
                }
                assert!(!matches!(action, Action::Switch(_)));
            }
        }
    }
    assert_eq!(arrivals, 2);
}
