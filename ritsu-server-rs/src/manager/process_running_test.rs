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

use crate::ManagerState;
use crate::manager::context::ClientState;

use ritsu_config::{ClientConfig, SchedulerConfig, ServerConfig};
use ritsu_message::{Message, MessageType};
use std::collections::HashMap;

// -----
// Test helpers.

fn init_test_logger() {
    let _ = flexi_logger::Logger::try_with_str("trace")
        .unwrap()
        .log_to_stderr()
        .write_mode(flexi_logger::WriteMode::SupportCapture)
        .start();
}

/// Creates a `ManagerContext` in `Running` with all clients `Active` and optionally `Ready`.
fn create_running_context(client_configs: &[ClientConfig], ready_all: bool) -> ManagerContext {
    let server_config = ServerConfig::default();
    let scheduler_config = SchedulerConfig {
        server_config,
        client_configs: client_configs.to_vec(),
    };
    let rules = scheduler_config.get_client_rules();

    let mut ctx = ManagerContext::new(
        &scheduler_config.server_config,
        &scheduler_config.client_configs,
        &rules,
    );
    ctx.state = ManagerState::Running;
    ctx.num_active_clients = ctx.clients.len();

    let cids = ctx.sorted_cids.clone();
    for cid in cids {
        let client = ctx.clients.get_mut(&cid).unwrap();
        client.state = ClientState::Active;
        client.last_mid = 9;
        if ready_all {
            let _ = ctx.sched.on_ready(cid).unwrap();
        }
    }
    ctx
}

fn create_context_scenarios() -> ManagerContext {
    let client_configs = vec![
        ClientConfig::new(0, 2).unwrap(),
        ClientConfig::builder(1, 2)
            .depends(vec![0])
            .build()
            .unwrap(), // Floating (depends on 0, same offset)
        ClientConfig::builder(2, 2)
            .offset(1)
            .depends(vec![1])
            .build()
            .unwrap(), // Non-Floating (depends on 1, different offset)
        ClientConfig::builder(3, 2).offset(1).build().unwrap(), // Root (offset 1)
    ];
    create_running_context(&client_configs, false)
}

fn send_done(
    proc: &ManagerProcRunning,
    ctx: &mut ManagerContext,
    cid: u16,
    mid: u8,
) -> Vec<Message> {
    let msg = Message::new(MessageType::Done, mid, cid, None).unwrap();
    proc.on_client_done(ctx, &msg).unwrap()
}

fn send_ready(
    proc: &ManagerProcRunning,
    ctx: &mut ManagerContext,
    cid: u16,
    mid: u8,
) -> Vec<Message> {
    let msg = Message::new(MessageType::Ready, mid, cid, None).unwrap();
    proc.on_client_ready(ctx, &msg).unwrap()
}

// -----
// API tests (ManagerProc order).

#[test]
fn test_enter_state() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context_scenarios();
    let proc = ManagerProcRunning;

    // setup condition.
    ctx.running_cycle = 5;
    ctx.stats.running_start_at = None;

    // send event.
    proc.enter_state(&mut ctx);

    // check result.
    assert_eq!(ctx.state, ManagerState::Running);
    assert_eq!(ctx.running_cycle, -1);
    assert!(ctx.stats.running_start_at.is_some());
}

#[test]
fn test_on_cycle_start_cycle_max_abort() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context_scenarios();
    let proc = ManagerProcRunning;

    // setup condition.
    proc.enter_state(&mut ctx);
    for i in 0..=3 {
        let _ = ctx.sched.on_ready(i);
    }
    ctx.running_cycle = ManagerContext::CYCLE_MAX - 1;

    // send event.
    let result = proc.on_cycle_start(&mut ctx, 123).unwrap();

    // check result.
    let rmap: HashMap<u16, &Message> = result.iter().map(|m| (m.cid, m)).collect();
    assert_eq!(result.len(), 4);
    assert_eq!(rmap.get(&0).unwrap().mtype, MessageType::Error);
    assert_eq!(
        rmap.get(&0).unwrap().get_extra("reason"),
        Some(&"CycleLimitReached".to_string())
    );
    assert_eq!(rmap.get(&1).unwrap().mtype, MessageType::Error);
    assert_eq!(rmap.get(&2).unwrap().mtype, MessageType::Error);
    assert_eq!(rmap.get(&3).unwrap().mtype, MessageType::Error);

    // Manager state change to Exiting.
    assert_eq!(ctx.state, ManagerState::Exiting);
    assert!(ctx.state_changed);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::Exiting);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::Exiting);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::Exiting);
    assert_eq!(ctx.clients.get(&3).unwrap().state, ClientState::Exiting);
    assert_eq!(ctx.num_active_clients, 4);
}

#[test]
fn test_on_client_join() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context_scenarios();
    let proc = ManagerProcRunning;

    // setup condition.
    proc.enter_state(&mut ctx);

    // ignore JOIN.
    let m = Message::new(MessageType::Join, 1, 0, None).unwrap();
    let result = proc.on_client_join(&mut ctx, &m).unwrap();
    assert!(result.is_empty());
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 9);
    assert_eq!(ctx.state, ManagerState::Running);
    assert_eq!(ctx.state_changed, false);
}

