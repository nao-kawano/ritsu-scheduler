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

#[test]
fn test_client_config_validation() {
    // Valid config.
    assert!(ClientConfig::new(1, 2).is_ok());

    // Invalid CID.
    assert!(ClientConfig::new(CLIENT_ID_MAX + 1, 2).is_err());

    // Invalid interval.
    assert!(ClientConfig::new(1, 0).is_err());

    // Invalid offset.
    assert!(ClientConfig::builder(1, 2).offset(2).build().is_err());

    // Invalid depends.
    assert!(
        ClientConfig::builder(1, 2)
            .depends(vec![CLIENT_ID_MAX + 1])
            .build()
            .is_err()
    );

    // Self-dependency.
    assert!(
        ClientConfig::builder(1, 2)
            .depends(vec![1])
            .build()
            .is_err()
    );

    // Duplicate dependency.
    assert!(
        ClientConfig::builder(1, 2)
            .depends(vec![10, 10])
            .build()
            .is_err()
    );
}

#[test]
fn test_client_config_error() {
    let invalid_cid = CLIENT_ID_MAX + 1;
    let err = ClientConfig::builder(invalid_cid, 1).build().unwrap_err();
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
}

#[test]
fn test_client_config_builder() {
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

    // Verify default optional fields are 0.
    let default_config = ClientConfig::new(2, 4).unwrap();
    assert_eq!(default_config.start_cycle, 0);
    assert_eq!(default_config.max_consecutive_faults, 0);
}

fn create_config(client_configs: Vec<ClientConfig>) -> SchedulerConfig {
    SchedulerConfig {
        server_config: ServerConfig {
            cycle_time_ms: 100,
            transport: TransportConfig::Udp {
                addr: "127.0.0.1".to_string(),
                port: 8080,
            },
            ..Default::default()
        },
        client_configs,
    }
}

#[test]
fn test_get_client_rules_valid() {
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
    assert_eq!(rules.get(&0).unwrap().is_floating, false);
    assert_eq!(rules.get(&1).unwrap().is_floating, true);
    assert_eq!(rules.get(&2).unwrap().is_floating, false);
}

#[test]
fn test_get_client_rules_invalid_all_errors() {
    let scheduler_config = create_config(vec![
        ClientConfig::new(0, 2).unwrap(),
        ClientConfig::builder(1, 3)
            .depends(vec![0])
            .build()
            .unwrap(), // Error: Different interval
        ClientConfig::builder(2, 2)
            .depends(vec![0])
            .build()
            .unwrap(), // Valid
        ClientConfig::builder(3, 2)
            .depends(vec![999])
            .build()
            .unwrap(), // Error: Missing CID 999
        ClientConfig::builder(4, 2)
            .depends(vec![2])
            .build()
            .unwrap(), // Valid
        ClientConfig::builder(5, 2)
            .depends(vec![6])
            .build()
            .unwrap(), // Error: CID 6 has future offset
        ClientConfig::builder(6, 2).offset(1).build().unwrap(),
    ]);

    let result = scheduler_config.validate();
    assert!(result.is_err());
    let err = result.err().unwrap();
    assert!(err.server_errors.is_empty());
    let errors = err.client_errors;

    // Check if all expected errors are collected for specific CIDs.
    assert_eq!(errors.len(), 3);
    assert!(
        errors
            .get(&1)
            .unwrap()
            .iter()
            .any(|e| e.contains("different interval"))
    );
    assert!(
        errors
            .get(&3)
            .unwrap()
            .iter()
            .any(|e| e.contains("does not exist"))
    );
    assert!(
        errors
            .get(&5)
            .unwrap()
            .iter()
            .any(|e| e.contains("larger offset"))
    );
}

