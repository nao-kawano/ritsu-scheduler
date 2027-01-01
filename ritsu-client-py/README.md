# Ritsu Client for Python

## 1. Overview

`ritsu-client-py` is a lightweight Python client library for the Ritsu process scheduler.

- **Deterministic & Synchronous**: Orchestrates client execution through explicit `wait_next()` and `notify_done()` cycles.
- **Multiple Transports**: Supports datagram **UDP**, stream **TCP** (`TCP_NODELAY`), and stream **Unix Domain Sockets (UDS)** (`SOCK_STREAM`, Unix/Linux).
- **Zero External Dependencies**: Implemented in pure Python using only standard libraries.
- **Standard Packaging**: Easily installable into your Python environment via `pip` or direct Git URLs.
- **Cross-Platform**: Works across Linux and Windows (with automatic 1ms timer precision handling on Windows). Specifying `UdsEndpoint` on non-Unix platforms returns an error on `join()`.

## 2. Installation / Setup

You can install the client directly from the repository.

### Standard Installation

```bash
# From the repository root
pip install ./ritsu-client-py
```

### Editable (Development) Installation

If you are developing or modifying the client library itself:

```bash
pip install -e ./ritsu-client-py
```

### Direct Git Installation

You can also install the client directly from GitHub:

```bash
pip install "git+https://github.com/nao-kawano/ritsu-scheduler.git#subdirectory=ritsu-client-py"
```

## 3. Quick Start

Here is a minimal example demonstrating how to connect to the scheduler server, participate in the deterministic scheduling loop, and exit cleanly:

```python
import sys
import time
from ritsu_client import LogLevel, ResponseType, RitsuClient, UdpEndpoint

def main():
    # Select transport endpoint: UdpEndpoint, TcpEndpoint, or UdsEndpoint (Unix only)
    endpoint = UdpEndpoint("127.0.0.1", 7878)
    # endpoint = TcpEndpoint("127.0.0.1", 7878)
    # endpoint = UdsEndpoint("/tmp/ritsu.sock")

    # Initialize client (endpoint, client_id, interval_sec, startup_wait_sec)
    client = RitsuClient(
        endpoint,
        client_id=1,
        interval_sec=2.0,
        startup_wait_sec=60.0,
        log_level=LogLevel.WARN,
    )

    # Join the scheduler server
    if not client.join():
        print("Failed to join server", file=sys.stderr)
        return -1

    print("Successfully joined the server!")

    # Main execution loop
    max_iterations = 5
    for iteration in range(max_iterations):
        # Wait for the next scheduling event
        resp_type, extras = client.wait_next()
        cycle = extras.get("cycle", "N/A")

        if resp_type == ResponseType.START:
            print(f"[{iteration}] Got START (cycle={cycle}), running execution...")

            # Simulate or run actual execution logic here
            time.sleep(0.4)

            # Notify execution completion to the scheduler
            done_resp = client.notify_done()
            if done_resp == ResponseType.ERROR:
                print(
                    f"[{iteration}] Failed to notify done or received ERROR",
                    file=sys.stderr,
                )
                break
        elif resp_type == ResponseType.SKIP:
            print(f"[{iteration}] Got SKIP (cycle skipped, cycle={cycle}), waiting for next cycle...")
        elif resp_type == ResponseType.LATE:
            print(f"[{iteration}] Got LATE (cycle={cycle}), waiting for next cycle...")
        else:
            reason = extras.get("reason", "unknown")
            print(
                f"[{iteration}] Received error or unexpected response: {resp_type.value} (reason: {reason})",
                file=sys.stderr,
            )
            break

    # Exit cleanly and close socket resources
    client.exit()
    print("Exited cleanly.")
    return 0

if __name__ == "__main__":
    raise SystemExit(main())
```

## 4. Running the Standalone Test Client

`ritsu_client.py` includes a standalone runner for quick sanity checks and connection testing without writing extra code.

You can execute it directly to test communication with a running Ritsu server:

```bash
# Display help and available options
python -m ritsu_client --help

# Run over UDP (default)
python -m ritsu_client --transport udp --host 127.0.0.1 --port 7878 --client-id 1 --interval-sec 2.0 --proc-time-sec 0.4 --proc-count 5

# Run over TCP
python -m ritsu_client --transport tcp --host 127.0.0.1 --port 7878 --client-id 1

# Run over UDS (Unix/Linux)
python -m ritsu_client --transport uds --uds-path /tmp/ritsu.sock --client-id 1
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
- `--log-level`: Internal log verbosity: `off`, `error`, `warn`, `debug` (default: `warn`).

## 5. Notes & Configuration

### High-Precision Windows Timer

Windows platforms default to a 15.6ms timer resolution. To request 1ms timer resolution for retry and timeout handling, the library dynamically invokes `timeBeginPeriod(1)` and `timeEndPeriod(1)` via `ctypes` on Windows targets.

### Internal Logging and Log Level Control

The client routes internal diagnostic and protocol logs to standard error (`sys.stderr`) with millisecond-precision timestamps (`HH:MM:SS.mmm [LEVEL]`), leaving standard output clean for domain logic.

Available log levels (`LogLevel`):
- `LogLevel.OFF` (`0`): Completely silent.
- `LogLevel.ERROR` (`1`): Critical error logs only (e.g., socket failures, protocol errors).
- `LogLevel.WARN` (`2`): Warnings, packet retransmissions, and client ID mismatches (**Default**).
- `LogLevel.DEBUG` (`3`): Full communication packet trace (`>> send`, `<< recv`).

Example:
```python
from ritsu_client import LogLevel, RitsuClient, UdpEndpoint

client = RitsuClient(
    UdpEndpoint("127.0.0.1", 7878),
    client_id=1,
    interval_sec=2.0,
    startup_wait_sec=60.0,
    log_level=LogLevel.DEBUG,
)
```

### Timeout and Retry Customization

Communication timeouts and retry counts can be customized using `RitsuClientConfig.for_endpoint(...)` with `RitsuClient(..., config=config)`, or by updating `client.config` directly:

```python
from ritsu_client import RitsuClient, RitsuClientConfig, UdpEndpoint

endpoint = UdpEndpoint("127.0.0.1", 7878)
config = RitsuClientConfig.for_endpoint(endpoint, 2.0, 60.0)

# Relax DONE timeout and retries for high-jitter UDP environments (default: 0.003s / 5)
config.timeout_sec_done = 0.010
config.retry_count_done = 10

# Keep timeout_sec_ready >= interval_sec * 2.2 (4.4s for interval_sec = 2.0)
config.timeout_sec_ready = 6.0

client = RitsuClient(endpoint, 1, config=config)
```

### Stream Transport Behavior (TCP / UDS)

- **Default Timeouts**: `timeout_sec_join` (also applied to `connect()`), `timeout_sec_done`, and `timeout_sec_exit` default to `1.0s`; `timeout_sec_ready_startup` defaults to `startup_wait_sec`; `timeout_sec_ready` defaults to `interval_sec * 2.2`.
- **No Retries**: Stream transports do not retry `connect()` or retransmit requests. All `retry_count_*` fields default to `0`, and any non-zero `retry_count_*` values set in a custom `RitsuClientConfig` are ignored.
- **Immediate Close on Desynchronization**: On any timeout, unexpected EOF, malformed frame, or `mid`/`cid` mismatch, the client immediately closes the socket (`client.is_connected()` becomes `False`) and returns `ResponseType.ERROR` rather than sending `EXIT` over a potentially desynchronized stream. Calling `client.exit()` afterward safely skips sending `EXIT`.
