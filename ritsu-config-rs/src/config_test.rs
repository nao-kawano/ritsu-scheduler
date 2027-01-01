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

/* -------------------------------------------------------------------------- */
/* Helpers                                                                    */
/* -------------------------------------------------------------------------- */

/// Creates a `SchedulerConfig` with default server settings (cycle time 100 ms) and the given clients.
fn create_config(client_configs: Vec<ClientConfig>) -> SchedulerConfig {
    SchedulerConfig {
        server_config: ServerConfig {
            cycle_time_ms: 100,
            ..Default::default()
        },
        client_configs,
    }
}

/// Verifies IPv4 address, port boundary, and combined validation errors for an IPv4-based transport variant.
fn assert_ipv4_endpoint_validation<F>(make: F)
where
    F: Fn(String, u16) -> TransportConfig,
{
    // Valid IPv4 addresses and boundary ports.
    for (addr, port) in [
        ("127.0.0.1", 1u16),
        ("0.0.0.0", 1023u16),
        ("192.168.1.10", 65535u16),
    ] {
        let transport = make(addr.to_string(), port);
        assert!(
            transport.validate().is_ok(),
            "Expected valid transport {}",
            transport
        );
    }

    // Invalid IPv4 addresses.
    for invalid_addr in ["::1", "localhost", "", "256.0.0.1", " 127.0.0.1"] {
        let transport = make(invalid_addr.to_string(), 7878);
        let errs = transport.validate().unwrap_err();
        assert_eq!(errs.len(), 1);
        assert!(errs[0].contains("Invalid IPv4 address"));
    }

    // Invalid port 0.
    let zero_port = make("127.0.0.1".to_string(), 0);
    let errs = zero_port.validate().unwrap_err();
    assert_eq!(errs.len(), 1);
    assert!(errs[0].contains("Port must be between 1 and 65535"));

    // Combined invalid IPv4 address and port 0 are both collected.
    let combined = make("::1".to_string(), 0);
    let errs = combined.validate().unwrap_err();
    assert_eq!(errs.len(), 2);
    assert!(errs[0].contains("Invalid IPv4 address"));
    assert!(errs[1].contains("Port must be between 1 and 65535"));
}

/// Verifies TOML serialization and deserialization round-trip for a single transport variant.
fn assert_transport_toml_roundtrip(transport: TransportConfig, expected_tokens: &[&str]) {
    let scheduler_config = SchedulerConfig {
        server_config: ServerConfig {
            transport: transport.clone(),
            ..Default::default()
        },
        client_configs: vec![ClientConfig::new(1, 2).unwrap()],
    };

    let serialized = toml::to_string(&scheduler_config).unwrap();
    assert!(
        serialized.contains("[server_config.transport]"),
        "Missing [server_config.transport] in serialized TOML:\n{}",
        serialized
    );
    for token in expected_tokens {
        assert!(
            serialized.contains(token),
            "Missing token '{}' in serialized TOML:\n{}",
            token,
            serialized
        );
    }

    let deserialized: SchedulerConfig = toml::from_str(&serialized).unwrap();
    assert!(deserialized.validate().is_ok());
    assert_eq!(deserialized.server_config.transport, transport);
}

/* -------------------------------------------------------------------------- */
/* TransportConfig                                                            */
/* -------------------------------------------------------------------------- */

#[test]
fn test_transport_config_default_and_display() {
    let transport = TransportConfig::default();
    assert_eq!(
        transport,
        TransportConfig::Udp {
            addr: "127.0.0.1".to_string(),
            port: 7878,
        }
    );
    assert_eq!(transport.to_string(), "udp (127.0.0.1:7878)");

    let custom_udp = TransportConfig::Udp {
        addr: "0.0.0.0".to_string(),
        port: 9001,
    };
    assert_eq!(custom_udp.to_string(), "udp (0.0.0.0:9001)");

    let tcp = TransportConfig::Tcp {
        addr: "127.0.0.1".to_string(),
        port: 7878,
    };
    assert_eq!(tcp.to_string(), "tcp (127.0.0.1:7878)");

    let uds = TransportConfig::Uds {
        path: "/tmp/ritsu.sock".to_string(),
    };
    assert_eq!(uds.to_string(), "uds (/tmp/ritsu.sock)");
}

