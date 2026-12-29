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

use ritsu_config::ClientConfig;
use ritsu_core::{ProcessState, ProcessStateChange};
use ritsu_message::{Message, MessageType};

use super::EventResult;
use super::context::{ClientInfo, ManagerContext};
use super::process::ManagerProc;

use std::time;

#[cfg(test)]
#[path = "process_running_test.rs"]
mod process_running_test;

/* -------------------------------------------------------------------------- */

pub struct ManagerProcRunning;
impl ManagerProc for ManagerProcRunning {
    fn enter_state(&self, context: &mut ManagerContext) {
        trace!("enter_state");
        context.running_cycle = -1;
        if context.stats.running_start_at.is_none() {
            context.stats.running_start_at = Some(time::Instant::now());
        }
    }

    fn on_cycle_start(&self, context: &mut ManagerContext, _global_cycle: u64) -> EventResult {
        // Increment cycle and check safety limit.
        context.running_cycle += 1;
        if context.running_cycle >= ManagerContext::CYCLE_MAX {
            warn!(
                "<STAT> CYC:{:012} ABORT (Reason: CycleLimitReached)",
                context.running_cycle
            );
            let mut responses: Vec<Message> = Vec::new();
            context.exit_reason = Some(vec![(
                "reason".to_string(),
                "CycleLimitReached".to_string(),
            )]);
            self.going_to_exit(context, &mut responses);
            return Ok(responses);
        }

        debug!("<STAT> CYC:{:012} START", context.running_cycle);
        let mut responses: Vec<Message> = Vec::new();

        // update state: check and start trigger=cycle clients.
        let mut changes: Vec<ProcessStateChange> = Vec::new();
        for client_id in &context.graph_start {
            let client = context.clients.get_mut(client_id).unwrap();
            if self.is_target_cycle(context.running_cycle, &client.config) {
                let r = context.sched.on_start(*client_id);
                if let Ok(cs) = r {
                    changes.extend(cs);
                } else {
                    return Err(r.unwrap_err());
                }
            }
        }
        self.update_stats(context, &changes);

        // convert changes to response.
        for change in changes {
            let c = context.clients.get(&change.cid).unwrap();
            match change.after {
                ProcessState::Running => {
                    debug!(
                        "<STAT> CYC:{:012} CID:{:03} MID:{} {:?} -> {:?} (Cycle)",
                        context.running_cycle, change.cid, c.last_mid, change.before, change.after
                    );
                    responses.push(
                        Message::new(
                            MessageType::Start,
                            c.last_mid,
                            change.cid,
                            Some(vec![(
                                "cycle".to_string(),
                                context.running_cycle.to_string(),
                            )]),
                        )
                        .unwrap(),
                    );
                }
                ProcessState::Overrun => {
                    warn!(
                        "<STAT> CYC:{:012} CID:{:03} MID:{} {:?} -> {:?}",
                        context.running_cycle, change.cid, c.last_mid, change.before, change.after
                    );
                }
                ProcessState::Skip => {
                    warn!(
                        "<STAT> CYC:{:012} CID:{:03} MID:{} {:?} -> {:?}",
                        context.running_cycle, change.cid, c.last_mid, change.before, change.after
                    );
                    responses.push(
                        Message::new(
                            MessageType::Skip,
                            c.last_mid,
                            change.cid,
                            Some(vec![(
                                "cycle".to_string(),
                                context.running_cycle.to_string(),
                            )]),
                        )
                        .unwrap(),
                    );
                }
                ProcessState::Late => {
                    warn!(
                        "<STAT> CYC:{:012} CID:{:03} MID:{} {:?} -> {:?}",
                        context.running_cycle, change.cid, c.last_mid, change.before, change.after
                    );
                }
                ProcessState::Ready | ProcessState::Idle => {
                    warn!(
                        "CYC:{:012} CID:{:03} invalid state change by start {:?}",
                        context.running_cycle, change.cid, change
                    );
                }
            }
        }

        // Evaluate per-client runtime fail-safe counters after generating cycle responses.
        if let Some(trigger_cid) = self.evaluate_failsafe(context) {
            warn!(
                "<STAT> CYC:{:012} ABORT (Reason: FailSafe, CID:{:03})",
                context.running_cycle, trigger_cid
            );
            context.exit_reason = Some(vec![
                ("reason".to_string(), "FailSafe".to_string()),
                ("cid".to_string(), format!("{:03}", trigger_cid)),
            ]);
            self.going_to_exit(context, &mut responses);
            return Ok(responses);
        }

        if context.stats.interval_cycle > 0
            && context.running_cycle > 0
            && context.running_cycle % (context.stats.interval_cycle as i64) == 0
        {
            context.dump_stats();
        }

        Ok(responses)
    }

