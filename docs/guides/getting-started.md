# Getting Started

When two scripts run on independent `sleep` loops, small timing drifts add up quickly—causing executions to slip out of phase or run in the wrong order.

In this tutorial, you will integrate Ritsu into a minimal two-script Python pipeline so both scripts run on a shared 200 ms (5 Hz) timeline in strict sequential order. Along the way, you will design a schedule, adapt a basic loop, run the pipeline, inspect execution logs in `ritsu-vis`, and trigger an intentional overrun to see how Ritsu contains delays.

## What You Will Build

Ritsu acts as a lightweight, non-intrusive control plane. You keep your existing launchers and data transport (shared memory, queues, sockets, files, or IPC like [Eclipse iceoryx2](../../demo/iceoryx2-pipeline/README.md)), while Ritsu coordinates *when* each client runs over UDP, TCP, or Unix Domain Sockets (this tutorial uses UDP).

Here is the pipeline you will build:

```mermaid
flowchart LR
    subgraph C0["Each 200 ms Cycle (5 Hz)"]
        direction LR
        P["1. Producer (CID 10)<br/>~30 ms work (50 ms budget)"]
        C["2. Consumer (CID 11)<br/>~50 ms work (70 ms budget)"]
    end
    S["ritsu-server<br/>(UDP :7878)"]
    S -- "START" --> P
    P -- "DONE -> START" --> C
```

- **Cycle time**: `200 ms` (5 Hz)
- **Producer (`CID 10`)**: Runs at the start of every cycle (~30 ms of simulated work, planned duration `50 ms`).
- **Consumer (`CID 11`)**: Starts immediately after `Producer` finishes (~50 ms of simulated work, planned duration `70 ms`).

For simplicity, the scripts do not exchange payload data. That keeps the focus on timing coordination; in a real pipeline, your existing data path remains unchanged alongside Ritsu.

## Prerequisites & Setup

### 1. Ritsu Binaries (`ritsu-server` and `ritsu-vis`)

