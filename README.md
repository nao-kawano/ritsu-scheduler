<h1>
  <img src="ritsu-vis-rs/src-tauri/icons/128x128@2x.png" alt="" width="40" align="absmiddle" />
  Ritsu: A Deterministic Process Scheduler
</h1>

<p align="left">
  <img src="https://img.shields.io/badge/License-Apache_2.0-blue.svg" alt="License">
  <img src="https://img.shields.io/badge/Built_with-Rust-orange?logo=rust" alt="Rust">
  <img src="https://img.shields.io/badge/GUI-Tauri-24C8DB?logo=tauri&logoColor=white" alt="Tauri">
  <img src="https://img.shields.io/badge/Platform-Linux%20%7C%20Windows%20%7C%20macOS-lightgrey" alt="Platform">
</p>

A lightweight process scheduler that deterministically coordinates multi-process pipelines based on periodic cycles and DAG dependencies.

![Ritsu Visualizer Screenshot](docs/assets/ritsu-vis_screenshot.png)

Note: Ritsu targets predictable, soft real-time coordination and reproducible execution order across processes, not hard real-time execution guarantees.

## Features

- **Periodic Execution**: Predictable execution based on predefined timing and cycles.
- **Dependency Management**: Flexible scheduling based on client dependencies (sequential and parallel).
- **Fail-Safe & Lifecycle Protection**: Predictable handling of deadline overruns, cycle skips, and stalls, with configurable timeouts and consecutive fault limits for automatic coordinated shutdown.
- **Multi-Language Support**: Lightweight protocol over **UDP**, **TCP**, and **Unix Domain Sockets (UDS)**, with client libraries for **Rust**, **Python**, and **C/C++**.
- **Simulation & Visualization**: Interactive GUI to design and validate schedules before deployment, and analyze actual execution logs against your plan.

**Visualizer Highlights:**

<table>
  <thead>
    <tr>
      <th colspan="2">Create Mode</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td align="center" width="50%">
        <img src="docs/assets/ritsu-vis_create-client-edit.png" width="400" /><br />
        <strong>Client &amp; DAG Configuration</strong><br />
        Design client schedules, DAG dependencies, and fail-safe limits interactively.
      </td>
      <td align="center" width="50%">
        <img src="docs/assets/ritsu-vis_create-realtime-validation.png" width="400" /><br />
        <strong>Real-Time Validation &amp; Planned Load</strong><br />
        Spot deadline overruns, skipped cycles, and peak load immediately while editing.
      </td>
    </tr>
  </tbody>
</table>

<table>
  <thead>
    <tr>
      <th colspan="2">Analyze Mode</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td align="center" width="50%">
        <img src="docs/assets/ritsu-vis_analyze-actual-overlay.png" width="400" /><br />
        <strong>Actual vs. Planned Overlay &amp; Client Stats</strong><br />
        Compare actual runs against your plan at microsecond precision to uncover drift and tight budget margins.
      </td>
      <td align="center" width="50%">
        <img src="docs/assets/ritsu-vis_analyze-system-health.png" width="400" /><br />
        <strong>System Health Overview</strong><br />
        Assess overall stability, session termination status, and per-client health at a glance.
      </td>
    </tr>
    <tr>
      <td align="center" width="50%">
        <img src="docs/assets/ritsu-vis_analyze-events.png" width="400" /><br />
        <strong>Anomaly Filtering &amp; Timeline Jump</strong><br />
        Filter anomalies and jump straight to the exact cycle on the timeline.
      </td>
      <td align="center" width="50%">
        <img src="docs/assets/ritsu-vis_analyze-jitter-concurrency.png" width="400" /><br />
        <strong>Cycle Jitter &amp; Concurrency Analysis</strong><br />
        Measure cycle jitter and compare planned vs. actual concurrency to diagnose load bottlenecks.
      </td>
    </tr>
  </tbody>
</table>

## Why Ritsu?

Keeping multi-language pipelines in sync—whether in robotics, industrial edge AI and visual inspection, or HIL/SIL test benches—gets tricky fast once independent processes start drifting, racing, or overrunning their budgets. Yet adding predictable timing shouldn't require rewriting your existing processes, IPC, and deployment setups, or adopting a full-stack framework.

Ritsu fits alongside your stack as a lightweight, external coordinator:

- **Drop-In & Lightweight**: Keep your launchers and build setups as they are—just add a few lines of standard-library client code over UDP, TCP, or UDS with zero external runtime dependencies.
- **Control-Plane Focus**: Coordinates execution timing, DAG dependencies, and lifecycle states while working seamlessly alongside your data transport (such as [Eclipse iceoryx2](demo/iceoryx2-pipeline/README.md), ROS topics, shared memory, or custom IPC).
- **Deterministic & Fail-Safe**: Handles overruns and cycle skips predictably, supporting both automatic fail-safe shutdown and safe client-side recovery.
- **Simulate Before You Deploy**: Visually design and validate schedules in `ritsu-vis`, then verify actual runtime logs against your plan.

## Quickstart