    fn on_client_join(&self, context: &mut ManagerContext, message: &Message) -> EventResult {
        trace!("on_client_join CID:{:03} MID:{}", message.cid, message.mid);
        warn!(
            "CYC:{:012} CID:{:03} MID:{} is already running, dropped JOIN.",
            context.running_cycle, message.cid, message.mid
        );
        Ok(vec![])
    }

    fn on_client_ready(&self, context: &mut ManagerContext, message: &Message) -> EventResult {
        trace!("on_client_ready CID:{:03} MID:{}", message.cid, message.mid);
        let mut responses: Vec<Message> = Vec::new();
        // update state.
        let r = context.sched.on_ready(message.cid);
        let Ok(changes) = r else {
            return Err(r.unwrap_err());
        };
        if let Some(client) = context.clients.get_mut(&message.cid) {
            client.last_mid = message.mid;
        }

        self.update_stats(context, &changes);

        // convert changes to response.
        for change in changes {
            let c = context.clients.get(&change.cid).unwrap();
            match change.after {
                ProcessState::Ready => {
                    if change.before == ProcessState::Ready {
                        warn!(
                            "<STAT> CYC:{:012} CID:{:03} MID:{} {:?} -> {:?} (Retransmit)",
                            context.running_cycle,
                            change.cid,
                            c.last_mid,
                            change.before,
                            change.after
                        );
                    } else {
                        debug!(
                            "<STAT> CYC:{:012} CID:{:03} MID:{} {:?} -> {:?}",
                            context.running_cycle,
                            change.cid,
                            c.last_mid,
                            change.before,
                            change.after
                        );
                    }
                }
                ProcessState::Running => {
                    // maybe retransmission, send START to start immediately.
                    warn!(
                        "<STAT> CYC:{:012} CID:{:03} MID:{} {:?} -> {:?} (Retransmit)",
                        context.running_cycle, change.cid, c.last_mid, change.before, change.after
                    );
                    responses.push(
                        Message::new(
                            MessageType::Start,
                            c.last_mid,
                            change.cid,
                            Some(vec![(
                                "cycle".to_string(),
                                context.running_cycle.to_string(),
                            )]),
                        )
                        .unwrap(),
                    );
                }
                ProcessState::Idle => {
                    match change.before {
                        ProcessState::Late => {
                            debug!(
                                "<STAT> CYC:{:012} CID:{:03} MID:{} {:?} -> {:?} (Late)",
                                context.running_cycle,
                                change.cid,
                                c.last_mid,
                                change.before,
                                change.after
                            );
                            responses.push(
                                Message::new(
                                    MessageType::Late,
                                    c.last_mid,
                                    change.cid,
                                    Some(vec![(
                                        "cycle".to_string(),
                                        context.running_cycle.to_string(),
                                    )]),
                                )
                                .unwrap(),
                            );
                        }
                        ProcessState::Overrun => {
                            // Do not include "(Retransmit)" here; ritsu-vis log_parser returns early
                            // on that tag and would leave the in_progress bar and concurrency open.
                            warn!(
                                "<STAT> CYC:{:012} CID:{:03} MID:{} {:?} -> {:?} (Late)",
                                context.running_cycle,
                                change.cid,
                                c.last_mid,
                                change.before,
                                change.after
                            );
                            responses.push(
                                Message::new(
                                    MessageType::Late,
                                    c.last_mid,
                                    change.cid,
                                    Some(vec![(
                                        "cycle".to_string(),
                                        context.running_cycle.to_string(),
                                    )]),
                                )
                                .unwrap(),
                            );
                        }
                        _ => {
                            // already idle or unexpected.
                            warn!(
                                "CYC:{:012} CID:{:03} MID:{} ignore READY in {:?}",
                                context.running_cycle, change.cid, c.last_mid, change.before
                            );
                        }
                    }
                }
                ProcessState::Overrun | ProcessState::Skip | ProcessState::Late => {
                    warn!(
                        "CID:{:03} invalid state change by ready {:?}",
                        change.cid, change
                    );
                }
            }
        }
        Ok(responses)
    }