#[test]
fn test_on_client_done_out_of_state_dropped() {
    init_test_logger();
    let proc = ManagerProcRunning;
    let mut ctx = create_running_context(
        &[
            ClientConfig::new(0, 1).unwrap(),
            ClientConfig::builder(1, 1)
                .depends(vec![0])
                .build()
                .unwrap(),
        ],
        true,
    );

    // DONE while Ready is dropped without changing state or last_mid.
    let m_ready = Message::new(MessageType::Done, 1, 0, None).unwrap();
    let result = proc.on_client_done(&mut ctx, &m_ready).unwrap();
    assert!(result.is_empty());
    assert_eq!(ctx.sched.get_process_state(0), Some(ProcessState::Ready));
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 9);
    assert_eq!(ctx.state, ManagerState::Running);
    assert_eq!(ctx.state_changed, false);

    // Advance two cycles so CID 0 enters Overrun and dependent CID 1 enters Skip.
    let _ = proc.on_cycle_start(&mut ctx, 0).unwrap();
    let _ = proc.on_cycle_start(&mut ctx, 1).unwrap();
    assert_eq!(ctx.sched.get_process_state(1), Some(ProcessState::Skip));

    // DONE while Skip is dropped without changing state or last_mid.
    let m_skip = Message::new(MessageType::Done, 2, 1, None).unwrap();
    let result = proc.on_client_done(&mut ctx, &m_skip).unwrap();
    assert!(result.is_empty());
    assert_eq!(ctx.sched.get_process_state(1), Some(ProcessState::Skip));
    assert_eq!(ctx.clients.get(&1).unwrap().last_mid, 9);
    assert_eq!(ctx.state, ManagerState::Running);
    assert_eq!(ctx.state_changed, false);
}

#[test]
fn test_on_client_exit() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context_scenarios();
    let proc = ManagerProcRunning;

    // setup condition.
    proc.enter_state(&mut ctx);
    for i in 0..=3 {
        let _ = ctx.sched.on_ready(i);
    }

    // --- Cycle 0 ---
    // CID 0 starts.
    let _ = proc.on_cycle_start(&mut ctx, 123).unwrap();

    // CID 0 exits.
    // Manager should transition to Exiting and notify others.
    let m_exit0 = Message::new(MessageType::Exit, 5, 0, None).unwrap();
    let result = proc.on_client_exit(&mut ctx, &m_exit0).unwrap();
    let rmap: HashMap<u16, &Message> = result.iter().map(|m| (m.cid, m)).collect();
    assert_eq!(result.len(), 4);
    assert_eq!(rmap.get(&0).unwrap().mtype, MessageType::Ok);
    assert_eq!(rmap.get(&0).unwrap().mid, 5);
    assert_eq!(rmap.get(&1).unwrap().mtype, MessageType::Error);
    assert_eq!(rmap.get(&1).unwrap().mid, 9);
    assert_eq!(
        rmap.get(&1).unwrap().get_extra("reason"),
        Some(&"ClientExit".to_string())
    );
    assert_eq!(
        rmap.get(&1).unwrap().get_extra("cid"),
        Some(&"000".to_string())
    );
    assert_eq!(rmap.get(&2).unwrap().mtype, MessageType::Error);
    assert_eq!(rmap.get(&2).unwrap().mid, 9);
    assert_eq!(rmap.get(&3).unwrap().mtype, MessageType::Error);
    assert_eq!(rmap.get(&3).unwrap().mid, 9);
    // Manager state change to Exiting.
    assert_eq!(ctx.state, ManagerState::Exiting);
    assert_eq!(ctx.state_changed, true);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::None);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::Exiting);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::Exiting);
    assert_eq!(ctx.clients.get(&3).unwrap().state, ClientState::Exiting);
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 5);
    assert_eq!(ctx.clients.get(&1).unwrap().last_mid, 9);
    assert_eq!(ctx.clients.get(&2).unwrap().last_mid, 9);
    assert_eq!(ctx.clients.get(&3).unwrap().last_mid, 9);
    assert_eq!(ctx.num_active_clients, 3);
}

#[test]
fn test_on_shutdown() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context_scenarios();
    let proc = ManagerProcRunning;

    // setup condition.
    proc.enter_state(&mut ctx);
    for i in 2..=3 {
        let _ = ctx.sched.on_ready(i);
    }

    // send event.
    let result = proc.on_shutdown(&mut ctx).unwrap();
    let rmap: HashMap<u16, &Message> = result.iter().map(|m| (m.cid, m)).collect();
    assert_eq!(result.len(), 2);
    assert_eq!(rmap.get(&2).unwrap().mtype, MessageType::Error);
    assert_eq!(
        rmap.get(&2).unwrap().get_extra("reason"),
        Some(&"Shutdown".to_string())
    );
    assert_eq!(rmap.get(&3).unwrap().mtype, MessageType::Error);
    // Manager should transition to Exiting and notify others.
    assert_eq!(ctx.state, ManagerState::Exiting);
    assert_eq!(ctx.state_changed, true);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::Active);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::Active);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::Exiting);
    assert_eq!(ctx.clients.get(&3).unwrap().state, ClientState::Exiting);
    assert_eq!(ctx.num_active_clients, 4);
}

// -----
// Scheduling scenarios.

