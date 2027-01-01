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

use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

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

/// Declarative UDP datagram sent by the mock responder.
enum MockDatagram {
    /// Reply copying the incoming request's `mid` and `cid`.
    Auto(MessageType),
    /// Reply with an explicit message body and IDs.
    Exact(Message),
    /// Raw bytes sent verbatim (for malformed or invalid UTF-8 cases).
    Raw(Vec<u8>),
}

/// One step of a declarative UDP mock script.
struct UdpReplyStep {
    delay: Duration,
    datagrams: Vec<MockDatagram>,
}

impl UdpReplyStep {
    /// Creates a reply step that sends `datagrams` after waiting `delay`.
    fn new(delay: Duration, datagrams: Vec<MockDatagram>) -> Self {
        Self { delay, datagrams }
    }
}

/// Starts a UDP mock responder that replays `steps` and collects all received requests.
fn start_udp_mock(
    sock: UdpSocket,
    steps: Vec<UdpReplyStep>,
) -> (Arc<Mutex<Vec<Message>>>, JoinHandle<()>) {
    sock.set_read_timeout(Some(Duration::from_millis(200)))
        .expect("failed to set mock UDP read timeout");
    let received = Arc::new(Mutex::new(Vec::new()));
    let received_clone = Arc::clone(&received);

    let handle = thread::spawn(move || {
        let mut buf = [0u8; MESSAGE_LEN_MAX];

        // Execute each scripted reply step in order.
        for step in steps {
            let Ok((size, addr)) = sock.recv_from(&mut buf) else {
                break;
            };
            let req = Message::from_str(str::from_utf8(&buf[..size]).unwrap()).unwrap();
            let req_mid = req.mid;
            let req_cid = req.cid;
            received_clone.lock().unwrap().push(req);

            if !step.delay.is_zero() {
                thread::sleep(step.delay);
            }

            for datagram in step.datagrams {
                let bytes = match datagram {
                    MockDatagram::Auto(mtype) => Message::new(mtype, req_mid, req_cid, None)
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .into_bytes(),
                    MockDatagram::Exact(msg) => msg.to_str().unwrap().into_bytes(),
                    MockDatagram::Raw(raw) => raw,
                };
                let _ = sock.send_to(&bytes, addr);
            }
        }

        // Drain any remaining retransmitted requests without blocking.
        if sock.set_nonblocking(true).is_ok() {
            while let Ok((size, _)) = sock.recv_from(&mut buf) {
                let req = Message::from_str(str::from_utf8(&buf[..size]).unwrap()).unwrap();
                received_clone.lock().unwrap().push(req);
            }
            let _ = sock.set_nonblocking(false);
        }
    });

    (received, handle)
}

/// Builds a client request message with no extras.
fn make_request(mtype: MessageType, mid: u8, cid: u16) -> Message {
    Message::new(mtype, mid, cid, None).unwrap()
}

// -----
// Tests.

// Normal round-trip.

#[test]
fn test_udp_send_request_ok() {
    init_test_logger();

    // Setup mock server and client transport.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let steps = vec![UdpReplyStep::new(
        Duration::ZERO,
        vec![MockDatagram::Auto(MessageType::Start)],
    )];
    let (received, server) = start_udp_mock(sock, steps);
    let mut transport = UdpTransport::connect("127.0.0.1", port).unwrap();
    let request = make_request(MessageType::Ready, 1, 7);

    // Send request and wait for response.
    let outcome = transport.send_request(&request, 0.2, 2);
    server.join().unwrap();

    // Verify response and recorded request count.
    match outcome {
        SendOutcome::Response(resp) => {
            assert_eq!(resp.mtype, MessageType::Start);
            assert_eq!(resp.mid, 1);
            assert_eq!(resp.cid, 7);
        }
        other => panic!("expected Response, got {other:?}"),
    }
    let recorded = received.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].mtype, MessageType::Ready);
}

// Retransmission behavior.

#[test]
fn test_udp_retransmit_recovers_on_delayed_reply() {
    init_test_logger();

    // Setup mock reply delayed beyond the first attempt timeout.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let timeout_sec = 0.030;
    let steps = vec![UdpReplyStep::new(
        Duration::from_secs_f64(timeout_sec + 0.030),
        vec![MockDatagram::Auto(MessageType::Start)],
    )];
    let (received, server) = start_udp_mock(sock, steps);
    let mut transport = UdpTransport::connect("127.0.0.1", port).unwrap();
    let request = make_request(MessageType::Ready, 2, 1);

    // Send request expecting retransmission before the delayed reply arrives.
    let outcome = transport.send_request(&request, timeout_sec, 3);
    server.join().unwrap();

    // Verify eventual success after at least one retry.
    match outcome {
        SendOutcome::Response(resp) => assert_eq!(resp.mtype, MessageType::Start),
        other => panic!("expected Response, got {other:?}"),
    }
    let recorded = received.lock().unwrap();
    assert!(recorded.len() > 1);
    assert!(recorded.iter().all(|m| m.mtype == MessageType::Ready));
}

