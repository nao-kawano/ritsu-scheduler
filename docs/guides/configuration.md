# Client & Server Configuration

The scheduler controls client execution based on periodic cycles and client dependencies.

Each client can be configured with a trigger to determine when it runs.
These triggers can be time-based cycles or the completion of other clients.

## Cycle & Timing Terminology

To understand how the scheduler manages execution, we distinguish between the scheduler's timeline and individual client timing:

### 1. Scheduler Timeline (Cycles)
- **`cycle_time_ms`**: The base time duration of each cycle in milliseconds (e.g., 50ms).
- **`global_cycle`**: The absolute cycle count elapsed since the scheduler started its event loop.
- **`running_cycle`**: The execution cycle count elapsed since the scheduler transitioned to the `Running` state and actively schedules client executions. It starts at `-1` (representing "not started") and increments to `0` at the first running cycle start.

### 2. Client Timing (Start Cycle, Interval & Offset)
- **`start_cycle`**: The initial start cycle number at which the client becomes active in units of running cycles (e.g., `0` for running from the initial cycle, `1` for delaying start by 1 cycle for pipelining).
- **`interval`**: The scheduling interval defining how often the client runs in units of running cycles (e.g., `1` for every cycle, `2` for every other cycle).
- **`offset`**: The phase offset in running cycles applied to the execution timing of the client (`0 <= offset < interval`).

<p align="center">
  <img src="../assets/cycle-terminology.drawio.svg" alt="Overview of Cycles" width="800">
</p>

## Configuration File (TOML)

The scheduler execution rules and server parameters are defined in a TOML configuration file. A sample template is available at [ritsu-server-rs/config.toml](../../ritsu-server-rs/config.toml).

By default, the server reads `config.toml` from the current working directory, but a custom file path can also be specified via command-line options (`--config`).

### Server Configuration (Section: `[server_config]`)

#### Base Cycle Time (Key: `cycle_time_ms`)

- **Requirement**: Required | **Type**: Integer (`u32`) | **Range**: `>= 1` | **Unit**: milliseconds
- Specifies the base duration of each cycle in milliseconds (e.g., `50`).
  - Must not be `0`.
  - The scheduler checks which clients should be run at each cycle.
- **Note:** This is currently implemented using an interval-based trigger.
  - The underlying architecture is designed to support various cycle triggers for future extensibility.

#### Startup Wait Timeout (Key: `startup_timeout_ms`)

- **Requirement**: Optional (Default: `0` / disabled) | **Type**: Integer (`u32`) | **Unit**: milliseconds
- Specifies the maximum time to wait in the `Starting` state before aborting if not all configured clients have joined and become ready (`Active`).
  - Setting `0` or omitting the parameter disables the timeout.
- **Evaluation Timing Note**: Evaluated on the existing periodic cycle-start event (`cycle_time_ms` interval) rather than a dedicated timer. Actual timeout detection occurs on the first cycle boundary after the elapsed time reaches or exceeds the configured value (up to roughly `+ cycle_time_ms` granularity). Small non-zero values (`0 < startup_timeout_ms < cycle_time_ms`) are accepted without validation error and trigger on the first cycle check once elapsed.
- **Trigger Behavior**: Logs unready clients in ascending CID order, emits an `ABORT (Reason: StartupTimeout)` log, and initiates shutdown (`ERROR (reason=StartupTimeout)` to ready clients, or immediate transition to `Exited` if no clients are connected).

#### Shutdown Wait Timeout (Key: `shutdown_timeout_ms`)

- **Requirement**: Optional (Default: `0` / disabled) | **Type**: Integer (`u32`) | **Unit**: milliseconds
- Specifies the maximum time to wait in the `Exiting` state before forcing termination if any clients have not disconnected with `EXIT`.
  - Setting `0` or omitting the parameter disables the timeout.
- **Evaluation Timing Note**: Evaluated on the existing cycle-start event (`cycle_time_ms` interval) with the same cycle-boundary granularity (up to roughly `+ cycle_time_ms`); small non-zero values (`0 < shutdown_timeout_ms < cycle_time_ms`) are accepted and trigger on the first cycle check once elapsed.
- **Trigger Behavior**: Logs remaining non-disconnected clients in ascending CID order, emits an `ABORT (Reason: ShutdownTimeout)` log, and forces transition to `Exited`.

