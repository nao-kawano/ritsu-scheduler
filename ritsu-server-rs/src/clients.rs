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
//! Client Connector engine, transport traits, and internal command queue.
//!

#[allow(unused_imports)]
use log::{debug, error, info, trace, warn};

use ritsu_config::TransportConfig;
use ritsu_message::Message;

pub(crate) mod stream;
pub mod tcp;
pub mod udp;
#[cfg(unix)]
pub mod uds;

use crate::event::Event;

use std::collections::VecDeque;
use std::net::Ipv4Addr;
#[cfg(unix)]
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time;

/* -------------------------------------------------------------------------- */

/// Parses an IPv4 address string for socket binding.
fn parse_ipv4(addr: &str) -> Result<Ipv4Addr, String> {
    addr.parse()
        .map_err(|e| format!("Invalid IPv4 address '{}': {}", addr, e))
}

/* -------------------------------------------------------------------------- */

/// Control interface held by the main thread (ClientConnector) to send messages and stop the transport thread.
pub trait TransportControl: Send + Sync {
    /// Enqueues outgoing messages to be delivered by the transport thread.
    fn send_all(&self, msgs: Vec<Message>) -> Result<(), String>;
    /// Signals the transport thread to stop after processing preceding commands.
    fn stop(&self);
}

/// Transport owned exclusively by the transport worker thread.
pub trait ClientTransport: Send {
    /// Called when the connector starts (within the transport thread).
    fn on_start(&mut self) -> Result<Box<dyn TransportControl>, String>;
    /// Called when the connector stops (within the transport thread).
    fn on_shutdown(&mut self);
    /// Polls for I/O readiness, processes queued commands, and appends decoded inbound messages to `recv_msgs`.
    /// Returns `Ok(true)` to continue, or `Ok(false)` when a stop command is processed.
    fn poll(&mut self, recv_msgs: &mut Vec<Message>) -> Result<bool, String>;
}

/// Creates a concrete ClientTransport instance from the given transport configuration.
pub fn create_transport(config: &TransportConfig) -> Result<Box<dyn ClientTransport>, String> {
    match config {
        TransportConfig::Udp { addr, port } => {
            let ipv4 = parse_ipv4(addr)?;
            Ok(Box::new(udp::UdpTransport::new(ipv4, *port)))
        }
        TransportConfig::Tcp { addr, port } => {
            let ipv4 = parse_ipv4(addr)?;
            Ok(Box::new(tcp::TcpTransport::new(ipv4, *port)))
        }
        TransportConfig::Uds { path } => {
            #[cfg(unix)]
            {
                Ok(Box::new(uds::UdsTransport::new(PathBuf::from(path))))
            }
            #[cfg(not(unix))]
            {
                let _ = path;
                Err(String::from(
                    "UDS transport is only supported on Unix platforms",
                ))
            }
        }
    }
}

/* -------------------------------------------------------------------------- */

/// Internal command passed from the main thread to the transport thread via a FIFO queue.
pub(crate) enum TransportCommand {
    Send(Vec<Message>),
    Stop,
}

/// Main-thread sender end of the command channel, backed by a shared FIFO queue and a mio::Waker.
pub(crate) struct CommandSender {
    queue: Arc<Mutex<VecDeque<TransportCommand>>>,
    waker: Arc<mio::Waker>,
}

impl TransportControl for CommandSender {
    fn send_all(&self, msgs: Vec<Message>) -> Result<(), String> {
        {
            let mut queue = self.queue.lock().unwrap();
            queue.push_back(TransportCommand::Send(msgs));
        }
        self.waker
            .wake()
            .map_err(|e| format!("failed to wake transport thread: {}", e))
    }

    fn stop(&self) {
        {
            let mut queue = self.queue.lock().unwrap();
            queue.push_back(TransportCommand::Stop);
        }
        if let Err(e) = self.waker.wake() {
            error!("failed to wake transport thread on stop: {:?}", e);
        }
    }
}

/// Transport-thread receiver end of the command channel paired with a CommandSender.
pub(crate) struct CommandReceiver {
    queue: Arc<Mutex<VecDeque<TransportCommand>>>,
    /// Keeps the underlying mio::Waker handle (e.g., eventfd on Linux) alive until the transport
    /// thread drops this receiver, preventing dropped senders from cancelling pending wakeups.
    _waker: Arc<mio::Waker>,
}

