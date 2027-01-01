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
use ritsu_config::{ClientConfig, SchedulerConfig, ServerConfig};

fn create_config(clients: Vec<ClientConfig>) -> SchedulerConfig {
    SchedulerConfig {
        server_config: ServerConfig {
            cycle_time_ms: 100,
            stats_interval_cycle: 1,
            ..Default::default()
        },
        client_configs: clients,
    }
}

fn init_test_logger() {
    let _ = flexi_logger::Logger::try_with_str("trace")
        .unwrap()
        .log_to_stderr()
        .write_mode(flexi_logger::WriteMode::SupportCapture)
        .start();
}

#[test]
fn test_simulate_plan_single_process() {
    init_test_logger();

    let config = create_config(vec![
        ClientConfig::builder(1, 1)
            .expected_duration_ms(40)
            .build()
            .unwrap(),
    ]);

    let result = simulate_plan(config).unwrap();

    // max_cycle is 1. max_manager_cycle is 2.
    // It should simulate manager_cycle 0 and 1.
    assert_eq!(result.executions.len(), 2);

    let ex0 = &result.executions[0];
    assert_eq!(ex0.cid, 1);
    assert_eq!(ex0.anchor_cycle, 0);
    assert_eq!(ex0.anchor_offset_us, 0);
    assert_eq!(ex0.start_us, 0);
    assert_eq!(ex0.duration_us, 40_000);

    let ex1 = &result.executions[1];
    assert_eq!(ex1.cid, 1);
    assert_eq!(ex1.anchor_cycle, 1);
    assert_eq!(ex1.anchor_offset_us, 0);
    assert_eq!(ex1.start_us, 100_000);
    assert_eq!(ex1.duration_us, 40_000);

    // 0ms: P1 starts (1).
    // 40ms: P1 ends (0).
    // 100ms: P1 starts (1).
    // 140ms: P1 ends (0).
    // 200ms: End of simulation (0).
    assert_eq!(result.metrics.len(), 5);
    assert_eq!(result.metrics[0].time_us, 0);
    assert_eq!(result.metrics[0].running_count, 1);
    assert_eq!(result.metrics[1].time_us, 40_000);
    assert_eq!(result.metrics[1].running_count, 0);
    assert_eq!(result.metrics[2].time_us, 100_000);
    assert_eq!(result.metrics[2].running_count, 1);
    assert_eq!(result.metrics[3].time_us, 140_000);
    assert_eq!(result.metrics[3].running_count, 0);
    assert_eq!(result.metrics[4].time_us, 200_000);
    assert_eq!(result.metrics[4].running_count, 0);
}

