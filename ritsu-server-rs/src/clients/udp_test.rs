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

use std::net::UdpSocket;
use std::sync::Arc;
use std::thread;
use std::time;

// -----
// Test helpers.

// Setup & server lifecycle.

/// Initializes the test logger once across unit tests.
fn init_test_logger() {
    let _ = flexi_logger::Logger::try_with_str("trace")
        .unwrap()
        .log_to_stderr()
        .write_mode(flexi_logger::WriteMode::SupportCapture)
        .start();
}

/// Starts a UDP transport bound to an ephemeral loopback port and returns its control handle and address.
fn start_udp_transport() -> (UdpTransport, Box<dyn TransportControl>, SocketAddr) {
    let mut transport = UdpTransport::new(Ipv4Addr::LOCALHOST, 0);
    let control = transport.on_start().unwrap();
    let local_addr = transport
        .runtime
        .as_ref()
        .unwrap()
        .socket
        .local_addr()
        .unwrap();
    (transport, control, local_addr)
}

// Server drivers.

/// Polls until a single inbound message is decoded or a stop command terminates polling.
fn poll_next_message(transport: &mut UdpTransport) -> Option<Message> {
    let mut recv_msgs = Vec::new();
    loop {
        recv_msgs.clear();
        if !transport.poll(&mut recv_msgs).unwrap() {
            return None;
        }
        if !recv_msgs.is_empty() {
            assert_eq!(recv_msgs.len(), 1);
            return Some(recv_msgs.remove(0));
        }
    }
}

/// Enqueues outgoing messages and drives one poll cycle to flush them over the UDP socket.
fn flush_send(transport: &mut UdpTransport, control: &dyn TransportControl, msgs: Vec<Message>) {
    control.send_all(msgs).unwrap();
    let mut recv_msgs = Vec::new();
    assert!(transport.poll(&mut recv_msgs).unwrap());
    assert!(recv_msgs.is_empty());
}

// Server state inspection.

/// Returns the currently bound SocketAddr for the given client ID, if any.
fn bound_addr(transport: &UdpTransport, cid: u16) -> Option<SocketAddr> {
    transport
        .runtime
        .as_ref()
        .and_then(|rt| rt.sessions.get(&cid).copied())
}

// Client I/O & assertions.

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

// -----
// Tests.

// Normal session behavior.

#[test]
fn test_first_join_binds_session_and_same_sender_allowed() {
    init_test_logger();
    let (mut transport, control, server_addr) = start_udp_transport();
    let client_a = bind_client_socket();
    let addr_a = client_a.local_addr().unwrap();
    let cid = 1;

    // Initial JOIN binds the sender address to the client ID.
    send_message(&client_a, server_addr, MessageType::Join, 1, cid);
    let msg = poll_next_message(&mut transport).unwrap();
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
        let msg = poll_next_message(&mut transport).unwrap();
        assert_eq!(msg.mtype, mtype);
        assert_eq!(msg.mid, mid);
        assert_eq!(msg.cid, cid);
        assert_eq!(bound_addr(&transport, cid), Some(addr_a));
    }

    // Responses are delivered to the bound client address.
    let resp = Message::new(MessageType::Joined, 1, cid, None).unwrap();
    flush_send(&mut transport, control.as_ref(), vec![resp]);
    let received = recv_message(&client_a).unwrap();
    assert_eq!(received.mtype, MessageType::Joined);
    assert_eq!(received.mid, 1);
    assert_eq!(received.cid, cid);

    transport.on_shutdown();
}