#[test]
fn test_transport_config_validation_udp() {
    assert_ipv4_endpoint_validation(|addr, port| TransportConfig::Udp { addr, port });
}

#[test]
fn test_transport_config_validation_tcp() {
    assert_ipv4_endpoint_validation(|addr, port| TransportConfig::Tcp { addr, port });
}

#[test]
fn test_transport_config_validation_uds() {
    // Valid paths including exact UTF-8 byte-length boundaries.
    let exact_ascii = "a".repeat(UDS_PATH_MAX_LEN);
    let exact_multibyte = format!("{}a", "あ".repeat(34));
    assert_eq!(exact_multibyte.len(), UDS_PATH_MAX_LEN);

    for valid_path in [
        "/tmp/ritsu.sock",
        "./ritsu.sock",
        exact_ascii.as_str(),
        exact_multibyte.as_str(),
    ] {
        let transport = TransportConfig::Uds {
            path: valid_path.to_string(),
        };
        assert!(
            transport.validate().is_ok(),
            "Expected valid UDS path '{}' ({} bytes)",
            valid_path,
            valid_path.len()
        );
    }

    // Empty and whitespace-only paths.
    for empty_path in ["", "   \t\n "] {
        let transport = TransportConfig::Uds {
            path: empty_path.to_string(),
        };
        let errs = transport.validate().unwrap_err();
        assert_eq!(errs.len(), 1);
        assert!(errs[0].contains("must not be empty"));
    }

    // Embedded NUL byte.
    let nul_path = TransportConfig::Uds {
        path: "/tmp/ritsu\0.sock".to_string(),
    };
    let errs = nul_path.validate().unwrap_err();
    assert_eq!(errs.len(), 1);
    assert!(errs[0].contains("NUL"));

    // Exceeds UDS_PATH_MAX_LEN (ASCII and multi-byte UTF-8).
    let over_ascii = "a".repeat(UDS_PATH_MAX_LEN + 1);
    let over_multibyte = "あ".repeat(35);
    assert_eq!(over_multibyte.len(), 105);
    for long_path in [over_ascii, over_multibyte] {
        let transport = TransportConfig::Uds { path: long_path };
        let errs = transport.validate().unwrap_err();
        assert_eq!(errs.len(), 1);
        assert!(errs[0].contains("exceeds maximum length"));
    }

    // Combined NUL byte and excessive length errors are both collected.
    let combined = TransportConfig::Uds {
        path: format!("\0{}", "a".repeat(UDS_PATH_MAX_LEN)),
    };
    let errs = combined.validate().unwrap_err();
    assert_eq!(errs.len(), 2);
    assert!(errs[0].contains("NUL"));
    assert!(errs[1].contains("exceeds maximum length"));
}

#[test]
fn test_transport_config_toml_roundtrip_udp() {
    assert_transport_toml_roundtrip(
        TransportConfig::Udp {
            addr: "0.0.0.0".to_string(),
            port: 8888,
        },
        &["type = \"udp\"", "addr = \"0.0.0.0\"", "port = 8888"],
    );
}

#[test]
fn test_transport_config_toml_roundtrip_tcp() {
    assert_transport_toml_roundtrip(
        TransportConfig::Tcp {
            addr: "192.168.1.5".to_string(),
            port: 9000,
        },
        &["type = \"tcp\"", "addr = \"192.168.1.5\"", "port = 9000"],
    );
}

#[test]
fn test_transport_config_toml_roundtrip_uds() {
    assert_transport_toml_roundtrip(
        TransportConfig::Uds {
            path: "/tmp/ritsu.sock".to_string(),
        },
        &["type = \"uds\"", "path = \"/tmp/ritsu.sock\""],
    );
}

