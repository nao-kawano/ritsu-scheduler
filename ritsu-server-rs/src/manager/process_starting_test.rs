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

fn create_context_with_timeout(startup_timeout_ms: u32) -> ManagerContext {
    let client_configs = vec![
        ClientConfig::new(0, 1).unwrap(),
        ClientConfig::builder(1, 2).offset(1).build().unwrap(),
        ClientConfig::builder(2, 1)
            .depends(vec![0])
            .build()
            .unwrap(),
    ];
    let server_config = ServerConfig {
        startup_timeout_ms,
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
    ctx.state = ManagerState::Starting;
    ctx.clients.get_mut(&0).unwrap().last_mid = 9;
    ctx.clients.get_mut(&1).unwrap().last_mid = 9;
    ctx.clients.get_mut(&2).unwrap().last_mid = 9;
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
    let proc = ManagerProcStarting;

    // setup condition.
    // do nothing.

    // send event.
    proc.enter_state(&mut ctx);

    // check result.
    assert_eq!(ctx.state, ManagerState::Starting);
    assert_eq!(ctx.state_changed, false);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::None);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::None);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::None);
    assert_eq!(ctx.num_active_clients, 0);
}

#[test]
fn test_on_cycle_start_timeout_disabled() {
    init_test_logger();
    let mut ctx = create_context_with_timeout(0);
    let proc = ManagerProcStarting;

    ctx.clients.get_mut(&0).unwrap().state = ClientState::Sync;
    ctx.num_active_clients = 1;
    ctx.stats.created_at = past_instant(100);

    let result = proc.on_cycle_start(&mut ctx, 100).unwrap();

    assert!(result.is_empty());
    assert_eq!(ctx.state, ManagerState::Starting);
    assert!(!ctx.state_changed);
    assert_eq!(ctx.exit_reason, None);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::Sync);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::None);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::None);
    assert_eq!(ctx.num_active_clients, 1);
}

#[test]
fn test_on_cycle_start_timeout_not_elapsed() {
    init_test_logger();
    let mut ctx = create_context_with_timeout(60_000);
    let proc = ManagerProcStarting;

    let result = proc.on_cycle_start(&mut ctx, 100).unwrap();

    assert!(result.is_empty());
    assert_eq!(ctx.state, ManagerState::Starting);
    assert!(!ctx.state_changed);
    assert_eq!(ctx.exit_reason, None);
}

#[test]
fn test_on_cycle_start_timeout_no_clients_transitions_to_exited() {
    init_test_logger();
    let mut ctx = create_context_with_timeout(50);
    ctx.stats.created_at = past_instant(100);
    let proc = ManagerProcStarting;

    let result = proc.on_cycle_start(&mut ctx, 100).unwrap();

    assert!(result.is_empty());
    assert_eq!(ctx.state, ManagerState::Exited);
    assert!(ctx.state_changed);
    assert_eq!(
        ctx.exit_reason,
        Some(vec![("reason".to_string(), "StartupTimeout".to_string())])
    );
}

#[test]
fn test_on_cycle_start_timeout_mixed_clients_transitions_to_exiting() {
    init_test_logger();
    let mut ctx = create_context_with_timeout(50);
    let proc = ManagerProcStarting;

    // Set CID 0 to Active (Ready), CID 1 to Sync, and leave CID 2 as None.
    ctx.clients.get_mut(&0).unwrap().state = ClientState::Active;
    let _ = ctx.sched.on_ready(0).unwrap();
    ctx.clients.get_mut(&1).unwrap().state = ClientState::Sync;
    ctx.num_active_clients = 2;
    ctx.stats.created_at = past_instant(100);

    let result = proc.on_cycle_start(&mut ctx, 100).unwrap();

    // Only Ready (Active) client receives ERROR; Sync and None clients remain untouched.
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].mtype, MessageType::Error);
    assert_eq!(result[0].cid, 0);
    assert_eq!(
        result[0].get_extra("reason"),
        Some(&"StartupTimeout".to_string())
    );
    assert_eq!(ctx.state, ManagerState::Exiting);
    assert!(ctx.state_changed);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::Exiting);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::Sync);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::None);
    assert_eq!(
        ctx.exit_reason,
        Some(vec![("reason".to_string(), "StartupTimeout".to_string())])
    );
}

