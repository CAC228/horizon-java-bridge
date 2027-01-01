use relay_wire::{
    Error, MAX_FRAME, MAX_PAYLOAD, MAX_PEERS, ReceiveError, Receiver, Sender, WINDOW, position::*,
};

const ROUTE: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
fn accept(_: &str, _: &[u8]) -> Result<(), ()> {
    Ok(())
}

#[test]
fn golden_frame_matches_relay22_layout() {
    let mut tx = Sender::default();
    let sent = tx.issue(10, ROUTE, &[3, 4, 5]).unwrap();
    let mut expected = b"RE22\x00\x00\x00\x00\x00\x00\x00\x01".to_vec();
    expected.extend(ROUTE.as_bytes());
    expected.extend(b"\x00\x00\x00\x03\x03\x04\x05");
    assert_eq!(sent.bytes, expected);
    let ack = Receiver::default()
        .receive(&expected, |key, bytes| {
            assert_eq!(key, ROUTE);
            assert_eq!(bytes, &[3, 4, 5]);
            Ok::<_, ()>(())
        })
        .unwrap();
    assert_eq!(&ack, b"RA22\x00\x00\x00\x00\x00\x00\x00\x01");
    assert_eq!(tx.confirm(10, &ack), Ok(1));
}

#[test]
fn two_peers_independent_positions_and_order() {
    let mut tx = Sender::default();
    let mut a = Receiver::default();
    let mut b = Receiver::default();
    let one = tx.issue(22, ROUTE, b"a").unwrap();
    let two = tx.issue(23, ROUTE, b"b").unwrap();
    let three = tx.issue(22, ROUTE, b"c").unwrap();
    let first = a.receive(&one.bytes, accept).unwrap();
    let second = b.receive(&two.bytes, accept).unwrap();
    let third = a.receive(&three.bytes, accept).unwrap();
    assert_eq!(
        a.receive(&one.bytes, accept),
        Err(ReceiveError::Protocol(Error::Stale))
    );
    for ack in [second, third] {
        assert_eq!(tx.confirm(22, &ack), Err(Error::Receipt))
    }
    assert_eq!(tx.pending(22), 2);
    assert_eq!(tx.confirm(23, &second), Ok(2));
    assert_eq!(tx.confirm(22, &first), Ok(1));
    assert_eq!(tx.confirm(22, &first), Err(Error::Receipt));
    assert_eq!(tx.confirm(22, &third), Ok(3));
}

#[test]
fn rejected_packets_do_not_acknowledge_or_advance() {
    let mut rx = Receiver::default();
    let event = Sender::default().issue(10, ROUTE, &[42]).unwrap();
    for i in 0..event.bytes.len() {
        assert!(rx.receive(&event.bytes[..i], accept).is_err());
    }
    for i in [0, 11, 12, 76, 79] {
        let mut broken = event.bytes.clone();
        broken[i] = 0xff;
        if i == 11 {
            broken[i] = 0
        }
        assert!(rx.receive(&broken, accept).is_err());
    }
    let fail = rx.receive(&event.bytes, |_, _| Err("unregistered"));
    assert_eq!(fail, Err(ReceiveError::Delivery("unregistered")));
    assert!(rx.receive(&event.bytes, accept).is_ok());
}

#[test]
fn failed_send_and_disconnect_release_capacity() {
    let mut sender = Sender::default();
    for _ in 0..WINDOW {
        let _frame = sender.issue(0, ROUTE, &[]).unwrap();
    }
    assert_eq!(sender.issue(0, ROUTE, &[]).unwrap_err(), Error::WindowFull);
    sender.cancel(0, 1);
    let _next = sender.issue(0, ROUTE, &[]).unwrap();
    assert_eq!(sender.pending(0), WINDOW);
    for i in 1..MAX_PEERS {
        let _frame = sender.issue(i as u128, ROUTE, &[]).unwrap();
    }
    assert_eq!(
        sender.issue(9999, ROUTE, &[]).unwrap_err(),
        Error::PeerCapacity
    );
    sender.disconnect(0);
    assert!(sender.issue(9999, ROUTE, &[]).is_ok());
}

#[test]
fn lengths_and_route_keys_are_bounded() {
    let mut tx = Sender::default();
    let frame = tx.issue(31, ROUTE, &vec![0; MAX_PAYLOAD]).unwrap();
    assert_eq!(frame.bytes.len(), MAX_FRAME);
    assert!(Receiver::default().receive(&frame.bytes, accept).is_ok());
    assert!(
        Receiver::default()
            .receive(&vec![0; MAX_FRAME + 1], accept)
            .is_err()
    );
    assert_eq!(
        tx.issue(31, ROUTE, &vec![0; MAX_PAYLOAD + 1]).unwrap_err(),
        Error::Length
    );
    for bad in ["", "unknown", &"!".repeat(64), &"a".repeat(65)] {
        assert_eq!(tx.issue(31, bad, &[]).unwrap_err(), Error::Route);
    }
    assert_eq!(tx.pending(31), 1);
}

#[test]
fn coordinates_preserve_sign_and_field_boundaries() {
    for x in [-33554432, -1, 0, 1, 33554431] {
        for y in [-2048, -1, 0, 1, 2047] {
            for z in [-33554432, -1, 0, 1, 33554431] {
                let p = [x, y, z];
                assert_eq!(unpack_cell(pack_cell(p)), p);
            }
        }
    }
    assert_eq!(pack_cell([-1, -1, -1]), -1);
    assert_eq!(pack_cell([1, 2, 3]), (1i64 << 38) + (3 << 12) + 2);
}

#[test]
fn missing_receipt_stalls_only_that_peer_until_recovery() {
    let mut tx = Sender::default();
    let mut rx = Receiver::default();
    for i in 0..WINDOW {
        let frame = tx.issue(10, ROUTE, b"change").unwrap();
        let ack = rx.receive(&frame.bytes, accept).unwrap();
        if i > 0 {
            assert_eq!(tx.confirm(10, &ack), Err(Error::Receipt));
        }
    }
    assert_eq!(
        tx.issue(10, ROUTE, b"later").unwrap_err(),
        Error::WindowFull
    );
    let other = tx.issue(11, ROUTE, b"other").unwrap();
    let ack = Receiver::default().receive(&other.bytes, accept).unwrap();
    assert_eq!(tx.confirm(11, &ack), Ok(other.sequence));
    tx.disconnect(10);
    assert_eq!(tx.pending(10), 0);
    let fresh = tx.issue(10, ROUTE, b"state snapshot").unwrap();
    let ack = Receiver::default().receive(&fresh.bytes, accept).unwrap();
    assert_eq!(tx.confirm(10, &ack), Ok(fresh.sequence));
}
