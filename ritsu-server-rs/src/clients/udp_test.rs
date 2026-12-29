// Copyright 2026 Naoyuki Kawano
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
// =============================================================================
#[cfg(test)]
use super::*;

use std::thread;

// -----
// Test helpers.

/// Initializes the test logger once across unit tests.
fn init_test_logger() {
    let _ = flexi_logger::Logger::try_with_str("trace")
        .unwrap()
        .log_to_stderr()
        .write_mode(flexi_logger::WriteMode::SupportCapture)
        .start();
}

/// Starts a UDP transport bound to an ephemeral loopback port and returns its address.
fn start_udp_transport() -> (UdpTransport, SocketAddr) {
    let transport = UdpTransport::new(Ipv4Addr::LOCALHOST, 0);
    transport.on_start().unwrap();
    let local_addr = transport
        .rx_socket
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .local_addr()
        .unwrap();
    (transport, local_addr)
}

/// Binds a client UDP socket to an ephemeral loopback port with a short read timeout.
fn bind_client_socket() -> UdpSocket {
    let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    sock.set_read_timeout(Some(time::Duration::from_millis(200)))
        .unwrap();
    sock
}

/// Serializes and sends a protocol message over UDP to the target address.
fn send_message(sock: &UdpSocket, target: SocketAddr, mtype: MessageType, mid: u8, cid: u16) {
    let msg = Message::new(mtype, mid, cid, None).unwrap();
    let payload = msg.to_str().unwrap();
    sock.send_to(payload.as_bytes(), target).unwrap();
}

/// Receives and parses a single UDP message, returning None on read timeout.
fn recv_message(sock: &UdpSocket) -> Option<Message> {
    let mut buf = [0u8; MESSAGE_LEN_MAX];
    match sock.recv_from(&mut buf) {
        Ok((len, _)) => {
            let text = str::from_utf8(&buf[..len]).unwrap();
            Some(Message::from_str(text).unwrap())
        }
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
            ) =>
        {
            None
        }
        Err(e) => panic!("unexpected UDP receive error: {:?}", e),
    }
}

/// Returns the currently bound SocketAddr for the given client ID, if any.
fn bound_addr(transport: &UdpTransport, cid: u16) -> Option<SocketAddr> {
    transport.sessions.lock().unwrap().get(&cid).copied()
}

// -----
// Tests.

#[test]
fn test_first_join_binds_session_and_same_sender_allowed() {
    init_test_logger();
    let (transport, server_addr) = start_udp_transport();
    let client_a = bind_client_socket();
    let addr_a = client_a.local_addr().unwrap();
    let stop_flag = Arc::new(AtomicBool::new(false));
    let cid = 1;

    // Initial JOIN binds the sender address to the client ID.
    send_message(&client_a, server_addr, MessageType::Join, 1, cid);
    let msg = transport.receive(&stop_flag).unwrap().unwrap();
    assert_eq!(msg.mtype, MessageType::Join);
    assert_eq!(msg.mid, 1);
    assert_eq!(msg.cid, cid);
    assert_eq!(bound_addr(&transport, cid), Some(addr_a));

    // All subsequent client message types from the same sender are accepted.
    for (mtype, mid) in [
        (MessageType::Join, 1),
        (MessageType::Ready, 2),
        (MessageType::Done, 3),
        (MessageType::Exit, 4),
    ] {
        send_message(&client_a, server_addr, mtype, mid, cid);
        let msg = transport.receive(&stop_flag).unwrap().unwrap();
        assert_eq!(msg.mtype, mtype);
        assert_eq!(msg.mid, mid);
        assert_eq!(msg.cid, cid);
        assert_eq!(bound_addr(&transport, cid), Some(addr_a));
    }

    // Responses are delivered to the bound client address.
    let resp = Message::new(MessageType::Joined, 1, cid, None).unwrap();
    transport.send_all(vec![resp]).unwrap();
    let received = recv_message(&client_a).unwrap();
    assert_eq!(received.mtype, MessageType::Joined);
    assert_eq!(received.mid, 1);
    assert_eq!(received.cid, cid);

    transport.on_shutdown();
}

