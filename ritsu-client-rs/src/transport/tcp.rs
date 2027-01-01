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
//! TCP client transport backed by the shared LF-framed stream transport.
//!

use super::stream::{StreamSocket, StreamTransport};
use super::{HighResolutionTimerGuard, timeout_duration};

use std::io;
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

#[cfg(test)]
#[path = "tcp_test.rs"]
mod tcp_test;

/* -------------------------------------------------------------------------- */

impl StreamSocket for TcpStream {
    fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        TcpStream::set_read_timeout(self, timeout)
    }

    fn set_write_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        TcpStream::set_write_timeout(self, timeout)
    }
}

/// LF-framed TCP client transport.
pub(super) type TcpTransport = StreamTransport<TcpStream>;

impl TcpTransport {
    /// Connects to a TCP server using IPv4 resolution, `timeout_sec`, and mandatory `TCP_NODELAY`.
    pub(super) fn connect(host: &str, port: u16, timeout_sec: f64) -> Result<Self, String> {
        let stream = connect_tcp_stream(host, port, timeout_sec)?;
        Ok(Self::new(stream))
    }
}

/// Resolves an IPv4 endpoint, connects with `timeout_sec`, and enables `TCP_NODELAY`.
fn connect_tcp_stream(host: &str, port: u16, timeout_sec: f64) -> Result<TcpStream, String> {
    let timeout = timeout_duration(timeout_sec)
        .ok_or_else(|| format!("invalid TCP connect timeout: {timeout_sec}"))?;

    // Resolve using IPv4 only to match server transport conventions.
    let addrs = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("failed to resolve TCP endpoint {host}:{port}: {e}"))?;
    let target = addrs
        .into_iter()
        .find(|addr| addr.is_ipv4())
        .ok_or_else(|| format!("no IPv4 address resolved for TCP endpoint {host}:{port}"))?;

    let _timer_guard = HighResolutionTimerGuard::new();
    let stream = TcpStream::connect_timeout(&target, timeout)
        .map_err(|e| format!("failed to connect TCP endpoint {target}: {e}"))?;
    stream
        .set_nodelay(true)
        .map_err(|e| format!("failed to enable TCP_NODELAY: {e}"))?;

    Ok(stream)
}