#[test]
fn test_transport_config_toml_invalid_schema() {
    let invalid_tomls = [
        // Missing [transport] table.
        r#"
            cycle_time_ms = 50
        "#,
        // Legacy top-level port without [transport].
        r#"
            port = 7878
            cycle_time_ms = 50
        "#,
        // Missing transport type.
        r#"
            cycle_time_ms = 50
            [transport]
            addr = "127.0.0.1"
            port = 7878
        "#,
        // Missing addr (udp).
        r#"
            cycle_time_ms = 50
            [transport]
            type = "udp"
            port = 7878
        "#,
        // Missing port (udp).
        r#"
            cycle_time_ms = 50
            [transport]
            type = "udp"
            addr = "127.0.0.1"
        "#,
        // Missing addr (tcp).
        r#"
            cycle_time_ms = 50
            [transport]
            type = "tcp"
            port = 7878
        "#,
        // Missing port (tcp).
        r#"
            cycle_time_ms = 50
            [transport]
            type = "tcp"
            addr = "127.0.0.1"
        "#,
        // Missing path (uds).
        r#"
            cycle_time_ms = 50
            [transport]
            type = "uds"
        "#,
        // Unknown transport type.
        r#"
            cycle_time_ms = 50
            [transport]
            type = "quic"
            addr = "127.0.0.1"
            port = 7878
        "#,
    ];

    for raw in invalid_tomls {
        let parsed: Result<ServerConfig, _> = toml::from_str(raw);
        assert!(parsed.is_err(), "Expected parse failure for:\n{}", raw);
    }
}

/* -------------------------------------------------------------------------- */
/* ServerConfig                                                               */
/* -------------------------------------------------------------------------- */

#[test]
fn test_server_config_defaults() {
    let default_cfg = ServerConfig::default();
    let minimal_toml = r#"
        cycle_time_ms = 50

        [transport]
        type = "udp"
        addr = "127.0.0.1"
        port = 7878
    "#;
    let parsed_cfg: ServerConfig = toml::from_str(minimal_toml).unwrap();

    for cfg in [default_cfg, parsed_cfg] {
        assert_eq!(cfg.cycle_time_ms, 50);
        assert_eq!(cfg.startup_timeout_ms, 0);
        assert_eq!(cfg.shutdown_timeout_ms, 0);
        assert_eq!(cfg.stats_interval_cycle, 0);
        assert_eq!(cfg.log_level, "info");
        assert_eq!(cfg.log_file_dir, "");
        assert_eq!(cfg.log_file_level, "debug");
        assert_eq!(cfg.transport, TransportConfig::default());
    }
}

#[test]
fn test_server_config_toml_custom_values() {
    let toml_str = r#"
        cycle_time_ms = 100
        startup_timeout_ms = 1
        shutdown_timeout_ms = 4294967295
        stats_interval_cycle = 200
        log_level = "debug"
        log_file_dir = "./custom_logs"
        log_file_level = "trace"

        [transport]
        type = "udp"
        addr = "0.0.0.0"
        port = 9000
    "#;
    let config: ServerConfig = toml::from_str(toml_str).unwrap();
    assert!(config.validate().is_ok());
    assert_eq!(config.cycle_time_ms, 100);
    assert_eq!(config.startup_timeout_ms, 1);
    assert_eq!(config.shutdown_timeout_ms, u32::MAX);
    assert_eq!(config.stats_interval_cycle, 200);
    assert_eq!(config.log_level, "debug");
    assert_eq!(config.log_file_dir, "./custom_logs");
    assert_eq!(config.log_file_level, "trace");
    assert_eq!(
        config.transport,
        TransportConfig::Udp {
            addr: "0.0.0.0".to_string(),
            port: 9000,
        }
    );
}

#[test]
fn test_server_config_validation() {
    // Default configuration is valid.
    assert!(ServerConfig::default().validate().is_ok());

    // Zero cycle_time_ms is rejected.
    let zero_cycle = ServerConfig {
        cycle_time_ms: 0,
        ..Default::default()
    };
    let err = zero_cycle.validate().unwrap_err();
    assert_eq!(err.errors.len(), 1);
    assert!(err.errors[0].contains("cycle_time_ms"));

    // Combined cycle_time_ms, IPv4, and port errors are all collected.
    let combined = ServerConfig {
        cycle_time_ms: 0,
        transport: TransportConfig::Udp {
            addr: "localhost".to_string(),
            port: 0,
        },
        ..Default::default()
    };
    let err = combined.validate().unwrap_err();
    assert_eq!(err.errors.len(), 3);
    assert!(err.errors[0].contains("cycle_time_ms"));
    assert!(err.errors[1].contains("Invalid IPv4 address"));
    assert!(err.errors[2].contains("Port must be between 1 and 65535"));
    assert_eq!(
        err.to_string(),
        format!("[ServerConfig] {}", err.errors.join(", "))
    );
}

