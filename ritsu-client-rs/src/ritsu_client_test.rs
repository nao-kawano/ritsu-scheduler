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

use ritsu_message::MESSAGE_LEN_MAX;
use ritsu_message::framing::{DecodeStatus, StreamDecoder, encode_frame};

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{TcpListener, UdpSocket};
#[cfg(unix)]
use std::os::unix::net::UnixListener;
#[cfg(unix)]
use std::path::PathBuf;
use std::str;
#[cfg(unix)]
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

// -----
// Test helpers.

// Logger and temporary directory setup.

/// Initializes the test logger once across unit tests.
fn init_test_logger() {
    let _ = flexi_logger::Logger::try_with_str("trace")
        .unwrap()
        .log_to_stderr()
        .write_mode(flexi_logger::WriteMode::SupportCapture)
        .start();
}

#[cfg(unix)]
static NEXT_TEMP_DIR_ID: AtomicU64 = AtomicU64::new(0);

/// RAII guard for a short temporary directory that is automatically deleted on drop.
#[cfg(unix)]
struct TempDir {
    path: PathBuf,
}

#[cfg(unix)]
impl TempDir {
    /// Creates a unique short directory under the OS temp directory so socket paths stay below `sun_path` limits.
    fn new(prefix: &str) -> Self {
        let seq = NEXT_TEMP_DIR_ID.fetch_add(1, Ordering::Relaxed);
        let dir_name = format!("{}-{}-{}", prefix, std::process::id(), seq);
        let path = std::env::temp_dir().join(dir_name);
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    /// Returns a child path inside the temporary directory.
    fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

#[cfg(unix)]
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

// In-memory mock transport for RitsuClient contract tests.

/// Captured arguments of one `ClientTransport::send_request` invocation.
struct RecordedCall {
    request: Message,
    timeout_sec: f64,
    retry_count: u32,
}

/// Scripted `ClientTransport` mock requiring no sockets, threads, or sleeps.
struct MockTransport {
    outcomes: VecDeque<SendOutcome>,
    calls: Arc<Mutex<Vec<RecordedCall>>>,
}

impl ClientTransport for MockTransport {
    fn send_request(
        &mut self,
        request: &Message,
        timeout_sec: f64,
        retry_count: u32,
    ) -> SendOutcome {
        self.calls.lock().unwrap().push(RecordedCall {
            request: request.clone(),
            timeout_sec,
            retry_count,
        });
        self.outcomes
            .pop_front()
            .expect("MockTransport received more calls than scripted outcomes")
    }
}

/// Builds a connected `RitsuClient` backed by a `MockTransport`.
fn connected_client_with_mock(
    config: RitsuClientConfig,
    outcomes: Vec<SendOutcome>,
) -> (RitsuClient, Arc<Mutex<Vec<RecordedCall>>>) {
    let endpoint = RitsuEndpoint::udp("127.0.0.1", 7878);
    let mut client = RitsuClient::new_with_config(endpoint, 5, config);
    let calls = Arc::new(Mutex::new(Vec::new()));
    let mock = MockTransport {
        outcomes: outcomes.into(),
        calls: Arc::clone(&calls),
    };
    client.transport = Some(Box::new(mock));
    client.connected = true;
    (client, calls)
}

/// Builds a response message matching a `MockTransport` test scenario.
fn make_response(mtype: MessageType, mid: u8, cid: u16) -> Message {
    Message::new(mtype, mid, cid, None).unwrap()
}

// Declarative mock responders for real-transport lifecycle smoke tests.

/// Builds a protocol reply matching the incoming request's IDs (adding `version` for `Joined`).
fn build_reply(mtype: MessageType, mid: u8, cid: u16) -> Message {
    let extras = if mtype == MessageType::Joined {
        Some(vec![("version".to_string(), PROTOCOL_VERSION.to_string())])
    } else {
        None
    };
    Message::new(mtype, mid, cid, extras).unwrap()
}

/// Spawns a UDP responder that replies sequentially with `replies` and records received requests.
fn spawn_udp_responder(
    sock: UdpSocket,
    replies: Vec<MessageType>,
) -> (Arc<Mutex<Vec<Message>>>, JoinHandle<()>) {
    sock.set_read_timeout(Some(Duration::from_millis(500)))
        .unwrap();
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let recorded_clone = Arc::clone(&recorded);

    let handle = thread::spawn(move || {
        let mut buf = [0u8; MESSAGE_LEN_MAX];
        for reply_type in replies {
            let (size, addr) = sock.recv_from(&mut buf).unwrap();
            let req = Message::from_str(str::from_utf8(&buf[..size]).unwrap()).unwrap();
            let resp = build_reply(reply_type, req.mid, req.cid);
            recorded_clone.lock().unwrap().push(req);
            sock.send_to(resp.to_str().unwrap().as_bytes(), addr)
                .unwrap();
        }
    });

    (recorded, handle)
}

/// Runs a sequential LF-framed responder over an accepted stream socket.
fn run_stream_responder<S: Read + Write>(
    mut stream: S,
    replies: Vec<MessageType>,
    recorded: Arc<Mutex<Vec<Message>>>,
) {
    let mut decoder = StreamDecoder::new();
    let mut buf = [0u8; 1024];

    for reply_type in replies {
        let req = loop {
            let n = stream.read(&mut buf).unwrap();
            assert!(n > 0, "unexpected EOF on mock stream responder");
            let (consumed, status) = decoder.decode_step(&buf[..n]);
            assert_eq!(consumed, n, "unexpected trailing bytes in request frame");
            if let DecodeStatus::Message(msg) = status.unwrap() {
                break msg;
            }
        };
        let resp = build_reply(reply_type, req.mid, req.cid);
        recorded.lock().unwrap().push(req);
        let frame = encode_frame(&resp).unwrap();
        stream.write_all(frame.as_bytes()).unwrap();
        stream.flush().unwrap();
    }
}

/// Spawns a single-connection TCP responder that replays `replies`.
fn spawn_tcp_responder(
    listener: TcpListener,
    replies: Vec<MessageType>,
) -> (Arc<Mutex<Vec<Message>>>, JoinHandle<()>) {
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let recorded_clone = Arc::clone(&recorded);
    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();
        run_stream_responder(stream, replies, recorded_clone);
    });
    (recorded, handle)
}

