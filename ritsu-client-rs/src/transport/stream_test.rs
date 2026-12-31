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

use ritsu_message::{MESSAGE_LEN_MAX, MessageType};

use std::collections::VecDeque;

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

/// In-memory `StreamSocket` mock allowing deterministic framing tests without threads or sleep.
struct MockStream {
    reads: VecDeque<io::Result<Vec<u8>>>,
    written: Vec<u8>,
    write_error: Option<io::ErrorKind>,
    read_timeout_err: Option<io::ErrorKind>,
    write_timeout_err: Option<io::ErrorKind>,
}

impl MockStream {
    /// Creates a mock stream preloaded with scripted read chunks or errors.
    fn with_reads(reads: Vec<io::Result<Vec<u8>>>) -> Self {
        Self {
            reads: reads.into(),
            written: Vec::new(),
            write_error: None,
            read_timeout_err: None,
            write_timeout_err: None,
        }
    }
}

impl Read for MockStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Some(item) = self.reads.pop_front() else {
            return Ok(0);
        };
        match item {
            Ok(mut chunk) => {
                let n = chunk.len().min(buf.len());
                buf[..n].copy_from_slice(&chunk[..n]);
                if n < chunk.len() {
                    self.reads.push_front(Ok(chunk.split_off(n)));
                }
                Ok(n)
            }
            Err(e) => Err(e),
        }
    }
}

impl Write for MockStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Some(kind) = self.write_error {
            return Err(io::Error::from(kind));
        }
        self.written.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl StreamSocket for MockStream {
    fn set_read_timeout(&self, _timeout: Option<Duration>) -> io::Result<()> {
        if let Some(kind) = self.read_timeout_err {
            return Err(io::Error::from(kind));
        }
        Ok(())
    }

    fn set_write_timeout(&self, _timeout: Option<Duration>) -> io::Result<()> {
        if let Some(kind) = self.write_timeout_err {
            return Err(io::Error::from(kind));
        }
        Ok(())
    }
}

/// Builds a message with no extras.
fn make_message(mtype: MessageType, mid: u8, cid: u16) -> Message {
    Message::new(mtype, mid, cid, None).unwrap()
}

/// Encodes a message into LF-terminated wire bytes.
fn encode_bytes(msg: &Message) -> Vec<u8> {
    encode_frame(msg).unwrap().into_bytes()
}

/// Asserts that `outcome` failed and requested immediate transport closure.
fn assert_failed_with_close(outcome: SendOutcome, context: &str) {
    assert!(
        matches!(
            outcome,
            SendOutcome::Failed {
                close_transport: true
            }
        ),
        "{context}: expected Failed {{ close_transport: true }}, got {outcome:?}"
    );
}

// -----
// Tests.

// Normal round-trip and framing I/O.

#[test]
fn test_stream_send_request_ok() {
    init_test_logger();

    // Setup scripted response frame.
    let req = make_message(MessageType::Ready, 1, 7);
    let resp = make_message(MessageType::Start, 1, 7);
    let mut transport = StreamTransport::new(MockStream::with_reads(vec![Ok(encode_bytes(&resp))]));

    // Send request and inspect response and wire bytes.
    let outcome = transport.send_request(&req, 0.5, 0);
    match outcome {
        SendOutcome::Response(actual) => {
            assert_eq!(actual.mtype, MessageType::Start);
            assert_eq!(actual.mid, 1);
            assert_eq!(actual.cid, 7);
        }
        other => panic!("expected Response, got {other:?}"),
    }
    assert_eq!(transport.sock.written, encode_bytes(&req));
}

#[test]
fn test_stream_fragmented_frame_receive() {
    init_test_logger();

    // Split response into 3-byte chunks to simulate partial reads.
    let req = make_message(MessageType::Ready, 2, 1);
    let resp = Message::new(
        MessageType::Start,
        2,
        1,
        Some(vec![("cycle".to_string(), "42".to_string())]),
    )
    .unwrap();
    let chunks: Vec<io::Result<Vec<u8>>> = encode_bytes(&resp)
        .chunks(3)
        .map(|c| Ok(c.to_vec()))
        .collect();
    let mut transport = StreamTransport::new(MockStream::with_reads(chunks));

    // Send request and verify reassembled frame.
    let outcome = transport.send_request(&req, 0.5, 0);
    match outcome {
        SendOutcome::Response(actual) => {
            assert_eq!(actual.mtype, MessageType::Start);
            assert_eq!(actual.get_extra("cycle").unwrap(), "42");
        }
        other => panic!("expected Response, got {other:?}"),
    }
}

#[test]
fn test_stream_coalesced_frames_retain_remaining_bytes() {
    init_test_logger();

    // Combine two response frames in a single read chunk.
    let req1 = make_message(MessageType::Join, 1, 1);
    let req2 = make_message(MessageType::Ready, 2, 1);
    let resp1 = make_message(MessageType::Joined, 1, 1);
    let resp2 = make_message(MessageType::Start, 2, 1);
    let mut combined = encode_bytes(&resp1);
    combined.extend_from_slice(&encode_bytes(&resp2));
    let mut transport = StreamTransport::new(MockStream::with_reads(vec![Ok(combined)]));

    // First request consumes the first frame and retains trailing bytes.
    let outcome1 = transport.send_request(&req1, 0.5, 0);
    match outcome1 {
        SendOutcome::Response(actual) => assert_eq!(actual.mtype, MessageType::Joined),
        other => panic!("expected Joined, got {other:?}"),
    }

    // Second request decodes the retained frame without requiring another read.
    let outcome2 = transport.send_request(&req2, 0.5, 0);
    match outcome2 {
        SendOutcome::Response(actual) => assert_eq!(actual.mtype, MessageType::Start),
        other => panic!("expected Start, got {other:?}"),
    }
}