impl CommandReceiver {
    /// Receives the next queued command in FIFO order without blocking, if any.
    pub(crate) fn try_recv(&self) -> Option<TransportCommand> {
        self.queue.lock().unwrap().pop_front()
    }
}

/// Creates a paired command sender and receiver registered with the given mio registry.
pub(crate) fn create_command_channel(
    registry: &mio::Registry,
    token: mio::Token,
) -> Result<(CommandSender, CommandReceiver), String> {
    let waker = Arc::new(
        mio::Waker::new(registry, token)
            .map_err(|e| format!("Failed to create transport waker: {}", e))?,
    );
    let queue = Arc::new(Mutex::new(VecDeque::new()));
    let sender = CommandSender {
        queue: Arc::clone(&queue),
        waker: Arc::clone(&waker),
    };
    let receiver = CommandReceiver {
        queue,
        _waker: waker,
    };
    Ok((sender, receiver))
}

/* -------------------------------------------------------------------------- */

/// Common engine for client connection management.
pub struct ClientConnector {
    transport: Option<Box<dyn ClientTransport>>,
    control: Option<Box<dyn TransportControl>>,
    thread_handle: Option<thread::JoinHandle<()>>,
}

impl ClientConnector {
    /// Constructor.
    pub fn new(transport: Box<dyn ClientTransport>) -> Self {
        ClientConnector {
            transport: Some(transport),
            control: None,
            thread_handle: None,
        }
    }

    /// Starts the transport thread and waits for transport initialization to complete.
    pub fn start(&mut self, tx_channel: mpsc::Sender<Event>) -> Result<(), String> {
        // Prevent double start while a transport thread is already running.
        if self.thread_handle.is_some() {
            return Err(String::from("already started"));
        }
        let mut transport = self
            .transport
            .take()
            .ok_or_else(|| String::from("transport already consumed"))?;

        info!("starting");

        // Prepare startup synchronization channel.
        let (tx_ready, rx_ready) = mpsc::channel::<Result<Box<dyn TransportControl>, String>>();

        // Spawn transport thread and run transport lifecycle within the thread.
        let handle = thread::spawn(move || {
            debug!("transport thread started");

            // Initialize transport and send its control handle back to the main thread.
            let control = match transport.on_start() {
                Ok(control) => control,
                Err(e) => {
                    debug!("failed to start transport: {}", e);
                    let _ = tx_ready.send(Err(e));
                    return;
                }
            };
            if tx_ready.send(Ok(control)).is_err() {
                transport.on_shutdown();
                return;
            }

            // Poll loop.
            let mut recv_msgs = Vec::new();
            'transport_loop: loop {
                recv_msgs.clear();
                // Poll transport and exit loop on stop command or unrecoverable error.
                let keep_running = match transport.poll(&mut recv_msgs) {
                    Ok(keep_running) => keep_running,
                    Err(e) => {
                        error!("transport poll error: {}", e);
                        // TODO: handle error/reconnect.
                        break;
                    }
                };
                if !keep_running {
                    break;
                }
                // Skip forwarding when this poll cycle produced no inbound messages.
                if recv_msgs.is_empty() {
                    continue;
                }
                // Forward decoded inbound messages to the event manager.
                for msg in recv_msgs.drain(..) {
                    trace!(
                        "<RECV> CID:{:03} MID:{} ({:?})",
                        msg.cid, msg.mid, msg.mtype
                    );
                    let now = time::Instant::now();
                    if let Err(e) = tx_channel.send(Event::ClientMsg(msg, now)) {
                        error!("failed to send event to manager: {:?}", e);
                        break 'transport_loop;
                    }
                }
            }

            // Cleanup.
            transport.on_shutdown();
            debug!("transport thread stopped");
        });

        // Wait for startup result from the transport thread.
        match rx_ready.recv() {
            Ok(Ok(control)) => {
                self.control = Some(control);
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
                    "transport thread terminated unexpectedly during startup",
                ))
            }
        }
    }

    /// Stops the transport thread after draining preceding queued commands.
    pub fn stop(&mut self) {
        if let Some(handle) = self.thread_handle.take() {
            info!("stop requested");
            // Keep the control handle alive until the transport thread exits so the waker fd stays registered.
            if let Some(control) = self.control.as_ref() {
                control.stop();
            }
            handle.join().unwrap();
            self.control = None;
            info!("stopped");
        } else {
            warn!("not started");
        }
    }

    /// Sends responses to clients.
    pub fn send_responses(&self, msgs: Vec<Message>) {
        if msgs.is_empty() {
            return;
        }
        let Some(control) = self.control.as_ref() else {
            warn!("not started");
            return;
        };
        for msg in &msgs {
            trace!(
                "<SEND> CID:{:03} MID:{} ({:?})",
                msg.cid, msg.mid, msg.mtype
            );
        }
        if let Err(e) = control.send_all(msgs) {
            error!("failed to send responses: {}", e);
        }
    }
}

