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

use std::io::{BufRead, BufReader};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time;

// -----
// Test helpers.

// Test doubles.

/// Wrapper around mio::net::TcpStream that enforces a shared per-write byte budget for testing partial writes.
struct ThrottledTcpStream {
    inner: mio::net::TcpStream,
    write_budget: Arc<AtomicUsize>,
}

impl mio::event::Source for ThrottledTcpStream {
    fn register(
        &mut self,
        registry: &mio::Registry,
        token: mio::Token,
        interests: mio::Interest,
    ) -> io::Result<()> {
        self.inner.register(registry, token, interests)
    }

    fn reregister(
        &mut self,
        registry: &mio::Registry,
        token: mio::Token,
        interests: mio::Interest,
    ) -> io::Result<()> {
        self.inner.reregister(registry, token, interests)
    }

    fn deregister(&mut self, registry: &mio::Registry) -> io::Result<()> {
        self.inner.deregister(registry)
    }
}

impl Read for ThrottledTcpStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.inner.read(buf)
    }
}

impl Write for ThrottledTcpStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let budget = self.write_budget.load(Ordering::SeqCst);
        if budget == 0 {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "simulated write throttle",
            ));
        }
        let max_len = buf.len().min(budget);
        let written = self.inner.write(&buf[..max_len])?;
        if budget != usize::MAX {
            self.write_budget
                .store(budget.saturating_sub(written), Ordering::SeqCst);
        }
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Wrapper around mio::net::TcpListener producing ThrottledTcpStream instances.
struct ThrottledTcpAcceptor {
    listener: mio::net::TcpListener,
    write_budget: Arc<AtomicUsize>,
}

impl mio::event::Source for ThrottledTcpAcceptor {
    fn register(
        &mut self,
        registry: &mio::Registry,
        token: mio::Token,
        interests: mio::Interest,
    ) -> io::Result<()> {
        self.listener.register(registry, token, interests)
    }

    fn reregister(
        &mut self,
        registry: &mio::Registry,
        token: mio::Token,
        interests: mio::Interest,
    ) -> io::Result<()> {
        self.listener.reregister(registry, token, interests)
    }

    fn deregister(&mut self, registry: &mio::Registry) -> io::Result<()> {
        self.listener.deregister(registry)
    }
}

impl StreamAcceptor for ThrottledTcpAcceptor {
    type Stream = ThrottledTcpStream;

    fn accept(&self) -> io::Result<(Self::Stream, String)> {
        let (stream, peer_addr) = self.listener.accept()?;
        stream.set_nodelay(true)?;
        Ok((
            ThrottledTcpStream {
                inner: stream,
                write_budget: Arc::clone(&self.write_budget),
            },
            peer_addr.to_string(),
        ))
    }
}

// Setup & server lifecycle.

/// Initializes the test logger once across unit tests.
fn init_test_logger() {
    let _ = flexi_logger::Logger::try_with_str("trace")
        .unwrap()
        .log_to_stderr()
        .write_mode(flexi_logger::WriteMode::SupportCapture)
        .start();
}

/// Starts a StreamRuntime over a throttled loopback TCP listener with an optional connection limit.
fn start_runtime(
    max_connections: Option<usize>,
) -> (
    StreamRuntime<ThrottledTcpAcceptor>,
    Box<dyn TransportControl>,
    SocketAddr,
    Arc<AtomicUsize>,
) {
    let listener = mio::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
    let local_addr = listener.local_addr().unwrap();
    let write_budget = Arc::new(AtomicUsize::new(usize::MAX));
    let acceptor = ThrottledTcpAcceptor {
        listener,
        write_budget: Arc::clone(&write_budget),
    };
    let (runtime, control) = match max_connections {
        Some(limit) => StreamRuntime::start_with_limit(acceptor, limit).unwrap(),
        None => StreamRuntime::start(acceptor).unwrap(),
    };
    (runtime, control, local_addr, write_budget)
}

// Server drivers.

/// Polls until at least one inbound message is decoded or a stop command terminates polling.
fn poll_until_messages(runtime: &mut StreamRuntime<ThrottledTcpAcceptor>) -> Option<Vec<Message>> {
    let mut recv_msgs = Vec::new();
    loop {
        recv_msgs.clear();
        if !runtime.poll(&mut recv_msgs).unwrap() {
            return None;
        }
        if !recv_msgs.is_empty() {
            return Some(recv_msgs);
        }
    }
}