/* -------------------------------------------------------------------------- */
/* ClientConfig                                                               */
/* -------------------------------------------------------------------------- */

#[test]
fn test_client_config_builder_and_defaults() {
    let name = "Test Process";
    let config = ClientConfig::builder(1, 2)
        .start_cycle(3)
        .offset(1)
        .depends(vec![0])
        .max_consecutive_faults(5)
        .display_name(name)
        .expected_duration_ms(10)
        .build()
        .unwrap();
    assert_eq!(config.client_id, 1);
    assert_eq!(config.start_cycle, 3);
    assert_eq!(config.interval, 2);
    assert_eq!(config.offset, 1);
    assert_eq!(config.depends, vec![0]);
    assert_eq!(config.max_consecutive_faults, 5);
    assert_eq!(config.display_name, name);
    assert_eq!(config.expected_duration_ms, 10);

    // Verify default optional fields created via ClientConfig::new.
    let default_config = ClientConfig::new(2, 4).unwrap();
    assert_eq!(default_config.client_id, 2);
    assert_eq!(default_config.start_cycle, 0);
    assert_eq!(default_config.interval, 4);
    assert_eq!(default_config.offset, 0);
    assert!(default_config.depends.is_empty());
    assert_eq!(default_config.max_consecutive_faults, 0);
    assert_eq!(default_config.display_name, "");
    assert_eq!(default_config.expected_duration_ms, 0);
}

#[test]
fn test_client_config_validation_and_error() {
    // Valid minimal config.
    assert!(ClientConfig::new(1, 2).is_ok());

    // Invalid CID (also verifies ClientConfigError fields and Display format).
    let invalid_cid = CLIENT_ID_MAX + 1;
    let err = ClientConfig::new(invalid_cid, 2).unwrap_err();
    assert_eq!(err.client_id, invalid_cid);
    assert_eq!(
        err.errors,
        vec![format!("Client ID {:03} is too large", invalid_cid)]
    );
    assert_eq!(
        err.to_string(),
        format!(
            "[ClientConfig CID:{:03}] Client ID {:03} is too large",
            invalid_cid, invalid_cid
        )
    );

    // Invalid interval (0 also violates offset < interval).
    let err = ClientConfig::new(1, 0).unwrap_err();
    assert_eq!(err.errors.len(), 2);
    assert!(err.errors[0].contains("Interval must not be zero"));
    assert!(err.errors[1].contains("Offset"));

    // Invalid offset (>= interval).
    let err = ClientConfig::builder(1, 2).offset(2).build().unwrap_err();
    assert_eq!(err.errors.len(), 1);
    assert!(err.errors[0].contains("Offset"));

    // Dependency CID out of range.
    let err = ClientConfig::builder(1, 2)
        .depends(vec![CLIENT_ID_MAX + 1])
        .build()
        .unwrap_err();
    assert_eq!(err.errors.len(), 1);
    assert!(err.errors[0].contains("is too large"));

    // Self-dependency.
    let err = ClientConfig::builder(1, 2)
        .depends(vec![1])
        .build()
        .unwrap_err();
    assert_eq!(err.errors.len(), 1);
    assert!(err.errors[0].contains("Self-dependency"));

    // Duplicate dependency.
    let err = ClientConfig::builder(1, 2)
        .depends(vec![10, 10])
        .build()
        .unwrap_err();
    assert_eq!(err.errors.len(), 1);
    assert!(err.errors[0].contains("Duplicate dependency"));
}

