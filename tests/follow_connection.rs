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
fn snapshots(target: usize) -> [Snapshot; 2] {
    [0, 1].map(|i| Snapshot {
        epoch: 1,
        count: Some(u8::from(i == target)),
        arrival: 1,
        mouse: i == 0,
        ..Snapshot::default()
    })
}
#[test]
fn connection_without_any_typing_creates_request_at_startup_and_once_per_reconnect() {
    let mut c = pair();
    let mut s = snapshots(1);
    // A stable presence field will be populated by the native observer, not typing.
    for item in &mut s {
        item.presence_age_ms = Some(0);
    }
    for time in [0, 10, 20] {
        c[0].step(time, &s, &Control::default());
        c[1].step(time, &s, &Control::default());
    }
    let request = c[1].control();
    assert!(
        request.request.is_some(),
        "connected keyboard must request the mouse without typing"
    );
    let actions = c[0].step(30, &s, &request);
    let [Action::Switch(r)] = &actions[..] else {
        panic!("{actions:?}")
    };
    let id = r.id.clone();
    c[0].attempt(&id, Outcome::Refused);
    let attempt = c[0].control();
    c[1].step(40, &s, &attempt);
    c[0].step(40, &s, &request);
    for time in [50, 60, 70, 80] {
        let peer = c[1].control();
        assert!(
            !c[0]
                .step(time, &s, &peer)
                .iter()
                .any(|a| matches!(a, Action::Switch(_)))
        );
        let peer = c[0].control();
        c[1].step(time, &s, &peer);
        assert!(
            c[1].control().request.is_none(),
            "failed connection must not auto-retry"
        );
    }
    s[1].count = Some(0);
    c[1].step(90, &s, &Control::default());
    s[1].count = Some(1);
    s[1].arrival += 1;
    c[1].step(100, &s, &Control::default());
    assert!(
        c[1].control().request.is_some(),
        "a real reconnect can request again"
    );
}

#[test]
fn no_keyboard_ambiguous_or_stale_connection_never_requests() {
    for counts in [
        [Some(0), Some(0)],
        [Some(1), Some(1)],
        [Some(0), None],
        [Some(0), Some(2)],
    ] {
        let mut c = pair();
        let mut s = snapshots(1);
        for i in 0..2 {
            s[i].count = counts[i];
            s[i].presence_age_ms = Some(0);
        }
        for time in 0..4 {
            c[1].step(time, &s, &Control::default());
        }
        assert!(c[1].control().request.is_none());
    }
    for age in [None, Some(2001)] {
        let mut c = pair();
        let mut s = snapshots(1);
        s[1].presence_age_ms = age;
        s[1].activity = 99;
        s[1].activity_age_ms = Some(0); // typing cannot substitute for settled presence
        for time in 0..4 {
            c[1].step(time, &s, &Control::default());
        }
        assert!(c[1].control().request.is_none());
    }
}

#[test]
fn no_retry_on_unchanged_connection_after_timeout_or_uncertain_write() {
    for outcome in [Outcome::Written, Outcome::Unknown, Outcome::DryRun] {
        let mut c = pair();
        let mut s = snapshots(1);
        s[1].presence_age_ms = Some(0);
        for time in 0..3 {
            for core in &mut c {
                core.step(time, &s, &Control::default());
            }
        }
        let request = c[1].control();
        let actions = c[0].step(10, &s, &request);
        let [Action::Switch(r)] = &actions[..] else {
            panic!("{actions:?}")
        };
        c[0].attempt(&r.id, outcome);
        let attempt = c[0].control();
        c[1].step(11, &s, &attempt);
        for time in [20_000, 20_100, 20_200, 20_300] {
            let request = c[1].control();
            assert!(
                !c[0]
                    .step(time, &s, &request)
                    .iter()
                    .any(|a| matches!(a, Action::Switch(_)))
            );
            let attempt = c[0].control();
            c[1].step(time, &s, &attempt);
        }
        assert!(c[1].control().request.is_none());
        // Health epoch change alone is not a new connection and must not retry.
        s[1].epoch += 1;
        for time in 30_000..30_004 {
            c[1].step(time, &s, &Control::default());
        }
        assert!(c[1].control().request.is_none());
    }
}
