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
//!
//! Shared LF-framed stream transport for TCP and Unix Domain Socket clients.
//!

#[allow(unused_imports)]
use log::{debug, error, info, trace, warn};

use ritsu_message::framing::{DecodeStatus, StreamDecoder, encode_frame};
use ritsu_message::{Message, MessageType};

use super::{ClientTransport, HighResolutionTimerGuard, SendOutcome, timeout_duration};

use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

#[cfg(test)]
#[path = "stream_test.rs"]
mod stream_test;

/* -------------------------------------------------------------------------- */

const READ_BUF_SIZE: usize = 1024;

/* -------------------------------------------------------------------------- */

/// Stream socket abstraction shared by TCP and Unix Domain Socket transports.
pub(super) trait StreamSocket: Read + Write + Send {
    /// Configures the blocking read timeout on the stream.
    fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()>;
    /// Configures the blocking write timeout on the stream.
    fn set_write_timeout(&self, timeout: Option<Duration>) -> io::Result<()>;
}

/* -------------------------------------------------------------------------- */

/// LF-framed stream transport generic over the underlying blocking stream socket.
pub(super) struct StreamTransport<S> {
    sock: S,
    decoder: StreamDecoder,
    rx_buf: [u8; READ_BUF_SIZE],
    rx_pos: usize,
    rx_len: usize,
}

impl<S: StreamSocket> StreamTransport<S> {
    /// Creates a new stream transport wrapping an already connected socket.
    pub(super) fn new(sock: S) -> Self {
        Self {
            sock,
            decoder: StreamDecoder::new(),
            rx_buf: [0u8; READ_BUF_SIZE],
            rx_pos: 0,
            rx_len: 0,
        }
    }

    /// Waits for a response matching `expected_mid` and `expected_cid` before `timeout` elapses.
    fn wait_for_matching_response(
        &mut self,
        timeout: Duration,
        req_type: MessageType,
        expected_mid: u8,
        expected_cid: u16,
    ) -> Option<Message> {
        let wait_start = Instant::now();
        let response = self.recv_response(wait_start, timeout, req_type)?;
        if response.mid == expected_mid && response.cid == expected_cid {
            trace!(
                "<< recv {:?} for {:?} CID:{:03} MID:{}",
                response.mtype, req_type, expected_cid, expected_mid
            );
            return Some(response);
        }

        // Reliable streams do not retransmit and enforce strict 1-to-1 request-response ordering.
        // Any `mid`/`cid` mismatch indicates stream desynchronization, so close immediately.
        warn!(
            "<< mid/cid mismatch on stream, expected MID:{} CID:{:03}, actual MID:{} CID:{:03}, closing connection",
            expected_mid, expected_cid, response.mid, response.cid
        );
        None
    }

    /// Reads and decodes one LF-delimited response frame before `timeout` elapses.
    fn recv_response(
        &mut self,
        wait_start: Instant,
        timeout: Duration,
        req_type: MessageType,
    ) -> Option<Message> {
        loop {
            // Read from the socket when empty; otherwise decode bytes retained from a coalesced read.
            if self.rx_pos == self.rx_len {
                self.fill_rx_buf(wait_start, timeout, req_type)?;
            }

            let (consumed, status) = self
                .decoder
                .decode_step(&self.rx_buf[self.rx_pos..self.rx_len]);
            self.rx_pos += consumed;
            if self.rx_pos >= self.rx_len {
                self.rx_pos = 0;
                self.rx_len = 0;
            }

            match status {
                Ok(DecodeStatus::Message(msg)) => return Some(msg),
                Ok(DecodeStatus::Incomplete) => {}
                Err(e) => {
                    warn!("invalid stream frame received, closing connection: {}", e);
                    return None;
                }
            }
        }
    }

    /// Fills `rx_buf` from the stream socket within the remaining deadline.
    fn fill_rx_buf(
        &mut self,
        wait_start: Instant,
        timeout: Duration,
        req_type: MessageType,
    ) -> Option<()> {
        loop {
            // Enforce the remaining deadline before issuing the next blocking read.
            let Some(remaining) = timeout.checked_sub(wait_start.elapsed()) else {
                warn!("stream timeout for {:?}, closing connection", req_type);
                return None;
            };
            if remaining.is_zero() {
                warn!("stream timeout for {:?}, closing connection", req_type);
                return None;
            }

            if let Err(e) = self.sock.set_read_timeout(Some(remaining)) {
                warn!("failed to set read timeout: {}", e);
                return None;
            }

            match self.sock.read(&mut self.rx_buf) {
                Ok(0) => {
                    warn!("stream closed by peer (EOF) for {:?}", req_type);
                    return None;
                }
                Ok(n) => {
                    self.rx_pos = 0;
                    self.rx_len = n;
                    return Some(());
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) =>
                {
                    warn!("stream timeout for {:?}, closing connection", req_type);
                    return None;
                }
                Err(e) => {
                    warn!("stream read error for {:?}: {}", req_type, e);
                    return None;
                }
            }
        }
    }
}

impl<S: StreamSocket> ClientTransport for StreamTransport<S> {
    /// Sends one LF-terminated request frame and waits for a single matching response frame.
    ///
    /// Ignores `_retry_count` because reliable streams do not retransmit. Any timeout, EOF,
    /// frame error, I/O error, or `mid`/`cid` mismatch signals the caller to close the
    /// connection immediately to avoid stream desynchronization.
    fn send_request(
        &mut self,
        request: &Message,
        timeout_sec: f64,
        _retry_count: u32,
    ) -> SendOutcome {
        let Some(timeout) = timeout_duration(timeout_sec) else {
            warn!("invalid timeout for {:?}: {}", request.mtype, timeout_sec);
            return SendOutcome::Failed {
                close_transport: true,
            };
        };

        let frame = match encode_frame(request) {
            Ok(frame) => frame,
            Err(e) => {
                warn!("failed to encode frame for {:?}: {}", request.mtype, e);
                return SendOutcome::Failed {
                    close_transport: true,
                };
            }
        };

        let _timer_guard = HighResolutionTimerGuard::new();

        // Send the complete frame within the request timeout.
        // `write_all` internally retries EINTR; any returned error may leave a partial frame
        // on the wire, so the connection must be closed instead of retrying the write.
        if let Err(e) = self.sock.set_write_timeout(Some(timeout)) {
            warn!("failed to set write timeout: {}", e);
            return SendOutcome::Failed {
                close_transport: true,
            };
        }
        trace!(
            ">> send {:?} CID:{:03} MID:{} t/o={:.3}s",
            request.mtype, request.cid, request.mid, timeout_sec
        );
        if let Err(e) = self.sock.write_all(frame.as_bytes()) {
            warn!("failed to send stream frame: {}", e);
            return SendOutcome::Failed {
                close_transport: true,
            };
        }

        // Wait for the matching response frame; any failure closes the stream.
        match self.wait_for_matching_response(timeout, request.mtype, request.mid, request.cid) {
            Some(msg) => SendOutcome::Response(msg),
            None => SendOutcome::Failed {
                close_transport: true,
            },
        }
    }
}
