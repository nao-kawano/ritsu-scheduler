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
//! Shared mio-based stream runtime for reliable, LF-delimited transports (TCP, UDS, etc.).
//!

#[allow(unused_imports)]
use log::{debug, error, info, trace, warn};

use ritsu_message::framing::{DecodeStatus, FRAME_LEN_MAX, StreamDecoder, encode_frame};
use ritsu_message::{Message, MessageType};

use super::{CommandReceiver, TransportCommand, TransportControl, create_command_channel};

use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Write};

#[cfg(test)]
#[path = "stream_test.rs"]
mod stream_test;

/* -------------------------------------------------------------------------- */

const LISTENER_TOKEN: mio::Token = mio::Token(0);
const WAKER_TOKEN: mio::Token = mio::Token(1);
const FIRST_CONN_TOKEN: usize = 2;
const EVENTS_CAPACITY: usize = 64;
const READ_BUF_SIZE: usize = 1024;

/// Maximum number of concurrent stream connections accepted by the runtime.
pub(crate) const MAX_CONNECTIONS: usize = 1024;
/// Maximum number of unsent bytes buffered per connection (4 full-length frames) before closing it as a slow consumer.
pub(crate) const TX_BUF_MAX_LEN: usize = FRAME_LEN_MAX * 4;

/// Abstraction over a non-blocking stream listener so TCP, UDS, and future transports share the runtime.
pub(crate) trait StreamAcceptor: mio::event::Source + Send {
    /// Concrete non-blocking stream type produced on accept.
    type Stream: mio::event::Source + Read + Write + Send;

    /// Accepts one pending connection and returns the stream together with a peer label for logging.
    /// Returns `io::ErrorKind::WouldBlock` when no pending connections remain.
    fn accept(&self) -> io::Result<(Self::Stream, String)>;
}

/* -------------------------------------------------------------------------- */

/// Per-connection state tracked while a client stream is open.
struct Connection<S> {
    stream: S,
    peer_label: String,
    decoder: StreamDecoder,
    cid: Option<u16>,
    tx_buf: VecDeque<u8>,
    writable_registered: bool,
}

/// Snapshot of readiness flags for a single client connection event.
#[derive(Clone, Copy)]
struct ReadyConnEvent {
    token: mio::Token,
    readable: bool,
    writable: bool,
}

/// Active I/O and session state owned exclusively by the transport thread while started.
pub(crate) struct StreamRuntime<A: StreamAcceptor> {
    poll: mio::Poll,
    events: mio::Events,
    ready_events: Vec<ReadyConnEvent>,
    acceptor: A,
    cmd_rx: CommandReceiver,
    connections: HashMap<mio::Token, Connection<A::Stream>>,
    cid_to_token: HashMap<u16, mio::Token>,
    next_token: usize,
    max_connections: usize,
}

impl<A: StreamAcceptor> StreamRuntime<A> {
    /// Registers the acceptor and waker command channel, returning an active runtime and its control handle.
    pub(crate) fn start(acceptor: A) -> Result<(Self, Box<dyn TransportControl>), String> {
        Self::start_with_limit(acceptor, MAX_CONNECTIONS)
    }

    /// Registers the acceptor and waker command channel with an explicit concurrent connection limit.
    fn start_with_limit(
        mut acceptor: A,
        max_connections: usize,
    ) -> Result<(Self, Box<dyn TransportControl>), String> {
        let poll = mio::Poll::new().map_err(|e| format!("Failed to create mio Poll: {}", e))?;
        poll.registry()
            .register(&mut acceptor, LISTENER_TOKEN, mio::Interest::READABLE)
            .map_err(|e| format!("Failed to register stream listener: {}", e))?;
        let (control, cmd_rx) = create_command_channel(poll.registry(), WAKER_TOKEN)?;

        let runtime = Self {
            poll,
            events: mio::Events::with_capacity(EVENTS_CAPACITY),
            ready_events: Vec::with_capacity(EVENTS_CAPACITY),
            acceptor,
            cmd_rx,
            connections: HashMap::new(),
            cid_to_token: HashMap::new(),
            next_token: FIRST_CONN_TOKEN,
            max_connections,
        };
        Ok((runtime, Box::new(control)))
    }

