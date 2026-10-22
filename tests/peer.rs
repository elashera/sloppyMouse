use sloppymouse::peer::{PeerLink, connect_pair};
use std::net::{SocketAddr, TcpListener};
use std::thread;
use std::time::Duration;

fn spare_address() -> SocketAddr {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
}

fn wait_for_listener(_address: SocketAddr) {
    // Do not probe by connecting (that consumes the only permitted accept), or
    // by rebinding (that races the real listener's bind).
    thread::sleep(Duration::from_millis(30));
}

fn pair() -> (PeerLink, PeerLink) {
    let address = spare_address();
    let responder = thread::spawn(move || connect_pair("b", "a", address, address, &[7; 32]));
    wait_for_listener(address);
    let initiator = connect_pair("a", "b", spare_address(), address, &[7; 32]).unwrap();
    (initiator, responder.join().unwrap().unwrap())
}

#[test]
fn encrypted_link_exchanges_bidirectional_bytes() {
    let (mut first, mut second) = pair();
    let worker = thread::spawn(move || {
        assert_eq!(second.exchange(b"response").unwrap(), b"request");
        assert_eq!(second.exchange(b"").unwrap(), vec![42; 4000]);
    });
    assert_eq!(first.exchange(b"request").unwrap(), b"response");
    assert_eq!(first.exchange(&[42; 4000]).unwrap(), b"");
    worker.join().unwrap();
}

#[test]
fn wrong_pair_secret_is_rejected() {
    let address = spare_address();
    let responder = thread::spawn(move || connect_pair("b", "a", address, address, &[7; 32]));
    wait_for_listener(address);
    assert!(connect_pair("a", "b", spare_address(), address, &[8; 32]).is_err());
    assert!(responder.join().unwrap().is_err());
}

#[test]
fn wrong_peer_identity_context_is_rejected() {
    let address = spare_address();
    let responder = thread::spawn(move || connect_pair("b", "a", address, address, &[7; 32]));
    wait_for_listener(address);
    assert!(connect_pair("a", "c", spare_address(), address, &[7; 32]).is_err());
    assert!(responder.join().unwrap().is_err());
}

#[test]
fn identical_identities_are_rejected_without_connecting() {
    let address = spare_address();
    assert!(connect_pair("a", "a", address, address, &[7; 32]).is_err());
}

#[test]
fn oversized_plaintext_poisoning_refuses_later_exchanges() {
    let (mut first, mut second) = pair();
    assert!(first.exchange(&[0; 4001]).is_err());
    assert!(first.exchange(b"later").is_err());
    assert!(second.exchange(b"reply").is_err());
    assert!(second.exchange(b"later").is_err());
}
