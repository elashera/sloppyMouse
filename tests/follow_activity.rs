use sloppymouse::follow::{Action, Control, Core, Snapshot};
fn sample(count: u8, mouse: bool) -> Snapshot {
    Snapshot {
        epoch: 1,
        count: Some(count),
        mouse,
        presence_age_ms: Some(0),
        ..Snapshot::default()
    }
}
#[test]
fn typing_after_request_before_next_exchange_preserves_follow_request() {
    let mut a = Core::new(
        "desk".into(),
        ["a".into(), "b".into()],
        0,
        "asession".into(),
    );
    let mut b = Core::new(
        "desk".into(),
        ["a".into(), "b".into()],
        1,
        "bsession".into(),
    );
    let mut s = [sample(1, true), sample(0, false)];
    a.step(0, &s, &Control::default());
    b.step(0, &s, &Control::default());
    s[0].activity = 1;
    s[0].activity_age_ms = Some(0);
    a.step(10, &s, &Control::default());
    b.step(10, &s, &Control::default());
    s[0].count = Some(0);
    s[1].count = Some(1);
    s[1].arrival = 1;
    s[1].activity = 1;
    s[1].activity_age_ms = Some(1500);
    b.step(4500, &s, &Control::default());
    assert!(b.control().request.is_some());
    // New physical activity arrives after request creation, before outgoing Frame snapshot.
    // Both activities are accepted native signals; one-second throttling is respected.
    s[1].activity = 2;
    s[1].activity_age_ms = Some(0);
    let mut writes = 0;
    for time in [4700, 5000, 5500, 6000] {
        s[1].activity_age_ms = Some(time - 4600);
        writes += a
            .step(time, &s, &b.control())
            .iter()
            .filter(|x| matches!(x, Action::Switch(_)))
            .count();
        b.step(time, &s, &a.control());
    }
    assert_eq!(
        writes, 1,
        "a fresh request must survive continued destination typing in the same epoch/arrival"
    );
}
