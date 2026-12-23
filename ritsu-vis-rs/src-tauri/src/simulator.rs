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
//! Simulation Engine.
//!

use ritsu_config::{ClientConfig, SchedulerConfig};
use ritsu_core::{ProcessEntry, ProcessState, ProcessStateChange, Scheduler};

use crate::types::{ExecutionStatus, PlannedExecution, PlannedMetricPoint, SimulationResult};

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

#[cfg(test)]
#[path = "simulator_test.rs"]
mod simulator_test;

/* -------------------------------------------------------------------------- */

const MAX_SIMULATION_LOOPS: u32 = 100_000;
const MIN_DURATION_US: u64 = 1_000;

/* -------------------------------------------------------------------------- */

#[derive(Debug, Clone, Eq, PartialEq)]
enum EventKind {
    // Live server uses i64 (-1 for pre-start), but simulation starts at cycle 0, so u64 avoids casts.
    ServerCycle(u64),      // cycle_index (starts from 0).
    ProcessDone(u16, u32), // cid, instance_id.
}

#[derive(Debug, Clone, Eq, PartialEq)]
struct SimulationEvent {
    time_us: u64,
    kind: EventKind,
}

impl Ord for SimulationEvent {
    fn cmp(&self, other: &Self) -> Ordering {
        // Reverse order for min-heap based on time.
        match other.time_us.cmp(&self.time_us) {
            Ordering::Equal => {
                // If time is equal, prioritize ProcessDone over ServerCycle.
                match (&self.kind, &other.kind) {
                    (EventKind::ProcessDone(_, _), EventKind::ServerCycle(_)) => Ordering::Greater,
                    (EventKind::ServerCycle(_), EventKind::ProcessDone(_, _)) => Ordering::Less,
                    _ => Ordering::Equal,
                }
            }
            ord => ord,
        }
    }
}

impl PartialOrd for SimulationEvent {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/* -------------------------------------------------------------------------- */

/// Context holding static simulation configurations.
struct SimulationContext<'a> {
    cycle_time_us: u64,
    client_configs: HashMap<u16, &'a ClientConfig>,
    is_floating: HashMap<u16, bool>,
}

/// Tracks running instances and collects simulation outputs.
struct SimulationRecorder {
    instance_counter: u32,
    current_running: HashMap<u16, u32>,   // cid -> instance_id.
    last_instance_ids: HashMap<u16, u32>, // cid -> instance_id.
    instance_anchors: HashMap<u32, u64>,  // instance_id -> anchor_cycle.
    executions: Vec<PlannedExecution>,
    metrics: Vec<PlannedMetricPoint>,
}

impl SimulationRecorder {
    fn new() -> Self {
        Self {
            instance_counter: 0,
            current_running: HashMap::new(),
            last_instance_ids: HashMap::new(),
            instance_anchors: HashMap::new(),
            executions: Vec::new(),
            metrics: Vec::new(),
        }
    }

    fn record_metric(&mut self, time_us: u64) {
        let running_count = self.current_running.len() as u32;
        if let Some(last) = self.metrics.last_mut() {
            if last.time_us == time_us {
                last.running_count = running_count;
                return;
            }
        }
        self.metrics.push(PlannedMetricPoint {
            time_us,
            running_count,
        });
    }

