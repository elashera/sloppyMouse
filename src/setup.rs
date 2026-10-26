//! One-shot native onboarding: explicit local selection, read-only HID queries, new bindings only.
#[cfg(target_os = "macos")]
use anyhow::Context;
use anyhow::{Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{BufRead, Read, Write},
    path::{Component, Path},
    time::Duration,
};

#[cfg(target_os = "macos")]
mod storage;
const INPUT_LIMIT: usize = 8192;
const OUTPUT_LIMIT: usize = 65536;
const FAILURE: &str = "Setup could not finish. Reconnect the Bluetooth keyboard and mouse, check Input Monitoring permission, and try again. Previous configuration was not replaced.";

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Discover {
        version: u8,
    },
    Bind {
        version: u8,
        keyboard_path: String,
        mouse_path: String,
    },
}

fn read_request(input: &mut impl BufRead) -> Result<Request> {
    let mut bytes = Vec::new();
    input
        .take((INPUT_LIMIT + 1) as u64)
        .read_until(b'\n', &mut bytes)?;
    ensure!(
        bytes.len() <= INPUT_LIMIT && bytes.last() == Some(&b'\n'),
        "invalid bounded request"
    );
    let request: Request = serde_json::from_slice(&bytes)?;
    let version = match &request {
        Request::Discover { version } | Request::Bind { version, .. } => *version,
    };
    ensure!(version == 1, "unsupported setup version");
    if let Request::Bind {
        keyboard_path,
        mouse_path,
        ..
    } = &request
    {
        ensure!(
            [keyboard_path, mouse_path]
                .iter()
                .all(|p| !p.is_empty() && p.len() <= 1024 && !p.contains('\0')),
            "invalid selection"
        );
    }
    Ok(request)
}

fn validate_store(store: &Path) -> Result<()> {
    ensure!(
        store.is_absolute()
            && store.parent().is_some()
            && store.to_str().is_some_and(|s| s.len() <= 4096),
        "invalid managed store"
    );
    ensure!(
        store
            .components()
            .all(|c| matches!(c, Component::RootDir | Component::Normal(_))),
        "invalid managed store components"
    );
    Ok(())
}

