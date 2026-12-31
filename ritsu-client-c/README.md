# Ritsu Client for C/C++

## 1. Overview

`ritsu-client-c` is a lightweight C/C++ client library for the Ritsu process scheduler.

- **Deterministic & Synchronous**: Orchestrates client execution through explicit `ritsu_client_wait_next()` and `ritsu_client_notify_done()` cycles.
- **Multiple Transports**: Supports datagram **UDP**, stream **TCP** (`TCP_NODELAY`), and stream **Unix Domain Sockets (UDS)** (`SOCK_STREAM`, Unix/Linux).
- **Single-Header & Zero-Allocation**: The entire library lives in `ritsu_client.h` with no dynamic memory allocation (`malloc`/`free`).
- **C99/C++ Compatible**: Written in pure C (C99 compatible) and usable seamlessly in C++ projects.
- **Cross-Platform**: Works across Linux (POSIX sockets) and Windows (Winsock2, with automatic 1ms timer precision handling). Specifying `ritsu_endpoint_uds()` on non-Unix platforms returns an error on `ritsu_client_join()`.

## 2. Installation / Setup

To use this library, copy `ritsu_client.h` into your source tree.

In exactly **one** C or C++ source file, define `RITSU_CLIENT_IMPLEMENTATION` before including `ritsu_client.h` to instantiate the implementation:

```c
#define RITSU_CLIENT_IMPLEMENTATION
#include "ritsu_client.h"
```

In other source files, simply include the header normally:

```c
#include "ritsu_client.h"
```

### Linker Requirements

- **Windows**: Link against the following system libraries:
  - `ws2_32` (for Winsock2 socket operations)
  - `winmm` (for high-precision multimedia timers)
- **Linux**: No additional system libraries are required.

## 3. Quick Start

Here is a minimal C++ example demonstrating how to connect to the scheduler server, participate in the deterministic scheduling loop, and exit cleanly:

```cpp
#define RITSU_CLIENT_IMPLEMENTATION
#include "ritsu_client.h"

#include <chrono>
#include <iostream>
#include <thread>

int main() {
    // Select transport endpoint: udp, tcp, or uds (Unix only)
    RitsuEndpoint endpoint = ritsu_endpoint_udp("127.0.0.1", 7878);
    // RitsuEndpoint endpoint = ritsu_endpoint_tcp("127.0.0.1", 7878);
    // RitsuEndpoint endpoint = ritsu_endpoint_uds("/tmp/ritsu.sock");

    // Initialize client (client, endpoint, client_id, interval_sec, startup_wait_sec)
    RitsuClient client;
    if (!ritsu_client_init(&client, &endpoint, 1, 2.0, 60.0)) {
        std::cerr << "Initialization failed" << std::endl;
        return -1;
    }

    // Join the scheduler server
    if (!ritsu_client_join(&client)) {
        std::cerr << "Failed to join server" << std::endl;
        ritsu_client_cleanup(&client);
        return -1;
    }
    std::cout << "Successfully joined the server!" << std::endl;

    // Main execution loop
    const int max_iterations = 5;
    for (int iteration = 0; iteration < max_iterations; ++iteration) {
        // Wait for the next scheduling event
        RitsuMessage msg;
        ritsu_client_wait_next(&client, &msg);
        const char* cycle = ritsu_client_get_extra(&msg, "cycle");

        if (msg.mtype == RITSU_MSG_START) {
            std::cout << "[" << iteration << "] Got START (cycle=" << (cycle ? cycle : "N/A") << "), running execution..." << std::endl;

            // Simulate or run actual execution logic here
            std::this_thread::sleep_for(std::chrono::milliseconds(400));

            // Notify execution completion to the scheduler
            ritsu_client_notify_done(&client, &msg);
            if (msg.mtype == RITSU_MSG_ERROR) {
                std::cerr << "[" << iteration << "] Failed to notify done or received ERROR" << std::endl;
                break;
            }
        } else if (msg.mtype == RITSU_MSG_SKIP) {
            std::cout << "[" << iteration << "] Got SKIP (cycle skipped, cycle=" << (cycle ? cycle : "N/A") << "), waiting for next cycle..." << std::endl;
        } else if (msg.mtype == RITSU_MSG_LATE) {
            std::cout << "[" << iteration << "] Got LATE (cycle=" << (cycle ? cycle : "N/A") << "), waiting for next cycle..." << std::endl;
        } else {
            const char* reason = ritsu_client_get_extra(&msg, "reason");
            std::cerr << "[" << iteration << "] Received error or unexpected response: "
                      << ritsu_client_get_msg_str(msg.mtype)
                      << " (reason: " << (reason ? reason : "unknown") << ")" << std::endl;
            break;
        }
    }

    // Exit cleanly and release socket resources
    ritsu_client_exit(&client);
    ritsu_client_cleanup(&client);
    std::cout << "Exited cleanly." << std::endl;

    return 0;
}
```

