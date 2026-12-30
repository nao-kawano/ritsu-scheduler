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
//! UDP based Client Transport powered by mio::Poll and mio::Waker.
//!

#[allow(unused_imports)]
use log::{debug, error, info, trace, warn};

use ritsu_message::{MESSAGE_LEN_MAX, Message, MessageType};

use super::{
    ClientTransport, CommandReceiver, TransportCommand, TransportControl, create_command_channel,
};

use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::str;

#[cfg(test)]
#[path = "udp_test.rs"]
mod udp_test;

/* -------------------------------------------------------------------------- */

const SOCKET_TOKEN: mio::Token = mio::Token(0);
const WAKER_TOKEN: mio::Token = mio::Token(1);
const EVENTS_CAPACITY: usize = 16;

/// Active I/O and session state owned exclusively by the transport thread while started.
struct UdpRuntime {
    poll: mio::Poll,
    events: mio::Events,
    socket: mio::net::UdpSocket,
    cmd_rx: CommandReceiver,
    sessions: HashMap<u16, SocketAddr>,
}

impl UdpRuntime {
    /// Polls for I/O readiness, processes queued commands, and drains inbound datagrams.
    /// Returns `Ok(true)` to continue, or `Ok(false)` when a Stop command is processed.
    fn poll(&mut self, recv_msgs: &mut Vec<Message>) -> Result<bool, String> {
        // Wait for socket readability or a command wakeup.
        match self.poll.poll(&mut self.events, None) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::Interrupted => return Ok(true),
            Err(e) => return Err(format!("poll error: {:?}", e)),
        }

        // Aggregate readiness flags from the current event batch.
        let mut socket_readable = false;
        let mut waker_triggered = false;
        for event in self.events.iter() {
            match event.token() {
                SOCKET_TOKEN => socket_readable = true,
                WAKER_TOKEN => waker_triggered = true,
                _ => {}
            }
        }

        // Process queued commands before draining inbound datagrams to honor Stop promptly.
        if waker_triggered {
            while let Some(cmd) = self.cmd_rx.try_recv() {
                match cmd {
                    TransportCommand::Send(msgs) => self.send_messages(msgs),
                    TransportCommand::Stop => {
                        // Preceding Send commands have already been flushed in FIFO order;
                        // abort remaining events and notify the caller to terminate the loop.
                        return Ok(false);
                    }
                }
            }
        }

        // Drain all readable datagrams from the UDP socket.
        if socket_readable {
            self.drain_socket(recv_msgs)?;
        }