/// Exactly one bounded NDJSON result, including on failure. Stdin need not reach EOF.
/// The process exits after this operation; a blocked HID API cannot retain a UI child forever.
pub fn run_ui(store: &Path) -> Result<()> {
    let store = store.to_owned();
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let result = (|| {
            validate_store(&store)?;
            let mut input = std::io::BufReader::new(std::io::stdin());
            let request = read_request(&mut input)?;
            ensure!(input.buffer().is_empty(), "only one request is allowed");
            execute(&store, request)
        })();
        let _ = send.send(result);
    });
    let result = receive.recv_timeout(Duration::from_secs(30));
    let (value, success) = match result {
        Ok(Ok(value)) => (value, true),
        _ => (json!({"state":"failed", "message":FAILURE}), false),
    };
    let encoded = serde_json::to_vec(&value)?;
    ensure!(
        encoded.len() <= OUTPUT_LIMIT,
        "setup response exceeded limit"
    );
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(&encoded)?;
    stdout.write_all(b"\n")?;
    stdout.flush()?;
    if !success {
        bail!("{FAILURE}");
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn execute(_: &Path, _: Request) -> Result<Value> {
    bail!("native device setup is available only on macOS")
}

#[cfg(target_os = "macos")]
fn execute(store: &Path, request: Request) -> Result<Value> {
    use crate::{bootstrap, inventory, logitech};
    let api = hidapi::HidApi::new()?;
    // Every request re-enumerates. A previously displayed path never authorizes a stale binding.
    let devices = inventory::enumerate(&api, false);
    let result = match request {
        Request::Discover { .. } => device_choices(&devices)?,
        Request::Bind {
            keyboard_path,
            mouse_path,
            ..
        } => {
            let (keyboard, mouse) =
                bootstrap::select_devices(&devices, &keyboard_path, &mouse_path)?;
            let caps = logitech::probe(&mut logitech::open(&api, mouse, 255, 17)?)?;
            let channel = caps.current_channel.context("mouse channel unavailable")?;
            ensure!((1..=3).contains(&channel), "unsupported mouse channel");
            let host = random_id()?;
            let config = bootstrap::make_config("escritorio", &host, keyboard, mouse, &caps)?;
            let binding = storage::save_new(store, &config)?;
            json!({"state":"local_ready", "binding":binding, "channel":channel})
        }
    };
    ensure!(
        serde_json::to_vec(&result)?.len() <= OUTPUT_LIMIT,
        "setup response too large"
    );
    Ok(result)
}

#[cfg(any(target_os = "macos", test))]
fn device_choices(devices: &[crate::inventory::Device]) -> Result<Value> {
    use crate::inventory::Transport;
    let choices = |vendor, usage, name| -> Result<Vec<Value>> {
        let mut devices: Vec<_> = devices
            .iter()
            .filter(|d| {
                d.vendor_id == vendor
                    && d.transport == Transport::Bluetooth
                    && d.usage_page == 1
                    && d.usage == usage
            })
            .collect();
        ensure!(
            devices.len() <= 32,
            "too many device collections; reconnect the intended devices"
        );
        devices.sort_by(|a, b| a.path.cmp(&b.path));
        for pair in devices.windows(2) {
            ensure!(pair[0].path != pair[1].path, "ambiguous device path");
        }
        devices
            .iter()
            .enumerate()
            .map(|(i, d)| {
                ensure!(
                    !d.path.is_empty() && d.path.len() <= 1024 && !d.path.contains('\0'),
                    "invalid device path"
                );
                // A sanitized model is display-only, never an identity or authorization signal.
                // Serial numbers, OS paths and queried unit IDs are not label sources.
                Ok(json!({"path":d.path,"label":device_label(d.product.as_deref(), name, i + 1)}))
            })
            .collect()
    };
    let result = json!({"state":"devices", "keyboards":choices(0x3434, 6, "Keychron Bluetooth keyboard")?, "mice":choices(0x046d, 2, "Logitech Bluetooth mouse")?});
    ensure!(
        serde_json::to_vec(&result)?.len() <= OUTPUT_LIMIT,
        "device list too large"
    );
    Ok(result)
}

#[cfg(any(target_os = "macos", test))]
fn device_label(product: Option<&str>, fallback: &str, ordinal: usize) -> String {
    let suffix = format!(" {ordinal}");
    let character_budget = 80usize.saturating_sub(suffix.chars().count());
    let byte_budget = 160usize.saturating_sub(suffix.len());
    let mut model = String::new();
    for character in product.unwrap_or_default().chars().filter(|c| {
        !c.is_control() && !matches!(*c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
    }).take(character_budget) {
        let character = if matches!(character, '/' | '\\') { ' ' } else { character };
        if model.len() + character.len_utf8() > byte_budget { break; }
        model.push(character);
    }
    let model = model.trim();
    format!(
        "{}{suffix}",
        if model.is_empty() { fallback } else { model }
    )
}

#[cfg(target_os = "macos")]
fn random_id() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| anyhow::anyhow!("local randomness unavailable"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn request_is_versioned_bounded_and_does_not_require_eof() {
        assert!(read_request(&mut &b"{\"version\":1,\"action\":\"discover\"}\n"[..]).is_ok());
        for bytes in [
            b"{\"version\":2,\"action\":\"discover\"}\n".as_slice(),
            b"{\"version\":1,\"action\":\"discover\",\"extra\":true}\n",
            b"{\"version\":1,\"action\":\"discover\"}",
        ] {
            assert!(read_request(&mut &bytes[..]).is_err());
        }
        assert!(read_request(&mut &vec![b' '; INPUT_LIMIT + 1][..]).is_err());
    }
    #[test]
    fn choices_never_display_identifiers_or_usb_devices() {
        use crate::inventory::{Device, Transport};
        let device = Device {
            path: "a-private-os-path".into(),
            vendor_id: 0x3434,
            product_id: 1,
            serial: Some("secret-serial".into()),
            product: Some("\nMX\u{202e} Master\u{0007}\u{2066} 3\t".into()),
            transport: Transport::Bluetooth,
            usage_page: 1,
            usage: 6,
            interface_number: 0,
        };
        let mut second = device.clone();
        second.path = "b-private-os-path".into();
        second.product = Some(" \n\u{202e}\t".into());
        let mut usb = device.clone();
        usb.transport = Transport::Usb;
        let result = device_choices(&[device, second, usb]).unwrap();
        let keyboards = result["keyboards"].as_array().unwrap();
        assert_eq!(keyboards.len(), 2);
        assert_ne!(keyboards[0]["label"], keyboards[1]["label"]);
        assert_eq!(keyboards[0]["label"], "MX Master 3 1");
        assert_eq!(keyboards[1]["label"], "Keychron Bluetooth keyboard 2");
        for keyboard in keyboards {
            let label = keyboard["label"].as_str().unwrap();
            assert!(!label.contains("private-os-path") && !label.contains("secret-serial"));
            assert!(label.chars().count() <= 80 && label.len() <= 160);
        }
        assert_eq!(device_label(None, "Keyboard", 3), "Keyboard 3");
        assert_eq!(
            device_label(Some("MX/Master\\3"), "Mouse", 1),
            "MX Master 3 1"
        );
        for product in ["鼠".repeat(100), "x".repeat(100)] {
            let label = device_label(Some(&product), "Mouse", 32);
            assert!(label.chars().count() <= 80 && label.len() <= 160);
            assert!(label.ends_with(" 32"));
        }
        assert_eq!(
            device_label(Some(&"x".repeat(100)), "Keyboard", 1),
            format!("{} 1", "x".repeat(78))
        );
        assert!(result["mice"].as_array().unwrap().is_empty());
    }
}
