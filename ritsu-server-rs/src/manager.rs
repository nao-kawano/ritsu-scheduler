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
//! Handles event and control clients.
//!

#[allow(unused_imports)]
use log::{debug, error, info, trace, warn};

use ritsu_config::{ClientConfig, ClientRule, ServerConfig};
use ritsu_message::{Message, MessageType};

mod context;
mod process;
mod process_exited;
mod process_exiting;
mod process_running;
mod process_starting;

use crate::event::Event;
use context::ManagerContext;
use process::ManagerProc;
use process_exited::ManagerProcExited;
use process_exiting::ManagerProcExiting;
use process_running::ManagerProcRunning;
use process_starting::ManagerProcStarting;

use std::collections::HashMap;
use std::hash::Hash;

/* -------------------------------------------------------------------------- */

pub type EventResult = Result<Vec<Message>, String>;

#[derive(Eq, PartialEq, Hash, Copy, Clone, Debug)]
pub enum ManagerState {
    Starting, // waiting for all client is Ready
    Running,  // running
    Exiting,  // waiting for all client is Exit
    Exited,   // inactive
}

/* -------------------------------------------------------------------------- */

pub struct EventManager {
    context: ManagerContext,
    procs: HashMap<ManagerState, Box<dyn ManagerProc>>,
}

impl EventManager {
    pub fn new(
        server_config: &ServerConfig,
        client_configs: &[ClientConfig],
        rules: &HashMap<u16, ClientRule>,
    ) -> Self {
        // create context.
        let mut context: ManagerContext = ManagerContext::new(server_config, client_configs, rules);
        // create procs.
        let mut procs: HashMap<ManagerState, Box<dyn ManagerProc>> = HashMap::new();
        procs.insert(ManagerState::Starting, Box::new(ManagerProcStarting));
        procs.insert(ManagerState::Running, Box::new(ManagerProcRunning));
        procs.insert(ManagerState::Exiting, Box::new(ManagerProcExiting));
        procs.insert(ManagerState::Exited, Box::new(ManagerProcExited));
        // enter initial state.
        if let Some(initial_state) = procs.get(&context.state) {
            initial_state.enter_state(&mut context);
        }
        // return object.
        EventManager { context, procs }
    }

    pub fn get_state(&self) -> ManagerState {
        return self.context.state;
    }

    pub fn process(&mut self, event: Event) -> EventResult {
        trace!("process {:?}", event);
        // get current processor.
        let Some(proc) = self.procs.get(&self.context.state) else {
            return Err(format!("state not found for {:?}", &self.context.state));
        };
        // process event.
        let result = match event {
            Event::Abort => proc.on_shutdown(&mut self.context),
            Event::CycleStart(cycle) => proc.on_cycle_start(&mut self.context, cycle),
            Event::ClientMsg(msg, _timestamp) => {
                if self.context.clients.contains_key(&msg.cid) {
                    match msg.mtype {
                        MessageType::Join => proc.on_client_join(&mut self.context, &msg),
                        MessageType::Ready => proc.on_client_ready(&mut self.context, &msg),
                        MessageType::Done => proc.on_client_done(&mut self.context, &msg),
                        MessageType::Exit => proc.on_client_exit(&mut self.context, &msg),
                        _ => Err(format!(
                            "not a client message type={:?}, CID:{:03}",
                            msg.mtype, msg.cid
                        )),
                    }
                } else {
                    Err(format!(
                        "unknown client message type={:?}, CID:{:03}",
                        msg.mtype, msg.cid
                    ))
                }
            }
        };
        // state change.
        if let Err(e) = self.change_state() {
            return Err(e);
        };
        //
        return result;
    }

    // -----
    // private methods.

    fn change_state(&mut self) -> Result<(), String> {
        if self.context.state_changed {
            self.context.state_changed = false;
            if let Some(next_proc) = self.procs.get(&self.context.state) {
                next_proc.enter_state(&mut self.context);
            } else {
                return Err(format!("state not found for {:?}", &self.context.state));
            }
        }
        return Ok(());
    }
}

