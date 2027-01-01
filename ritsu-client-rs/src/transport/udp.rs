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
//! UDP client transport with retransmission and duplicate-discard handling.
//!

#[allow(unused_imports)]
use log::{debug, error, info, trace, warn};

use ritsu_message::{MESSAGE_LEN_MAX, Message, MessageType};

use super::{ClientTransport, HighResolutionTimerGuard, SendOutcome, timeout_duration};

use std::io;
use std::net::UdpSocket;
use std::str;
use std::time::{Duration, Instant};

#[cfg(test)]
#[path = "udp_test.rs"]
mod udp_test;

/* -------------------------------------------------------------------------- */

/// UDP client transport bound to an ephemeral local port.
pub(super) struct UdpTransport {
    sock: UdpSocket,
    server_addr: String,
    rx_buf: [u8; MESSAGE_LEN_MAX],
}

impl UdpTransport {
    /// Binds an ephemeral UDP socket targeting `host:port`.
    pub(super) fn connect(host: &str, port: u16) -> Result<Self, String> {
        let sock =
            UdpSocket::bind("0.0.0.0:0").map_err(|e| format!("failed to bind socket: {e}"))?;
        Ok(Self {
            sock,
            server_addr: format!("{host}:{port}"),
            rx_buf: [0u8; MESSAGE_LEN_MAX],
        })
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
        while let Some(response) = self.recv_response(wait_start, timeout, req_type) {
            if response.mid == expected_mid && response.cid == expected_cid {
                trace!(
                    "<< recv {:?} for {:?} CID:{:03} MID:{}",
                    response.mtype, req_type, expected_cid, expected_mid
                );
                return Some(response);
            }

            // On UDP, mismatched responses may be delayed duplicates from earlier retries.
            // Discard them and keep waiting within the same deadline.
            warn!(
                "<< mid/cid mismatch, expected MID:{} CID:{:03}, actual MID:{} CID:{:03}, discard and keep waiting",
                expected_mid, expected_cid, response.mid, response.cid
            );
        }
        None
    }

    /// Receives and parses a valid UDP response datagram before `timeout` elapses.
    fn recv_response(
        &mut self,
        wait_start: Instant,
        timeout: Duration,
        req_type: MessageType,
    ) -> Option<Message> {
        loop {
            // Enforce the remaining deadline before issuing the next blocking receive.
            let Some(remaining) = timeout.checked_sub(wait_start.elapsed()) else {
                warn!("timeout, retrying... {:?}", req_type);
                return None;
            };
            if remaining.is_zero() {
                warn!("timeout, retrying... {:?}", req_type);
                return None;
            }
            let _ = self.sock.set_read_timeout(Some(remaining));

            match self.sock.recv_from(&mut self.rx_buf) {
                Ok((buf_size, _)) => match str::from_utf8(&self.rx_buf[..buf_size]) {
                    Ok(recv_msg) => match Message::from_str(recv_msg) {
                        Ok(response) => return Some(response),
                        Err(e) => warn!("failed to convert response {:?}", e),
                    },
                    Err(e) => warn!("invalid UTF-8 {:?}", e),
                },
                Err(e) => {
                    // On Windows, timeout manifests as TimedOut (WSAETIMEDOUT).
                    // On Linux/POSIX, timeout manifests as WouldBlock (EAGAIN/EWOULDBLOCK).
                    if matches!(
                        e.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) {
                        warn!("timeout, retrying... {:?}", req_type);
                        return None;
                    }
                }
            }
            // Discard invalid datagrams and keep waiting until the deadline.
        }
    }

    /// Clears pending datagrams from the socket receive buffer.
    fn clear_recv_buffer(&mut self) {
        match self.sock.set_nonblocking(true) {
            Ok(_) => {
                loop {
                    match self.sock.recv_from(&mut self.rx_buf) {
                        Ok((_size, _src)) => {
                            trace!("drop old recv msg");
                        }
                        Err(e) => {
                            if e.kind() == io::ErrorKind::WouldBlock {
                                break;
                            }
                            warn!("recv_from error: {:?}", e);
                            break;
                        }
                    }
                }
                let _ = self.sock.set_nonblocking(false);
            }
            Err(e) => {
                warn!("failed to set non-blocking mode: {:?}", e);
            }
        }
    }
}

impl ClientTransport for UdpTransport {
    fn send_request(
        &mut self,
        request: &Message,
        timeout_sec: f64,
        retry_count: u32,
    ) -> SendOutcome {
        // Validate timeout before touching socket timeouts to avoid panics or InvalidInput.
        let Some(timeout) = timeout_duration(timeout_sec) else {
            warn!("invalid timeout for {:?}: {}", request.mtype, timeout_sec);
            return SendOutcome::Failed {
                close_transport: false,
            };
        };

        // Drain stale responses left over from earlier retries before sending.
        self.clear_recv_buffer();

        let Ok(request_str) = request.to_str() else {
            warn!("failed to create request for {:?}", request);
            return SendOutcome::Failed {
                close_transport: false,
            };
        };

        let _timer_guard = HighResolutionTimerGuard::new();

        // Send the request and retransmit on timeout up to `retry_count` times.
        for count in 0..=retry_count {
            trace!(
                ">> send {:?} CID:{:03} MID:{} ({}/{}) t/o={:.3}s",
                request.mtype,
                request.cid,
                request.mid,
                count + 1,
                1 + retry_count,
                timeout_sec
            );
            match self.sock.send_to(request_str.as_bytes(), &self.server_addr) {
                Ok(_) => {
                    if let Some(msg) = self.wait_for_matching_response(
                        timeout,
                        request.mtype,
                        request.mid,
                        request.cid,
                    ) {
                        return SendOutcome::Response(msg);
                    }
                }
                Err(e) => {
                    warn!("failed to send packet: {}", e);
                    break;
                }
            }
        }

        SendOutcome::Failed {
            close_transport: false,
        }
    }
}
