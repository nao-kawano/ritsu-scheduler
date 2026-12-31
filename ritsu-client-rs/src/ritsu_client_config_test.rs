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

// -----
// Endpoint tests.

#[test]
fn test_endpoint_udp_display() {
    let endpoint = RitsuEndpoint::udp("127.0.0.1", 7878);
    assert_eq!(
        endpoint,
        RitsuEndpoint::Udp {
            host: "127.0.0.1".to_string(),
            port: 7878,
        }
    );
    assert_eq!(endpoint.to_string(), "udp (127.0.0.1:7878)");
}

#[test]
fn test_endpoint_tcp_display() {
    let endpoint = RitsuEndpoint::tcp("127.0.0.1", 8888);
    assert_eq!(
        endpoint,
        RitsuEndpoint::Tcp {
            host: "127.0.0.1".to_string(),
            port: 8888,
        }
    );
    assert_eq!(endpoint.to_string(), "tcp (127.0.0.1:8888)");
}

#[test]
fn test_endpoint_uds_display() {
    let endpoint = RitsuEndpoint::uds("/tmp/ritsu.sock");
    assert_eq!(
        endpoint,
        RitsuEndpoint::Uds {
            path: PathBuf::from("/tmp/ritsu.sock"),
        }
    );
    assert_eq!(endpoint.to_string(), "uds (/tmp/ritsu.sock)");
}

// -----
// Config default tests.

#[test]
fn test_config_for_udp_defaults() {
    let endpoint = RitsuEndpoint::udp("127.0.0.1", 7878);
    let config = RitsuClientConfig::for_endpoint(&endpoint, 0.2, 60.0);

    assert_eq!(config.timeout_sec_join, 0.003);
    assert_eq!(config.retry_count_join, 5);
    assert_eq!(config.timeout_sec_ready_startup, 5.0);
    assert_eq!(config.retry_count_ready_startup, 12);
    assert!((config.timeout_sec_ready - 0.44).abs() < 1e-12);
    assert_eq!(config.retry_count_ready, 3);
    assert_eq!(config.timeout_sec_done, 0.003);
    assert_eq!(config.retry_count_done, 5);
    assert_eq!(config.timeout_sec_exit, 0.003);
    assert_eq!(config.retry_count_exit, 5);
}

#[test]
fn test_config_for_tcp_defaults() {
    let endpoint = RitsuEndpoint::tcp("127.0.0.1", 7878);
    let config = RitsuClientConfig::for_endpoint(&endpoint, 0.2, 60.0);

    assert_eq!(config.timeout_sec_join, 1.0);
    assert_eq!(config.retry_count_join, 0);
    assert_eq!(config.timeout_sec_ready_startup, 60.0);
    assert_eq!(config.retry_count_ready_startup, 0);
    assert!((config.timeout_sec_ready - 0.44).abs() < 1e-12);
    assert_eq!(config.retry_count_ready, 0);
    assert_eq!(config.timeout_sec_done, 1.0);
    assert_eq!(config.retry_count_done, 0);
    assert_eq!(config.timeout_sec_exit, 1.0);
    assert_eq!(config.retry_count_exit, 0);
}

#[test]
fn test_config_for_uds_defaults() {
    let endpoint = RitsuEndpoint::uds("/tmp/ritsu.sock");
    let config = RitsuClientConfig::for_endpoint(&endpoint, 0.2, 60.0);

    assert_eq!(config.timeout_sec_join, 1.0);
    assert_eq!(config.retry_count_join, 0);
    assert_eq!(config.timeout_sec_ready_startup, 60.0);
    assert_eq!(config.retry_count_ready_startup, 0);
    assert!((config.timeout_sec_ready - 0.44).abs() < 1e-12);
    assert_eq!(config.retry_count_ready, 0);
    assert_eq!(config.timeout_sec_done, 1.0);
    assert_eq!(config.retry_count_done, 0);
    assert_eq!(config.timeout_sec_exit, 1.0);
    assert_eq!(config.retry_count_exit, 0);
}
