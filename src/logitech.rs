use crate::{
    config::Mouse,
    hidpp::{Client, ReportIo},
    inventory::{Device, Transport},
};
use anyhow::{Context, Result, ensure};
use hidapi::{HidApi, HidDevice};
use serde::Serialize;
use std::{collections::BTreeMap, ffi::CString};

#[derive(Debug, Serialize)]
pub struct Capabilities {
    pub protocol: String,
    pub device_name: String,
    pub device_kind: u8,
    pub unit_id: String,
    pub model_id: String,
    pub advertised_transport_ids: BTreeMap<String, String>,
    pub change_host_index: Option<u8>,
    pub host_count: Option<u8>,
    pub current_channel: Option<u8>,
}

/// Fresh, physical control state; no diagnostic name or model queries are needed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ControlStatus {
    pub host_count: u8,
    pub current_channel: u8,
}

#[derive(Clone, Copy)]
struct ControlFeatures {
    device_type: u8,
    firmware: u8,
    change_host: u8,
}

impl ControlFeatures {
    fn discover<T: ReportIo>(client: &mut Client<T>) -> Result<Self> {
        let ping = client
            .request(0, 1, &[0, 0, 0xa5])
            .context("HID++ protocol ping")?;
        ensure!(
            ping[0] >= 2 && ping[2] == 0xa5,
            "HID++ 2.x ping not verified"
        );
        let device_type = client
            .feature(0x0005)?
            .context("device name/type feature unavailable; cannot verify physical mouse")?;
        let firmware = client
            .feature(0x0003)?
            .context("device unit ID feature unavailable; physical identity cannot be verified")?;
        let change_host = client
            .feature(0x1814)?
            .context("ChangeHost is not supported")?;
        Ok(Self {
            device_type,
            firmware,
            change_host,
        })
    }
}

/// A capability cache belongs to exactly one opened HID connection.
///
/// Every readiness check and preparation re-queries unit identity, mouse type and
/// channel. Only feature indices are cached. Any error permanently discards the
/// connection, and a submitted switch consumes it even if its outcome is unknown.
/// The caller must also invalidate on topology, wake or peer-session changes;
/// this object cannot observe those events or authorize automatic reconnection.
pub struct VerifiedControl<T> {
    client: Option<Client<T>>,
    features: Option<ControlFeatures>,
    prepared: Option<u8>,
}

impl<T: ReportIo> VerifiedControl<T> {
    pub fn new(client: Client<T>) -> Self {
        Self {
            client: Some(client),
            features: None,
            prepared: None,
        }
    }

    /// Whether the connection is still usable, not proof of current readiness.
    pub fn is_valid(&self) -> bool {
        self.client.is_some()
    }

    pub fn invalidate(&mut self) {
        self.prepared = None;
        self.features = None;
        self.client = None;
    }

    pub fn verify_from(
        &mut self,
        binding: &Mouse,
        source: u8,
        target: u8,
    ) -> Result<ControlStatus> {
        // A new observation must never leave an earlier switch armed.
        self.prepared = None;
        let result = self.verify_inner(binding, source, target);
        if result.is_err() {
            self.invalidate();
        }
        result
    }

    /// Freshly verify before the caller repeats its volatile coordinator guards.
    /// Call write_once immediately after those guards; do not retain preparation
    /// across a queued operation, topology change or unrelated readiness check.
    pub fn prepare_from(&mut self, binding: &Mouse, source: u8, target: u8) -> Result<()> {
        self.verify_from(binding, source, target)?;
        self.prepared = Some(target);
        Ok(())
    }

    /// Consume preparation and connection before attempting exactly one write.
    /// Public channels become protocol indices only here. No acknowledgement or
    /// destination arrival is inferred, and this connection cannot retry.
    pub fn write_once(&mut self) -> Result<()> {
        let prepared = self.prepared.take();
        let features = self.features.take();
        let client = self.client.take();
        let target = prepared.context("no prepared mouse control")?;
        let features = features.context("mouse control capabilities invalidated")?;
        let mut client = client.context("mouse control connection invalidated")?;
        client.switch_once(features.change_host, target - 1)
    }

    fn verify_inner(&mut self, binding: &Mouse, source: u8, target: u8) -> Result<ControlStatus> {
        ensure!(
            (1..=3).contains(&source) && (1..=3).contains(&target) && source != target,
            "source and target must be distinct channels in 1..3"
        );
        let client = self
            .client
            .as_mut()
            .context("mouse control connection invalidated")?;
        let features = match self.features {
            Some(features) => features,
            None => {
                let features = ControlFeatures::discover(client)?;
                self.features = Some(features);
                features
            }
        };
        let info = client.request(features.firmware, 0, &[])?;
        ensure!(info.len() >= 13, "device info requires a long response");
        let unit_id = info[1..5]
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<String>();
        ensure!(
            unit_id != "00000000" && unit_id.eq_ignore_ascii_case(&binding.expected_unit_id),
            "physical mouse unit ID mismatch"
        );
        ensure!(
            client.request(features.device_type, 2, &[])?[0] == 3,
            "bound device does not identify as a mouse"
        );
        let hosts = client.request(features.change_host, 0, &[])?;
        ensure!(
            hosts[0] > 0 && hosts[1] < hosts[0],
            "invalid ChangeHost status"
        );
        let status = ControlStatus {
            host_count: hosts[0],
            current_channel: hosts[1] + 1,
        };
        ensure!(
            status.current_channel == source,
            "mouse is not on the expected source channel"
        );
        ensure!(
            (1..=status.host_count).contains(&target),
            "destination channel is outside device capabilities"
        );
        Ok(status)
    }
}

