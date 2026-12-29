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
use super::context::ManagerContext;
use super::process::ManagerProc;

#[cfg(test)]
#[path = "process_exited_test.rs"]
mod process_exited_test;

/* -------------------------------------------------------------------------- */

pub struct ManagerProcExited;
impl ManagerProc for ManagerProcExited {
    fn enter_state(&self, context: &mut ManagerContext) {
        trace!("enter_state");
        context.dump_stats();
    }

    fn on_cycle_start(&self, _context: &mut ManagerContext, _global_cycle: u64) -> EventResult {
        return Err("already exited, drop cycle_start".to_string());
    }

    fn on_client_join(&self, context: &mut ManagerContext, message: &Message) -> EventResult {
        trace!("on_client_join CID:{:03} MID:{}", message.cid, message.mid);
        warn!(
            "CYC:{:012} CID:{:03} MID:{} is already exited, dropped JOIN.",
            context.running_cycle, message.cid, message.mid
        );
        Ok(vec![])
    }

    fn on_client_ready(&self, context: &mut ManagerContext, message: &Message) -> EventResult {
        trace!("on_client_ready CID:{:03} MID:{}", message.cid, message.mid);
        warn!(
            "CYC:{:012} CID:{:03} MID:{} is already exited, dropped READY.",
            context.running_cycle, message.cid, message.mid
        );
        Ok(vec![])
    }

    fn on_client_done(&self, context: &mut ManagerContext, message: &Message) -> EventResult {
        trace!("on_client_done CID:{:03} MID:{}", message.cid, message.mid);
        warn!(
            "CYC:{:012} CID:{:03} MID:{} is already exited, dropped DONE.",
            context.running_cycle, message.cid, message.mid
        );
        Ok(vec![])
    }

    fn on_client_exit(&self, context: &mut ManagerContext, message: &Message) -> EventResult {
        let mut responses: Vec<Message> = Vec::new();
        if let Some(client) = context.clients.get_mut(&message.cid) {
            client.last_mid = message.mid;
            warn!(
                "<STAT> CYC:{:012} CID:{:03} MID:{} None -> None (Retransmit)",
                context.running_cycle, message.cid, client.last_mid
            );
            responses
                .push(Message::new(MessageType::Ok, client.last_mid, message.cid, None).unwrap());
        }
        Ok(responses)
    }

    fn on_shutdown(&self, _context: &mut ManagerContext) -> EventResult {
        return Err("already exited, drop shutdown".to_string());
    }
}
