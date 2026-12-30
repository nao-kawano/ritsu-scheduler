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
//! Unix Domain Socket (SOCK_STREAM) based Client Transport powered by the shared mio stream engine.
//!

#[allow(unused_imports)]
use log::{debug, error, info, trace, warn};

use ritsu_message::Message;

use super::stream::{StreamAcceptor, StreamRuntime};
use super::{ClientTransport, TransportControl};

use std::fs;
use std::io;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::path::{Path, PathBuf};

#[cfg(test)]
#[path = "uds_test.rs"]
mod uds_test;

/* -------------------------------------------------------------------------- */

/// Non-blocking Unix domain socket listener adapter for StreamRuntime.
struct UdsAcceptor {
    listener: mio::net::UnixListener,
}

impl mio::event::Source for UdsAcceptor {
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

impl StreamAcceptor for UdsAcceptor {
    type Stream = mio::net::UnixStream;

    fn accept(&self) -> io::Result<(Self::Stream, String)> {
        let (stream, peer_addr) = self.listener.accept()?;
        let peer_label = peer_addr
            .as_pathname()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| String::from("uds(unnamed)"));
        Ok((stream, peer_label))
    }
}

/* -------------------------------------------------------------------------- */

/// Validates that the socket path is non-empty, contains no NUL bytes, and fits within the OS `sun_path` limit.
fn validate_socket_path(path: &Path) -> Result<SocketAddr, String> {
    if path.as_os_str().is_empty() || path.to_str().is_some_and(|s| s.trim().is_empty()) {
        return Err(String::from("UDS socket path must not be empty"));
    }

    SocketAddr::from_pathname(path)
        .map_err(|e| format!("Invalid UDS socket path '{}': {}", path.display(), e))
}

/// Removes a stale socket file left by an exited process while refusing to touch active sockets or non-socket entries.
fn cleanup_stale_socket(path: &Path) -> Result<(), String> {
    // Inspect without following symlinks so symlinks (including dangling ones) are rejected safely.
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => {
            return Err(format!(
                "Failed to inspect existing UDS path '{}': {}",
                path.display(),
                e
            ));
        }
    };

    if !meta.file_type().is_socket() {
        return Err(format!(
            "UDS path '{}' already exists and is not a socket",
            path.display()
        ));
    }

    match UnixStream::connect(path) {
        Ok(_stream) => Err(format!("UDS socket '{}' is already in use", path.display())),
        Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
            warn!("removing stale UDS socket: {}", path.display());
            fs::remove_file(path).map_err(|rm_err| {
                format!(
                    "Failed to remove stale UDS socket '{}': {}",
                    path.display(),
                    rm_err
                )
            })
        }
        Err(e) => Err(format!(
            "Failed to probe existing UDS socket '{}': {}",
            path.display(),
            e
        )),
    }
}

/* -------------------------------------------------------------------------- */

/// Unix Domain Socket (SOCK_STREAM) transport multiplexed on a single mio::Poll loop via StreamRuntime.
pub struct UdsTransport {
    path: PathBuf,
    bound_path: Option<PathBuf>,
    runtime: Option<StreamRuntime<UdsAcceptor>>,
}

impl UdsTransport {
    /// Creates a new UDS transport listening on the specified socket path.
    pub fn new(path: PathBuf) -> Self {
        UdsTransport {
            path,
            bound_path: None,
            runtime: None,
        }
    }
}

impl ClientTransport for UdsTransport {
    fn on_start(&mut self) -> Result<Box<dyn TransportControl>, String> {
        info!("on_start path={}", self.path.display());

        let addr = validate_socket_path(&self.path)?;
        cleanup_stale_socket(&self.path)?;

        // Bind non-blocking Unix domain socket listener.
        let listener = mio::net::UnixListener::bind_addr(&addr).map_err(|e| {
            format!(
                "Failed to bind UDS listener '{}': {}",
                self.path.display(),
                e
            )
        })?;

        let (runtime, control) = match StreamRuntime::start(UdsAcceptor { listener }) {
            Ok(started) => started,
            Err(e) => {
                // Remove the socket file just created by this process to avoid leaving a stale entry.
                let _ = fs::remove_file(&self.path);
                return Err(e);
            }
        };

        self.bound_path = Some(self.path.clone());
        self.runtime = Some(runtime);
        Ok(control)
    }

    fn on_shutdown(&mut self) {
        info!("on_shutdown");
        // Drop the runtime (listener, client streams, waker, poll, and session maps) before unlinking the socket path.
        self.runtime = None;
        if let Some(path) = self.bound_path.take() {
            match fs::remove_file(&path) {
                Ok(()) => debug!("removed UDS socket: {}", path.display()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    debug!("UDS socket already removed: {}", path.display());
                }
                Err(e) => warn!("failed to remove UDS socket '{}': {}", path.display(), e),
            }
        }
    }

    fn poll(&mut self, recv_msgs: &mut Vec<Message>) -> Result<bool, String> {
        let runtime = self.runtime.as_mut().ok_or("UdsTransport not started")?;
        runtime.poll(recv_msgs)
    }
}
