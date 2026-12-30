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

use ritsu_message::MessageType;
use ritsu_message::framing::encode_frame;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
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

/// Starts a TCP transport bound to an ephemeral loopback port and returns its control handle and address.
fn start_tcp_transport() -> (TcpTransport, Box<dyn TransportControl>, SocketAddr) {
    let mut transport = TcpTransport::new(Ipv4Addr::LOCALHOST, 0);
    let control = transport.on_start().unwrap();
    let local_addr = transport.local_addr.unwrap();
    (transport, control, local_addr)
}

// Server drivers.

/// Polls until at least one inbound message is decoded or a stop command terminates polling.
fn poll_until_messages(transport: &mut TcpTransport) -> Option<Vec<Message>> {
    let mut recv_msgs = Vec::new();
    loop {
        recv_msgs.clear();
        if !transport.poll(&mut recv_msgs).unwrap() {
            return None;
        }
        if !recv_msgs.is_empty() {
            return Some(recv_msgs);
        }
    }
}

/// Enqueues outgoing messages and drives one poll cycle to flush them over TCP.
fn flush_send(transport: &mut TcpTransport, control: &dyn TransportControl, msgs: Vec<Message>) {
    control.send_all(msgs).unwrap();
    let mut recv_msgs = Vec::new();
    assert!(transport.poll(&mut recv_msgs).unwrap());
    assert!(recv_msgs.is_empty());
}

/// Polls the transport until `rejected` observes EOF or connection reset, using a bounded stop timer.
fn poll_until_client_closed(
    transport: &mut TcpTransport,
    control: &Arc<dyn TransportControl>,
    rejected: &mut TcpStream,
) {
    rejected
        .set_read_timeout(Some(time::Duration::from_millis(20)))
        .unwrap();

    let cancelled = Arc::new(AtomicBool::new(false));
    let fired = Arc::new(AtomicBool::new(false));
    let cancelled_clone = Arc::clone(&cancelled);
    let fired_clone = Arc::clone(&fired);
    let control_clone = Arc::clone(control);
    let stopper = thread::spawn(move || {
        for _ in 0..150 {
            if cancelled_clone.load(Ordering::SeqCst) {
                return;
            }
            thread::sleep(time::Duration::from_millis(2));
        }
        if !cancelled_clone.load(Ordering::SeqCst) {
            fired_clone.store(true, Ordering::SeqCst);
            control_clone.stop();
        }
    });

    let mut recv_msgs = Vec::new();
    let mut buf = [0u8; 64];
    let mut closed = false;
    while !closed {
        recv_msgs.clear();
        if !transport.poll(&mut recv_msgs).unwrap() {
            break;
        }
        assert!(recv_msgs.is_empty());
        match rejected.read(&mut buf) {
            Ok(0) => closed = true,
            Ok(n) => panic!("expected EOF, read {} bytes: {:?}", n, &buf[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::ConnectionReset | io::ErrorKind::BrokenPipe
                ) =>
            {
                closed = true;
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) => {}
            Err(e) => panic!("expected EOF or reset, got error: {:?}", e),
        }
    }

    cancelled.store(true, Ordering::SeqCst);
    stopper.join().unwrap();
    // If the timer raced and enqueued a Stop right before cancel, drain that single Stop command.
    if closed && fired.load(Ordering::SeqCst) {
        let mut drained = Vec::new();
        let _ = transport.poll(&mut drained);
    }
    assert!(closed, "expected rejected connection to be closed");
}

// Client I/O & assertions.

/// Connects a blocking loopback TCP client with a short read timeout and TCP_NODELAY enabled.
fn connect_client(addr: SocketAddr) -> TcpStream {
    let stream = TcpStream::connect(addr).unwrap();
    stream.set_nodelay(true).unwrap();
    stream
        .set_read_timeout(Some(time::Duration::from_millis(300)))
        .unwrap();
    stream
}

/// Encodes and sends a single LF-delimited protocol frame over TCP.
fn send_frame(stream: &mut TcpStream, mtype: MessageType, mid: u8, cid: u16) {
    let msg = Message::new(mtype, mid, cid, None).unwrap();
    let frame = encode_frame(&msg).unwrap();
    stream.write_all(frame.as_bytes()).unwrap();
}

/// Reads a single LF-delimited message from a client stream.
fn recv_frame(stream: &mut TcpStream) -> Message {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let n = reader.read_line(&mut line).unwrap();
    assert!(n > 0, "expected frame, got EOF");
    assert!(line.ends_with('\n'), "expected LF terminator");
    Message::from_str(&line[..line.len() - 1]).unwrap()
}

/// Asserts that the server closed the client connection.
fn assert_client_eof(stream: &mut TcpStream) {
    let mut buf = [0u8; 64];
    match stream.read(&mut buf) {
        Ok(0) => {}
        Ok(n) => panic!("expected EOF, read {} bytes: {:?}", n, &buf[..n]),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::ConnectionReset | io::ErrorKind::BrokenPipe
            ) => {}
        Err(e) => panic!("expected EOF or reset, got error: {:?}", e),
    }
}