#[test]
fn test_client_config_toml_schema_and_bounds() {
    // Valid minimal TOML with required start_cycle; omitted max_consecutive_faults defaults to 0.
    let minimal_toml = r#"
        client_id = 1
        start_cycle = 0
        interval = 2
        offset = 0
        depends = []
    "#;
    let config: ClientConfig = toml::from_str(minimal_toml).unwrap();
    assert!(config.validate().is_ok());
    assert_eq!(config.start_cycle, 0);
    assert_eq!(config.max_consecutive_faults, 0);

    // Upper u8::MAX bounds are accepted for start_cycle and max_consecutive_faults.
    let upper_bound_toml = r#"
        client_id = 10
        start_cycle = 255
        interval = 2
        offset = 0
        depends = []
        max_consecutive_faults = 255
    "#;
    let upper: ClientConfig = toml::from_str(upper_bound_toml).unwrap();
    assert!(upper.validate().is_ok());
    assert_eq!(upper.start_cycle, u8::MAX);
    assert_eq!(upper.max_consecutive_faults, u8::MAX);

    // Missing required start_cycle is rejected.
    let missing_start_cycle_toml = r#"
        client_id = 1
        interval = 2
        offset = 0
        depends = []
    "#;
    assert!(toml::from_str::<ClientConfig>(missing_start_cycle_toml).is_err());

    // Values exceeding u8::MAX are rejected for start_cycle and max_consecutive_faults.
    let overflow_start_cycle_toml = r#"
        client_id = 1
        start_cycle = 256
        interval = 2
        offset = 0
        depends = []
    "#;
    assert!(toml::from_str::<ClientConfig>(overflow_start_cycle_toml).is_err());

    let overflow_faults_toml = r#"
        client_id = 10
        start_cycle = 0
        interval = 2
        offset = 0
        depends = []
        max_consecutive_faults = 256
    "#;
    assert!(toml::from_str::<ClientConfig>(overflow_faults_toml).is_err());
}

/* -------------------------------------------------------------------------- */
/* SchedulerConfig                                                            */
/* -------------------------------------------------------------------------- */

#[test]
fn test_scheduler_config_get_client_rules() {
    let scheduler_config = create_config(vec![
        ClientConfig::new(0, 2).unwrap(),
        ClientConfig::builder(1, 2)
            .depends(vec![0])
            .build()
            .unwrap(), // Floating (same offset)
        ClientConfig::builder(2, 2)
            .offset(1)
            .depends(vec![1])
            .build()
            .unwrap(), // Non-floating (different offset)
    ]);

    let rules = scheduler_config.get_client_rules();
    assert_eq!(rules.len(), 3);
    assert!(!rules.get(&0).unwrap().is_floating);
    assert!(rules.get(&1).unwrap().is_floating);
    assert!(!rules.get(&2).unwrap().is_floating);
}

#[test]
fn test_scheduler_config_validate_dependencies() {
    let scheduler_config = create_config(vec![
        ClientConfig::new(0, 2).unwrap(),
        ClientConfig::builder(1, 3)
            .depends(vec![0])
            .build()
            .unwrap(), // Error: different interval
        ClientConfig::builder(2, 2)
            .start_cycle(1)
            .depends(vec![0])
            .build()
            .unwrap(), // Error: different start_cycle
        ClientConfig::builder(3, 2)
            .depends(vec![999])
            .build()
            .unwrap(), // Error: missing CID 999
        ClientConfig::builder(4, 2)
            .depends(vec![0])
            .build()
            .unwrap(), // Valid
        ClientConfig::builder(5, 2)
            .depends(vec![6])
            .build()
            .unwrap(), // Error: CID 6 has larger offset
        ClientConfig::builder(6, 2).offset(1).build().unwrap(),
    ]);

    let err = scheduler_config.validate().unwrap_err();
    assert!(err.server_errors.is_empty());
    let errors = err.client_errors;
    assert_eq!(errors.len(), 4);

    let cid1 = errors.get(&1).unwrap();
    assert_eq!(cid1.len(), 1);
    assert!(cid1[0].contains("different interval"));

    let cid2 = errors.get(&2).unwrap();
    assert_eq!(cid2.len(), 1);
    assert!(cid2[0].contains("Dependent process CID:000 has different start_cycle (0 vs 1)"));

    let cid3 = errors.get(&3).unwrap();
    assert_eq!(cid3.len(), 1);
    assert!(cid3[0].contains("does not exist"));

    let cid5 = errors.get(&5).unwrap();
    assert_eq!(cid5.len(), 1);
    assert!(cid5[0].contains("larger offset"));
}

#[test]
fn test_scheduler_config_validate_duplicate_cid() {
    let scheduler_config = create_config(vec![
        ClientConfig::new(10, 2).unwrap(),
        ClientConfig::new(10, 2).unwrap(),
    ]);

    let err = scheduler_config.validate().unwrap_err();
    assert!(err.server_errors.is_empty());
    assert_eq!(err.client_errors.len(), 1);
    let cid10 = err.client_errors.get(&10).unwrap();
    assert_eq!(cid10.len(), 1);
    assert!(cid10[0].contains("Duplicate client ID"));
}

