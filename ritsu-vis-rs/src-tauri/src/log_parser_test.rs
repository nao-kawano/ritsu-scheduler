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

use super::*;

use crate::types::{
    AbortEvent, AbortReason, ActualInstantEvent, ExecutionStatus, InstantEventType,
};

/* -------------------------------------------------------------------------- */
/* Test Fixtures (Embedded Real Server Logs)                                  */
/* -------------------------------------------------------------------------- */

const LOG_NORMAL: &str = include_str!("../fixtures/logs/server_normal.log");
const LOG_LEAD_OVERRUN: &str =
    include_str!("../fixtures/logs/server_lead_overrun_cascaded_skip.log");
const LOG_FOLLOW_OVERRUN: &str =
    include_str!("../fixtures/logs/server_follow_overrun_autonomous_skip.log");
const LOG_FAILSAFE_STARTUP_TIMEOUT: &str =
    include_str!("../fixtures/logs/server_failsafe_startup_timeout.log");
const LOG_FAILSAFE_CONSECUTIVE_FAULTS: &str =
    include_str!("../fixtures/logs/server_failsafe_consecutive_faults.log");
const LOG_FAILSAFE_SHUTDOWN_TIMEOUT: &str =
    include_str!("../fixtures/logs/server_failsafe_shutdown_timeout.log");

/* -------------------------------------------------------------------------- */
/* Test Helpers                                                               */
/* -------------------------------------------------------------------------- */

/// Line count of `MINIMAL_CONFIG_HEADER` so synthetic tests can assert exact `log_line_no`.
const MINIMAL_CONFIG_LINE_COUNT: u64 = 14;

/// Shared 14-line minimal embedded `<CONFIG>` header for synthetic edge-case logs.
const MINIMAL_CONFIG_HEADER: &str = concat!(
    "2026/09/06 00:00:00.000000 [INFO ] main - <CONFIG> [server_config]\n",
    "2026/09/06 00:00:00.001000 [INFO ] main - <CONFIG> cycle_time_ms = 50\n",
    "2026/09/06 00:00:00.002000 [INFO ] main - <CONFIG> stats_interval_cycle = 0\n",
    "2026/09/06 00:00:00.003000 [INFO ] main - <CONFIG> [server_config.transport]\n",
    "2026/09/06 00:00:00.004000 [INFO ] main - <CONFIG> type = \"udp\"\n",
    "2026/09/06 00:00:00.005000 [INFO ] main - <CONFIG> addr = \"127.0.0.1\"\n",
    "2026/09/06 00:00:00.006000 [INFO ] main - <CONFIG> port = 7878\n",
    "2026/09/06 00:00:00.007000 [INFO ] main - <CONFIG> [[client_configs]]\n",
    "2026/09/06 00:00:00.008000 [INFO ] main - <CONFIG> client_id = 1\n",
    "2026/09/06 00:00:00.009000 [INFO ] main - <CONFIG> start_cycle = 0\n",
    "2026/09/06 00:00:00.010000 [INFO ] main - <CONFIG> interval = 1\n",
    "2026/09/06 00:00:00.011000 [INFO ] main - <CONFIG> offset = 0\n",
    "2026/09/06 00:00:00.012000 [INFO ] main - <CONFIG> depends = []\n",
    "2026/09/06 00:00:00.013000 [INFO ] main - <CONFIG> expected_duration_ms = 10\n",
);

/// Builds a synthetic log string by prepending the shared minimal `<CONFIG>` header.
fn build_synthetic_log(stat_lines: &str) -> String {
    format!("{}{}", MINIMAL_CONFIG_HEADER, stat_lines)
}

/// Builds a synthetic log string with custom `[server_config.transport]` TOML lines.
fn build_synthetic_log_with_transport(transport_toml_lines: &[&str], stat_lines: &str) -> String {
    let mut log = String::from(concat!(
        "2026/09/06 00:00:00.000000 [INFO ] main - <CONFIG> [server_config]\n",
        "2026/09/06 00:00:00.001000 [INFO ] main - <CONFIG> cycle_time_ms = 50\n",
        "2026/09/06 00:00:00.002000 [INFO ] main - <CONFIG> stats_interval_cycle = 0\n",
        "2026/09/06 00:00:00.003000 [INFO ] main - <CONFIG> [server_config.transport]\n",
    ));
    for line in transport_toml_lines {
        log.push_str(&format!(
            "2026/09/06 00:00:00.004000 [INFO ] main - <CONFIG> {}\n",
            line
        ));
    }
    log.push_str(concat!(
        "2026/09/06 00:00:00.007000 [INFO ] main - <CONFIG> [[client_configs]]\n",
        "2026/09/06 00:00:00.008000 [INFO ] main - <CONFIG> client_id = 1\n",
        "2026/09/06 00:00:00.009000 [INFO ] main - <CONFIG> start_cycle = 0\n",
        "2026/09/06 00:00:00.010000 [INFO ] main - <CONFIG> interval = 1\n",
        "2026/09/06 00:00:00.011000 [INFO ] main - <CONFIG> offset = 0\n",
        "2026/09/06 00:00:00.012000 [INFO ] main - <CONFIG> depends = []\n",
        "2026/09/06 00:00:00.013000 [INFO ] main - <CONFIG> expected_duration_ms = 10\n",
    ));
    log.push_str(stat_lines);
    log
}

