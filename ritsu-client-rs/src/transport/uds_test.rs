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
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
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

static NEXT_TEMP_DIR_ID: AtomicU64 = AtomicU64::new(0);

/// RAII guard for a short temporary directory that is automatically deleted on drop.
struct TempDir {
    path: PathBuf,
}

impl TempDir {
    /// Creates a unique short directory under the OS temp directory so socket paths stay below `sun_path` limits.
    fn new(prefix: &str) -> Self {
        let seq = NEXT_TEMP_DIR_ID.fetch_add(1, Ordering::Relaxed);
        let dir_name = format!("{}-{}-{}", prefix, std::process::id(), seq);
        let path = std::env::temp_dir().join(dir_name);
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    /// Returns a child path inside the temporary directory.
    fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Connects a `UdsTransport` to a local Unix listener on the same thread.
fn connect_uds_pair(prefix: &str) -> (TempDir, UdsTransport, UnixStream) {
    let dir = TempDir::new(prefix);
    let sock_path = dir.join("s.sock");
    let listener = UnixListener::bind(&sock_path).unwrap();
    let transport = UdsTransport::connect(&sock_path).unwrap();
    let (peer, _) = listener.accept().unwrap();
    peer.set_read_timeout(Some(Duration::from_millis(200)))
        .unwrap();
    (dir, transport, peer)
}

/// Encodes and writes one LF-terminated message frame to `stream`.
fn write_frame(stream: &mut UnixStream, msg: &Message) {
    let frame = encode_frame(msg).unwrap();
    stream.write_all(frame.as_bytes()).unwrap();
    stream.flush().unwrap();
}

/// Reads and decodes one LF-terminated message frame from `stream`.
fn read_frame(stream: &mut UnixStream) -> Message {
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

// Real UDS exchange tests.

#[test]
fn test_uds_exchange_round_trip() {
    init_test_logger();

    // Setup connected UDS pair and pre-write server reply.
    let (_dir, mut transport, mut peer) = connect_uds_pair("rt-cli-uds-rt");
    let req = Message::new(MessageType::Join, 1, 3, None).unwrap();
    let reply = Message::new(MessageType::Joined, 1, 3, None).unwrap();
    write_frame(&mut peer, &reply);

    // Send request and inspect response and received frame.
    let outcome = transport.send_request(&req, 1.0, 0);
    match outcome {
        SendOutcome::Response(actual) => {
            assert_eq!(actual.mtype, MessageType::Joined);
            assert_eq!(actual.mid, 1);
            assert_eq!(actual.cid, 3);
        }
        other => panic!("expected Response, got {other:?}"),
    }
    let received = read_frame(&mut peer);
    assert_eq!(received.mtype, MessageType::Join);
    assert_eq!(received.mid, 1);
    assert_eq!(received.cid, 3);
}

#[test]
fn test_uds_eof_returns_failed_with_close() {
    init_test_logger();

    let (_dir, mut transport, peer) = connect_uds_pair("rt-cli-uds-eof");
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
fn test_uds_timeout_returns_failed_with_close() {
    init_test_logger();

    // Keep peer silent while passing non-zero retry_count.
    let (_dir, mut transport, mut peer) = connect_uds_pair("rt-cli-uds-to");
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
fn test_uds_missing_socket_fails() {
    init_test_logger();

    let dir = TempDir::new("rt-cli-uds-miss");
    let missing = dir.join("missing.sock");
    assert!(UdsTransport::connect(&missing).is_err());
}

#[test]
fn test_uds_overlong_path_fails() {
    init_test_logger();

    let long_path = PathBuf::from(format!("/tmp/{}.sock", "a".repeat(200)));
    assert!(UdsTransport::connect(&long_path).is_err());
}