#[test]
fn test_normal_cycle_flow() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context_scenarios();
    let proc = ManagerProcRunning;

    // setup condition.
    proc.enter_state(&mut ctx);
    for i in 0..=3 {
        let _ = ctx.sched.on_ready(i);
    }

    // --- Cycle 0 ---
    // CID 0 should start.
    let result = proc.on_cycle_start(&mut ctx, 123).unwrap();
    let rmap: HashMap<u16, &Message> = result.iter().map(|m| (m.cid, m)).collect();
    assert_eq!(result.len(), 1);
    assert_eq!(rmap.get(&0).unwrap().mtype, MessageType::Start);
    assert_eq!(
        rmap.get(&0).unwrap().get_extra("cycle"),
        Some(&"0".to_string())
    );

    // CID 0 sends DONE -> CID 1 should start immediately (Floating).
    // Only sender CID 0's last_mid updates; dependent CID 1 retains its own last_mid.
    let result = send_done(&proc, &mut ctx, 0, 1);
    let rmap: HashMap<u16, &Message> = result.iter().map(|m| (m.cid, m)).collect();
    assert_eq!(result.len(), 2);
    assert_eq!(rmap.get(&0).unwrap().mtype, MessageType::Ok); // Ack for 0
    assert_eq!(rmap.get(&0).unwrap().mid, 1);
    assert_eq!(rmap.get(&1).unwrap().mtype, MessageType::Start); // Start for 1
    assert_eq!(rmap.get(&1).unwrap().mid, 9);
    assert_eq!(
        rmap.get(&1).unwrap().get_extra("cycle"),
        Some(&"0".to_string())
    );
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 1);
    assert_eq!(ctx.clients.get(&1).unwrap().last_mid, 9);

    // CID 1 sends DONE -> CID 2 is Ready but waits for Offset 1 (Non-Floating).
    let result = send_done(&proc, &mut ctx, 1, 5);
    let rmap: HashMap<u16, &Message> = result.iter().map(|m| (m.cid, m)).collect();
    assert_eq!(result.len(), 1);
    assert_eq!(rmap.get(&1).unwrap().mtype, MessageType::Ok); // Ack for 1
    assert_eq!(rmap.get(&1).unwrap().mid, 5);
    assert_eq!(ctx.clients.get(&1).unwrap().last_mid, 5);

    // --- Cycle 1 ---
    // CID 2 (dependency met) and CID 3 (root) should start.
    let result = proc.on_cycle_start(&mut ctx, 124).unwrap();
    let rmap: HashMap<u16, &Message> = result.iter().map(|m| (m.cid, m)).collect();
    assert_eq!(result.len(), 2);
    assert_eq!(rmap.get(&2).unwrap().mtype, MessageType::Start); // Start for 2
    assert_eq!(
        rmap.get(&2).unwrap().get_extra("cycle"),
        Some(&"1".to_string())
    );
    assert_eq!(rmap.get(&3).unwrap().mtype, MessageType::Start); // Start for 3
    assert_eq!(
        rmap.get(&3).unwrap().get_extra("cycle"),
        Some(&"1".to_string())
    );
}

#[test]
fn test_client_ready_late() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context_scenarios();
    let proc = ManagerProcRunning;

    // setup condition.
    proc.enter_state(&mut ctx);
    for i in 1..=3 {
        let _ = ctx.sched.on_ready(i);
    }

    // --- Cycle 0 ---
    // CID 0 is in Idle, mark as Late.
    // CID 1 is Skip. (CID 2 waits for its cycle)
    let result = proc.on_cycle_start(&mut ctx, 123).unwrap();
    let rmap: HashMap<u16, &Message> = result.iter().map(|m| (m.cid, m)).collect();
    assert_eq!(result.len(), 1);
    assert_eq!(rmap.get(&1).unwrap().mtype, MessageType::Skip);

    // CID 1 sends READY again.
    let result = send_ready(&proc, &mut ctx, 1, 1);
    assert_eq!(result.len(), 0);
    assert_eq!(ctx.clients.get(&1).unwrap().last_mid, 1);

    // Late Ready arrives from CID 0.
    let result = send_ready(&proc, &mut ctx, 0, 1);
    let rmap: HashMap<u16, &Message> = result.iter().map(|m| (m.cid, m)).collect();
    assert_eq!(result.len(), 1);
    assert_eq!(rmap.get(&0).unwrap().mtype, MessageType::Late);
    assert_eq!(rmap.get(&0).unwrap().mid, 1);
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 1);

    // Retry Ready arrives from CID 0.
    let result = send_ready(&proc, &mut ctx, 0, 2);
    assert_eq!(result.len(), 0);
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 2);

    // --- Cycle 1 ---
    // CID 2 is autonomously skipped (since 1 was skipped).
    // CID 3 starts (dependency met).
    let result = proc.on_cycle_start(&mut ctx, 124).unwrap();
    let rmap: HashMap<u16, &Message> = result.iter().map(|m| (m.cid, m)).collect();
    assert_eq!(result.len(), 2);
    assert_eq!(rmap.get(&2).unwrap().mtype, MessageType::Skip);
    assert_eq!(rmap.get(&3).unwrap().mtype, MessageType::Start);
}