#### Statistics Log Interval (Key: `stats_interval_cycle`)

- **Requirement**: Optional (Default: `0` / disabled) | **Type**: Integer (`u32`) | **Unit**: cycles
- Specifies the interval in running cycles at which the scheduler logs performance statistics for each client.
  - A value of `0` or omitting the parameter disables all statistics logging (including the final shutdown log).
  - If enabled:
    - Logs include metrics like execution time (min, max, average), skip count, late count, and overrun count.
    - Final statistics are also logged when the scheduler shuts down, regardless of the cycle count.

#### Console Log Level (Key: `log_level`)

- **Requirement**: Optional (Default: `"info"`) | **Type**: String
- **Allowed Values**: `"off"`, `"error"`, `"warn"`, `"info"`, `"debug"`, `"trace"` (case-insensitive)
- Specifies the log level for the console (stderr).
  - If omitted, defaults to `"info"`.

#### Log File Directory (Key: `log_file_dir`)

- **Requirement**: Optional (Default: `""` / disabled) | **Type**: String (directory path)
- Specifies the directory path for log files.
  - If omitted or set to an empty string `""`, file logging is disabled.
  - Relative paths are resolved relative to the directory containing the configuration file (in the sample template, this is set to `"./logs"`).

#### File Log Level (Key: `log_file_level`)

- **Requirement**: Optional (Default: `"debug"`) | **Type**: String
- **Allowed Values**: `"off"`, `"error"`, `"warn"`, `"info"`, `"debug"`, `"trace"` (case-insensitive)
- Specifies the log level written to the log file.
  - If omitted, defaults to `"debug"`.
  - Recommended to keep at `"debug"` to ensure detailed `<STAT>` transition events are captured for visualization and post-mortem analysis.

### Server Transport Configuration (Section: `[server_config.transport]`)

Server communication settings are defined in the `[server_config.transport]` sub-table (placed after scalar keys under `[server_config]`) and tagged by `type`:

```toml
# UDP (default)
[server_config.transport]
type = "udp"
addr = "127.0.0.1"
port = 7878

# TCP
[server_config.transport]
type = "tcp"
addr = "127.0.0.1"
port = 7878

# UDS (Unix/Linux SOCK_STREAM)
[server_config.transport]
type = "uds"
path = "/tmp/ritsu.sock"
```

#### Choosing a Transport

| Transport | Characteristics | Recommended Use Cases | Platform / Constraints |
| :--- | :--- | :--- | :--- |
| **`udp`** | Lowest overhead, connectionless datagrams; tolerates transient packet loss via client retransmission. | Ultra-low-latency and short-cycle control on loopback or trusted LANs. | All platforms; packet loss can trigger `Late` cascades (consider `max_consecutive_faults >= 4` to absorb a single retry). |
| **`tcp`** | Reliable, ordered byte stream with `TCP_NODELAY`; eliminates packet-loss `Late` cascades. | Medium-to-long cycles (hundreds of ms to minutes), multi-host deployments, and traversing firewalls, VPNs, or tunnels. | All platforms; slightly higher kernel and connection overhead than UDP or UDS. |
| **`uds`** | Local Unix Domain Socket (`SOCK_STREAM`); combines lossless ordered delivery with low jitter, low overhead, and no port conflicts. | Single-host (or shared-volume container) pipelines on Unix/Linux requiring both speed and zero packet loss. | Same host only; Unix/Linux only (server runtime); socket path `<= 103` UTF-8 bytes. |

#### Transport Protocol (Key: `type`)

- **Requirement**: Required | **Type**: String | **Allowed Values**: `"udp"`, `"tcp"`, `"uds"`
- Specifies the transport protocol for scheduler communication.
- Configuration parsing and validation support all three variants across all platforms (including `ritsu-vis` on Windows). At runtime, `"uds"` (`SOCK_STREAM`) is supported on Unix/Linux servers only.

#### Bind Address (Key: `addr`)

