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