/// Enqueues outgoing messages and drives one poll cycle to process the command queue.
fn flush_send(
    runtime: &mut StreamRuntime<ThrottledTcpAcceptor>,
    control: &dyn TransportControl,
    msgs: Vec<Message>,
) {
    control.send_all(msgs).unwrap();
    let mut recv_msgs = Vec::new();
    assert!(runtime.poll(&mut recv_msgs).unwrap());
    assert!(recv_msgs.is_empty());
}

/// Polls until the runtime closes a connection (connection_count drops to `expected`) with a safety stop timer.
fn poll_until_connection_count(
    runtime: &mut StreamRuntime<ThrottledTcpAcceptor>,
    control: &Arc<dyn TransportControl>,
    expected: usize,
) {
    let cancelled = Arc::new(AtomicBool::new(false));
    let fired = Arc::new(AtomicBool::new(false));
    let cancelled_clone = Arc::clone(&cancelled);
    let fired_clone = Arc::clone(&fired);
    let control_clone = Arc::clone(control);
    let stopper = thread::spawn(move || {
        for _ in 0..100 {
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
    let mut reached = connection_count(runtime) == expected;
    while !reached {
        recv_msgs.clear();
        if !runtime.poll(&mut recv_msgs).unwrap() {
            break;
        }
        assert!(recv_msgs.is_empty());
        reached = connection_count(runtime) == expected;
    }
    cancelled.store(true, Ordering::SeqCst);
    stopper.join().unwrap();
    // If the timer raced and enqueued a Stop right before cancel, drain that single Stop command.
    if reached && fired.load(Ordering::SeqCst) {
        let mut drained = Vec::new();
        let _ = runtime.poll(&mut drained);
    }
    assert_eq!(connection_count(runtime), expected);
}

/// Polls until a newly accepted connection is read and rejected, returning connection_count to `expected`.
/// Also handles the case where accept and read happen across consecutive poll cycles.
fn poll_until_rejected(
    runtime: &mut StreamRuntime<ThrottledTcpAcceptor>,
    control: &Arc<dyn TransportControl>,
    expected: usize,
) {
    let mut recv_msgs = Vec::new();
    // First poll accepts the connection (and may or may not read its data depending on epoll timing).
    assert!(runtime.poll(&mut recv_msgs).unwrap());
    assert!(recv_msgs.is_empty());
    if connection_count(runtime) == expected {
        return;
    }
    // Subsequent poll reads the payload and closes the offending connection.
    poll_until_connection_count(runtime, control, expected);
}

// Server state inspection.

/// Returns the number of active connections tracked by the runtime.
fn connection_count(runtime: &StreamRuntime<ThrottledTcpAcceptor>) -> usize {
    runtime.connections.len()
}

/// Returns the connection token currently bound to the given client ID, if any.
fn bound_token(runtime: &StreamRuntime<ThrottledTcpAcceptor>, cid: u16) -> Option<mio::Token> {
    runtime.cid_to_token.get(&cid).copied()
}

/// Returns the number of queued unsent bytes for the given connection token, if present.
fn tx_buf_len(runtime: &StreamRuntime<ThrottledTcpAcceptor>, token: mio::Token) -> Option<usize> {
    runtime
        .connections
        .get(&token)
        .map(|conn| conn.tx_buf.len())
}

/// Returns whether WRITABLE interest is currently registered for the given connection token.
fn is_writable_registered(
    runtime: &StreamRuntime<ThrottledTcpAcceptor>,
    token: mio::Token,
) -> Option<bool> {
    runtime
        .connections
        .get(&token)
        .map(|conn| conn.writable_registered)
}

// Client I/O & assertions.

/// Connects a blocking loopback TCP client with a short read timeout and TCP_NODELAY enabled.
fn connect_client(addr: SocketAddr) -> TcpStream {
    let stream = TcpStream::connect(addr).unwrap();
    stream.set_nodelay(true).unwrap();
    stream
        .set_read_timeout(Some(time::Duration::from_millis(300)))
        .unwrap();
    stream
}

/// Encodes and writes a single LF-delimited protocol frame to the client stream.
fn send_frame(stream: &mut TcpStream, mtype: MessageType, mid: u8, cid: u16) {
    let msg = Message::new(mtype, mid, cid, None).unwrap();
    let frame = encode_frame(&msg).unwrap();
    stream.write_all(frame.as_bytes()).unwrap();
}

/// Reads a single LF-delimited message from a client stream, asserting EOF is not hit prematurely.
fn recv_frame(stream: &mut TcpStream) -> Message {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let n = reader.read_line(&mut line).unwrap();
    assert!(n > 0, "expected frame, got EOF");
    assert!(line.ends_with('\n'), "expected LF terminator");
    Message::from_str(&line[..line.len() - 1]).unwrap()
}

/// Asserts that the server closed the client connection (read returns EOF or connection reset).
fn assert_client_eof(stream: &mut TcpStream) {
    let mut buf = [0u8; 64];
    match stream.read(&mut buf) {
        Ok(0) => {}
        Ok(n) => panic!("expected EOF, read {} bytes: {:?}", n, &buf[..n]),
        Err(e) if matches!(e.kind(), io::ErrorKind::ConnectionReset | io::ErrorKind::BrokenPipe) => {}
        Err(e) => panic!("expected EOF or reset, got error: {:?}", e),
    }
}

/// Builds a message carrying a payload of the requested extra-value length for buffer overflow tests.
fn make_large_ok_message(mid: u8, cid: u16, value_len: usize) -> Message {
    let extras = vec![(String::from("pad"), "a".repeat(value_len))];
    Message::new(MessageType::Ok, mid, cid, Some(extras)).unwrap()
}

// -----
// Tests.

// Session lifecycle & protection.

#[test]
fn test_session_binding_and_protection() {
    init_test_logger();
    let (mut runtime, control, addr, _budget) = start_runtime(None);
    let control: Arc<dyn TransportControl> = Arc::from(control);
    let mut client_a = connect_client(addr);
    let cid_a = 1;
    let cid_unbound = 2;

    // Initial JOIN binds CID 1 to client A and enables response routing (including ERROR responses).
    send_frame(&mut client_a, MessageType::Join, 1, cid_a);
    let msgs = poll_until_messages(&mut runtime).unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].mtype, MessageType::Join);
    let token_a = bound_token(&runtime, cid_a).unwrap();

    let err_resp = Message::new(MessageType::Error, 1, cid_a, None).unwrap();
    flush_send(&mut runtime, control.as_ref(), vec![err_resp]);
    let received_err = recv_frame(&mut client_a);
    assert_eq!(received_err.mtype, MessageType::Error);
    assert_eq!(received_err.cid, cid_a);

    // Same connection can send subsequent JOIN, READY, DONE, and EXIT frames.
    for (mtype, mid) in [
        (MessageType::Join, 1),
        (MessageType::Ready, 2),
        (MessageType::Done, 3),
        (MessageType::Exit, 4),
    ] {
        send_frame(&mut client_a, mtype, mid, cid_a);
        let msgs = poll_until_messages(&mut runtime).unwrap();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].mtype, mtype);
        assert_eq!(msgs[0].mid, mid);
        assert_eq!(msgs[0].cid, cid_a);
        assert_eq!(bound_token(&runtime, cid_a), Some(token_a));
    }

    // Duplicate JOIN from a new connection closes the new connection and protects client A.
    let mut dup_join = connect_client(addr);
    send_frame(&mut dup_join, MessageType::Join, 5, cid_a);
    poll_until_rejected(&mut runtime, &control, 1);
    assert_client_eof(&mut dup_join);
    assert_eq!(bound_token(&runtime, cid_a), Some(token_a));
    assert_eq!(connection_count(&runtime), 1);

    // Unbound connection sending non-JOIN for an already-bound CID is rejected and closed.
    for spoof_type in [MessageType::Ready, MessageType::Done, MessageType::Exit] {
        let mut spoof = connect_client(addr);
        send_frame(&mut spoof, spoof_type, 6, cid_a);
        poll_until_rejected(&mut runtime, &control, 1);
        assert_client_eof(&mut spoof);
        assert_eq!(bound_token(&runtime, cid_a), Some(token_a));
        assert_eq!(connection_count(&runtime), 1);
    }

    // Unbound connection sending non-JOIN for an unbound CID is rejected and closed.
    for non_join_type in [MessageType::Ready, MessageType::Done, MessageType::Exit] {
        let mut unbound = connect_client(addr);
        send_frame(&mut unbound, non_join_type, 7, cid_unbound);
        poll_until_rejected(&mut runtime, &control, 1);
        assert_client_eof(&mut unbound);
        assert_eq!(bound_token(&runtime, cid_unbound), None);
        assert_eq!(connection_count(&runtime), 1);
    }

    // Bound connection sending a message with a mismatched CID is closed.
    let mut client_b = connect_client(addr);
    send_frame(&mut client_b, MessageType::Join, 1, cid_unbound);
    let msgs = poll_until_messages(&mut runtime).unwrap();
    assert_eq!(msgs.len(), 1);
    assert!(bound_token(&runtime, cid_unbound).is_some());

    send_frame(&mut client_b, MessageType::Ready, 8, cid_a);
    poll_until_connection_count(&mut runtime, &control, 1);
    assert_client_eof(&mut client_b);
    assert_eq!(bound_token(&runtime, cid_unbound), None);
    assert_eq!(bound_token(&runtime, cid_a), Some(token_a));

    // Confirm client A still receives responses.
    let ok_resp = Message::new(MessageType::Ok, 4, cid_a, None).unwrap();
    flush_send(&mut runtime, control.as_ref(), vec![ok_resp]);
    let received_ok = recv_frame(&mut client_a);
    assert_eq!(received_ok.mtype, MessageType::Ok);
    assert_eq!(received_ok.mid, 4);
    assert_eq!(received_ok.cid, cid_a);

    drop(runtime);
}

