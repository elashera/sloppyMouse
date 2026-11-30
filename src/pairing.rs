//! Explicit, one-shot local code pairing. This module never accesses HID devices.
mod network;
mod pake;
mod storage;
pub(crate) use storage::ManagedSession;

use crate::{agent_config, config::Config};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    io::{BufRead, Read, Write},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    path::{Component, Path, PathBuf},
    sync::Arc,
};

const INPUT_LIMIT: usize = 8192;
const FAILURE: &str =
    "Pairing operation failed or was cancelled. Previous configuration is unchanged.";
const UNCERTAIN: &str = "Pairing incomplete. Check both Macs. If the other Mac shows the new pairing, forget that new pair there before starting a new code. Previous configuration here was not replaced.";

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    Offer {
        version: u8,
        binding: PathBuf,
        channel: u8,
        port: u16,
    },
    Join {
        version: u8,
        binding: PathBuf,
        channel: u8,
        port: u16,
        endpoint: SocketAddrV4,
        session: String,
        code: String,
    },
    Load {
        version: u8,
        profile: PathBuf,
    },
    Prepare {
        version: u8,
        profile: PathBuf,
        endpoint: SocketAddrV4,
    },
    Forget {
        version: u8,
        profile: PathBuf,
    },
}

impl Command {
    fn version(&self) -> u8 {
        match self {
            Self::Offer { version, .. }
            | Self::Join { version, .. }
            | Self::Load { version, .. }
            | Self::Prepare { version, .. }
            | Self::Forget { version, .. } => *version,
        }
    }
}

/// The only public pairing entry point. Failures never expose underlying paths or secrets.
/// The GUI keeps stdin open while pairing; EOF or any extra input cancels the attempt.
pub fn run_ui(store: &Path) -> Result<()> {
    let result = run_ui_inner(store);
    if let Err(error) = result {
        let message = if error.downcast_ref::<Uncertain>().is_some() {
            UNCERTAIN
        } else {
            FAILURE
        };
        let _ = event(json!({"state":"failed", "message":message}));
        bail!("{message}");
    }
    Ok(())
}

#[derive(Debug)]
struct Uncertain;
impl std::fmt::Display for Uncertain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(UNCERTAIN)
    }
}
impl std::error::Error for Uncertain {}

fn run_ui_inner(store: &Path) -> Result<()> {
    let mut input = std::io::BufReader::new(std::io::stdin());
    let command = read_command(&mut input)?;
    ensure!(input.buffer().is_empty(), "only one command is allowed");
    ensure!(command.version() == 1, "unsupported pairing UI version");
    let store = storage::Store::new(store)?;
    match command {
        Command::Offer {
            binding,
            channel,
            port,
            ..
        } => {
            let local = Local::load(&binding, channel, port)?;
            let cancellation = watch_input(input)?;
            network::offer(&store, local, &cancellation)
        }
        Command::Join {
            binding,
            channel,
            port,
            endpoint,
            session,
            code,
            ..
        } => {
            ensure!(
                hex_id(&session) && valid_code(&code),
                "invalid offer credentials"
            );
            valid_endpoint(endpoint)?;
            let local = Local::load(&binding, channel, port)?;
            let cancellation = watch_input(input)?;
            network::join(&store, local, endpoint, &session, &code, &cancellation)
        }
        Command::Load { profile, .. } => {
            let loaded = store.load(&profile)?;
            event(loaded.event("profile"))
        }
        Command::Prepare {
            profile, endpoint, ..
        } => {
            store.prepare(&profile, endpoint)?;
            event(json!({"state":"prepared", "config":profile.join("agent.json")}))
        }
        Command::Forget { profile, .. } => {
            store.forget(&profile)?;
            event(json!({"state":"forgotten"}))
        }
    }
}

fn read_command(input: &mut impl BufRead) -> Result<Command> {
    let mut bytes = Vec::new();
    input
        .take((INPUT_LIMIT + 1) as u64)
        .read_until(b'\n', &mut bytes)?;
    ensure!(
        bytes.len() <= INPUT_LIMIT && bytes.last() == Some(&b'\n'),
        "invalid bounded NDJSON command"
    );
    Ok(serde_json::from_slice(&bytes)?)
}

