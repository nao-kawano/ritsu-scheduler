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

use ritsu_config::{ClientConfig, SchedulerConfig, ServerConfig};

// -----
// Test helpers.

fn init_test_logger() {
    let _ = flexi_logger::Logger::try_with_str("trace")
        .unwrap()
        .log_to_stderr()
        .write_mode(flexi_logger::WriteMode::SupportCapture)
        .start();
}

fn create_context() -> ManagerContext {
    create_context_with_timeout(0)
}

fn create_context_with_timeout(shutdown_timeout_ms: u32) -> ManagerContext {
    let client_configs = vec![
        ClientConfig::new(0, 1).unwrap(),
        ClientConfig::builder(1, 2).offset(1).build().unwrap(),
        ClientConfig::builder(2, 1)
            .depends(vec![0])
            .build()
            .unwrap(),
    ];
    let server_config = ServerConfig {
        shutdown_timeout_ms,
        ..ServerConfig::default()
    };
    let scheduler_config = SchedulerConfig {
        server_config,
        client_configs,
    };
    let rules = scheduler_config.get_client_rules();

    let mut ctx = ManagerContext::new(
        &scheduler_config.server_config,
        &scheduler_config.client_configs,
        &rules,
    );
    ctx.state = ManagerState::Exiting;
    ctx.exit_reason = Some(vec![("reason".to_string(), "Shutdown".to_string())]);
    ctx.clients.get_mut(&0).unwrap().state = ClientState::Exiting;
    ctx.clients.get_mut(&1).unwrap().state = ClientState::Active;
    ctx.clients.get_mut(&2).unwrap().state = ClientState::Active;
    ctx.clients.get_mut(&0).unwrap().last_mid = 9;
    ctx.clients.get_mut(&1).unwrap().last_mid = 9;
    ctx.clients.get_mut(&2).unwrap().last_mid = 9;
    ctx.num_active_clients = 3;
    ctx
}

fn past_instant(ms: u64) -> std::time::Instant {
    let now = std::time::Instant::now();
    now.checked_sub(std::time::Duration::from_millis(ms))
        .unwrap_or_else(|| {
            std::thread::sleep(std::time::Duration::from_millis(ms));
            now
        })
}

// -----
// API tests (ManagerProc order).

#[test]
fn test_enter_state() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context();
    let proc = ManagerProcExiting;

    // setup condition.
    ctx.stats.exiting_start_at = None;

    // send event.
    proc.enter_state(&mut ctx);

    // check result.
    assert_eq!(ctx.state, ManagerState::Exiting);
    assert_eq!(ctx.state_changed, false);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::Exiting);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::Active);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::Active);
    assert_eq!(ctx.num_active_clients, 3);
    assert!(ctx.stats.exiting_start_at.is_some());
}

#[test]
fn test_on_cycle_start_timeout_disabled() {
    init_test_logger();
    let mut ctx = create_context_with_timeout(0);
    ctx.stats.exiting_start_at = Some(past_instant(100));
    let proc = ManagerProcExiting;

    let result = proc.on_cycle_start(&mut ctx, 100).unwrap();

    assert!(result.is_empty());
    assert_eq!(ctx.state, ManagerState::Exiting);
    assert!(!ctx.state_changed);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::Exiting);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::Active);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::Active);
    assert_eq!(ctx.num_active_clients, 3);
}

#[test]
fn test_on_cycle_start_timeout_not_elapsed() {
    init_test_logger();
    let mut ctx = create_context_with_timeout(60_000);
    ctx.stats.exiting_start_at = Some(std::time::Instant::now());
    let proc = ManagerProcExiting;

    let result = proc.on_cycle_start(&mut ctx, 100).unwrap();

    assert!(result.is_empty());
    assert_eq!(ctx.state, ManagerState::Exiting);
    assert!(!ctx.state_changed);
}

#[test]
fn test_on_cycle_start_timeout_exceeded_forces_exited() {
    init_test_logger();
    let mut ctx = create_context_with_timeout(50);
    ctx.stats.exiting_start_at = Some(past_instant(100));
    let proc = ManagerProcExiting;

    let result = proc.on_cycle_start(&mut ctx, 100).unwrap();

    assert!(result.is_empty());
    assert_eq!(ctx.state, ManagerState::Exited);
    assert!(ctx.state_changed);
}

#[test]
fn test_on_client_join() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context();
    let proc = ManagerProcExiting;

    // setup condition: CID 0 has not joined yet (late arrival during shutdown).
    ctx.clients.get_mut(&0).unwrap().state = ClientState::None;
    ctx.num_active_clients = 2;

    // send event.
    let m = Message::new(MessageType::Join, 5, 0, None).unwrap();
    let result = proc.on_client_join(&mut ctx, &m).unwrap();

    // check result.
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].mtype, MessageType::Error);
    assert_eq!(result[0].mid, 5);
    assert_eq!(result[0].cid, 0);
    assert_eq!(result[0].get_extra("reason"), Some(&"Shutdown".to_string()));
    assert_eq!(ctx.state, ManagerState::Exiting);
    assert!(!ctx.state_changed);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::None);
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 9);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::Active);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::Active);
    assert_eq!(ctx.num_active_clients, 2);
}

