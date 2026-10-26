use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "sloppymouse-cli-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn config() -> serde_json::Value {
    serde_json::json!({
        "version":1,"group":"desk","local_host":"a",
        "keyboard":{"logical_id":"k","selector":{"vendor_id":13364,"product_id":3089,"transport":"bluetooth","usage_page":1,"usage":6,"serial":"test-unit"}},
        "mouse":{"logical_id":"m","selector":{"vendor_id":1133,"product_id":45108,"transport":"bluetooth","usage_page":1,"usage":2,"serial":"test-mouse"},"device_index":255,"report_id":17,"expected_unit_id":"12345678"},
        "destinations":{"b":{"keyboard_profile":2,"mouse_channel":3}}
    })
}
#[test]
fn unknown_destination_fails_without_mutating_configuration() {
    let dir = Temp::new();
    let path = dir.0.join("binding.json");
    let bytes = serde_json::to_vec_pretty(&config()).unwrap();
    fs::write(&path, &bytes).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_sloppymouse"))
        .args(["switch", "--config"])
        .arg(&path)
        .args(["--to", "not-authorized", "--execute"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not explicitly configured"));
    assert_eq!(fs::read(path).unwrap(), bytes);
}
#[test]
fn config_validation_and_cli_arguments_are_hardware_free() {
    let dir = Temp::new();
    let path = dir.0.join("binding.json");
    fs::write(&path, serde_json::to_vec(&config()).unwrap()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_sloppymouse"))
        .args(["check-config", "--config"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(out.status.success());
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(value["hardware_checked"], false);
    let bad = Command::new(env!("CARGO_BIN_EXE_sloppymouse"))
        .args(["observe", "--config"])
        .arg(&path)
        .args(["--seconds", "0"])
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(2));
    let help = Command::new(env!("CARGO_BIN_EXE_sloppymouse"))
        .args(["switch", "--help"])
        .output()
        .unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("--execute"));
}

#[test]
fn configuration_size_boundary_preserves_output_and_file_contents() {
    let dir = Temp::new();
    let path = dir.0.join("binding.json");
    for size in [65536, 65537] {
        let mut bytes = serde_json::to_vec(&config()).unwrap();
        bytes.resize(size, b' ');
        fs::write(&path, &bytes).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_sloppymouse"))
            .args(["check-config", "--config"])
            .arg(&path)
            .output()
            .unwrap();
        if size == 65536 {
            assert_eq!(out.status.code(), Some(0));
            assert!(out.stderr.is_empty());
            let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(value["hardware_checked"], false);
        } else {
            assert_eq!(out.status.code(), Some(1));
            assert!(out.stdout.is_empty());
            assert!(String::from_utf8_lossy(&out.stderr).contains("configuration exceeds 64 KiB"));
        }
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
}

#[test]
fn bind_never_overwrites_existing_local_data() {
    let dir = Temp::new();
    let path = dir.0.join("binding.json");
    fs::write(&path, b"existing private configuration").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_sloppymouse"))
        .args([
            "bind-bluetooth",
            "--keyboard-path",
            "missing",
            "--mouse-path",
            "missing",
            "--host",
            "mac-b",
            "--output",
        ])
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("already exists"));
    assert_eq!(fs::read(path).unwrap(), b"existing private configuration");
}
#[test]
fn mouse_only_commands_validate_channels_before_hardware_access() {
    let dir = Temp::new();
    let path = dir.0.join("binding.json");
    let mut c = config();
    c["destinations"]["a"] = serde_json::json!({"keyboard_profile":3,"mouse_channel":2});
    let bytes = serde_json::to_vec(&c).unwrap();
    fs::write(&path, &bytes).unwrap();
    let bad = Command::new(env!("CARGO_BIN_EXE_sloppymouse"))
        .args(["switch-channel", "--config"])
        .arg(&path)
        .args(["--from", "2", "--channel", "2", "--execute"])
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("distinct"));
    let mismatch = Command::new(env!("CARGO_BIN_EXE_sloppymouse"))
        .args(["watch-mouse", "--config"])
        .arg(&path)
        .args(["--channel", "1"])
        .output()
        .unwrap();
    assert_eq!(mismatch.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&mismatch.stderr).contains("conflicts"));
    assert_eq!(fs::read(path).unwrap(), bytes);
    let help = Command::new(env!("CARGO_BIN_EXE_sloppymouse"))
        .args(["switch-channel", "--help"])
        .output()
        .unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("--execute"));
}

#[test]
fn binding_file_creation_is_private_and_cannot_replace_existing_data() {
    let dir = Temp::new();
    let path = dir.0.join("new-binding.json");
    let c: sloppymouse::config::Config = serde_json::from_value(config()).unwrap();
    sloppymouse::bootstrap::save_new(&c, &path).unwrap();
    let bytes = fs::read(&path).unwrap();
    let decoded = sloppymouse::config::Config::load(&path).unwrap();
    assert_eq!(decoded.local_host, "a");
    assert!(sloppymouse::bootstrap::save_new(&c, &path).is_err());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