/// Spawns a single-connection UDS responder that replays `replies`.
#[cfg(unix)]
fn spawn_uds_responder(
    listener: UnixListener,
    replies: Vec<MessageType>,
) -> (Arc<Mutex<Vec<Message>>>, JoinHandle<()>) {
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let recorded_clone = Arc::clone(&recorded);
    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();
        run_stream_responder(stream, replies, recorded_clone);
    });
    (recorded, handle)
}

/// Returns an unused loopback port by binding and immediately dropping an ephemeral TCP listener.
fn unused_tcp_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

/// Executes the standard 6-step client lifecycle and verifies all recorded requests and final state.
fn assert_client_lifecycle(
    mut client: RitsuClient,
    recorded: &Arc<Mutex<Vec<Message>>>,
    server: JoinHandle<()>,
) {
    // Join.
    assert!(client.join());
    assert!(client.is_connected());
    assert!(client.startup);

    // Ready (startup) switches `startup` to false, followed by Done.
    let first_start = client.wait_next();
    assert_eq!(first_start.mtype, MessageType::Start);
    assert!(!client.startup);
    let first_done = client.notify_done();
    assert_eq!(first_done.mtype, MessageType::Ok);

    // Ready (running), followed by Done.
    let second_start = client.wait_next();
    assert_eq!(second_start.mtype, MessageType::Start);
    let second_done = client.notify_done();
    assert_eq!(second_done.mtype, MessageType::Ok);

    // Exit.
    client.exit();
    server.join().unwrap();

    // Verify disconnected state and exact request sequence.
    assert!(!client.is_connected());
    assert!(client.transport.is_none());
    let reqs = recorded.lock().unwrap();
    assert_eq!(reqs.len(), 6);
    assert_eq!(reqs[0].mtype, MessageType::Join);
    assert_eq!(reqs[0].get_extra("version").unwrap(), "1");
    assert_eq!(reqs[1].mtype, MessageType::Ready);
    assert_eq!(reqs[2].mtype, MessageType::Done);
    assert_eq!(reqs[3].mtype, MessageType::Ready);
    assert_eq!(reqs[4].mtype, MessageType::Done);
    assert_eq!(reqs[5].mtype, MessageType::Exit);
}