#[test]
fn test_overrun_and_skip_chain() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context_scenarios();
    let proc = ManagerProcRunning;

    // setup condition.
    proc.enter_state(&mut ctx);
    for i in 0..=3 {
        let _ = ctx.sched.on_ready(i);
    }

    // --- Cycle 0 ---
    // CID 0 starts.
    let _ = proc.on_cycle_start(&mut ctx, 123).unwrap();
    // CID 0 is still RUNNING (Overrun trigger).

    // --- Cycle 1 ---
    // CID 3 starts (dependency met).
    // CID 2 autonomously skips due to unmet dependency 1 (1 is not done).
    let result = proc.on_cycle_start(&mut ctx, 124).unwrap();
    let rmap: HashMap<u16, &Message> = result.iter().map(|m| (m.cid, m)).collect();
    assert_eq!(result.len(), 2);
    assert_eq!(rmap.get(&2).unwrap().mtype, MessageType::Skip);
    assert_eq!(rmap.get(&3).unwrap().mtype, MessageType::Start);

    // CID 2 sends READY again to recover from Skip.
    let _ = send_ready(&proc, &mut ctx, 2, 1);

    // CID 3 completed.
    let _ = send_done(&proc, &mut ctx, 3, 1);
    let _ = send_ready(&proc, &mut ctx, 3, 2);

    // --- Cycle 2 ---
    // CID 0 is still Running -> Overrun.
    // Dependents in the same cycle (CID 1) should be Skipped.
    let result = proc.on_cycle_start(&mut ctx, 125).unwrap();
    let rmap: HashMap<u16, &Message> = result.iter().map(|m| (m.cid, m)).collect();
    assert_eq!(result.len(), 1);
    assert_eq!(rmap.get(&1).unwrap().mtype, MessageType::Skip);

    // CID 1 sends READY again.
    let _ = send_ready(&proc, &mut ctx, 1, 1);

    // --- Cycle 3 ---
    // CID 2 autonomously skips due to unmet dependency 1.
    // CID 3 starts (dependency met).
    let result = proc.on_cycle_start(&mut ctx, 126).unwrap();
    let rmap: HashMap<u16, &Message> = result.iter().map(|m| (m.cid, m)).collect();
    assert_eq!(result.len(), 2);
    assert_eq!(rmap.get(&2).unwrap().mtype, MessageType::Skip);
    assert_eq!(rmap.get(&3).unwrap().mtype, MessageType::Start);
}

#[test]
fn test_retransmission_handling() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context_scenarios();
    let proc = ManagerProcRunning;

    // setup condition.
    proc.enter_state(&mut ctx);
    for i in 0..=3 {
        let _ = ctx.sched.on_ready(i);
    }

    // Ready retransmission while Running.
    let _ = proc.on_cycle_start(&mut ctx, 123); // CID 0 is Running.
    let result = send_ready(&proc, &mut ctx, 0, 1);
    let rmap: HashMap<u16, &Message> = result.iter().map(|m| (m.cid, m)).collect();
    assert_eq!(result.len(), 1);
    assert_eq!(rmap.get(&0).unwrap().mtype, MessageType::Start); // Should allow to continue.
    assert_eq!(rmap.get(&0).unwrap().mid, 1);
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 1);
    assert_eq!(
        rmap.get(&0).unwrap().get_extra("cycle"),
        Some(&"0".to_string())
    );

    // Done retransmission while Idle uses the same MID.
    let _ = send_done(&proc, &mut ctx, 0, 2); // CID 0 becomes Idle.
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 2);
    let result = send_done(&proc, &mut ctx, 0, 2);
    let rmap: HashMap<u16, &Message> = result.iter().map(|m| (m.cid, m)).collect();
    assert_eq!(result.len(), 1);
    assert_eq!(rmap.get(&0).unwrap().mtype, MessageType::Ok); // Ack for retransmission.
    assert_eq!(rmap.get(&0).unwrap().mid, 2);
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 2);
}

#[test]
fn test_overrun_recovery_by_ready_retransmit() {
    init_test_logger();
    let proc = ManagerProcRunning;
    let mut ctx = create_running_context(
        &[ClientConfig::builder(0, 1)
            .max_consecutive_faults(3)
            .build()
            .unwrap()],
        true,
    );
    proc.enter_state(&mut ctx);
    // Explicitly enable statistics collection because ServerConfig::default() sets it to 0.
    ctx.stats.interval_cycle = 10;

    // Cycle 0: CID 0 starts (simulating lost START packet).
    let r0 = proc.on_cycle_start(&mut ctx, 1).unwrap();
    assert_eq!(r0.len(), 1);
    assert_eq!(r0[0].cid, 0);
    assert_eq!(r0[0].mtype, MessageType::Start);
    assert_eq!(r0[0].get_extra("cycle"), Some(&"0".to_string()));
    assert_eq!(ctx.sched.get_process_state(0), Some(ProcessState::Running));
    assert!(ctx.clients.get(&0).unwrap().running_start_at.is_some());

    // Cycle 1: CID 0 transitions Running -> Overrun.
    let r1 = proc.on_cycle_start(&mut ctx, 2).unwrap();
    assert!(r1.is_empty());
    assert_eq!(ctx.sched.get_process_state(0), Some(ProcessState::Overrun));
    assert_eq!(ctx.clients.get(&0).unwrap().consecutive_faults, 1);
    assert!(ctx.clients.get(&0).unwrap().running_start_at.is_some());

    // Retransmitted READY during Overrun returns LATE and resets state to Idle without polluting overrun stats.
    let r_late = send_ready(&proc, &mut ctx, 0, 1);
    assert_eq!(r_late.len(), 1);
    assert_eq!(r_late[0].cid, 0);
    assert_eq!(r_late[0].mid, 1);
    assert_eq!(r_late[0].mtype, MessageType::Late);
    assert_eq!(r_late[0].get_extra("cycle"), Some(&"1".to_string()));
    assert_eq!(ctx.sched.get_process_state(0), Some(ProcessState::Idle));

    let client_after_late = ctx.clients.get(&0).unwrap();
    assert_eq!(client_after_late.last_mid, 1);
    assert!(client_after_late.running_start_at.is_none());
    assert_eq!(client_after_late.stats.late_count, 1);
    assert_eq!(client_after_late.stats.trigger_count, 1);
    assert_eq!(client_after_late.stats.overrun_count, 0);
    assert_eq!(client_after_late.stats.overrun_time_min, u32::MAX);
    assert_eq!(client_after_late.stats.overrun_time_max, 0);
    assert_eq!(client_after_late.stats.overrun_time_sum, 0);

    // Fresh READY after LATE transitions Idle -> Ready without immediate response.
    let r_ready = send_ready(&proc, &mut ctx, 0, 2);
    assert!(r_ready.is_empty());
    assert_eq!(ctx.sched.get_process_state(0), Some(ProcessState::Ready));
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 2);

    // Cycle 2: CID 0 starts cleanly and normal completion resets consecutive_faults.
    let r2 = proc.on_cycle_start(&mut ctx, 3).unwrap();
    assert_eq!(r2.len(), 1);
    assert_eq!(r2[0].cid, 0);
    assert_eq!(r2[0].mid, 2);
    assert_eq!(r2[0].mtype, MessageType::Start);
    assert_eq!(r2[0].get_extra("cycle"), Some(&"2".to_string()));
    assert_eq!(ctx.sched.get_process_state(0), Some(ProcessState::Running));

    let r_done = send_done(&proc, &mut ctx, 0, 3);
    assert_eq!(r_done.len(), 1);
    assert_eq!(r_done[0].cid, 0);
    assert_eq!(r_done[0].mid, 3);
    assert_eq!(r_done[0].mtype, MessageType::Ok);
    assert_eq!(ctx.sched.get_process_state(0), Some(ProcessState::Idle));

    let client_after_done = ctx.clients.get(&0).unwrap();
    assert_eq!(client_after_done.last_mid, 3);
    assert_eq!(client_after_done.consecutive_faults, 0);
    assert_eq!(client_after_done.stats.success_count, 1);
    assert_eq!(client_after_done.stats.trigger_count, 2);
    assert_eq!(client_after_done.stats.overrun_count, 0);
}