// -----
// Tests.

// Acceptor behavior.

#[test]
fn test_tcp_acceptor_sets_nodelay() {
    let listener = mio::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
    let addr = listener.local_addr().unwrap();
    let acceptor = TcpAcceptor { listener };
    let client = connect_client(addr);
    let expected_peer = client.local_addr().unwrap().to_string();

    // Retry briefly until the loopback connection becomes acceptable on the non-blocking listener.
    let mut accepted = None;
    for _ in 0..50 {
        match acceptor.accept() {
            Ok(pair) => {
                accepted = Some(pair);
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(time::Duration::from_millis(2));
            }
            Err(e) => panic!("unexpected accept error: {:?}", e),
        }
    }
    let (stream, peer_label) = accepted.expect("expected accepted TCP connection");
    assert!(stream.nodelay().unwrap());
    assert_eq!(peer_label, expected_peer);
}

// End-to-end transport scenarios.

#[test]
fn test_tcp_full_exchange_and_shutdown() {
    init_test_logger();
    let (mut transport, control, server_addr) = start_tcp_transport();
    let mut client = connect_client(server_addr);
    let cid = 1;

    // JOIN binds the session and receives JOINED.
    send_frame(&mut client, MessageType::Join, 1, cid);
    let msgs = poll_until_messages(&mut transport).unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].mtype, MessageType::Join);

    let joined = Message::new(MessageType::Joined, 1, cid, None).unwrap();
    flush_send(&mut transport, control.as_ref(), vec![joined]);
    let received = recv_frame(&mut client);
    assert_eq!(received.mtype, MessageType::Joined);
    assert_eq!(received.mid, 1);
    assert_eq!(received.cid, cid);

    // Exchange READY -> START -> DONE -> OK -> EXIT -> OK.
    for (req_type, req_mid, resp_type) in [
        (MessageType::Ready, 2, MessageType::Start),
        (MessageType::Done, 3, MessageType::Ok),
        (MessageType::Exit, 4, MessageType::Ok),
    ] {
        send_frame(&mut client, req_type, req_mid, cid);
        let msgs = poll_until_messages(&mut transport).unwrap();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].mtype, req_type);
        assert_eq!(msgs[0].mid, req_mid);
        assert_eq!(msgs[0].cid, cid);

        let resp = Message::new(resp_type, req_mid, cid, None).unwrap();
        flush_send(&mut transport, control.as_ref(), vec![resp]);
        let received = recv_frame(&mut client);
        assert_eq!(received.mtype, resp_type);
        assert_eq!(received.mid, req_mid);
        assert_eq!(received.cid, cid);
    }

    // Connection stays open after EXIT -> OK until the client or server shuts down.
    let mut peek_buf = [0u8; 8];
    let read_res = client.read(&mut peek_buf);
    assert!(
        matches!(
            read_res,
            Err(ref e) if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock)
        ),
        "expected connection to remain open after EXIT OK, got {:?}",
        read_res
    );

    // Shutdown drops runtime state and closes accepted client streams.
    transport.on_shutdown();
    assert!(transport.runtime.is_none());
    assert!(transport.local_addr.is_none());
    assert_client_eof(&mut client);
}

