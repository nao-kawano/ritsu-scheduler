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
//! Cycle Generator engine and Trigger trait.
//!

#[allow(unused_imports)]
use log::{debug, error, info, trace, warn};

pub mod interval;

use crate::event::Event;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;

/* -------------------------------------------------------------------------- */

/// Trait for cycle triggers.
pub trait CycleTrigger: Send + Sync {
    /// Called when the cycle generator starts.
    fn on_start(&self) -> Result<(), String>;
    /// Called when the cycle generator stops.
    fn on_shutdown(&self);
    /// Waits for the next cycle. Returns true to continue, false to stop.
    fn wait_next_cycle(&self, stop_flag: &Arc<AtomicBool>) -> bool;
}

/* -------------------------------------------------------------------------- */

/// Common engine for cycle generation.
pub struct CycleGenerator {
    trigger: Arc<dyn CycleTrigger>,
    stop_flag: Arc<AtomicBool>,
    thread_handle: Option<thread::JoinHandle<()>>,
}

impl CycleGenerator {
    /// Constructor.
    pub fn new(trigger: Box<dyn CycleTrigger>) -> Self {
        CycleGenerator {
            trigger: Arc::from(trigger),
            stop_flag: Arc::new(AtomicBool::new(false)),
            thread_handle: None,
        }
    }

    /// Starts the cycle generator thread and waits for trigger initialization to complete.
    pub fn start(&mut self, tx_channel: mpsc::Sender<Event>) -> Result<(), String> {
        // Prevent double start while a cycle thread is already running.
        if self.thread_handle.is_some() {
            return Err(String::from("already started"));
        }

        info!("starting");

        // Prepare shared state and startup synchronization channel.
        self.stop_flag.store(false, Ordering::Relaxed);
        let trigger = Arc::clone(&self.trigger);
        let stop_flag = Arc::clone(&self.stop_flag);
        let (tx_ready, rx_ready) = mpsc::channel::<Result<(), String>>();

        // Spawn cycle thread and run trigger lifecycle within the thread.
        let handle = thread::spawn(move || {
            let mut cycle_count: u64 = 0;
            debug!("cycle thread started");

            // Initialize trigger and notify startup result.
            if let Err(e) = trigger.on_start() {
                debug!("failed to start trigger: {}", e);
                let _ = tx_ready.send(Err(e));
                return;
            }
            if tx_ready.send(Ok(())).is_err() {
                trigger.on_shutdown();
                return;
            }

            // Cycle generation loop.
            loop {
                // Check stop request before sending event.
                if stop_flag.load(Ordering::Relaxed) {
                    break;
                }

                // Send event.
                if let Err(e) = tx_channel.send(Event::CycleStart(cycle_count)) {
                    error!("failed to send event to manager: {:?}", e);
                    break;
                }
                cycle_count += 1;

                // Wait for next cycle.
                if !trigger.wait_next_cycle(&stop_flag) {
                    break;
                }
            }

            // Cleanup.
            trigger.on_shutdown();
            debug!("cycle thread stopped");
        });

        // Wait for startup result from the cycle thread.
        match rx_ready.recv() {
            Ok(Ok(())) => {
                self.thread_handle = Some(handle);
                Ok(())
            }
            Ok(Err(e)) => {
                let _ = handle.join();
                Err(e)
            }
            Err(_) => {
                let _ = handle.join();
                Err(String::from(
                    "cycle thread terminated unexpectedly during startup",
                ))
            }
        }
    }

    /// Stops the cycle generator thread.
    pub fn stop(&mut self) {
        if let Some(h) = self.thread_handle.take() {
            info!("stop requested");
            self.stop_flag.store(true, Ordering::Relaxed);
            h.join().unwrap();
            info!("stopped");
            self.stop_flag.store(false, Ordering::Relaxed);
        } else {
            warn!("not started");
        }
    }
}