#[test]
fn test_get_client_rules_duplicate_cid() {
    let scheduler_config = create_config(vec![
        ClientConfig::new(10, 2).unwrap(),
        ClientConfig::new(10, 2).unwrap(),
    ]);

    let result = scheduler_config.validate();
    assert!(result.is_err());
    let err = result.err().unwrap();
    assert!(err.server_errors.is_empty());
    let errors = err.client_errors;

    assert_eq!(errors.len(), 1);
    assert!(
        errors
            .get(&10)
            .unwrap()
            .iter()
            .any(|e| e.contains("Duplicate client ID"))
    );
}

#[test]
fn test_circular_mutual_dependency() {
    let scheduler_config = create_config(vec![
        // Healthy Tree (X -> Y)
        ClientConfig::new(100, 1).unwrap(),
        ClientConfig::builder(101, 1)
            .depends(vec![100])
            .build()
            .unwrap(),
        // Mutual dependency (A <-> B)
        ClientConfig::builder(10, 1)
            .depends(vec![11])
            .build()
            .unwrap(),
        ClientConfig::builder(11, 1)
            .depends(vec![10])
            .build()
            .unwrap(),
    ]);

    let errors = scheduler_config
        .validate()
        .err()
        .expect("Should find errors")
        .client_errors;

    // Healthy processes must NOT have errors
    assert!(!errors.contains_key(&100));
    assert!(!errors.contains_key(&101));

    // Broken processes must have circular error
    let expected_msg = "Circular dependency detected: 010 -> 011 -> 010";
    assert!(
        errors
            .get(&10)
            .unwrap()
            .iter()
            .any(|e| e.contains(expected_msg))
    );
    assert!(
        errors
            .get(&11)
            .unwrap()
            .iter()
            .any(|e| e.contains(expected_msg))
    );
}