    /// Polls for I/O readiness, processes queued commands, accepts clients, and services ready streams.
    /// Returns `Ok(true)` to continue, or `Ok(false)` when a Stop command is processed.
    pub(crate) fn poll(&mut self, recv_msgs: &mut Vec<Message>) -> Result<bool, String> {
        // Wait for listener, connection, or command wakeup readiness.
        match self.poll.poll(&mut self.events, None) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::Interrupted => return Ok(true),
            Err(e) => return Err(format!("poll error: {:?}", e)),
        }

        // Collect readiness flags from the current event batch before mutating connection state.
        self.ready_events.clear();
        let mut listener_readable = false;
        let mut waker_triggered = false;
        for event in self.events.iter() {
            match event.token() {
                LISTENER_TOKEN => listener_readable = true,
                WAKER_TOKEN => waker_triggered = true,
                token => {
                    self.ready_events.push(ReadyConnEvent {
                        token,
                        readable: event.is_readable() || event.is_read_closed() || event.is_error(),
                        writable: event.is_writable() || event.is_write_closed(),
                    });
                }
            }
        }

        // Process queued commands first so Stop terminates promptly after flushing preceding Sends.
        if waker_triggered {
            while let Some(cmd) = self.cmd_rx.try_recv() {
                match cmd {
                    TransportCommand::Send(msgs) => self.send_messages(msgs),
                    TransportCommand::Stop => {
                        // Preceding Send commands have already been processed in FIFO order;
                        // abort remaining events and notify the caller to terminate the loop.
                        return Ok(false);
                    }
                }
            }
        }

        // Accept all pending incoming connections.
        if listener_readable {
            self.accept_connections();
        }

        // Flush pending writes and drain incoming reads for each ready connection.
        for idx in 0..self.ready_events.len() {
            let ev = self.ready_events[idx];
            if ev.writable {
                self.flush_connection_write(ev.token);
            }
            if ev.readable {
                self.drain_connection_read(ev.token, recv_msgs);
            }
        }