#[test]
fn test_unexpected_sender_dropped_without_overwriting_session() {
    init_test_logger();
    let (transport, server_addr) = start_udp_transport();
    let client_a = bind_client_socket();
    let addr_a = client_a.local_addr().unwrap();
    let client_b = bind_client_socket();
    let stop_flag = Arc::new(AtomicBool::new(false));
    let cid = 1;

    // Bind CID 1 to Client A.
    send_message(&client_a, server_addr, MessageType::Join, 1, cid);
    let msg = transport.receive(&stop_flag).unwrap().unwrap();
    assert_eq!(msg.mtype, MessageType::Join);
    assert_eq!(msg.mid, 1);
    assert_eq!(msg.cid, cid);
    assert_eq!(bound_addr(&transport, cid), Some(addr_a));

    // Spoofed messages of all client types from Client B are dropped without overwriting the binding.
    for (spoof_type, spoof_mid, sentinel_mid) in [
        (MessageType::Join, 2, 6),
        (MessageType::Ready, 3, 7),
        (MessageType::Done, 4, 8),
        (MessageType::Exit, 5, 9),
    ] {
        send_message(&client_b, server_addr, spoof_type, spoof_mid, cid);
        send_message(
            &client_a,
            server_addr,
            MessageType::Ready,
            sentinel_mid,
            cid,
        );
        let msg = transport.receive(&stop_flag).unwrap().unwrap();
        assert_eq!(msg.mtype, MessageType::Ready);
        assert_eq!(msg.mid, sentinel_mid);
        assert_eq!(msg.cid, cid);
        assert_eq!(bound_addr(&transport, cid), Some(addr_a));
    }

    // Outgoing responses still go solely to Client A.
    let resp = Message::new(MessageType::Ok, 9, cid, None).unwrap();
    transport.send_all(vec![resp]).unwrap();
    let received_a = recv_message(&client_a).unwrap();
    assert_eq!(received_a.mtype, MessageType::Ok);
    assert_eq!(received_a.mid, 9);
    assert_eq!(received_a.cid, cid);
    assert!(recv_message(&client_b).is_none());

    transport.on_shutdown();
}

#[test]
fn test_unexpected_sender_only_continues_waiting_until_stop() {
    init_test_logger();
    let (transport, server_addr) = start_udp_transport();
    let client_a = bind_client_socket();
    let addr_a = client_a.local_addr().unwrap();
    let client_b = bind_client_socket();
    let stop_flag = Arc::new(AtomicBool::new(false));
    let cid = 1;

    // Bind CID 1 to Client A.
    send_message(&client_a, server_addr, MessageType::Join, 1, cid);
    let msg = transport.receive(&stop_flag).unwrap().unwrap();
    assert_eq!(msg.mtype, MessageType::Join);
    assert_eq!(msg.mid, 1);
    assert_eq!(msg.cid, cid);
    assert_eq!(bound_addr(&transport, cid), Some(addr_a));

    // Only Client B sends spoofed packets; receive must keep waiting until stop_flag is set.
    send_message(&client_b, server_addr, MessageType::Join, 2, cid);
    send_message(&client_b, server_addr, MessageType::Ready, 3, cid);
    let stop_flag_clone = Arc::clone(&stop_flag);
    let stopper = thread::spawn(move || {
        thread::sleep(time::Duration::from_millis(50));
        stop_flag_clone.store(true, Ordering::Relaxed);
    });

    let result = transport.receive(&stop_flag).unwrap();
    stopper.join().unwrap();
    assert!(result.is_none());
    assert_eq!(bound_addr(&transport, cid), Some(addr_a));

    transport.on_shutdown();
}

#[test]
fn test_unbound_non_join_passes_without_binding_session() {
    init_test_logger();
    let (transport, server_addr) = start_udp_transport();
    let client_a = bind_client_socket();
    let addr_a = client_a.local_addr().unwrap();
    let stop_flag = Arc::new(AtomicBool::new(false));
    let cid = 2;

    // Non-JOIN messages for an unbound CID pass through without creating a session entry.
    for (mtype, mid) in [
        (MessageType::Ready, 1),
        (MessageType::Done, 2),
        (MessageType::Exit, 3),
    ] {
        send_message(&client_a, server_addr, mtype, mid, cid);
        let msg = transport.receive(&stop_flag).unwrap().unwrap();
        assert_eq!(msg.mtype, mtype);
        assert_eq!(msg.mid, mid);
        assert_eq!(msg.cid, cid);
        assert_eq!(bound_addr(&transport, cid), None);
    }

    // Subsequent JOIN creates the session binding.
    send_message(&client_a, server_addr, MessageType::Join, 4, cid);
    let msg = transport.receive(&stop_flag).unwrap().unwrap();
    assert_eq!(msg.mtype, MessageType::Join);
    assert_eq!(msg.mid, 4);
    assert_eq!(msg.cid, cid);
    assert_eq!(bound_addr(&transport, cid), Some(addr_a));

    transport.on_shutdown();
}