#[test]
fn test_stream_interrupted_read_continues_until_frame() {
    init_test_logger();

    // Script EINTR before delivering the valid frame.
    let req = make_message(MessageType::Ready, 3, 1);
    let resp = make_message(MessageType::Start, 3, 1);
    let mut transport = StreamTransport::new(MockStream::with_reads(vec![
        Err(io::Error::from(io::ErrorKind::Interrupted)),
        Ok(encode_bytes(&resp)),
    ]));

    // Send request and confirm Interrupted is retried within the read loop.
    let outcome = transport.send_request(&req, 0.5, 0);
    match outcome {
        SendOutcome::Response(actual) => assert_eq!(actual.mtype, MessageType::Start),
        other => panic!("expected Response, got {other:?}"),
    }
}

// Timeout, EOF, malformed frames, and ID mismatches.

#[test]
fn test_stream_timeout_ignores_retry_count_and_requests_close() {
    init_test_logger();

    for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::TimedOut] {
        // Script a timeout error and pass non-zero retry_count.
        let req = make_message(MessageType::Ready, 1, 1);
        let mut transport =
            StreamTransport::new(MockStream::with_reads(vec![Err(io::Error::from(kind))]));

        // Send request and verify immediate close without retransmission.
        let outcome = transport.send_request(&req, 0.5, 3);
        assert_failed_with_close(outcome, &format!("timeout kind {kind:?}"));
        assert_eq!(transport.sock.written, encode_bytes(&req));
    }
}

#[test]
fn test_stream_eof_requests_close() {
    init_test_logger();

    let req = make_message(MessageType::Ready, 1, 1);
    let mut transport = StreamTransport::new(MockStream::with_reads(vec![]));

    let outcome = transport.send_request(&req, 0.5, 0);
    assert_failed_with_close(outcome, "eof");
}

#[test]
fn test_stream_malformed_frames_request_close() {
    init_test_logger();

    let overlong = vec![b'A'; MESSAGE_LEN_MAX + 1];
    let cases: [(&str, Vec<u8>); 4] = [
        ("crlf", b"START@1:001\r\n".to_vec()),
        ("empty_line", b"\n".to_vec()),
        ("invalid_utf8", vec![0xff, 0xfe, b'\n']),
        ("overlong", overlong),
    ];

    for (label, raw_frame) in cases {
        let req = make_message(MessageType::Ready, 1, 1);
        let mut transport = StreamTransport::new(MockStream::with_reads(vec![Ok(raw_frame)]));

        let outcome = transport.send_request(&req, 0.5, 0);
        assert_failed_with_close(outcome, label);
    }
}

#[test]
fn test_stream_mid_mismatch_requests_close_immediately() {
    init_test_logger();

    // Place a matching frame right after the mismatch to verify it is not consumed.
    let req = make_message(MessageType::Ready, 1, 10);
    let mismatched = make_message(MessageType::Start, 2, 10);
    let matching = make_message(MessageType::Start, 1, 10);
    let mut transport = StreamTransport::new(MockStream::with_reads(vec![
        Ok(encode_bytes(&mismatched)),
        Ok(encode_bytes(&matching)),
    ]));

    // Send request and confirm immediate close without consuming the trailing frame.
    let outcome = transport.send_request(&req, 0.5, 0);
    assert_failed_with_close(outcome, "mid mismatch");
    assert_eq!(transport.sock.reads.len(), 1);
}

#[test]
fn test_stream_cid_mismatch_requests_close_immediately() {
    init_test_logger();

    // Place a matching frame right after the mismatch to verify it is not consumed.
    let req = make_message(MessageType::Ready, 1, 10);
    let mismatched = make_message(MessageType::Start, 1, 99);
    let matching = make_message(MessageType::Start, 1, 10);
    let mut transport = StreamTransport::new(MockStream::with_reads(vec![
        Ok(encode_bytes(&mismatched)),
        Ok(encode_bytes(&matching)),
    ]));

    // Send request and confirm immediate close without consuming the trailing frame.
    let outcome = transport.send_request(&req, 0.5, 0);
    assert_failed_with_close(outcome, "cid mismatch");
    assert_eq!(transport.sock.reads.len(), 1);
}

// Invalid timeout and I/O errors.

#[test]
fn test_stream_invalid_timeout_and_write_error_request_close() {
    init_test_logger();

    let req = make_message(MessageType::Ready, 1, 1);

    // Invalid timeout values fail immediately without writing.
    for invalid in [0.0, -1.0, f64::NAN] {
        let mut transport = StreamTransport::new(MockStream::with_reads(vec![]));
        let outcome = transport.send_request(&req, invalid, 0);
        assert_failed_with_close(outcome, &format!("invalid timeout {invalid}"));
        assert!(transport.sock.written.is_empty());
    }

    // Write I/O error fails and requests close.
    let mut mock = MockStream::with_reads(vec![]);
    mock.write_error = Some(io::ErrorKind::BrokenPipe);
    let mut transport = StreamTransport::new(mock);
    let outcome = transport.send_request(&req, 0.5, 0);
    assert_failed_with_close(outcome, "write broken pipe");
}
