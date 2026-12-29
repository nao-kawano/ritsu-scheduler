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
use ritsu_message::{Message, MessageType};

use crate::manager::ManagerState;
use crate::manager::context::{ClientState, ManagerContext};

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
    let client_configs = vec![
        ClientConfig::new(0, 1).unwrap(),
        ClientConfig::builder(1, 2).offset(1).build().unwrap(),
        ClientConfig::builder(2, 1)
            .depends(vec![0])
            .build()
            .unwrap(),
    ];
    let server_config = ServerConfig::default();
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
    ctx.state = ManagerState::Exited;
    return ctx;
}

fn check_context_changed(ctx: &ManagerContext) -> bool {
    let mut ret = false;
    ret |= ctx.state != ManagerState::Exited;
    ret |= ctx.state_changed != false;
    ret |= ctx.clients.get(&0).unwrap().state != ClientState::None;
    ret |= ctx.clients.get(&1).unwrap().state != ClientState::None;
    ret |= ctx.clients.get(&2).unwrap().state != ClientState::None;
    ret |= ctx.num_active_clients != 0;
    return ret;
}

// -----
// API tests (ManagerProc order).

#[test]
fn test_enter_state() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context();
    let proc = ManagerProcExited;

    // setup condition.
    // do nothing.

    // send event.
    proc.enter_state(&mut ctx);

    // check result.
    assert_eq!(ctx.state, ManagerState::Exited);
    assert_eq!(ctx.state_changed, false);
    assert_eq!(ctx.clients.get(&0).unwrap().state, ClientState::None);
    assert_eq!(ctx.clients.get(&1).unwrap().state, ClientState::None);
    assert_eq!(ctx.clients.get(&2).unwrap().state, ClientState::None);
    assert_eq!(ctx.num_active_clients, 0);
}

#[test]
fn test_on_cycle_start() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context();
    let proc = ManagerProcExited;

    // setup condition.
    // do nothing.

    // send event and check no-effect.
    let result = proc.on_cycle_start(&mut ctx, 100);
    assert_eq!(result.is_err(), true);
    assert_eq!(check_context_changed(&ctx), false);
}

#[test]
fn test_on_client_join() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context();
    let proc = ManagerProcExited;

    // setup condition.
    // do nothing.

    // send event and check no-effect.
    let m = Message::new(MessageType::Join, 1, 0, None).unwrap();
    let result = proc.on_client_join(&mut ctx, &m).unwrap();
    assert!(result.is_empty());
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 255);
    assert_eq!(check_context_changed(&ctx), false);
}

#[test]
fn test_on_client_ready() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context();
    let proc = ManagerProcExited;

    // setup condition.
    // do nothing.

    // send event and check no-effect.
    let m = Message::new(MessageType::Ready, 2, 0, None).unwrap();
    let result = proc.on_client_ready(&mut ctx, &m).unwrap();
    assert!(result.is_empty());
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 255);
    assert_eq!(check_context_changed(&ctx), false);
}

#[test]
fn test_on_client_done() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context();
    let proc = ManagerProcExited;

    // setup condition.
    // do nothing.

    // send event and check no-effect.
    let m = Message::new(MessageType::Done, 3, 0, None).unwrap();
    let result = proc.on_client_done(&mut ctx, &m).unwrap();
    assert!(result.is_empty());
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 255);
    assert_eq!(check_context_changed(&ctx), false);
}

#[test]
fn test_on_client_exit() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context();
    let proc = ManagerProcExited;

    // setup condition.
    // do nothing.

    // send event and check OK retransmit response without side effects.
    let m = Message::new(MessageType::Exit, 7, 0, None).unwrap();
    let result = proc.on_client_exit(&mut ctx, &m).unwrap();
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].mtype, MessageType::Ok);
    assert_eq!(result[0].mid, 7);
    assert_eq!(result[0].cid, 0);
    assert!(result[0].extras.is_empty());
    assert_eq!(ctx.clients.get(&0).unwrap().last_mid, 7);
    assert_eq!(ctx.clients.get(&1).unwrap().last_mid, 255);
    assert_eq!(ctx.clients.get(&2).unwrap().last_mid, 255);
    assert_eq!(check_context_changed(&ctx), false);
}

#[test]
fn test_on_shutdown() {
    init_test_logger();
    // create objects.
    let mut ctx = create_context();
    let proc = ManagerProcExited;

    // setup condition.
    // do nothing.

    // send event and check no-effect.
    let result = proc.on_shutdown(&mut ctx);
    assert_eq!(result.is_err(), true);
    assert_eq!(check_context_changed(&ctx), false);
}
