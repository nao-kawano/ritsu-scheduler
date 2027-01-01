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
//! Transport abstraction shared by UDP and stream client implementations.
//!

use ritsu_message::Message;

mod stream;
mod tcp;
mod udp;
#[cfg(unix)]
mod uds;

use crate::ritsu_client_config::RitsuEndpoint;

use std::time::Duration;

#[cfg(test)]
#[path = "transport_test.rs"]
mod transport_test;

/* -------------------------------------------------------------------------- */

/// Outcome of sending a request through a client transport.
#[derive(Debug)]
pub(crate) enum SendOutcome {
    /// Received a valid response matching the request's `mid` and `cid`.
    Response(Message),
    /// Request failed; `close_transport` indicates whether the caller must close the transport.
    Failed { close_transport: bool },
}

/// Client-side transport interface for sending a request and waiting for its response.
pub(crate) trait ClientTransport: Send {
    /// Sends a request and waits for its matching response.
    ///
    /// Stream transports ignore `retry_count` because reliable delivery does not retransmit.
    fn send_request(
        &mut self,
        request: &Message,
        timeout_sec: f64,
        retry_count: u32,
    ) -> SendOutcome;
}

/// Creates and connects a concrete client transport for the given endpoint.
pub(crate) fn create_transport(
    endpoint: &RitsuEndpoint,
    timeout_sec: f64,
) -> Result<Box<dyn ClientTransport>, String> {
    match endpoint {
        RitsuEndpoint::Udp { host, port } => {
            let transport = udp::UdpTransport::connect(host, *port)?;
            Ok(Box::new(transport))
        }
        RitsuEndpoint::Tcp { host, port } => {
            let transport = tcp::TcpTransport::connect(host, *port, timeout_sec)?;
            Ok(Box::new(transport))
        }
        RitsuEndpoint::Uds { path } => {
            #[cfg(unix)]
            {
                let transport = uds::UdsTransport::connect(path)?;
                Ok(Box::new(transport))
            }
            #[cfg(not(unix))]
            {
                let _ = path;
                Err("UDS transport is only supported on Unix platforms".to_string())
            }
        }
    }
}

/* -------------------------------------------------------------------------- */

/// RAII guard enabling 1ms timer resolution on Windows during timed socket operations.
pub(super) struct HighResolutionTimerGuard;

impl HighResolutionTimerGuard {
    /// Enables high-resolution multimedia timers on Windows; no-op on other platforms.
    pub(super) fn new() -> Self {
        #[cfg(target_os = "windows")]
        unsafe {
            windows::Win32::Media::timeBeginPeriod(1);
        }
        Self
    }
}

impl Drop for HighResolutionTimerGuard {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        unsafe {
            windows::Win32::Media::timeEndPeriod(1);
        }
    }
}

/// Converts a positive finite timeout in seconds into a non-zero `Duration`.
pub(super) fn timeout_duration(timeout_sec: f64) -> Option<Duration> {
    if !timeout_sec.is_finite() || timeout_sec <= 0.0 {
        return None;
    }
    let duration = Duration::from_secs_f64(timeout_sec);
    if duration.is_zero() {
        return None;
    }
    Some(duration)
}
