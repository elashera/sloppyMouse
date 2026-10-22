use sloppymouse::hidpp::{Reply, classify, frame};
#[test]
fn dynamic_feature_request_and_zero_based_host_are_encoded() {
    assert_eq!(
        frame(0x10, 0xff, 0, 0, 1, &[0x18, 0x14, 0]).unwrap(),
        [0x10, 0xff, 0, 1, 0x18, 0x14, 0]
    );
    let f = frame(0x11, 0xff, 9, 1, 3, &[2]).unwrap();
    assert_eq!(&f[..5], &[0x11, 0xff, 9, 0x13, 2]);
    assert_eq!(f.len(), 20);
    assert!(f[5..].iter().all(|b| *b == 0));
}
#[test]
fn reply_must_match_device_feature_function_and_tag() {
    let r = [0x10, 0xff, 9, 0x13, 3, 0, 0];
    assert_eq!(classify(&r, 0xff, 9, 1, 3), Reply::Data(vec![3, 0, 0]));
    for (d, f, n, t) in [
        (1, 9, 1, 3),
        (0xff, 8, 1, 3),
        (0xff, 9, 0, 3),
        (0xff, 9, 1, 2),
    ] {
        assert_eq!(classify(&r, d, f, n, t), Reply::Ignore);
    }
    assert_eq!(classify(&r[..5], 0xff, 9, 1, 3), Reply::Ignore);
    assert_eq!(
        classify(&[0x10, 0xff, 0xff, 9, 0x13, 7, 0], 0xff, 9, 1, 3),
        Reply::Error(7)
    );
    assert_eq!(
        classify(&[0x10, 1, 0x8f, 9, 0x13, 7, 0], 0xff, 9, 1, 3),
        Reply::Ignore
    );
}
#[test]
fn invalid_packets_cannot_be_constructed() {
    assert!(frame(0x12, 0xff, 0, 0, 1, &[]).is_err());
    assert!(frame(0x10, 0xff, 0, 0, 1, &[0; 4]).is_err());
    assert!(frame(0x11, 0xff, 0, 16, 1, &[]).is_err());
    assert!(frame(0x11, 0xff, 0, 1, 0, &[]).is_err());
}
