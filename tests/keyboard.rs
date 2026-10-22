use sloppymouse::keyboard::{Event, Gate};
#[test]
fn initial_presence_and_reconnections_are_not_activation() {
    let mut g = Gate::default();
    assert_eq!(g.presence(0, true), Some("baseline_present"));
    assert_eq!(g.presence(3000, true), None);
    assert_eq!(g.presence(4000, false), Some("disappeared"));
    assert_eq!(g.presence(5000, true), Some("appeared"));
    assert!(!g.activity(5001));
    assert!(g.activity(7001));
}
#[test]
fn startup_absence_wake_and_repeats_are_suppressed() {
    let mut g = Gate::default();
    assert!(!g.activity(0));
    g.presence(0, true);
    assert!(!g.activity(100));
    assert!(g.activity(2000));
    assert!(!g.activity(2100));
    g.discontinuity(3000);
    assert!(!g.activity(3001));
    assert!(g.activity(5001));
    g.presence(6000, false);
    assert!(!g.activity(9000));
}
#[test]
fn event_schema_has_no_key_content_and_cannot_authorize_switching() {
    let e = Event {
        event: "activity",
        logical_device: "keyboard",
        source: "native",
        reliability: "device_input_not_profile_intent",
        elapsed_ms: 10000,
        automatic_switch_eligible: false,
    };
    let value = serde_json::to_value(e).unwrap();
    let keys = value.as_object().unwrap();
    assert_eq!(keys.len(), 6);
    assert!(!value["automatic_switch_eligible"].as_bool().unwrap());
    for field in ["key", "keycode", "scan_code", "text", "character", "report"] {
        assert!(!keys.contains_key(field));
    }
}