/// Parses an in-memory log string for unit testing.
fn parse_log_str(content: &str) -> Result<LogStore, String> {
    parse_log(content.as_bytes())
}

/// Counts instant events matching a specific `InstantEventType`.
fn count_events(events: &[ActualInstantEvent], event_type: InstantEventType) -> usize {
    events.iter().filter(|e| e.event_type == event_type).count()
}

/* -------------------------------------------------------------------------- */
/* API & Helper Unit Tests                                                    */
/* -------------------------------------------------------------------------- */

/// Validates unsigned and signed integer extraction, including negative cycles and missing keys.
#[test]
fn test_extract_field_unsigned_and_signed() {
    assert_eq!(
        extract_field::<u64>("CYC:000000000010 START", "CYC:"),
        Some(10)
    );
    assert_eq!(
        extract_field::<i64>("CYC:-00000000001 ABORT (Reason: StartupTimeout)", "CYC:"),
        Some(-1)
    );
    assert_eq!(
        extract_field::<u64>("CYC:-00000000001 ABORT (Reason: StartupTimeout)", "CYC:"),
        None
    );
    assert_eq!(
        extract_field::<u16>("CYC:000000000010 ABORT (Reason: FailSafe, CID:010)", "CID:"),
        Some(10)
    );
    assert_eq!(extract_field::<i64>("CYC:- START", "CYC:"), None);
    assert_eq!(extract_field::<u16>("CYC:000000000010 START", "CID:"), None);
}

/// Validates cycle-start/ABORT line classification and Reason parsing including forward-compatible fallback.
#[test]
fn test_is_abort_event_and_parse_abort_reason() {
    assert!(is_cycle_start("CYC:000000000000 START"));
    assert!(!is_cycle_start("CYC:-00000000001 ABORT (Reason: RESTART)"));
    assert!(!is_cycle_start("CYC:000000000000 ABORT (Reason: START)"));
    assert!(!is_cycle_start(
        "CYC:-00000000001 [Manager] Starting -> Running"
    ));
    assert!(!is_cycle_start(
        "CYC:000000000000 CID:010 MID:2 Ready -> Running (Cycle)"
    ));

    assert!(is_abort_event(
        "CYC:-00000000001 ABORT (Reason: StartupTimeout)"
    ));
    assert!(is_abort_event(
        "CYC:000000000010 ABORT (Reason: FailSafe, CID:010)"
    ));
    assert!(is_abort_event("CYC:-00000000001 ABORT (Reason: RESTART)"));
    assert!(is_abort_event("CYC:000000000000 ABORT (Reason: START)"));
    assert!(!is_abort_event("CYC:000000000000 START"));
    assert!(!is_abort_event(
        "CYC:000000000000 CID:010 MID:2 Ready -> Running (Cycle)"
    ));

    assert_eq!(
        parse_abort_reason("CYC:000000000010 ABORT (Reason: CycleLimitReached)"),
        AbortReason::CycleLimitReached
    );
    assert_eq!(
        parse_abort_reason("CYC:-00000000001 ABORT (Reason: Shutdown)"),
        AbortReason::Shutdown
    );
    assert_eq!(
        parse_abort_reason("CYC:-00000000001 ABORT (Reason: StartupTimeout)"),
        AbortReason::StartupTimeout
    );
    assert_eq!(
        parse_abort_reason("CYC:000000000010 ABORT (Reason: FailSafe, CID:010)"),
        AbortReason::FailSafe
    );
    assert_eq!(
        parse_abort_reason("CYC:000000000004 ABORT (Reason: ShutdownTimeout)"),
        AbortReason::ShutdownTimeout
    );
    assert_eq!(
        parse_abort_reason("CYC:000000000000 ABORT (Reason: FutureReason, CID:001)"),
        AbortReason::Unknown("FutureReason".to_string())
    );
    assert_eq!(
        parse_abort_reason("CYC:000000000000 ABORT ()"),
        AbortReason::Unknown(String::new())
    );
}

