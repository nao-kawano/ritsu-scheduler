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

use std::net::TcpListener;
#[cfg(unix)]
use std::os::unix::net::UnixListener;
#[cfg(unix)]
use std::path::PathBuf;
#[cfg(unix)]
use std::sync::atomic::{AtomicU64, Ordering};

// -----
// Test helpers.

#[cfg(unix)]
static NEXT_TEMP_DIR_ID: AtomicU64 = AtomicU64::new(0);

/// RAII guard for a short temporary directory that is automatically deleted on drop.
#[cfg(unix)]
struct TempDir {
    path: PathBuf,
}

#[cfg(unix)]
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

#[cfg(unix)]
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Returns an unused loopback port by binding and immediately dropping an ephemeral TCP listener.
fn unused_tcp_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

// -----
// Tests.

// timeout_duration tests.

#[test]
fn test_timeout_duration_valid() {
    assert_eq!(timeout_duration(0.003), Some(Duration::from_millis(3)));
    assert_eq!(timeout_duration(1.0), Some(Duration::from_secs(1)));
}

#[test]
fn test_timeout_duration_invalid() {
    let invalid_values = [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e-12];
    for value in invalid_values {
        assert_eq!(timeout_duration(value), None, "expected None for {value}");
    }
}

// create_transport tests.

#[test]
fn test_create_transport_udp() {
    let endpoint = RitsuEndpoint::udp("127.0.0.1", 7878);
    let result = create_transport(&endpoint, 0.5);
    assert!(result.is_ok());
}

#[test]
fn test_create_transport_tcp() {
    // Bound listener succeeds.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let bound_port = listener.local_addr().unwrap().port();
    let bound_endpoint = RitsuEndpoint::tcp("127.0.0.1", bound_port);
    assert!(create_transport(&bound_endpoint, 0.5).is_ok());

    // Unbound port fails.
    let unbound_port = unused_tcp_port();
    let unbound_endpoint = RitsuEndpoint::tcp("127.0.0.1", unbound_port);
    assert!(create_transport(&unbound_endpoint, 0.2).is_err());
}

#[cfg(unix)]
#[test]
fn test_create_transport_uds() {
    // Bound Unix listener succeeds.
    let dir = TempDir::new("rt-cli-fac-uds");
    let sock_path = dir.join("s.sock");
    let _listener = UnixListener::bind(&sock_path).unwrap();
    let bound_endpoint = RitsuEndpoint::uds(&sock_path);
    assert!(create_transport(&bound_endpoint, 0.5).is_ok());

    // Missing Unix socket fails.
    let missing_endpoint = RitsuEndpoint::uds(dir.join("missing.sock"));
    assert!(create_transport(&missing_endpoint, 0.5).is_err());
}

#[cfg(not(unix))]
#[test]
fn test_create_transport_uds_unsupported() {
    let endpoint = RitsuEndpoint::uds("/tmp/ritsu.sock");
    let err = create_transport(&endpoint, 0.5).unwrap_err();
    assert!(err.contains("Unix"));
}
