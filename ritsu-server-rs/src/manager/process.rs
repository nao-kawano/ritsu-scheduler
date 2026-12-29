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
//!
//! Manager state.
//!

#[allow(unused_imports)]
use log::{debug, error, info, trace, warn};

use ritsu_message::{Message, MessageType};

use super::EventResult;
use super::ManagerState;
use super::context::{ClientState, ManagerContext};

pub trait ManagerProc {
    fn enter_state(&self, context: &mut ManagerContext);
    // from cycle.
    fn on_cycle_start(&self, context: &mut ManagerContext, global_cycle: u64) -> EventResult;
    // from client.
    fn on_client_join(&self, context: &mut ManagerContext, message: &Message) -> EventResult;
    fn on_client_ready(&self, context: &mut ManagerContext, message: &Message) -> EventResult;
    fn on_client_done(&self, context: &mut ManagerContext, message: &Message) -> EventResult;
    fn on_client_exit(&self, context: &mut ManagerContext, message: &Message) -> EventResult;
    // from main.
    fn on_shutdown(&self, context: &mut ManagerContext) -> EventResult;

    // common process.

    fn handle_client_exit(&self, context: &mut ManagerContext, message: &Message) -> EventResult {
        // check manager state.
        match context.state {
            ManagerState::Starting => { /* ok */ }
            ManagerState::Running => { /* ok */ }
            _ => return Ok(vec![]),
        }
        // check client state.
        let Some(client) = context.clients.get_mut(&message.cid) else {
            return Err(format!("client {:03} does not exist", message.cid));
        };

        // send ok to trigger client.
        client.last_mid = message.mid;
        if client.state == ClientState::None {
            warn!(
                "<STAT> CYC:{:012} CID:{:03} MID:{} EXIT (Retransmit)",
                context.running_cycle, message.cid, client.last_mid
            );
            return Ok(vec![
                Message::new(MessageType::Ok, client.last_mid, message.cid, None).unwrap(),
            ]);
        }
        debug!(
            "<STAT> CYC:{:012} CID:{:03} MID:{} EXIT",
            context.running_cycle, message.cid, client.last_mid
        );
        let mut responses: Vec<Message> = Vec::new();
        client.set_client_state(ClientState::None, context.running_cycle);
        context.num_active_clients -= 1;
        context.exit_reason = Some(vec![
            ("reason".to_string(), "ClientExit".to_string()),
            ("cid".to_string(), format!("{:03}", message.cid)),
        ]);
        responses.push(Message::new(MessageType::Ok, client.last_mid, message.cid, None).unwrap());
        // send exit to ready clients.
        self.going_to_exit(context, &mut responses);
        //
        Ok(responses)
    }

    fn handle_shutdown(&self, context: &mut ManagerContext) -> EventResult {
        // check manager state.
        match context.state {
            ManagerState::Starting => { /* ok */ }
            ManagerState::Running => { /* ok */ }
            _ => return Ok(vec![]),
        }
        // Emit unified ABORT log and notify ready clients before transitioning.
        info!(
            "<STAT> CYC:{:012} ABORT (Reason: Shutdown)",
            context.running_cycle
        );
        let mut responses: Vec<Message> = Vec::new();
        context.exit_reason = Some(vec![("reason".to_string(), "Shutdown".to_string())]);
        self.going_to_exit(context, &mut responses);
        //
        Ok(responses)
    }

    fn going_to_exit(&self, context: &mut ManagerContext, responses: &mut Vec<Message>) {
        if context.num_active_clients == 0 {
            debug!(
                "CYC:{:012} no clients connected, go to Exited",
                context.running_cycle
            );
            context.set_state(ManagerState::Exited);
        } else {
            debug!(
                "CYC:{:012} {} clients connected, go to Exiting",
                context.running_cycle, context.num_active_clients
            );
            let ready_clients: Vec<u16> = context.sched.get_ready_processes();
            for ready_client in ready_clients {
                if let Some(client) = context.clients.get_mut(&ready_client) {
                    // exclude already exited clients.
                    if client.state != ClientState::None {
                        responses.push(
                            Message::new(
                                MessageType::Error,
                                client.last_mid,
                                client.config.client_id,
                                context.exit_reason.clone(),
                            )
                            .unwrap(),
                        );
                        client.set_client_state(ClientState::Exiting, context.running_cycle);
                    }
                }
            }
            context.set_state(ManagerState::Exiting);
        }
    }
}