/// Validates parsing of embedded `<CONFIG>` transport sections for UDP, TCP, and UDS.
#[test]
fn test_parse_embedded_config_transports() {
    let stat_line =
        "2026/09/06 00:00:00.100000 [DEBUG] process_running - <STAT> CYC:000000000000 START\n";

    let cases: Vec<(&[&str], ritsu_config::TransportConfig)> = vec![
        (
            &["type = \"udp\"", "addr = \"127.0.0.1\"", "port = 7901"],
            ritsu_config::TransportConfig::Udp {
                addr: "127.0.0.1".to_string(),
                port: 7901,
            },
        ),
        (
            &["type = \"tcp\"", "addr = \"127.0.0.1\"", "port = 7902"],
            ritsu_config::TransportConfig::Tcp {
                addr: "127.0.0.1".to_string(),
                port: 7902,
            },
        ),
        (
            &["type = \"uds\"", "path = \"./ritsu.sock\""],
            ritsu_config::TransportConfig::Uds {
                path: "./ritsu.sock".to_string(),
            },
        ),
    ];

    for (transport_lines, expected) in cases {
        let log = build_synthetic_log_with_transport(transport_lines, stat_line);
        let store = parse_log_str(&log)
            .unwrap_or_else(|e| panic!("Failed to parse {:?} embedded config: {}", expected, e));
        assert_eq!(store.summary.config.server_config.transport, expected);
    }
}

/// Validates error reporting when configuration header is missing.
#[test]
fn test_parse_error_missing_config() {
    let log_without_config =
        "2026/09/06 00:01:24.752311 [DEBUG] process_running - <STAT> CYC:000000000000 START\n";
    let result = parse_log_str(log_without_config);
    assert!(result.is_err());
    assert!(result.unwrap_err().contains("No <CONFIG> lines found"));
}

/// Validates error reporting when embedded server transport configuration is invalid.
#[test]
fn test_parse_error_invalid_server_config() {
    let stat_line =
        "2026/09/06 00:00:00.100000 [DEBUG] process_running - <STAT> CYC:000000000000 START\n";
    let over_limit_path = format!(
        "path = \"{}\"",
        "a".repeat(ritsu_config::UDS_PATH_MAX_LEN + 1)
    );

    let cases: Vec<(&str, Vec<&str>)> = vec![
        (
            "udp invalid ip and port",
            vec!["type = \"udp\"", "addr = \"invalid-ip\"", "port = 0"],
        ),
        (
            "tcp invalid ip and port",
            vec!["type = \"tcp\"", "addr = \"invalid-ip\"", "port = 0"],
        ),
        ("uds empty path", vec!["type = \"uds\"", "path = \"\""]),
        (
            "uds path exceeding max length",
            vec!["type = \"uds\"", over_limit_path.as_str()],
        ),
    ];

    for (label, transport_lines) in cases {
        let log = build_synthetic_log_with_transport(&transport_lines, stat_line);
        let result = parse_log_str(&log);
        let err = match result {
            Ok(_) => panic!("Expected invalid config ({}) to fail", label),
            Err(e) => e,
        };
        assert!(
            err.contains("[ServerConfig]"),
            "Expected [ServerConfig] error for {}, got {:?}",
            label,
            err
        );
    }
}

/* -------------------------------------------------------------------------- */
/* Synthetic Edge-Case Scenario Tests                                         */
/* -------------------------------------------------------------------------- */

/// Validates positive, negative, and zero cycle-to-cycle start jitter calculation and summary bounds.
#[test]
fn test_parse_cycle_jitter_positive_and_negative() {
    let log = build_synthetic_log(
        "2026/09/06 00:00:00.100000 [DEBUG] process_running - <STAT> CYC:000000000000 START\n\
         2026/09/06 00:00:00.150250 [DEBUG] process_running - <STAT> CYC:000000000001 START\n\
         2026/09/06 00:00:00.199900 [DEBUG] process_running - <STAT> CYC:000000000002 START\n\
         2026/09/06 00:00:00.249900 [DEBUG] process_running - <STAT> CYC:000000000003 START\n",
    );
    let store = parse_log_str(&log).expect("Failed to parse signed jitter synthetic log");

    assert_eq!(store.cycles.len(), 4);
    assert_eq!(store.cycles[0].start_us, 0);
    assert_eq!(store.cycles[0].start_jitter_us, 0);
    assert_eq!(store.cycles[1].start_us, 50_250);
    assert_eq!(store.cycles[1].start_jitter_us, 250);
    assert_eq!(store.cycles[2].start_us, 99_900);
    assert_eq!(store.cycles[2].start_jitter_us, -350);
    assert_eq!(store.cycles[3].start_us, 149_900);
    assert_eq!(store.cycles[3].start_jitter_us, 0);

    let jitter = store
        .summary
        .stats
        .jitter
        .as_ref()
        .expect("jitter stats should exist");
    assert_eq!(jitter.min_us, -350);
    assert_eq!(jitter.max_us, 250);
}

