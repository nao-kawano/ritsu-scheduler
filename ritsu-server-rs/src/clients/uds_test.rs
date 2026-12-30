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

use ritsu_message::MessageType;
use ritsu_message::framing::encode_frame;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixListener as StdUnixListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time;

// -----
// Test helpers.

// Setup & server lifecycle.

static NEXT_TEMP_DIR_ID: AtomicU64 = AtomicU64::new(0);

/// RAII guard for a short temporary directory that is automatically deleted on drop.
struct TempDir {
    path: PathBuf,
}

impl TempDir {
    /// Creates a unique short directory under the OS temp directory so socket paths stay below `sun_path` limits.
    fn new(prefix: &str) -> Self {
        let seq = NEXT_TEMP_DIR_ID.fetch_add(1, Ordering::Relaxed);
        let dir_name = format!("{}-{}-{}", prefix, std::process::id(), seq);
        let path = std::env::temp_dir().join(dir_name);
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    /// Returns a child path inside the temporary directory.
    fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Initializes the test logger once across unit tests.
fn init_test_logger() {
    let _ = flexi_logger::Logger::try_with_str("trace")
        .unwrap()
        .log_to_stderr()
        .write_mode(flexi_logger::WriteMode::SupportCapture)
        .start();
}

/// Starts a UDS transport inside a unique temporary directory and returns its guard, path, transport, and control handle.
fn start_uds_transport() -> (TempDir, PathBuf, UdsTransport, Box<dyn TransportControl>) {
    let dir = TempDir::new("rt-uds");
    let sock_path = dir.join("s.sock");
    let mut transport = UdsTransport::new(sock_path.clone());
    let control = transport.on_start().unwrap();
    (dir, sock_path, transport, control)
}

// Server drivers.

/// Polls until at least one inbound message is decoded or a stop command terminates polling.
fn poll_until_messages(transport: &mut UdsTransport) -> Option<Vec<Message>> {
    let mut recv_msgs = Vec::new();
    loop {
        recv_msgs.clear();
        if !transport.poll(&mut recv_msgs).unwrap() {
            return None;
        }
        if !recv_msgs.is_empty() {
            return Some(recv_msgs);
        }
    }
}

/// Enqueues outgoing messages and drives one poll cycle to flush them over UDS.
fn flush_send(transport: &mut UdsTransport, control: &dyn TransportControl, msgs: Vec<Message>) {
    control.send_all(msgs).unwrap();
    let mut recv_msgs = Vec::new();
    assert!(transport.poll(&mut recv_msgs).unwrap());
    assert!(recv_msgs.is_empty());
}

/// Polls the transport until `rejected` observes EOF or connection reset, using a bounded stop timer.
fn poll_until_client_closed(
    transport: &mut UdsTransport,
    control: &Arc<dyn TransportControl>,
    rejected: &mut UnixStream,
) {
    rejected
        .set_read_timeout(Some(time::Duration::from_millis(20)))
        .unwrap();

    let cancelled = Arc::new(AtomicBool::new(false));
    let fired = Arc::new(AtomicBool::new(false));
    let cancelled_clone = Arc::clone(&cancelled);
    let fired_clone = Arc::clone(&fired);
    let control_clone = Arc::clone(control);
    let stopper = thread::spawn(move || {
        for _ in 0..150 {
            if cancelled_clone.load(Ordering::SeqCst) {
                return;
            }
            thread::sleep(time::Duration::from_millis(2));
        }
        if !cancelled_clone.load(Ordering::SeqCst) {
            fired_clone.store(true, Ordering::SeqCst);
            control_clone.stop();
        }
    });

    let mut recv_msgs = Vec::new();
    let mut buf = [0u8; 64];
    let mut closed = false;
    while !closed {
        recv_msgs.clear();
        if !transport.poll(&mut recv_msgs).unwrap() {
            break;
        }
        assert!(recv_msgs.is_empty());
        match rejected.read(&mut buf) {
            Ok(0) => closed = true,
            Ok(n) => panic!("expected EOF, read {} bytes: {:?}", n, &buf[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::ConnectionReset | io::ErrorKind::BrokenPipe
                ) =>
            {
                closed = true;
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) => {}
            Err(e) => panic!("expected EOF or reset, got error: {:?}", e),
        }
    }

    cancelled.store(true, Ordering::SeqCst);
    stopper.join().unwrap();
    // If the timer raced and enqueued a Stop right before cancel, drain that single Stop command.
    if closed && fired.load(Ordering::SeqCst) {
        let mut drained = Vec::new();
        let _ = transport.poll(&mut drained);
    }
    assert!(closed, "expected rejected connection to be closed");
}

// Client I/O & assertions.

/// Connects a blocking Unix domain socket client with a short read timeout.
fn connect_client(path: &Path) -> UnixStream {
    let stream = UnixStream::connect(path).unwrap();
    stream
        .set_read_timeout(Some(time::Duration::from_millis(300)))
        .unwrap();
    stream
}

/// Encodes and sends a single LF-delimited protocol frame over UDS.
fn send_frame(stream: &mut UnixStream, mtype: MessageType, mid: u8, cid: u16) {
    let msg = Message::new(mtype, mid, cid, None).unwrap();
    let frame = encode_frame(&msg).unwrap();
    stream.write_all(frame.as_bytes()).unwrap();
}

/// Reads a single LF-delimited message from a client stream.
fn recv_frame(stream: &mut UnixStream) -> Message {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let n = reader.read_line(&mut line).unwrap();
    assert!(n > 0, "expected frame, got EOF");
    assert!(line.ends_with('\n'), "expected LF terminator");
    Message::from_str(&line[..line.len() - 1]).unwrap()
}

/// Asserts that the server closed the client connection.
fn assert_client_eof(stream: &mut UnixStream) {
    let mut buf = [0u8; 64];
    match stream.read(&mut buf) {
        Ok(0) => {}
        Ok(n) => panic!("expected EOF, read {} bytes: {:?}", n, &buf[..n]),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::ConnectionReset | io::ErrorKind::BrokenPipe
            ) => {}
        Err(e) => panic!("expected EOF or reset, got error: {:?}", e),
    }
}

// -----
// Tests.

// Acceptor behavior.

#[test]
fn test_uds_acceptor_accepts_unnamed_peer() {
    let dir = TempDir::new("rt-uds-acc");
    let sock_path = dir.join("s.sock");
    let listener = mio::net::UnixListener::bind(&sock_path).unwrap();
    let acceptor = UdsAcceptor { listener };
    let _client = connect_client(&sock_path);

    // Retry briefly until the local connection becomes acceptable on the non-blocking listener.
    let mut accepted = None;
    for _ in 0..50 {
        match acceptor.accept() {
            Ok(pair) => {
                accepted = Some(pair);
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(time::Duration::from_millis(2));
            }
            Err(e) => panic!("unexpected accept error: {:?}", e),
        }
    }
    let (_stream, peer_label) = accepted.expect("expected accepted UDS connection");
    assert_eq!(peer_label, "uds(unnamed)");
}

// End-to-end transport scenarios.

#[test]
fn test_uds_full_exchange_and_shutdown() {
    init_test_logger();
    let (_dir, sock_path, mut transport, control) = start_uds_transport();
    assert!(sock_path.exists());
    let mut client = connect_client(&sock_path);
    let cid = 1;

    // JOIN binds the session and receives JOINED.
    send_frame(&mut client, MessageType::Join, 1, cid);
    let msgs = poll_until_messages(&mut transport).unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].mtype, MessageType::Join);