#[test]
fn test_tcp_multiple_clients_isolated_and_duplicate_join_rejected() {
    init_test_logger();
    let (mut transport, control, server_addr) = start_tcp_transport();
    let control: Arc<dyn TransportControl> = Arc::from(control);
    let mut client_a = connect_client(server_addr);
    let mut client_b = connect_client(server_addr);

    send_frame(&mut client_a, MessageType::Join, 1, 1);
    assert_eq!(poll_until_messages(&mut transport).unwrap().len(), 1);
    send_frame(&mut client_b, MessageType::Join, 1, 2);
    assert_eq!(poll_until_messages(&mut transport).unwrap().len(), 1);

    // Duplicate JOIN for CID 1 from an intruder is closed without disrupting client A or B.
    let mut intruder = connect_client(server_addr);
    send_frame(&mut intruder, MessageType::Join, 2, 1);
    poll_until_client_closed(&mut transport, &control, &mut intruder);

    // Responses are routed independently to each legitimate client socket.
    let resp_a = Message::new(MessageType::Joined, 1, 1, None).unwrap();
    let resp_b = Message::new(MessageType::Joined, 1, 2, None).unwrap();
    flush_send(&mut transport, control.as_ref(), vec![resp_a, resp_b]);

    let received_a = recv_frame(&mut client_a);
    assert_eq!(received_a.mtype, MessageType::Joined);
    assert_eq!(received_a.cid, 1);
    let received_b = recv_frame(&mut client_b);
    assert_eq!(received_b.mtype, MessageType::Joined);
    assert_eq!(received_b.cid, 2);

    // Confirm both legitimate clients can continue sending messages after intruder rejection.
    send_frame(&mut client_a, MessageType::Ready, 3, 1);
    let msgs = poll_until_messages(&mut transport).unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].cid, 1);
    assert_eq!(msgs[0].mid, 3);

    send_frame(&mut client_b, MessageType::Ready, 4, 2);
    let msgs = poll_until_messages(&mut transport).unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].cid, 2);
    assert_eq!(msgs[0].mid, 4);

    transport.on_shutdown();
}

#[test]
fn test_tcp_fragmented_coalesced_malformed_and_send_before_stop() {
    init_test_logger();
    let (mut transport, control, server_addr) = start_tcp_transport();
    let control: Arc<dyn TransportControl> = Arc::from(control);
    let mut client = connect_client(server_addr);

    // Coalesce JOIN and the prefix of READY into a single TCP write.
    let join = encode_frame(&Message::new(MessageType::Join, 1, 1, None).unwrap()).unwrap();
    let ready = encode_frame(&Message::new(MessageType::Ready, 2, 1, None).unwrap()).unwrap();
    let (ready_part1, ready_part2) = ready.split_at(ready.len() / 2);
    let mut first_chunk = String::new();
    first_chunk.push_str(&join);
    first_chunk.push_str(ready_part1);
    client.write_all(first_chunk.as_bytes()).unwrap();

    let msgs = poll_until_messages(&mut transport).unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].mtype, MessageType::Join);

    client.write_all(ready_part2.as_bytes()).unwrap();
    let msgs = poll_until_messages(&mut transport).unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].mtype, MessageType::Ready);

    // Malformed CRLF frame on a separate connection triggers immediate disconnect.
    let mut bad_client = connect_client(server_addr);
    bad_client.write_all(b"JOIN@1:002\r\n").unwrap();
    poll_until_client_closed(&mut transport, &control, &mut bad_client);

    // Send followed immediately by Stop flushes the frame and exits the poll loop.
    let resp = Message::new(MessageType::Start, 2, 1, None).unwrap();
    control.send_all(vec![resp]).unwrap();
    control.stop();

    let mut recv_msgs = Vec::new();
    let keep_running = transport.poll(&mut recv_msgs).unwrap();
    assert!(!keep_running);
    assert!(recv_msgs.is_empty());

    let received = recv_frame(&mut client);
    assert_eq!(received.mtype, MessageType::Start);
    assert_eq!(received.mid, 2);
    assert_eq!(received.cid, 1);

    transport.on_shutdown();
}
