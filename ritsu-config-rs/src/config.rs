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
//! Configuration for scheduler.
//!

use ritsu_message::CLIENT_ID_MAX;

use std::collections::{HashMap, HashSet};
use std::net::Ipv4Addr;

#[cfg(test)]
#[path = "config_test.rs"]
mod config_test;

/* -------------------------------------------------------------------------- */

/// Cross-platform safe maximum length (in UTF-8 bytes) for a UDS socket path
/// (based on macOS `sun_path` 104 bytes minus 1 NUL terminator).
/// NOTE: Mirrors `UDS_PATH_MAX_LEN` in `ritsu-vis-rs/src/types/config.ts`.
pub const UDS_PATH_MAX_LEN: usize = 103;

/// Transport configuration for the server.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum TransportConfig {
    Udp { addr: String, port: u16 },
    Tcp { addr: String, port: u16 },
    Uds { path: String },
}

impl Default for TransportConfig {
    fn default() -> Self {
        Self::Udp {
            addr: "127.0.0.1".to_string(),
            port: 7878,
        }
    }
}

impl std::fmt::Display for TransportConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Udp { addr, port } => write!(f, "udp ({}:{})", addr, port),
            Self::Tcp { addr, port } => write!(f, "tcp ({}:{})", addr, port),
            Self::Uds { path } => write!(f, "uds ({})", path),
        }
    }
}

/// Validates an IPv4 address and non-zero port, appending any error messages to `errors`.
fn validate_ipv4_endpoint(addr: &str, port: u16, errors: &mut Vec<String>) {
    if addr.parse::<Ipv4Addr>().is_err() {
        errors.push(format!("Invalid IPv4 address '{}'", addr));
    }
    if port == 0 {
        errors.push("Port must be between 1 and 65535 (got 0)".to_string());
    }
}

impl TransportConfig {
    /// Validate transport-specific fields and return any error messages.
    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();
        match self {
            Self::Udp { addr, port } | Self::Tcp { addr, port } => {
                validate_ipv4_endpoint(addr, *port, &mut errors);
            }
            Self::Uds { path } => {
                if path.trim().is_empty() {
                    errors.push("UDS socket path must not be empty".to_string());
                }
                if path.as_bytes().contains(&0) {
                    errors.push("UDS socket path must not contain NUL bytes".to_string());
                }
                if path.len() > UDS_PATH_MAX_LEN {
                    errors.push(format!(
                        "UDS socket path exceeds maximum length of {} bytes (got {} bytes)",
                        UDS_PATH_MAX_LEN,
                        path.len()
                    ));
                }
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

/* -------------------------------------------------------------------------- */

/// Dedicated error type for server configuration validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerConfigError {
    pub errors: Vec<String>,
}

impl std::fmt::Display for ServerConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[ServerConfig] {}", self.errors.join(", "))
    }
}

impl std::error::Error for ServerConfigError {}

fn default_log_level() -> String {
    "info".to_string()
}

fn default_log_file_level() -> String {
    "debug".to_string()
}

/// Configuration for the server.
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ServerConfig {
    pub cycle_time_ms: u32,

    /// Startup wait timeout in milliseconds while in Starting state. 0 disables the timeout.
    #[serde(default)]
    pub startup_timeout_ms: u32,
    /// Shutdown wait timeout in milliseconds while in Exiting state. 0 disables the timeout.
    #[serde(default)]
    pub shutdown_timeout_ms: u32,

    #[serde(default)]
    pub stats_interval_cycle: u32,

    /// Console log level filter (e.g. "info", "debug"). Defaults to "info".
    #[serde(default = "default_log_level")]
    pub log_level: String,
    /// Directory path for log files. Empty string disables file logging.
    #[serde(default)]
    pub log_file_dir: String,
    /// File log level filter (e.g. "debug", "info"). Defaults to "debug".
    #[serde(default = "default_log_file_level")]
    pub log_file_level: String,

    /// Transport endpoint configuration.
    /// NOTE: Must remain after all scalar fields to avoid TOML `ValueAfterTable` serialization errors.
    pub transport: TransportConfig,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            cycle_time_ms: 50,
            startup_timeout_ms: 0,
            shutdown_timeout_ms: 0,
            stats_interval_cycle: 0,
            log_level: default_log_level(),
            log_file_dir: String::new(),
            log_file_level: default_log_file_level(),
            transport: TransportConfig::default(),
        }
    }
}