    fn on_client_done(&self, context: &mut ManagerContext, message: &Message) -> EventResult {
        trace!("on_client_done CID:{:03} MID:{}", message.cid, message.mid);
        let mut responses: Vec<Message> = Vec::new();
        // update state.
        let r = context.sched.on_done(message.cid);
        let Ok(changes) = r else {
            return Err(r.unwrap_err());
        };
        if changes.is_empty() {
            if let Some(state) = context.sched.get_process_state(message.cid) {
                warn!(
                    "CYC:{:012} CID:{:03} MID:{} is in {:?}, dropped DONE.",
                    context.running_cycle, message.cid, message.mid, state
                );
            } else {
                warn!(
                    "CYC:{:012} CID:{:03} MID:{} dropped DONE.",
                    context.running_cycle, message.cid, message.mid
                );
            }
            return Ok(vec![]);
        }
        if let Some(client) = context.clients.get_mut(&message.cid) {
            client.last_mid = message.mid;
        }

        self.update_stats(context, &changes);

        // convert changes to response.
        for change in changes {
            let c = context.clients.get_mut(&change.cid).unwrap();
            match change.after {
                ProcessState::Running => {
                    debug!(
                        "<STAT> CYC:{:012} CID:{:03} MID:{} {:?} -> {:?} (Dependency)",
                        context.running_cycle, change.cid, c.last_mid, change.before, change.after
                    );
                    responses.push(
                        Message::new(
                            MessageType::Start,
                            c.last_mid,
                            change.cid,
                            Some(vec![(
                                "cycle".to_string(),
                                context.running_cycle.to_string(),
                            )]),
                        )
                        .unwrap(),
                    );
                }
                ProcessState::Idle => {
                    // Reset consecutive faults only on normal completion from Running to Idle.
                    if change.before == ProcessState::Running {
                        c.consecutive_faults = 0;
                        debug!(
                            "<STAT> CYC:{:012} CID:{:03} MID:{} {:?} -> {:?}",
                            context.running_cycle,
                            change.cid,
                            c.last_mid,
                            change.before,
                            change.after
                        );
                    } else {
                        // maybe retransmission.
                        warn!(
                            "<STAT> CYC:{:012} CID:{:03} MID:{} {:?} -> {:?} (Retransmit)",
                            context.running_cycle,
                            change.cid,
                            c.last_mid,
                            change.before,
                            change.after
                        );
                    }
                    responses
                        .push(Message::new(MessageType::Ok, c.last_mid, change.cid, None).unwrap());
                }
                ProcessState::Late => {
                    warn!(
                        "<STAT> CYC:{:012} CID:{:03} MID:{} {:?} -> {:?} (Late)",
                        context.running_cycle, change.cid, c.last_mid, change.before, change.after
                    );
                    responses
                        .push(Message::new(MessageType::Ok, c.last_mid, change.cid, None).unwrap());
                }
                ProcessState::Ready | ProcessState::Overrun | ProcessState::Skip => {
                    warn!(
                        "CID:{:03} invalid state change by done {:?}",
                        change.cid, change
                    );
                }
            }
        }
        Ok(responses)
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

impl ManagerProcRunning {
    // -----
    // private methods.

    fn is_target_cycle(&self, running_cycle: i64, config: &ClientConfig) -> bool {
        if running_cycle < config.start_cycle as i64 {
            return false;
        }
        let process_cycle = running_cycle - config.start_cycle as i64;
        let target_interval = config.interval as i64;
        let target_offset = config.offset as i64;
        process_cycle % target_interval == target_offset
    }

    /// Evaluates consecutive faults for target-cycle clients in ascending CID order and returns the first CID reaching its threshold.
    fn evaluate_failsafe(&self, context: &mut ManagerContext) -> Option<u16> {
        let mut trigger_cid: Option<u16> = None;

        for &cid in &context.sorted_cids {
            let Some(client) = context.clients.get_mut(&cid) else {
                continue;
            };
            if client.config.max_consecutive_faults == 0
                || !self.is_target_cycle(context.running_cycle, &client.config)
            {
                continue;
            }
            let Some(state) = context.sched.get_process_state(cid) else {
                continue;
            };
            if matches!(
                state,
                ProcessState::Overrun | ProcessState::Late | ProcessState::Skip
            ) {
                client.consecutive_faults = client.consecutive_faults.saturating_add(1);
                if client.consecutive_faults >= client.config.max_consecutive_faults {
                    warn!(
                        "CYC:{:012} CID:{:03} fail-safe threshold reached (state: {:?}, faults: {}/{})",
                        context.running_cycle,
                        cid,
                        state,
                        client.consecutive_faults,
                        client.config.max_consecutive_faults
                    );
                    if trigger_cid.is_none() {
                        trigger_cid = Some(cid);
                    }
                }
            }
        }

        trigger_cid
    }

    fn update_stats(&self, context: &mut ManagerContext, changes: &[ProcessStateChange]) {
        if context.stats.interval_cycle == 0 {
            return;
        }

        for change in changes {
            if change.before == change.after {
                continue;
            }
            let client = context.clients.get_mut(&change.cid).unwrap();
            match change.after {
                ProcessState::Running => {
                    client.running_start_at = Some(time::Instant::now());
                }
                ProcessState::Idle => {
                    if change.before == ProcessState::Running {
                        self.record_success(client);
                    } else if change.before == ProcessState::Overrun {
                        // Discard stale start timestamp and count as Late without incrementing overrun_count,
                        // avoiding uninitialized overrun_time_min (u32::MAX) output in dump_stats.
                        client.running_start_at = None;
                        client.stats.late_count += 1;
                        client.stats.trigger_count += 1;
                    }
                }
                ProcessState::Late => {
                    if change.before == ProcessState::Overrun {
                        self.record_overrun_success(client);
                    } else {
                        client.stats.late_count += 1;
                        client.stats.trigger_count += 1;
                    }
                }
                ProcessState::Skip => {
                    client.stats.skip_count += 1;
                    client.stats.trigger_count += 1;
                }
                ProcessState::Overrun => {
                    // overrun count is updated upon completion in record_overrun_success
                }
                ProcessState::Ready => {}
            }
        }
    }

    fn record_success(&self, client: &mut ClientInfo) {
        client.stats.success_count += 1;
        client.stats.trigger_count += 1;
        if let Some(start_at) = client.running_start_at.take() {
            let elapsed = start_at.elapsed().as_millis() as u32;
            client.stats.time_min = client.stats.time_min.min(elapsed);
            client.stats.time_max = client.stats.time_max.max(elapsed);
            client.stats.time_sum += elapsed as u64;
        }
    }

    fn record_overrun_success(&self, client: &mut ClientInfo) {
        client.stats.overrun_count += 1;
        client.stats.trigger_count += 1;
        if let Some(start_at) = client.running_start_at.take() {
            let elapsed = start_at.elapsed().as_millis() as u32;
            client.stats.overrun_time_min = client.stats.overrun_time_min.min(elapsed);
            client.stats.overrun_time_max = client.stats.overrun_time_max.max(elapsed);
            client.stats.overrun_time_sum += elapsed as u64;
        }
    }
}
