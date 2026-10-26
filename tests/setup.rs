//! Hardware-free rejection tests. Never send a valid discovery or binding request to HID.
use std::{
    fs,
    io::Write,
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);

#[test]
fn setup_rejects_bad_requests_without_stderr_or_replacing_existing_files() {
    let root = fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!(
            "sloppymouse-setup-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    fs::create_dir(&root).unwrap();
    let sentinel = root.join("previous.json");
    fs::write(&sentinel, b"existing binding").unwrap();
    for request in [
        b"{\"version\":2,\"action\":\"discover\"}\n".as_slice(),
        b"{\"version\":1,\"action\":\"switch\"}\n",
        b"{\"version\":1,\"action\":\"bind\",\"keyboard_path\":\"\",\"mouse_path\":\"path\"}\n",
        &vec![b'x'; 8193],
    ] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_sloppymouse"))
            .args(["setup-ui", "--store"])
            .arg(&root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Retain the writer: this checks first-line handling without waiting for stdin EOF.
        let mut input = child.stdin.take().unwrap();
        input.write_all(request).unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(!result.status.success());
        assert!(result.stderr.is_empty());
        assert_eq!(result.stdout.iter().filter(|b| **b == b'\n').count(), 1);
        let response: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(response["state"], "failed");
        assert!(
            response["message"]
                .as_str()
                .unwrap()
                .contains("Previous configuration was not replaced")
        );
        assert_eq!(fs::read(&sentinel).unwrap(), b"existing binding");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    }
    fs::remove_file(sentinel).unwrap();
    fs::remove_dir(root).unwrap();
}