impl ServerConfig {
    /// Validate server configuration parameters and transport settings.
    pub fn validate(&self) -> Result<(), ServerConfigError> {
        let mut errors = Vec::new();
        // Validate cycle_time_ms.
        if self.cycle_time_ms == 0 {
            errors.push("Cycle time (cycle_time_ms) must not be zero".to_string());
        }
        // Validate transport settings.
        if let Err(transport_errors) = self.transport.validate() {
            errors.extend(transport_errors);
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(ServerConfigError { errors })
        }
    }
}

/* -------------------------------------------------------------------------- */

/// Dedicated error type for client configuration validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientConfigError {
    pub client_id: u16,
    pub errors: Vec<String>,
}

impl std::fmt::Display for ClientConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "[ClientConfig CID:{:03}] {}",
            self.client_id,
            self.errors.join(", ")
        )
    }
}

impl std::error::Error for ClientConfigError {}

/// Configuration for a client process.
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ClientConfig {
    pub client_id: u16,
    pub start_cycle: u8,
    pub interval: u8,
    pub offset: u8,
    pub depends: Vec<u16>,

    /// Maximum allowed consecutive fault cycles (Overrun / Late / Skip). 0 disables fail-safe.
    #[serde(default)]
    pub max_consecutive_faults: u8,

    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub expected_duration_ms: u32,
}

impl ClientConfig {
    /// Creates a minimal ClientConfig with default options (offset=0, depends=[], etc.).
    pub fn new(client_id: u16, interval: u8) -> Result<Self, ClientConfigError> {
        Self::builder(client_id, interval).build()
    }

    /// Starts building a ClientConfig with required parameters.
    pub fn builder(client_id: u16, interval: u8) -> ClientConfigBuilder {
        ClientConfigBuilder::new(client_id, interval)
    }

    /// Basic validation of the client configuration.
    pub fn validate(&self) -> Result<(), ClientConfigError> {
        let mut errors = Vec::new();
        // Validate client_id.
        if self.client_id > CLIENT_ID_MAX {
            errors.push(format!("Client ID {:03} is too large", self.client_id));
        }
        // Validate interval.
        if self.interval == 0 {
            errors.push("Interval must not be zero".to_string());
        }
        // Validate offset.
        if self.offset >= self.interval {
            errors.push(format!(
                "Offset ({}) must be less than interval ({})",
                self.offset, self.interval
            ));
        }
        // Validate depends.
        let mut seen_depends = HashSet::new();
        for depend in &self.depends {
            if *depend > CLIENT_ID_MAX {
                errors.push(format!("Depends CID:{:03} is too large", depend));
            }
            if *depend == self.client_id {
                errors.push(format!(
                    "Self-dependency is not allowed (CID:{:03})",
                    depend
                ));
            }
            if !seen_depends.insert(*depend) {
                errors.push(format!("Duplicate dependency CID:{:03}", depend));
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(ClientConfigError {
                client_id: self.client_id,
                errors,
            })
        }
    }
}

/// Builder for constructing ClientConfig instances.
pub struct ClientConfigBuilder {
    client_id: u16,
    start_cycle: u8,
    interval: u8,
    offset: u8,
    depends: Vec<u16>,
    max_consecutive_faults: u8,
    display_name: String,
    expected_duration_ms: u32,
}

impl ClientConfigBuilder {
    pub fn new(client_id: u16, interval: u8) -> Self {
        Self {
            client_id,
            start_cycle: 0,
            interval,
            offset: 0,
            depends: Vec::new(),
            max_consecutive_faults: 0,
            display_name: String::new(),
            expected_duration_ms: 0,
        }
    }

    pub fn start_cycle(mut self, start_cycle: u8) -> Self {
        self.start_cycle = start_cycle;
        self
    }

    pub fn offset(mut self, offset: u8) -> Self {
        self.offset = offset;
        self
    }

    pub fn depends(mut self, depends: Vec<u16>) -> Self {
        self.depends = depends;
        self
    }

    pub fn max_consecutive_faults(mut self, count: u8) -> Self {
        self.max_consecutive_faults = count;
        self
    }