#[test]
fn test_on_client_join() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context();
    let proc = ManagerProcStarting;

    // setup condition.
    ctx.clients.get_mut(&0).unwrap().state = ClientState::Sync;
    ctx.num_active_clients = 1;

    // send event.
    let m = Message::new(
        MessageType::Join,
        1,
        1,
        Some(vec![(
            "version".to_string(),
            ritsu_message::PROTOCOL_VERSION.to_string(),
        )]),
    )
    .unwrap();
    let result = proc.on_client_join(&mut ctx, &m).unwrap();

    // check result.
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].mtype, MessageType::Joined);
    assert_eq!(result[0].mid, 1);
    assert_eq!(
        result[0].get_extra("version"),
        Some(&ritsu_message::PROTOCOL_VERSION.to_string())
    );
    assert_eq!(result[0].cid, 1);
    assert_eq!(ctx.state, ManagerState::Starting);
    assert_eq!(ctx.state_changed, false);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::Sync);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::Sync);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::None);
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 9);
    assert_eq!(ctx.clients.get(&1).unwrap().last_mid, 1);
    assert_eq!(ctx.clients.get(&2).unwrap().last_mid, 9);
    assert_eq!(ctx.num_active_clients, 2);

    // send event (retransmit while Sync updates last_mid).
    let m = Message::new(
        MessageType::Join,
        2,
        0,
        Some(vec![(
            "version".to_string(),
            ritsu_message::PROTOCOL_VERSION.to_string(),
        )]),
    )
    .unwrap();
    let result = proc.on_client_join(&mut ctx, &m).unwrap();
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].mtype, MessageType::Joined);
    assert_eq!(result[0].mid, 2);
    assert_eq!(result[0].cid, 0);
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 2);

    // send event (CID 2 joins).
    let m = Message::new(
        MessageType::Join,
        3,
        2,
        Some(vec![(
            "version".to_string(),
            ritsu_message::PROTOCOL_VERSION.to_string(),
        )]),
    )
    .unwrap();
    let result = proc.on_client_join(&mut ctx, &m).unwrap();

    // check result.
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].mtype, MessageType::Joined);
    assert_eq!(result[0].mid, 3);
    assert_eq!(
        result[0].get_extra("version"),
        Some(&ritsu_message::PROTOCOL_VERSION.to_string())
    );
    assert_eq!(result[0].cid, 2);
    assert_eq!(ctx.state, ManagerState::Starting);
    assert_eq!(ctx.state_changed, false);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::Sync);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::Sync);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::Sync);
    assert_eq!(ctx.clients.get(&2).unwrap().last_mid, 3);
    assert_eq!(ctx.num_active_clients, 3);

    // Duplicate JOIN while Active is dropped without modifying last_mid.
    ctx.clients.get_mut(&1).unwrap().state = ClientState::Active;
    let m = Message::new(
        MessageType::Join,
        8,
        1,
        Some(vec![(
            "version".to_string(),
            ritsu_message::PROTOCOL_VERSION.to_string(),
        )]),
    )
    .unwrap();
    let result = proc.on_client_join(&mut ctx, &m).unwrap();
    assert!(result.is_empty());
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::Active);
    assert_eq!(ctx.clients.get(&1).unwrap().last_mid, 1);
}

#[test]
fn test_on_client_join_incompatible_version() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context();
    let proc = ManagerProcStarting;

    // setup condition.
    ctx.clients.get_mut(&0).unwrap().state = ClientState::None;
    ctx.num_active_clients = 0;

    // send event.
    let m = Message::new(
        MessageType::Join,
        4,
        0,
        Some(vec![("version".to_string(), "999".to_string())]),
    )
    .unwrap();
    let result = proc.on_client_join(&mut ctx, &m).unwrap();

    // check result.
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].mtype, MessageType::Error);
    assert_eq!(result[0].mid, 4);
    assert_eq!(
        result[0].get_extra("reason"),
        Some(&"IncompatibleVersion".to_string())
    );
    assert_eq!(result[0].cid, 0);
    assert_eq!(ctx.state, ManagerState::Starting);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::None);
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 9);
    assert_eq!(ctx.num_active_clients, 0);
}