#[test]
fn test_scheduler_config_validate_circular_mutual_dependency() {
    let scheduler_config = create_config(vec![
        // Healthy tree (100 -> 101).
        ClientConfig::new(100, 1).unwrap(),
        ClientConfig::builder(101, 1)
            .depends(vec![100])
            .build()
            .unwrap(),
        // Mutual dependency (010 <-> 011).
        ClientConfig::builder(10, 1)
            .depends(vec![11])
            .build()
            .unwrap(),
        ClientConfig::builder(11, 1)
            .depends(vec![10])
            .build()
            .unwrap(),
    ]);

    let errors = scheduler_config.validate().unwrap_err().client_errors;
    assert_eq!(errors.len(), 2);

    let expected_msg = "Circular dependency detected: 010 -> 011 -> 010";
    for cid in [10, 11] {
        let errs = errors.get(&cid).unwrap();
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0], expected_msg);
    }
}

#[test]
fn test_scheduler_config_validate_circular_whole_loop() {
    let scheduler_config = create_config(vec![
        // Healthy tree (100 -> 101).
        ClientConfig::new(100, 1).unwrap(),
        ClientConfig::builder(101, 1)
            .depends(vec![100])
            .build()
            .unwrap(),
        // Whole loop (020 -> 022 -> 021 -> 020).
        ClientConfig::builder(20, 1)
            .depends(vec![22])
            .build()
            .unwrap(),
        ClientConfig::builder(21, 1)
            .depends(vec![20])
            .build()
            .unwrap(),
        ClientConfig::builder(22, 1)
            .depends(vec![21])
            .build()
            .unwrap(),
    ]);

    let errors = scheduler_config.validate().unwrap_err().client_errors;
    assert_eq!(errors.len(), 3);

    let expected_msg = "Circular dependency detected: 020 -> 022 -> 021 -> 020";
    for cid in [20, 21, 22] {
        let errs = errors.get(&cid).unwrap();
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0], expected_msg);
    }
}

#[test]
fn test_scheduler_config_validate_circular_mid_path_loop() {
    let scheduler_config = create_config(vec![
        // Healthy tree (100 -> 101).
        ClientConfig::new(100, 1).unwrap(),
        ClientConfig::builder(101, 1)
            .depends(vec![100])
            .build()
            .unwrap(),
        // Mid-path loop (030 -> 031 <-> 032).
        ClientConfig::new(30, 1).unwrap(),
        ClientConfig::builder(31, 1)
            .depends(vec![30, 32])
            .build()
            .unwrap(),
        ClientConfig::builder(32, 1)
            .depends(vec![31])
            .build()
            .unwrap(),
    ]);

    let errors = scheduler_config.validate().unwrap_err().client_errors;
    assert_eq!(errors.len(), 2);

    let expected_msg = "Circular dependency detected: 031 -> 032 -> 031";
    for cid in [31, 32] {
        let errs = errors.get(&cid).unwrap();
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0], expected_msg);
    }
}