#[test]
fn test_circular_whole_loop() {
    let scheduler_config = create_config(vec![
        // Healthy Tree (X -> Y)
        ClientConfig::new(100, 1).unwrap(),
        ClientConfig::builder(101, 1)
            .depends(vec![100])
            .build()
            .unwrap(),
        // Whole loop (A -> C -> B -> A)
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

    let errors = scheduler_config
        .validate()
        .err()
        .expect("Should find errors")
        .client_errors;

    // Healthy processes must NOT have errors
    assert!(!errors.contains_key(&100));
    assert!(!errors.contains_key(&101));

    let expected_msg = "Circular dependency detected: 020 -> 022 -> 021 -> 020";
    assert!(
        errors
            .get(&20)
            .unwrap()
            .iter()
            .any(|e| e.contains(expected_msg))
    );
    assert!(
        errors
            .get(&21)
            .unwrap()
            .iter()
            .any(|e| e.contains(expected_msg))
    );
    assert!(
        errors
            .get(&22)
            .unwrap()
            .iter()
            .any(|e| e.contains(expected_msg))
    );
}

#[test]
fn test_circular_mid_path_loop() {
    let scheduler_config = create_config(vec![
        // Healthy Tree (X -> Y)
        ClientConfig::new(100, 1).unwrap(),
        ClientConfig::builder(101, 1)
            .depends(vec![100])
            .build()
            .unwrap(),
        // Mid-path loop (A -> B <-> C)
        ClientConfig::new(30, 1).unwrap(), // healthy start
        ClientConfig::builder(31, 1)
            .depends(vec![30, 32])
            .build()
            .unwrap(), // depends on A AND C
        ClientConfig::builder(32, 1)
            .depends(vec![31])
            .build()
            .unwrap(), // depends on B
    ]);

    let errors = scheduler_config
        .validate()
        .err()
        .expect("Should find errors")
        .client_errors;

    // Healthy processes must NOT have errors
    assert!(!errors.contains_key(&100));
    assert!(!errors.contains_key(&101));
    assert!(!errors.contains_key(&30));

    // Broken processes must have circular error
    let expected_msg = "Circular dependency detected: 031 -> 032 -> 031";
    assert!(
        errors
            .get(&31)
            .unwrap()
            .iter()
            .any(|e| e.contains(expected_msg))
    );
    assert!(
        errors
            .get(&32)
            .unwrap()
            .iter()
            .any(|e| e.contains(expected_msg))
    );
}

#[test]
fn test_server_config_logging_defaults() {
    let toml_str = r#"
        cycle_time_ms = 50

        [transport]
        type = "udp"
        addr = "127.0.0.1"
        port = 7878
    "#;
    let config: ServerConfig = toml::from_str(toml_str).unwrap();
    assert_eq!(config.cycle_time_ms, 50);
    assert_eq!(config.startup_timeout_ms, 0);
    assert_eq!(config.shutdown_timeout_ms, 0);
    assert_eq!(config.stats_interval_cycle, 0);
    assert_eq!(config.log_level, "info");
    assert_eq!(config.log_file_dir, "");
    assert_eq!(config.log_file_level, "debug");
    assert_eq!(
        config.transport,
        TransportConfig::Udp {
            addr: "127.0.0.1".to_string(),
            port: 7878,
        }
    );
}

#[test]
fn test_server_config_default_trait() {
    let config = ServerConfig::default();
    assert_eq!(config.cycle_time_ms, 50);
    assert_eq!(config.startup_timeout_ms, 0);
    assert_eq!(config.shutdown_timeout_ms, 0);
    assert_eq!(config.stats_interval_cycle, 0);
    assert_eq!(config.log_level, "info");
    assert_eq!(config.log_file_dir, "");
    assert_eq!(config.log_file_level, "debug");
    assert_eq!(
        config.transport,
        TransportConfig::Udp {
            addr: "127.0.0.1".to_string(),
            port: 7878,
        }
    );
}

#[test]
fn test_server_config_logging_custom_values() {
    let toml_str = r#"
        cycle_time_ms = 100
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
    assert_eq!(config.cycle_time_ms, 100);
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
fn test_validate_dependent_start_cycle_mismatch() {
    let scheduler_config = create_config(vec![
        ClientConfig::builder(1, 2).start_cycle(0).build().unwrap(),
        ClientConfig::builder(2, 2)
            .start_cycle(1)
            .depends(vec![1])
            .build()
            .unwrap(),
    ]);

    let result = scheduler_config.validate();
    assert!(result.is_err());
    let err = result.err().unwrap();
    assert!(err.server_errors.is_empty());
    let errors = err.client_errors;
    assert_eq!(errors.len(), 1);
    let cid2_errors = errors.get(&2).unwrap();
    assert!(
        cid2_errors
            .iter()
            .any(|e| e.contains("Dependent process CID:001 has different start_cycle (0 vs 1)"))
    );
}

#[test]
fn test_client_config_toml_requires_start_cycle() {
    let valid_toml = r#"
        client_id = 1
        start_cycle = 0
        interval = 2
        offset = 0
        depends = []
    "#;
    let config: ClientConfig = toml::from_str(valid_toml).unwrap();
    assert_eq!(config.start_cycle, 0);

    let missing_start_cycle_toml = r#"
        client_id = 1
        interval = 2
        offset = 0
        depends = []
    "#;
    let result: Result<ClientConfig, _> = toml::from_str(missing_start_cycle_toml);
    assert!(result.is_err());

    let overflow_start_cycle_toml = r#"
        client_id = 1
        start_cycle = 256
        interval = 2
        offset = 0
        depends = []
    "#;
    let result: Result<ClientConfig, _> = toml::from_str(overflow_start_cycle_toml);
    assert!(result.is_err());
}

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

    let custom = TransportConfig::Udp {
        addr: "0.0.0.0".to_string(),
        port: 9001,
    };
    assert_eq!(custom.to_string(), "udp (0.0.0.0:9001)");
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

#[test]
fn test_transport_config_validation_ipv4_and_ports() {
    // Valid IPv4 addresses and boundary ports.
    for (addr, port) in [
        ("127.0.0.1", 1u16),
        ("0.0.0.0", 1023u16),
        ("192.168.1.10", 65535u16),
    ] {
        let transport = TransportConfig::Udp {
            addr: addr.to_string(),
            port,
        };
        assert!(
            transport.validate().is_ok(),
            "Expected valid transport {}:{}",
            addr,
            port
        );
    }

    // Invalid IPv4 addresses.
    for invalid_addr in ["::1", "localhost", "", "256.0.0.1", " 127.0.0.1"] {
        let transport = TransportConfig::Udp {
            addr: invalid_addr.to_string(),
            port: 7878,
        };
        let errs = transport.validate().unwrap_err();
        assert_eq!(errs.len(), 1);
        assert!(errs[0].contains("Invalid IPv4 address"));
    }

    // Invalid port 0.
    let zero_port = TransportConfig::Udp {
        addr: "127.0.0.1".to_string(),
        port: 0,
    };
    let errs = zero_port.validate().unwrap_err();
    assert_eq!(errs.len(), 1);
    assert!(errs[0].contains("Port must be between 1 and 65535"));
}

#[test]
fn test_server_config_toml_requires_transport_fields() {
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
        // Missing addr.
        r#"
            cycle_time_ms = 50
            [transport]
            type = "udp"
            port = 7878
        "#,
        // Missing port.
        r#"
            cycle_time_ms = 50
            [transport]
            type = "udp"
            addr = "127.0.0.1"
        "#,
        // Unknown transport type.
        r#"
            cycle_time_ms = 50
            [transport]
            type = "tcp"
            addr = "127.0.0.1"
            port = 7878
        "#,
    ];

    for raw in invalid_tomls {
        let parsed: Result<ServerConfig, _> = toml::from_str(raw);
        assert!(parsed.is_err(), "Expected parse failure for:\n{}", raw);
    }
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

#[test]
fn test_scheduler_config_validation_server_and_combined_errors() {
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
fn test_failsafe_config_toml_defaults_and_bounds() {
    // Legacy TOML omitting fail-safe fields defaults all new fields to 0 (disabled).
    let legacy_toml = r#"
        [server_config]
        cycle_time_ms = 50

        [server_config.transport]
        type = "udp"
        addr = "127.0.0.1"
        port = 7878

        [[client_configs]]
        client_id = 10
        start_cycle = 0
        interval = 2
        offset = 0
        depends = []
    "#;
    let legacy: SchedulerConfig = toml::from_str(legacy_toml).unwrap();
    assert!(legacy.validate().is_ok());
    assert_eq!(legacy.server_config.startup_timeout_ms, 0);
    assert_eq!(legacy.server_config.shutdown_timeout_ms, 0);
    assert_eq!(legacy.client_configs[0].max_consecutive_faults, 0);

    // Sub-cycle timeouts and upper type bounds are all accepted.
    let boundary_toml = r#"
        [server_config]
        cycle_time_ms = 50
        startup_timeout_ms = 1
        shutdown_timeout_ms = 4294967295

        [server_config.transport]
        type = "udp"
        addr = "127.0.0.1"
        port = 7878

        [[client_configs]]
        client_id = 10
        start_cycle = 0
        interval = 2
        offset = 0
        depends = []
        max_consecutive_faults = 255
    "#;
    let boundary: SchedulerConfig = toml::from_str(boundary_toml).unwrap();
    assert!(boundary.validate().is_ok());
    assert_eq!(boundary.server_config.startup_timeout_ms, 1);
    assert_eq!(boundary.server_config.shutdown_timeout_ms, u32::MAX);
    assert_eq!(boundary.client_configs[0].max_consecutive_faults, u8::MAX);

    // Value exceeding u8::MAX for max_consecutive_faults is rejected on deserialize.
    let overflow_toml = r#"
        client_id = 10
        start_cycle = 0
        interval = 2
        offset = 0
        depends = []
        max_consecutive_faults = 256
    "#;
    let result: Result<ClientConfig, _> = toml::from_str(overflow_toml);
    assert!(result.is_err());
}
