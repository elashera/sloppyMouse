use crate::inventory::{Selector, Transport};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs::File, io::Read, path::Path};

fn read_configuration(reader: impl Read) -> Result<Vec<u8>> {
    let mut content = Vec::new();
    reader
        .take(65537)
        .read_to_end(&mut content)
        .context("read local configuration")?;
    ensure!(content.len() <= 65536, "configuration exceeds 64 KiB");
    Ok(content)
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub version: u8,
    pub group: String,
    pub local_host: String,
    pub keyboard: Keyboard,
    pub mouse: Mouse,
    pub destinations: BTreeMap<String, Destination>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Keyboard {
    pub logical_id: String,
    pub selector: Selector,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Mouse {
    pub logical_id: String,
    pub selector: Selector,
    pub device_index: u8,
    pub report_id: u8,
    pub expected_unit_id: String,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Destination {
    pub keyboard_profile: u8,
    pub mouse_channel: u8,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let file = File::open(path).context("read local configuration")?;
        let content = read_configuration(file)?;
        let config: Self = serde_json::from_slice(&content).context("parse local configuration")?;
        config.validate()?;
        Ok(config)
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(self.version == 1, "unsupported configuration version");
        for value in [
            &self.group,
            &self.local_host,
            &self.mouse.logical_id,
            &self.keyboard.logical_id,
        ] {
            ensure!(
                !value.trim().is_empty(),
                "group, host and logical IDs must not be empty"
            );
        }
        self.mouse.selector.validate()?;
        self.keyboard.selector.validate()?;
        ensure!(
            self.mouse.selector.vendor_id == 0x046d,
            "mouse control requires Logitech VID"
        );
        ensure!(
            self.keyboard.selector.vendor_id == 0x3434
                && self.keyboard.selector.transport == Transport::Bluetooth
                && self.keyboard.selector.usage_page == 1
                && self.keyboard.selector.usage == 6,
            "phase 1 observer requires an explicitly bound Bluetooth Keychron keyboard collection"
        );
        ensure!(
            matches!(self.mouse.report_id, 16 | 17),
            "report_id must be 16 or 17"
        );
        let index = self.mouse.device_index;
        ensure!(
            index == 255 || (1..=6).contains(&index),
            "invalid mouse device index"
        );
        if self.mouse.selector.transport == Transport::Bluetooth {
            ensure!(
                index == 255,
                "Bluetooth is direct; receiver slots are not valid"
            );
        }
        let id = &self.mouse.expected_unit_id;
        ensure!(
            id.len() == 8 && id.bytes().all(|b| b.is_ascii_hexdigit()) && id != "00000000",
            "expected_unit_id must be the nonzero 8-digit HID++ unit ID from probe"
        );
        for (host, destination) in &self.destinations {
            ensure!(
                !host.trim().is_empty(),
                "destination name must not be empty"
            );
            ensure!(
                (1..=3).contains(&destination.keyboard_profile)
                    && (1..=3).contains(&destination.mouse_channel),
                "profiles/channels must be 1..3"
            );
        }
        Ok(())
    }
    pub fn destination(&self, host: &str) -> Result<&Destination> {
        ensure!(host != self.local_host, "destination is the local host");
        self.destinations
            .get(host)
            .context("destination is not explicitly configured")
    }
}

#[cfg(test)]
mod tests {
    use super::read_configuration;
    use std::io::{self, Read};

    #[test]
    fn oversized_configuration_stops_after_one_byte_past_limit() {
        struct ReadBudget(usize);
        impl Read for ReadBudget {
            fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
                if self.0 == 0 && !buffer.is_empty() {
                    return Err(io::Error::other("read beyond configuration budget"));
                }
                let count = buffer.len().min(self.0);
                buffer[..count].fill(b' ');
                self.0 -= count;
                Ok(count)
            }
        }
        let mut reader = ReadBudget(65537);
        let error = read_configuration(&mut reader).unwrap_err();
        assert_eq!(error.to_string(), "configuration exceeds 64 KiB");
        assert_eq!(reader.0, 0);
    }
}