#[test]
fn test_multiple_clients_sessions_are_isolated() {
    init_test_logger();
    let (mut transport, control, server_addr) = start_udp_transport();
    let client_a = bind_client_socket();
    let addr_a = client_a.local_addr().unwrap();
    let client_b = bind_client_socket();
    let addr_b = client_b.local_addr().unwrap();
    let cid_a = 1;
    let cid_b = 2;

    // Bind CID 1 to Client A and CID 2 to Client B.
    send_message(&client_a, server_addr, MessageType::Join, 1, cid_a);
    let msg_a = poll_next_message(&mut transport).unwrap();
    assert_eq!(msg_a.mtype, MessageType::Join);
    assert_eq!(msg_a.mid, 1);
    assert_eq!(msg_a.cid, cid_a);
    assert_eq!(bound_addr(&transport, cid_a), Some(addr_a));

    send_message(&client_b, server_addr, MessageType::Join, 1, cid_b);
    let msg_b = poll_next_message(&mut transport).unwrap();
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
        let msg = poll_next_message(&mut transport).unwrap();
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
        let msg = poll_next_message(&mut transport).unwrap();
        assert_eq!(msg.mtype, MessageType::Ready);
        assert_eq!(msg.mid, sentinel_mid);
        assert_eq!(msg.cid, cid_b);
        assert_eq!(bound_addr(&transport, cid_a), Some(addr_a));
        assert_eq!(bound_addr(&transport, cid_b), Some(addr_b));
    }

    // Responses are routed independently to each client's own socket.
    let resp_a = Message::new(MessageType::Ok, 5, cid_a, None).unwrap();
    let resp_b = Message::new(MessageType::Ok, 9, cid_b, None).unwrap();
    flush_send(&mut transport, control.as_ref(), vec![resp_a, resp_b]);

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

// Session protection & malformed input.

#[test]
fn test_unbound_non_join_dropped_without_binding_session() {
    init_test_logger();
    let (mut transport, control, server_addr) = start_udp_transport();
    let control: Arc<dyn TransportControl> = Arc::from(control);
    let client_a = bind_client_socket();
    let addr_a = client_a.local_addr().unwrap();
    let cid_a = 2;
    let cid_b = 3;

    // Non-JOIN messages for an unbound CID are dropped without binding; subsequent JOIN succeeds.
    for (mtype, mid) in [
        (MessageType::Ready, 1),
        (MessageType::Done, 2),
        (MessageType::Exit, 3),
    ] {
        send_message(&client_a, server_addr, mtype, mid, cid_a);
    }
    send_message(&client_a, server_addr, MessageType::Join, 4, cid_a);

    let msg = poll_next_message(&mut transport).unwrap();
    assert_eq!(msg.mtype, MessageType::Join);
    assert_eq!(msg.mid, 4);
    assert_eq!(msg.cid, cid_a);
    assert_eq!(bound_addr(&transport, cid_a), Some(addr_a));

    let resp = Message::new(MessageType::Joined, 4, cid_a, None).unwrap();
    flush_send(&mut transport, control.as_ref(), vec![resp]);
    let received = recv_message(&client_a).unwrap();
    assert_eq!(received.mtype, MessageType::Joined);
    assert_eq!(received.mid, 4);
    assert_eq!(received.cid, cid_a);

    // When only unbound non-JOIN packets arrive, polling keeps waiting until stop() wakes it.
    for (mtype, mid) in [
        (MessageType::Ready, 1),
        (MessageType::Done, 2),
        (MessageType::Exit, 3),
    ] {
        send_message(&client_a, server_addr, mtype, mid, cid_b);
    }
    let control_clone = Arc::clone(&control);
    let stopper = thread::spawn(move || {
        thread::sleep(time::Duration::from_millis(50));
        control_clone.stop();
    });

    let result = poll_next_message(&mut transport);
    stopper.join().unwrap();
    assert!(result.is_none());
    assert_eq!(bound_addr(&transport, cid_b), None);

    transport.on_shutdown();
}

