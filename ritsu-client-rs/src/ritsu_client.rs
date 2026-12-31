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
//! Client for Ritsu.
//!

#[allow(unused_imports)]
use log::{debug, error, info, trace, warn};

use ritsu_message::{Message, MessageType, PROTOCOL_VERSION};

use crate::ritsu_client_config::{RitsuClientConfig, RitsuEndpoint};
use crate::transport::{ClientTransport, SendOutcome, create_transport};

#[cfg(test)]
#[path = "ritsu_client_test.rs"]
mod ritsu_client_test;

/* -------------------------------------------------------------------------- */

/// Client for interacting with the Ritsu server over UDP, TCP, or UDS.
pub struct RitsuClient {
    /// Configuration for timeouts and retry counts.
    pub config: RitsuClientConfig,
    /// Target server endpoint.
    endpoint: RitsuEndpoint,
    /// Unique identifier for this client.
    client_id: u16,
    /// Active transport connection (None when disconnected).
    transport: Option<Box<dyn ClientTransport>>,
    /// Whether the client is currently connected to the server.
    connected: bool,
    /// Whether the client is in the startup phase.
    startup: bool,
    /// Current message ID for tracking requests and responses. 0 ~ 9.
    message_id: u8,
}

impl RitsuClient {
    /// Creates a new RitsuClient with default configuration for the given endpoint.
    ///
    /// # Arguments
    ///
    /// * `endpoint` - The target server endpoint (`Udp`, `Tcp`, or `Uds`).
    /// * `client_id` - The unique identifier for this client. 0 ~ 999.
    /// * `interval_sec` - The expected execution interval of the client in seconds.
    ///   For example, if the server's Cycle Time is 100ms and the client's Interval is 2, set this to 0.2 (200ms).
    /// * `startup_wait_sec` - The total time to wait during the startup phase in seconds.
    pub fn new(
        endpoint: RitsuEndpoint,
        client_id: u16,
        interval_sec: f64,
        startup_wait_sec: f64,
    ) -> Self {
        let config = RitsuClientConfig::for_endpoint(&endpoint, interval_sec, startup_wait_sec);
        Self::new_with_config(endpoint, client_id, config)
    }

    /// Creates a new RitsuClient with a specific configuration.
    ///
    /// # Arguments
    ///
    /// * `endpoint` - The target server endpoint (`Udp`, `Tcp`, or `Uds`).
    /// * `client_id` - The unique identifier for this client. 0 ~ 999.
    /// * `config` - A pre-configured `RitsuClientConfig` instance.
    pub fn new_with_config(
        endpoint: RitsuEndpoint,
        client_id: u16,
        config: RitsuClientConfig,
    ) -> Self {
        RitsuClient {
            config,
            endpoint,
            client_id,
            transport: None,
            connected: false,
            startup: true,
            message_id: 0,
        }
    }

    /// Returns whether the client currently holds an active connection to the server.
    ///
    /// After receiving `MessageType::Error` from `wait_next()` or `notify_done()`, this
    /// distinguishes a server-sent `ERROR` (`true`, where `exit()` will send `EXIT`) from
    /// a closed transport failure (`false`, where `exit()` safely skips sending).
    pub fn is_connected(&self) -> bool {
        self.connected
    }

    /// Connects to the Ritsu server by opening the transport and sending a Join request.
    ///
    /// Returns `true` if the join was successful, `false` otherwise.
    pub fn join(&mut self) -> bool {
        if self.connected {
            warn!("already joined, skip");
            return true;
        }

        let transport = match create_transport(&self.endpoint, self.config.timeout_sec_join) {
            Ok(transport) => transport,
            Err(e) => {
                error!("failed to connect {}: {}", self.endpoint, e);
                return false;
            }
        };
        self.transport = Some(transport);

        let resp = self.send_request(
            MessageType::Join,
            self.config.timeout_sec_join,
            self.config.retry_count_join,
            Some(vec![("version".to_string(), PROTOCOL_VERSION.to_string())]),
        );

        if resp.mtype == MessageType::Joined {
            self.connected = true;
            self.startup = true;
            let ver_str = resp
                .get_extra("version")
                .map(|s| s.as_str())
                .unwrap_or("unknown");
            trace!("joined successfully (version={})", ver_str);
            return true;
        }

        // Release the transport on join rejection or failure.
        self.transport = None;
        self.connected = false;
        let reason_str = resp
            .get_extra("reason")
            .map(|s| s.as_str())
            .unwrap_or("N/A");
        error!("failed to join: {} (reason={})", resp.mtype, reason_str);
        false
    }

    /// Disconnects from the Ritsu server by sending an Exit request.
    pub fn exit(&mut self) {
        if !self.connected {
            debug!("not connected, skip");
            return;
        }

        let _ = self.send_request(
            MessageType::Exit,
            self.config.timeout_sec_exit,
            self.config.retry_count_exit,
            None,
        );
        self.transport = None;
        self.connected = false;
    }

    /// Waits for the next execution cycle by sending a Ready request to the server.
    ///
    /// This method blocks until the server responds or the timeout/retry budget is exhausted.
    /// It automatically selects startup vs. running timeout settings.
    pub fn wait_next(&mut self) -> Message {
        if !self.connected {
            panic!("wait_next called before connected");
        }

        let timeout_sec = if self.startup {
            self.config.timeout_sec_ready_startup
        } else {
            self.config.timeout_sec_ready
        };
        let retry_count = if self.startup {
            self.config.retry_count_ready_startup
        } else {
            self.config.retry_count_ready
        };

        let resp = self.send_request(MessageType::Ready, timeout_sec, retry_count, None);
        self.startup = false;

        resp
    }

    /// Notifies the server that the current execution cycle is complete.
    ///
    /// Returns the message received from the server.
    pub fn notify_done(&mut self) -> Message {
        if !self.connected {
            panic!("notify_done called before connected");
        }

        let resp = self.send_request(
            MessageType::Done,
            self.config.timeout_sec_done,
            self.config.retry_count_done,
            None,
        );
        resp
    }

    // -----

    /// Advances `message_id`, delegates sending to the active transport, and closes it when required.
    fn send_request(
        &mut self,
        req_type: MessageType,
        timeout_sec: f64,
        retry_count: u32,
        extras: Option<Vec<(String, String)>>,
    ) -> Message {
        let Some(transport) = self.transport.as_mut() else {
            warn!("invalid transport");
            let resp =
                Message::new(MessageType::Error, self.message_id, self.client_id, None).unwrap();
            return resp;
        };

        // Advance message ID modulo 10 before sending the next request.
        self.message_id = (self.message_id + 1) % 10;
        let request = Message::new(req_type, self.message_id, self.client_id, extras).unwrap();

        let resp = match transport.send_request(&request, timeout_sec, retry_count) {
            SendOutcome::Response(msg) => msg,
            SendOutcome::Failed { close_transport } => {
                if close_transport {
                    // Desynchronized stream sockets must be closed immediately.
                    self.transport = None;
                    self.connected = false;
                }
                Message::new(MessageType::Error, self.message_id, self.client_id, None).unwrap()
            }
        };
        resp
    }
}