/// Validates suppression of duplicate executions upon UDP retransmission.
#[test]
fn test_parse_retransmission_guard() {
    let log = build_synthetic_log(
        "2026/09/06 00:00:00.050000 [DEBUG] process_starting - <STAT> CYC:-00000000001 CID:001 MID:1 JOIN\n\
         2026/09/06 00:00:00.051000 [WARN ] process_starting - <STAT> CYC:-00000000001 CID:001 MID:1 JOIN (Retransmit)\n\
         2026/09/06 00:00:00.100000 [DEBUG] process_running - <STAT> CYC:000000000000 START\n\
         2026/09/06 00:00:00.101000 [DEBUG] process_running - <STAT> CYC:000000000000 CID:001 MID:2 Ready -> Running (Cycle)\n\
         2026/09/06 00:00:00.102000 [WARN ] process_running - <STAT> CYC:000000000000 CID:001 MID:2 Running -> Running (Retransmit)\n\
         2026/09/06 00:00:00.111000 [DEBUG] process_running - <STAT> CYC:000000000000 CID:001 MID:2 Running -> Idle\n",
    );
    let store = parse_log_str(&log).expect("Failed to parse retransmit synthetic log");

    let events = store
        .instant_events_by_cid
        .get(&1)
        .expect("Events for CID 1 not found");

    // Startup JOIN and JOIN (Retransmit) prior to Cycle 0 START must be ignored.
    // In-cycle Retransmit event must be captured with its cycle number.
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_type, InstantEventType::Retransmit);
    assert_eq!(events[0].cycle, 0);
    assert_eq!(events[0].time_us, 2_000);

    // Retransmit log must not generate duplicate execution bars.
    let execs = store
        .executions_by_cid
        .get(&1)
        .expect("Executions for CID 1 not found");
    assert_eq!(execs.len(), 1);
    assert_eq!(execs[0].status, ExecutionStatus::Normal);
}

/// Validates closing of in-progress overrun bars and concurrency metrics on Overrun -> Idle recovery.
#[test]
fn test_parse_overrun_to_idle_recovery() {
    let log = build_synthetic_log(
        "2026/09/06 00:00:00.100000 [DEBUG] process_running - <STAT> CYC:000000000000 START\n\
         2026/09/06 00:00:00.101000 [DEBUG] process_running - <STAT> CYC:000000000000 CID:001 MID:2 Ready -> Running (Cycle)\n\
         2026/09/06 00:00:00.150000 [DEBUG] process_running - <STAT> CYC:000000000001 START\n\
         2026/09/06 00:00:00.151000 [WARN ] process_running - <STAT> CYC:000000000001 CID:001 MID:2 Running -> Overrun\n\
         2026/09/06 00:00:00.210000 [WARN ] process_running - <STAT> CYC:000000000001 CID:001 MID:2 Overrun -> Idle (Late)\n\
         2026/09/06 00:00:00.211000 [DEBUG] process_running - <STAT> CYC:000000000001 CID:001 MID:3 Idle -> Ready\n\
         2026/09/06 00:00:00.250000 [DEBUG] process_running - <STAT> CYC:000000000002 START\n\
         2026/09/06 00:00:00.251000 [DEBUG] process_running - <STAT> CYC:000000000002 CID:001 MID:3 Ready -> Running (Cycle)\n\
         2026/09/06 00:00:00.261000 [DEBUG] process_running - <STAT> CYC:000000000002 CID:001 MID:3 Running -> Idle\n",
    );
    let store = parse_log_str(&log).expect("Failed to parse Overrun -> Idle recovery log");

    // Verify both the recovered overrun bar and the subsequent normal bar are closed properly.
    let execs = store
        .executions_by_cid
        .get(&1)
        .expect("Executions for CID 1 not found");
    assert_eq!(execs.len(), 2);

    assert_eq!(execs[0].status, ExecutionStatus::Overrun);
    assert_eq!(execs[0].cycle, 0);
    assert_eq!(execs[0].start_us, 1_000);
    assert_eq!(execs[0].duration_us, 109_000);
    assert_eq!(execs[0].log_line_no_start, MINIMAL_CONFIG_LINE_COUNT + 2);
    assert_eq!(
        execs[0].log_line_no_end,
        Some(MINIMAL_CONFIG_LINE_COUNT + 5)
    );

    assert_eq!(execs[1].status, ExecutionStatus::Normal);
    assert_eq!(execs[1].cycle, 2);
    assert_eq!(execs[1].start_us, 151_000);
    assert_eq!(execs[1].duration_us, 10_000);
    assert_eq!(execs[1].log_line_no_start, MINIMAL_CONFIG_LINE_COUNT + 8);
    assert_eq!(
        execs[1].log_line_no_end,
        Some(MINIMAL_CONFIG_LINE_COUNT + 9)
    );

    // Verify exact instant event sequence with no Retransmit event emitted.
    let events = store
        .instant_events_by_cid
        .get(&1)
        .expect("Events for CID 1 not found");
    assert_eq!(events.len(), 3);
    assert_eq!(events[0].event_type, InstantEventType::Overrun);
    assert_eq!(events[0].cycle, 1);
    assert_eq!(events[0].time_us, 51_000);
    assert_eq!(events[1].event_type, InstantEventType::Late);
    assert_eq!(events[1].cycle, 1);
    assert_eq!(events[1].time_us, 110_000);
    assert_eq!(events[2].event_type, InstantEventType::Ready);
    assert_eq!(events[2].cycle, 1);
    assert_eq!(events[2].time_us, 111_000);
    assert_eq!(count_events(events, InstantEventType::Retransmit), 0);

    // Verify active concurrency decrements cleanly on Overrun -> Idle without leaking.
    let metric_points: Vec<(u64, u32)> = store
        .metrics
        .iter()
        .map(|p| (p.time_us, p.running_count))
        .collect();
    assert_eq!(
        metric_points,
        vec![(1_000, 1), (110_000, 0), (151_000, 1), (161_000, 0)]
    );

    // Confirm the in-progress execution was closed prior to finish().
    assert_eq!(store.summary.stats.clients[0].incomplete_count, 0);
}