#[test]
fn test_unexpected_sender_dropped_without_overwriting_session() {
    init_test_logger();
    let (mut transport, control, server_addr) = start_udp_transport();
    let client_a = bind_client_socket();
    let addr_a = client_a.local_addr().unwrap();
    let client_b = bind_client_socket();
    let cid = 1;

    // Bind CID 1 to Client A.
    send_message(&client_a, server_addr, MessageType::Join, 1, cid);
    let msg = poll_next_message(&mut transport).unwrap();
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
        let msg = poll_next_message(&mut transport).unwrap();
        assert_eq!(msg.mtype, MessageType::Ready);
        assert_eq!(msg.mid, sentinel_mid);
        assert_eq!(msg.cid, cid);
        assert_eq!(bound_addr(&transport, cid), Some(addr_a));
    }

    // Outgoing responses still go solely to Client A.
    let resp = Message::new(MessageType::Ok, 9, cid, None).unwrap();
    flush_send(&mut transport, control.as_ref(), vec![resp]);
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
    let (mut transport, control, server_addr) = start_udp_transport();
    let control: Arc<dyn TransportControl> = Arc::from(control);
    let client_a = bind_client_socket();
    let addr_a = client_a.local_addr().unwrap();
    let client_b = bind_client_socket();
    let cid = 1;

    // Bind CID 1 to Client A.
    send_message(&client_a, server_addr, MessageType::Join, 1, cid);
    let msg = poll_next_message(&mut transport).unwrap();
    assert_eq!(msg.mtype, MessageType::Join);
    assert_eq!(msg.mid, 1);
    assert_eq!(msg.cid, cid);
    assert_eq!(bound_addr(&transport, cid), Some(addr_a));

    // Only Client B sends spoofed packets; poll must keep waiting until stop() wakes it.
    send_message(&client_b, server_addr, MessageType::Join, 2, cid);
    send_message(&client_b, server_addr, MessageType::Ready, 3, cid);
    let control_clone = Arc::clone(&control);
    let stopper = thread::spawn(move || {
        thread::sleep(time::Duration::from_millis(50));
        control_clone.stop();
    });

    let result = poll_next_message(&mut transport);
    stopper.join().unwrap();
    assert!(result.is_none());
    assert_eq!(bound_addr(&transport, cid), Some(addr_a));

    transport.on_shutdown();
}

#[test]
fn test_malformed_packets_dropped_and_receive_continues() {
    init_test_logger();
    let (mut transport, control, server_addr) = start_udp_transport();
    let control: Arc<dyn TransportControl> = Arc::from(control);
    let client = bind_client_socket();
    let addr = client.local_addr().unwrap();
    let cid = 1;

    // Invalid UTF-8 and malformed format packets are dropped without stopping polling.
    client.send_to(&[0xFF, 0xFE], server_addr).unwrap();
    client.send_to(b"INVALID_MSG", server_addr).unwrap();
    send_message(&client, server_addr, MessageType::Join, 1, cid);

    let msg = poll_next_message(&mut transport).unwrap();
    assert_eq!(msg.mtype, MessageType::Join);
    assert_eq!(msg.mid, 1);
    assert_eq!(msg.cid, cid);
    assert_eq!(bound_addr(&transport, cid), Some(addr));

    // When only malformed packets arrive, polling keeps waiting until stop() wakes it.
    client.send_to(&[0xFF, 0xFE], server_addr).unwrap();
    client.send_to(b"INVALID_MSG", server_addr).unwrap();
    let control_clone = Arc::clone(&control);
    let stopper = thread::spawn(move || {
        thread::sleep(time::Duration::from_millis(50));
        control_clone.stop();
    });

    let result = poll_next_message(&mut transport);
    stopper.join().unwrap();
    assert!(result.is_none());
    assert_eq!(bound_addr(&transport, cid), Some(addr));

    transport.on_shutdown();
}

// Shutdown control.

#[test]
fn test_send_before_stop_flushes_response_and_stops_immediately() {
    init_test_logger();
    let (mut transport, control, server_addr) = start_udp_transport();
    let client = bind_client_socket();
    let addr = client.local_addr().unwrap();
    let cid = 1;

    // Bind CID 1 via initial JOIN.
    send_message(&client, server_addr, MessageType::Join, 1, cid);
    let msg = poll_next_message(&mut transport).unwrap();
    assert_eq!(msg.mtype, MessageType::Join);
    assert_eq!(msg.mid, 1);
    assert_eq!(msg.cid, cid);
    assert_eq!(bound_addr(&transport, cid), Some(addr));

    // Enqueue Send immediately followed by Stop and verify a single poll flushes then stops.
    let resp = Message::new(MessageType::Joined, 1, cid, None).unwrap();
    control.send_all(vec![resp]).unwrap();
    control.stop();

    let mut recv_msgs = Vec::new();
    let keep_running = transport.poll(&mut recv_msgs).unwrap();
    assert!(!keep_running);
    assert!(recv_msgs.is_empty());

    let received = recv_message(&client).unwrap();
    assert_eq!(received.mtype, MessageType::Joined);
    assert_eq!(received.mid, 1);
    assert_eq!(received.cid, cid);

    transport.on_shutdown();
}