    let joined = Message::new(MessageType::Joined, 1, cid, None).unwrap();
    flush_send(&mut transport, control.as_ref(), vec![joined]);
    let received = recv_frame(&mut client);
    assert_eq!(received.mtype, MessageType::Joined);
    assert_eq!(received.mid, 1);
    assert_eq!(received.cid, cid);

    // Exchange READY -> START -> DONE -> OK -> EXIT -> OK.
    for (req_type, req_mid, resp_type) in [
        (MessageType::Ready, 2, MessageType::Start),
        (MessageType::Done, 3, MessageType::Ok),
        (MessageType::Exit, 4, MessageType::Ok),
    ] {
        send_frame(&mut client, req_type, req_mid, cid);
        let msgs = poll_until_messages(&mut transport).unwrap();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].mtype, req_type);
        assert_eq!(msgs[0].mid, req_mid);
        assert_eq!(msgs[0].cid, cid);

        let resp = Message::new(resp_type, req_mid, cid, None).unwrap();
        flush_send(&mut transport, control.as_ref(), vec![resp]);
        let received = recv_frame(&mut client);
        assert_eq!(received.mtype, resp_type);
        assert_eq!(received.mid, req_mid);
        assert_eq!(received.cid, cid);
    }

    // Connection stays open after EXIT -> OK until the client or server shuts down.
    let mut peek_buf = [0u8; 8];
    let read_res = client.read(&mut peek_buf);
    assert!(
        matches!(
            read_res,
            Err(ref e) if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock)
        ),
        "expected connection to remain open after EXIT OK, got {:?}",
        read_res
    );

    // Shutdown drops runtime state, closes accepted client streams, and unlinks the socket file.
    transport.on_shutdown();
    assert!(transport.runtime.is_none());
    assert!(transport.bound_path.is_none());
    assert_client_eof(&mut client);
    assert!(!sock_path.exists());
}