#[test]
fn test_udp_retransmit_exhausted_returns_failed_without_closing() {
    init_test_logger();

    // Add a 100ms margin past total retry duration so the mock responds after all attempts expire.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let timeout_sec = 0.030;
    let retry_count = 2;
    let delay = Duration::from_secs_f64(timeout_sec * (retry_count as f64 + 1.0) + 0.100);
    let steps = vec![UdpReplyStep::new(
        delay,
        vec![MockDatagram::Auto(MessageType::Start)],
    )];
    let (received, server) = start_udp_mock(sock, steps);
    let mut transport = UdpTransport::connect("127.0.0.1", port).unwrap();
    let request = make_request(MessageType::Ready, 3, 1);

    // Send request until retries are exhausted.
    let outcome = transport.send_request(&request, timeout_sec, retry_count);
    server.join().unwrap();

    // Verify failure without closing and exact attempt count.
    assert!(matches!(
        outcome,
        SendOutcome::Failed {
            close_transport: false
        }
    ));
    let recorded = received.lock().unwrap();
    assert_eq!(recorded.len(), (1 + retry_count) as usize);
    assert!(recorded.iter().all(|m| m.mtype == MessageType::Ready));
}

// Datagram filtering and error handling.

#[test]
fn test_udp_discards_mismatched_mid_and_cid() {
    init_test_logger();

    // Script mismatched MID, mismatched CID, and finally the matching response.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let steps = vec![UdpReplyStep::new(
        Duration::ZERO,
        vec![
            MockDatagram::Exact(make_request(MessageType::Start, 9, 10)),
            MockDatagram::Exact(make_request(MessageType::Start, 2, 99)),
            MockDatagram::Exact(make_request(MessageType::Start, 2, 10)),
        ],
    )];
    let (received, server) = start_udp_mock(sock, steps);
    let mut transport = UdpTransport::connect("127.0.0.1", port).unwrap();
    let request = make_request(MessageType::Ready, 2, 10);

    // Send request expecting mismatched datagrams to be discarded within the same attempt.
    let outcome = transport.send_request(&request, 0.2, 2);
    server.join().unwrap();

    // Verify matching response returned without retransmitting.
    match outcome {
        SendOutcome::Response(resp) => {
            assert_eq!(resp.mtype, MessageType::Start);
            assert_eq!(resp.mid, 2);
            assert_eq!(resp.cid, 10);
        }
        other => panic!("expected Response, got {other:?}"),
    }
    assert_eq!(received.lock().unwrap().len(), 1);
}

#[test]
fn test_udp_discards_malformed_and_invalid_utf8_datagrams() {
    init_test_logger();

    // Script invalid UTF-8 and malformed ASCII ahead of the valid response.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let steps = vec![UdpReplyStep::new(
        Duration::ZERO,
        vec![
            MockDatagram::Raw(vec![0xff, 0xfe, 0xfd]),
            MockDatagram::Raw(b"NOT_A_VALID_MESSAGE".to_vec()),
            MockDatagram::Auto(MessageType::Start),
        ],
    )];
    let (received, server) = start_udp_mock(sock, steps);
    let mut transport = UdpTransport::connect("127.0.0.1", port).unwrap();
    let request = make_request(MessageType::Ready, 4, 2);

    // Send request expecting invalid datagrams to be discarded while waiting.
    let outcome = transport.send_request(&request, 0.2, 2);
    server.join().unwrap();

    // Verify valid response returned without retransmitting.
    match outcome {
        SendOutcome::Response(resp) => {
            assert_eq!(resp.mtype, MessageType::Start);
            assert_eq!(resp.mid, 4);
            assert_eq!(resp.cid, 2);
        }
        other => panic!("expected Response, got {other:?}"),
    }
    assert_eq!(received.lock().unwrap().len(), 1);
}

#[test]
fn test_udp_invalid_timeout_fails_immediately() {
    init_test_logger();

    let mut transport = UdpTransport::connect("127.0.0.1", 7878).unwrap();
    let request = make_request(MessageType::Ready, 1, 1);

    for invalid in [0.0, -1.0, f64::NAN] {
        let outcome = transport.send_request(&request, invalid, 2);
        assert!(
            matches!(
                outcome,
                SendOutcome::Failed {
                    close_transport: false
                }
            ),
            "expected Failed for timeout {invalid}"
        );
    }
}