#[test]
fn test_eof_cleanup_allows_new_join_and_exit_keeps_connection_open() {
    init_test_logger();
    let (mut runtime, control, addr, _budget) = start_runtime(None);
    let control: Arc<dyn TransportControl> = Arc::from(control);

    // Connect, JOIN CID 1, then send EXIT and receive OK; connection must stay open.
    let mut client1 = connect_client(addr);
    send_frame(&mut client1, MessageType::Join, 1, 1);
    let msgs = poll_until_messages(&mut runtime).unwrap();
    assert_eq!(msgs.len(), 1);
    let token1 = bound_token(&runtime, 1).unwrap();

    send_frame(&mut client1, MessageType::Exit, 2, 1);
    let msgs = poll_until_messages(&mut runtime).unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].mtype, MessageType::Exit);

    let ok_resp = Message::new(MessageType::Ok, 2, 1, None).unwrap();
    flush_send(&mut runtime, control.as_ref(), vec![ok_resp]);
    let received = recv_frame(&mut client1);
    assert_eq!(received.mtype, MessageType::Ok);
    assert_eq!(connection_count(&runtime), 1);
    assert_eq!(bound_token(&runtime, 1), Some(token1));

    // Server must not have closed the socket after sending OK for EXIT.
    let mut peek_buf = [0u8; 8];
    let read_res = client1.read(&mut peek_buf);
    assert!(
        matches!(
            read_res,
            Err(ref e) if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock)
        ),
        "expected connection to remain open after EXIT OK, got {:?}",
        read_res
    );

    // Once client 1 closes, the runtime cleans up both maps and allows a new JOIN for CID 1.
    drop(client1);
    poll_until_connection_count(&mut runtime, &control, 0);
    assert_eq!(bound_token(&runtime, 1), None);

    let mut client2 = connect_client(addr);
    send_frame(&mut client2, MessageType::Join, 1, 1);
    let msgs = poll_until_messages(&mut runtime).unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].mtype, MessageType::Join);
    let token2 = bound_token(&runtime, 1).unwrap();
    assert_ne!(token1, token2);

    drop(runtime);
}

