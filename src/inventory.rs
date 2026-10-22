use anyhow::{Result, ensure};
use hidapi::{BusType, DeviceInfo, HidApi};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Transport {
    Bluetooth,
    Usb,
    Unknown,
}

#[derive(Clone, Debug, Serialize)]
pub struct Device {
    pub path: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub serial: Option<String>,
    pub product: Option<String>,
    pub transport: Transport,
    pub usage_page: u16,
    pub usage: u16,
    pub interface_number: i32,
}
impl From<&DeviceInfo> for Device {
    fn from(d: &DeviceInfo) -> Self {
        Self {
            path: d.path().to_string_lossy().into_owned(),
            vendor_id: d.vendor_id(),
            product_id: d.product_id(),
            serial: d
                .serial_number()
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            product: d.product_string().map(str::to_owned),
            transport: match d.bus_type() {
                BusType::Bluetooth => Transport::Bluetooth,
                BusType::Usb => Transport::Usb,
                _ => Transport::Unknown,
            },
            usage_page: d.usage_page(),
            usage: d.usage(),
            interface_number: d.interface_number(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Selector {
    pub vendor_id: u16,
    pub product_id: u16,
    pub transport: Transport,
    pub usage_page: u16,
    pub usage: u16,
    pub serial: Option<String>,
    pub path: Option<String>,
}
impl Selector {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self
                .serial
                .iter()
                .chain(self.path.iter())
                .any(|v| v.contains('\0')),
            "local identifiers cannot contain NUL"
        );
        ensure!(
            self.transport != Transport::Unknown,
            "unknown transport cannot authorize a device"
        );
        ensure!(
            self.serial.as_ref().is_some_and(|s| !s.trim().is_empty())
                || self.path.as_ref().is_some_and(|s| !s.trim().is_empty()),
            "VID/PID is not a physical identity; configure a local serial or exact path"
        );
        Ok(())
    }
    pub fn matches(&self, d: &Device) -> bool {
        self.vendor_id == d.vendor_id
            && self.product_id == d.product_id
            && self.transport == d.transport
            && self.usage_page == d.usage_page
            && self.usage == d.usage
            && self
                .serial
                .as_ref()
                .is_none_or(|v| d.serial.as_ref() == Some(v))
            && self
                .path
                .as_ref()
                .is_none_or(|v| v.eq_ignore_ascii_case(&d.path))
    }
}
pub fn enumerate(api: &HidApi, all: bool) -> Vec<Device> {
    api.device_list()
        .filter(|d| all || matches!(d.vendor_id(), 0x046d | 0x3434))
        .map(Device::from)
        .collect()
}
pub fn select(api: &HidApi, selector: &Selector) -> Result<Device> {
    selector.validate()?;
    let matches: Vec<_> = enumerate(api, true)
        .into_iter()
        .filter(|d| selector.matches(d))
        .collect();
    ensure!(
        matches.len() == 1,
        "expected exactly one local HID interface, found {}; re-enumerate rather than guessing",
        matches.len()
    );
    Ok(matches[0].clone())
}
