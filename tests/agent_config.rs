use sloppymouse::agent_config::{AgentConfig, create_key, read_key};
#[test]
fn explicit_pair_config_rejects_ambiguous_hosts_channels_and_endpoints() {
    let mut c = AgentConfig {
        version: 1,
        binding: "binding.json".into(),
        key: "pair.key".into(),
        peer_host: "second".into(),
        local_channel: 1,
        peer_channel: 2,
        listen: "0.0.0.0:24873".parse().unwrap(),
        peer: "127.0.0.1:24874".parse().unwrap(),
    };
    assert!(c.validate("first").is_ok());
    c.peer_host = "first".into();
    assert!(c.validate("first").is_err());
    c.peer_host = "second".into();
    c.peer_channel = 1;
    assert!(c.validate("first").is_err());
    c.peer_channel = 2;
    c.peer = "0.0.0.0:1".parse().unwrap();
    assert!(c.validate("first").is_err());
}
#[test]
fn pair_key_is_random_private_and_never_overwritten() {
    let dir = std::env::temp_dir().join(format!("sloppymouse-key-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let a = dir.join("a");
    let b = dir.join("b");
    create_key(&a).unwrap();
    create_key(&b).unwrap();
    let first = read_key(&a).unwrap();
    assert_ne!(first, read_key(&b).unwrap());
    assert!(create_key(&a).is_err());
    assert_eq!(first, read_key(&a).unwrap());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&a).unwrap().permissions().mode() & 0o777,
            0o600
        );
        std::fs::set_permissions(&a, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(read_key(&a).is_err());
        std::os::unix::fs::symlink(&b, dir.join("link")).unwrap();
        assert!(read_key(&dir.join("link")).is_err());
    }
    std::fs::remove_dir_all(dir).unwrap();
}