// Stream framing & write buffering.

#[test]
fn test_fragmented_and_coalesced_reads() {
    init_test_logger();
    let (mut runtime, control, addr, _budget) = start_runtime(None);
    let control: Arc<dyn TransportControl> = Arc::from(control);
    let mut client = connect_client(addr);

    // Send only the first half of a JOIN frame; no message should be emitted yet.
    let join_frame = encode_frame(&Message::new(MessageType::Join, 1, 1, None).unwrap()).unwrap();
    let (part1, part2) = join_frame.split_at(join_frame.len() / 2);
    client.write_all(part1.as_bytes()).unwrap();

    let control_clone = Arc::clone(&control);
    let waker = thread::spawn(move || {
        thread::sleep(time::Duration::from_millis(40));
        control_clone.stop();
    });
    let mut recv_msgs = Vec::new();
    // Drain the accept/partial read and stop cleanly without yielding a message.
    while runtime.poll(&mut recv_msgs).unwrap() {
        assert!(recv_msgs.is_empty());
    }
    waker.join().unwrap();
    assert_eq!(connection_count(&runtime), 1);
    assert_eq!(bound_token(&runtime, 1), None);

    // Send the remainder coalesced with a full READY frame and the prefix of a DONE frame.
    let ready_frame = encode_frame(&Message::new(MessageType::Ready, 2, 1, None).unwrap()).unwrap();
    let done_frame = encode_frame(&Message::new(MessageType::Done, 3, 1, None).unwrap()).unwrap();
    let (done_part1, done_part2) = done_frame.split_at(done_frame.len() / 2);
    let mut coalesced = String::new();
    coalesced.push_str(part2);
    coalesced.push_str(&ready_frame);
    coalesced.push_str(done_part1);
    client.write_all(coalesced.as_bytes()).unwrap();

    let msgs = poll_until_messages(&mut runtime).unwrap();
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0].mtype, MessageType::Join);
    assert_eq!(msgs[0].mid, 1);
    assert_eq!(msgs[0].cid, 1);
    assert_eq!(msgs[1].mtype, MessageType::Ready);
    assert_eq!(msgs[1].mid, 2);
    assert_eq!(msgs[1].cid, 1);
    assert!(bound_token(&runtime, 1).is_some());

    // Finish the trailing DONE frame.
    client.write_all(done_part2.as_bytes()).unwrap();
    let msgs = poll_until_messages(&mut runtime).unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].mtype, MessageType::Done);
    assert_eq!(msgs[0].mid, 3);
    assert_eq!(msgs[0].cid, 1);

    drop(runtime);
}

