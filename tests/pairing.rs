//! Hardware-free pairing helper regressions. No test opens a network listener.
#![cfg(unix)]
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
const PAIR: &str = "0123456789abcdef0123456789abcdef";
const LOCAL_SERVICE: &str = "11111111111111111111111111111111";
const PEER_SERVICE: &str = "22222222222222222222222222222222";
const KEY: [u8; 32] = [37; 32];
const FAILURE: &str =
    "Pairing operation failed or was cancelled. Previous configuration is unchanged.";

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let base = fs::canonicalize(std::env::temp_dir()).unwrap();
        let path = base.join(format!(
            "sloppymouse-pairing-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }
    fn store(&self) -> PathBuf {
        self.0.join("pairs")
    }
    fn profile(&self) -> PathBuf {
        self.store().join(PAIR)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn private(path: &Path, data: &[u8]) {
    fs::write(path, data).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}
fn binding() -> Value {
    json!({"version":1,"group":"desk","local_host":"first",
        "keyboard":{"logical_id":"keyboard","selector":{"vendor_id":13364,"product_id":3089,"transport":"bluetooth","usage_page":1,"usage":6,"serial":"fixture-keyboard"}},
        "mouse":{"logical_id":"mouse","selector":{"vendor_id":1133,"product_id":45108,"transport":"bluetooth","usage_page":1,"usage":2,"serial":"fixture-mouse"},"device_index":255,"report_id":17,"expected_unit_id":"12345678"},
        "destinations":{}})
}
fn metadata(host: &str, channel: u8, service: &str, port: u16) -> Value {
    json!({"version":1,"host":host,"group":"desk","keyboard":"keyboard","mouse":"mouse","unit":"12345678","channel":channel,"port":port,"service":service})
}
fn fixture(temp: &Temp) {
    fs::DirBuilder::new()
        .mode(0o700)
        .create(temp.store())
        .unwrap();
    fs::DirBuilder::new()
        .mode(0o700)
        .create(temp.profile())
        .unwrap();
    private(&temp.profile().join("pair.key"), &KEY);
    private(
        &temp.profile().join("binding.json"),
        &serde_json::to_vec(&binding()).unwrap(),
    );
    let record = json!({"version":1,"pair_id":PAIR,
        "local":metadata("first",1,LOCAL_SERVICE,24873),
        "peer":metadata("second",2,PEER_SERVICE,24874)});
    private(
        &temp.profile().join("pair.json"),
        &serde_json::to_vec(&record).unwrap(),
    );
    let config = json!({"version":1,"binding":temp.profile().join("binding.json"),"key":temp.profile().join("pair.key"),
        "peer_host":"second","local_channel":1,"peer_channel":2,"listen":"0.0.0.0:24873","peer":"192.0.2.10:24874"});
    private(
        &temp.profile().join("agent.json"),
        &serde_json::to_vec(&config).unwrap(),
    );
}
fn invoke_raw(store: &Path, input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_sloppymouse"))
        .arg("pair-ui")
        .arg("--store")
        .arg(store)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}
fn invoke(temp: &Temp, request: Value) -> Output {
    let mut bytes = serde_json::to_vec(&request).unwrap();
    bytes.push(b'\n');
    invoke_raw(&temp.store(), &bytes)
}
fn request(temp: &Temp, action: &str) -> Value {
    json!({"version":1,"action":action,"profile":temp.profile()})
}
fn rejected(out: &Output) {
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        json!({"state":"failed","message":FAILURE})
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        format!("error: {FAILURE}\n")
    );
    assert!(!String::from_utf8_lossy(&out.stdout).contains("fixture-mouse"));
}
fn snapshot(profile: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files = fs::read_dir(profile)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (
                entry.file_name().to_str().unwrap().to_owned(),
                fs::read(entry.path()).unwrap(),
            )
        })
        .collect::<Vec<_>>();
    files.sort();
    files
}