#[test]
fn test_simulate_plan_dependencies() {
    init_test_logger();

    // Process 1: takes 120ms.
    // Process 2: depends on 1, takes 50ms.
    let config = create_config(vec![
        ClientConfig::builder(1, 2)
            .expected_duration_ms(120)
            .build()
            .unwrap(),
        ClientConfig::builder(2, 2)
            .depends(vec![1])
            .expected_duration_ms(50)
            .build()
            .unwrap(),
    ]);

    let result = simulate_plan(config).unwrap();

    // Max cycle is 2, so it will simulate cycle 0, 1, 2, 3. (max_cycle * 2)
    // Process 1 runs at cycle 0 and cycle 2. (2 times)
    // Process 2 runs at cycle 1 and cycle 3. (2 times, after Process 1)
    // Total executions: 4
    assert_eq!(result.executions.len(), 4);

    // Filter executions by CID
    let mut execs_1: Vec<_> = result.executions.iter().filter(|e| e.cid == 1).collect();
    let mut execs_2: Vec<_> = result.executions.iter().filter(|e| e.cid == 2).collect();
    execs_1.sort_by_key(|e| e.start_us);
    execs_2.sort_by_key(|e| e.start_us);

    assert_eq!(execs_1.len(), 2);
    assert_eq!(execs_2.len(), 2);

    // Process 1 Cycle 0
    assert_eq!(execs_1[0].start_us, 0);
    assert_eq!(execs_1[0].duration_us, 120_000);
    assert_eq!(execs_1[0].anchor_cycle, 0);
    assert_eq!(execs_1[0].anchor_offset_us, 0);

    // Process 2 Cycle 1 (Floating start after Process 1, inherits anchor_cycle 0)
    assert_eq!(execs_2[0].start_us, 120_000);
    assert_eq!(execs_2[0].duration_us, 50_000);
    assert_eq!(execs_2[0].anchor_cycle, 0);
    assert_eq!(execs_2[0].anchor_offset_us, 120_000);

    // Process 1 Cycle 2
    assert_eq!(execs_1[1].start_us, 200_000);
    assert_eq!(execs_1[1].duration_us, 120_000);
    assert_eq!(execs_1[1].anchor_cycle, 2);
    assert_eq!(execs_1[1].anchor_offset_us, 0);

    // Process 2 Cycle 3 (Floating start after Process 1, inherits anchor_cycle 2)
    assert_eq!(execs_2[1].start_us, 320_000);
    assert_eq!(execs_2[1].duration_us, 50_000);
    assert_eq!(execs_2[1].anchor_cycle, 2);
    assert_eq!(execs_2[1].anchor_offset_us, 120_000);

    // 0ms: P1 starts (1).
    // 120ms: P1 ends, P2 starts (1).
    // 170ms: P2 ends (0).
    // 200ms: P1 starts (1).
    // 320ms: P1 ends, P2 starts (1).
    // 370ms: P2 ends (0).
    // 400ms: End of simulation (0).
    assert_eq!(result.metrics.len(), 7);
    assert_eq!(result.metrics[0].time_us, 0);
    assert_eq!(result.metrics[0].running_count, 1);
    assert_eq!(result.metrics[1].time_us, 120_000);
    assert_eq!(result.metrics[1].running_count, 1);
    assert_eq!(result.metrics[2].time_us, 170_000);
    assert_eq!(result.metrics[2].running_count, 0);
    assert_eq!(result.metrics[3].time_us, 200_000);
    assert_eq!(result.metrics[3].running_count, 1);
    assert_eq!(result.metrics[4].time_us, 320_000);
    assert_eq!(result.metrics[4].running_count, 1);
    assert_eq!(result.metrics[5].time_us, 370_000);
    assert_eq!(result.metrics[5].running_count, 0);
    assert_eq!(result.metrics[6].time_us, 400_000);
    assert_eq!(result.metrics[6].running_count, 0);
}

#[test]
fn test_simulate_plan_offset() {
    init_test_logger();

    // Process 1: cycle 2, offset 0
    // Process 2: cycle 2, offset 1
    let config = create_config(vec![
        ClientConfig::builder(1, 2)
            .expected_duration_ms(10)
            .build()
            .unwrap(),
        ClientConfig::builder(2, 2)
            .offset(1)
            .expected_duration_ms(10)
            .build()
            .unwrap(),
    ]);

    let result = simulate_plan(config).unwrap();

    // Max cycle is 2, so it will simulate cycle 0, 1, 2, 3. (max_cycle * 2)
    // Process 1 runs at cycle 0 and cycle 2. (2 times)
    // Process 2 runs at cycle 1 and cycle 3. (2 times)
    // Total executions: 4
    assert_eq!(result.executions.len(), 4);

    // Filter executions by CID
    let mut execs_1: Vec<_> = result.executions.iter().filter(|e| e.cid == 1).collect();
    let mut execs_2: Vec<_> = result.executions.iter().filter(|e| e.cid == 2).collect();
    execs_1.sort_by_key(|e| e.start_us);
    execs_2.sort_by_key(|e| e.start_us);

    assert_eq!(execs_1.len(), 2);
    assert_eq!(execs_2.len(), 2);

    // Process 1 Cycle 0
    assert_eq!(execs_1[0].start_us, 0);
    assert_eq!(execs_1[0].duration_us, 10_000);

    // Process 2 Cycle 1
    assert_eq!(execs_2[0].start_us, 100_000);
    assert_eq!(execs_2[0].duration_us, 10_000);

    // Process 1 Cycle 2
    assert_eq!(execs_1[1].start_us, 200_000);
    assert_eq!(execs_1[1].duration_us, 10_000);

    // Process 2 Cycle 3
    assert_eq!(execs_2[1].start_us, 300_000);
    assert_eq!(execs_2[1].duration_us, 10_000);

    // 0ms: P1 starts (1).
    // 10ms: P1 ends (0).
    // 100ms: P2 starts (1).
    // 110ms: P2 ends (0).
    // 200ms: P1 starts (1).
    // 210ms: P1 ends (0).
    // 300ms: P2 starts (1).
    // 310ms: P2 ends (0).
    // 400ms: End of simulation (0).
    assert_eq!(result.metrics.len(), 9);
    assert_eq!(result.metrics[0].time_us, 0);
    assert_eq!(result.metrics[0].running_count, 1);
    assert_eq!(result.metrics[1].time_us, 10_000);
    assert_eq!(result.metrics[1].running_count, 0);
    assert_eq!(result.metrics[2].time_us, 100_000);
    assert_eq!(result.metrics[2].running_count, 1);
    assert_eq!(result.metrics[3].time_us, 110_000);
    assert_eq!(result.metrics[3].running_count, 0);
    assert_eq!(result.metrics[4].time_us, 200_000);
    assert_eq!(result.metrics[4].running_count, 1);
    assert_eq!(result.metrics[5].time_us, 210_000);
    assert_eq!(result.metrics[5].running_count, 0);
    assert_eq!(result.metrics[6].time_us, 300_000);
    assert_eq!(result.metrics[6].running_count, 1);
    assert_eq!(result.metrics[7].time_us, 310_000);
    assert_eq!(result.metrics[7].running_count, 0);
    assert_eq!(result.metrics[8].time_us, 400_000);
    assert_eq!(result.metrics[8].running_count, 0);
}