pub fn open(api: &HidApi, device: &Device, index: u8, report: u8) -> Result<Client<HidDevice>> {
    ensure!(
        device.vendor_id == 0x046d,
        "refusing control requests to non-Logitech device"
    );
    ensure!(
        device.transport != Transport::Unknown,
        "transport is unknown"
    );
    ensure!(
        device.transport != Transport::Bluetooth || index == 255,
        "Bluetooth requires direct address 255"
    );
    // hidapi is built with macos-shared-device; never seize the mouse.
    let hid = api
        .open_path(&CString::new(device.path.as_str())?)
        .context("open non-exclusive HID control interface")?;
    Client::new(hid, index, report)
}
pub fn probe<T: ReportIo>(client: &mut Client<T>) -> Result<Capabilities> {
    let ping = client
        .request(0, 1, &[0, 0, 0xa5])
        .context("HID++ protocol ping")?;
    ensure!(
        ping[0] >= 2 && ping[2] == 0xa5,
        "HID++ 2.x ping not verified"
    );
    let name_index = client
        .feature(0x0005)?
        .context("device name/type feature unavailable; cannot verify physical mouse")?;
    let length = usize::from(client.request(name_index, 0, &[])?[0]);
    ensure!(
        (1..=64).contains(&length),
        "invalid or excessive HID++ device name length"
    );
    let mut name = Vec::with_capacity(length);
    while name.len() < length {
        let chunk = client.request(name_index, 1, &[name.len() as u8])?;
        name.extend_from_slice(&chunk[..chunk.len().min(length - name.len())]);
    }
    let kind = client.request(name_index, 2, &[])?[0];
    let firmware_index = client
        .feature(0x0003)?
        .context("device unit ID feature unavailable; physical identity cannot be verified")?;
    let info = client.request(firmware_index, 0, &[])?;
    ensure!(info.len() >= 13, "device info requires a long response");
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02X}")).collect::<String>();
    let mut advertised = BTreeMap::new();
    let mut offset = 7;
    for (flag, label) in [
        (1, "bluetooth_classic"),
        (2, "bluetooth_le"),
        (4, "receiver_wireless"),
        (8, "usb"),
    ] {
        if info[6] & flag != 0 {
            ensure!(offset + 2 <= 13, "inconsistent transport model IDs");
            advertised.insert(label.to_string(), hex(&info[offset..offset + 2]));
            offset += 2;
        }
    }
    let change_host_index = client.feature(0x1814)?;
    let hosts = change_host_index
        .map(|idx| client.request(idx, 0, &[]))
        .transpose()?;
    if let Some(ref hosts) = hosts {
        ensure!(
            hosts[0] > 0 && hosts[1] < hosts[0],
            "invalid ChangeHost status"
        );
    }
    Ok(Capabilities {
        protocol: format!("{}.{}", ping[0], ping[1]),
        device_name: String::from_utf8(name)?,
        device_kind: kind,
        unit_id: hex(&info[1..5]),
        model_id: hex(&info[7..13]),
        advertised_transport_ids: advertised,
        change_host_index,
        host_count: hosts.as_ref().map(|h| h[0]),
        current_channel: hosts.as_ref().map(|h| h[1] + 1),
    })
}
pub fn authorize(caps: &Capabilities, binding: &Mouse, channel: u8) -> Result<u8> {
    ensure!(
        caps.device_kind == 3,
        "bound device does not identify as a mouse"
    );
    ensure!(
        caps.unit_id != "00000000" && caps.unit_id.eq_ignore_ascii_case(&binding.expected_unit_id),
        "physical mouse unit ID mismatch"
    );
    let index = caps
        .change_host_index
        .context("ChangeHost is not supported")?;
    ensure!(index != 0, "invalid ChangeHost feature index");
    ensure!(
        (1..=caps.host_count.context("host count unknown")?).contains(&channel),
        "destination channel is outside device capabilities"
    );
    ensure!(
        Some(channel) != caps.current_channel,
        "mouse is already on requested channel"
    );
    Ok(index)
}

pub fn authorize_from(caps: &Capabilities, binding: &Mouse, source: u8, target: u8) -> Result<u8> {
    ensure!(
        (1..=3).contains(&source) && (1..=3).contains(&target) && source != target,
        "source and target must be distinct channels in 1..3"
    );
    ensure!(
        caps.current_channel == Some(source),
        "mouse is not on the expected source channel"
    );
    authorize(caps, binding, target)
}