// -----
// Tests.

// Join API tests.

#[test]
fn test_join_success_and_already_joined_skip() {
    init_test_logger();

    // Setup UDP responder expecting only one Join.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let (recorded, server) = spawn_udp_responder(sock, vec![MessageType::Joined]);
    let mut client = RitsuClient::new(RitsuEndpoint::udp("127.0.0.1", port), 1, 0.1, 1.0);

    // First join succeeds; second join is skipped while already connected.
    assert!(client.join());
    assert!(client.join());
    server.join().unwrap();

    assert!(client.connected);
    assert!(client.startup);
    let reqs = recorded.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].mtype, MessageType::Join);
    assert_eq!(reqs[0].get_extra("version").unwrap(), "1");
}

#[test]
fn test_join_rejected_releases_transport() {
    init_test_logger();

    // Setup TCP responder rejecting Join with Error.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (_recorded, server) = spawn_tcp_responder(listener, vec![MessageType::Error]);
    let mut client = RitsuClient::new(RitsuEndpoint::tcp("127.0.0.1", port), 1, 0.1, 1.0);

    let joined = client.join();
    server.join().unwrap();

    assert!(!joined);
    assert!(!client.connected);
    assert!(client.transport.is_none());
}

#[test]
fn test_join_connect_failure_leaves_disconnected() {
    init_test_logger();

    let port = unused_tcp_port();
    let endpoint = RitsuEndpoint::tcp("127.0.0.1", port);
    let mut config = RitsuClientConfig::for_endpoint(&endpoint, 0.1, 1.0);
    config.timeout_sec_join = 0.2;
    let mut client = RitsuClient::new_with_config(endpoint, 1, config);

    let joined = client.join();

    assert!(!joined);
    assert!(!client.connected);
    assert!(client.transport.is_none());
}

// Wait Next API tests.

#[test]
fn test_wait_next_uses_startup_then_running_config() {
    init_test_logger();

    // Configure distinct startup and running timeouts/retries.
    let endpoint = RitsuEndpoint::udp("127.0.0.1", 7878);
    let mut config = RitsuClientConfig::for_endpoint(&endpoint, 0.5, 10.0);
    config.timeout_sec_ready_startup = 4.0;
    config.retry_count_ready_startup = 7;
    config.timeout_sec_ready = 1.2;
    config.retry_count_ready = 3;
    let (mut client, calls) = connected_client_with_mock(
        config,
        vec![
            SendOutcome::Response(make_response(MessageType::Start, 1, 5)),
            SendOutcome::Response(make_response(MessageType::Start, 2, 5)),
        ],
    );

    // First call uses startup config; second call uses running config.
    let first = client.wait_next();
    assert!(!client.startup);
    let second = client.wait_next();

    assert_eq!(first.mtype, MessageType::Start);
    assert_eq!(second.mtype, MessageType::Start);
    let recorded = calls.lock().unwrap();
    assert_eq!(recorded.len(), 2);
    assert_eq!(recorded[0].request.mtype, MessageType::Ready);
    assert_eq!(recorded[0].timeout_sec, 4.0);
    assert_eq!(recorded[0].retry_count, 7);
    assert_eq!(recorded[1].request.mtype, MessageType::Ready);
    assert_eq!(recorded[1].timeout_sec, 1.2);
    assert_eq!(recorded[1].retry_count, 3);
}

#[test]
fn test_wait_next_returns_start_skip_late_and_error() {
    init_test_logger();

    let expected_types = [
        MessageType::Start,
        MessageType::Skip,
        MessageType::Late,
        MessageType::Error,
    ];
    let outcomes = expected_types
        .iter()
        .enumerate()
        .map(|(i, &mtype)| SendOutcome::Response(make_response(mtype, (i + 1) as u8, 5)))
        .collect();
    let config = RitsuClientConfig::for_endpoint(&RitsuEndpoint::udp("127.0.0.1", 7878), 0.1, 1.0);
    let (mut client, _calls) = connected_client_with_mock(config, outcomes);

    for expected in expected_types {
        let resp = client.wait_next();
        assert_eq!(resp.mtype, expected);
        assert!(client.connected);
        assert!(!client.startup);
    }
}