#[test]
fn test_partial_write_queues_and_flushes_on_writable() {
    init_test_logger();
    let (mut runtime, control, addr, write_budget) = start_runtime(None);
    let mut client = connect_client(addr);

    // Bind CID 1.
    send_frame(&mut client, MessageType::Join, 1, 1);
    let msgs = poll_until_messages(&mut runtime).unwrap();
    assert_eq!(msgs.len(), 1);
    let token = bound_token(&runtime, 1).unwrap();

    // Limit outbound write budget so only 5 bytes are written on the fast path.
    let resp = Message::new(MessageType::Joined, 1, 1, None).unwrap();
    let expected_frame = encode_frame(&resp).unwrap();
    assert!(expected_frame.len() > 5);
    write_budget.store(5, Ordering::SeqCst);

    flush_send(&mut runtime, control.as_ref(), vec![resp]);
    assert_eq!(tx_buf_len(&runtime, token), Some(expected_frame.len() - 5));
    assert_eq!(is_writable_registered(&runtime, token), Some(true));

    // Restore write budget before the next poll so the WRITABLE edge flushes the remainder.
    write_budget.store(usize::MAX, Ordering::SeqCst);
    let mut recv_msgs = Vec::new();
    assert!(runtime.poll(&mut recv_msgs).unwrap());
    assert!(recv_msgs.is_empty());
    assert_eq!(tx_buf_len(&runtime, token), Some(0));
    assert_eq!(is_writable_registered(&runtime, token), Some(false));

    let received = recv_frame(&mut client);
    assert_eq!(received.mtype, MessageType::Joined);
    assert_eq!(received.mid, 1);
    assert_eq!(received.cid, 1);

    drop(runtime);
}

// Error handling & guards.

#[test]
fn test_malformed_frames_close_offending_connection_only() {
    init_test_logger();
    let (mut runtime, control, addr, _budget) = start_runtime(None);
    let control: Arc<dyn TransportControl> = Arc::from(control);
    let mut healthy = connect_client(addr);

    // Bind CID 1 on a healthy connection.
    send_frame(&mut healthy, MessageType::Join, 1, 1);
    let msgs = poll_until_messages(&mut runtime).unwrap();
    assert_eq!(msgs.len(), 1);
    let healthy_token = bound_token(&runtime, 1).unwrap();

    // Test every malformed frame category followed by a trailing valid frame that must be discarded.
    let trailing = encode_frame(&Message::new(MessageType::Ready, 9, 2, None).unwrap()).unwrap();
    let too_long = vec![b'A'; 514];
    let invalid_utf8: &[u8] = &[0xFF, 0xFE, b'\n'];
    let crlf: &[u8] = b"JOIN@1:002\r\n";
    let empty_line: &[u8] = b"\n";
    let invalid_syntax: &[u8] = b"NOT_A_MESSAGE\n";

    for payload in [
        too_long.as_slice(),
        invalid_utf8,
        crlf,
        empty_line,
        invalid_syntax,
    ] {
        let mut bad = connect_client(addr);
        let mut bytes = payload.to_vec();
        bytes.extend_from_slice(trailing.as_bytes());
        bad.write_all(&bytes).unwrap();

        poll_until_rejected(&mut runtime, &control, 1);
        assert_client_eof(&mut bad);
        assert_eq!(bound_token(&runtime, 2), None);
        assert_eq!(bound_token(&runtime, 1), Some(healthy_token));
        assert_eq!(connection_count(&runtime), 1);
    }

    // Confirm the healthy connection continues exchanging messages normally.
    send_frame(&mut healthy, MessageType::Ready, 2, 1);
    let msgs = poll_until_messages(&mut runtime).unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].mtype, MessageType::Ready);
    assert_eq!(msgs[0].mid, 2);
    assert_eq!(msgs[0].cid, 1);

    let resp = Message::new(MessageType::Start, 2, 1, None).unwrap();
    flush_send(&mut runtime, control.as_ref(), vec![resp]);
    let received = recv_frame(&mut healthy);
    assert_eq!(received.mtype, MessageType::Start);
    assert_eq!(received.mid, 2);
    assert_eq!(received.cid, 1);

    drop(runtime);
}

