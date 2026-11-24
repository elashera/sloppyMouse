use sloppymouse::keyboard::FollowGuard;
use std::time::Duration;

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

#[test]
fn baseline_and_arrival_require_quarantine_and_one_matching_device() {
    let mut guard = FollowGuard::new(ms(100), ms(100));
    assert!(!guard.activity(ms(2200), ms(2200)));
    assert!(guard.presence(1, ms(200), ms(200)));
    assert!(!guard.activity(ms(2199), ms(2199)));
    assert!(guard.activity(ms(2200), ms(2200)));
    assert!(!guard.activity(ms(2300), ms(2300)));
    assert!(guard.presence(2, ms(2400), ms(2400)));
    assert_eq!(guard.count(), 2);
    assert!(!guard.activity(ms(5000), ms(5000)));
    assert!(guard.presence(0, ms(5100), ms(5100)));
    assert_eq!(guard.count(), 0);
    assert!(!guard.activity(ms(8000), ms(8000)));
    assert!(guard.presence(1, ms(8100), ms(8100)));
    assert!(!guard.activity(ms(10099), ms(10099)));
    assert!(guard.activity(ms(10100), ms(10100)));
}

#[test]
fn queued_zero_future_stale_and_pre_epoch_values_never_activate() {
    let mut guard = FollowGuard::new(ms(100), ms(100));
    guard.presence(1, ms(200), ms(200));
    assert!(!guard.activity(Duration::ZERO, ms(2200)));
    assert!(!guard.activity(ms(2201), ms(2200)));
    assert!(!guard.activity(ms(2100), ms(2400)));
    assert!(!guard.activity(ms(199), ms(2400)));
    // A queued event from quarantine is not fresh intent after quarantine ends.
    assert!(!guard.activity(ms(2199), ms(2201)));
    assert!(guard.activity(ms(2400), ms(2400)));
}

#[test]
fn wake_and_runloop_stalls_invalidate_before_any_queued_activity() {
    let mut guard = FollowGuard::new(ms(100), ms(100));
    guard.presence(1, ms(100), ms(100));
    assert!(!guard.sample(ms(1000), ms(1000)));
    assert!(!guard.sample(ms(2000), ms(2000)));
    assert!(guard.activity(ms(2100), ms(2100)));
    let old_epoch = guard.epoch();
    // Continuous time includes sleep even when absolute time barely advanced.
    assert!(guard.sample(ms(2200), ms(7200)));
    assert!(guard.epoch() > old_epoch);
    assert!(!guard.activity(ms(2100), ms(2200)));
    assert!(!guard.activity(ms(4199), ms(4199)));
    assert!(!guard.sample(ms(3200), ms(8200)));
    assert!(!guard.sample(ms(4200), ms(9200)));
    assert!(guard.activity(ms(4200), ms(4200)));
    let old_epoch = guard.epoch();
    assert!(guard.sample(ms(7000), ms(12000)));
    assert!(guard.epoch() > old_epoch);
    assert!(!guard.activity(ms(7000), ms(7000)));
}

#[test]
fn clock_regression_and_discontinuity_restart_quarantine() {
    let mut guard = FollowGuard::new(ms(1000), ms(1000));
    guard.presence(1, ms(1000), ms(1000));
    let old_epoch = guard.epoch();
    assert!(guard.sample(ms(999), ms(1001)));
    assert!(guard.epoch() > old_epoch);
    assert!(!guard.activity(ms(2998), ms(2998)));
    assert!(guard.activity(ms(2999), ms(2999)));
}

#[test]
fn even_short_sleep_clock_divergence_restarts_the_epoch() {
    let mut guard = FollowGuard::new(ms(1000), ms(1000));
    guard.presence(1, ms(1000), ms(1000));
    let old_epoch = guard.epoch();
    assert!(guard.sample(ms(1100), ms(1110)));
    assert!(guard.epoch() > old_epoch);
    assert!(!guard.activity(ms(3099), ms(3101)));
    assert!(guard.activity(ms(3101), ms(3101)));
}