#[test]
#[should_panic]
fn test_wait_next_panics_when_disconnected() {
    init_test_logger();

    let mut client = RitsuClient::new(RitsuEndpoint::udp("127.0.0.1", 7878), 0, 0.1, 1.0);
    let _ = client.wait_next();
}

// Notify Done API tests.

#[test]
fn test_notify_done_uses_done_config_and_returns_ok() {
    init_test_logger();

    let endpoint = RitsuEndpoint::udp("127.0.0.1", 7878);
    let mut config = RitsuClientConfig::for_endpoint(&endpoint, 0.1, 1.0);
    config.timeout_sec_done = 0.25;
    config.retry_count_done = 4;
    let (mut client, calls) = connected_client_with_mock(
        config,
        vec![SendOutcome::Response(make_response(MessageType::Ok, 1, 5))],
    );

    let resp = client.notify_done();

    assert_eq!(resp.mtype, MessageType::Ok);
    let recorded = calls.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].request.mtype, MessageType::Done);
    assert_eq!(recorded[0].timeout_sec, 0.25);
    assert_eq!(recorded[0].retry_count, 4);
}

#[test]
#[should_panic]
fn test_notify_done_panics_when_disconnected() {
    init_test_logger();

    let mut client = RitsuClient::new(RitsuEndpoint::udp("127.0.0.1", 7878), 0, 0.1, 1.0);
    let _ = client.notify_done();
}

// Exit API tests.

#[test]
fn test_exit_sends_exit_and_releases_transport() {
    init_test_logger();

    let endpoint = RitsuEndpoint::udp("127.0.0.1", 7878);
    let mut config = RitsuClientConfig::for_endpoint(&endpoint, 0.1, 1.0);
    config.timeout_sec_exit = 0.35;
    config.retry_count_exit = 6;
    let (mut client, calls) = connected_client_with_mock(
        config,
        vec![SendOutcome::Response(make_response(MessageType::Ok, 1, 5))],
    );

    client.exit();

    assert!(!client.connected);
    assert!(client.transport.is_none());
    let recorded = calls.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].request.mtype, MessageType::Exit);
    assert_eq!(recorded[0].timeout_sec, 0.35);
    assert_eq!(recorded[0].retry_count, 6);
}

#[test]
fn test_exit_noop_when_disconnected() {
    init_test_logger();

    let mut client = RitsuClient::new(RitsuEndpoint::udp("127.0.0.1", 7878), 0, 0.1, 1.0);
    client.exit();

    assert!(!client.connected);
    assert!(client.transport.is_none());
}

#[test]
fn test_exit_releases_transport_even_on_failure() {
    init_test_logger();

    let config = RitsuClientConfig::for_endpoint(&RitsuEndpoint::udp("127.0.0.1", 7878), 0.1, 1.0);
    let (mut client, calls) = connected_client_with_mock(
        config,
        vec![SendOutcome::Failed {
            close_transport: false,
        }],
    );

    client.exit();

    assert!(!client.connected);
    assert!(client.transport.is_none());
    assert_eq!(calls.lock().unwrap().len(), 1);
}

// Protocol state and transport failure handling tests.

#[test]
fn test_message_id_wraps_from_0_to_9() {
    init_test_logger();

    let outcomes = (0..12)
        .map(|_| SendOutcome::Response(make_response(MessageType::Start, 0, 5)))
        .collect();
    let config = RitsuClientConfig::for_endpoint(&RitsuEndpoint::udp("127.0.0.1", 7878), 0.1, 1.0);
    let (mut client, calls) = connected_client_with_mock(config, outcomes);

    for _ in 0..12 {
        let _ = client.wait_next();
    }

    let mids: Vec<u8> = calls
        .lock()
        .unwrap()
        .iter()
        .map(|c| c.request.mid)
        .collect();
    assert_eq!(mids, vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 0, 1, 2]);
}