#[test]
fn test_simulate_plan_concurrent_metrics() {
    init_test_logger();

    // Process 1: cycle 2, offset 0, duration 150ms. (Runs at 0ms, 200ms)
    // Process 2: cycle 2, offset 1, duration 30ms. (Runs at 100ms, 300ms)
    let config = create_config(vec![
        ClientConfig::builder(1, 2)
            .expected_duration_ms(150)
            .build()
            .unwrap(),
        ClientConfig::builder(2, 2)
            .offset(1)
            .expected_duration_ms(30)
            .build()
            .unwrap(),
    ]);

    let result = simulate_plan(config).unwrap();

    // Max cycle is 2, so it will simulate cycle 0, 1, 2, 3. (max_cycle * 2)
    // Process 1 runs at cycle 0 and cycle 2. (2 times)
    // Process 2 runs at cycle 1 and cycle 3. (2 times)
    // Total executions: 4
    assert_eq!(result.executions.len(), 4);

    // Filter executions by CID
    let mut execs_1: Vec<_> = result.executions.iter().filter(|e| e.cid == 1).collect();
    let mut execs_2: Vec<_> = result.executions.iter().filter(|e| e.cid == 2).collect();
    execs_1.sort_by_key(|e| e.start_us);
    execs_2.sort_by_key(|e| e.start_us);

    assert_eq!(execs_1.len(), 2);
    assert_eq!(execs_2.len(), 2);

    // Process 1 Cycle 0
    assert_eq!(execs_1[0].start_us, 0);
    assert_eq!(execs_1[0].duration_us, 150_000);

    // Process 2 Cycle 1
    assert_eq!(execs_2[0].start_us, 100_000);
    assert_eq!(execs_2[0].duration_us, 30_000);

    // Process 1 Cycle 2
    assert_eq!(execs_1[1].start_us, 200_000);
    assert_eq!(execs_1[1].duration_us, 150_000);

    // Process 2 Cycle 3
    assert_eq!(execs_2[1].start_us, 300_000);
    assert_eq!(execs_2[1].duration_us, 30_000);

    // 0ms: P1 starts (1).
    // 100ms: P2 starts (2).
    // 130ms: P2 ends (1).
    // 150ms: P1 ends (0).
    // 200ms: P1 starts (1).
    // 300ms: P2 starts (2).
    // 330ms: P2 ends (1).
    // 350ms: P1 ends (0).
    // 400ms: End of simulation (0).
    assert_eq!(result.metrics.len(), 9);
    assert_eq!(result.metrics[0].time_us, 0);
    assert_eq!(result.metrics[0].running_count, 1);
    assert_eq!(result.metrics[1].time_us, 100_000);
    assert_eq!(result.metrics[1].running_count, 2);
    assert_eq!(result.metrics[2].time_us, 130_000);
    assert_eq!(result.metrics[2].running_count, 1);
    assert_eq!(result.metrics[3].time_us, 150_000);
    assert_eq!(result.metrics[3].running_count, 0);
    assert_eq!(result.metrics[4].time_us, 200_000);
    assert_eq!(result.metrics[4].running_count, 1);
    assert_eq!(result.metrics[5].time_us, 300_000);
    assert_eq!(result.metrics[5].running_count, 2);
    assert_eq!(result.metrics[6].time_us, 330_000);
    assert_eq!(result.metrics[6].running_count, 1);
    assert_eq!(result.metrics[7].time_us, 350_000);
    assert_eq!(result.metrics[7].running_count, 0);
    assert_eq!(result.metrics[8].time_us, 400_000);
    assert_eq!(result.metrics[8].running_count, 0);

    // Steady-state 2nd period is [200_000, 400_000):
    // [200_000, 300_000) -> level 1 (100_000us)
    // [300_000, 330_000) -> level 2 (30_000us)
    // [330_000, 350_000) -> level 1 (20_000us)
    // [350_000, 400_000) -> level 0 (50_000us)
    let cstats = result
        .concurrency_stats
        .expect("concurrency_stats should be Some for valid simulation");
    assert_eq!(cstats.total_duration_us, 200_000);
    assert_eq!(cstats.active_duration_us, 150_000);
    assert!((cstats.active_ratio - 0.75).abs() < 1e-9);
    // Weighted active sum: (1 * 120_000 + 2 * 30_000) / 150_000 = 1.2
    assert!((cstats.active_avg_concurrency - 1.2).abs() < 1e-9);
    assert_eq!(cstats.peak_concurrency, 2);
    assert_eq!(cstats.peak_time_us, Some(300_000));
    assert_eq!(cstats.distribution.len(), 3);
    assert_eq!(cstats.distribution[0].duration_us, 50_000);
    assert_eq!(cstats.distribution[1].duration_us, 120_000);
    assert_eq!(cstats.distribution[2].duration_us, 30_000);
}