    fn record_change(
        &mut self,
        time_us: u64,
        change: &ProcessStateChange,
        current_cycle: u64,
        ctx: &SimulationContext,
        events: &mut BinaryHeap<SimulationEvent>,
    ) {
        let config_client = ctx.client_configs.get(&change.cid).unwrap();
        let is_floating = ctx.is_floating.get(&change.cid).copied().unwrap_or(false);

        match change.after {
            ProcessState::Running => {
                // == Process Started Normally
                let duration_us =
                    (config_client.expected_duration_ms as u64 * 1_000).max(MIN_DURATION_US);
                let i_id = self.instance_counter;
                self.instance_counter += 1;

                // Resolve dependent parent instance IDs.
                let depends_instance_ids: Vec<u32> = config_client
                    .depends
                    .iter()
                    .filter_map(|&d| self.last_instance_ids.get(&d).copied())
                    .collect();
                // Determine anchor cycle: inherit from parent if floating dependency, else current cycle.
                let anchor_cycle = if is_floating {
                    depends_instance_ids
                        .first()
                        .and_then(|&parent_id| self.instance_anchors.get(&parent_id).copied())
                        .unwrap_or(current_cycle)
                } else {
                    current_cycle
                };
                self.instance_anchors.insert(i_id, anchor_cycle);
                // Determine anchor offset: start from anchor cycle.
                let anchor_base_us = anchor_cycle.saturating_mul(ctx.cycle_time_us);
                let anchor_offset_us = time_us.saturating_sub(anchor_base_us);

                // Update current running processes.
                self.current_running.insert(change.cid, i_id);
                // Insert entry and enqueue Done event.
                self.executions.push(PlannedExecution {
                    instance_id: i_id,
                    cid: change.cid,
                    anchor_cycle,
                    anchor_offset_us,
                    start_us: time_us,
                    duration_us,
                    depends_instance_ids,
                    status: ExecutionStatus::Normal,
                });
                events.push(SimulationEvent {
                    time_us: time_us + duration_us,
                    kind: EventKind::ProcessDone(change.cid, i_id),
                });
            }
            ProcessState::Overrun => {
                // == Overrun Detected (Running -> Overrun)
                // Update instance state to Overrun.
                if let Some(&i_id) = self.current_running.get(&change.cid) {
                    if let Some(exec) = self.executions.iter_mut().find(|e| e.instance_id == i_id) {
                        exec.status = ExecutionStatus::Overrun;
                    }
                }
            }
            ProcessState::Skip => {
                // == Skip Detected (Dependency unmet)
                let duration_us =
                    (config_client.expected_duration_ms as u64 * 1_000).max(MIN_DURATION_US);
                let i_id = self.instance_counter;
                self.instance_counter += 1;

                // Insert dummy entry without Done event.
                let anchor_base_us = current_cycle.saturating_mul(ctx.cycle_time_us);
                let anchor_offset_us = time_us.saturating_sub(anchor_base_us);
                self.executions.push(PlannedExecution {
                    instance_id: i_id,
                    cid: change.cid,
                    anchor_cycle: current_cycle,
                    anchor_offset_us,
                    start_us: time_us,
                    duration_us,
                    depends_instance_ids: vec![],
                    status: ExecutionStatus::Skip,
                });
            }
            ProcessState::Late => {
                // NOTE: No need to handle `change.before == Idle` because Ready request is immediately sent in simulation.
                if change.before == ProcessState::Overrun {
                    // == Overrun Process Finished (Overrun -> Late)
                    // Update running processes and last instance_id.
                    if let Some(i_id) = self.current_running.remove(&change.cid) {
                        self.last_instance_ids.insert(change.cid, i_id);
                    }
                }
            }
            ProcessState::Idle => {
                // NOTE: No need to handle `change.before == Late` because already updated.
                if change.before == ProcessState::Running {
                    // == Process Finished Normally (Running -> Idle)
                    // Update running processes and last instance_id.
                    if let Some(i_id) = self.current_running.remove(&change.cid) {
                        self.last_instance_ids.insert(change.cid, i_id);
                    }
                }
            }
            ProcessState::Ready => {}
        }
    }

    fn record_changes(
        &mut self,
        time_us: u64,
        changes: &[ProcessStateChange],
        current_cycle: u64,
        ctx: &SimulationContext,
        events: &mut BinaryHeap<SimulationEvent>,
    ) {
        // Record the state changes.
        for change in changes {
            self.record_change(time_us, change, current_cycle, ctx, events);
        }
        // Record the count of currently running processes.
        self.record_metric(time_us);
    }
}

/* -------------------------------------------------------------------------- */

// Pre-extracted trigger conditions; fields are widened from u8 at setup to avoid per-cycle casts.
struct CycleTrigger {
    cid: u16,
    start_cycle: u64,
    interval: u64,
    offset: u64,
}

