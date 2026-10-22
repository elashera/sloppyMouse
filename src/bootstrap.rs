//! Read-only Bluetooth onboarding. Never infer pairing or keyboard profiles.
use crate::{
    config::{Config, Keyboard, Mouse},
    inventory::{Device, Selector, Transport},
    logitech::Capabilities,
};
use anyhow::{Result, ensure};
use std::{collections::BTreeMap, fs::OpenOptions, io::Write, path::Path};

pub fn select_devices<'a>(
    devices: &'a [Device],
    keyboard_path: &str,
    mouse_path: &str,
) -> Result<(&'a Device, &'a Device)> {
    let find = |path: &str, vendor, usage| -> Result<&'a Device> {
        let matches: Vec<_> = devices
            .iter()
            .filter(|d| {
                d.path == path
                    && d.vendor_id == vendor
                    && d.transport == Transport::Bluetooth
                    && d.usage_page == 1
                    && d.usage == usage
            })
            .collect();
        ensure!(
            matches.len() == 1,
            "expected one explicitly selected Bluetooth collection; enumerate again"
        );
        Ok(matches[0])
    };
    let keyboard = find(keyboard_path, 0x3434, 6)?;
    let mouse = find(mouse_path, 0x046d, 2)?;
    // Reject a serial that would bind multiple units after the initial explicit path selection.
    for device in [keyboard, mouse] {
        let selector = selector(device);
        ensure!(
            devices.iter().filter(|d| selector.matches(d)).count() == 1,
            "local serial is ambiguous; do not broaden the device binding"
        );
    }
    Ok((keyboard, mouse))
}
fn selector(device: &Device) -> Selector {
    let serial = device.serial.clone().filter(|s| !s.trim().is_empty());
    Selector {
        vendor_id: device.vendor_id,
        product_id: device.product_id,
        transport: device.transport.clone(),
        usage_page: device.usage_page,
        usage: device.usage,
        path: serial.is_none().then(|| device.path.clone()),
        serial,
    }
}
pub fn make_config(
    group: &str,
    host: &str,
    keyboard: &Device,
    mouse: &Device,
    caps: &Capabilities,
) -> Result<Config> {
    ensure!(
        caps.device_kind == 3,
        "selected Logitech unit is not a mouse"
    );
    ensure!(
        caps.change_host_index.is_some_and(|i| i != 0),
        "ChangeHost is unavailable"
    );
    let config = Config {
        version: 1,
        group: group.into(),
        local_host: host.into(),
        keyboard: Keyboard {
            logical_id: "mi-keychron".into(),
            selector: selector(keyboard),
        },
        mouse: Mouse {
            logical_id: "mi-mx-master".into(),
            selector: selector(mouse),
            device_index: 255,
            report_id: 17,
            expected_unit_id: caps.unit_id.clone(),
        },
        destinations: BTreeMap::new(),
    };
    config.validate()?;
    Ok(config)
}
pub fn save_new(config: &Config, path: &Path) -> Result<()> {
    config.validate()?;
    let bytes = serde_json::to_vec_pretty(config)?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    // Atomic no-overwrite guard, including concurrent creation of this path.
    let mut file = options.open(path)?;
    file.write_all(&bytes)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    Ok(())
}
