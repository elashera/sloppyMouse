use std::process::Command;
fn cli(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_sloppymouse"))
        .args(args)
        .output()
        .unwrap()
}
#[test]
fn agent_help_explains_mode_and_default_no_switch() {
    let out = cli(&["agent", "--help"]);
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("follow-on-connection")
            && text.contains("no typing required")
            && text.contains("--execute")
            && text.contains("dry-run")
    );
}
#[test]
fn retry_interval_rejected_before_config_access() {
    let path = std::env::temp_dir().join(format!("sm-retry-{}", std::process::id()));
    std::fs::write(&path, b"sentinel").unwrap();
    for args in [
        vec!["--retry-minutes", "30"],
        vec!["--saved-pair-session", "--retry-minutes", "0"],
        vec!["--saved-pair-session", "--retry-minutes", "61"],
    ] {
        let mut command = vec!["agent", "--config", path.to_str().unwrap()];
        command.extend(args);
        let output = cli(&command);
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains("--retry-minutes"));
        assert!(output.stdout.is_empty());
        assert_eq!(std::fs::read(&path).unwrap(), b"sentinel");
    }
    std::fs::remove_file(path).unwrap();
}
#[test]
fn pair_key_command_never_prints_secret_or_overwrites() {
    let p = std::env::temp_dir().join(format!("sm-cli-key-{}", std::process::id()));
    let path = p.to_str().unwrap();
    let out = cli(&["pair-key", "--output", path]);
    assert!(out.status.success(), "{:?}", out);
    assert!(String::from_utf8_lossy(&out.stdout).contains("pair_key_created"));
    let first = std::fs::read(&p).unwrap();
    assert_eq!(first.len(), 32);
    let rejected = cli(&["pair-key", "--output", path]);
    assert_eq!(rejected.status.code(), Some(1));
    assert_eq!(std::fs::read(&p).unwrap(), first);
    std::fs::remove_file(p).unwrap();
}
#[test]
fn init_rejects_mapping_conflict_without_creating_output() {
    let dir = std::env::temp_dir().join(format!("sm-cli-init-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let binding = dir.join("binding.json");
    let key = dir.join("key");
    let output = dir.join("agent.json");
    let mut b: serde_json::Value =
        serde_json::from_str(include_str!("../examples/group.json")).unwrap();
    b["mouse"]["expected_unit_id"] = "12345678".into();
    let bytes = serde_json::to_vec(&b).unwrap();
    std::fs::write(&binding, &bytes).unwrap();
    sloppymouse::agent_config::create_key(&key).unwrap();
    let result = cli(&[
        "agent-init",
        "--binding",
        binding.to_str().unwrap(),
        "--key",
        key.to_str().unwrap(),
        "--peer-host",
        "windows",
        "--local-channel",
        "1",
        "--peer-channel",
        "2",
        "--listen",
        "0.0.0.0:24873",
        "--peer",
        "127.0.0.1:24874",
        "--output",
        output.to_str().unwrap(),
    ]);
    assert_eq!(result.status.code(), Some(1));
    assert!(!output.exists());
    assert_eq!(std::fs::read(binding).unwrap(), bytes);
    std::fs::remove_dir_all(dir).unwrap();
}