#[test]
fn test_simulate_plan_default_duration() {
    init_test_logger();

    let config = create_config(vec![
        ClientConfig::new(1, 1).unwrap(), // 0 duration
    ]);

    let result = simulate_plan(config).unwrap();

    // max_cycle is 1. max_manager_cycle is 2.
    // It should simulate manager_cycle 0 and 1.
    assert_eq!(result.executions.len(), 2);

    // check if duration_us set to MIN_DURATION_US from 0.
    assert_eq!(result.executions[0].duration_us, MIN_DURATION_US);

    // 0ms: P1 starts (1).
    // 1ms: P1 ends (0).
    // 100ms: P1 starts (1).
    // 101ms: P1 ends (0).
    // 200ms: End of simulation (0).
    assert_eq!(result.metrics.len(), 5);
    assert_eq!(result.metrics[0].time_us, 0);
    assert_eq!(result.metrics[0].running_count, 1);
    assert_eq!(result.metrics[1].time_us, 1_000);
    assert_eq!(result.metrics[1].running_count, 0);
    assert_eq!(result.metrics[2].time_us, 100_000);
    assert_eq!(result.metrics[2].running_count, 1);
    assert_eq!(result.metrics[3].time_us, 101_000);
    assert_eq!(result.metrics[3].running_count, 0);
    assert_eq!(result.metrics[4].time_us, 200_000);
    assert_eq!(result.metrics[4].running_count, 0);
}

#[test]
fn test_simulate_plan_status_overrun_and_recovery() {
    init_test_logger();

    // P1: Cycle 1, Duration 150ms (Causes Overrun every cycle)
    // P99: Cycle 2 (Extends simulation range to Cycle 4 to see recovery at Cycle 2)
    let config = create_config(vec![
        ClientConfig::builder(1, 1)
            .expected_duration_ms(150)
            .build()
            .unwrap(),
        ClientConfig::builder(99, 2)
            .expected_duration_ms(10)
            .build()
            .unwrap(),
    ]);

    let result = simulate_plan(config).unwrap();

    // Check P1 (cid=1) executions
    let mut execs_1: Vec<_> = result.executions.iter().filter(|e| e.cid == 1).collect();
    execs_1.sort_by_key(|e| e.start_us);

    // Should have 2 executions (Starts at 0ms and 200ms)
    // At Cycle 1 and 3, on_start(1) finds P1 running and updates its status,
    // it does NOT create a new PlannedExecution.
    assert_eq!(execs_1.len(), 2);

    // 1st run (Starts at Cycle 0)
    assert_eq!(execs_1[0].start_us, 0);
    assert_eq!(execs_1[0].anchor_cycle, 0);
    // At 100ms (Cycle 1 start), status is updated to Overrun
    assert!(matches!(execs_1[0].status, ExecutionStatus::Overrun));

    // 2nd run (Starts at Cycle 2) - Recovery successful
    assert_eq!(execs_1[1].start_us, 200_000);
    assert_eq!(execs_1[1].anchor_cycle, 2);
    // At 300ms (Cycle 3 start), it becomes Overrun again
    assert!(matches!(execs_1[1].status, ExecutionStatus::Overrun));
}