#[test]
fn test_on_client_join_already_joined_dropped() {
    init_test_logger();
    let mut ctx = create_context();
    let proc = ManagerProcExiting;

    // Cover all already-joined client states in one context.
    ctx.clients.get_mut(&0).unwrap().state = ClientState::Sync;
    ctx.clients.get_mut(&1).unwrap().state = ClientState::Active;
    ctx.clients.get_mut(&2).unwrap().state = ClientState::Exiting;
    ctx.num_active_clients = 3;

    for (cid, mid) in [(0, 1), (1, 2), (2, 3)] {
        let m = Message::new(MessageType::Join, mid, cid, None).unwrap();
        let result = proc.on_client_join(&mut ctx, &m).unwrap();

        assert!(result.is_empty());
        assert_eq!(ctx.state, ManagerState::Exiting);
        assert!(!ctx.state_changed);
        assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::Sync);
        assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::Active);
        assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::Exiting);
        assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 9);
        assert_eq!(ctx.clients.get(&1).unwrap().last_mid, 9);
        assert_eq!(ctx.clients.get(&2).unwrap().last_mid, 9);
        assert_eq!(ctx.num_active_clients, 3);
    }
}

#[test]
fn test_on_client_ready() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context();
    let proc = ManagerProcExiting;

    // send event from active client.
    let m = Message::new(MessageType::Ready, 1, 1, None).unwrap();
    let result = proc.on_client_ready(&mut ctx, &m).unwrap();

    // check result.
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].mtype, MessageType::Error);
    assert_eq!(result[0].mid, 1);
    assert_eq!(result[0].cid, 1);
    assert_eq!(result[0].get_extra("reason"), Some(&"Shutdown".to_string()));
    assert_eq!(ctx.state, ManagerState::Exiting);
    assert_eq!(ctx.state_changed, false);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::Exiting);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::Exiting);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::Active);
    assert_eq!(ctx.clients.get(&1).unwrap().last_mid, 1);
    assert_eq!(ctx.num_active_clients, 3);

    // Retransmitted READY on fixture Exiting client (CID 0, last_mid=9) resends ERROR and updates last_mid.
    let m_retx = Message::new(MessageType::Ready, 2, 0, None).unwrap();
    let result_retx = proc.on_client_ready(&mut ctx, &m_retx).unwrap();
    assert_eq!(result_retx.len(), 1);
    assert_eq!(result_retx[0].mtype, MessageType::Error);
    assert_eq!(result_retx[0].mid, 2);
    assert_eq!(result_retx[0].cid, 0);
    assert_eq!(
        result_retx[0].get_extra("reason"),
        Some(&"Shutdown".to_string())
    );
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::Exiting);
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 2);

    // READY from Sync client transitions to Exiting, returns ERROR, and updates last_mid.
    ctx.clients.get_mut(&2).unwrap().state = ClientState::Sync;
    let m_sync = Message::new(MessageType::Ready, 3, 2, None).unwrap();
    let result_sync = proc.on_client_ready(&mut ctx, &m_sync).unwrap();
    assert_eq!(result_sync.len(), 1);
    assert_eq!(result_sync[0].mtype, MessageType::Error);
    assert_eq!(result_sync[0].mid, 3);
    assert_eq!(result_sync[0].cid, 2);
    assert_eq!(
        result_sync[0].get_extra("reason"),
        Some(&"Shutdown".to_string())
    );
    assert_eq!(ctx.state, ManagerState::Exiting);
    assert_eq!(ctx.state_changed, false);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::Exiting);
    assert_eq!(ctx.clients.get(&2).unwrap().last_mid, 3);
    assert_eq!(ctx.num_active_clients, 3);

    // READY from disconnected client is dropped without modifying last_mid.
    ctx.clients.get_mut(&2).unwrap().state = ClientState::None;
    ctx.num_active_clients = 2;
    let m_disc = Message::new(MessageType::Ready, 4, 2, None).unwrap();
    let result_disc = proc.on_client_ready(&mut ctx, &m_disc).unwrap();
    assert!(result_disc.is_empty());
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::None);
    assert_eq!(ctx.clients.get(&2).unwrap().last_mid, 3);
    assert_eq!(ctx.num_active_clients, 2);
}