/// Validates Shutdown ABORT parsing during both Starting (pre-origin) and Running phases.
#[test]
fn test_parse_abort_shutdown_starting_and_running() {
    let log_starting_shutdown = build_synthetic_log(
        "2026/09/06 00:00:00.250000 [INFO ] process - <STAT> CYC:-00000000001 ABORT (Reason: Shutdown)\n",
    );
    let store_starting =
        parse_log_str(&log_starting_shutdown).expect("Failed to parse Starting shutdown log");
    assert_eq!(store_starting.summary.total_cycles, 0);
    assert_eq!(
        store_starting.summary.abort_events,
        vec![AbortEvent {
            log_line_no: MINIMAL_CONFIG_LINE_COUNT + 1,
            cycle: -1,
            time_us: None,
            reason: AbortReason::Shutdown,
            cid: None,
        }]
    );

    let log_running_shutdown = build_synthetic_log(
        "2026/09/06 00:00:00.100000 [DEBUG] process_running - <STAT> CYC:000000000000 START\n\
         2026/09/06 00:00:00.150000 [DEBUG] process_running - <STAT> CYC:000000000001 START\n\
         2026/09/06 00:00:00.175000 [INFO ] process - <STAT> CYC:000000000001 ABORT (Reason: Shutdown)\n",
    );
    let store_running =
        parse_log_str(&log_running_shutdown).expect("Failed to parse Running shutdown log");
    assert_eq!(store_running.summary.total_cycles, 2);
    assert_eq!(
        store_running.summary.abort_events,
        vec![AbortEvent {
            log_line_no: MINIMAL_CONFIG_LINE_COUNT + 3,
            cycle: 1,
            time_us: Some(75_000),
            reason: AbortReason::Shutdown,
            cid: None,
        }]
    );
}

/// Validates CycleLimitReached and forward-compatible Unknown ABORT reason parsing.
#[test]
fn test_parse_abort_cycle_limit_and_unknown_reason() {
    let log_mixed_reasons = build_synthetic_log(
        "2026/09/06 00:00:00.100000 [DEBUG] process_running - <STAT> CYC:000000000000 START\n\
         2026/09/06 00:00:00.120000 [WARN ] process_running - <STAT> CYC:000000000000 ABORT (Reason: CycleLimitReached)\n\
         2026/09/06 00:00:00.140000 [WARN ] process_running - <STAT> CYC:000000000000 ABORT (Reason: FutureReason, CID:001)\n\
         2026/09/06 00:00:00.160000 [WARN ] process_running - <STAT> CYC:000000000000 ABORT (Reason: RESTART, CID:001)\n",
    );
    let store = parse_log_str(&log_mixed_reasons)
        .expect("Failed to parse CycleLimitReached and Unknown abort reasons");
    assert_eq!(store.cycles.len(), 1);
    assert_eq!(
        store.summary.abort_events,
        vec![
            AbortEvent {
                log_line_no: MINIMAL_CONFIG_LINE_COUNT + 2,
                cycle: 0,
                time_us: Some(20_000),
                reason: AbortReason::CycleLimitReached,
                cid: None,
            },
            AbortEvent {
                log_line_no: MINIMAL_CONFIG_LINE_COUNT + 3,
                cycle: 0,
                time_us: Some(40_000),
                reason: AbortReason::Unknown("FutureReason".to_string()),
                cid: Some(1),
            },
            AbortEvent {
                log_line_no: MINIMAL_CONFIG_LINE_COUNT + 4,
                cycle: 0,
                time_us: Some(60_000),
                reason: AbortReason::Unknown("RESTART".to_string()),
                cid: Some(1),
            },
        ]
    );
}

