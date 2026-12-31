# Ritsu Client for Rust

## 1. Overview

`ritsu-client` is a lightweight Rust client library for the Ritsu process scheduler.

- **Deterministic & Synchronous**: Orchestrates client execution through explicit `wait_next()` and `notify_done()` cycles.
- **Multiple Transports**: Supports datagram **UDP**, stream **TCP** (`TCP_NODELAY`), and stream **Unix Domain Sockets (UDS)** (`SOCK_STREAM`, Unix/Linux).
- **Minimal Dependencies**: Built on the Rust standard library and minimal dependencies (`log`, `ritsu-message`, and `windows` for multimedia timers on Windows).
- **Cross-Platform**: Works across Linux and Windows (with automatic 1ms timer precision handling on Windows). Specifying `RitsuEndpoint::Uds` on non-Unix platforms returns an error on `join()`.

## 2. Installation / Setup

You can add `ritsu-client` to your Cargo project (`Cargo.toml`) via a local path or directly via Git.

### Local Path Dependency

If you have cloned the `ritsu-scheduler` repository locally:

```toml
[dependencies]
ritsu-client = { path = "path/to/ritsu-scheduler/ritsu-client-rs" }
```

### Direct Git Dependency

You can also depend on the repository directly from GitHub:

```toml
[dependencies]
ritsu-client = { git = "https://github.com/nao-kawano/ritsu-scheduler.git" }
```

Cargo automatically discovers and resolves the workspace package `ritsu-client` and its internal message format dependency `ritsu-message`.

## 3. Quick Start

Here is a minimal example demonstrating how to connect to the scheduler server, participate in the deterministic scheduling loop, and exit cleanly:

```rust
use ritsu_client::{MessageType, RitsuClient, RitsuEndpoint};

use std::thread;
use std::time::Duration;

fn main() {
    // Select transport endpoint: udp(), tcp(), or uds() (Unix only)
    let endpoint = RitsuEndpoint::udp("127.0.0.1", 7878);
    // let endpoint = RitsuEndpoint::tcp("127.0.0.1", 7878);
    // let endpoint = RitsuEndpoint::uds("/tmp/ritsu.sock");

    // Initialize client (endpoint, client_id, interval_sec, startup_wait_sec)
    let mut client = RitsuClient::new(endpoint, 1, 2.0, 60.0);

    // Join the scheduler server
    if !client.join() {
        eprintln!("Failed to join server");
        std::process::exit(1);
    }

    println!("Successfully joined the server!");

    // Main execution loop
    let max_iterations = 5;
    for iteration in 0..max_iterations {
        // Wait for the next scheduling event
        let msg = client.wait_next();
        let cycle = msg.get_extra("cycle").map(|s| s.as_str()).unwrap_or("N/A");

        match msg.mtype {
            MessageType::Start => {
                println!("[{iteration}] Got START (cycle={cycle}), running execution...");

                // Simulate or run actual execution logic here
                thread::sleep(Duration::from_millis(400));

                // Notify execution completion to the scheduler
                let done_resp = client.notify_done();
                if done_resp.mtype == MessageType::Error {
                    eprintln!("[{iteration}] Failed to notify done or received ERROR");
                    break;
                }
            }
            MessageType::Skip => {
                println!("[{iteration}] Got SKIP (cycle skipped, cycle={cycle}), waiting for next cycle...");
            }
            MessageType::Late => {
                println!("[{iteration}] Got LATE (cycle={cycle}), waiting for next cycle...");
            }
            _ => {
                let reason = msg
                    .get_extra("reason")
                    .map(|s| s.as_str())
                    .unwrap_or("unknown");
                eprintln!(
                    "[{iteration}] Received error or unexpected response: {:?} (reason: {reason})",
                    msg.mtype
                );
                break;
            }
        }
    }

    // Exit cleanly and close socket resources
    client.exit();
    println!("Exited cleanly.");
}
```

## 4. Running the Example

`ritsu-client-rs` includes a standalone example runner (`examples/example_rs.rs`) for quick connection testing and verification without writing extra code.

### From the Repository Root

