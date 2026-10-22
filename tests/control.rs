use anyhow::{Result, bail};
use sloppymouse::{
    config::{Config, Mouse},
    hidpp::{Client, ReportIo, frame},
    inventory::{Device, Selector, Transport},
    logitech,
};
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

#[derive(Default)]
struct State {
    writes: Vec<Vec<u8>>,
    replies: VecDeque<Vec<u8>>,
    fail_switch: bool,
}
#[derive(Clone, Default)]
struct MouseIo(Rc<RefCell<State>>);
impl ReportIo for MouseIo {
    fn write(&self, packet: &[u8]) -> Result<usize> {
        let mut state = self.0.borrow_mut();
        state.writes.push(packet.to_vec());
        let (feature, function, tag) = (packet[2], packet[3] >> 4, packet[3] & 15);
        let data = match (feature, function) {
            (0, 1) => vec![4, 5, packet[6]],
            (0, 0) => vec![
                match (packet[4], packet[5]) {
                    (0, 5) => 7,
                    (0, 3) => 4,
                    (0x18, 0x14) => 13,
                    _ => 0,
                },
                0,
                0,
            ],
            (7, 0) => vec![5],
            (7, 1) => b"Mouse".to_vec(),
            (7, 2) => vec![3],
            (4, 0) => vec![1, 0x12, 0x34, 0x56, 0x78, 0, 2, 0xb0, 0x34, 0, 0, 0, 0],
            (13, 0) => vec![3, 0],
            (13, 1) => {
                if state.fail_switch {
                    bail!("disconnected during write");
                }
                return Ok(packet.len());
            }
            _ => panic!("unexpected control request: {feature}, {function}"),
        };
        // A stale software-ID response must be discarded, not accepted.
        state.replies.push_back(frame(
            17,
            255,
            feature,
            function,
            if tag == 1 { 15 } else { tag - 1 },
            &[0; 3],
        )?);
        state
            .replies
            .push_back(frame(17, 255, feature, function, tag, &data)?);
        Ok(packet.len())
    }
    fn read(&self, buffer: &mut [u8], _: i32) -> Result<usize> {
        if let Some(reply) = self.0.borrow_mut().replies.pop_front() {
            buffer[..reply.len()].copy_from_slice(&reply);
            Ok(reply.len())
        } else {
            Ok(0)
        }
    }
}
fn selector(vid: u16, pid: u16, usage: u16) -> Selector {
    Selector {
        vendor_id: vid,
        product_id: pid,
        transport: Transport::Bluetooth,
        usage_page: 1,
        usage,
        serial: Some("local-unit".into()),
        path: None,
    }
}
fn binding() -> Mouse {
    Mouse {
        logical_id: "my-mouse".into(),
        selector: selector(0x46d, 0xb034, 2),
        device_index: 255,
        report_id: 17,
        expected_unit_id: "12345678".into(),
    }
}
#[test]
fn probe_is_read_only_and_resolves_nonfixed_indices() {
    let io = MouseIo::default();
    let mut client = Client::new(io.clone(), 255, 17).unwrap();
    let caps = logitech::probe(&mut client).unwrap();
    assert_eq!(caps.change_host_index, Some(13));
    assert_eq!(caps.current_channel, Some(1));
    assert_eq!(caps.unit_id, "12345678");
    assert_eq!(caps.advertised_transport_ids["bluetooth_le"], "B034");
    assert!(
        io.0.borrow()
            .writes
            .iter()
            .all(|w| !(w[2] == 13 && w[3] >> 4 == 1))
    );
    let index = logitech::authorize(&caps, &binding(), 3).unwrap();
    client.switch_once(index, 2).unwrap();
    let state = io.0.borrow();
    let last = state.writes.last().unwrap();
    assert_eq!((last[2], last[3] >> 4, last[4]), (13, 1, 2));
    assert_eq!(
        state
            .writes
            .iter()
            .filter(|w| w[2] == 13 && w[3] >> 4 == 1)
            .count(),
        1
    );
}
#[test]
fn wrong_mouse_unsupported_feature_or_invalid_channel_never_authorize() {
    let io = MouseIo::default();
    let mut client = Client::new(io.clone(), 255, 17).unwrap();
    let mut caps = logitech::probe(&mut client).unwrap();
    for channel in [0, 1, 4, 255] {
        assert!(logitech::authorize(&caps, &binding(), channel).is_err());
    }
    caps.unit_id = "87654321".into();
    assert!(logitech::authorize(&caps, &binding(), 2).is_err());
    caps.unit_id = "12345678".into();
    caps.device_kind = 0;
    assert!(logitech::authorize(&caps, &binding(), 2).is_err());
    caps.device_kind = 3;
    caps.change_host_index = None;
    assert!(logitech::authorize(&caps, &binding(), 2).is_err());
    assert!(
        io.0.borrow()
            .writes
            .iter()
            .all(|w| !(w[2] == 13 && w[3] >> 4 == 1))
    );
}
#[test]
fn lost_link_on_switch_is_not_retried() {
    let io = MouseIo::default();
    io.0.borrow_mut().fail_switch = true;
    let mut client = Client::new(io.clone(), 255, 17).unwrap();
    assert!(client.switch_once(13, 2).is_err());
    assert_eq!(io.0.borrow().writes.len(), 1);
}
#[test]
fn local_binding_excludes_integrated_other_transport_and_other_unit() {
    let s = selector(0x3434, 0xc11, 6);
    let mut d = Device {
        path: "local-path".into(),
        vendor_id: 0x3434,
        product_id: 0xc11,
        serial: Some("local-unit".into()),
        product: None,
        transport: Transport::Bluetooth,
        usage_page: 1,
        usage: 6,
        interface_number: -1,
    };
    assert!(s.matches(&d));
    d.vendor_id = 0x05ac;
    assert!(!s.matches(&d));
    d.vendor_id = 0x3434;
    d.transport = Transport::Usb;
    assert!(!s.matches(&d));
    d.transport = Transport::Bluetooth;
    d.serial = Some("other-unit".into());
    assert!(!s.matches(&d));
    let mut broad = s;
    broad.serial = None;
    assert!(broad.validate().is_err());
    broad.serial = Some("nul\0value".into());
    assert!(broad.validate().is_err());
}
#[test]
fn keyboard_profiles_and_mouse_channels_are_independent_and_destinations_explicit() {
    let value = serde_json::json!({"version":1,"group":"desk","local_host":"a","keyboard":{"logical_id":"keychron","selector":selector(0x3434,0xc11,6)},"mouse":binding(),"destinations":{"b":{"keyboard_profile":2,"mouse_channel":3}}});
    let c: Config = serde_json::from_value(value.clone()).unwrap();
    c.validate().unwrap();
    assert_eq!(c.destination("b").unwrap().mouse_channel, 3);
    assert_eq!(c.destination("b").unwrap().keyboard_profile, 2);
    assert!(c.destination("unknown").is_err());
    assert!(c.destination("a").is_err());
    let mut bad = value.clone();
    bad["mouse"]["expected_unit_id"] = "00000000".into();
    assert!(
        serde_json::from_value::<Config>(bad)
            .unwrap()
            .validate()
            .is_err()
    );
    let mut bad = value;
    bad["mouse"]["device_index"] = 1.into();
    assert!(
        serde_json::from_value::<Config>(bad)
            .unwrap()
            .validate()
            .is_err()
    );
}