fn watch_input(mut input: impl Read + Send + 'static) -> Result<Arc<network::Cancellation>> {
    let cancellation = network::cancellation()?;
    let watcher = Arc::clone(&cancellation);
    std::thread::spawn(move || {
        let mut extra = [0; 1];
        loop {
            match input.read(&mut extra) {
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                _ => {
                    watcher.cancel();
                    break;
                }
            }
        }
    });
    Ok(cancellation)
}

fn event(value: serde_json::Value) -> Result<()> {
    let bytes = serde_json::to_vec(&value)?;
    ensure!(bytes.len() <= INPUT_LIMIT, "pairing event too large");
    let mut output = std::io::stdout().lock();
    output.write_all(&bytes)?;
    output.write_all(b"\n")?;
    output.flush()?;
    Ok(())
}

fn absolute_path(path: &Path) -> Result<()> {
    ensure!(
        path.is_absolute() && path.to_str().is_some_and(|s| s.len() <= 2048),
        "invalid absolute path"
    );
    ensure!(
        path.components()
            .all(|c| matches!(c, Component::RootDir | Component::Normal(_))),
        "path must not contain traversal"
    );
    // Components normalizes interior `.`; reject it in the original spelling too.
    ensure!(
        !path
            .as_os_str()
            .to_string_lossy()
            .split('/')
            .any(|c| c == "." || c == ".."),
        "path must not contain traversal"
    );
    Ok(())
}
fn hex_id(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn valid_code(value: &str) -> bool {
    value.len() == 8 && value.bytes().all(|b| b.is_ascii_digit())
}
fn valid_endpoint(endpoint: SocketAddrV4) -> Result<()> {
    let ip = *endpoint.ip();
    ensure!(
        endpoint.port() != 0 && !ip.is_unspecified() && !ip.is_multicast() && !ip.is_broadcast(),
        "invalid IPv4 endpoint"
    );
    Ok(())
}

struct Local {
    binding: Config,
    metadata: Metadata,
}
impl Local {
    fn load(path: &Path, channel: u8, port: u16) -> Result<Self> {
        absolute_path(path)?;
        let binding = Config::load(path)?;
        ensure!(
            (1..=3).contains(&channel) && port != 0,
            "invalid local channel or port"
        );
        for id in [
            &binding.local_host,
            &binding.group,
            &binding.keyboard.logical_id,
            &binding.mouse.logical_id,
        ] {
            ensure!(agent_config::identifier(id), "invalid logical identity");
        }
        ensure!(
            binding.mouse.selector.transport == crate::inventory::Transport::Bluetooth,
            "Bluetooth binding required"
        );
        if let Some(destination) = binding.destinations.get(&binding.local_host) {
            ensure!(
                destination.mouse_channel == channel,
                "local binding channel mismatch"
            );
        }
        let metadata = Metadata {
            version: 1,
            host: binding.local_host.clone(),
            group: binding.group.clone(),
            keyboard: binding.keyboard.logical_id.clone(),
            mouse: binding.mouse.logical_id.clone(),
            unit: binding.mouse.expected_unit_id.to_ascii_lowercase(),
            channel,
            port,
            service: agent_config::random_id()?,
        };
        Ok(Self { binding, metadata })
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    version: u8,
    host: String,
    group: String,
    keyboard: String,
    mouse: String,
    unit: String,
    channel: u8,
    port: u16,
    service: String,
}
impl Metadata {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1 && self.port != 0 && (1..=3).contains(&self.channel),
            "invalid peer metadata"
        );
        for id in [&self.host, &self.group, &self.keyboard, &self.mouse] {
            ensure!(agent_config::identifier(id), "invalid peer identity");
        }
        ensure!(hex_id(&self.service), "invalid peer service");
        ensure!(
            self.unit.len() == 8
                && self.unit.bytes().all(|b| b.is_ascii_hexdigit())
                && self.unit != "00000000",
            "invalid peer unit"
        );
        Ok(())
    }
    fn validate_peer(&self, peer: &Self, expected_host: &str) -> Result<()> {
        self.validate()?;
        peer.validate()?;
        ensure!(
            peer.host == expected_host
                && self.host != peer.host
                && self.channel != peer.channel
                && self.service != peer.service,
            "peer identity mismatch"
        );
        ensure!(
            self.group == peer.group
                && self.keyboard == peer.keyboard
                && self.mouse == peer.mouse
                && self.unit.eq_ignore_ascii_case(&peer.unit),
            "peripheral metadata mismatch"
        );
        Ok(())
    }
}