#[test]
fn test_pipeline_interleave_start_cycle() {
    init_test_logger();
    let client_configs = vec![
        // Chain 1 (starts from cycle 0)
        ClientConfig::builder(10, 2)
            .start_cycle(0)
            .offset(0)
            .build()
            .unwrap(),
        ClientConfig::builder(11, 2)
            .start_cycle(0)
            .offset(1)
            .depends(vec![10])
            .build()
            .unwrap(),
        // Chain 2 (starts from cycle 1, interleaved!)
        ClientConfig::builder(20, 2)
            .start_cycle(1)
            .offset(0)
            .build()
            .unwrap(),
        ClientConfig::builder(21, 2)
            .start_cycle(1)
            .offset(1)
            .depends(vec![20])
            .build()
            .unwrap(),
    ];

    let mut ctx = create_running_context(&client_configs, true);
    let proc = ManagerProcRunning;
    proc.enter_state(&mut ctx);

    // --- Cycle 0 ---
    // Chain 1 (CID 10) starts. Chain 2 (CID 20) is dormant (running_cycle 0 < start_cycle 1).
    let result = proc.on_cycle_start(&mut ctx, 100).unwrap();
    let started_cids: Vec<u16> = result.iter().map(|m| m.cid).collect();
    assert_eq!(started_cids, vec![10]);

    // Complete CID 10.
    let _ = send_done(&proc, &mut ctx, 10, 1);
    let _ = send_ready(&proc, &mut ctx, 10, 2);

    // --- Cycle 1 ---
    // Chain 1: CID 11 starts (offset 1, dependency on CID 10 met).
    // Chain 2: CID 20 starts (process_cycle = 1 - 1 = 0, offset 0).
    let result = proc.on_cycle_start(&mut ctx, 101).unwrap();
    let mut started_cids: Vec<u16> = result.iter().map(|m| m.cid).collect();
    started_cids.sort();
    assert_eq!(started_cids, vec![11, 20]);

    // Complete CID 11 and CID 20.
    let _ = send_done(&proc, &mut ctx, 11, 1);
    let _ = send_ready(&proc, &mut ctx, 11, 2);
    let _ = send_done(&proc, &mut ctx, 20, 1);
    let _ = send_ready(&proc, &mut ctx, 20, 2);

    // --- Cycle 2 ---
    // Chain 1: CID 10 starts again (process_cycle = 2, offset 0).
    // Chain 2: CID 21 starts (process_cycle = 2 - 1 = 1, offset 1, dependency on CID 20 met).
    let result = proc.on_cycle_start(&mut ctx, 102).unwrap();
    let mut started_cids: Vec<u16> = result.iter().map(|m| m.cid).collect();
    started_cids.sort();
    assert_eq!(started_cids, vec![10, 21]);
}

// -----
// Fail-safe scenarios.

#[test]
fn test_failsafe_disabled_when_threshold_zero() {
    init_test_logger();
    let proc = ManagerProcRunning;
    let mut ctx = create_running_context(
        &[ClientConfig::builder(0, 1)
            .max_consecutive_faults(0)
            .build()
            .unwrap()],
        true,
    );
    proc.enter_state(&mut ctx);

    let r0 = proc.on_cycle_start(&mut ctx, 0).unwrap();
    assert_eq!(r0.len(), 1);

    for cycle in 1..=10 {
        let r = proc.on_cycle_start(&mut ctx, cycle).unwrap();
        assert!(r.is_empty());
    }

    assert_eq!(ctx.clients.get(&0).unwrap().consecutive_faults, 0);
    assert_eq!(ctx.state, ManagerState::Running);
    assert!(!ctx.state_changed);
    assert_eq!(ctx.exit_reason, None);
}