    pub fn display_name(mut self, name: impl Into<String>) -> Self {
        self.display_name = name.into();
        self
    }

    pub fn expected_duration_ms(mut self, ms: u32) -> Self {
        self.expected_duration_ms = ms;
        self
    }

    pub fn build(self) -> Result<ClientConfig, ClientConfigError> {
        let config = ClientConfig {
            client_id: self.client_id,
            start_cycle: self.start_cycle,
            interval: self.interval,
            offset: self.offset,
            depends: self.depends,
            max_consecutive_faults: self.max_consecutive_faults,
            display_name: self.display_name,
            expected_duration_ms: self.expected_duration_ms,
        };
        config.validate()?;
        Ok(config)
    }
}

/* -------------------------------------------------------------------------- */

#[derive(Clone, Copy, PartialEq, Eq)]
enum VisitState {
    Visiting,
    Visited,
    HasCycle,
}

/// Derived execution rules for a client process.
#[derive(Clone, Debug)]
pub struct ClientRule {
    pub client_id: u16,
    pub is_floating: bool,
}

/// Combined validation error for the scheduler configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerConfigError {
    pub server_errors: Vec<String>,
    pub client_errors: HashMap<u16, Vec<String>>,
}

impl std::fmt::Display for SchedulerConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut parts = Vec::new();
        if !self.server_errors.is_empty() {
            parts.push(format!("[ServerConfig] {}", self.server_errors.join(", ")));
        }
        let mut cids: Vec<u16> = self.client_errors.keys().copied().collect();
        cids.sort_unstable();
        for cid in cids {
            if let Some(errs) = self.client_errors.get(&cid) {
                parts.push(format!("[ClientConfig CID:{:03}] {}", cid, errs.join(", ")));
            }
        }
        write!(f, "{}", parts.join("; "))
    }
}

impl std::error::Error for SchedulerConfigError {}

/// Root configuration for the scheduler.
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SchedulerConfig {
    pub server_config: ServerConfig,
    pub client_configs: Vec<ClientConfig>,
}

impl SchedulerConfig {
    /// Validate server and client configurations.
    /// Returns Ok(()) if all configurations are valid, or combined validation errors.
    pub fn validate(&self) -> Result<(), SchedulerConfigError> {
        // Validate server configuration.
        let server_errors = match self.server_config.validate() {
            Ok(()) => Vec::new(),
            Err(e) => e.errors,
        };

        let mut client_errors: HashMap<u16, Vec<String>> = HashMap::new();

        // Check for duplicate Client IDs and create a lookup map.
        let mut configs: HashMap<u16, &ClientConfig> =
            HashMap::with_capacity(self.client_configs.len());
        for client in &self.client_configs {
            if configs.insert(client.client_id, client).is_some() {
                client_errors
                    .entry(client.client_id)
                    .or_default()
                    .push(format!("Duplicate client ID {:03}", client.client_id));
            }
        }

        // Validate each client's dependencies and individual settings.
        for client in &self.client_configs {
            let mut item_errors = match client.validate() {
                Ok(()) => Vec::new(),
                Err(e) => e.errors,
            };

            for depend_id in &client.depends {
                match configs.get(depend_id) {
                    Some(dep_config) => {
                        // All dependent processes must have the same start_cycle.
                        if dep_config.start_cycle != client.start_cycle {
                            item_errors.push(format!(
                                "Dependent process CID:{:03} has different start_cycle ({} vs {})",
                                dep_config.client_id, dep_config.start_cycle, client.start_cycle
                            ));
                        }
                        // All dependent processes must have the same interval.
                        if dep_config.interval != client.interval {
                            item_errors.push(format!(
                                "Dependent process CID:{:03} has different interval ({} vs {})",
                                dep_config.client_id, dep_config.interval, client.interval
                            ));
                        }
                        // Dependent processes must not have a future offset.
                        if dep_config.offset > client.offset {
                            item_errors.push(format!(
                                "Dependent process CID:{:03} has larger offset ({} > {})",
                                dep_config.client_id, dep_config.offset, client.offset
                            ));
                        }
                    }
                    None => {
                        item_errors.push(format!(
                            "Dependent process CID:{:03} does not exist",
                            depend_id
                        ));
                    }
                }
            }

            if !item_errors.is_empty() {
                client_errors.insert(client.client_id, item_errors);
            }
        }

        // Circular Dependency Check (Same Interval & Offset)
        let mut visit_states: HashMap<u16, VisitState> = HashMap::new();
        for client in &self.client_configs {
            if !visit_states.contains_key(&client.client_id) {
                let mut path = Vec::new();
                self.detect_cycle(
                    client.client_id,
                    &configs,
                    &mut visit_states,
                    &mut path,
                    &mut client_errors,
                );
            }
        }

        if server_errors.is_empty() && client_errors.is_empty() {
            Ok(())
        } else {
            Err(SchedulerConfigError {
                server_errors,
                client_errors,
            })
        }
    }