## 4. Running the Example

You can build and run the provided C++ example program using CMake.

First, navigate to the `examples` directory:

```bash
cd examples
```

### On Windows (MSVC)

Run the batch file to configure and build the project using Visual Studio 2022:

```cmd
build_vs2022.bat
```

After a successful build, run the executable:

```cmd
build\Release\example_cpp.exe --transport udp --host 127.0.0.1 --port 7878 --client-id 1
```

### On Linux (GCC/Clang)

Run the shell script to build:

```bash
chmod +x build.sh
./build.sh
```

After a successful build, run the executable:

```bash
# Display help and available options
./build/example_cpp --help

# Run over UDP (default)
./build/example_cpp --transport udp --host 127.0.0.1 --port 7878 --client-id 1 --interval-sec 2.0 --proc-time-sec 0.4 --proc-count 5

# Run over TCP
./build/example_cpp --transport tcp --host 127.0.0.1 --port 7878 --client-id 1

# Run over UDS (Unix/Linux)
./build/example_cpp --transport uds --uds-path /tmp/ritsu.sock --client-id 1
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
- `-h`, `--help`: Display help and available options.

## 5. Notes & Configuration

### High-Precision Windows Timer

Windows platforms default to a 15.6ms timer resolution. To request 1ms timer resolution for retry and timeout handling, the library dynamically invokes `timeBeginPeriod(1)` and `timeEndPeriod(1)` on Windows targets.

### Internal Logging and Log Level Control

The client routes internal diagnostic and protocol logs to standard error (`stderr`) with millisecond-precision timestamps (`HH:MM:SS.mmm [LEVEL]`), leaving standard output clean for domain logic. Configure the log level at compile time by defining `RITSU_CLIENT_LOG_LEVEL` before including `ritsu_client.h` (or passing `-DRITSU_CLIENT_LOG_LEVEL=<level>`):

- `RITSU_CLIENT_LOG_LEVEL_OFF` (`0`): Completely silent (zero logging overhead).
- `RITSU_CLIENT_LOG_LEVEL_ERROR` (`1`): Critical error logs only.
- `RITSU_CLIENT_LOG_LEVEL_WARN` (`2`): Warnings, retransmissions, and client ID mismatches (**Default**).
- `RITSU_CLIENT_LOG_LEVEL_DEBUG` (`3`): Full communication packet trace (`>> send`, `<< recv`).

Example:
```c
#define RITSU_CLIENT_LOG_LEVEL RITSU_CLIENT_LOG_LEVEL_DEBUG
#define RITSU_CLIENT_IMPLEMENTATION
#include "ritsu_client.h"
```

### Timeout and Retry Customization

Communication timeouts and retry counts can be customized using `ritsu_client_config_init()` with `ritsu_client_init_with_config()`, or by updating `client.config` directly:

```c
RitsuEndpoint endpoint = ritsu_endpoint_udp("127.0.0.1", 7878);
RitsuClientConfig config;
ritsu_client_config_init(&config, &endpoint, 2.0, 60.0);

// Relax DONE timeout and retries for high-jitter UDP environments (default: 0.003s / 5)
config.timeout_sec_done = 0.010;
config.retry_count_done = 10;

// Keep timeout_sec_ready >= interval_sec * 2.2 (4.4s for interval_sec = 2.0)
config.timeout_sec_ready = 6.0;

RitsuClient client;
ritsu_client_init_with_config(&client, &endpoint, 1, &config);
```

### Stream Transport Behavior (TCP / UDS)

- **Default Timeouts**: `timeout_sec_join` (also applied to `connect()`), `timeout_sec_done`, and `timeout_sec_exit` default to `1.0s`; `timeout_sec_ready_startup` defaults to `startup_wait_sec`; `timeout_sec_ready` defaults to `interval_sec * 2.2`.
- **No Retries**: Stream transports do not retry `connect()` or retransmit requests. All `retry_count_*` fields default to `0`, and any non-zero `retry_count_*` values set in a custom `RitsuClientConfig` are ignored.
- **Immediate Close on Desynchronization**: On any timeout, unexpected EOF, malformed frame, or `mid`/`cid` mismatch, the client immediately closes the socket (`ritsu_client_is_connected(&client)` becomes `false`) and sets `msg.mtype = RITSU_MSG_ERROR` rather than sending `EXIT` over a potentially desynchronized stream. Calling `ritsu_client_exit(&client)` afterward safely skips sending `EXIT`.