/// Validates graceful closing of in-flight execution when log ends abruptly.
#[test]
fn test_parse_truncated_log_safety() {
    // Slice real log up to line 61:
    // Line 60 is CYC:0 START, Line 61 is CID:010 Ready -> Running (task start).
    // Truncating at line 61 leaves CID 10 in-flight (before Line 62: Running -> Idle).
    let truncated_log: String = LOG_NORMAL.lines().take(61).collect::<Vec<_>>().join("\n");
    let store = parse_log_str(&truncated_log).expect("Should safely handle truncated log");

    let execs_cid10 = store.executions_by_cid.get(&10).expect("CID 10 not found");
    assert_eq!(execs_cid10.len(), 1);
    assert_eq!(execs_cid10[0].log_line_no_end, None);
    assert_eq!(execs_cid10[0].status, ExecutionStatus::Normal);
}

/* -------------------------------------------------------------------------- */
/* Real Server Log Scenario Tests                                             */
/* -------------------------------------------------------------------------- */

/// Validates complete parsing and legacy `<CONFIG>` compatibility using a real normal server log.
#[test]
fn test_parse_real_log_normal() {
    let store = parse_log_str(LOG_NORMAL).expect("Failed to parse real normal log");

    // Verify configuration, backward compatibility defaults, and summary metadata
    assert_eq!(
        store.summary.config.server_config.transport,
        ritsu_config::TransportConfig::Udp {
            addr: "127.0.0.1".to_string(),
            port: 7901,
        }
    );
    assert_eq!(store.summary.config.server_config.cycle_time_ms, 50);
    assert_eq!(store.summary.config.server_config.startup_timeout_ms, 0);
    assert_eq!(store.summary.config.server_config.shutdown_timeout_ms, 0);
    assert_eq!(store.summary.config.client_configs.len(), 3);
    assert!(
        store
            .summary
            .config
            .client_configs
            .iter()
            .all(|c| c.max_consecutive_faults == 0)
    );
    assert!(store.summary.abort_events.is_empty());
    assert_eq!(store.summary.total_cycles, 9); // CYC: 0 to 8
    assert!(!store.summary.is_truncated);
    assert!(store.summary.total_duration_us > 400_000);

    // Verify cycle sequence and sub-millisecond timing
    let cycles = &store.cycles;
    assert_eq!(cycles.len(), 9);
    assert_eq!(cycles[0].cycle, 0);
    assert_eq!(cycles[0].start_us, 0);
    assert_eq!(cycles[0].start_jitter_us, 0);

    assert_eq!(cycles[1].cycle, 1);
    assert_eq!(cycles[1].start_us, 50_220);
    assert_eq!(cycles[1].start_jitter_us, 220);

    // Verify task executions by client ID
    // CID 10 (cycle: 2, offset: 0) runs in even cycles (0, 2, 4, 6, 8)
    let execs_cid10 = store.executions_by_cid.get(&10).expect("CID 10 not found");
    assert_eq!(execs_cid10.len(), 5);
    assert_eq!(execs_cid10[0].start_us, 58);
    assert_eq!(execs_cid10[0].duration_us, 10_678);
    for exec in execs_cid10 {
        assert_eq!(exec.status, ExecutionStatus::Normal);
        assert!(exec.duration_us >= 10_000);
        assert!(exec.log_line_no_start > 0);
    }

    // CID 11 (cycle: 2, offset: 0, depends: [10]) runs after CID 10 in even cycles
    let execs_cid11 = store.executions_by_cid.get(&11).expect("CID 11 not found");
    assert_eq!(execs_cid11.len(), 5);
    assert_eq!(execs_cid11[0].start_us, 10_805);
    assert_eq!(execs_cid11[0].duration_us, 10_843);
    for exec in execs_cid11 {
        assert_eq!(exec.status, ExecutionStatus::Normal);
        assert!(exec.duration_us >= 10_000);
        assert!(exec.log_line_no_start > 0);
        assert!(exec.log_line_no_end.is_some());
    }

    // CID 20 (cycle: 2, offset: 1) runs in odd cycles (1, 3, 5, 7)
    let execs_cid20 = store.executions_by_cid.get(&20).expect("CID 20 not found");
    assert_eq!(execs_cid20.len(), 4);
    for exec in execs_cid20 {
        assert_eq!(exec.status, ExecutionStatus::Normal);
        assert!(exec.duration_us >= 10_000);
        assert!(exec.log_line_no_start > 0);
    }

    // Verify instant point events (each client has 4 Idle->Ready transitions and 1 EXIT transition)
    for cid in [10, 11, 20] {
        let evts = store
            .instant_events_by_cid
            .get(&cid)
            .unwrap_or_else(|| panic!("Events for CID {} not found", cid));
        assert_eq!(evts.len(), 5);
        assert_eq!(count_events(evts, InstantEventType::Ready), 4);
        assert_eq!(count_events(evts, InstantEventType::Exit), 1);
    }

    // Verify concurrency metrics preserve sub-millisecond transitions
    assert!(!store.metrics.is_empty());
    assert!(store.summary.stats.concurrency.peak_concurrency >= 1);
    assert_eq!(store.metrics[0].time_us, 58);
    assert_eq!(store.metrics[0].running_count, 1);
    assert_eq!(store.metrics[1].time_us, 10_736);
    assert_eq!(store.metrics[1].running_count, 0);
    assert_eq!(store.metrics[2].time_us, 10_805);
    assert_eq!(store.metrics[2].running_count, 1);
    assert_eq!(store.metrics.last().unwrap().running_count, 0);
}