        Ok(true)
    }

    /// Allocates the next unused mio::Token outside the reserved listener and waker tokens.
    fn allocate_token(&mut self) -> mio::Token {
        loop {
            let candidate = self.next_token;
            self.next_token = self.next_token.wrapping_add(1);
            if candidate < FIRST_CONN_TOKEN {
                continue;
            }
            let token = mio::Token(candidate);
            if !self.connections.contains_key(&token) {
                return token;
            }
        }
    }

    /// Accepts all currently queued connections until WouldBlock.
    fn accept_connections(&mut self) {
        loop {
            match self.acceptor.accept() {
                Ok((mut stream, peer_label)) => {
                    if self.connections.len() >= self.max_connections {
                        warn!(
                            "max connections ({}) reached, rejecting connection from {}",
                            self.max_connections, peer_label
                        );
                        drop(stream);
                        continue;
                    }
                    let token = self.allocate_token();
                    if let Err(e) =
                        self.poll
                            .registry()
                            .register(&mut stream, token, mio::Interest::READABLE)
                    {
                        warn!("failed to register connection from {}: {:?}", peer_label, e);
                        continue;
                    }
                    debug!("accepted connection {:?} from {}", token, peer_label);
                    self.connections.insert(
                        token,
                        Connection {
                            stream,
                            peer_label,
                            decoder: StreamDecoder::new(),
                            cid: None,
                            tx_buf: VecDeque::new(),
                            writable_registered: false,
                        },
                    );
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::ConnectionReset
                            | io::ErrorKind::ConnectionAborted
                            | io::ErrorKind::BrokenPipe
                            | io::ErrorKind::NotConnected
                    ) =>
                {
                    warn!("transient accept error (ignored): {:?}", e);
                    continue;
                }
                Err(e) => {
                    // Break on persistent errors (e.g., EMFILE/ENFILE) to avoid a busy loop.
                    warn!("accept error: {:?}", e);
                    break;
                }
            }
        }
    }

    /// Drains all currently readable bytes from a connection until WouldBlock, EOF, or error.
    fn drain_connection_read(&mut self, token: mio::Token, recv_msgs: &mut Vec<Message>) {
        let Some(conn) = self.connections.get_mut(&token) else {
            return;
        };
        if !Self::read_connection(conn, token, &mut self.cid_to_token, recv_msgs) {
            self.close_connection(token);
        }
    }

    /// Reads from a single connection until WouldBlock, decoding frames and validating session ownership.
    /// Returns false when the connection must be closed due to EOF, I/O error, malformed frame, or session violation.
    fn read_connection(
        conn: &mut Connection<A::Stream>,
        token: mio::Token,
        cid_to_token: &mut HashMap<u16, mio::Token>,
        recv_msgs: &mut Vec<Message>,
    ) -> bool {
        let mut read_buf = [0u8; READ_BUF_SIZE];
        loop {
            match conn.stream.read(&mut read_buf) {
                Ok(0) => {
                    debug!("connection closed by peer: {}", conn.peer_label);
                    return false;
                }
                Ok(n) => {
                    if !Self::process_read_bytes(
                        conn,
                        token,
                        cid_to_token,
                        &read_buf[..n],
                        recv_msgs,
                    ) {
                        return false;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return true,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    warn!("read error from {}: {:?}", conn.peer_label, e);
                    return false;
                }
            }
        }
    }

    /// Incrementally decodes received bytes into messages and validates session ownership.
    /// Returns false when the connection must be closed due to a malformed frame or session violation.
    fn process_read_bytes(
        conn: &mut Connection<A::Stream>,
        token: mio::Token,
        cid_to_token: &mut HashMap<u16, mio::Token>,
        data: &[u8],
        recv_msgs: &mut Vec<Message>,
    ) -> bool {
        let mut offset = 0;
        while offset < data.len() {
            let (consumed, decode_res) = conn.decoder.decode_step(&data[offset..]);
            if consumed == 0 {
                break;
            }
            offset += consumed;

            match decode_res {
                Ok(DecodeStatus::Incomplete) => continue,
                Ok(DecodeStatus::Message(msg)) => {
                    match Self::handle_message(conn, token, cid_to_token, msg) {
                        Some(valid_msg) => recv_msgs.push(valid_msg),
                        None => return false, // should close.
                    }
                }
                Err(e) => {
                    warn!("invalid frame from {}, closing: {}", conn.peer_label, e);
                    return false; // should close.
                }
            }
        }
        true
    }

    /// Validates session binding rules for a decoded message and binds on first valid JOIN.
    /// Returns None when the connection violates session isolation and must be closed.
    fn handle_message(
        conn: &mut Connection<A::Stream>,
        token: mio::Token,
        cid_to_token: &mut HashMap<u16, mio::Token>,
        msg: Message,
    ) -> Option<Message> {
        if let Some(existing_cid) = conn.cid {
            if msg.cid != existing_cid {
                warn!(
                    "CID mismatch on connection from {}: got CID:{:03} MID:{} ({:?}), bound CID:{:03}, closing.",
                    conn.peer_label, msg.cid, msg.mid, msg.mtype, existing_cid
                );
                return None;
            }
            return Some(msg);
        }

        // Reject unbound connections targeting a CID that already has an active connection.
        if let Some(&existing_token) = cid_to_token.get(&msg.cid) {
            if msg.mtype == MessageType::Join {
                warn!(
                    "duplicate JOIN for CID:{:03} MID:{} from {} (already bound to {:?}), closing new connection.",
                    msg.cid, msg.mid, conn.peer_label, existing_token
                );
            } else {
                warn!(
                    "CID:{:03} MID:{} ({:?}) from unbound connection {} (already bound to {:?}), closing connection.",
                    msg.cid, msg.mid, msg.mtype, conn.peer_label, existing_token
                );
            }
            return None;
        }

        // Bind the connection on first JOIN; unbound non-JOIN for an unbound CID passes through.
        if msg.mtype == MessageType::Join {
            conn.cid = Some(msg.cid);
            cid_to_token.insert(msg.cid, token);
        }

        Some(msg)
    }

    /// Encodes and sends all outgoing messages to their bound client connections.
    fn send_messages(&mut self, msgs: Vec<Message>) {
        for msg in msgs {
            let Some(&token) = self.cid_to_token.get(&msg.cid) else {
                warn!("client CID:{:03} is not connected, dropped.", msg.cid);
                continue;
            };
            let frame = match encode_frame(&msg) {
                Ok(frame) => frame,
                Err(e) => {
                    error!("failed to encode message for CID:{:03}: {}", msg.cid, e);
                    continue;
                }
            };
            self.send_bytes(token, frame.as_bytes());
        }
    }

    /// Sends encoded frame bytes over a connection, buffering any unwritten remainder for WRITABLE retry.
    fn send_bytes(&mut self, token: mio::Token, data: &[u8]) {
        let Some(conn) = self.connections.get_mut(&token) else {
            return;
        };
        if !Self::write_bytes(conn, token, self.poll.registry(), data) {
            self.close_connection(token);
        }
    }

    /// Writes outbound frame bytes directly when idle or queues them when earlier bytes are pending.
    /// Returns false when the connection must be closed due to buffer overflow or write failure.
    fn write_bytes(
        conn: &mut Connection<A::Stream>,
        token: mio::Token,
        registry: &mio::Registry,
        data: &[u8],
    ) -> bool {
        // Queued path: append to tx_buf when earlier unsent bytes are still pending.
        if !conn.tx_buf.is_empty() {
            if conn.tx_buf.len() + data.len() > TX_BUF_MAX_LEN {
                warn!(
                    "outbound buffer overflow ({} bytes) for {}, closing.",
                    TX_BUF_MAX_LEN, conn.peer_label
                );
                return false;
            }
            conn.tx_buf.extend(data);
            return Self::flush_tx_buf(conn, token, registry);
        }

        // Fast path: write directly without allocating or re-registering when the buffer is empty.
        let mut written = 0;
        while written < data.len() {
            match conn.stream.write(&data[written..]) {
                Ok(0) => {
                    warn!("write returned 0 bytes for {}, closing.", conn.peer_label);
                    return false;
                }
                Ok(n) => written += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => {
                    warn!("write error for {}: {:?}", conn.peer_label, e);
                    return false;
                }
            }
        }
        if written == data.len() {
            return true;
        }

        // Buffer the unwritten remainder and arm WRITABLE notification.
        let remaining = &data[written..];
        if remaining.len() > TX_BUF_MAX_LEN {
            warn!(
                "outbound buffer overflow ({} bytes) for {}, closing.",
                TX_BUF_MAX_LEN, conn.peer_label
            );
            return false;
        }
        conn.tx_buf.extend(remaining);
        Self::set_writable_interest(conn, token, registry, true)
    }

    /// Flushes queued outbound bytes for a connection, closing it on unrecoverable write failure.
    fn flush_connection_write(&mut self, token: mio::Token) {
        let Some(conn) = self.connections.get_mut(&token) else {
            return;
        };
        if !Self::flush_tx_buf(conn, token, self.poll.registry()) {
            self.close_connection(token);
        }
    }

    /// Writes pending bytes from `conn.tx_buf` and clears WRITABLE interest once empty.
    /// Returns false when the connection encountered an unrecoverable error and must be closed.
    fn flush_tx_buf(
        conn: &mut Connection<A::Stream>,
        token: mio::Token,
        registry: &mio::Registry,
    ) -> bool {
        while !conn.tx_buf.is_empty() {
            let (first_slice, _) = conn.tx_buf.as_slices();
            match conn.stream.write(first_slice) {
                Ok(0) => {
                    warn!("write returned 0 bytes for {}, closing.", conn.peer_label);
                    return false;
                }
                Ok(n) => {
                    conn.tx_buf.drain(..n);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => {
                    warn!("write error for {}: {:?}", conn.peer_label, e);
                    return false;
                }
            }
        }

        if conn.tx_buf.is_empty() && conn.writable_registered {
            return Self::set_writable_interest(conn, token, registry, false);
        }
        true
    }

    /// Updates a connection's mio interest registration to enable or disable WRITABLE notifications.
    /// Returns false when reregistration fails and the connection must be closed.
    fn set_writable_interest(
        conn: &mut Connection<A::Stream>,
        token: mio::Token,
        registry: &mio::Registry,
        writable: bool,
    ) -> bool {
        if conn.writable_registered == writable {
            return true;
        }
        let interest = if writable {
            mio::Interest::READABLE | mio::Interest::WRITABLE
        } else {
            mio::Interest::READABLE
        };
        match registry.reregister(&mut conn.stream, token, interest) {
            Ok(()) => {
                conn.writable_registered = writable;
                true
            }
            Err(e) => {
                warn!(
                    "failed to reregister interest for {}: {:?}",
                    conn.peer_label, e
                );
                false
            }
        }
    }

    /// Deregisters and removes a connection, cleaning up cid_to_token only if it still points to this token.
    fn close_connection(&mut self, token: mio::Token) {
        let Some(mut conn) = self.connections.remove(&token) else {
            return;
        };
        if let Err(e) = self.poll.registry().deregister(&mut conn.stream) {
            debug!("failed to deregister {}: {:?}", conn.peer_label, e);
        }
        if let Some(cid) = conn.cid
            && self.cid_to_token.get(&cid) == Some(&token)
        {
            self.cid_to_token.remove(&cid);
        }
    }
}