#[test]
fn persistent_profile_load_survives_separate_helpers_and_exposes_no_secret() {
    let temp = Temp::new();
    fixture(&temp);
    let before = snapshot(&temp.profile());
    for _ in 0..2 {
        let out = invoke(&temp, request(&temp, "load"));
        assert_eq!(out.status.code(), Some(0));
        assert!(out.stderr.is_empty());
        assert_eq!(
            serde_json::from_slice::<Value>(&out.stdout).unwrap(),
            json!({"state":"profile",
            "profile":temp.profile(),"config":temp.profile().join("agent.json"),
            "local_service":LOCAL_SERVICE,"peer_service":PEER_SERVICE,
            "local_port":24873,"peer_port":24874,"peer_host":"second"})
        );
        assert!(!String::from_utf8_lossy(&out.stdout).contains("37,37"));
        assert_eq!(snapshot(&temp.profile()), before);
    }
}
#[test]
fn prepare_only_updates_runtime_endpoint_and_rejects_a_changed_port() {
    let temp = Temp::new();
    fixture(&temp);
    let before = snapshot(&temp.profile());
    let mut command = request(&temp, "prepare");
    command["endpoint"] = json!("192.0.2.20:9999");
    rejected(&invoke(&temp, command.clone()));
    assert_eq!(snapshot(&temp.profile()), before);
    command["endpoint"] = json!("192.0.2.20:24874");
    let out = invoke(&temp, command);
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stderr.is_empty());
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        json!({"state":"prepared","config":temp.profile().join("agent.json")})
    );
    let after = snapshot(&temp.profile());
    for (name, bytes) in before {
        if name != "agent.json" {
            assert_eq!(fs::read(temp.profile().join(name)).unwrap(), bytes);
        }
    }
    assert_eq!(after.len(), 4);
    let config: Value =
        serde_json::from_slice(&fs::read(temp.profile().join("agent.json")).unwrap()).unwrap();
    assert_eq!(config["peer"], "192.0.2.20:24874");
    assert_eq!(
        fs::metadata(temp.profile().join("agent.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(invoke(&temp, request(&temp, "load")).status.code(), Some(0));
}
#[test]
fn explicit_forget_removes_only_validated_profile_and_preserves_other_files() {
    let temp = Temp::new();
    fixture(&temp);
    let unrelated = temp.store().join("do-not-remove");
    private(&unrelated, b"old independent configuration");
    let out = invoke(&temp, request(&temp, "forget"));
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stderr.is_empty());
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        json!({"state":"forgotten"})
    );
    assert!(!temp.profile().exists());
    assert_eq!(
        fs::read(&unrelated).unwrap(),
        b"old independent configuration"
    );
    rejected(&invoke(&temp, request(&temp, "load")));
    assert!(temp.store().exists());
}
#[test]
fn malformed_unsupported_or_unknown_commands_leave_existing_trust_unchanged() {
    let temp = Temp::new();
    fixture(&temp);
    let before = snapshot(&temp.profile());
    for input in [
        b"{\n".to_vec(),
        b"{\"version\":2,\"action\":\"forget\",\"profile\":\"/invalid\"}\n".to_vec(),
        b"{\"version\":1,\"action\":\"load\",\"profile\":\"/invalid\",\"secret\":\"do-not-print\"}\n".to_vec(),
        b"{\"version\":1,\"action\":\"join\",\"binding\":\"/invalid\",\"channel\":1,\"port\":24873,\"endpoint\":\"192.0.2.1:1\",\"session\":\"invalid\",\"code\":\"12345678\"}\n".to_vec(),
        b"{\"version\":1,\"action\":\"load\",\"profile\":\"/invalid\"}".to_vec(),
        vec![b'x';8193],
    ] {
        rejected(&invoke_raw(&temp.store(),&input));
        assert_eq!(snapshot(&temp.profile()),before);
    }
}
#[test]
fn untrusted_binding_or_bad_code_cannot_create_a_listener_or_storage() {
    let temp = Temp::new();
    let mut offer = json!({"version":1,"action":"offer","binding":temp.0.join("missing.json"),"channel":1,"port":24873});
    rejected(&invoke(&temp, offer.clone()));
    assert!(!temp.store().exists());
    offer["action"] = json!("join");
    offer["endpoint"] = json!("192.0.2.1:24873");
    offer["session"] = json!(PAIR);
    offer["code"] = json!("1234abcd");
    rejected(&invoke(&temp, offer));
    assert!(!temp.store().exists());
}
#[test]
fn traversal_outside_root_and_profile_symlinks_cannot_forget_data() {
    let temp = Temp::new();
    fixture(&temp);
    let before = snapshot(&temp.profile());
    for profile in [
        temp.0.clone(),
        temp.store(),
        temp.store().join("..").join("pairs").join(PAIR),
        temp.store().join("nested").join(PAIR),
    ] {
        let command = json!({"version":1,"action":"forget","profile":profile});
        rejected(&invoke(&temp, command));
        assert_eq!(snapshot(&temp.profile()), before);
    }
    let alias = temp.store().join("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    symlink(temp.profile(), &alias).unwrap();
    rejected(&invoke(
        &temp,
        json!({"version":1,"action":"forget","profile":alias}),
    ));
    assert_eq!(snapshot(&temp.profile()), before);
}
#[test]
fn key_symlinks_hardlinks_and_nonprivate_files_are_rejected_without_deletion() {
    let temp = Temp::new();
    fixture(&temp);
    let key = temp.profile().join("pair.key");
    let original = fs::read(&key).unwrap();
    fs::set_permissions(&key, fs::Permissions::from_mode(0o644)).unwrap();
    rejected(&invoke(&temp, request(&temp, "load")));
    rejected(&invoke(&temp, request(&temp, "forget")));
    assert_eq!(fs::read(&key).unwrap(), original);
    fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();
    fs::hard_link(&key, temp.0.join("hardlink")).unwrap();
    rejected(&invoke(&temp, request(&temp, "load")));
    fs::remove_file(temp.0.join("hardlink")).unwrap();
    fs::rename(&key, temp.0.join("outside-key")).unwrap();
    symlink(temp.0.join("outside-key"), &key).unwrap();
    rejected(&invoke(&temp, request(&temp, "load")));
    rejected(&invoke(&temp, request(&temp, "forget")));
    assert_eq!(fs::read(temp.0.join("outside-key")).unwrap(), original);
}
#[test]
fn mismatched_metadata_and_configuration_never_prepare_or_forget() {
    let temp = Temp::new();
    fixture(&temp);
    let record_path = temp.profile().join("pair.json");
    let mut record: Value = serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
    record["peer"]["unit"] = json!("87654321");
    private(&record_path, &serde_json::to_vec(&record).unwrap());
    let before = snapshot(&temp.profile());
    rejected(&invoke(&temp, request(&temp, "load")));
    rejected(&invoke(&temp, request(&temp, "forget")));
    let mut command = request(&temp, "prepare");
    command["endpoint"] = json!("192.0.2.20:24874");
    rejected(&invoke(&temp, command));
    assert_eq!(snapshot(&temp.profile()), before);
}
#[test]
fn store_and_profile_permissions_and_symlinked_ancestors_are_checked() {
    let temp = Temp::new();
    fixture(&temp);
    fs::set_permissions(temp.store(), fs::Permissions::from_mode(0o755)).unwrap();
    rejected(&invoke(&temp, request(&temp, "load")));
    fs::set_permissions(temp.store(), fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(temp.profile(), fs::Permissions::from_mode(0o755)).unwrap();
    rejected(&invoke(&temp, request(&temp, "load")));
    fs::set_permissions(temp.profile(), fs::Permissions::from_mode(0o700)).unwrap();
    let alias = temp.0.join("alias");
    symlink(temp.store(), &alias).unwrap();
    let input =
        serde_json::to_string(&json!({"version":1,"action":"load","profile":alias.join(PAIR)}))
            .unwrap()
            + "\n";
    rejected(&invoke_raw(&alias, input.as_bytes()));
    assert!(temp.profile().exists());
}
#[test]
fn cli_help_describes_the_additive_bounded_pairing_command() {
    let out = Command::new(env!("CARGO_BIN_EXE_sloppymouse"))
        .args(["pair-ui", "--help"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(out.stderr.is_empty());
    let help = String::from_utf8_lossy(&out.stdout);
    assert!(help.contains("--store"));
    assert!(help.contains("NDJSON"));
    assert!(help.contains("never switches hardware"));
}
