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
//! Client config for Ritsu.
//!

#[allow(unused_imports)]
use log::{debug, error, info, trace, warn};

/* -------------------------------------------------------------------------- */

/// Configuration for Ritsu client retry logic and timeouts.
pub struct RitsuClientConfig {
    /// Seconds to wait before retrying a Join request.
    pub retry_sec_join: f64,
    /// Number of times to retry a Join request.
    pub retry_count_join: u32,

    /// Seconds to wait before retrying a Ready request during startup.
    pub retry_sec_ready_startup: f64,
    /// Number of times to retry a Ready request during startup.
    pub retry_count_ready_startup: u32,

    /// Seconds to wait before retrying a Ready request during normal execution.
    /// Default is `interval_sec * 2.2` to accommodate skipped cycles and dependency execution times.
    pub retry_sec_ready: f64,
    /// Number of times to retry a Ready request during normal execution.
    pub retry_count_ready: u32,

    /// Seconds to wait before retrying a Done request.
    pub retry_sec_done: f64,
    /// Number of times to retry a Done request.
    pub retry_count_done: u32,

    /// Seconds to wait before retrying an Exit request.
    pub retry_sec_exit: f64,
    /// Number of times to retry an Exit request.
    pub retry_count_exit: u32,
}

impl RitsuClientConfig {
    /// Default timeout in seconds for Ready requests during startup.
    pub const TIMEOUT_SEC_READY_STARTUP_DEFAULT: f64 = 5.0;

    /// Creates a new RitsuClientConfig with default values based on the run cycle and startup wait time.
    ///
    /// # Arguments
    ///
    /// * `interval_sec` - The expected execution interval of the client in seconds.
    ///   For example, if the server's Cycle Time is 50ms and the client's Interval is 2, set this to 0.1 (100ms).
    /// * `startup_wait_sec` - The total time to wait during the startup phase in seconds.
    pub fn new(interval_sec: f64, startup_wait_sec: f64) -> Self {
        RitsuClientConfig {
            retry_sec_join: 0.003,
            retry_count_join: 5,
            retry_sec_ready_startup: RitsuClientConfig::TIMEOUT_SEC_READY_STARTUP_DEFAULT,
            retry_count_ready_startup: (startup_wait_sec
                / RitsuClientConfig::TIMEOUT_SEC_READY_STARTUP_DEFAULT)
                as u32,
            retry_sec_ready: interval_sec * 2.2,
            retry_count_ready: 3,
            retry_sec_done: 0.003,
            retry_count_done: 5,
            retry_sec_exit: 0.003,
            retry_count_exit: 5,
        }
    }
}
