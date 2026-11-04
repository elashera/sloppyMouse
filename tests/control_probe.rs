//! Connection-scoped control tests use injected reports, never physical devices.
use anyhow::{Result, bail};
use sloppymouse::{
    config::Mouse,
    hidpp::{Client, ReportIo, frame},
    inventory::{Selector, Transport},
    logitech::{self, VerifiedControl},
};
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

struct State {
    writes: Vec<Vec<u8>>,
    replies: VecDeque<Vec<u8>>,
    unit: [u8; 4],
    kind: u8,
    host_count: u8,
    channel_index: u8,
    change_host_index: u8,
    fail_next_read: bool,
    fail_switch: bool,
}
impl Default for State {
    fn default() -> Self {
        Self {
            writes: Vec::new(),
            replies: VecDeque::new(),
            unit: [0x12, 0x34, 0x56, 0x78],
            kind: 3,
            host_count: 3,
            channel_index: 0,
            change_host_index: 13,
            fail_next_read: false,
            fail_switch: false,
        }
    }
}
#[derive(Clone, Default)]
struct ControlIo(Rc<RefCell<State>>);
impl ReportIo for ControlIo {
    fn write(&self, packet: &[u8]) -> Result<usize> {
        let mut state = self.0.borrow_mut();
        state.writes.push(packet.to_vec());
        let (feature, function, tag) = (packet[2], packet[3] >> 4, packet[3] & 15);
        let data = match (feature, function) {
            (0, 1) => vec![4, 5, packet[6]],
            (0, 0) => vec![match (packet[4], packet[5]) {
                (0, 5) => 7,
                (0, 3) => 4,
                (0x18, 0x14) => state.change_host_index,
                _ => 0,
            }],
            (7, 0) => vec![5],
            (7, 1) => b"Mouse".to_vec(),
            (7, 2) => vec![state.kind],
            (4, 0) => {
                let mut info = vec![1];
                info.extend_from_slice(&state.unit);
                info.extend_from_slice(&[0, 2, 0xb0, 0x34, 0, 0, 0, 0]);
                info
            }
            (index, 0) if index == state.change_host_index => {
                vec![state.host_count, state.channel_index]
            }
            (index, 1) if index == state.change_host_index => {
                if state.fail_switch {
                    bail!("disconnected during write");
                }
                return Ok(packet.len());
            }
            _ => panic!("unexpected control request: {feature}, {function}"),
        };
        state
            .replies
            .push_back(frame(17, 255, feature, function, tag, &data)?);
        Ok(packet.len())
    }
    fn read(&self, buffer: &mut [u8], _: i32) -> Result<usize> {
        let mut state = self.0.borrow_mut();
        if state.fail_next_read {
            state.fail_next_read = false;
            bail!("control connection lost");
        }
        let reply = state.replies.pop_front().expect("response was requested");
        buffer[..reply.len()].copy_from_slice(&reply);
        Ok(reply.len())
    }
}
impl ControlIo {
    fn requests(&self) -> usize {
        self.0.borrow().writes.len()
    }
    fn switches(&self) -> usize {
        self.0
            .borrow()
            .writes
            .iter()
            .filter(|packet| packet[2] != 0 && packet[3] >> 4 == 1)
            .count()
    }
    fn session(&self) -> VerifiedControl<Self> {
        VerifiedControl::new(Client::new(self.clone(), 255, 17).unwrap())
    }
}
fn binding() -> Mouse {
    Mouse {
        logical_id: "test-mouse".into(),
        selector: Selector {
            vendor_id: 0x46d,
            product_id: 0xb034,
            transport: Transport::Bluetooth,
            usage_page: 1,
            usage: 2,
            serial: Some("test-unit".into()),
            path: None,
        },
        device_index: 255,
        report_id: 17,
        expected_unit_id: "12345678".into(),
    }
}

#[test]
fn connection_reuses_feature_indices_but_not_identity_type_or_channel() {
    let io = ControlIo::default();
    let mut control = io.session();
    let first = control.verify_from(&binding(), 1, 2).unwrap();
    assert_eq!((first.host_count, first.current_channel), (3, 1));
    assert_eq!(io.requests(), 7, "ping, three lookups, three guards");
    assert_eq!(control.verify_from(&binding(), 1, 2).unwrap(), first);
    assert_eq!(io.requests(), 10, "three fresh guards, no new lookups");
    control.prepare_from(&binding(), 1, 3).unwrap();
    assert_eq!(io.requests(), 13);
    assert_eq!(io.switches(), 0);
    assert!(
        io.0.borrow()
            .writes
            .iter()
            .all(|packet| { !(packet[2] == 7 && matches!(packet[3] >> 4, 0 | 1)) })
    );
    control.write_once().unwrap();
    let state = io.0.borrow();
    assert_eq!(state.writes.len(), 14);
    assert_eq!(&state.writes.last().unwrap()[2..5], &[13, 0x1e, 2]);
    drop(state);
    assert_eq!(io.switches(), 1);
    assert!(!control.is_valid());
    assert!(control.write_once().is_err());
    assert_eq!(io.requests(), 14);
}