#[test]
fn test_failsafe_single_spike_recovery() {
    init_test_logger();
    let proc = ManagerProcRunning;
    // CID 0 tests Overrun recovery; CID 1 and floating CID 2 test Late and Skip recovery with stats disabled.
    let mut ctx = create_running_context(
        &[
            ClientConfig::builder(0, 1)
                .max_consecutive_faults(2)
                .build()
                .unwrap(),
            ClientConfig::builder(1, 1)
                .max_consecutive_faults(2)
                .build()
                .unwrap(),
            ClientConfig::builder(2, 1)
                .depends(vec![1])
                .max_consecutive_faults(2)
                .build()
                .unwrap(),
        ],
        true,
    );
    proc.enter_state(&mut ctx);

    // Cycle 0: CID 0 and CID 1 start; CID 1 completes and unlocks CID 2, then only CID 2 becomes Ready again.
    let r0 = proc.on_cycle_start(&mut ctx, 0).unwrap();
    assert_eq!(r0.len(), 2);
    let r_done1 = send_done(&proc, &mut ctx, 1, 2);
    assert_eq!(r_done1.len(), 2); // Ok(CID 1) + Start(CID 2)
    let _ = send_done(&proc, &mut ctx, 2, 2);
    let _ = send_ready(&proc, &mut ctx, 2, 3);
    // Leave CID 0 Running (Overrun) and CID 1 Idle (Late).

    // Cycle 1: CID 0 -> Overrun (1), CID 1 -> Late (1), CID 2 -> Skip (1).
    let r1 = proc.on_cycle_start(&mut ctx, 1).unwrap();
    assert_eq!(r1.len(), 1);
    assert_eq!(r1[0].mtype, MessageType::Skip);
    assert_eq!(r1[0].cid, 2);
    assert_eq!(ctx.state, ManagerState::Running);
    assert_eq!(ctx.clients.get(&0).unwrap().consecutive_faults, 1);
    assert_eq!(ctx.clients.get(&1).unwrap().consecutive_faults, 1);
    assert_eq!(ctx.clients.get(&2).unwrap().consecutive_faults, 1);

    // Recovery transitions before Cycle 2 must preserve consecutive_faults until Running -> Idle.
    let _ = send_done(&proc, &mut ctx, 0, 2); // Overrun -> Late
    assert_eq!(ctx.clients.get(&0).unwrap().consecutive_faults, 1);
    let r_late0 = send_ready(&proc, &mut ctx, 0, 3); // Late -> Idle
    assert_eq!(r_late0[0].mtype, MessageType::Late);
    assert_eq!(ctx.clients.get(&0).unwrap().consecutive_faults, 1);
    let _ = send_ready(&proc, &mut ctx, 0, 4); // Idle -> Ready
    let r_late1 = send_ready(&proc, &mut ctx, 1, 3); // Late -> Idle
    assert_eq!(r_late1[0].mtype, MessageType::Late);
    let _ = send_ready(&proc, &mut ctx, 1, 4); // Idle -> Ready
    let _ = send_ready(&proc, &mut ctx, 2, 4); // Skip -> Ready
    assert_eq!(ctx.clients.get(&0).unwrap().consecutive_faults, 1);
    assert_eq!(ctx.clients.get(&1).unwrap().consecutive_faults, 1);
    assert_eq!(ctx.clients.get(&2).unwrap().consecutive_faults, 1);

    // Cycle 2: Normal completion from Running -> Idle resets all three fault counters to 0.
    let r2 = proc.on_cycle_start(&mut ctx, 2).unwrap();
    assert_eq!(r2.len(), 2);
    let _ = send_done(&proc, &mut ctx, 0, 5);
    let _ = send_done(&proc, &mut ctx, 1, 5);
    let _ = send_done(&proc, &mut ctx, 2, 5);
    assert_eq!(ctx.clients.get(&0).unwrap().consecutive_faults, 0);
    assert_eq!(ctx.clients.get(&1).unwrap().consecutive_faults, 0);
    assert_eq!(ctx.clients.get(&2).unwrap().consecutive_faults, 0);
    assert_eq!(ctx.state, ManagerState::Running);
}