#[test]
fn test_tx_buf_overflow_closes_slow_consumer() {
    init_test_logger();
    let (mut runtime, control, addr, write_budget) = start_runtime(None);
    let mut client = connect_client(addr);

    // Bind CID 1.
    send_frame(&mut client, MessageType::Join, 1, 1);
    let msgs = poll_until_messages(&mut runtime).unwrap();
    assert_eq!(msgs.len(), 1);
    assert!(bound_token(&runtime, 1).is_some());

    // Block all writes and enqueue more than TX_BUF_MAX_LEN (FRAME_LEN_MAX * 4 = 2052) bytes.
    write_budget.store(0, Ordering::SeqCst);
    let mut outgoing = Vec::new();
    for mid in 1..=6u8 {
        outgoing.push(make_large_ok_message(mid, 1, 450));
    }
    flush_send(&mut runtime, control.as_ref(), outgoing);

    assert_eq!(connection_count(&runtime), 0);
    assert_eq!(bound_token(&runtime, 1), None);
    assert_client_eof(&mut client);

    drop(runtime);
}

#[test]
fn test_max_connections_guard_rejects_excess_clients() {
    init_test_logger();
    let (mut runtime, _control, addr, _budget) = start_runtime(Some(2));

    // First two connections are accepted and bound normally.
    let mut client1 = connect_client(addr);
    send_frame(&mut client1, MessageType::Join, 1, 1);
    assert_eq!(poll_until_messages(&mut runtime).unwrap().len(), 1);

    let mut client2 = connect_client(addr);
    send_frame(&mut client2, MessageType::Join, 1, 2);
    assert_eq!(poll_until_messages(&mut runtime).unwrap().len(), 1);
    assert_eq!(connection_count(&runtime), 2);

    // Third connection exceeds max_connections and is closed immediately on accept.
    let mut client3 = connect_client(addr);
    let mut recv_msgs = Vec::new();
    assert!(runtime.poll(&mut recv_msgs).unwrap());
    assert!(recv_msgs.is_empty());
    assert_eq!(connection_count(&runtime), 2);
    assert_client_eof(&mut client3);

    // Existing connections remain unaffected.
    send_frame(&mut client1, MessageType::Ready, 2, 1);
    let msgs = poll_until_messages(&mut runtime).unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].cid, 1);

    drop(runtime);
}

// Shutdown control.

#[test]
fn test_send_before_stop_flushes_response_and_stops_immediately() {
    init_test_logger();
    let (mut runtime, control, addr, _budget) = start_runtime(None);
    let mut client = connect_client(addr);

    // Bind CID 1 via initial JOIN.
    send_frame(&mut client, MessageType::Join, 1, 1);
    let msgs = poll_until_messages(&mut runtime).unwrap();
    assert_eq!(msgs.len(), 1);

    // Enqueue Send immediately followed by Stop and verify a single poll flushes then stops.
    let resp = Message::new(MessageType::Joined, 1, 1, None).unwrap();
    control.send_all(vec![resp]).unwrap();
    control.stop();

    let mut recv_msgs = Vec::new();
    let keep_running = runtime.poll(&mut recv_msgs).unwrap();
    assert!(!keep_running);
    assert!(recv_msgs.is_empty());

    let received = recv_frame(&mut client);
    assert_eq!(received.mtype, MessageType::Joined);
    assert_eq!(received.mid, 1);
    assert_eq!(received.cid, 1);

    drop(runtime);
}