#[test]
fn fresh_identity_mismatch_invalidates_without_switching_or_reusing_cache() {
    let io = ControlIo::default();
    let mut control = io.session();
    control.verify_from(&binding(), 1, 2).unwrap();
    io.0.borrow_mut().unit = [0x87, 0x65, 0x43, 0x21];
    assert!(control.prepare_from(&binding(), 1, 2).is_err());
    assert!(!control.is_valid());
    let count = io.requests();
    io.0.borrow_mut().unit = [0x12, 0x34, 0x56, 0x78];
    assert!(control.verify_from(&binding(), 1, 2).is_err());
    assert!(control.write_once().is_err());
    assert_eq!(io.requests(), count);
    assert_eq!(io.switches(), 0);
}

#[test]
fn wrong_kind_or_fresh_channel_rejects_preparation_and_invalidates() {
    for wrong_kind in [true, false] {
        let io = ControlIo::default();
        let mut control = io.session();
        control.verify_from(&binding(), 1, 2).unwrap();
        if wrong_kind {
            io.0.borrow_mut().kind = 0;
        } else {
            io.0.borrow_mut().channel_index = 1;
        }
        assert!(control.prepare_from(&binding(), 1, 2).is_err());
        assert!(!control.is_valid());
        assert!(control.write_once().is_err());
        assert_eq!(io.switches(), 0);
    }
}

#[test]
fn invalid_source_target_capabilities_and_zero_identity_fail_closed() {
    for (source, target) in [(0, 2), (1, 1), (1, 4), (4, 1)] {
        let io = ControlIo::default();
        let mut control = io.session();
        assert!(control.prepare_from(&binding(), source, target).is_err());
        assert!(!control.is_valid());
        assert_eq!(io.switches(), 0);
    }
    for (unit, hosts, channel) in [
        ([0, 0, 0, 0], 3, 0),
        ([0x12, 0x34, 0x56, 0x78], 1, 0),
        ([0x12, 0x34, 0x56, 0x78], 0, 0),
        ([0x12, 0x34, 0x56, 0x78], 3, 3),
    ] {
        let io = ControlIo::default();
        {
            let mut state = io.0.borrow_mut();
            state.unit = unit;
            state.host_count = hosts;
            state.channel_index = channel;
        }
        let mut control = io.session();
        assert!(control.prepare_from(&binding(), 1, 2).is_err());
        assert!(!control.is_valid());
        assert_eq!(io.switches(), 0);
    }
}

#[test]
fn unsupported_feature_or_failed_query_permanently_discards_connection() {
    for failed_read in [true, false] {
        let io = ControlIo::default();
        if failed_read {
            io.0.borrow_mut().fail_next_read = true;
        } else {
            io.0.borrow_mut().change_host_index = 0;
        }
        let mut control = io.session();
        assert!(control.verify_from(&binding(), 1, 2).is_err());
        assert!(!control.is_valid());
        let count = io.requests();
        assert!(control.prepare_from(&binding(), 1, 2).is_err());
        assert_eq!(io.requests(), count);
        assert_eq!(io.switches(), 0);
    }
}

#[test]
fn failed_switch_is_consumed_and_never_retried() {
    let io = ControlIo::default();
    let mut control = io.session();
    control.prepare_from(&binding(), 1, 2).unwrap();
    io.0.borrow_mut().fail_switch = true;
    assert!(control.write_once().is_err());
    assert!(!control.is_valid());
    assert!(control.write_once().is_err());
    assert!(control.prepare_from(&binding(), 1, 2).is_err());
    assert_eq!(io.switches(), 1);
    assert_eq!(io.requests(), 8);
}

#[test]
fn explicit_invalidation_requires_new_connection_and_feature_discovery() {
    let old_io = ControlIo::default();
    let mut control = old_io.session();
    control.prepare_from(&binding(), 1, 2).unwrap();
    control.invalidate();
    assert!(control.write_once().is_err());
    assert!(control.verify_from(&binding(), 1, 2).is_err());
    assert_eq!(old_io.requests(), 7);
    let new_io = ControlIo::default();
    new_io.0.borrow_mut().change_host_index = 21;
    let mut reopened = new_io.session();
    reopened.prepare_from(&binding(), 1, 2).unwrap();
    reopened.write_once().unwrap();
    assert_eq!(new_io.requests(), 8);
    assert_eq!(new_io.0.borrow().writes.last().unwrap()[2], 21);
}

#[test]
fn later_readiness_check_clears_previous_preparation() {
    let io = ControlIo::default();
    let mut control = io.session();
    control.prepare_from(&binding(), 1, 2).unwrap();
    control.verify_from(&binding(), 1, 2).unwrap();
    assert!(control.write_once().is_err());
    assert_eq!(io.switches(), 0);
}

#[test]
fn diagnostic_probe_still_returns_full_read_only_information() {
    let io = ControlIo::default();
    let mut client = Client::new(io.clone(), 255, 17).unwrap();
    let caps = logitech::probe(&mut client).unwrap();
    assert_eq!(caps.protocol, "4.5");
    assert_eq!(caps.device_name, "Mouse");
    assert_eq!(caps.device_kind, 3);
    assert_eq!(caps.unit_id, "12345678");
    assert_eq!(caps.model_id, "B03400000000");
    assert_eq!(caps.advertised_transport_ids["bluetooth_le"], "B034");
    assert_eq!(caps.change_host_index, Some(13));
    assert_eq!(caps.host_count, Some(3));
    assert_eq!(caps.current_channel, Some(1));
    assert_eq!(io.requests(), 9);
    assert!(
        io.0.borrow()
            .writes
            .iter()
            .all(|packet| { !(packet[2] == 13 && packet[3] >> 4 == 1) })
    );
}
