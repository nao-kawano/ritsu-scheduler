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
//! Client endpoint and configuration types for Ritsu.
//!

use std::fmt;
use std::path::PathBuf;

#[cfg(test)]
#[path = "ritsu_client_config_test.rs"]
mod ritsu_client_config_test;

/* -------------------------------------------------------------------------- */

/// Server endpoint specifying the transport protocol and destination address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RitsuEndpoint {
    /// Datagram-based UDP transport.
    Udp { host: String, port: u16 },
    /// Stream-based TCP transport.
    Tcp { host: String, port: u16 },
    /// Stream-based Unix Domain Socket transport (`SOCK_STREAM`, Unix only).
    Uds { path: PathBuf },
}

impl RitsuEndpoint {
    /// Creates a UDP endpoint.
    pub fn udp(host: impl Into<String>, port: u16) -> Self {
        Self::Udp {
            host: host.into(),
            port,
        }
    }

    /// Creates a TCP endpoint.
    pub fn tcp(host: impl Into<String>, port: u16) -> Self {
        Self::Tcp {
            host: host.into(),
            port,
        }
    }

    /// Creates a Unix Domain Socket endpoint.
    pub fn uds(path: impl Into<PathBuf>) -> Self {
        Self::Uds { path: path.into() }
    }
}

impl fmt::Display for RitsuEndpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Udp { host, port } => write!(f, "udp ({host}:{port})"),
            Self::Tcp { host, port } => write!(f, "tcp ({host}:{port})"),
            Self::Uds { path } => write!(f, "uds ({})", path.display()),
        }
    }
}

/* -------------------------------------------------------------------------- */

/// Configuration for Ritsu client timeouts and retry counts.
#[derive(Debug, Clone, PartialEq)]
pub struct RitsuClientConfig {
    /// Timeout in seconds for a Join request (also applied to stream `connect()`).
    pub timeout_sec_join: f64,
    /// Number of times to retry a Join request (ignored on stream transports).
    pub retry_count_join: u32,

    /// Timeout in seconds for a Ready request during startup.
    pub timeout_sec_ready_startup: f64,
    /// Number of times to retry a Ready request during startup (ignored on stream transports).
    pub retry_count_ready_startup: u32,

    /// Timeout in seconds for a Ready request during normal execution.
    /// Default is `interval_sec * 2.2` to accommodate skipped cycles and preceding executions.
    pub timeout_sec_ready: f64,
    /// Number of times to retry a Ready request during normal execution (ignored on stream transports).
    pub retry_count_ready: u32,

    /// Timeout in seconds for a Done request.
    pub timeout_sec_done: f64,
    /// Number of times to retry a Done request (ignored on stream transports).
    pub retry_count_done: u32,

    /// Timeout in seconds for an Exit request.
    pub timeout_sec_exit: f64,
    /// Number of times to retry an Exit request (ignored on stream transports).
    pub retry_count_exit: u32,
}

impl RitsuClientConfig {
    /// Default per-attempt timeout in seconds for UDP Join/Done/Exit requests.
    pub const TIMEOUT_SEC_UDP_DEFAULT: f64 = 0.003;
    /// Default timeout in seconds for stream Join/Done/Exit requests.
    pub const TIMEOUT_SEC_STREAM_DEFAULT: f64 = 1.0;
    /// Default per-attempt timeout in seconds for UDP Ready requests during startup.
    pub const TIMEOUT_SEC_READY_STARTUP_DEFAULT: f64 = 5.0;

    /// Creates default configuration tailored to the given endpoint transport.
    ///
    /// # Arguments
    ///
    /// * `endpoint` - The target server endpoint.
    /// * `interval_sec` - The expected execution interval of the client in seconds.
    ///   For example, if the server's Cycle Time is 50ms and the client's Interval is 2, set this to 0.1 (100ms).
    /// * `startup_wait_sec` - The total time to wait during the startup phase in seconds.
    pub fn for_endpoint(
        endpoint: &RitsuEndpoint,
        interval_sec: f64,
        startup_wait_sec: f64,
    ) -> Self {
        match endpoint {
            RitsuEndpoint::Udp { .. } => Self {
                timeout_sec_join: Self::TIMEOUT_SEC_UDP_DEFAULT,
                retry_count_join: 5,
                timeout_sec_ready_startup: Self::TIMEOUT_SEC_READY_STARTUP_DEFAULT,
                retry_count_ready_startup: (startup_wait_sec
                    / Self::TIMEOUT_SEC_READY_STARTUP_DEFAULT)
                    as u32,
                timeout_sec_ready: interval_sec * 2.2,
                retry_count_ready: 3,
                timeout_sec_done: Self::TIMEOUT_SEC_UDP_DEFAULT,
                retry_count_done: 5,
                timeout_sec_exit: Self::TIMEOUT_SEC_UDP_DEFAULT,
                retry_count_exit: 5,
            },
            RitsuEndpoint::Tcp { .. } | RitsuEndpoint::Uds { .. } => Self {
                timeout_sec_join: Self::TIMEOUT_SEC_STREAM_DEFAULT,
                retry_count_join: 0,
                timeout_sec_ready_startup: startup_wait_sec,
                retry_count_ready_startup: 0,
                timeout_sec_ready: interval_sec * 2.2,
                retry_count_ready: 0,
                timeout_sec_done: Self::TIMEOUT_SEC_STREAM_DEFAULT,
                retry_count_done: 0,
                timeout_sec_exit: Self::TIMEOUT_SEC_STREAM_DEFAULT,
                retry_count_exit: 0,
            },
        }
    }
}