#[test]
fn test_multiple_clients_sessions_are_isolated() {
    init_test_logger();
    let (transport, server_addr) = start_udp_transport();
    let client_a = bind_client_socket();
    let addr_a = client_a.local_addr().unwrap();
    let client_b = bind_client_socket();
    let addr_b = client_b.local_addr().unwrap();
    let stop_flag = Arc::new(AtomicBool::new(false));
    let cid_a = 1;
    let cid_b = 2;

    // Bind CID 1 to Client A and CID 2 to Client B.
    send_message(&client_a, server_addr, MessageType::Join, 1, cid_a);
    let msg_a = transport.receive(&stop_flag).unwrap().unwrap();
    assert_eq!(msg_a.mtype, MessageType::Join);
    assert_eq!(msg_a.mid, 1);
    assert_eq!(msg_a.cid, cid_a);
    assert_eq!(bound_addr(&transport, cid_a), Some(addr_a));

    send_message(&client_b, server_addr, MessageType::Join, 1, cid_b);
    let msg_b = transport.receive(&stop_flag).unwrap().unwrap();
    assert_eq!(msg_b.mtype, MessageType::Join);
    assert_eq!(msg_b.mid, 1);
    assert_eq!(msg_b.cid, cid_b);
    assert_eq!(bound_addr(&transport, cid_b), Some(addr_b));

    // Cross-CID spoofing from Client B targeting CID 1 is dropped.
    for (spoof_type, spoof_mid, sentinel_mid) in
        [(MessageType::Join, 2, 4), (MessageType::Ready, 3, 5)]
    {
        send_message(&client_b, server_addr, spoof_type, spoof_mid, cid_a);
        send_message(
            &client_a,
            server_addr,
            MessageType::Ready,
            sentinel_mid,
            cid_a,
        );
        let msg = transport.receive(&stop_flag).unwrap().unwrap();
        assert_eq!(msg.mtype, MessageType::Ready);
        assert_eq!(msg.mid, sentinel_mid);
        assert_eq!(msg.cid, cid_a);
        assert_eq!(bound_addr(&transport, cid_a), Some(addr_a));
        assert_eq!(bound_addr(&transport, cid_b), Some(addr_b));
    }

    // Cross-CID spoofing from Client A targeting CID 2 is dropped.
    for (spoof_type, spoof_mid, sentinel_mid) in
        [(MessageType::Join, 6, 8), (MessageType::Ready, 7, 9)]
    {
        send_message(&client_a, server_addr, spoof_type, spoof_mid, cid_b);
        send_message(
            &client_b,
            server_addr,
            MessageType::Ready,
            sentinel_mid,
            cid_b,
        );
        let msg = transport.receive(&stop_flag).unwrap().unwrap();
        assert_eq!(msg.mtype, MessageType::Ready);
        assert_eq!(msg.mid, sentinel_mid);
        assert_eq!(msg.cid, cid_b);
        assert_eq!(bound_addr(&transport, cid_a), Some(addr_a));
        assert_eq!(bound_addr(&transport, cid_b), Some(addr_b));
    }

    // Responses are routed independently to each client's own socket.
    let resp_a = Message::new(MessageType::Ok, 5, cid_a, None).unwrap();
    let resp_b = Message::new(MessageType::Ok, 9, cid_b, None).unwrap();
    transport.send_all(vec![resp_a, resp_b]).unwrap();

    let received_a = recv_message(&client_a).unwrap();
    assert_eq!(received_a.mtype, MessageType::Ok);
    assert_eq!(received_a.mid, 5);
    assert_eq!(received_a.cid, cid_a);

    let received_b = recv_message(&client_b).unwrap();
    assert_eq!(received_b.mtype, MessageType::Ok);
    assert_eq!(received_b.mid, 9);
    assert_eq!(received_b.cid, cid_b);

    transport.on_shutdown();
}