#[test]
fn test_simulate_plan_status_cascade_skip() {
    init_test_logger();

    // P1(10ms) -> P2(150ms) -> P3(10ms) -> P4(10ms)
    // All Cycle 1, Offset 0.
    // P2-P4 are Floating because they depend on the previous one in the same offset.
    let config = create_config(vec![
        ClientConfig::builder(1, 1)
            .expected_duration_ms(10)
            .build()
            .unwrap(),
        ClientConfig::builder(2, 1)
            .depends(vec![1])
            .expected_duration_ms(150)
            .build()
            .unwrap(),
        ClientConfig::builder(3, 1)
            .depends(vec![2])
            .expected_duration_ms(10)
            .build()
            .unwrap(),
        ClientConfig::builder(4, 1)
            .depends(vec![3])
            .expected_duration_ms(10)
            .build()
            .unwrap(),
    ]);

    let result = simulate_plan(config).unwrap();

    // -- Timeline Expectation --
    // Cycle 0 (0ms):
    //   P1 starts (Normal), ends at 10ms.
    //   P2 starts (Normal), ends at 160ms.
    //   (P3 and P4 will start after 160ms in Cycle 0, but we focus on Cycle 1)

    // Cycle 1 (100ms):
    //   on_start(1) is called.
    //   P2 is still Running (from Cycle 0).
    //   Result:
    //     P1: Cycle 1 trigger is SKIPPED because dependent P2 is running.
    //     P2: Updated to OVERRUN.
    //     P3 & P4: Cascading SKIP because their dependency P2 is overrun.

    // Check P1 (cid=1): Cycle 1 should be Skip
    let mut execs_1: Vec<_> = result.executions.iter().filter(|e| e.cid == 1).collect();
    execs_1.sort_by_key(|e| e.start_us);
    assert_eq!(execs_1.len(), 2);
    assert!(matches!(execs_1[1].status, ExecutionStatus::Skip));

    // Check P2 (cid=2): Cycle 0 should be Overrun
    let mut execs_2: Vec<_> = result.executions.iter().filter(|e| e.cid == 2).collect();
    execs_2.sort_by_key(|e| e.start_us);
    assert_eq!(execs_2.len(), 1);
    assert!(matches!(execs_2[0].status, ExecutionStatus::Overrun));

    // Check P3 & P4 (cid=3, 4): Cycle 1 should be Skip
    let mut execs_3: Vec<_> = result.executions.iter().filter(|e| e.cid == 3).collect();
    execs_3.sort_by_key(|e| e.start_us);
    assert_eq!(execs_3.len(), 1);
    assert_eq!(execs_3[0].anchor_cycle, 1);
    assert!(matches!(execs_3[0].status, ExecutionStatus::Skip));

    let mut execs_4: Vec<_> = result.executions.iter().filter(|e| e.cid == 4).collect();
    execs_4.sort_by_key(|e| e.start_us);
    assert_eq!(execs_4.len(), 1);
    assert_eq!(execs_4[0].anchor_cycle, 1);
    assert!(matches!(execs_4[0].status, ExecutionStatus::Skip));
}