```bash
# Display help and available options
cargo run --package ritsu-client --example example_rs -- --help

# Run over UDP (default)
cargo run --package ritsu-client --example example_rs -- --transport udp --host 127.0.0.1 --port 7878 --client-id 1 --interval-sec 2.0 --proc-time-sec 0.4 --proc-count 5

# Run over TCP
cargo run --package ritsu-client --example example_rs -- --transport tcp --host 127.0.0.1 --port 7878 --client-id 1

# Run over UDS (Unix/Linux)
cargo run --package ritsu-client --example example_rs -- --transport uds --uds-path /tmp/ritsu.sock --client-id 1
```

### From the `ritsu-client-rs` Directory

```bash
cd ritsu-client-rs
cargo run --example example_rs -- --host 127.0.0.1 --port 7878 --client-id 1
```

### CLI Arguments

- `--transport`: Transport protocol: `udp`, `tcp`, or `uds` (default: `udp`).
- `--host`: Server IPv4 address or hostname for `udp`/`tcp` (default: `127.0.0.1`).
- `--port`: Server port for `udp`/`tcp` (default: `7878`).
- `--uds-path`: Unix Domain Socket path for `uds` (default: `/tmp/ritsu.sock`).
- `--client-id`: Unique Client ID assigned in scheduler configuration (default: `1`).
- `--interval-sec`: Execution interval in seconds (default: `2.0`).
- `--startup-wait-sec`: Maximum wait timeout for startup barrier in seconds (default: `60.0`).
- `--proc-time-sec`: Simulated workload execution duration in seconds (default: `0.4`).
- `--proc-count`: Maximum number of iterations before exiting (default: `5`).

## 5. Notes & Configuration

### High-Precision Windows Timer

Windows platforms default to a 15.6ms timer resolution. To request 1ms timer resolution for retry and timeout handling, the library dynamically invokes `timeBeginPeriod(1)` and `timeEndPeriod(1)` on Windows targets.

### Internal Logging

The library uses the standard [`log`](https://crates.io/crates/log) facade. Protocol events and diagnostics are emitted via standard logging macros (`error!`, `warn!`, `trace!`, and `debug!`).

To view internal client logs, initialize any `log`-compatible logger (e.g., `env_logger`, `flexi_logger`) in your binary:

```rust
// Example using env_logger
env_logger::init();
```

### Timeout and Retry Customization

Communication timeouts and retry counts can be customized using `RitsuClientConfig::for_endpoint(...)` with `RitsuClient::new_with_config(...)`, or by updating `client.config` directly:

```rust
use ritsu_client::{RitsuClient, RitsuClientConfig, RitsuEndpoint};

let endpoint = RitsuEndpoint::udp("127.0.0.1", 7878);
let mut config = RitsuClientConfig::for_endpoint(&endpoint, 2.0, 60.0);

// Relax DONE timeout and retries for high-jitter UDP environments (default: 0.003s / 5)
config.timeout_sec_done = 0.010;
config.retry_count_done = 10;

// Keep timeout_sec_ready >= interval_sec * 2.2 (4.4s for interval_sec = 2.0)
config.timeout_sec_ready = 6.0;

let mut client = RitsuClient::new_with_config(endpoint, 1, config);
```

### Stream Transport Behavior (TCP / UDS)

- **Default Timeouts**: `timeout_sec_join` (also applied to `connect()`), `timeout_sec_done`, and `timeout_sec_exit` default to `1.0s`; `timeout_sec_ready_startup` defaults to `startup_wait_sec`; `timeout_sec_ready` defaults to `interval_sec * 2.2`.
- **No Retries**: Stream transports do not retry `connect()` or retransmit requests. All `retry_count_*` fields default to `0`, and any non-zero `retry_count_*` values set in a custom `RitsuClientConfig` are ignored.
- **Immediate Close on Desynchronization**: On any timeout, unexpected EOF, malformed frame, or `mid`/`cid` mismatch, the client immediately closes the socket (`client.is_connected()` becomes `false`) and returns `MessageType::Error` rather than sending `EXIT` over a potentially desynchronized stream. Calling `client.exit()` afterward safely skips sending `EXIT`.