    /// Recursively detect circular dependencies within the same Interval and Offset.
    fn detect_cycle(
        &self,
        cid: u16,
        configs: &HashMap<u16, &ClientConfig>,
        states: &mut HashMap<u16, VisitState>,
        path: &mut Vec<u16>,
        errors: &mut HashMap<u16, Vec<String>>,
    ) -> bool {
        states.insert(cid, VisitState::Visiting);
        path.push(cid);

        let mut found_cycle = false;
        if let Some(config) = configs.get(&cid) {
            for &dep_id in &config.depends {
                let dep_config = match configs.get(&dep_id) {
                    Some(c) => c,
                    None => continue,
                };

                // Cycles only occur within the same Interval and Offset (floating dependencies).
                if dep_config.interval != config.interval || dep_config.offset != config.offset {
                    continue;
                }

                match states.get(&dep_id) {
                    Some(VisitState::Visiting) => {
                        self.report_cycle(dep_id, path, states, errors);
                        found_cycle = true;
                    }
                    Some(VisitState::HasCycle) => {
                        found_cycle = true;
                    }
                    Some(VisitState::Visited) => {
                        // OK.
                    }
                    None => {
                        // Recursive search.
                        if self.detect_cycle(dep_id, configs, states, path, errors) {
                            found_cycle = true;
                        }
                    }
                }
            }
        }

        path.pop();
        states.insert(
            cid,
            if found_cycle {
                VisitState::HasCycle
            } else {
                VisitState::Visited
            },
        );
        found_cycle
    }

    /// Generate and report a circular dependency error message for all nodes in the detected cycle.
    fn report_cycle(
        &self,
        target_id: u16,
        path: &[u16],
        states: &mut HashMap<u16, VisitState>,
        errors: &mut HashMap<u16, Vec<String>>,
    ) {
        let pos = match path.iter().position(|&x| x == target_id) {
            Some(p) => p,
            None => return,
        };

        let cycle_path = &path[pos..];
        let mut msg = "Circular dependency detected: ".to_string();
        for (i, &node) in cycle_path.iter().enumerate() {
            if i > 0 {
                msg.push_str(" -> ");
            }
            msg.push_str(&format!("{:03}", node));
        }
        msg.push_str(&format!(" -> {:03}", target_id));

        // Mark all nodes in the cycle and report the error.
        for &node in cycle_path {
            let node_errs = errors.entry(node).or_default();
            if !node_errs.contains(&msg) {
                node_errs.push(msg.clone());
            }
            states.insert(node, VisitState::HasCycle);
        }
    }

    /// Derive execution rules for all client configurations.
    /// This should be called after successful validation.
    pub fn get_client_rules(&self) -> HashMap<u16, ClientRule> {
        let mut rules = HashMap::with_capacity(self.client_configs.len());

        // Create a lookup map.
        let configs: HashMap<u16, &ClientConfig> = self
            .client_configs
            .iter()
            .map(|c| (c.client_id, c))
            .collect();

        for client in &self.client_configs {
            let mut is_floating = false;

            for depend_id in &client.depends {
                if let Some(dep_config) = configs.get(depend_id) {
                    // If the dependent process has the same interval and offset,
                    // this process starts immediately after the dependent process completes.
                    if dep_config.offset == client.offset {
                        is_floating = true;
                    }
                }
            }

            rules.insert(
                client.client_id,
                ClientRule {
                    client_id: client.client_id,
                    is_floating,
                },
            );
        }

        rules
    }
}
