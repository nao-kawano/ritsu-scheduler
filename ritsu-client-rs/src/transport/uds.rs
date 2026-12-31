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
//! Unix Domain Socket (`SOCK_STREAM`) client transport backed by the shared stream transport.
//!

use super::stream::{StreamSocket, StreamTransport};

use std::io;
use std::os::unix::net::{SocketAddr as UnixSocketAddr, UnixStream};
use std::path::Path;
use std::time::Duration;

#[cfg(test)]
#[path = "uds_test.rs"]
mod uds_test;

/* -------------------------------------------------------------------------- */

impl StreamSocket for UnixStream {
    fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        UnixStream::set_read_timeout(self, timeout)
    }

    fn set_write_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        UnixStream::set_write_timeout(self, timeout)
    }
}

/// LF-framed Unix Domain Socket client transport.
pub(super) type UdsTransport = StreamTransport<UnixStream>;

impl UdsTransport {
    /// Connects to a Unix Domain Socket (`SOCK_STREAM`) validated against OS `sun_path` limits.
    pub(super) fn connect(path: &Path) -> Result<Self, String> {
        // Validate path length and NUL bytes via stdlib without adding a direct libc dependency.
        let addr = UnixSocketAddr::from_pathname(path)
            .map_err(|e| format!("invalid UDS path {}: {e}", path.display()))?;
        let stream = UnixStream::connect_addr(&addr)
            .map_err(|e| format!("failed to connect UDS endpoint {}: {e}", path.display()))?;
        Ok(Self::new(stream))
    }
}