- **Requirement**: Required (for `type = "udp"` and `type = "tcp"`) | **Type**: String (IPv4 address)
- Specifies the IPv4 bind address for the server socket (e.g., `"127.0.0.1"` for loopback-only access, `"0.0.0.0"` for all network interfaces in Docker or multi-host deployments).
- Must be a valid IPv4 address (IPv6 addresses, hostnames, leading-zero octets, and empty strings are rejected).

#### Port (Key: `port`)

- **Requirement**: Required (for `type = "udp"` and `type = "tcp"`) | **Type**: Integer (`u16`) | **Range**: `1` – `65535`
- Specifies the UDP or TCP port number for scheduler communication (e.g., `7878`).
- Must not be `0`.
- **Note:** Ports `1`–`1023` are accepted by validation, though binding them may require elevated privileges depending on the OS.

#### Socket Path (Key: `path`)

- **Requirement**: Required (for `type = "uds"`) | **Type**: String (filesystem path)
- Specifies the Unix Domain Socket (`SOCK_STREAM`) path for server communication (e.g., `"/tmp/ritsu.sock"` or `"./ritsu.sock"`).
- **Validation Rules**:
  - Must not be empty or whitespace-only.
  - Must not contain NUL bytes (`\0`).
  - UTF-8 byte length must be `<= 103` bytes (cross-platform `sun_path` safe limit).
- **Relative Path Resolution**: Relative paths are resolved relative to the directory containing the configuration file (`--config`), matching `log_file_dir`. The server also verifies the resolved path length against the OS `sun_path` limit at startup.
- **Runtime Behavior**: On startup, a stale socket file with no active listener (`ConnectionRefused`) is removed before binding; an actively listening socket or a non-socket file causes startup to fail without removing it. On graceful shutdown, the server removes the socket file it created.

### Client Configuration (Section: `[[client_configs]]`)

Per-client configuration options:

#### Client ID (Key: `client_id`)

- **Requirement**: Required | **Type**: Integer (`u16`) | **Range**: `0` – `999`
- Specifies a unique ID for this client.
  - Used to identify the client in the scheduler communication and dependency resolution.
  - Each client in the configuration must have a distinct ID.

#### Initial Start Cycle (Key: `start_cycle`)

- **Requirement**: Required | **Type**: Integer (`u8`) | **Range**: `0` – `255` | **Unit**: cycles
- Specifies the initial start cycle number in running cycles before the client starts execution.
  - `0`: Starts running from the beginning of the scheduler's running state.
  - `1`: Delays initial activation by 1 running cycle. The client remains inactive during cycle `0` and begins its regular schedule starting from cycle `1`.
  - Useful for pipelining (time-axis interleaving) by staggering duplicate execution chains across consecutive cycles to maximize execution density.

#### Scheduling Interval (Key: `interval`)

- **Requirement**: Required | **Type**: Integer (`u8`) | **Range**: `1` – `255` | **Unit**: cycles
- Specifies how often to run the client in terms of running cycles (e.g., every cycle, every other cycle).
  - Must not be `0`.
  - `1`: Run every running cycle (e.g., every 50ms if `cycle_time_ms = 50`).
  - `2`: Run every other running cycle (e.g., every 100ms if `cycle_time_ms = 50`).

#### Scheduling Offset (Key: `offset`)

- **Requirement**: Required | **Type**: Integer (`u8`) | **Range**: `0 <= offset < interval` | **Unit**: cycles
- Specifies the phase offset in running cycles for when this client starts running.
  - Useful for alternating the execution of clients to distribute load evenly across cycles.
  - `0`: Start running at the beginning of the specified interval.
  - `1`: Start running one running cycle later than the interval boundary.
  - **Constraint**: The offset value must be strictly less than `interval`.

#### Client Dependencies (Key: `depends`)

- **Requirement**: Required | **Type**: Array of Integers (`u16[]`)
- Specifies a list of Client IDs (`client_id`) that must complete execution before this client can run.
- **Validation Rules**:
  - **Same Start Cycle**: All dependent clients must have the same `start_cycle` (`dep.start_cycle == client.start_cycle`).
  - **Same Interval**: All dependent clients must have the same `interval` (`dep.interval == client.interval`).
  - **Offset Order**: Dependent clients must have an `offset` less than or equal to this client's `offset` (`dep.offset <= client.offset`).
  - **No Self / Duplicate Dependencies**: A client cannot depend on itself, and the same dependency cannot appear multiple times.
  - **No Circular Dependencies**: Circular dependencies within the same interval and offset are strictly prohibited.
