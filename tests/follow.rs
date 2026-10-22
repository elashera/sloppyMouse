use sloppymouse::follow::{Action, Control, Core, Outcome, Snapshot};
fn snap(keys: u8, mouse: bool) -> Snapshot {
    Snapshot {
        epoch: 1,
        count: Some(keys),
        arrival: 0,
        activity: 0,
        activity_age_ms: None,
        mouse,
    }
}
fn core(local: usize) -> Core {
    Core::new(
        "desk".into(),
        ["a".into(), "b".into()],
        local,
        format!("session{local}"),
    )
}
fn armed(local: usize) -> (Core, [Snapshot; 2]) {
    let mut c = core(local);
    let mut s = [snap(1, true), snap(0, false)];
    c.step(0, &s, &Control::default());
    s[0].activity = 1;
    s[0].activity_age_ms = Some(0);
    assert!(
        c.step(10, &s, &Control::default())
            .iter()
            .any(|a| matches!(a, Action::Baseline(0)))
    );
    (c, s)
}
#[test]
fn startup_reconnection_and_disappearance_never_switch() {
    let (mut c, mut s) = armed(0);
    s[0].count = Some(0);
    assert!(c.step(20, &s, &Control::default()).is_empty());
    s[1].count = Some(1);
    s[1].arrival = 1;
    assert!(c.step(30, &s, &Control::default()).is_empty());
    s[1].epoch = 2;
    s[1].activity = 1;
    s[1].activity_age_ms = Some(0);
    assert!(
        !c.step(40, &s, &Control::default())
            .iter()
            .any(|a| matches!(a, Action::Switch(_)))
    );
    assert_eq!(c.owner(), None);
}
#[test]
fn one_request_one_write_and_independent_arrival_in_both_directions() {
    let (mut a, mut s) = armed(0);
    let (mut b, _) = armed(1);
    s[0].count = Some(0);
    s[1].count = Some(1);
    s[1].arrival = 1;
    s[1].activity = 1;
    s[1].activity_age_ms = Some(0);
    b.step(30, &s, &Control::default());
    let request = b.control();
    let actions = a.step(40, &s, &request);
    let id = match &actions[..] {
        [Action::Switch(r)] => r.id.clone(),
        other => panic!("{other:?}"),
    };
    assert!(a.step(41, &s, &request).is_empty());
    a.attempt(&id, Outcome::Written);
    b.step(50, &s, &a.control());
    assert_eq!(b.owner(), Some(0)); // a write is not arrival
    s[0].mouse = false;
    s[1].mouse = true;
    assert!(
        b.step(60, &s, &a.control())
            .iter()
            .any(|x| matches!(x, Action::Arrived { .. }))
    );
    a.step(70, &s, &b.control());
    assert_eq!(a.owner(), Some(1));
    assert_eq!(b.owner(), Some(1));
    s[1].count = Some(0);
    s[0].count = Some(1);
    s[0].arrival = 1;
    s[0].activity = 2;
    a.step(80, &s, &b.control());
    assert!(
        b.step(90, &s, &a.control())
            .iter()
            .any(|x| matches!(x, Action::Switch(_)))
    );
}
#[test]
fn stale_activity_wrong_destination_duplicates_and_timeout_fail_closed() {
    let (mut a, mut s) = armed(0);
    let (mut b, _) = armed(1);
    s[0].count = Some(0);
    s[1].count = Some(1);
    s[1].arrival = 1;
    s[1].activity = 1;
    s[1].activity_age_ms = Some(5000);
    b.step(30, &s, &Control::default());
    assert!(b.control().request.is_none());
    s[1].activity_age_ms = Some(0);
    b.step(40, &s, &Control::default());
    let mut bad = b.control();
    bad.request.as_mut().unwrap().destination = "outsider".into();
    assert!(a.step(50, &s, &bad).is_empty());
    assert!(
        a.step(60, &s, &b.control())
            .iter()
            .any(|x| matches!(x, Action::Switch(_)))
    );
    a.step(20000, &s, &b.control());
    assert_eq!(a.owner(), None);
    assert!(
        !a.step(20001, &s, &b.control())
            .iter()
            .any(|x| matches!(x, Action::Switch(_)))
    );
}
#[test]
fn duplicate_identity_and_rapid_reversal_cancel_pending() {
    let (mut c, mut s) = armed(1);
    s[0].count = Some(0);
    s[1].count = Some(1);
    s[1].arrival = 1;
    s[1].activity = 1;
    s[1].activity_age_ms = Some(0);
    c.step(30, &s, &Control::default());
    assert!(c.control().request.is_some());
    s[1].count = Some(0);
    s[0].count = Some(1);
    c.step(40, &s, &Control::default());
    assert_eq!(c.owner(), None);
    s[0].count = Some(2);
    c.step(50, &s, &Control::default());
    assert_eq!(c.owner(), None);
}
#[test]
fn unexpected_manual_mouse_move_clears_stale_ownership_without_switch() {
    let (mut c, mut s) = armed(0);
    s[0].mouse = false;
    s[1].mouse = true;
    assert!(
        !c.step(20, &s, &Control::default())
            .iter()
            .any(|a| matches!(a, Action::Switch(_)))
    );
    assert_eq!(c.owner(), None);
}
