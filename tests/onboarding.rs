use sloppymouse::{
    bootstrap,
    config::Config,
    inventory::{Device, Transport},
    logitech::{self, Capabilities},
};
use std::collections::BTreeMap;
fn device(vendor: u16, usage: u16, path: &str) -> Device {
    Device {
        path: path.into(),
        vendor_id: vendor,
        product_id: 1,
        serial: Some(path.into()),
        product: None,
        transport: Transport::Bluetooth,
        usage_page: 1,
        usage,
        interface_number: 0,
    }
}
fn caps() -> Capabilities {
    Capabilities {
        protocol: "4.5".into(),
        device_name: "Test mouse".into(),
        device_kind: 3,
        unit_id: "12345678".into(),
        model_id: "test".into(),
        advertised_transport_ids: BTreeMap::new(),
        change_host_index: Some(13),
        host_count: Some(3),
        current_channel: Some(2),
    }
}
#[test]
fn binding_uses_explicit_local_bluetooth_paths_and_no_invented_profiles() {
    let devices = vec![device(0x3434, 6, "keyboard"), device(0x046d, 2, "mouse")];
    let (k, m) = bootstrap::select_devices(&devices, "keyboard", "mouse").unwrap();
    let c = bootstrap::make_config("desk", "mac-b", k, m, &caps()).unwrap();
    c.validate().unwrap();
    assert!(c.destinations.is_empty());
    assert_eq!(c.local_host, "mac-b");
    assert_eq!(c.mouse.expected_unit_id, "12345678");
    assert_eq!(c.keyboard.selector.serial.as_deref(), Some("keyboard"));
    assert!(c.keyboard.selector.path.is_none());
    let mut wrong = devices.clone();
    wrong[0].transport = Transport::Usb;
    assert!(bootstrap::select_devices(&wrong, "keyboard", "mouse").is_err());
    let mut ambiguous = devices.clone();
    ambiguous.push(devices[0].clone());
    assert!(bootstrap::select_devices(&ambiguous, "keyboard", "mouse").is_err());
    let mut duplicate_serial = devices.clone();
    let mut duplicate = devices[0].clone();
    duplicate.path = "another-path".into();
    duplicate_serial.push(duplicate);
    assert!(bootstrap::select_devices(&duplicate_serial, "keyboard", "mouse").is_err());
    let mut no_serial = devices[0].clone();
    no_serial.serial = None;
    let path_bound = bootstrap::make_config("desk", "mac-b", &no_serial, m, &caps()).unwrap();
    assert_eq!(
        path_bound.keyboard.selector.path.as_deref(),
        Some("keyboard")
    );
    assert!(path_bound.keyboard.selector.serial.is_none());
    let mut other = caps();
    other.device_kind = 1;
    assert!(bootstrap::make_config("desk", "mac-b", k, m, &other).is_err());
}
#[test]
fn manual_channel_plan_checks_source_and_keeps_existing_identity_guards() {
    let devices = [device(0x3434, 6, "keyboard"), device(0x046d, 2, "mouse")];
    let c: Config =
        bootstrap::make_config("desk", "mac-b", &devices[0], &devices[1], &caps()).unwrap();
    assert_eq!(
        logitech::authorize_from(&caps(), &c.mouse, 2, 1).unwrap(),
        13
    );
    assert!(logitech::authorize_from(&caps(), &c.mouse, 1, 2).is_err());
    assert!(logitech::authorize_from(&caps(), &c.mouse, 2, 2).is_err());
    assert!(logitech::authorize_from(&caps(), &c.mouse, 2, 4).is_err());
    let mut wrong = caps();
    wrong.unit_id = "AABBCCDD".into();
    assert!(logitech::authorize_from(&wrong, &c.mouse, 2, 1).is_err());
}