#[test]
fn test_uds_multiple_clients_isolated_and_duplicate_join_rejected() {
    init_test_logger();
    let (_dir, sock_path, mut transport, control) = start_uds_transport();
    let control: Arc<dyn TransportControl> = Arc::from(control);
    let mut client_a = connect_client(&sock_path);
    let mut client_b = connect_client(&sock_path);

    send_frame(&mut client_a, MessageType::Join, 1, 1);
    assert_eq!(poll_until_messages(&mut transport).unwrap().len(), 1);
    send_frame(&mut client_b, MessageType::Join, 1, 2);
    assert_eq!(poll_until_messages(&mut transport).unwrap().len(), 1);

    // Duplicate JOIN for CID 1 from an intruder is closed without disrupting client A or B.
    let mut intruder = connect_client(&sock_path);
    send_frame(&mut intruder, MessageType::Join, 2, 1);
    poll_until_client_closed(&mut transport, &control, &mut intruder);

    // Responses are routed independently to each legitimate client socket.
    let resp_a = Message::new(MessageType::Joined, 1, 1, None).unwrap();
    let resp_b = Message::new(MessageType::Joined, 1, 2, None).unwrap();
    flush_send(&mut transport, control.as_ref(), vec![resp_a, resp_b]);

    let received_a = recv_frame(&mut client_a);
    assert_eq!(received_a.mtype, MessageType::Joined);
    assert_eq!(received_a.cid, 1);
    let received_b = recv_frame(&mut client_b);
    assert_eq!(received_b.mtype, MessageType::Joined);
    assert_eq!(received_b.cid, 2);

    // Confirm both legitimate clients can continue sending messages after intruder rejection.
    send_frame(&mut client_a, MessageType::Ready, 3, 1);
    let msgs = poll_until_messages(&mut transport).unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].cid, 1);
    assert_eq!(msgs[0].mid, 3);

    send_frame(&mut client_b, MessageType::Ready, 4, 2);
    let msgs = poll_until_messages(&mut transport).unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].cid, 2);
    assert_eq!(msgs[0].mid, 4);

    transport.on_shutdown();
}

#[test]
fn test_uds_fragmented_coalesced_malformed_and_send_before_stop() {
    init_test_logger();
    let (_dir, sock_path, mut transport, control) = start_uds_transport();
    let control: Arc<dyn TransportControl> = Arc::from(control);
    let mut client = connect_client(&sock_path);

    // Coalesce JOIN and the prefix of READY into a single UDS write.
    let join = encode_frame(&Message::new(MessageType::Join, 1, 1, None).unwrap()).unwrap();
    let ready = encode_frame(&Message::new(MessageType::Ready, 2, 1, None).unwrap()).unwrap();
    let (ready_part1, ready_part2) = ready.split_at(ready.len() / 2);
    let mut first_chunk = String::new();
    first_chunk.push_str(&join);
    first_chunk.push_str(ready_part1);
    client.write_all(first_chunk.as_bytes()).unwrap();

    let msgs = poll_until_messages(&mut transport).unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].mtype, MessageType::Join);

    client.write_all(ready_part2.as_bytes()).unwrap();
    let msgs = poll_until_messages(&mut transport).unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].mtype, MessageType::Ready);

    // Malformed CRLF frame on a separate connection triggers immediate disconnect.
    let mut bad_client = connect_client(&sock_path);
    bad_client.write_all(b"JOIN@1:002\r\n").unwrap();
    poll_until_client_closed(&mut transport, &control, &mut bad_client);

    // Send followed immediately by Stop flushes the frame and exits the poll loop.
    let resp = Message::new(MessageType::Start, 2, 1, None).unwrap();
    control.send_all(vec![resp]).unwrap();
    control.stop();

    let mut recv_msgs = Vec::new();
    let keep_running = transport.poll(&mut recv_msgs).unwrap();
    assert!(!keep_running);
    assert!(recv_msgs.is_empty());

    let received = recv_frame(&mut client);
    assert_eq!(received.mtype, MessageType::Start);
    assert_eq!(received.mid, 2);
    assert_eq!(received.cid, 1);

    transport.on_shutdown();
}

// UDS-specific path & stale socket guards.