#[test]
fn test_on_client_join_missing_version() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context();
    let proc = ManagerProcStarting;

    // setup condition.
    ctx.clients.get_mut(&0).unwrap().state = ClientState::None;
    ctx.num_active_clients = 0;

    // send event.
    let m = Message::new(MessageType::Join, 5, 0, None).unwrap();
    let result = proc.on_client_join(&mut ctx, &m).unwrap();

    // check result.
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].mtype, MessageType::Error);
    assert_eq!(result[0].mid, 5);
    assert_eq!(
        result[0].get_extra("reason"),
        Some(&"IncompatibleVersion".to_string())
    );
    assert_eq!(result[0].cid, 0);
    assert_eq!(ctx.state, ManagerState::Starting);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::None);
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 9);
    assert_eq!(ctx.num_active_clients, 0);
}

#[test]
fn test_on_client_ready() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context();
    let proc = ManagerProcStarting;

    // setup condition.
    ctx.clients.get_mut(&0).unwrap().state = ClientState::Sync;
    ctx.clients.get_mut(&1).unwrap().state = ClientState::Active;
    ctx.clients.get_mut(&2).unwrap().state = ClientState::None;
    ctx.num_active_clients = 2;

    // READY while None is dropped without modifying last_mid.
    let m = Message::new(MessageType::Ready, 4, 2, None).unwrap();
    let result = proc.on_client_ready(&mut ctx, &m).unwrap();
    assert!(result.is_empty());
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::None);
    assert_eq!(ctx.clients.get(&2).unwrap().last_mid, 9);

    // READY retransmit while Active updates last_mid.
    let m = Message::new(MessageType::Ready, 6, 1, None).unwrap();
    let result = proc.on_client_ready(&mut ctx, &m).unwrap();
    assert!(result.is_empty());
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::Active);
    assert_eq!(ctx.clients.get(&1).unwrap().last_mid, 6);

    // send event (CID 0 Sync -> Active).
    ctx.clients.get_mut(&2).unwrap().state = ClientState::Sync;
    ctx.num_active_clients = 3;
    let m = Message::new(MessageType::Ready, 7, 0, None).unwrap();
    let result = proc.on_client_ready(&mut ctx, &m).unwrap();

    // check result.
    assert_eq!(result.len(), 0);
    assert_eq!(ctx.state, ManagerState::Starting);
    assert_eq!(ctx.state_changed, false);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::Active);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::Active);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::Sync);
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 7);
    assert_eq!(ctx.clients.get(&1).unwrap().last_mid, 6);
    assert_eq!(ctx.clients.get(&2).unwrap().last_mid, 9);
    assert_eq!(ctx.num_active_clients, 3);

    // send event (CID 2 Sync -> Active, triggers Running).
    let m = Message::new(MessageType::Ready, 8, 2, None).unwrap();
    let result = proc.on_client_ready(&mut ctx, &m).unwrap();

    // check result.
    assert_eq!(result.len(), 0);
    assert_eq!(ctx.state, ManagerState::Running);
    assert_eq!(ctx.state_changed, true);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::Active);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::Active);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::Active);
    assert_eq!(ctx.clients.get(&2).unwrap().last_mid, 8);
    assert_eq!(ctx.num_active_clients, 3);
}

#[test]
fn test_on_client_done() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context();
    let proc = ManagerProcStarting;

    // setup condition.
    ctx.clients.get_mut(&0).unwrap().state = ClientState::Sync;
    ctx.clients.get_mut(&1).unwrap().state = ClientState::Active;
    ctx.clients.get_mut(&2).unwrap().state = ClientState::Sync;
    ctx.num_active_clients = 3;

    // send event.
    let m = Message::new(MessageType::Done, 1, 0, None).unwrap();
    let result = proc.on_client_done(&mut ctx, &m).unwrap();

    // check result.
    assert_eq!(result.len(), 0);
    assert_eq!(ctx.state, ManagerState::Starting);
    assert_eq!(ctx.state_changed, false);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::Sync);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::Active);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::Sync);
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 9);
    assert_eq!(ctx.num_active_clients, 3);

    // send event.
    let m = Message::new(MessageType::Done, 2, 2, None).unwrap();
    let result = proc.on_client_done(&mut ctx, &m).unwrap();

    // check result.
    assert_eq!(result.len(), 0);
    assert_eq!(ctx.state, ManagerState::Starting);
    assert_eq!(ctx.state_changed, false);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::Sync);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::Active);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::Sync);
    assert_eq!(ctx.clients.get(&2).unwrap().last_mid, 9);
    assert_eq!(ctx.num_active_clients, 3);
}