#[test]
fn test_server_error_response_keeps_connection_and_sends_exit() {
    init_test_logger();

    let config = RitsuClientConfig::for_endpoint(&RitsuEndpoint::tcp("127.0.0.1", 7878), 0.1, 1.0);
    let server_error = Message::new(
        MessageType::Error,
        1,
        5,
        Some(vec![("reason".to_string(), "Shutdown".to_string())]),
    )
    .unwrap();
    let (mut client, calls) = connected_client_with_mock(
        config,
        vec![
            SendOutcome::Response(server_error),
            SendOutcome::Response(make_response(MessageType::Ok, 2, 5)),
        ],
    );

    // Server-sent ERROR keeps connection open so subsequent exit() sends EXIT.
    let resp = client.wait_next();
    assert_eq!(resp.mtype, MessageType::Error);
    assert_eq!(resp.get_extra("reason").unwrap(), "Shutdown");
    assert!(client.is_connected());

    client.exit();
    assert!(!client.is_connected());
    assert!(client.transport.is_none());
    let recorded = calls.lock().unwrap();
    assert_eq!(recorded.len(), 2);
    assert_eq!(recorded[0].request.mtype, MessageType::Ready);
    assert_eq!(recorded[1].request.mtype, MessageType::Exit);
}

#[test]
fn test_transport_failure_keeps_connection_when_close_false() {
    init_test_logger();

    let config = RitsuClientConfig::for_endpoint(&RitsuEndpoint::udp("127.0.0.1", 7878), 0.1, 1.0);
    let (mut client, _calls) = connected_client_with_mock(
        config,
        vec![SendOutcome::Failed {
            close_transport: false,
        }],
    );

    let resp = client.wait_next();

    assert_eq!(resp.mtype, MessageType::Error);
    assert!(client.is_connected());
    assert!(client.transport.is_some());
}

#[test]
fn test_transport_failure_closes_connection_when_close_true() {
    init_test_logger();

    let config = RitsuClientConfig::for_endpoint(&RitsuEndpoint::tcp("127.0.0.1", 7878), 0.1, 1.0);
    let (mut client, calls) = connected_client_with_mock(
        config,
        vec![SendOutcome::Failed {
            close_transport: true,
        }],
    );

    // Failure closes transport immediately; subsequent exit() sends nothing.
    let resp = client.wait_next();
    assert_eq!(resp.mtype, MessageType::Error);
    assert!(!client.is_connected());
    assert!(client.transport.is_none());

    client.exit();
    assert!(!client.is_connected());
    assert_eq!(calls.lock().unwrap().len(), 1);
}

// Transport lifecycle smoke tests.

#[test]
fn test_udp_client_lifecycle() {
    init_test_logger();

    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let (recorded, server) = spawn_udp_responder(
        sock,
        vec![
            MessageType::Joined,
            MessageType::Start,
            MessageType::Ok,
            MessageType::Start,
            MessageType::Ok,
            MessageType::Ok,
        ],
    );
    let client = RitsuClient::new(RitsuEndpoint::udp("127.0.0.1", port), 1, 0.1, 1.0);

    assert_client_lifecycle(client, &recorded, server);
}

#[test]
fn test_tcp_client_lifecycle() {
    init_test_logger();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (recorded, server) = spawn_tcp_responder(
        listener,
        vec![
            MessageType::Joined,
            MessageType::Start,
            MessageType::Ok,
            MessageType::Start,
            MessageType::Ok,
            MessageType::Ok,
        ],
    );
    let client = RitsuClient::new(RitsuEndpoint::tcp("127.0.0.1", port), 7, 0.1, 1.0);

    assert_client_lifecycle(client, &recorded, server);
}

#[cfg(unix)]
#[test]
fn test_uds_client_lifecycle() {
    init_test_logger();

    let dir = TempDir::new("rt-cli-uds");
    let sock_path = dir.join("s.sock");
    let listener = UnixListener::bind(&sock_path).unwrap();
    let (recorded, server) = spawn_uds_responder(
        listener,
        vec![
            MessageType::Joined,
            MessageType::Start,
            MessageType::Ok,
            MessageType::Start,
            MessageType::Ok,
            MessageType::Ok,
        ],
    );
    let client = RitsuClient::new(RitsuEndpoint::uds(&sock_path), 3, 0.1, 1.0);

    assert_client_lifecycle(client, &recorded, server);
}