#[test]
fn test_uds_stale_socket_removed_and_bound() {
    init_test_logger();
    let dir = TempDir::new("rt-uds-stale");
    let sock_path = dir.join("stale.sock");

    // Leave a dead socket file behind with no active listener.
    let old_listener = StdUnixListener::bind(&sock_path).unwrap();
    drop(old_listener);
    assert!(sock_path.exists());

    // Starting UdsTransport removes the stale socket, binds cleanly, and accepts clients.
    let mut transport = UdsTransport::new(sock_path.clone());
    let _control = transport.on_start().unwrap();
    assert!(sock_path.exists());

    let mut client = connect_client(&sock_path);
    send_frame(&mut client, MessageType::Join, 1, 1);
    let msgs = poll_until_messages(&mut transport).unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].mtype, MessageType::Join);
    assert_eq!(msgs[0].cid, 1);

    transport.on_shutdown();
    assert!(!sock_path.exists());
}

#[test]
fn test_uds_active_socket_not_removed_and_fails() {
    init_test_logger();
    let dir = TempDir::new("rt-uds-active");
    let sock_path = dir.join("active.sock");
    let active_listener = StdUnixListener::bind(&sock_path).unwrap();

    // Starting against an actively listening socket fails without removing it.
    let mut transport = UdsTransport::new(sock_path.clone());
    let err = match transport.on_start() {
        Ok(_) => panic!("expected error for active UDS socket"),
        Err(e) => e,
    };
    assert!(err.contains("already in use"));
    assert!(sock_path.exists());

    // Calling on_shutdown() on a failed transport must not unlink another process's socket.
    transport.on_shutdown();
    assert!(sock_path.exists());

    // Confirm the original listener is still reachable.
    let _client = connect_client(&sock_path);
    assert!(active_listener.accept().is_ok());
}

#[test]
fn test_uds_non_socket_entries_not_removed_and_fail() {
    init_test_logger();
    let dir = TempDir::new("rt-uds-nonsock");

    // Regular file.
    let regular_file = dir.join("regular.txt");
    fs::write(&regular_file, b"keep-me").unwrap();
    let mut file_transport = UdsTransport::new(regular_file.clone());
    let err = match file_transport.on_start() {
        Ok(_) => panic!("expected error for regular file"),
        Err(e) => e,
    };
    assert!(err.contains("not a socket"));
    assert_eq!(fs::read(&regular_file).unwrap(), b"keep-me");

    // Directory.
    let subdir = dir.join("subdir");
    fs::create_dir(&subdir).unwrap();
    let mut dir_transport = UdsTransport::new(subdir.clone());
    let err = match dir_transport.on_start() {
        Ok(_) => panic!("expected error for directory"),
        Err(e) => e,
    };
    assert!(err.contains("not a socket"));
    assert!(subdir.is_dir());

    // Symlink to regular file.
    let symlink_file = dir.join("link-to-file");
    std::os::unix::fs::symlink(&regular_file, &symlink_file).unwrap();
    let mut sym_transport = UdsTransport::new(symlink_file.clone());
    let err = match sym_transport.on_start() {
        Ok(_) => panic!("expected error for symlink to regular file"),
        Err(e) => e,
    };
    assert!(err.contains("not a socket"));
    assert!(
        fs::symlink_metadata(&symlink_file)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read(&regular_file).unwrap(), b"keep-me");

    // Dangling symlink.
    let dangling = dir.join("dangling-link");
    std::os::unix::fs::symlink(dir.join("missing.sock"), &dangling).unwrap();
    let mut dangling_transport = UdsTransport::new(dangling.clone());
    let err = match dangling_transport.on_start() {
        Ok(_) => panic!("expected error for dangling symlink"),
        Err(e) => e,
    };
    assert!(err.contains("not a socket"));
    assert!(
        fs::symlink_metadata(&dangling)
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

#[test]
fn test_uds_invalid_paths_rejected() {
    init_test_logger();

    // Empty and whitespace-only paths.
    for empty_path in ["", "   "] {
        let mut transport = UdsTransport::new(PathBuf::from(empty_path));
        let err = match transport.on_start() {
            Ok(_) => panic!("expected error for empty path {:?}", empty_path),
            Err(e) => e,
        };
        assert!(err.contains("must not be empty"));
    }

    // Path exceeding the OS sun_path limit.
    let overlong = format!("/tmp/{}.sock", "a".repeat(120));
    let mut transport = UdsTransport::new(PathBuf::from(overlong));
    let err = match transport.on_start() {
        Ok(_) => panic!("expected error for overlong UDS path"),
        Err(e) => e,
    };
    assert!(err.contains("Invalid UDS socket path"));
}
