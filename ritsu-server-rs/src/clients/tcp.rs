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
//! TCP based Client Transport powered by the shared mio stream engine.
//!

#[allow(unused_imports)]
use log::{debug, error, info, trace, warn};

use ritsu_message::Message;

use super::stream::{StreamAcceptor, StreamRuntime};
use super::{ClientTransport, TransportControl};

use std::io;
use std::net::{Ipv4Addr, SocketAddr};

#[cfg(test)]
#[path = "tcp_test.rs"]
mod tcp_test;

/* -------------------------------------------------------------------------- */

/// Non-blocking TCP listener adapter that enforces TCP_NODELAY on every accepted stream.
struct TcpAcceptor {
    listener: mio::net::TcpListener,
}

impl mio::event::Source for TcpAcceptor {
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

impl StreamAcceptor for TcpAcceptor {
    type Stream = mio::net::TcpStream;

    fn accept(&self) -> io::Result<(Self::Stream, String)> {
        let (stream, peer_addr) = self.listener.accept()?;
        stream.set_nodelay(true)?;
        Ok((stream, peer_addr.to_string()))
    }
}

/* -------------------------------------------------------------------------- */

/// TCP transport multiplexed on a single mio::Poll loop via StreamRuntime.
pub struct TcpTransport {
    addr: Ipv4Addr,
    port: u16,
    local_addr: Option<SocketAddr>,
    runtime: Option<StreamRuntime<TcpAcceptor>>,
}

impl TcpTransport {
    /// Creates a new TCP transport listening on the specified IPv4 address and port.
    pub fn new(addr: Ipv4Addr, port: u16) -> Self {
        TcpTransport {
            addr,
            port,
            local_addr: None,
            runtime: None,
        }
    }
}

impl ClientTransport for TcpTransport {
    fn on_start(&mut self) -> Result<Box<dyn TransportControl>, String> {
        info!("on_start addr={}:{}", self.addr, self.port);

        // Bind non-blocking TCP listener.
        let bind_addr = SocketAddr::from((self.addr, self.port));
        let listener = mio::net::TcpListener::bind(bind_addr).map_err(|e| {
            format!(
                "Failed to bind TCP listener {}:{}: {}",
                self.addr, self.port, e
            )
        })?;
        let local_addr = listener
            .local_addr()
            .map_err(|e| format!("Failed to get TCP listener local address: {}", e))?;

        let (runtime, control) = StreamRuntime::start(TcpAcceptor { listener })?;
        self.local_addr = Some(local_addr);
        self.runtime = Some(runtime);
        Ok(control)
    }

    fn on_shutdown(&mut self) {
        info!("on_shutdown");
        // Dropping runtime releases the listener, all client streams, waker, poll descriptor, and session maps.
        self.runtime = None;
        if let Some(addr) = self.local_addr.take() {
            debug!("closed TCP listener on {}", addr);
        }
    }

    fn poll(&mut self, recv_msgs: &mut Vec<Message>) -> Result<bool, String> {
        let runtime = self.runtime.as_mut().ok_or("TcpTransport not started")?;
        runtime.poll(recv_msgs)
    }
}