fn agent_configuration(
    profile: &Path,
    local: &Metadata,
    peer: &Metadata,
    ip: Ipv4Addr,
) -> agent_config::AgentConfig {
    agent_config::AgentConfig {
        version: 1,
        binding: profile.join("binding.json"),
        key: profile.join("pair.key"),
        peer_host: peer.host.clone(),
        local_channel: local.channel,
        peer_channel: peer.channel,
        listen: SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, local.port)),
        peer: SocketAddr::V4(SocketAddrV4::new(ip, peer.port)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn metadata() -> Metadata {
        Metadata {
            version: 1,
            host: "first".into(),
            group: "desk".into(),
            keyboard: "keyboard".into(),
            mouse: "mouse".into(),
            unit: "12345678".into(),
            channel: 1,
            port: 24873,
            service: "11111111111111111111111111111111".into(),
        }
    }
    #[test]
    fn metadata_rejects_host_device_channel_and_service_mismatch() {
        let local = metadata();
        let mut peer = local.clone();
        peer.host = "second".into();
        peer.channel = 2;
        peer.service = "22222222222222222222222222222222".into();
        assert!(local.validate_peer(&peer, "second").is_ok());
        for field in [
            "host", "group", "keyboard", "mouse", "unit", "channel", "service",
        ] {
            let mut changed = peer.clone();
            match field {
                "host" => changed.host = "third".into(),
                "group" => changed.group = "other".into(),
                "keyboard" => changed.keyboard = "other".into(),
                "mouse" => changed.mouse = "other".into(),
                "unit" => changed.unit = "87654321".into(),
                "channel" => changed.channel = 1,
                "service" => changed.service = local.service.clone(),
                _ => unreachable!(),
            }
            assert!(local.validate_peer(&changed, "second").is_err(), "{field}");
        }
    }
    #[test]
    fn bounded_commands_reject_unknown_fields_and_unterminated_lines() {
        for bytes in [
            b"{\"action\":\"load\",\"version\":1,\"profile\":\"/invalid\",\"extra\":true}\n"
                .as_slice(),
            b"{}",
            b"{}\n",
        ] {
            assert!(read_command(&mut std::io::Cursor::new(bytes)).is_err());
        }
        let mut input = std::io::Cursor::new(vec![b' '; INPUT_LIMIT + 1]);
        assert!(read_command(&mut input).is_err());
        assert_eq!(input.position(), (INPUT_LIMIT + 1) as u64);
        assert!(
            read_command(&mut std::io::Cursor::new(
                b"{\"action\":\"load\",\"version\":1,\"profile\":\"/invalid\"}\n"
            ))
            .is_ok()
        );
    }
    #[test]
    fn endpoints_ids_and_local_paths_fail_closed() {
        for address in [
            "0.0.0.0:24873",
            "255.255.255.255:24873",
            "224.0.0.1:24873",
            "192.0.2.1:0",
        ] {
            assert!(valid_endpoint(address.parse().unwrap()).is_err());
        }
        assert!(valid_endpoint("192.0.2.1:24873".parse().unwrap()).is_ok());
        for path in ["relative", "/tmp/../private", "/tmp/./private"] {
            assert!(absolute_path(Path::new(path)).is_err());
        }
        assert!(!hex_id("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"));
        assert!(!valid_code("1234567"));
        assert!(!valid_code("1234567a"));
    }
}