- **Execution Timing (AND condition)**:
  - This acts as an AND condition; the client only runs if both its interval/offset condition is met and all dependent clients have completed.
  - **Same Phase (`dep.offset == client.offset`)**: The client starts immediately after the dependent client completes in the same cycle (chain execution).
  - **Earlier Phase (`dep.offset < client.offset`)**: The client waits until its own offset is reached, verifying that the dependent client has already completed.
- **Examples**:
  - `[]`: No dependencies. Runs solely based on `interval` and `offset`.
  - `[10]`: Runs after client `10` completes.
  - `[10, 11]`: Runs after both clients `10` and `11` complete.
- **Lifecycle and Reset**:
  - Dependency completion flags are cleared at the start of each client's execution cycle.
  - This ensures that a client always waits for the execution result of the _latest_ execution cycle of its dependencies, preventing premature startup due to leftover completion flags from previous execution cycles.

#### Max Consecutive Faults (Key: `max_consecutive_faults`)

- **Requirement**: Optional (Default: `0` / disabled) | **Type**: Integer (`u8`) | **Range**: `0` – `255`
- Specifies the maximum number of consecutive scheduling faults (`Overrun`, `Late`, or `Skip`) permitted on this client's target cycles before triggering a fail-safe shutdown.
  - Setting `0` or omitting the parameter disables runtime fail-safe monitoring for this client (there is no global server-level default; configure per client).
- **Counting & Reset Semantics**:
  - Evaluated on each of this client's own target cycles (independent of other clients' `interval`).
  - Incremented by `1` whenever the client is in `Overrun`, `Late`, or `Skip` state at cycle start.
  - Reset to `0` **only** upon normal completion (`Running -> Idle`), absorbing transient single-cycle spikes while still detecting chronic overruns, unresponsive hangs, and cascaded skips.
- **No Lower-Bound Constraint**: Any non-zero value (`1`–`255`) is accepted, allowing strict single-fault stops (`1`) on lossless transports such as UDS, TCP, or loopback.
- **UDP Packet Loss Guidance**: Because the Ritsu client libraries default to a `READY` retransmission timeout of `interval_sec * 2.2`, a single lost packet when execution completes late within a target period `T` (e.g., after `0.8T`) can cause up to 3 consecutive `Late` target cycles before recovery (`d + 2.2T < 3.2T < 4.0T`). Over UDP, setting **`4` or higher** is recommended if you want to tolerate a single packet loss retry without triggering fail-safe shutdown.

#### Display Name (Key: `display_name`)

- **Requirement**: Optional (Default: `""`) | **Type**: String | **Constraint**: Max 20 characters
- Specifies a human-readable name for this client.
  - Used by visualization tools (like Ritsu Vis) to identify clients on charts.
  - Does not affect the actual execution of the client in the scheduler.

#### Expected Execution Duration (Key: `expected_duration_ms`)

- **Requirement**: Optional (Default: `0`) | **Type**: Integer (`u32`) | **Unit**: milliseconds
- Specifies the expected execution time for this client in milliseconds.
  - Used by visualization tools (like Ritsu Vis) to display the "planned" execution time on charts.
  - Does not affect the actual execution of the client in the scheduler.

### Pipeline Execution Pattern (Time-Axis Interleaving)

You can achieve pipelined parallel execution by duplicating a task chain and shifting its start cycle:

#### Configuration Example

```toml
# --- Chain 1 (Starts at cycle 0) ---
[[client_configs]]
client_id = 1
start_cycle = 0
interval = 2
offset = 0
depends = []
display_name = "TaskA_1"

[[client_configs]]
client_id = 2
start_cycle = 0
interval = 2
offset = 1
depends = [1]
display_name = "TaskB_1"

# --- Chain 2 (Starts at cycle 1: Interleaved!) ---
[[client_configs]]
client_id = 11
start_cycle = 1
interval = 2
offset = 0
depends = []
display_name = "TaskA_2"

[[client_configs]]
client_id = 12
start_cycle = 1
interval = 2
offset = 1
depends = [11]
display_name = "TaskB_2"
```