/// Validates handling of leading task overrun and cascaded skip using real server log.
#[test]
fn test_parse_real_log_overrun_and_cascaded_skip() {
    let store = parse_log_str(LOG_LEAD_OVERRUN).expect("Failed to parse lead overrun real log");

    // Verify overrun detection on leading task CID 10 (3 executions in cycles 0, 4, 8; all overran)
    let execs_cid10 = store.executions_by_cid.get(&10).expect("CID 10 not found");
    assert_eq!(execs_cid10.len(), 3);
    for exec in execs_cid10 {
        assert_eq!(exec.status, ExecutionStatus::Overrun);
        assert!(exec.duration_us > 100_000); // 50ms cycle_time * 2 = 100ms exceeded
    }

    let evts_cid10 = store
        .instant_events_by_cid
        .get(&10)
        .expect("Events for CID 10 not found");
    assert_eq!(count_events(evts_cid10, InstantEventType::Overrun), 3);
    assert_eq!(count_events(evts_cid10, InstantEventType::Late), 3);
    let overrun_cycles: Vec<u64> = evts_cid10
        .iter()
        .filter(|e| e.event_type == InstantEventType::Overrun)
        .map(|e| e.cycle)
        .collect();
    assert_eq!(overrun_cycles, vec![2, 6, 10]);

    // Verify cascaded skip on dependent task CID 11 across cycles
    let evts_cid11 = store
        .instant_events_by_cid
        .get(&11)
        .expect("Events for CID 11 not found");
    let skip_cycles: Vec<u64> = evts_cid11
        .iter()
        .filter(|e| e.event_type == InstantEventType::Skip)
        .map(|e| e.cycle)
        .collect();
    assert_eq!(skip_cycles, vec![2, 6, 10]); // Skipped in cycle 2, 6, and 10 due to CID 10 overrun

    // Dependent task CID 11 was skipped in all cycles, so no execution bars exist at all
    let execs_cid11 = store.executions_by_cid.get(&11).expect("CID 11 not found");
    assert!(execs_cid11.is_empty());
}

/// Validates handling of following task overrun and autonomous skip using real server log.
#[test]
fn test_parse_real_log_follow_overrun_and_lead_skip() {
    let store = parse_log_str(LOG_FOLLOW_OVERRUN).expect("Failed to parse follow overrun real log");

    // Verify overrun detection on following task CID 11
    let execs_cid11 = store.executions_by_cid.get(&11).expect("CID 11 not found");
    assert_eq!(execs_cid11.len(), 3); // Started in cycles 0, 4, 8
    let overrun_count = execs_cid11
        .iter()
        .filter(|e| e.status == ExecutionStatus::Overrun)
        .count();
    assert_eq!(overrun_count, 2); // Overran in cycles 0 and 4 (cycle 8 terminated at shutdown)

    let evts_cid11 = store
        .instant_events_by_cid
        .get(&11)
        .expect("Events for CID 11 not found");
    assert_eq!(count_events(evts_cid11, InstantEventType::Overrun), 2);
    assert_eq!(count_events(evts_cid11, InstantEventType::Late), 2);

    // Verify autonomous skip on next cycle's leading task CID 10 (blocked in cycles 2 and 6)
    let evts_cid10 = store
        .instant_events_by_cid
        .get(&10)
        .expect("Events for CID 10 not found");
    assert_eq!(count_events(evts_cid10, InstantEventType::Skip), 2);

    // CID 10 executed in cycles 0, 4, 8 and was skipped in cycles 2, 6
    let execs_cid10 = store.executions_by_cid.get(&10).expect("CID 10 not found");
    assert_eq!(execs_cid10.len(), 3);
    for exec in execs_cid10 {
        assert_ne!(exec.cycle, 2);
        assert_ne!(exec.cycle, 6);
    }
}