Download the pre-built packages for Windows or Linux x64 from [GitHub Releases](https://github.com/nao-kawano/ritsu-scheduler/releases) and extract them to a convenient location:

- **Scheduler server**: `ritsu-server.exe` (Windows) or `./ritsu-server` (Linux x64; run `chmod +x ritsu-server` if needed).
- **Visualizer GUI**: `ritsu-vis.exe` (Windows) or `./ritsu-vis.AppImage` (Linux x64; pass `--appimage-extract-and-run` if FUSE is unavailable).

> **Building from source (macOS or custom builds):** With Rust >= 1.85, build the server with `cargo build --release --package ritsu-server`. See the [root README](../../README.md#run--inspect) for building `ritsu-vis` from source.

### 2. Python Client Library

Install the pure-Python client (`ritsu-client`, zero external dependencies, requires **Python >= 3.12**) directly from GitHub:

```bash
pip install "git+https://github.com/nao-kawano/ritsu-scheduler.git#subdirectory=ritsu-client-py"
```

> **Note:** If your distribution marks the system Python as externally managed (PEP 668), create and activate a virtual environment first (`python3 -m venv .venv && source .venv/bin/activate`).

Create a clean working directory for the tutorial files:

```bash
mkdir ritsu-tutorial
cd ritsu-tutorial
```

## Step 1: Design the Schedule

You can create the schedule visually in `ritsu-vis` (**Create** mode) to inspect dependency arrows, timing budgets, and real-time validation warnings before saving it as `config.toml`—or skip ahead and write the file directly if you are working in a headless environment.

### Using `ritsu-vis` (Create Mode)

1. **Clear the sample schedule**: `ritsu-vis` opens with a sample configuration by default. Click **`New`** in the top-right toolbar, then click **`Confirm New`** to start with a blank schedule.
2. **Set the base cycle time**: Change **`Cycle(ms)`** in the top-left to `200`.
3. **Enable file logging**: Click **`Server` → `Settings...`**. Under **Logging & Statistics**, set **`Log directory`** to `./logs`, then click **`Apply`** (`Transport` defaults to `UDP` / `127.0.0.1` / `7878`, and **`File level`** defaults to `debug`).
4. **Add and configure both clients**:
   - Click **`+ Add Client`** in the left pane, click the new card to open **`Edit Client`**, set **`Name`** to `Producer`, **`CID`** to `10`, and **`Duration (ms)`** to `50`, then click **`Apply`** (`Start Cycle: 0`, `Interval: 1`, and `Offset: 0` remain at their defaults).
   - Click **`+ Add Client`** again, open **`Edit Client`**, set **`Name`** to `Consumer`, **`CID`** to `11`, **`Duration (ms)`** to `70`, and **`Depends`** to `10`, then click **`Apply`**.
5. **Verify and save**: Confirm the dependency arrow and simulated timeline look right, then click **`Save`** to write `ritsu-tutorial/config.toml`.

![Designing the Producer-Consumer schedule in ritsu-vis Create mode](../assets/guides/getting-started/create-schedule.png)

### Configuration File (`config.toml`)

Saving from `ritsu-vis` produces (or you can manually save) the following `ritsu-tutorial/config.toml`:

```toml
[server_config]
cycle_time_ms = 200
log_level = "info"
log_file_dir = "./logs"
log_file_level = "debug"

[server_config.transport]
type = "udp"
addr = "127.0.0.1"
port = 7878

[[client_configs]]
client_id = 10
start_cycle = 0
interval = 1
offset = 0
depends = []
display_name = "Producer"
expected_duration_ms = 50

[[client_configs]]
client_id = 11
start_cycle = 0
interval = 1
offset = 0
depends = [10]
display_name = "Consumer"
expected_duration_ms = 70
```

Key fields used here:

- `cycle_time_ms = 200`: Base duration of each cycle (5 Hz).
- `log_file_dir = "./logs"` and `log_file_level = "debug"`: Writes detailed transition logs so `ritsu-vis` **Analyze** mode can overlay planned and actual timelines.
- `depends = [10]`: Holds `Consumer` until `Producer` reports completion in the same cycle.
- `display_name` and `expected_duration_ms`: Optional metadata used by `ritsu-vis` for labels, simulation frames, and budget statistics. Give `expected_duration_ms` some headroom above typical execution time (here +20 ms) to absorb OS sleep jitter without triggering false exceedances.

For all configuration keys, validation rules, and CLI override precedence, see [Client & Server Configuration](./configuration.md).

## Step 2: Adapt Your Existing Scripts

### Before and After

A typical periodic script looks like this:

```python
# Before: independent sleep loop (drifts over time, no ordering guarantee)
while True:
    do_work()
    time.sleep(0.2)
```

Integrating Ritsu requires only three small changes:

1. **Join once at startup**: Call `client.join()` before entering your loop.
2. **Replace `sleep` with `wait_next()` / `notify_done()`**: Block on `client.wait_next()` at the top of the loop, and call `client.notify_done()` immediately after your work finishes.
3. **Handle responses and exit cleanly**: Branch on `START`, `SKIP`, `LATE`, and `ERROR`, and call `client.exit()` in a `finally` block.

### `producer.py` (CID 10)

Save the following as `ritsu-tutorial/producer.py`. It executes ~30 ms of work per cycle (within its 50 ms planned duration) and keeps running until the server shuts down or you press `Ctrl+C`:

```python
import sys
import time
from ritsu_client import ResponseType, RitsuClient, UdpEndpoint


def main() -> int:
    client = RitsuClient(
        UdpEndpoint("127.0.0.1", 7878),
        client_id=10,
        interval_sec=0.2,
        startup_wait_sec=30.0,
    )

    if not client.join():
        print("[Producer] Failed to join server", file=sys.stderr)
        return 1

    print("[Producer] Joined server (CID 10). Waiting for cycle start...", flush=True)

    try:
        while True:
            resp_type, extras = client.wait_next()

            if resp_type == ResponseType.START:
                running_cycle = int(extras.get("cycle", -1))
                work_sec = 0.03
                start = time.perf_counter()
                time.sleep(work_sec)
                elapsed_ms = (time.perf_counter() - start) * 1000.0
                print(f"[Producer] Cycle {running_cycle:02d}: done in {elapsed_ms:.1f} ms", flush=True)

                if client.notify_done() == ResponseType.ERROR:
                    print("[Producer] Received ERROR on notify_done, exiting.", flush=True)
                    break

            elif resp_type in (ResponseType.SKIP, ResponseType.LATE):
                running_cycle = extras.get("cycle", "?")
                print(f"[Producer] Cycle {running_cycle}: received {resp_type.value}", flush=True)

            else:
                reason = extras.get("reason", "unknown")
                print(f"[Producer] Stopping ({resp_type.value}, reason={reason})", flush=True)
                break

    except KeyboardInterrupt:
        print("[Producer] Interrupted, exiting.", flush=True)
    finally:
        client.exit()

    return 0


if __name__ == "__main__":
    sys.exit(main())
```

### `consumer.py` (CID 11)

Save the following as `ritsu-tutorial/consumer.py`. It executes ~50 ms of work (within its 70 ms planned duration) after `Producer` finishes, then exits after Cycle 9 (10 cycles total), which triggers a clean coordinated shutdown across the server and `Producer`:

```python
import sys
import time
from ritsu_client import ResponseType, RitsuClient, UdpEndpoint

STOP_AFTER_CYCLE = 9  # Run cycles 0..9 (10 cycles total)


def main() -> int:
    client = RitsuClient(
        UdpEndpoint("127.0.0.1", 7878),
        client_id=11,
        interval_sec=0.2,
        startup_wait_sec=30.0,
    )

    if not client.join():
        print("[Consumer] Failed to join server", file=sys.stderr)
        return 1

    print("[Consumer] Joined server (CID 11). Waiting for Producer...", flush=True)

    try:
        while True:
            resp_type, extras = client.wait_next()

            if resp_type == ResponseType.START:
                running_cycle = int(extras.get("cycle", -1))
                start = time.perf_counter()
                time.sleep(0.05)
                elapsed_ms = (time.perf_counter() - start) * 1000.0
                print(f"[Consumer] Cycle {running_cycle:02d}: done in {elapsed_ms:.1f} ms", flush=True)

                if client.notify_done() == ResponseType.ERROR:
                    print("[Consumer] Received ERROR on notify_done, exiting.", flush=True)
                    break

                if running_cycle >= STOP_AFTER_CYCLE:
                    print(f"[Consumer] Reached cycle {running_cycle}, shutting down.", flush=True)
                    break

            elif resp_type in (ResponseType.SKIP, ResponseType.LATE):
                running_cycle = extras.get("cycle", "?")
                print(f"[Consumer] Cycle {running_cycle}: received {resp_type.value}", flush=True)

            else:
                reason = extras.get("reason", "unknown")
                print(f"[Consumer] Stopping ({resp_type.value}, reason={reason})", flush=True)
                break

    except KeyboardInterrupt:
        print("[Consumer] Interrupted, exiting.", flush=True)
    finally:
        client.exit()

    return 0


if __name__ == "__main__":
    sys.exit(main())
```

> **Note:** `wait_next()` returns a `(ResponseType, dict)` tuple, whereas `notify_done()` returns a `ResponseType` directly. See the [Python Client README](../../ritsu-client-py/README.md) for TCP/UDS endpoints, logging levels, timeout/retry customization, and CLI diagnostics.

### Using Rust or C/C++?

The scheduling lifecycle is identical across all supported languages:

| Step | Python ([`ritsu-client-py`](../../ritsu-client-py/README.md)) | Rust ([`ritsu-client-rs`](../../ritsu-client-rs/README.md)) | C/C++ ([`ritsu-client-c`](../../ritsu-client-c/README.md)) |
| :--- | :--- | :--- | :--- |
| **Endpoint** | `endpoint = UdpEndpoint(host, port)` | `let endpoint = RitsuEndpoint::udp(host, port);` | `RitsuEndpoint endpoint = ritsu_endpoint_udp(host, port);` |
| **Initialize** | `RitsuClient(endpoint, cid, interval_sec, startup_wait_sec)` | `RitsuClient::new(endpoint, cid, interval_sec, startup_wait_sec)` | `ritsu_client_init(&client, &endpoint, cid, interval_sec, startup_wait_sec)` |
| **Join** | `client.join()` | `client.join()` | `ritsu_client_join(&client)` |
| **Wait for Trigger** | `resp_type, extras = client.wait_next()` | `let msg = client.wait_next();` | `ritsu_client_wait_next(&client, &msg)` |
| **Notify Completion** | `client.notify_done()` | `client.notify_done()` | `ritsu_client_notify_done(&client, &msg)` |
| **Exit** | `client.exit()` | `client.exit()` | `ritsu_client_exit(&client); ritsu_client_cleanup(&client);` |

Switch transports by swapping the endpoint helper for TCP (`TcpEndpoint` / `RitsuEndpoint::tcp` / `ritsu_endpoint_tcp`) or UDS (`UdsEndpoint` / `RitsuEndpoint::uds` / `ritsu_endpoint_uds`).

## Step 3: Run the Pipeline

Open three terminals inside `ritsu-tutorial/` and start the server and both scripts (on Windows, use `.\ritsu-server.exe --config config.toml` and replace the path as needed):

```bash
# Terminal 1: Start the scheduler server
/path/to/ritsu-server --config config.toml
```

```bash
# Terminal 2: Start Producer (CID 10)
python producer.py
```

```bash
# Terminal 3: Start Consumer (CID 11)
python consumer.py
```

**Startup order does not matter.** The server holds at its startup barrier (`Waiting for clients: CID [010, 011]...`) until both scripts join and report ready, then launches Cycle 0 together.

Once running, `Producer` and `Consumer` alternate strictly inside each 200 ms cycle:

```text
# Terminal 2 (Producer)
[Producer] Joined server (CID 10). Waiting for cycle start...
[Producer] Cycle 00: done in 30.3 ms
[Producer] Cycle 01: done in 30.4 ms
...
[Producer] Cycle 09: done in 30.4 ms
[Producer] Stopping (ERROR, reason=ClientExit)
```

```text
# Terminal 3 (Consumer)
[Consumer] Joined server (CID 11). Waiting for Producer...
[Consumer] Cycle 00: done in 50.4 ms
[Consumer] Cycle 01: done in 50.4 ms
...
[Consumer] Cycle 09: done in 50.4 ms
[Consumer] Reached cycle 9, shutting down.
```

When `Consumer` exits after Cycle 9, `ritsu-server` transitions to `Exiting`, notifies `Producer` to stop gracefully, and exits cleanly once both clients disconnect. You should now see `ritsu-tutorial/logs/ritsu-server.log`.

## Step 4: Inspect Execution Logs in `ritsu-vis`

Launch `ritsu-vis`, switch to **Analyze** mode, and open `ritsu-tutorial/logs/ritsu-server.log`.

On the timeline, verify the following:

- **Planned vs. Actual alignment**: Actual execution bars (~30 ms for `Producer` and ~50 ms for `Consumer`) stay well within their 50 ms and 70 ms durations on every cycle, with `Consumer` starting immediately ahead of its planned frame as soon as `Producer` finishes.
- **Dependency arrows**: Arrows connect the end of each `Producer` execution to the start of `Consumer` within the same cycle.
- **Available slack**: Planned work totals 120 ms inside each 200 ms cycle, leaving 80 ms of planned slack (and ~120 ms of actual headroom) before the next cycle boundary.
- **Statistics (optional)**: Click the chart icon on the `CLIENTS` header or any client card to open the statistics panel for budget coverage, WCET, and jitter summaries.

![Normal Producer-Consumer execution timeline in ritsu-vis Analyze mode](../assets/guides/getting-started/analyze-normal.png)

### Try an Intentional Overrun

To see how Ritsu behaves when a client misses its deadline, edit one line in `producer.py` so Cycle 3 takes `250 ms` (exceeding the `200 ms` cycle time):

```python
# Change this line in producer.py:
work_sec = 0.25 if running_cycle == 3 else 0.03
```

Re-run the three terminals from Step 3, then open the updated `ritsu-tutorial/logs/ritsu-server.log` in `ritsu-vis` **Analyze** mode.

You will see the following sequence unfold on a single timeline:

1. **Cycles 0–2**: Both clients execute normally.
2. **Cycle 3**: `Producer` takes ~250 ms and crosses into Cycle 4. Because `Producer` overran, `Consumer` does not execute for Cycle 3.
3. **Cycle 4**: At the start of Cycle 4, `ritsu-server` marks `Producer` as `Overrun` and immediately sends `SKIP` to `Consumer` so the stale dependency does not cascade into a delayed execution. Once `Producer` finishes and calls `wait_next()`, it receives `LATE` and waits for Cycle 5.
4. **Cycles 5–9**: Both clients automatically resynchronize and resume normal sequential execution.

```text
# Terminal 2 (Producer, excerpt)
[Producer] Cycle 02: done in 30.4 ms
[Producer] Cycle 03: done in 250.4 ms
[Producer] Cycle 4: received LATE
[Producer] Cycle 05: done in 30.4 ms
```

```text
# Terminal 3 (Consumer, excerpt)
[Consumer] Cycle 02: done in 50.4 ms
[Consumer] Cycle 4: received SKIP
[Consumer] Cycle 05: done in 50.4 ms
```

![Cycle 3 overrun, Cycle 4 SKIP and LATE markers, and Cycle 5 recovery in ritsu-vis Analyze mode](../assets/guides/getting-started/analyze-overrun.png)

> **Note (Fail-Safe Protection):** A single overrun is safely absorbed as shown above. If you want Ritsu to automatically shut down the pipeline when faults repeat or a client stalls, configure [`max_consecutive_faults`](./configuration.md#max-consecutive-faults-key-max_consecutive_faults) along with [`startup_timeout_ms`](./configuration.md#startup-wait-timeout-key-startup_timeout_ms) and [`shutdown_timeout_ms`](./configuration.md#shutdown-wait-timeout-key-shutdown_timeout_ms).

## Going Further

This tutorial used a minimal two-client chain, but the same configuration model supports richer schedules:

- **Multi-Rate & Load Balancing**: Mix clients with different frequencies and stagger execution across cycles using `interval` and `offset` ([Client Timing](./configuration.md#2-client-timing-start-cycle-interval--offset)).
- **Fork-Join DAGs**: Fan out to parallel clients and wait for all branches to finish before running a downstream client ([`robot-pipeline`](../../demo/robot-pipeline/README.md)).
- **Pipelined Execution**: Overlap replicated dependency chains across cycles with `start_cycle` ([Pipeline Execution Pattern](./configuration.md#pipeline-execution-pattern-time-axis-interleaving)).

## Next Steps

- [Client & Server Configuration](./configuration.md) — Full TOML schema, validation rules, fail-safe thresholds, and CLI overrides.
- [robot-pipeline Demo](../../demo/robot-pipeline/README.md) — Multi-language 5 Hz Fork-Join DAG (C, Python, Rust) with zero external dependencies.
- [iceoryx2-pipeline Demo](../../demo/iceoryx2-pipeline/README.md) — Pairing Ritsu's control plane with Eclipse iceoryx2 shared memory, fallback, and `SKIP` recovery.
- [Message Sequence of SKIP Scenario](../specs/message-sequence-skip.md) — Exact protocol behavior behind `Overrun`, `SKIP`, and `LATE`.
- [Documentation Index](../README.md) — Browse all guides, SDK READMEs, and internal specifications.