#[test]
fn test_on_client_done() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context();
    let proc = ManagerProcExiting;

    // send event from active client.
    let m = Message::new(MessageType::Done, 2, 2, None).unwrap();
    let result = proc.on_client_done(&mut ctx, &m).unwrap();

    // check result.
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].mtype, MessageType::Ok);
    assert_eq!(result[0].mid, 2);
    assert_eq!(result[0].cid, 2);
    assert_eq!(result[0].get_extra("reason"), None);
    assert_eq!(ctx.state, ManagerState::Exiting);
    assert_eq!(ctx.state_changed, false);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::Exiting);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::Active);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::Active); // Should remain Active (Idle on client)
    assert_eq!(ctx.clients.get(&2).unwrap().last_mid, 2);
    assert_eq!(ctx.num_active_clients, 3);

    // DONE while Exiting is dropped without modifying last_mid.
    let m_exiting = Message::new(MessageType::Done, 3, 0, None).unwrap();
    let result_exiting = proc.on_client_done(&mut ctx, &m_exiting).unwrap();
    assert!(result_exiting.is_empty());
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::Exiting);
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 9);

    // DONE while Sync is dropped without modifying last_mid.
    ctx.clients.get_mut(&1).unwrap().state = ClientState::Sync;
    let m_sync = Message::new(MessageType::Done, 4, 1, None).unwrap();
    let result_sync = proc.on_client_done(&mut ctx, &m_sync).unwrap();
    assert!(result_sync.is_empty());
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::Sync);
    assert_eq!(ctx.clients.get(&1).unwrap().last_mid, 9);

    // DONE from disconnected client is dropped without modifying last_mid.
    ctx.clients.get_mut(&1).unwrap().state = ClientState::None;
    ctx.num_active_clients = 2;
    let m_disc = Message::new(MessageType::Done, 5, 1, None).unwrap();
    let result_disc = proc.on_client_done(&mut ctx, &m_disc).unwrap();
    assert!(result_disc.is_empty());
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::None);
    assert_eq!(ctx.clients.get(&1).unwrap().last_mid, 9);
}

#[test]
fn test_on_client_exit() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context();
    let proc = ManagerProcExiting;

    // send event.
    let m = Message::new(MessageType::Exit, 3, 0, None).unwrap();
    let result = proc.on_client_exit(&mut ctx, &m).unwrap();

    // check result.
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].mtype, MessageType::Ok);
    assert_eq!(result[0].mid, 3);
    assert_eq!(result[0].cid, 0);
    assert_eq!(ctx.state, ManagerState::Exiting);
    assert_eq!(ctx.state_changed, false);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::None);
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 3);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::Active);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::Active);
    assert_eq!(ctx.num_active_clients, 2);

    // Retransmitted EXIT on fixture None client (CID 2, last_mid=9) updates last_mid and echoes Ok.
    ctx.clients.get_mut(&2).unwrap().state = ClientState::None;
    ctx.num_active_clients = 1;
    let m_retx = Message::new(MessageType::Exit, 4, 2, None).unwrap();
    let result_retx = proc.on_client_exit(&mut ctx, &m_retx).unwrap();
    assert_eq!(result_retx.len(), 1);
    assert_eq!(result_retx[0].mtype, MessageType::Ok);
    assert_eq!(result_retx[0].mid, 4);
    assert_eq!(result_retx[0].cid, 2);
    assert_eq!(ctx.state, ManagerState::Exiting);
    assert_eq!(ctx.state_changed, false);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::None);
    assert_eq!(ctx.clients.get(&2).unwrap().last_mid, 4);
    assert_eq!(ctx.num_active_clients, 1);
}

#[test]
fn test_on_client_exit_active_client() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context();
    let proc = ManagerProcExiting;

    // send event from an Active client (autonomous exit).
    let m = Message::new(MessageType::Exit, 6, 1, None).unwrap();
    let result = proc.on_client_exit(&mut ctx, &m).unwrap();

    // check result.
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].mtype, MessageType::Ok);
    assert_eq!(result[0].mid, 6);
    assert_eq!(result[0].cid, 1);
    assert_eq!(ctx.state, ManagerState::Exiting);
    assert_eq!(ctx.state_changed, false);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::Exiting);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::None);
    assert_eq!(ctx.clients.get(&1).unwrap().last_mid, 6);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::Active);
    assert_eq!(ctx.num_active_clients, 2);
}

#[test]
fn test_on_client_exit_all() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context();
    let proc = ManagerProcExiting;

    // setup condition.
    ctx.clients.get_mut(&0).unwrap().state = ClientState::Exiting;
    ctx.clients.get_mut(&1).unwrap().state = ClientState::None;
    ctx.clients.get_mut(&2).unwrap().state = ClientState::None;
    ctx.num_active_clients = 1;

    // send event.
    let m = Message::new(MessageType::Exit, 7, 0, None).unwrap();
    let result = proc.on_client_exit(&mut ctx, &m).unwrap();

    // check result.
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].mtype, MessageType::Ok);
    assert_eq!(result[0].mid, 7);
    assert_eq!(result[0].cid, 0);
    assert_eq!(ctx.state, ManagerState::Exited);
    assert_eq!(ctx.state_changed, true);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::None);
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 7);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::None);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::None);
    assert_eq!(ctx.num_active_clients, 0);
}

#[test]
fn test_on_shutdown() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context();
    let proc = ManagerProcExiting;

    // setup condition.
    // do nothing.

    // send event.
    let result = proc.on_shutdown(&mut ctx).unwrap();

    // check result.
    assert_eq!(result.len(), 0);
    assert_eq!(ctx.state, ManagerState::Exiting);
    assert_eq!(ctx.state_changed, false);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::Exiting);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::Active);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::Active);
    assert_eq!(ctx.num_active_clients, 3);
}