Experience Ritsu's deterministic scheduling through self-contained reference demos. Each demo isolates its own build artifacts and dependencies, and runs with a single script.

> **Want to try `ritsu-vis` without building?** Download a pre-built package from [GitHub Releases](https://github.com/nao-kawano/ritsu-scheduler/releases) and open the bundled `samples/` logs directly in **Analyze** mode.
>
> **Ready to add Ritsu to your own scripts?** Follow the step-by-step [Getting Started Guide](docs/guides/getting-started.md).

### Available Demos

| Demo | Focus | Stack |
| :--- | :--- | :--- |
| **[robot-pipeline](demo/robot-pipeline/README.md)** | 5 Hz **Fork-Join DAG** coordination (zero external dependencies) | C, Python, Rust |
| **[iceoryx2-pipeline](demo/iceoryx2-pipeline/README.md)** | 10 Hz **Control + Data Plane** integration with fallback, `SKIP` recovery, and `E-STOP` | Rust, Python, [Eclipse iceoryx2](https://iceoryx.io/) ([GitHub](https://github.com/eclipse-iceoryx/iceoryx2)) |

**Prerequisites:** Rust (>= 1.85) and Python (>= 3.12) for all demos, plus a C/C++ compiler with CMake (>= 3.14) for C-based demos (`robot-pipeline`). See each demo's README for OS-specific setup (e.g., `venv` on Linux).

### Run & Inspect

1. **Run a demo** (automatically builds and launches `ritsu-server` and all client nodes in dedicated console windows):
   - **Windows (PowerShell):**
     ```powershell
     # e.g., demo/robot-pipeline or demo/iceoryx2-pipeline
     cd demo/robot-pipeline
     .\run_demo.ps1
     ```
   - **Linux / macOS (Bash):**
     ```bash
     # e.g., demo/robot-pipeline or demo/iceoryx2-pipeline
     cd demo/robot-pipeline
     ./run_demo.sh
     ```

2. **Inspect with the visualizer (`ritsu-vis`)**:  
   Launch `ritsu-vis` and open `demo/<demo-name>/logs/ritsu-server.log` in **Analyze** mode to inspect scheduled vs. actual timelines, timing statistics, and anomaly events:
   - **Pre-built binary (Windows / Linux x64):** Download the latest release from [GitHub Releases](https://github.com/nao-kawano/ritsu-scheduler/releases) and run `ritsu-vis.exe` (Windows) or `./ritsu-vis.AppImage` (Linux x64).
   - **From source (Windows / Linux / macOS, requires Rust >= 1.94, Node.js >= 22.12):**
     ```bash
     # Install frontend dependencies (first time only)
     npm --prefix ritsu-vis-rs install

     # Launch visualizer in development mode
     npm --prefix ritsu-vis-rs run tauri dev
     ```

Refer to each demo's guide in the table above for architecture diagrams, OS-specific prerequisites, and cycle-by-cycle scenario details.

## Client Scheduling

The sequence diagram below illustrates how Ritsu schedules clients.
For more details, see the [documentation](./docs/README.md).

### Example Scenario: A -> (B, C)

- Client A starts periodically.
- Clients B and C start simultaneously once A completes.

```mermaid
sequenceDiagram
  participant S as Scheduler (Ritsu)
  participant A as Client A
  participant B as Client B
  participant C as Client C

  A -) S: READY
  B -) S: READY
  C -) S: READY

  Note over S: Time-based trigger -> Run A
  S --) A: START
  Note over A: Processing...
  A -) S: DONE

  Note over S: Dependency check -> Run B and C
  S --) B: START
  S --) C: START
  A -) S: READY (Next cycle)
  Note over B,C: Processing...

  B -) S: DONE
  B -) S: READY (Next cycle)
  C -) S: DONE
  C -) S: READY (Next cycle)
```

## Repository Structure

- **[ritsu-config-rs](./ritsu-config-rs)**: Common configuration structures and validation logic shared between the scheduler and visualization tools.
- **[ritsu-core-rs](./ritsu-core-rs)**: The core scheduling logic. Manages client scheduling states and dependency resolution.
- **[ritsu-server-rs](./ritsu-server-rs)**: The Ritsu scheduler server. Responsible for client management, timing control, and coordinating execution with the core scheduler.
- **[ritsu-message-rs](./ritsu-message-rs)**: Common message types and serialization protocol used for server-client communication.
- **[ritsu-client-rs](./ritsu-client-rs)**: Client library for Rust.
- **[ritsu-client-py](./ritsu-client-py)**: Client library for Python.
- **[ritsu-client-c](./ritsu-client-c)**: Client library for C/C++.
- **[ritsu-vis-rs](./ritsu-vis-rs)**: Tauri-based visualizer application for schedule configuration, simulation, execution log analysis, and timing statistics.
- **[demo](./demo)**: Reference demos showcasing multi-language DAG orchestration and external data-plane integration.

## Documentation

See the [docs](./docs/README.md) directory for detailed specifications and guides.

## License

This project is licensed under the Apache License, Version 2.0. See the [LICENSE](LICENSE) file for details.