#### Execution Timeline

```
running_cycle:           0       1       2       3       4
Chain 1 (start_cycle=0): [ A1 ]  [ B1 ]  [ A1 ]  [ B1 ]  [ A1 ]
Chain 2 (start_cycle=1):   -     [ A2 ]  [ B2 ]  [ A2 ]  [ B2 ]
```

- **Cycle 0**: Only Chain 1 (`TaskA_1`) runs. Chain 2 remains inactive (`running_cycle < start_cycle`).
- **Cycle 1**: Chain 1 executes `TaskB_1`. Chain 2 evaluates its effective cycle as `client_cycle = running_cycle - start_cycle = 1 - 1 = 0`, triggering `TaskA_2` (`0 % 2 == 0`).
- **Cycle 2**: Chain 1 executes `TaskA_1`. Chain 2 executes `TaskB_2` (`1 % 2 == 1`).

## Command-Line Overrides

Server configurations defined in the TOML file can be temporarily overridden at runtime using command-line arguments.

The following table maps each configuration parameter to its corresponding command-line override option:

| Setting | TOML Key (`[server_config]`) | CLI Override Option | Default Value | Description |
| :--- | :--- | :--- | :--- | :--- |
| **Config File Path** | *(N/A)* | `-c`, `--config <FILE>` | `./config.toml` | Path to the TOML configuration file to load. |
| **Console Log Level** | `log_level` | `--log-level <LEVEL>` | `"info"` | Overrides console log level (`off`, `error`, `warn`, `info`, `debug`, `trace`). |
| **Log File Directory** | `log_file_dir` | `--log-file-dir <DIR>` | `""` *(disabled; `"./logs"` in sample)* | Specifies log directory (relative to current working directory) and enables/overrides file logging. |
| **File Log Level** | `log_file_level` | `--log-file-level <LEVEL>` | `"debug"` | Overrides file log level (`off`, `error`, `warn`, `info`, `debug`, `trace`). |
| **Disable File Logging** | *(N/A)* | `--no-log-file` | `false` | Unconditionally disables file logging regardless of TOML settings. |

### Precedence Rules

When both command-line arguments and the configuration file specify a setting, the following precedence order applies:

1. **Command-Line Arguments (CLI)** (Highest priority)
2. **Configuration File (`config.toml`)**
3. **Built-in Application Defaults** (Lowest priority)

Specifically:
- **Console Log Level**: CLI `--log-level` > TOML `log_level` > `"info"`
- **File Log Level**: CLI `--log-file-level` > TOML `log_file_level` > `"debug"`
- **File Logging Activation**:
  - If `--no-log-file` is set, file logging is unconditionally disabled.
  - Otherwise, file logging is enabled if either CLI `--log-file-dir` or TOML `log_file_dir` is non-empty.

### Path Resolution Rules

Relative paths are resolved differently depending on the source to match typical operational expectations:

- **TOML `log_file_dir` and UDS `transport.path`**: Resolved relative to the **directory containing the configuration file (`--config`)**. This ensures predictable behavior when distributing the binary and configuration file together as a package.
- **CLI `--log-file-dir`**: Resolved relative to the **current working directory**, adhering to standard command-line tool conventions.
- Absolute paths are used as-is in both cases.

### Console Level Clamping

Due to `flexi_logger` architecture, the console log stream (`duplicate_to_stderr`) cannot be configured with a more verbose level than the active file log stream.

- If file logging is enabled and the resolved console level is more verbose than the file level (e.g., console `debug` and file `info`), the server automatically **clamps** the console level to match the file level (`info`).
- The startup log banner explicitly reports clamped levels:
  ```
  - Log level: info (clamped from debug)
  - Log file: logs/ritsu-server.log
  - Log file level: info
  ```
- If file logging is disabled, the console log level operates independently without clamping.

For detailed logging formats, asynchronous file I/O, and startup log rotation rules, see [Logging Guidelines](../specs/logging.md).