#[test]
fn test_failsafe_chronic_overrun_does_not_reset() {
    init_test_logger();
    let proc = ManagerProcRunning;
    let mut ctx = create_running_context(
        &[ClientConfig::builder(0, 1)
            .max_consecutive_faults(2)
            .build()
            .unwrap()],
        true,
    );
    proc.enter_state(&mut ctx);

    // Cycle 0: Start CID 0 and miss deadline.
    let r0 = proc.on_cycle_start(&mut ctx, 0).unwrap();
    assert_eq!(r0.len(), 1);
    assert_eq!(r0[0].mtype, MessageType::Start);

    // Cycle 1: Overrun (faults = 1), below threshold 2.
    let r1 = proc.on_cycle_start(&mut ctx, 1).unwrap();
    assert!(r1.is_empty());
    assert_eq!(ctx.state, ManagerState::Running);
    assert_eq!(ctx.clients.get(&0).unwrap().consecutive_faults, 1);

    // Recover via Overrun -> Late -> Idle -> Ready; fault counter must remain 1.
    let _ = send_done(&proc, &mut ctx, 0, 2);
    let r_late = send_ready(&proc, &mut ctx, 0, 3);
    assert_eq!(r_late[0].mtype, MessageType::Late);
    let _ = send_ready(&proc, &mut ctx, 0, 4);
    assert_eq!(ctx.clients.get(&0).unwrap().consecutive_faults, 1);

    // Cycle 2: Start CID 0 again and miss deadline a second time.
    let r2 = proc.on_cycle_start(&mut ctx, 2).unwrap();
    assert_eq!(r2.len(), 1);
    assert_eq!(r2[0].mtype, MessageType::Start);
    assert_eq!(ctx.clients.get(&0).unwrap().consecutive_faults, 1);

    // Cycle 3: Overrun again reaches threshold 2 and triggers FailSafe.
    let r3 = proc.on_cycle_start(&mut ctx, 3).unwrap();
    assert!(r3.is_empty());
    assert_eq!(ctx.clients.get(&0).unwrap().consecutive_faults, 2);
    assert_eq!(ctx.state, ManagerState::Exiting);
    assert!(ctx.state_changed);
    assert_eq!(
        ctx.exit_reason,
        Some(vec![
            ("reason".to_string(), "FailSafe".to_string()),
            ("cid".to_string(), "000".to_string()),
        ])
    );
}

#[test]
fn test_failsafe_stalled_continuation_and_other_client_progress() {
    init_test_logger();
    let proc = ManagerProcRunning;
    // CID 0 stalls in Overrun, CID 1 completes normally every cycle, CID 2 stalls in Late.
    let mut ctx = create_running_context(
        &[
            ClientConfig::builder(0, 1)
                .max_consecutive_faults(3)
                .build()
                .unwrap(),
            ClientConfig::builder(1, 1)
                .max_consecutive_faults(0)
                .build()
                .unwrap(),
            ClientConfig::builder(2, 1)
                .max_consecutive_faults(4)
                .build()
                .unwrap(),
        ],
        true,
    );
    proc.enter_state(&mut ctx);

    // Cycle 0: All three start; CID 1 and CID 2 finish, only CID 1 becomes Ready again.
    let r0 = proc.on_cycle_start(&mut ctx, 0).unwrap();
    assert_eq!(r0.len(), 3);
    let _ = send_done(&proc, &mut ctx, 1, 2);
    let _ = send_ready(&proc, &mut ctx, 1, 3);
    let _ = send_done(&proc, &mut ctx, 2, 2);

    // Cycle 1: CID 0 -> Overrun (1), CID 2 -> Late (1), CID 1 -> Start.
    let r1 = proc.on_cycle_start(&mut ctx, 1).unwrap();
    assert_eq!(r1.len(), 1);
    assert_eq!(r1[0].mtype, MessageType::Start);
    assert_eq!(r1[0].cid, 1);
    assert_eq!(ctx.clients.get(&0).unwrap().consecutive_faults, 1);
    assert_eq!(ctx.clients.get(&2).unwrap().consecutive_faults, 1);
    let _ = send_done(&proc, &mut ctx, 1, 4);
    let _ = send_ready(&proc, &mut ctx, 1, 5);

    // Cycle 2: Stalled Overrun (CID 0 -> 2) and Late (CID 2 -> 2) continue without aborting CID 1.
    let r2 = proc.on_cycle_start(&mut ctx, 2).unwrap();
    assert_eq!(r2.len(), 1);
    assert_eq!(r2[0].mtype, MessageType::Start);
    assert_eq!(r2[0].cid, 1);
    assert_eq!(ctx.clients.get(&0).unwrap().consecutive_faults, 2);
    assert_eq!(ctx.clients.get(&2).unwrap().consecutive_faults, 2);
    assert_eq!(ctx.state, ManagerState::Running);
    let _ = send_done(&proc, &mut ctx, 1, 6);
    let _ = send_ready(&proc, &mut ctx, 1, 7);

    // Cycle 3: CID 0 hits threshold 3 while CID 1 still receives its Start for Cycle 3.
    let r3 = proc.on_cycle_start(&mut ctx, 3).unwrap();
    assert_eq!(r3.len(), 1);
    assert_eq!(r3[0].mtype, MessageType::Start);
    assert_eq!(r3[0].cid, 1);
    assert_eq!(ctx.clients.get(&0).unwrap().consecutive_faults, 3);
    assert_eq!(ctx.clients.get(&2).unwrap().consecutive_faults, 3);
    assert_eq!(ctx.state, ManagerState::Exiting);
    assert_eq!(
        ctx.exit_reason,
        Some(vec![
            ("reason".to_string(), "FailSafe".to_string()),
            ("cid".to_string(), "000".to_string()),
        ])
    );
}