/* -------------------------------------------------------------------------- */

#[cfg(test)]
mod tests {
    use super::*;
    use ritsu_message::MessageType;
    use std::sync::Condvar;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Configures how MockTransport behaves during on_start().
    enum MockStartBehavior {
        Ok,
        Err(String),
        Panic,
    }

    /// Shared command state backing MockControl and MockTransport.
    struct MockQueueState {
        stopped: bool,
        sent_count: usize,
    }

    /// Mock control handle that wakes MockTransport via a Condvar.
    struct MockControl {
        state: Arc<(Mutex<MockQueueState>, Condvar)>,
    }

    impl TransportControl for MockControl {
        fn send_all(&self, msgs: Vec<Message>) -> Result<(), String> {
            let (lock, cvar) = &*self.state;
            {
                let mut state = lock.lock().unwrap();
                state.sent_count += msgs.len();
            }
            cvar.notify_one();
            Ok(())
        }

        fn stop(&self) {
            let (lock, cvar) = &*self.state;
            {
                let mut state = lock.lock().unwrap();
                state.stopped = true;
            }
            cvar.notify_one();
        }
    }

    /// Mock transport for verifying ClientConnector startup synchronization and lifecycle.
    struct MockTransport {
        behavior: MockStartBehavior,
        on_start_count: Arc<AtomicUsize>,
        on_shutdown_count: Arc<AtomicUsize>,
        state: Arc<(Mutex<MockQueueState>, Condvar)>,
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
                state: Arc::new((
                    Mutex::new(MockQueueState {
                        stopped: false,
                        sent_count: 0,
                    }),
                    Condvar::new(),
                )),
            }
        }
    }

    impl ClientTransport for MockTransport {
        fn on_start(&mut self) -> Result<Box<dyn TransportControl>, String> {
            self.on_start_count.fetch_add(1, Ordering::SeqCst);
            match &self.behavior {
                MockStartBehavior::Ok => Ok(Box::new(MockControl {
                    state: Arc::clone(&self.state),
                })),
                MockStartBehavior::Err(msg) => Err(msg.clone()),
                MockStartBehavior::Panic => panic!("simulated panic in transport on_start"),
            }
        }

        fn on_shutdown(&mut self) {
            self.on_shutdown_count.fetch_add(1, Ordering::SeqCst);
        }

        fn poll(&mut self, _recv_msgs: &mut Vec<Message>) -> Result<bool, String> {
            let (lock, cvar) = &*self.state;
            let mut state = lock.lock().unwrap();
            while !state.stopped {
                state = cvar.wait(state).unwrap();
            }
            Ok(false)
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
        assert!(connector.control.is_some());
        assert!(connector.thread_handle.is_some());
        assert_eq!(on_start_count.load(Ordering::SeqCst), 1);
        assert_eq!(on_shutdown_count.load(Ordering::SeqCst), 0);

        // Stop connector and verify cleanup completed.
        connector.stop();
        assert!(connector.control.is_none());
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

        // Start must propagate the error and leave no control handle or unjoined thread.
        let result = connector.start(tx);
        assert_eq!(result, Err(String::from("bind failed")));
        assert!(connector.control.is_none());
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
        assert!(connector.control.is_none());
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
        assert!(connector.control.is_none());
        assert!(connector.thread_handle.is_none());
        assert_eq!(on_shutdown_count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn test_command_channel_send_then_stop_ordering() {
        let mut poll = mio::Poll::new().unwrap();
        let mut events = mio::Events::with_capacity(4);
        let waker_token = mio::Token(42);
        let (sender, receiver) = create_command_channel(poll.registry(), waker_token).unwrap();

        // Enqueue Send followed immediately by Stop.
        let msg = Message::new(MessageType::Ok, 7, 1, None).unwrap();
        sender.send_all(vec![msg.clone()]).unwrap();
        sender.stop();

        // Poll must wake immediately with the registered waker token.
        poll.poll(&mut events, Some(time::Duration::from_millis(200)))
            .unwrap();
        assert!(events.iter().any(|event| event.token() == waker_token));

        // Commands must be received in FIFO order: Send before Stop.
        match receiver.try_recv() {
            Some(TransportCommand::Send(msgs)) => {
                assert_eq!(msgs.len(), 1);
                assert_eq!(msgs[0].mtype, msg.mtype);
                assert_eq!(msgs[0].mid, msg.mid);
                assert_eq!(msgs[0].cid, msg.cid);
            }
            _ => panic!("expected TransportCommand::Send first"),
        }
        assert!(matches!(receiver.try_recv(), Some(TransportCommand::Stop)));
        assert!(receiver.try_recv().is_none());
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
    fn test_create_transport_tcp_valid() {
        for (addr, port) in [("127.0.0.1", 7878), ("0.0.0.0", 9000)] {
            let cfg = TransportConfig::Tcp {
                addr: addr.to_string(),
                port,
            };
            assert!(create_transport(&cfg).is_ok());
        }
    }

    #[test]
    fn test_create_transport_tcp_invalid_ipv4() {
        for invalid_addr in ["localhost", "::1"] {
            let cfg = TransportConfig::Tcp {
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

    #[cfg(unix)]
    #[test]
    fn test_create_transport_uds_valid() {
        let uds_cfg = TransportConfig::Uds {
            path: "/tmp/ritsu.sock".to_string(),
        };
        assert!(create_transport(&uds_cfg).is_ok());
    }

    #[cfg(not(unix))]
    #[test]
    fn test_create_transport_uds_unsupported_platform() {
        let uds_cfg = TransportConfig::Uds {
            path: "/tmp/ritsu.sock".to_string(),
        };
        let uds_result = create_transport(&uds_cfg);
        assert!(uds_result.is_err());
        if let Err(err) = uds_result {
            assert!(err.contains("UDS transport is only supported on Unix platforms"));
        }
    }

    #[test]
    fn test_udp_transport_bind_success_and_conflict() {
        // Ephemeral bind succeeds and cleans up on shutdown.
        let mut transport = udp::UdpTransport::new(Ipv4Addr::LOCALHOST, 0);
        assert!(transport.on_start().is_ok());
        transport.on_shutdown();

        // Pre-bind a socket so the same endpoint fails with a bind error.
        let occupied = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let occupied_port = occupied.local_addr().unwrap().port();
        let mut conflict_transport = udp::UdpTransport::new(Ipv4Addr::LOCALHOST, occupied_port);
        let err = match conflict_transport.on_start() {
            Ok(_) => panic!("expected bind conflict error"),
            Err(e) => e,
        };
        assert!(err.contains("Failed to bind UDP socket"));
    }

    #[test]
    fn test_tcp_transport_bind_success_and_conflict() {
        // Ephemeral bind succeeds and cleans up on shutdown.
        let mut transport = tcp::TcpTransport::new(Ipv4Addr::LOCALHOST, 0);
        assert!(transport.on_start().is_ok());
        transport.on_shutdown();

        // Pre-bind a listener so the same endpoint fails with a bind error.
        let occupied = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let occupied_port = occupied.local_addr().unwrap().port();
        let mut conflict_transport = tcp::TcpTransport::new(Ipv4Addr::LOCALHOST, occupied_port);
        let err = match conflict_transport.on_start() {
            Ok(_) => panic!("expected bind conflict error"),
            Err(e) => e,
        };
        assert!(err.contains("Failed to bind TCP listener"));
    }

    #[cfg(unix)]
    #[test]
    fn test_uds_transport_bind_success_and_conflict() {
        struct TempDir(PathBuf);

        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let dir_path = std::env::temp_dir().join(format!("rt-cli-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir_path);
        std::fs::create_dir_all(&dir_path).unwrap();
        let _guard = TempDir(dir_path.clone());
        let sock_path = dir_path.join("s.sock");

        // Bind succeeds, creates the socket file, and removes it on shutdown.
        let mut transport = uds::UdsTransport::new(sock_path.clone());
        assert!(transport.on_start().is_ok());
        assert!(sock_path.exists());
        transport.on_shutdown();
        assert!(!sock_path.exists());

        // Pre-bind an active listener so starting at the same path fails without deleting it.
        let _occupied = std::os::unix::net::UnixListener::bind(&sock_path).unwrap();
        let mut conflict_transport = uds::UdsTransport::new(sock_path.clone());
        let err = match conflict_transport.on_start() {
            Ok(_) => panic!("expected bind conflict error"),
            Err(e) => e,
        };
        assert!(err.contains("already in use"));
        assert!(sock_path.exists());
    }
}