#[test]
fn test_on_client_exit() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context();
    let proc = ManagerProcStarting;

    // setup condition.
    ctx.clients.get_mut(&0).unwrap().state = ClientState::Sync;
    ctx.clients.get_mut(&1).unwrap().state = ClientState::Sync;
    ctx.clients.get_mut(&2).unwrap().state = ClientState::None;
    ctx.num_active_clients = 2;
    let m = Message::new(MessageType::Ready, 4, 1, None).unwrap();
    let _ = proc.on_client_ready(&mut ctx, &m).unwrap();

    // Retransmitted EXIT on fixture None client (CID 2, last_mid=9) updates last_mid and echoes Ok.
    let m_retx = Message::new(MessageType::Exit, 2, 2, None).unwrap();
    let result_retx = proc.on_client_exit(&mut ctx, &m_retx).unwrap();
    assert_eq!(result_retx.len(), 1);
    assert_eq!(result_retx[0].mtype, MessageType::Ok);
    assert_eq!(result_retx[0].mid, 2);
    assert_eq!(result_retx[0].cid, 2);
    assert_eq!(ctx.state, ManagerState::Starting);
    assert_eq!(ctx.state_changed, false);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::None);
    assert_eq!(ctx.clients.get(&2).unwrap().last_mid, 2);
    assert_eq!(ctx.num_active_clients, 2);

    // send event (CID 0 exits while CID 1 is Ready and CID 2 is Sync).
    ctx.clients.get_mut(&2).unwrap().state = ClientState::Sync;
    ctx.num_active_clients = 3;
    let m = Message::new(MessageType::Exit, 5, 0, None).unwrap();
    let result = proc.on_client_exit(&mut ctx, &m).unwrap();

    // check result.
    assert_eq!(result.len(), 2);
    assert_eq!(result[0].mtype, MessageType::Ok);
    assert_eq!(result[0].mid, 5);
    assert_eq!(result[0].cid, 0);
    assert_eq!(result[1].mtype, MessageType::Error);
    assert_eq!(result[1].mid, 4);
    assert_eq!(
        result[1].get_extra("reason"),
        Some(&"ClientExit".to_string())
    );
    assert_eq!(result[1].get_extra("cid"), Some(&"000".to_string()));
    assert_eq!(result[1].cid, 1);
    assert_eq!(ctx.state, ManagerState::Exiting);
    assert_eq!(ctx.state_changed, true);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::None);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::Exiting);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::Sync);
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 5);
    assert_eq!(ctx.clients.get(&1).unwrap().last_mid, 4);
    assert_eq!(ctx.clients.get(&2).unwrap().last_mid, 2);
    assert_eq!(ctx.num_active_clients, 2);
}

#[test]
fn test_on_shutdown_no_client() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context();
    let proc = ManagerProcStarting;

    // setup condition.
    ctx.clients.get_mut(&0).unwrap().state = ClientState::None;
    ctx.clients.get_mut(&1).unwrap().state = ClientState::None;
    ctx.clients.get_mut(&2).unwrap().state = ClientState::None;
    ctx.num_active_clients = 0;

    // send event.
    let result = proc.on_shutdown(&mut ctx).unwrap();

    // check result.
    assert_eq!(result.len(), 0);
    assert_eq!(ctx.state, ManagerState::Exited);
    assert_eq!(ctx.state_changed, true);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::None);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::None);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::None);
    assert_eq!(ctx.num_active_clients, 0);
}

#[test]
fn test_on_shutdown() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context();
    let proc = ManagerProcStarting;

    // setup condition.
    ctx.clients.get_mut(&0).unwrap().state = ClientState::Sync;
    ctx.clients.get_mut(&1).unwrap().state = ClientState::Sync;
    ctx.clients.get_mut(&2).unwrap().state = ClientState::Sync;
    ctx.num_active_clients = 3;
    let m = Message::new(MessageType::Ready, 3, 1, None).unwrap();
    let _ = proc.on_client_ready(&mut ctx, &m).unwrap();

    // send event.
    let result = proc.on_shutdown(&mut ctx).unwrap();

    // check result.
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].mtype, MessageType::Error);
    assert_eq!(result[0].mid, 3);
    assert_eq!(result[0].get_extra("reason"), Some(&"Shutdown".to_string()));
    assert_eq!(result[0].cid, 1);
    assert_eq!(ctx.state, ManagerState::Exiting);
    assert_eq!(ctx.state_changed, true);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::Sync);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::Exiting);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::Sync);
    assert_eq!(ctx.clients.get(&1).unwrap().last_mid, 3);
    assert_eq!(ctx.num_active_clients, 3);
}