/// Validates zero-cycle StartupTimeout parsing using a real fail-safe server log.
#[test]
fn test_parse_real_log_failsafe_startup_timeout() {
    let store = parse_log_str(LOG_FAILSAFE_STARTUP_TIMEOUT)
        .expect("Failed to parse real startup timeout log");

    assert_eq!(store.summary.config.server_config.startup_timeout_ms, 1500);
    assert_eq!(store.summary.config.server_config.shutdown_timeout_ms, 2000);
    assert_eq!(store.summary.total_cycles, 0);
    assert_eq!(store.summary.total_duration_us, 0);
    assert!(store.cycles.is_empty());

    assert_eq!(
        store.summary.abort_events,
        vec![AbortEvent {
            log_line_no: 53,
            cycle: -1,
            time_us: None,
            reason: AbortReason::StartupTimeout,
            cid: None,
        }]
    );

    for cid in [10, 11, 20] {
        assert!(store.executions_by_cid.get(&cid).unwrap().is_empty());
        assert!(store.instant_events_by_cid.get(&cid).unwrap().is_empty());
    }
}

/// Validates consecutive-fault FailSafe abort parsing and CID non-misclassification on real log.
#[test]
fn test_parse_real_log_failsafe_consecutive_faults() {
    let store = parse_log_str(LOG_FAILSAFE_CONSECUTIVE_FAULTS)
        .expect("Failed to parse real consecutive faults log");

    assert_eq!(store.summary.config.server_config.startup_timeout_ms, 5000);
    assert_eq!(store.summary.config.server_config.shutdown_timeout_ms, 2000);
    assert_eq!(
        store.summary.config.client_configs[0].max_consecutive_faults,
        3
    );
    assert_eq!(store.summary.total_cycles, 11); // CYC: 0 to 10

    assert_eq!(
        store.summary.abort_events,
        vec![AbortEvent {
            log_line_no: 109,
            cycle: 10,
            time_us: Some(502_561),
            reason: AbortReason::FailSafe,
            cid: Some(10),
        }]
    );

    // Ensure ABORT (Reason: FailSafe, CID:010) was not misclassified as a client stat event.
    let evts_cid10 = store
        .instant_events_by_cid
        .get(&10)
        .expect("Events for CID 10 not found");
    assert_eq!(evts_cid10.len(), 10);
    assert_eq!(count_events(evts_cid10, InstantEventType::Error), 0);
    assert_eq!(count_events(evts_cid10, InstantEventType::Overrun), 3);
    assert_eq!(count_events(evts_cid10, InstantEventType::Late), 2);
    assert_eq!(count_events(evts_cid10, InstantEventType::Ready), 4);
    assert_eq!(count_events(evts_cid10, InstantEventType::Exit), 1);
}

/// Validates multiple ABORT entries (FailSafe -> ShutdownTimeout) and duration extension on real log.
#[test]
fn test_parse_real_log_failsafe_shutdown_timeout() {
    let store = parse_log_str(LOG_FAILSAFE_SHUTDOWN_TIMEOUT)
        .expect("Failed to parse real shutdown timeout log");

    assert_eq!(store.summary.config.server_config.shutdown_timeout_ms, 500);
    assert_eq!(
        store.summary.config.client_configs[0].max_consecutive_faults,
        2
    );
    assert_eq!(store.summary.total_cycles, 5); // CYC: 0 to 4
    assert_eq!(store.summary.total_duration_us, 702_910);

    assert_eq!(
        store.summary.abort_events,
        vec![
            AbortEvent {
                log_line_no: 82,
                cycle: 4,
                time_us: Some(201_387),
                reason: AbortReason::FailSafe,
                cid: Some(10),
            },
            AbortEvent {
                log_line_no: 93,
                cycle: 4,
                time_us: Some(702_910),
                reason: AbortReason::ShutdownTimeout,
                cid: None,
            },
        ]
    );

    // CID 10 remained blocked until ShutdownTimeout, leaving 1 incomplete Overrun execution.
    let execs_cid10 = store
        .executions_by_cid
        .get(&10)
        .expect("Executions for CID 10 not found");
    assert_eq!(execs_cid10.len(), 1);
    assert_eq!(execs_cid10[0].status, ExecutionStatus::Overrun);
    assert_eq!(execs_cid10[0].log_line_no_end, None);
}
