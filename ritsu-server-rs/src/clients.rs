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
//! Client Connector engine and Transport trait.
//!

#[allow(unused_imports)]
use log::{debug, error, info, trace, warn};

use ritsu_config::TransportConfig;
use ritsu_message::Message;

pub mod udp;

use crate::event::Event;

use std::net::Ipv4Addr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time;

/* -------------------------------------------------------------------------- */

/// Trait for client communication transports.
pub trait ClientTransport: Send + Sync {
    /// Called when the connector starts (within the receiver thread).
    fn on_start(&self) -> Result<(), String>;
    /// Called when the connector stops (within the receiver thread).
    fn on_shutdown(&self);
    /// Receives a single message. Returns Some(Message) on success, None on stop request.
    fn receive(&self, stop_flag: &Arc<AtomicBool>) -> Result<Option<Message>, String>;
    /// Sends multiple messages.
    fn send_all(&self, msgs: Vec<Message>) -> Result<(), String>;
}

/// Creates a concrete ClientTransport instance from the given transport configuration.
pub fn create_transport(config: &TransportConfig) -> Result<Box<dyn ClientTransport>, String> {
    match config {
        TransportConfig::Udp { addr, port } => {
            let ipv4: Ipv4Addr = addr
                .parse()
                .map_err(|e| format!("Invalid IPv4 address '{}': {}", addr, e))?;
            Ok(Box::new(udp::UdpTransport::new(ipv4, *port)))
        }
    }
}

/* -------------------------------------------------------------------------- */

/// Common engine for client connection management.
pub struct ClientConnector {
    transport: Arc<dyn ClientTransport>,
    stop_flag: Arc<AtomicBool>,
    thread_handle: Option<thread::JoinHandle<()>>,
}

impl ClientConnector {
    /// Constructor.
    pub fn new(transport: Box<dyn ClientTransport>) -> Self {
        ClientConnector {
            transport: Arc::from(transport),
            stop_flag: Arc::new(AtomicBool::new(false)),
            thread_handle: None,
        }
    }

    /// Starts the receiver thread and waits for transport initialization to complete.
    pub fn start(&mut self, tx_channel: mpsc::Sender<Event>) -> Result<(), String> {
        // Prevent double start while a receiver thread is already running.
        if self.thread_handle.is_some() {
            return Err(String::from("already started"));
        }

        info!("starting");

        // Prepare shared state and startup synchronization channel.
        self.stop_flag.store(false, Ordering::Relaxed);
        let transport = Arc::clone(&self.transport);
        let stop_flag = Arc::clone(&self.stop_flag);
        let (tx_ready, rx_ready) = mpsc::channel::<Result<(), String>>();

        // Spawn receiver thread and run transport lifecycle within the thread.
        let handle = thread::spawn(move || {
            debug!("receive thread started");

            // Initialize transport and notify startup result.
            if let Err(e) = transport.on_start() {
                debug!("failed to start transport: {}", e);
                let _ = tx_ready.send(Err(e));
                return;
            }
            if tx_ready.send(Ok(())).is_err() {
                transport.on_shutdown();
                return;
            }

            // Receive loop.
            loop {
                match transport.receive(&stop_flag) {
                    Ok(Some(msg)) => {
                        let now = time::Instant::now();
                        trace!(
                            "<RECV> CID:{:03} MID:{} ({:?})",
                            msg.cid, msg.mid, msg.mtype
                        );
                        if let Err(e) = tx_channel.send(Event::ClientMsg(msg, now)) {
                            error!("failed to send event to manager: {:?}", e);
                            break;
                        }
                    }
                    Ok(None) => break, // Stop request detected.
                    Err(e) => {
                        error!("receive error: {}", e);
                        // TODO: handle error/reconnect.
                        break;
                    }
                }
            }

            // Cleanup.
            transport.on_shutdown();
            debug!("receive thread stopped");
        });

        // Wait for startup result from the receiver thread.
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
                    "receive thread terminated unexpectedly during startup",
                ))
            }
        }
    }

    /// Stops the receiver thread.
    pub fn stop(&mut self) {
        if let Some(handle) = self.thread_handle.take() {
            info!("stop requested");
            self.stop_flag.store(true, Ordering::Relaxed);
            handle.join().unwrap();
            info!("stopped");
            self.stop_flag.store(false, Ordering::Relaxed);
        } else {
            warn!("not started");
        }
    }

    /// Sends responses to clients.
    pub fn send_responses(&self, msgs: Vec<Message>) {
        for msg in &msgs {
            trace!(
                "<SEND> CID:{:03} MID:{} ({:?})",
                msg.cid, msg.mid, msg.mtype
            );
        }
        if let Err(e) = self.transport.send_all(msgs) {
            error!("failed to send responses: {}", e);
        }
    }
}