/* -------------------------------------------------------------------------- */

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manager::context::ClientState;
    use ritsu_config::SchedulerConfig;
    use ritsu_message::PROTOCOL_VERSION;
    use std::time::Instant;

    fn init_test_logger() {
        let _ = flexi_logger::Logger::try_with_str("trace")
            .unwrap()
            .log_to_stderr()
            .write_mode(flexi_logger::WriteMode::SupportCapture)
            .start();
    }

    fn create_event_manager(client_configs: Vec<ClientConfig>) -> EventManager {
        let server_config = ServerConfig::default();
        let scheduler_config = SchedulerConfig {
            server_config,
            client_configs,
        };
        let rules = scheduler_config.get_client_rules();
        EventManager::new(
            &scheduler_config.server_config,
            &scheduler_config.client_configs,
            &rules,
        )
    }

    fn join_message(cid: u16, mid: u8, version: Option<&str>) -> Message {
        let extras = version.map(|v| vec![("version".to_string(), v.to_string())]);
        Message::new(MessageType::Join, mid, cid, extras).unwrap()
    }

    fn client_event(mtype: MessageType, cid: u16, mid: u8) -> Event {
        Event::ClientMsg(Message::new(mtype, mid, cid, None).unwrap(), Instant::now())
    }

    #[test]
    fn test_last_mid_protection_in_starting() {
        init_test_logger();
        let mut manager = create_event_manager(vec![
            ClientConfig::new(0, 1).unwrap(),
            ClientConfig::new(1, 1).unwrap(),
        ]);

        // Rejected JOIN (incompatible / missing version) must not overwrite last_mid.
        let r_bad_ver = manager
            .process(Event::ClientMsg(
                join_message(0, 0, Some("999")),
                Instant::now(),
            ))
            .unwrap();
        assert_eq!(r_bad_ver.len(), 1);
        assert_eq!(r_bad_ver[0].mtype, MessageType::Error);
        assert_eq!(r_bad_ver[0].mid, 0);
        assert_eq!(manager.context.clients.get(&0).unwrap().last_mid, 255);

        let r_no_ver = manager
            .process(Event::ClientMsg(join_message(0, 1, None), Instant::now()))
            .unwrap();
        assert_eq!(r_no_ver.len(), 1);
        assert_eq!(r_no_ver[0].mtype, MessageType::Error);
        assert_eq!(r_no_ver[0].mid, 1);
        assert_eq!(manager.context.clients.get(&0).unwrap().last_mid, 255);

        // Accepted JOIN and same-MID JOIN retransmit preserve/update last_mid.
        let r_join = manager
            .process(Event::ClientMsg(
                join_message(0, 2, Some(PROTOCOL_VERSION)),
                Instant::now(),
            ))
            .unwrap();
        assert_eq!(r_join.len(), 1);
        assert_eq!(r_join[0].mtype, MessageType::Joined);
        assert_eq!(r_join[0].mid, 2);
        assert_eq!(manager.context.clients.get(&0).unwrap().last_mid, 2);

        let r_rejoin = manager
            .process(Event::ClientMsg(
                join_message(0, 2, Some(PROTOCOL_VERSION)),
                Instant::now(),
            ))
            .unwrap();
        assert_eq!(r_rejoin.len(), 1);
        assert_eq!(r_rejoin[0].mtype, MessageType::Joined);
        assert_eq!(r_rejoin[0].mid, 2);
        assert_eq!(manager.context.clients.get(&0).unwrap().last_mid, 2);

        // Dropped out-of-state DONE and non-client message must not overwrite last_mid.
        let r_done = manager
            .process(client_event(MessageType::Done, 0, 7))
            .unwrap();
        assert!(r_done.is_empty());
        assert_eq!(manager.context.clients.get(&0).unwrap().last_mid, 2);

        let r_non_client = manager.process(client_event(MessageType::Start, 0, 8));
        assert!(r_non_client.is_err());
        assert_eq!(manager.context.clients.get(&0).unwrap().last_mid, 2);

        // Accepted READY and same-MID READY retransmit preserve/update last_mid.
        let r_ready = manager
            .process(client_event(MessageType::Ready, 0, 4))
            .unwrap();
        assert!(r_ready.is_empty());
        assert_eq!(manager.context.clients.get(&0).unwrap().last_mid, 4);

        let r_ready_retx = manager
            .process(client_event(MessageType::Ready, 0, 4))
            .unwrap();
        assert!(r_ready_retx.is_empty());
        assert_eq!(manager.context.clients.get(&0).unwrap().last_mid, 4);

        // Duplicate JOIN while Active is dropped without overwriting last_mid.
        let r_dup_join = manager
            .process(Event::ClientMsg(
                join_message(0, 9, Some(PROTOCOL_VERSION)),
                Instant::now(),
            ))
            .unwrap();
        assert!(r_dup_join.is_empty());
        assert_eq!(manager.context.clients.get(&0).unwrap().last_mid, 4);

        // Verify preserved last_mid is echoed when Abort notifies ready client CID 0.
        let r_abort = manager.process(Event::Abort).unwrap();
        assert_eq!(r_abort.len(), 1);
        assert_eq!(r_abort[0].cid, 0);
        assert_eq!(r_abort[0].mtype, MessageType::Error);
        assert_eq!(r_abort[0].mid, 4);
        assert_eq!(manager.context.clients.get(&0).unwrap().last_mid, 4);
    }

    #[test]
    fn test_last_mid_protection_in_running() {
        init_test_logger();
        let mut manager = create_event_manager(vec![
            ClientConfig::new(0, 1).unwrap(),
            ClientConfig::builder(1, 1)
                .depends(vec![0])
                .build()
                .unwrap(),
        ]);

        // Bring both clients to Running with distinct accepted READY mids.
        let _ = manager
            .process(Event::ClientMsg(
                join_message(0, 0, Some(PROTOCOL_VERSION)),
                Instant::now(),
            ))
            .unwrap();
        let _ = manager
            .process(Event::ClientMsg(
                join_message(1, 1, Some(PROTOCOL_VERSION)),
                Instant::now(),
            ))
            .unwrap();
        let _ = manager
            .process(client_event(MessageType::Ready, 0, 2))
            .unwrap();
        let _ = manager
            .process(client_event(MessageType::Ready, 1, 3))
            .unwrap();
        assert_eq!(manager.get_state(), ManagerState::Running);

        // Dropped JOIN, out-of-state DONE, and non-client message must not overwrite CID 0's last_mid.
        assert!(
            manager
                .process(Event::ClientMsg(
                    join_message(0, 7, Some(PROTOCOL_VERSION)),
                    Instant::now(),
                ))
                .unwrap()
                .is_empty()
        );
        assert!(
            manager
                .process(client_event(MessageType::Done, 0, 8))
                .unwrap()
                .is_empty()
        );
        assert!(
            manager
                .process(client_event(MessageType::Ok, 0, 9))
                .is_err()
        );
        assert_eq!(manager.context.clients.get(&0).unwrap().last_mid, 2);

        // Cycle start must echo preserved mid 2 to CID 0.
        let r_start = manager.process(Event::CycleStart(0)).unwrap();
        assert_eq!(r_start.len(), 1);
        assert_eq!(r_start[0].cid, 0);
        assert_eq!(r_start[0].mtype, MessageType::Start);
        assert_eq!(r_start[0].mid, 2);

        // DONE from CID 0 updates only CID 0's last_mid; dependent CID 1 keeps mid 3.
        let r_done = manager
            .process(client_event(MessageType::Done, 0, 4))
            .unwrap();
        assert_eq!(r_done.len(), 2);
        let rmap: HashMap<u16, &Message> = r_done.iter().map(|m| (m.cid, m)).collect();
        assert_eq!(rmap[&0].mtype, MessageType::Ok);
        assert_eq!(rmap[&0].mid, 4);
        assert_eq!(rmap[&1].mtype, MessageType::Start);
        assert_eq!(rmap[&1].mid, 3);
        assert_eq!(manager.context.clients.get(&0).unwrap().last_mid, 4);
        assert_eq!(manager.context.clients.get(&1).unwrap().last_mid, 3);
    }

    #[test]
    fn test_last_mid_protection_in_exiting() {
        init_test_logger();

        // Scenario 1: Running -> Exiting via Abort.
        // CID 0 is Running (stays Active), while dependent CID 1 is Ready (becomes Exiting immediately).
        let mut manager = create_event_manager(vec![
            ClientConfig::new(0, 1).unwrap(),
            ClientConfig::builder(1, 1)
                .depends(vec![0])
                .build()
                .unwrap(),
        ]);
        let _ = manager
            .process(Event::ClientMsg(
                join_message(0, 0, Some(PROTOCOL_VERSION)),
                Instant::now(),
            ))
            .unwrap();
        let _ = manager
            .process(Event::ClientMsg(
                join_message(1, 1, Some(PROTOCOL_VERSION)),
                Instant::now(),
            ))
            .unwrap();
        let _ = manager
            .process(client_event(MessageType::Ready, 0, 2))
            .unwrap();
        let _ = manager
            .process(client_event(MessageType::Ready, 1, 3))
            .unwrap();
        assert_eq!(manager.get_state(), ManagerState::Running);

        let r_start = manager.process(Event::CycleStart(0)).unwrap();
        assert_eq!(r_start.len(), 1);
        assert_eq!(r_start[0].cid, 0);
        assert_eq!(r_start[0].mtype, MessageType::Start);
        assert_eq!(r_start[0].mid, 2);

        let r_abort = manager.process(Event::Abort).unwrap();
        assert_eq!(r_abort.len(), 1);
        assert_eq!(r_abort[0].cid, 1);
        assert_eq!(r_abort[0].mtype, MessageType::Error);
        assert_eq!(r_abort[0].mid, 3);
        assert_eq!(manager.get_state(), ManagerState::Exiting);
        assert_eq!(
            manager.context.clients.get(&0).unwrap().state,
            ClientState::Active
        );
        assert_eq!(
            manager.context.clients.get(&1).unwrap().state,
            ClientState::Exiting
        );

        // CID 1 (Exiting): duplicate JOIN, out-of-state DONE, and non-client message keep last_mid 3.
        assert!(
            manager
                .process(Event::ClientMsg(
                    join_message(1, 9, Some(PROTOCOL_VERSION)),
                    Instant::now(),
                ))
                .unwrap()
                .is_empty()
        );
        assert!(
            manager
                .process(client_event(MessageType::Done, 1, 8))
                .unwrap()
                .is_empty()
        );
        assert!(
            manager
                .process(client_event(MessageType::Start, 1, 0))
                .is_err()
        );
        assert_eq!(manager.context.clients.get(&1).unwrap().last_mid, 3);

        // CID 1 (Exiting): same-MID READY retransmission (lost ERROR recovery) resends ERROR and preserves last_mid.
        let r_ready_retx = manager
            .process(client_event(MessageType::Ready, 1, 3))
            .unwrap();
        assert_eq!(r_ready_retx.len(), 1);
        assert_eq!(r_ready_retx[0].mtype, MessageType::Error);
        assert_eq!(r_ready_retx[0].mid, 3);
        assert_eq!(
            manager.context.clients.get(&1).unwrap().state,
            ClientState::Exiting
        );
        assert_eq!(manager.context.clients.get(&1).unwrap().last_mid, 3);

        // CID 1 (Exiting -> None): EXIT updates last_mid and echoes Ok.
        let r_exit1 = manager
            .process(client_event(MessageType::Exit, 1, 5))
            .unwrap();
        assert_eq!(r_exit1.len(), 1);
        assert_eq!(r_exit1[0].mtype, MessageType::Ok);
        assert_eq!(r_exit1[0].mid, 5);
        assert_eq!(
            manager.context.clients.get(&1).unwrap().state,
            ClientState::None
        );
        assert_eq!(manager.context.clients.get(&1).unwrap().last_mid, 5);

        // CID 1 (None): disconnected READY / DONE drop and late JOIN rejects without updating last_mid.
        assert!(
            manager
                .process(client_event(MessageType::Ready, 1, 6))
                .unwrap()
                .is_empty()
        );
        assert!(
            manager
                .process(client_event(MessageType::Done, 1, 7))
                .unwrap()
                .is_empty()
        );
        let r_late_join1 = manager
            .process(Event::ClientMsg(
                join_message(1, 8, Some(PROTOCOL_VERSION)),
                Instant::now(),
            ))
            .unwrap();
        assert_eq!(r_late_join1.len(), 1);
        assert_eq!(r_late_join1[0].mtype, MessageType::Error);
        assert_eq!(r_late_join1[0].mid, 8);
        assert_eq!(manager.context.clients.get(&1).unwrap().last_mid, 5);

        // CID 0 (Active): duplicate JOIN and non-client message keep last_mid 2.
        assert!(
            manager
                .process(Event::ClientMsg(
                    join_message(0, 9, Some(PROTOCOL_VERSION)),
                    Instant::now(),
                ))
                .unwrap()
                .is_empty()
        );
        assert!(
            manager
                .process(client_event(MessageType::Start, 0, 0))
                .is_err()
        );
        assert_eq!(manager.context.clients.get(&0).unwrap().last_mid, 2);

        // CID 0 (Active): DONE completes running task -> Ok, READY -> Error (Exiting), EXIT -> Ok (Exited).
        let r_done0 = manager
            .process(client_event(MessageType::Done, 0, 7))
            .unwrap();
        assert_eq!(r_done0.len(), 1);
        assert_eq!(r_done0[0].mtype, MessageType::Ok);
        assert_eq!(r_done0[0].mid, 7);
        assert_eq!(
            manager.context.clients.get(&0).unwrap().state,
            ClientState::Active
        );
        assert_eq!(manager.context.clients.get(&0).unwrap().last_mid, 7);

        let r_ready0 = manager
            .process(client_event(MessageType::Ready, 0, 8))
            .unwrap();
        assert_eq!(r_ready0.len(), 1);
        assert_eq!(r_ready0[0].mtype, MessageType::Error);
        assert_eq!(r_ready0[0].mid, 8);
        assert_eq!(
            manager.context.clients.get(&0).unwrap().state,
            ClientState::Exiting
        );
        assert_eq!(manager.context.clients.get(&0).unwrap().last_mid, 8);

        let r_exit0 = manager
            .process(client_event(MessageType::Exit, 0, 9))
            .unwrap();
        assert_eq!(r_exit0.len(), 1);
        assert_eq!(r_exit0[0].mtype, MessageType::Ok);
        assert_eq!(r_exit0[0].mid, 9);
        assert_eq!(manager.context.clients.get(&0).unwrap().last_mid, 9);
        assert_eq!(manager.get_state(), ManagerState::Exited);

        // Scenario 2: Starting -> Exiting covering Sync and unjoined None.
        let mut manager = create_event_manager(vec![
            ClientConfig::new(0, 1).unwrap(),
            ClientConfig::new(1, 1).unwrap(),
        ]);
        let _ = manager
            .process(Event::ClientMsg(
                join_message(0, 1, Some(PROTOCOL_VERSION)),
                Instant::now(),
            ))
            .unwrap();
        let r_abort = manager.process(Event::Abort).unwrap();
        assert!(r_abort.is_empty());
        assert_eq!(manager.get_state(), ManagerState::Exiting);
        assert_eq!(
            manager.context.clients.get(&0).unwrap().state,
            ClientState::Sync
        );
        assert_eq!(
            manager.context.clients.get(&1).unwrap().state,
            ClientState::None
        );

        // CID 1 (unjoined None): late JOIN rejects with message.mid; READY / DONE drop without updating last_mid.
        let r_join_none = manager
            .process(Event::ClientMsg(
                join_message(1, 6, Some(PROTOCOL_VERSION)),
                Instant::now(),
            ))
            .unwrap();
        assert_eq!(r_join_none.len(), 1);
        assert_eq!(r_join_none[0].mtype, MessageType::Error);
        assert_eq!(r_join_none[0].mid, 6);
        assert!(
            manager
                .process(client_event(MessageType::Ready, 1, 7))
                .unwrap()
                .is_empty()
        );
        assert!(
            manager
                .process(client_event(MessageType::Done, 1, 8))
                .unwrap()
                .is_empty()
        );
        assert_eq!(manager.context.clients.get(&1).unwrap().last_mid, 255);

        // CID 0 (Sync): out-of-state DONE drops without updating last_mid; READY transitions to Exiting.
        assert!(
            manager
                .process(client_event(MessageType::Done, 0, 7))
                .unwrap()
                .is_empty()
        );
        assert_eq!(manager.context.clients.get(&0).unwrap().last_mid, 1);

        let r_ready_sync = manager
            .process(client_event(MessageType::Ready, 0, 2))
            .unwrap();
        assert_eq!(r_ready_sync.len(), 1);
        assert_eq!(r_ready_sync[0].mtype, MessageType::Error);
        assert_eq!(r_ready_sync[0].mid, 2);
        assert_eq!(
            manager.context.clients.get(&0).unwrap().state,
            ClientState::Exiting
        );
        assert_eq!(manager.context.clients.get(&0).unwrap().last_mid, 2);
    }

    #[test]
    fn test_last_mid_protection_in_exited() {
        init_test_logger();
        let mut manager = create_event_manager(vec![ClientConfig::new(0, 1).unwrap()]);
        let _ = manager.process(Event::Abort).unwrap();
        assert_eq!(manager.get_state(), ManagerState::Exited);
        assert_eq!(manager.context.clients.get(&0).unwrap().last_mid, 255);

        // Dropped JOIN / READY / DONE and non-client message must not overwrite last_mid.
        assert!(
            manager
                .process(Event::ClientMsg(
                    join_message(0, 1, Some(PROTOCOL_VERSION)),
                    Instant::now(),
                ))
                .unwrap()
                .is_empty()
        );
        assert!(
            manager
                .process(client_event(MessageType::Ready, 0, 2))
                .unwrap()
                .is_empty()
        );
        assert!(
            manager
                .process(client_event(MessageType::Done, 0, 3))
                .unwrap()
                .is_empty()
        );
        assert!(
            manager
                .process(client_event(MessageType::Ok, 0, 4))
                .is_err()
        );
        assert_eq!(manager.context.clients.get(&0).unwrap().last_mid, 255);

        // Retransmitted EXIT updates last_mid and echoes it in Ok.
        let r_exit = manager
            .process(client_event(MessageType::Exit, 0, 5))
            .unwrap();
        assert_eq!(r_exit.len(), 1);
        assert_eq!(r_exit[0].mtype, MessageType::Ok);
        assert_eq!(r_exit[0].mid, 5);
        assert_eq!(manager.context.clients.get(&0).unwrap().last_mid, 5);
    }
}
