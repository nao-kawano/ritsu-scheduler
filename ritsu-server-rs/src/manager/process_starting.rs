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

use ritsu_message::{Message, MessageType, PROTOCOL_VERSION};

use super::EventResult;
use super::ManagerState;
use super::context::{ClientState, ManagerContext};
use super::process::ManagerProc;

#[cfg(test)]
#[path = "process_starting_test.rs"]
mod process_starting_test;

/* -------------------------------------------------------------------------- */

pub struct ManagerProcStarting;
impl ManagerProc for ManagerProcStarting {
    fn enter_state(&self, context: &mut ManagerContext) {
        trace!("enter_state");
        context.sched.reset_state();
    }

    fn on_cycle_start(&self, context: &mut ManagerContext, _global_cycle: u64) -> EventResult {
        if context.startup_timeout_ms == 0 {
            trace!("on_cycle_start (nop)");
            return Ok(vec![]);
        }
        let elapsed = context.stats.created_at.elapsed();
        let timeout = std::time::Duration::from_millis(context.startup_timeout_ms as u64);
        if elapsed < timeout {
            trace!("on_cycle_start (nop)");
            return Ok(vec![]);
        }

        // Collect unready clients in deterministic CID order for diagnostics.
        let unready_clients: Vec<String> = context
            .sorted_cids
            .iter()
            .filter_map(|&cid| {
                let client = context.clients.get(&cid)?;
                (client.state != ClientState::Active)
                    .then(|| format!("CID:{:03}({:?})", cid, client.state))
            })
            .collect();
        warn!(
            "Startup timeout exceeded ({}ms >= {}ms), unready clients: [{}]",
            elapsed.as_millis(),
            context.startup_timeout_ms,
            unready_clients.join(", ")
        );
        warn!(
            "<STAT> CYC:{:012} ABORT (Reason: StartupTimeout)",
            context.running_cycle
        );
        let mut responses: Vec<Message> = Vec::new();
        context.exit_reason = Some(vec![("reason".to_string(), "StartupTimeout".to_string())]);
        self.going_to_exit(context, &mut responses);
        Ok(responses)
    }

    fn on_client_join(&self, context: &mut ManagerContext, message: &Message) -> EventResult {
        trace!("on_client_join CID:{:03} MID:{}", message.cid, message.mid);
        let mut responses: Vec<Message> = Vec::new();

        // check protocol version
        if let Some(version) = message.get_extra("version") {
            if version != PROTOCOL_VERSION {
                warn!(
                    "CYC:{:012} CID:{:03} MID:{} Incompatible version: {}",
                    context.running_cycle, message.cid, message.mid, version
                );
                responses.push(
                    Message::new(
                        MessageType::Error,
                        message.mid,
                        message.cid,
                        Some(vec![(
                            "reason".to_string(),
                            "IncompatibleVersion".to_string(),
                        )]),
                    )
                    .unwrap(),
                );
                return Ok(responses);
            }
        } else {
            warn!(
                "CYC:{:012} CID:{:03} MID:{} Missing version extra",
                context.running_cycle, message.cid, message.mid
            );
            responses.push(
                Message::new(
                    MessageType::Error,
                    message.mid,
                    message.cid,
                    Some(vec![(
                        "reason".to_string(),
                        "IncompatibleVersion".to_string(),
                    )]),
                )
                .unwrap(),
            );
            return Ok(responses);
        }

        // update client state.
        if let Some(client) = context.clients.get_mut(&message.cid) {
            match client.state {
                ClientState::None => {
                    client.last_mid = message.mid;
                    debug!(
                        "<STAT> CYC:{:012} CID:{:03} MID:{} JOIN",
                        context.running_cycle, message.cid, client.last_mid
                    );
                    client.set_client_state(ClientState::Sync, context.running_cycle);
                    context.num_active_clients += 1;
                    responses.push(
                        Message::new(
                            MessageType::Joined,
                            client.last_mid,
                            message.cid,
                            Some(vec![("version".to_string(), PROTOCOL_VERSION.to_string())]),
                        )
                        .unwrap(),
                    );
                }
                ClientState::Sync => {
                    // maybe retransmission, send JOINED.
                    client.last_mid = message.mid;
                    warn!(
                        "<STAT> CYC:{:012} CID:{:03} MID:{} JOIN (Retransmit)",
                        context.running_cycle, message.cid, client.last_mid
                    );
                    responses.push(
                        Message::new(
                            MessageType::Joined,
                            client.last_mid,
                            message.cid,
                            Some(vec![("version".to_string(), PROTOCOL_VERSION.to_string())]),
                        )
                        .unwrap(),
                    );
                }
                _ => {
                    warn!(
                        "CYC:{:012} CID:{:03} MID:{} is already joined, dropped.",
                        context.running_cycle, message.cid, message.mid
                    );
                }
            }
        }
        Ok(responses)
    }

    fn on_client_ready(&self, context: &mut ManagerContext, message: &Message) -> EventResult {
        trace!("on_client_ready CID:{:03} MID:{}", message.cid, message.mid);
        // update client state.
        if let Some(client) = context.clients.get_mut(&message.cid) {
            match client.state {
                ClientState::Sync => {
                    client.set_client_state(ClientState::Active, context.running_cycle);
                    // holding response for waiting others and trigger.
                    // update graph.
                    let r = context.sched.on_ready(message.cid);
                    match r {
                        Ok(changes) => {
                            client.last_mid = message.mid;
                            for change in changes {
                                debug!(
                                    "<STAT> CYC:{:012} CID:{:03} MID:{} {:?} -> {:?}",
                                    context.running_cycle,
                                    change.cid,
                                    client.last_mid,
                                    change.before,
                                    change.after
                                );
                            }
                        }
                        Err(e) => return Err(e),
                    }
                }
                ClientState::Active => {
                    // maybe retransmission, keep waiting others.
                    client.last_mid = message.mid;
                    debug!(
                        "<STAT> CYC:{:012} CID:{:03} MID:{} READY (Retransmit)",
                        context.running_cycle, message.cid, client.last_mid
                    );
                }
                _ => {
                    warn!(
                        "CYC:{:012} CID:{:03} MID:{} is not in Sync, dropped.",
                        context.running_cycle, message.cid, message.mid
                    );
                }
            }
        }
        // check if all clients are ready.
        if context.num_active_clients == context.clients.len() {
            let num_ready: u16 = context
                .clients
                .values()
                .fold(0, |sum, x| sum + ((x.state == ClientState::Active) as u16));
            if num_ready == context.clients.len() as u16 {
                debug!("all client is ready, go to running");
                context.set_state(ManagerState::Running);
            }
        }
        Ok(vec![])
    }

    fn on_client_done(&self, context: &mut ManagerContext, message: &Message) -> EventResult {
        trace!("on_client_done CID:{:03} MID:{}", message.cid, message.mid);
        warn!(
            "CYC:{:012} CID:{:03} MID:{} is in Starting, dropped DONE.",
            context.running_cycle, message.cid, message.mid
        );
        Ok(vec![])
    }

    fn on_client_exit(&self, context: &mut ManagerContext, message: &Message) -> EventResult {
        trace!("on_client_exit CID:{:03} MID:{}", message.cid, message.mid);
        return self.handle_client_exit(context, message);
    }

    fn on_shutdown(&self, context: &mut ManagerContext) -> EventResult {
        trace!("on_shutdown");
        return self.handle_shutdown(context);
    }
}