/* -------------------------------------------------------------------------- */

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    /// Configures how MockTransport behaves during on_start().
    enum MockStartBehavior {
        Ok,
        Err(String),
        Panic,
    }

    /// Mock transport for verifying ClientConnector startup synchronization and lifecycle.
    struct MockTransport {
        behavior: MockStartBehavior,
        on_start_count: Arc<AtomicUsize>,
        on_shutdown_count: Arc<AtomicUsize>,
    }

    impl MockTransport {
        /// Creates a new mock transport with shared lifecycle counters.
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

    impl ClientTransport for MockTransport {
        fn on_start(&self) -> Result<(), String> {
            self.on_start_count.fetch_add(1, Ordering::SeqCst);
            match &self.behavior {
                MockStartBehavior::Ok => Ok(()),
                MockStartBehavior::Err(msg) => Err(msg.clone()),
                MockStartBehavior::Panic => panic!("simulated panic in transport on_start"),
            }
        }

        fn on_shutdown(&self) {
            self.on_shutdown_count.fetch_add(1, Ordering::SeqCst);
        }

        fn receive(&self, stop_flag: &Arc<AtomicBool>) -> Result<Option<Message>, String> {
            while !stop_flag.load(Ordering::Relaxed) {
                thread::sleep(time::Duration::from_millis(5));
            }
            Ok(None)
        }

        fn send_all(&self, _msgs: Vec<Message>) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn test_start_success_and_stop() {
        // Prepare connector with a mock transport that succeeds on start.
        let on_start_count = Arc::new(AtomicUsize::new(0));
        let on_shutdown_count = Arc::new(AtomicUsize::new(0));
        let transport = MockTransport::new(
            MockStartBehavior::Ok,
            Arc::clone(&on_start_count),
            Arc::clone(&on_shutdown_count),
        );
        let mut connector = ClientConnector::new(Box::new(transport));
        let (tx, _rx) = mpsc::channel();

        // Start connector and verify on_start() completed synchronously before returning.
        assert!(connector.start(tx).is_ok());
        assert!(connector.thread_handle.is_some());
        assert_eq!(on_start_count.load(Ordering::SeqCst), 1);
        assert_eq!(on_shutdown_count.load(Ordering::SeqCst), 0);

        // Stop connector and verify cleanup completed.
        connector.stop();
        assert!(connector.thread_handle.is_none());
        assert_eq!(on_shutdown_count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn test_start_failure_returns_err_without_shutdown() {
        // Prepare connector with a mock transport that fails on start.
        let on_start_count = Arc::new(AtomicUsize::new(0));
        let on_shutdown_count = Arc::new(AtomicUsize::new(0));
        let transport = MockTransport::new(
            MockStartBehavior::Err(String::from("bind failed")),
            Arc::clone(&on_start_count),
            Arc::clone(&on_shutdown_count),
        );
        let mut connector = ClientConnector::new(Box::new(transport));
        let (tx, _rx) = mpsc::channel();

        // Start must propagate the error and leave no unjoined thread handle.
        let result = connector.start(tx);
        assert_eq!(result, Err(String::from("bind failed")));
        assert!(connector.thread_handle.is_none());
        assert_eq!(on_start_count.load(Ordering::SeqCst), 1);
        assert_eq!(on_shutdown_count.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn test_start_panic_in_on_start_returns_err() {
        // Prepare connector with a mock transport that panics during on_start().
        let on_start_count = Arc::new(AtomicUsize::new(0));
        let on_shutdown_count = Arc::new(AtomicUsize::new(0));
        let transport = MockTransport::new(
            MockStartBehavior::Panic,
            Arc::clone(&on_start_count),
            Arc::clone(&on_shutdown_count),
        );
        let mut connector = ClientConnector::new(Box::new(transport));
        let (tx, _rx) = mpsc::channel();

        // Start must catch unexpected thread termination without panicking or hanging.
        let result = connector.start(tx);
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .contains("terminated unexpectedly during startup")
        );
        assert!(connector.thread_handle.is_none());
        assert_eq!(on_start_count.load(Ordering::SeqCst), 1);
        assert_eq!(on_shutdown_count.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn test_start_double_start_returns_err() {
        // Start connector once normally.
        let on_start_count = Arc::new(AtomicUsize::new(0));
        let on_shutdown_count = Arc::new(AtomicUsize::new(0));
        let transport = MockTransport::new(
            MockStartBehavior::Ok,
            Arc::clone(&on_start_count),
            Arc::clone(&on_shutdown_count),
        );
        let mut connector = ClientConnector::new(Box::new(transport));
        let (tx, _rx) = mpsc::channel();
        assert!(connector.start(tx.clone()).is_ok());

        // Second start must be rejected without spawning another thread.
        let result = connector.start(tx);
        assert_eq!(result, Err(String::from("already started")));
        assert_eq!(on_start_count.load(Ordering::SeqCst), 1);

        // Original thread must remain cleanly stoppable.
        connector.stop();
        assert!(connector.thread_handle.is_none());
        assert_eq!(on_shutdown_count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn test_create_transport_udp_valid() {
        for (addr, port) in [("127.0.0.1", 7878), ("0.0.0.0", 9000)] {
            let cfg = TransportConfig::Udp {
                addr: addr.to_string(),
                port,
            };
            assert!(create_transport(&cfg).is_ok());
        }
    }

    #[test]
    fn test_create_transport_udp_invalid_ipv4() {
        for invalid_addr in ["localhost", "::1"] {
            let cfg = TransportConfig::Udp {
                addr: invalid_addr.to_string(),
                port: 7878,
            };
            let result = create_transport(&cfg);
            assert!(result.is_err());
            if let Err(err) = result {
                assert!(err.contains("Invalid IPv4 address"));
            }
        }
    }

    #[test]
    fn test_udp_transport_bind_success_and_conflict() {
        // Ephemeral bind succeeds and cleans up on shutdown.
        let transport = udp::UdpTransport::new(Ipv4Addr::LOCALHOST, 0);
        assert!(transport.on_start().is_ok());
        transport.on_shutdown();

        // Pre-bind a socket so the same endpoint fails with a bind error.
        let occupied = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let occupied_port = occupied.local_addr().unwrap().port();
        let conflict_transport = udp::UdpTransport::new(Ipv4Addr::LOCALHOST, occupied_port);
        let err = conflict_transport.on_start().unwrap_err();
        assert!(err.contains("Failed to bind UDP socket"));
    }
}