/* -------------------------------------------------------------------------- */

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::time;

    /// Configures how MockTrigger behaves during on_start().
    enum MockStartBehavior {
        Ok,
        Err(String),
        Panic,
    }

    /// Mock trigger for verifying CycleGenerator startup synchronization and lifecycle.
    struct MockTrigger {
        behavior: MockStartBehavior,
        on_start_count: Arc<AtomicUsize>,
        on_shutdown_count: Arc<AtomicUsize>,
    }

    impl MockTrigger {
        /// Creates a new mock trigger with shared lifecycle counters.
        fn new(
            behavior: MockStartBehavior,
            on_start_count: Arc<AtomicUsize>,
            on_shutdown_count: Arc<AtomicUsize>,
        ) -> Self {
            Self {
                behavior,
                on_start_count,
                on_shutdown_count,
            }
        }
    }

    impl CycleTrigger for MockTrigger {
        fn on_start(&self) -> Result<(), String> {
            self.on_start_count.fetch_add(1, Ordering::SeqCst);
            match &self.behavior {
                MockStartBehavior::Ok => Ok(()),
                MockStartBehavior::Err(msg) => Err(msg.clone()),
                MockStartBehavior::Panic => panic!("simulated panic in trigger on_start"),
            }
        }

        fn on_shutdown(&self) {
            self.on_shutdown_count.fetch_add(1, Ordering::SeqCst);
        }

        fn wait_next_cycle(&self, stop_flag: &Arc<AtomicBool>) -> bool {
            while !stop_flag.load(Ordering::Relaxed) {
                thread::sleep(time::Duration::from_millis(5));
            }
            false
        }
    }

    #[test]
    fn test_start_success_and_stop() {
        // Prepare generator with a mock trigger that succeeds on start.
        let on_start_count = Arc::new(AtomicUsize::new(0));
        let on_shutdown_count = Arc::new(AtomicUsize::new(0));
        let trigger = MockTrigger::new(
            MockStartBehavior::Ok,
            Arc::clone(&on_start_count),
            Arc::clone(&on_shutdown_count),
        );
        let mut generator = CycleGenerator::new(Box::new(trigger));
        let (tx, _rx) = mpsc::channel();

        // Start generator and verify on_start() completed synchronously before returning.
        assert!(generator.start(tx).is_ok());
        assert!(generator.thread_handle.is_some());
        assert_eq!(on_start_count.load(Ordering::SeqCst), 1);
        assert_eq!(on_shutdown_count.load(Ordering::SeqCst), 0);

        // Stop generator and verify cleanup completed.
        generator.stop();
        assert!(generator.thread_handle.is_none());
        assert_eq!(on_shutdown_count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn test_start_failure_returns_err_without_shutdown() {
        // Prepare generator with a mock trigger that fails on start.
        let on_start_count = Arc::new(AtomicUsize::new(0));
        let on_shutdown_count = Arc::new(AtomicUsize::new(0));
        let trigger = MockTrigger::new(
            MockStartBehavior::Err(String::from("timer init failed")),
            Arc::clone(&on_start_count),
            Arc::clone(&on_shutdown_count),
        );
        let mut generator = CycleGenerator::new(Box::new(trigger));
        let (tx, _rx) = mpsc::channel();

        // Start must propagate the error and leave no unjoined thread handle.
        let result = generator.start(tx);
        assert_eq!(result, Err(String::from("timer init failed")));
        assert!(generator.thread_handle.is_none());
        assert_eq!(on_start_count.load(Ordering::SeqCst), 1);
        assert_eq!(on_shutdown_count.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn test_start_panic_in_on_start_returns_err() {
        // Prepare generator with a mock trigger that panics during on_start().
        let on_start_count = Arc::new(AtomicUsize::new(0));
        let on_shutdown_count = Arc::new(AtomicUsize::new(0));
        let trigger = MockTrigger::new(
            MockStartBehavior::Panic,
            Arc::clone(&on_start_count),
            Arc::clone(&on_shutdown_count),
        );
        let mut generator = CycleGenerator::new(Box::new(trigger));
        let (tx, _rx) = mpsc::channel();

        // Start must catch unexpected thread termination without panicking or hanging.
        let result = generator.start(tx);
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .contains("terminated unexpectedly during startup")
        );
        assert!(generator.thread_handle.is_none());
        assert_eq!(on_start_count.load(Ordering::SeqCst), 1);
        assert_eq!(on_shutdown_count.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn test_start_double_start_returns_err() {
        // Start generator once normally.
        let on_start_count = Arc::new(AtomicUsize::new(0));
        let on_shutdown_count = Arc::new(AtomicUsize::new(0));
        let trigger = MockTrigger::new(
            MockStartBehavior::Ok,
            Arc::clone(&on_start_count),
            Arc::clone(&on_shutdown_count),
        );
        let mut generator = CycleGenerator::new(Box::new(trigger));
        let (tx, _rx) = mpsc::channel();
        assert!(generator.start(tx.clone()).is_ok());

        // Second start must be rejected without spawning another thread.
        let result = generator.start(tx);
        assert_eq!(result, Err(String::from("already started")));
        assert_eq!(on_start_count.load(Ordering::SeqCst), 1);

        // Original thread must remain cleanly stoppable.
        generator.stop();
        assert!(generator.thread_handle.is_none());
        assert_eq!(on_shutdown_count.load(Ordering::SeqCst), 1);
    }
}