        Ok(true)
    }

    /// Drains all currently readable datagrams from the non-blocking UDP socket until WouldBlock.
    fn drain_socket(&mut self, recv_msgs: &mut Vec<Message>) -> Result<(), String> {
        let mut recv_buf = [0u8; MESSAGE_LEN_MAX];

        loop {
            match self.socket.recv_from(&mut recv_buf) {
                Ok((buf_size, src_addr)) => {
                    if let Some(msg) = self.handle_datagram(&recv_buf[..buf_size], src_addr) {
                        recv_msgs.push(msg);
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::ConnectionReset => {
                    // On Windows, recv_from may return ConnectionReset if a previous send_to
                    // failed with Port Unreachable. We should ignore this and continue.
                    warn!("receive error (ignored): {:?}", e);
                    continue;
                }
                Err(e) => return Err(format!("failed to read: {:?}", e)),
            }
        }

        Ok(())
    }

    /// Decodes an incoming UDP datagram and validates or binds the sender session.
    /// Returns None when the datagram is dropped due to invalid UTF-8, malformed format,
    /// unexpected sender, or unbound non-JOIN message.
    fn handle_datagram(&mut self, data: &[u8], src_addr: SocketAddr) -> Option<Message> {
        let recv_msg = match str::from_utf8(data) {
            Ok(s) => s,
            Err(e) => {
                warn!("invalid UTF-8 from {}, {:?}", src_addr, e);
                return None;
            }
        };
        let msg = match Message::from_str(recv_msg) {
            Ok(m) => m,
            Err(e) => {
                warn!("invalid message from {}, {:?}", src_addr, e);
                return None;
            }
        };

        // Validate sender address for bound sessions, or require JOIN to establish a session.
        if let Some(&existing_addr) = self.sessions.get(&msg.cid) {
            if existing_addr != src_addr {
                warn!(
                    "CID:{:03} MID:{} ({:?}) from unexpected addr {} (expected {}), dropped.",
                    msg.cid, msg.mid, msg.mtype, src_addr, existing_addr
                );
                return None;
            }
        } else if msg.mtype == MessageType::Join {
            self.sessions.insert(msg.cid, src_addr);
        } else {
            warn!(
                "CID:{:03} MID:{} ({:?}) from unbound session {}, dropped.",
                msg.cid, msg.mid, msg.mtype, src_addr
            );
            return None;
        }

        Some(msg)
    }

    /// Serializes and sends all outgoing messages to their bound client addresses.
    fn send_messages(&self, msgs: Vec<Message>) {
        for msg in msgs {
            let Some(&to_addr) = self.sessions.get(&msg.cid) else {
                warn!("client CID:{:03} is not connected, dropped.", msg.cid);
                continue;
            };
            match msg.to_str() {
                Ok(udpmsg) => {
                    if let Err(e) = self.socket.send_to(udpmsg.as_bytes(), to_addr) {
                        error!("failed to send to {}: {:?}", to_addr, e);
                    }
                }
                Err(e) => {
                    error!(
                        "failed to serialize message for CID:{:03}: {:?}",
                        msg.cid, e
                    );
                }
            }
        }
    }
}

/* -------------------------------------------------------------------------- */

/// UDP transport multiplexed on a single mio::Poll loop.
pub struct UdpTransport {
    addr: Ipv4Addr,
    port: u16,
    runtime: Option<UdpRuntime>,
}

impl UdpTransport {
    /// Creates a new UDP transport bound to the specified IPv4 address and port.
    pub fn new(addr: Ipv4Addr, port: u16) -> Self {
        UdpTransport {
            addr,
            port,
            runtime: None,
        }
    }
}

impl ClientTransport for UdpTransport {
    fn on_start(&mut self) -> Result<Box<dyn TransportControl>, String> {
        info!("on_start addr={}:{}", self.addr, self.port);

        // Bind non-blocking UDP socket.
        let bind_addr = SocketAddr::from((self.addr, self.port));
        let mut socket = mio::net::UdpSocket::bind(bind_addr).map_err(|e| {
            format!(
                "Failed to bind UDP socket {}:{}: {}",
                self.addr, self.port, e
            )
        })?;

        // Initialize poll registry and register socket and waker command channel.
        let poll = mio::Poll::new().map_err(|e| format!("Failed to create mio Poll: {}", e))?;
        poll.registry()
            .register(&mut socket, SOCKET_TOKEN, mio::Interest::READABLE)
            .map_err(|e| format!("Failed to register UDP socket: {}", e))?;
        let (control, cmd_rx) = create_command_channel(poll.registry(), WAKER_TOKEN)?;

        self.runtime = Some(UdpRuntime {
            poll,
            events: mio::Events::with_capacity(EVENTS_CAPACITY),
            socket,
            cmd_rx,
            sessions: HashMap::new(),
        });

        Ok(Box::new(control))
    }

    fn on_shutdown(&mut self) {
        info!("on_shutdown");
        // Dropping runtime releases the socket, waker, poll descriptor, and session map.
        self.runtime = None;
    }

    fn poll(&mut self, recv_msgs: &mut Vec<Message>) -> Result<bool, String> {
        let runtime = self.runtime.as_mut().ok_or("UdpTransport not started")?;
        runtime.poll(recv_msgs)
    }
}