#[test]
fn test_simulate_plan_floating_chain_anchor() {
    init_test_logger();

    // P1 (10ms) -> P2 (40ms) -> P3 (20ms)
    // Server cycle_time_ms: 50ms. All processes: Cycle 2, Offset 0.
    // P3 starts at 10 + 40 = 50ms (exact cycle boundary of Cycle 1).
    // Under the anchor model, P3 inherits anchor_cycle 0 and has anchor_offset_us = 50_000,
    // avoiding modulo 50 % 50 = 0 warp.
    let mut config = create_config(vec![
        ClientConfig::builder(101, 2)
            .expected_duration_ms(10)
            .build()
            .unwrap(),
        ClientConfig::builder(201, 2)
            .depends(vec![101])
            .expected_duration_ms(40)
            .build()
            .unwrap(),
        ClientConfig::builder(501, 2)
            .depends(vec![201])
            .expected_duration_ms(20)
            .build()
            .unwrap(),
    ]);
    config.server_config.cycle_time_ms = 50;

    let result = simulate_plan(config).unwrap();

    let mut execs_501: Vec<_> = result.executions.iter().filter(|e| e.cid == 501).collect();
    execs_501.sort_by_key(|e| e.start_us);

    // Max cycle is 2, so it simulates manager cycles 0, 1, 2, 3.
    // P3 executes at Cycle 0 (50ms) and Cycle 2 (150ms).
    assert_eq!(execs_501.len(), 2);

    // 1st run: Originates from Cycle 0
    assert_eq!(execs_501[0].start_us, 50_000);
    assert_eq!(execs_501[0].duration_us, 20_000);
    assert_eq!(execs_501[0].anchor_cycle, 0); // Correctly anchored to Cycle 0.
    assert_eq!(execs_501[0].anchor_offset_us, 50_000); // 50ms offset from Cycle 0 base.

    // 2nd run: Originates from Cycle 2
    assert_eq!(execs_501[1].start_us, 150_000);
    assert_eq!(execs_501[1].duration_us, 20_000);
    assert_eq!(execs_501[1].anchor_cycle, 2); // Correctly anchored to Cycle 2.
    assert_eq!(execs_501[1].anchor_offset_us, 50_000); // 50ms offset from Cycle 2 base.
}

#[test]
fn test_simulate_plan_start_cycle() {
    init_test_logger();

    // Process 1: interval 2, offset 0, start_cycle 0 (Series 1).
    // Process 2: interval 2, offset 0, start_cycle 1 (Series 2: pipeline interleave).
    let config = create_config(vec![
        ClientConfig::builder(1, 2)
            .start_cycle(0)
            .expected_duration_ms(10)
            .build()
            .unwrap(),
        ClientConfig::builder(2, 2)
            .start_cycle(1)
            .expected_duration_ms(10)
            .build()
            .unwrap(),
    ]);

    let result = simulate_plan(config).unwrap();

    // max_start_cycle = 1, max_interval = 2.
    // max_manager_cycle = 1 + (2 * 2) = 5 (manager cycles 0, 1, 2, 3, 4).
    // Process 1 runs at cycle 0, 2, 4 (3 executions).
    // Process 2 runs at cycle 1, 3 (2 executions, skipped at cycle 0).
    // Total executions: 5.
    assert_eq!(result.executions.len(), 5);

    let mut execs_1: Vec<_> = result.executions.iter().filter(|e| e.cid == 1).collect();
    let mut execs_2: Vec<_> = result.executions.iter().filter(|e| e.cid == 2).collect();
    execs_1.sort_by_key(|e| e.start_us);
    execs_2.sort_by_key(|e| e.start_us);

    assert_eq!(execs_1.len(), 3);
    assert_eq!(execs_2.len(), 2);

    // Process 1 executions (Cycle 0, 2, 4)
    assert_eq!(execs_1[0].start_us, 0);
    assert_eq!(execs_1[0].anchor_cycle, 0);

    assert_eq!(execs_1[1].start_us, 200_000);
    assert_eq!(execs_1[1].anchor_cycle, 2);

    assert_eq!(execs_1[2].start_us, 400_000);
    assert_eq!(execs_1[2].anchor_cycle, 4);

    // Process 2 executions (Cycle 1, 3)
    assert_eq!(execs_2[0].start_us, 100_000);
    assert_eq!(execs_2[0].anchor_cycle, 1);

    assert_eq!(execs_2[1].start_us, 300_000);
    assert_eq!(execs_2[1].anchor_cycle, 3);

    // Steady-state 2nd period: [max_start_cycle + max_interval, max_manager_cycle] = [3, 5] => [300_000, 500_000)
    // Cycle 3: P2 runs [300_000, 310_000], Cycle 4: P1 runs [400_000, 410_000].
    let cstats = result
        .concurrency_stats
        .expect("concurrency_stats should be Some for start_cycle simulation");
    assert_eq!(cstats.total_duration_us, 200_000);
    assert_eq!(cstats.active_duration_us, 20_000);
    assert!((cstats.active_ratio - 0.1).abs() < 1e-9);
    assert!((cstats.active_avg_concurrency - 1.0).abs() < 1e-9);
    assert_eq!(cstats.peak_concurrency, 1);
    assert_eq!(cstats.peak_time_us, Some(300_000));
}

