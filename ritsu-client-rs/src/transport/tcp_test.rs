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

use ritsu_message::framing::{DecodeStatus, StreamDecoder, encode_frame};
use ritsu_message::{Message, MessageType};

use crate::transport::{ClientTransport, SendOutcome};

use std::io::{self, Read, Write};
use std::net::TcpListener;
use std::time::Duration;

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

/// Connects a `TcpTransport` to a local loopback listener on the same thread.
fn connect_tcp_pair() -> (TcpTransport, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let transport = TcpTransport::connect("127.0.0.1", port, 1.0).unwrap();
    let (peer, _) = listener.accept().unwrap();
    peer.set_read_timeout(Some(Duration::from_millis(200)))
        .unwrap();
    (transport, peer)
}

/// Returns an unused loopback port by binding and immediately dropping an ephemeral TCP listener.
fn unused_tcp_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

/// Encodes and writes one LF-terminated message frame to `stream`.
fn write_frame(stream: &mut TcpStream, msg: &Message) {
    let frame = encode_frame(msg).unwrap();
    stream.write_all(frame.as_bytes()).unwrap();
    stream.flush().unwrap();
}

/// Reads and decodes one LF-terminated message frame from `stream`.
fn read_frame(stream: &mut TcpStream) -> Message {
    let mut decoder = StreamDecoder::new();
    let mut buf = [0u8; 1024];
    loop {
        let n = stream.read(&mut buf).unwrap();
        assert!(n > 0, "unexpected EOF while reading frame");
        let (consumed, status) = decoder.decode_step(&buf[..n]);
        assert_eq!(
            consumed, n,
            "unexpected trailing bytes in single-frame read"
        );
        if let DecodeStatus::Message(msg) = status.unwrap() {
            return msg;
        }
    }
}

// -----
// Tests.

// Socket option tests.

#[test]
fn test_connect_tcp_stream_enables_nodelay() {
    init_test_logger();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let stream = connect_tcp_stream("127.0.0.1", port, 1.0).unwrap();
    let (_peer, _) = listener.accept().unwrap();

    assert!(stream.nodelay().unwrap());
}

// Real TCP exchange tests.

#[test]
fn test_tcp_exchange_round_trip() {
    init_test_logger();

    // Setup connected loopback pair and pre-write server reply.
    let (mut transport, mut peer) = connect_tcp_pair();
    let req = Message::new(MessageType::Join, 1, 7, None).unwrap();
    let reply = Message::new(MessageType::Joined, 1, 7, None).unwrap();
    write_frame(&mut peer, &reply);

    // Send request and inspect response and received frame.
    let outcome = transport.send_request(&req, 1.0, 0);
    match outcome {
        SendOutcome::Response(actual) => {
            assert_eq!(actual.mtype, MessageType::Joined);
            assert_eq!(actual.mid, 1);
            assert_eq!(actual.cid, 7);
        }
        other => panic!("expected Response, got {other:?}"),
    }
    let received = read_frame(&mut peer);
    assert_eq!(received.mtype, MessageType::Join);
    assert_eq!(received.mid, 1);
    assert_eq!(received.cid, 7);
}

#[test]
fn test_tcp_eof_returns_failed_with_close() {
    init_test_logger();

    let (mut transport, peer) = connect_tcp_pair();
    drop(peer);
    let req = Message::new(MessageType::Ready, 1, 1, None).unwrap();

    let outcome = transport.send_request(&req, 0.5, 0);
    assert!(matches!(
        outcome,
        SendOutcome::Failed {
            close_transport: true
        }
    ));
}

#[test]
fn test_tcp_timeout_returns_failed_with_close() {
    init_test_logger();

    // Keep peer silent while passing non-zero retry_count.
    let (mut transport, mut peer) = connect_tcp_pair();
    let req = Message::new(MessageType::Ready, 2, 1, None).unwrap();

    // Send request expecting immediate timeout failure without retransmission.
    let outcome = transport.send_request(&req, 0.05, 2);
    assert!(matches!(
        outcome,
        SendOutcome::Failed {
            close_transport: true
        }
    ));

    // Confirm exactly one request frame arrived and no retransmission followed.
    let received = read_frame(&mut peer);
    assert_eq!(received.mtype, MessageType::Ready);
    let mut buf = [0u8; 64];
    let err = peer.read(&mut buf).unwrap_err();
    assert!(matches!(
        err.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    ));
}

// Connection failure tests.

#[test]
fn test_tcp_connect_failure_and_invalid_timeout() {
    init_test_logger();

    let unbound_port = unused_tcp_port();
    assert!(TcpTransport::connect("127.0.0.1", unbound_port, 0.2).is_err());

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let bound_port = listener.local_addr().unwrap().port();
    assert!(TcpTransport::connect("127.0.0.1", bound_port, 0.0).is_err());
}