#[test]
fn test_scheduler_config_validate_error_aggregation() {
    // Server-only error.
    let server_only = SchedulerConfig {
        server_config: ServerConfig {
            cycle_time_ms: 0,
            ..Default::default()
        },
        client_configs: vec![ClientConfig::new(1, 2).unwrap()],
    };
    let err = server_only.validate().unwrap_err();
    assert_eq!(err.server_errors.len(), 1);
    assert!(err.client_errors.is_empty());
    assert!(err.to_string().starts_with("[ServerConfig] "));
    assert!(!err.to_string().contains("[ClientConfig"));

    // Client-only error.
    let client_only = create_config(vec![ClientConfig {
        client_id: 1,
        start_cycle: 0,
        interval: 0,
        offset: 0,
        depends: Vec::new(),
        max_consecutive_faults: 0,
        display_name: String::new(),
        expected_duration_ms: 0,
    }]);
    let err = client_only.validate().unwrap_err();
    assert!(err.server_errors.is_empty());
    assert_eq!(err.client_errors.len(), 1);
    assert!(err.to_string().starts_with("[ClientConfig CID:001] "));

    // Combined server and multiple client errors format deterministically in ascending CID order.
    let combined = SchedulerConfig {
        server_config: ServerConfig {
            cycle_time_ms: 0,
            transport: TransportConfig::Udp {
                addr: "::1".to_string(),
                port: 0,
            },
            ..Default::default()
        },
        client_configs: vec![
            ClientConfig {
                client_id: 20,
                start_cycle: 0,
                interval: 0,
                offset: 0,
                depends: Vec::new(),
                max_consecutive_faults: 0,
                display_name: String::new(),
                expected_duration_ms: 0,
            },
            ClientConfig {
                client_id: 5,
                start_cycle: 0,
                interval: 2,
                offset: 2,
                depends: Vec::new(),
                max_consecutive_faults: 0,
                display_name: String::new(),
                expected_duration_ms: 0,
            },
        ],
    };
    let err = combined.validate().unwrap_err();
    assert_eq!(err.server_errors.len(), 3);
    assert_eq!(err.client_errors.len(), 2);

    let display = err.to_string();
    let server_pos = display.find("[ServerConfig]").unwrap();
    let cid5_pos = display.find("[ClientConfig CID:005]").unwrap();
    let cid20_pos = display.find("[ClientConfig CID:020]").unwrap();
    assert!(server_pos < cid5_pos && cid5_pos < cid20_pos);
}

#[test]
fn test_scheduler_config_toml_roundtrip() {
    let scheduler_config = SchedulerConfig {
        server_config: ServerConfig {
            cycle_time_ms: 25,
            startup_timeout_ms: 30000,
            shutdown_timeout_ms: 5000,
            stats_interval_cycle: 100,
            log_level: "debug".to_string(),
            log_file_dir: "./logs".to_string(),
            log_file_level: "info".to_string(),
            transport: TransportConfig::Udp {
                addr: "0.0.0.0".to_string(),
                port: 8888,
            },
        },
        client_configs: vec![
            ClientConfig::builder(1, 2)
                .max_consecutive_faults(5)
                .display_name("Lead")
                .expected_duration_ms(10)
                .build()
                .unwrap(),
            ClientConfig::builder(2, 2)
                .depends(vec![1])
                .build()
                .unwrap(),
        ],
    };

    let serialized = toml::to_string(&scheduler_config).unwrap();
    // Verify serialized server_config keys preserve the canonical group order ahead of [server_config.transport].
    let expected_keys = [
        "cycle_time_ms",
        "startup_timeout_ms",
        "shutdown_timeout_ms",
        "stats_interval_cycle",
        "log_level",
        "log_file_dir",
        "log_file_level",
        "[server_config.transport]",
    ];
    let mut prev_pos = None;
    for key in expected_keys {
        let pos = serialized
            .find(key)
            .unwrap_or_else(|| panic!("Missing key '{}' in serialized TOML:\n{}", key, serialized));
        if let Some(prev) = prev_pos {
            assert!(
                prev < pos,
                "Expected '{}' after previous key in serialized TOML:\n{}",
                key,
                serialized
            );
        }
        prev_pos = Some(pos);
    }

    let deserialized: SchedulerConfig = toml::from_str(&serialized).unwrap();
    assert!(deserialized.validate().is_ok());
    assert_eq!(deserialized.server_config.cycle_time_ms, 25);
    assert_eq!(deserialized.server_config.startup_timeout_ms, 30000);
    assert_eq!(deserialized.server_config.shutdown_timeout_ms, 5000);
    assert_eq!(deserialized.server_config.stats_interval_cycle, 100);
    assert_eq!(deserialized.server_config.log_level, "debug");
    assert_eq!(deserialized.server_config.log_file_dir, "./logs");
    assert_eq!(deserialized.server_config.log_file_level, "info");
    assert_eq!(
        deserialized.server_config.transport,
        TransportConfig::Udp {
            addr: "0.0.0.0".to_string(),
            port: 8888,
        }
    );
    assert_eq!(deserialized.client_configs.len(), 2);
    assert_eq!(deserialized.client_configs[0].max_consecutive_faults, 5);
    assert_eq!(deserialized.client_configs[0].display_name, "Lead");
    assert_eq!(deserialized.client_configs[1].max_consecutive_faults, 0);
    assert_eq!(deserialized.client_configs[1].depends, vec![1]);
}