#[test]
fn test_failsafe_floating_client() {
    init_test_logger();
    let proc = ManagerProcRunning;
    // CID 20 is floating (depends on CID 10 with same interval/offset).
    let mut ctx = create_running_context(
        &[
            ClientConfig::builder(10, 1)
                .max_consecutive_faults(0)
                .build()
                .unwrap(),
            ClientConfig::builder(20, 1)
                .depends(vec![10])
                .max_consecutive_faults(2)
                .build()
                .unwrap(),
        ],
        true,
    );
    proc.enter_state(&mut ctx);

    // Cycle 0: CID 10 starts and stalls.
    let r0 = proc.on_cycle_start(&mut ctx, 0).unwrap();
    assert_eq!(r0.len(), 1);
    assert_eq!(r0[0].cid, 10);

    // Cycle 1: CID 10 -> Overrun, floating CID 20 -> Skip (faults = 1).
    let r1 = proc.on_cycle_start(&mut ctx, 1).unwrap();
    assert_eq!(r1.len(), 1);
    assert_eq!(r1[0].mtype, MessageType::Skip);
    assert_eq!(r1[0].cid, 20);
    assert_eq!(ctx.clients.get(&20).unwrap().consecutive_faults, 1);
    assert_eq!(ctx.state, ManagerState::Running);

    // Cycle 2: Floating CID 20 remains stalled in Skip (faults = 2) and triggers FailSafe.
    let r2 = proc.on_cycle_start(&mut ctx, 2).unwrap();
    assert!(r2.is_empty());
    assert_eq!(ctx.clients.get(&20).unwrap().consecutive_faults, 2);
    assert_eq!(ctx.state, ManagerState::Exiting);
    assert_eq!(
        ctx.exit_reason,
        Some(vec![
            ("reason".to_string(), "FailSafe".to_string()),
            ("cid".to_string(), "020".to_string()),
        ])
    );
}

#[test]
fn test_failsafe_simultaneous_breach_deterministic_lowest_cid() {
    init_test_logger();
    let proc = ManagerProcRunning;
    // Configure clients in non-ascending CID order to verify deterministic ascending evaluation.
    let mut ctx = create_running_context(
        &[
            ClientConfig::builder(30, 1)
                .max_consecutive_faults(1)
                .build()
                .unwrap(),
            ClientConfig::builder(10, 1)
                .max_consecutive_faults(1)
                .build()
                .unwrap(),
            ClientConfig::builder(20, 1)
                .max_consecutive_faults(1)
                .build()
                .unwrap(),
        ],
        true,
    );
    proc.enter_state(&mut ctx);

    // Cycle 0: All clients start and miss deadline simultaneously.
    let r0 = proc.on_cycle_start(&mut ctx, 0).unwrap();
    assert_eq!(r0.len(), 3);

    // Cycle 1: All three breach threshold in the same cycle; CID 010 must be chosen.
    let r1 = proc.on_cycle_start(&mut ctx, 1).unwrap();
    assert!(r1.is_empty());
    assert_eq!(ctx.clients.get(&10).unwrap().consecutive_faults, 1);
    assert_eq!(ctx.clients.get(&20).unwrap().consecutive_faults, 1);
    assert_eq!(ctx.clients.get(&30).unwrap().consecutive_faults, 1);
    assert_eq!(ctx.state, ManagerState::Exiting);
    assert_eq!(
        ctx.exit_reason,
        Some(vec![
            ("reason".to_string(), "FailSafe".to_string()),
            ("cid".to_string(), "010".to_string()),
        ])
    );
}

#[test]
fn test_failsafe_preserves_start_skip_and_notifies_ready_clients() {
    init_test_logger();
    let proc = ManagerProcRunning;
    let mut ctx = create_running_context(
        &[
            // Triggers FailSafe at Cycle 1.
            ClientConfig::builder(10, 1)
                .max_consecutive_faults(1)
                .build()
                .unwrap(),
            // Dependent of CID 10: transitions to Skip at Cycle 1 and receives SKIP.
            ClientConfig::builder(20, 1)
                .depends(vec![10])
                .max_consecutive_faults(0)
                .build()
                .unwrap(),
            // Normal root client: transitions to Running at Cycle 1 and receives START.
            ClientConfig::builder(30, 1)
                .max_consecutive_faults(0)
                .build()
                .unwrap(),
            // Dormant Ready client (not target at Cycle 0 or 1): receives ERROR from going_to_exit.
            ClientConfig::builder(40, 3)
                .offset(2)
                .max_consecutive_faults(0)
                .build()
                .unwrap(),
        ],
        true,
    );
    proc.enter_state(&mut ctx);

    // Cycle 0: CID 10 and CID 30 start; complete only CID 30 so CID 10 enters Overrun at Cycle 1.
    let r0 = proc.on_cycle_start(&mut ctx, 0).unwrap();
    assert_eq!(r0.len(), 2);
    let _ = send_done(&proc, &mut ctx, 30, 2);
    let _ = send_ready(&proc, &mut ctx, 30, 3);

    // Cycle 1: FailSafe fires alongside SKIP (CID 20), START (CID 30), and ERROR (CID 40).
    let r1 = proc.on_cycle_start(&mut ctx, 1).unwrap();
    let rmap: HashMap<u16, &Message> = r1.iter().map(|m| (m.cid, m)).collect();
    assert_eq!(r1.len(), 3);
    assert_eq!(rmap.len(), 3);
    assert!(!rmap.contains_key(&10));
    assert_eq!(rmap.get(&20).unwrap().mtype, MessageType::Skip);
    assert_eq!(rmap.get(&30).unwrap().mtype, MessageType::Start);
    assert_eq!(rmap.get(&40).unwrap().mtype, MessageType::Error);
    assert_eq!(
        rmap.get(&40).unwrap().get_extra("reason"),
        Some(&"FailSafe".to_string())
    );
    assert_eq!(
        rmap.get(&40).unwrap().get_extra("cid"),
        Some(&"010".to_string())
    );
    assert_eq!(ctx.state, ManagerState::Exiting);
    assert_eq!(ctx.clients.get(&40).unwrap().state, ClientState::Exiting);
    assert_eq!(
        ctx.exit_reason,
        Some(vec![
            ("reason".to_string(), "FailSafe".to_string()),
            ("cid".to_string(), "010".to_string()),
        ])
    );
}