#[test]
fn test_simulate_plan_empty_and_invalid_return_none_stats() {
    init_test_logger();

    // Empty client list -> concurrency_stats must be None
    let empty_cfg = create_config(Vec::new());
    let empty_res = simulate_plan(empty_cfg).unwrap();
    assert!(empty_res.concurrency_stats.is_none());

    // Invalid config (unknown dependency CID) -> concurrency_stats must be None
    let invalid_cfg = create_config(vec![
        ClientConfig::builder(1, 1)
            .depends(vec![999])
            .build()
            .unwrap(),
    ]);
    let invalid_res = simulate_plan(invalid_cfg).unwrap();
    assert!(!invalid_res.config_errors.is_empty());
    assert!(invalid_res.concurrency_stats.is_none());
}

#[test]
fn test_simulate_plan_valid_transports() {
    init_test_logger();

    let transports = vec![
        ritsu_config::TransportConfig::Udp {
            addr: "127.0.0.1".to_string(),
            port: 7878,
        },
        ritsu_config::TransportConfig::Tcp {
            addr: "127.0.0.1".to_string(),
            port: 7878,
        },
        ritsu_config::TransportConfig::Uds {
            path: "./ritsu.sock".to_string(),
        },
        ritsu_config::TransportConfig::Uds {
            path: "a".repeat(ritsu_config::UDS_PATH_MAX_LEN),
        },
    ];

    for transport in transports {
        let mut cfg = create_config(vec![
            ClientConfig::builder(1, 1)
                .expected_duration_ms(10)
                .build()
                .unwrap(),
        ]);
        cfg.server_config.transport = transport;
        let result = simulate_plan(cfg).expect("Expected valid transport to simulate");
        assert!(result.config_errors.is_empty());
        assert_eq!(result.executions.len(), 2);
    }
}

#[test]
fn test_simulate_plan_invalid_server_config_returns_err() {
    init_test_logger();

    let invalid_transports = vec![
        (
            ritsu_config::TransportConfig::Udp {
                addr: "not-an-ip".to_string(),
                port: 7878,
            },
            "Invalid IPv4 address",
        ),
        (
            ritsu_config::TransportConfig::Udp {
                addr: "127.0.0.1".to_string(),
                port: 0,
            },
            "Port must be between 1 and 65535",
        ),
        (
            ritsu_config::TransportConfig::Tcp {
                addr: "not-an-ip".to_string(),
                port: 7878,
            },
            "Invalid IPv4 address",
        ),
        (
            ritsu_config::TransportConfig::Tcp {
                addr: "127.0.0.1".to_string(),
                port: 0,
            },
            "Port must be between 1 and 65535",
        ),
        (
            ritsu_config::TransportConfig::Uds {
                path: String::new(),
            },
            "UDS socket path must not be empty",
        ),
        (
            ritsu_config::TransportConfig::Uds {
                path: "   ".to_string(),
            },
            "UDS socket path must not be empty",
        ),
        (
            ritsu_config::TransportConfig::Uds {
                path: "/tmp/ritsu\0.sock".to_string(),
            },
            "UDS socket path must not contain NUL bytes",
        ),
        (
            ritsu_config::TransportConfig::Uds {
                path: "a".repeat(ritsu_config::UDS_PATH_MAX_LEN + 1),
            },
            "UDS socket path exceeds maximum length",
        ),
    ];

    for (transport, expected_err) in invalid_transports {
        let mut cfg = create_config(vec![
            ClientConfig::builder(1, 1)
                .expected_duration_ms(10)
                .build()
                .unwrap(),
        ]);
        cfg.server_config.transport = transport;
        let err = simulate_plan(cfg).unwrap_err();
        assert!(
            err.contains(expected_err),
            "Expected error containing {:?}, got {:?}",
            expected_err,
            err
        );
    }

    // cycle_time_ms == 0 -> Err even when client_configs is empty.
    let mut zero_cycle_cfg = create_config(Vec::new());
    zero_cycle_cfg.server_config.cycle_time_ms = 0;
    let err = simulate_plan(zero_cycle_cfg).unwrap_err();
    assert!(err.contains("Cycle time"));
}
