//! Explicit local pairing configuration. Secrets are never printed or serialized here.
use crate::config::Config;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
};
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AgentConfig {
    pub version: u8,
    pub binding: PathBuf,
    pub key: PathBuf,
    pub peer_host: String,
    pub local_channel: u8,
    pub peer_channel: u8,
    pub listen: SocketAddr,
    pub peer: SocketAddr,
}
pub fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
pub fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= limit, "file exceeds size limit");
    Ok(data)
}
impl AgentConfig {
    pub fn validate(&self, local: &str) -> Result<()> {
        ensure!(self.version == 1, "unsupported agent configuration version");
        ensure!(
            identifier(local) && identifier(&self.peer_host) && local != self.peer_host,
            "distinct host IDs must be 1..64 ASCII letters/digits/hyphens/underscores"
        );
        ensure!(
            (1..=3).contains(&self.local_channel)
                && (1..=3).contains(&self.peer_channel)
                && self.local_channel != self.peer_channel,
            "distinct mouse channels must be 1..3"
        );
        ensure!(
            self.listen.port() != 0
                && self.peer.port() != 0
                && !self.peer.ip().is_unspecified()
                && !self.peer.ip().is_multicast(),
            "configure explicit unicast peer address and nonzero ports"
        );
        ensure!(
            !self.binding.as_os_str().is_empty() && !self.key.as_os_str().is_empty(),
            "binding and key paths are required"
        );
        Ok(())
    }
    fn read(path: &Path) -> Result<Self> {
        let mut c: Self = serde_json::from_slice(&read_bounded(path, 65536)?)?;
        let parent = path.parent().unwrap_or(Path::new("."));
        if c.binding.is_relative() {
            c.binding = parent.join(&c.binding);
        }
        if c.key.is_relative() {
            c.key = parent.join(&c.key);
        }
        Ok(c)
    }
    /// Bonjour may change the dial address. All trust and device settings stay
    /// pinned to the original session, including the expected peer port.
    #[cfg(unix)]
    pub(crate) fn refreshed_peer(&self, mut updated: Self) -> Result<SocketAddr> {
        let peer = std::mem::replace(&mut updated.peer, self.peer);
        ensure!(
            updated == *self && peer.port() == self.peer.port(),
            "saved pair configuration changed"
        );
        let std::net::IpAddr::V4(ip) = peer.ip() else {
            anyhow::bail!("saved peer needs IPv4")
        };
        ensure!(
            (1..224).contains(&ip.octets()[0]),
            "invalid saved peer address"
        );
        Ok(peer)
    }
    pub fn load(path: &Path) -> Result<(Self, Config)> {
        let c = Self::read(path)?;
        let binding: Config = serde_json::from_slice(&read_bounded(&c.binding, 65536)?)?;
        binding.validate()?;
        c.validate_binding(&binding)?;
        Ok((c, binding))
    }
    pub fn validate_binding(&self, binding: &Config) -> Result<()> {
        binding.validate()?;
        self.validate(&binding.local_host)?;
        for id in [
            &binding.group,
            &binding.keyboard.logical_id,
            &binding.mouse.logical_id,
        ] {
            ensure!(
                identifier(id),
                "group and logical IDs must be 1..64 ASCII letters/digits/hyphens/underscores"
            );
        }
        for (host, channel) in [
            (&binding.local_host, self.local_channel),
            (&self.peer_host, self.peer_channel),
        ] {
            if let Some(d) = binding.destinations.get(host) {
                ensure!(
                    d.mouse_channel == channel,
                    "agent channel contradicts existing destination mapping"
                );
            }
        }
        ensure!(
            binding.mouse.selector.transport == crate::inventory::Transport::Bluetooth,
            "experimental follower currently requires a Bluetooth mouse; receiver path remains unvalidated"
        );
        Ok(())
    }
}
pub fn save_private_new(path: &Path, data: &[u8]) -> Result<()> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts
        .open(path)
        .context("create new private file (never overwritten)")?;
    file.write_all(data)?;
    file.sync_all()?;
    Ok(())
}
pub fn random_id() -> Result<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("OS randomness unavailable: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
pub fn create_key(path: &Path) -> Result<()> {
    let mut key = [0; 32];
    getrandom::fill(&mut key).map_err(|e| anyhow::anyhow!("OS randomness unavailable: {e}"))?;
    save_private_new(path, &key)
}
pub fn read_key(path: &Path) -> Result<[u8; 32]> {
    let before = std::fs::symlink_metadata(path)?;
    ensure!(
        before.is_file(),
        "pair key must be a regular file, not a symlink"
    );
    let file = File::open(path)?;
    let actual = file.metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        unsafe extern "C" {
            fn geteuid() -> u32;
        }
        ensure!(
            before.dev() == actual.dev() && before.ino() == actual.ino(),
            "pair key changed while opening"
        );
        ensure!(
            actual.uid() == unsafe { geteuid() } && actual.permissions().mode() & 0o077 == 0,
            "pair key must belong to this user with no group/other permissions (chmod 600)"
        );
    }
    ensure!(
        actual.is_file() && actual.len() == 32,
        "pair key must contain exactly 32 random bytes"
    );
    let mut key = [0; 32];
    file.take(32).read_exact(&mut key)?;
    ensure!(key.iter().any(|b| *b != 0), "all-zero key is invalid");
    Ok(key)
}
