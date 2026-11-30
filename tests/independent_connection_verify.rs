use sloppymouse::follow::{Action, Core, Outcome, Snapshot};
fn pair() -> [Core; 2] {
    [0, 1].map(|i| {
        Core::new(
            "desk".into(),
            ["a".into(), "b".into()],
            i,
            format!("session{i}"),
        )
    })
}
// The same probe compiles at baseline, which does not yet carry presence freshness.
fn snapshots(keyboard: usize, mouse: usize) -> [Snapshot; 2] {
    [0, 1].map(|i| {
        let s = Snapshot {
            epoch: 1,
            count: Some(u8::from(i == keyboard)),
            arrival: 1,
            mouse: i == mouse,
            ..Default::default()
        };
        let mut v = serde_json::to_value(s).unwrap();
        if v.get("presence_age_ms").is_some() {
            v["presence_age_ms"] = 0.into();
        }
        serde_json::from_value(v).unwrap()
    })
}
fn pump(c: &mut [Core; 2], s: &[Snapshot; 2], start: u64, steps: u64) -> Vec<(usize, Action)> {
    let mut actions = Vec::new();
    for t in start..start + steps {
        // Both sides send their previous frame; neither sees same-tick future output.
        let sent = [c[0].control(), c[1].control()];
        for i in 0..2 {
            for a in c[i].step(t * 100, s, &sent[1 - i]) {
                actions.push((i, a));
            }
        }
    }
    actions
}
#[test]
fn independently_converges_startup_split_then_reverse_with_zero_typing() {
    for source in 0..2 {
        let mut c = pair();
        let mut s = snapshots(1 - source, source);
        let a = pump(&mut c, &s, 0, 8);
        let switches: Vec<_> = a
            .iter()
            .filter_map(|(i, a)| {
                if let Action::Switch(r) = a {
                    Some((*i, r.id.clone()))
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            switches.len(),
            1,
            "startup split must cause one switch: {a:?}"
        );
        assert_eq!(switches[0].0, source);
        c[source].attempt(&switches[0].1, Outcome::Unknown);
        pump(&mut c, &s, 8, 2);
        assert_eq!(c[0].owner(), Some(source), "uncertain write is not arrival");
        assert_eq!(c[1].owner(), Some(source));
        s[source].mouse = false;
        s[1 - source].mouse = true;
        let a = pump(&mut c, &s, 10, 5);
        assert_eq!(
            a.iter()
                .filter(|(_, a)| matches!(a, Action::Arrived { .. }))
                .count(),
            2,
            "both cores must confirm arrival: {a:?}"
        );
        assert_eq!(c[0].owner(), Some(1 - source));
        assert_eq!(c[1].owner(), Some(1 - source));
        s[1 - source].count = Some(0);
        s[source].count = Some(1);
        s[source].arrival += 1;
        let a = pump(&mut c, &s, 15, 8);
        let switches: Vec<_> = a
            .iter()
            .filter_map(|(i, a)| {
                if let Action::Switch(r) = a {
                    Some((*i, r.id.clone()))
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(switches.len(), 1, "reverse must cause one switch: {a:?}");
        assert_eq!(switches[0].0, 1 - source);
        c[1 - source].attempt(&switches[0].1, Outcome::Written);
        pump(&mut c, &s, 23, 2);
        s[source].mouse = true;
        s[1 - source].mouse = false;
        pump(&mut c, &s, 25, 5);
        assert_eq!(c[0].owner(), Some(source));
        assert_eq!(c[1].owner(), Some(source));
        assert!(
            s.iter()
                .all(|s| s.activity == 0 && s.activity_age_ms.is_none())
        );
    }
}
#[test]
fn reset_stale_pending_and_new_connection_never_duplicate_a_write() {
    let mut c = pair();
    let mut s = snapshots(1, 0);
    let a = pump(&mut c, &s, 0, 8);
    let id = a
        .iter()
        .find_map(|(_, a)| {
            if let Action::Switch(r) = a {
                Some(r.id.clone())
            } else {
                None
            }
        })
        .unwrap();
    c[0].attempt(&id, Outcome::Unknown);
    pump(&mut c, &s, 8, 2);
    // A permission/health epoch discontinuity is not another keyboard connection.
    s[1].epoch += 1;
    let a = pump(&mut c, &s, 10, 30);
    assert!(!a.iter().any(|(_, a)| matches!(a, Action::Switch(_))));
    assert!(c.iter().all(|c| c.control().request.is_none()));
    // A keyboard reconnect cannot resolve a possibly submitted mouse write.
    s[1].count = Some(0);
    pump(&mut c, &s, 40, 3);
    s[1].count = Some(1);
    s[1].arrival += 1;
    let a = pump(&mut c, &s, 43, 8);
    assert_eq!(
        a.iter()
            .filter(|(_, a)| matches!(a, Action::Switch(_)))
            .count(),
        0
    );
    assert!(c.iter().all(Core::recovering));
    s[0].mouse = false;
    s[1].mouse = true;
    let arrived = pump(&mut c, &s, 51, 4);
    assert_eq!(
        arrived
            .iter()
            .filter(|(_, a)| matches!(a, Action::Arrived { .. }))
            .count(),
        2
    );
}