#[test]
fn clean_departure_and_arrival_preserve_health_epoch_but_reset_quarantine() {
    let mut guard = FollowGuard::new(ms(100), ms(100));
    let healthy_epoch = guard.epoch();
    assert!(guard.presence(1, ms(200), ms(200)));
    assert_eq!(guard.epoch(), healthy_epoch);
    assert!(!guard.sample(ms(1200), ms(1200)));
    assert!(!guard.sample(ms(2200), ms(2200)));
    assert!(guard.activity(ms(2200), ms(2200)));
    assert!(guard.presence(0, ms(2300), ms(2300)));
    assert_eq!(guard.epoch(), healthy_epoch);
    assert!(guard.presence(1, ms(2400), ms(2400)));
    assert_eq!(guard.epoch(), healthy_epoch);
    assert!(!guard.sample(ms(3400), ms(3400)));
    assert!(!guard.sample(ms(4400), ms(4400)));
    assert!(!guard.activity(ms(4399), ms(4400)));
    assert!(guard.activity(ms(4400), ms(4400)));

    assert!(guard.presence(2, ms(4500), ms(4500)));
    let ambiguous_epoch = guard.epoch();
    assert!(ambiguous_epoch > healthy_epoch);
    assert!(guard.presence(1, ms(4600), ms(4600)));
    let recovered_epoch = guard.epoch();
    assert!(recovered_epoch > ambiguous_epoch);
    assert!(guard.sample(ms(4700), ms(4800)));
    assert!(guard.epoch() > recovered_epoch);
}

#[test]
fn stable_connection_does_not_need_typing_but_requires_settling() {
    let mut guard = FollowGuard::new(ms(0), ms(0));
    guard.presence(1, ms(100), ms(100));
    assert!(!guard.stable_presence(ms(599)));
    assert!(guard.stable_presence(ms(600)));
    guard.sample(ms(1100), ms(1100));
    guard.sample(ms(2100), ms(2100));
    assert!(guard.stable_presence(ms(2100)));
    guard.presence(0, ms(2200), ms(2200));
    assert!(!guard.stable_presence(ms(2200)));
    guard.presence(1, ms(2300), ms(2300));
    assert!(!guard.stable_presence(ms(2300)));
    guard.sample(ms(3300), ms(3300));
    guard.sample(ms(4300), ms(4300));
    assert!(guard.stable_presence(ms(4300)));
    guard.sample(ms(4400), ms(4500));
    assert!(!guard.stable_presence(ms(4400)), "wake restarts settling");
    guard.presence(2, ms(4500), ms(4600));
    assert!(!guard.stable_presence(ms(9000)));
}

#[test]
fn topology_change_invalidates_same_count_and_preserves_settling() {
    let mut guard = FollowGuard::new(ms(0), ms(0));
    guard.presence(1, ms(0), ms(0));
    guard.sample(ms(1000), ms(1000));
    guard.sample(ms(2000), ms(2000));
    assert!(guard.stable_presence(ms(2000)));
    let old_epoch = guard.epoch();
    guard.topology_changed(ms(2100));
    assert_eq!(guard.count(), 1);
    assert!(guard.epoch() > old_epoch);
    assert!(!guard.stable_presence(ms(2599)));
    assert!(guard.stable_presence(ms(2600)));
    assert!(!guard.activity(ms(2000), ms(2100)));
    guard.sample(ms(3000), ms(3000));
    guard.sample(ms(4100), ms(4100));
    assert!(guard.stable_presence(ms(4100)));
    // Absence still never creates positive settled presence.
    guard.presence(0, ms(4200), ms(4200));
    assert!(!guard.stable_presence(ms(7000)));
}

#[test]
fn quick_return_cancels_short_visit_and_requires_a_new_full_settle() {
    let mut guard = FollowGuard::new(ms(0), ms(0));
    guard.presence(1, ms(100), ms(100));
    guard.presence(0, ms(550), ms(550));
    assert!(!guard.stable_presence(ms(600)));
    guard.presence(1, ms(650), ms(650));
    assert!(!guard.stable_presence(ms(1149)));
    assert!(guard.stable_presence(ms(1150)));
}

#[test]
fn ordinary_topology_updates_cannot_shorten_wake_or_ambiguity_quarantine() {
    let mut guard = FollowGuard::new(ms(0), ms(0));
    guard.presence(1, ms(0), ms(0));
    assert!(guard.sample(ms(100), ms(500)));
    guard.topology_changed(ms(200));
    assert!(!guard.stable_presence(ms(2099)));
    assert!(guard.stable_presence(ms(2100)));
    guard.presence(2, ms(2100), ms(2500));
    guard.presence(1, ms(2200), ms(2600));
    guard.topology_changed(ms(2300));
    assert!(!guard.stable_presence(ms(4199)));
    assert!(guard.stable_presence(ms(4200)));
}