#[tauri::command]
pub fn simulate_plan(config: SchedulerConfig) -> Result<SimulationResult, String> {
    // Validate server and client configurations before checking for an empty client list.
    if let Err(err) = config.validate() {
        if !err.server_errors.is_empty() {
            let joined = err.server_errors.join(", ");
            log::warn!("Static validation failed (server): {}", joined);
            return Err(format!("Invalid server configuration: {}", joined));
        }
        log::warn!(
            "Static validation failed: {} processes have errors",
            err.client_errors.len()
        );
        return Ok(SimulationResult::error(err.client_errors));
    }

    // If there are no processes, return empty results immediately.
    if config.client_configs.is_empty() {
        return Ok(SimulationResult::empty());
    }

    log::info!("Starting plan simulation...");
    let start_time = std::time::Instant::now();

    // Derive execution rules.
    let rules = config.get_client_rules();

    // Build entries for scheduler and triggers.
    let mut client_configs_map = HashMap::new();
    let mut is_floating_map = HashMap::new();
    let mut entries = HashMap::new();
    let mut triggers = Vec::new();
    let mut max_start_cycle: u64 = 0;
    let mut max_interval: u64 = 1;

    for client in &config.client_configs {
        let rule = rules.get(&client.client_id).unwrap();
        client_configs_map.insert(client.client_id, client);
        is_floating_map.insert(client.client_id, rule.is_floating);
        entries.insert(
            client.client_id,
            ProcessEntry::new(client.client_id, &client.depends, rule.is_floating),
        );
        if !rule.is_floating {
            triggers.push(CycleTrigger {
                cid: client.client_id,
                start_cycle: client.start_cycle as u64,
                interval: client.interval as u64,
                offset: client.offset as u64,
            });
        }
        if client.start_cycle as u64 > max_start_cycle {
            max_start_cycle = client.start_cycle as u64;
        }
        if client.interval as u64 > max_interval {
            max_interval = client.interval as u64;
        }
    }

    let ctx = SimulationContext {
        cycle_time_us: (config.server_config.cycle_time_ms as u64) * 1_000,
        client_configs: client_configs_map,
        is_floating: is_floating_map,
    };

    // Set up scheduler.
    let mut scheduler = Scheduler::new(entries);
    for client in &config.client_configs {
        let _ = scheduler.on_ready(client.client_id);
    }

    // Set up scheduling event loop.
    let mut events = BinaryHeap::new();
    events.push(SimulationEvent {
        time_us: 0,
        kind: EventKind::ServerCycle(0),
    });
    let mut recorder = SimulationRecorder::new();
    let mut manager_cycle: u64 = 0;
    // Simulate for max_start_cycle + (max_interval * 2) to cover offset scenarios.
    // NOTE: Keep in sync with frontend: cycle.ts -> getSimulationCycles.
    let max_manager_cycle = max_start_cycle + (max_interval * 2);
    let mut loop_count = 0;

    while let Some(event) = events.pop() {
        // Prevent infinite loop.
        loop_count += 1;
        if loop_count > MAX_SIMULATION_LOOPS {
            log::warn!(
                "Simulation reached loop limit in {:?}",
                start_time.elapsed()
            );
            return Err("Simulation reached loop limit".to_string());
        }
        // Process events.
        match event.kind {
            EventKind::ServerCycle(cycle) => {
                // Update the manager cycle and check if the simulation limit is reached.
                manager_cycle = cycle;
                if manager_cycle >= max_manager_cycle {
                    recorder.record_metric(event.time_us);
                    break;
                }
                // Enqueue next cycle.
                events.push(SimulationEvent {
                    time_us: event.time_us + ctx.cycle_time_us,
                    kind: EventKind::ServerCycle(cycle + 1),
                });
                // Trigger processes for this cycle.
                for t in &triggers {
                    if manager_cycle >= t.start_cycle
                        && ((manager_cycle - t.start_cycle) % t.interval) == t.offset
                    {
                        if let Ok(changes) = scheduler.on_start(t.cid) {
                            // Record process state.
                            recorder.record_changes(
                                event.time_us,
                                &changes,
                                manager_cycle,
                                &ctx,
                                &mut events,
                            );
                            // Set Skipped process to Ready for next cycle.
                            for change in &changes {
                                match change.after {
                                    ProcessState::Skip => {
                                        let _ = scheduler.on_ready(change.cid); // Skip -> Ready.
                                    }
                                    ProcessState::Late => {
                                        let _ = scheduler.on_ready(change.cid); // Late -> Idle.
                                        let _ = scheduler.on_ready(change.cid); // Idle -> Ready.
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
            EventKind::ProcessDone(cid, instance_id) => {
                // Ensure this is the currently running instance of this process.
                if recorder.current_running.get(&cid) == Some(&instance_id) {
                    if let Ok(changes) = scheduler.on_done(cid) {
                        // Record process state.
                        recorder.record_changes(
                            event.time_us,
                            &changes,
                            manager_cycle,
                            &ctx,
                            &mut events,
                        );
                        // Set to ready for next cycle.
                        if let Some(change) = changes.iter().find(|c| c.cid == cid) {
                            match change.after {
                                ProcessState::Idle => {
                                    let _ = scheduler.on_ready(cid); // Idle -> Ready.
                                }
                                ProcessState::Late => {
                                    let _ = scheduler.on_ready(cid); // Late -> Idle.
                                    let _ = scheduler.on_ready(cid); // Idle -> Ready.
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
        }
    }

    // Evaluate concurrency statistics over the steady-state second period
    // [max_start_cycle + max_interval, max_start_cycle + max_interval * 2) to avoid warmup boundary effects.
    let steady_start_us = max_start_cycle
        .saturating_add(max_interval)
        .saturating_mul(ctx.cycle_time_us);
    let steady_end_us = max_manager_cycle.saturating_mul(ctx.cycle_time_us);
    let concurrency_stats = Some(crate::stats::compute_concurrency_stats(
        &recorder.metrics,
        steady_start_us,
        steady_end_us,
    ));

    log::info!("Finished plan simulation in {:?}", start_time.elapsed());
    Ok(SimulationResult::new(
        recorder.executions,
        recorder.metrics,
        concurrency_stats,
        HashMap::new(),
    ))
}
