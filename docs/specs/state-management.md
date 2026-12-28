# State Management

This document describes state management of Ritsu, which manages multiple clients and
controls the execution of each client.

Understanding both client-side and server-side state management is
essential for developing and maintaining Ritsu effectively.

## Client Side

This section details the state management on the client-side,
illustrating the execution flow that each client should implement.

```mermaid
stateDiagram-v2
    [*] --> Connecting
    note left of Connecting : (entry) Send JOIN,version=1

    Connecting --> [*] : Recv ERROR,reason=...
    Connecting --> Ready : Recv JOINED,version=1
    note left of Ready : (entry) Send READY

    state Active {
        Ready --> Running : Recv START,cycle=N (running_cycle)
        Ready --> Ready : Recv SKIP,cycle=N or LATE,cycle=N (running_cycle)

        Running --> Idle : Execution Complete
        note right of Idle : (entry) Send DONE

        Idle --> Ready : Recv OK
    }

    Active --> Disconnecting : Recv ERROR or client error
    note left of Disconnecting : (entry) Send EXIT

    Disconnecting --> [*] : Recv OK
```

## Server Side

This section explains how the server manages the states of each client internally.

Understanding the server-side state management is critical for ensuring proper coordination and
control of clients.

```mermaid
stateDiagram-v2
    [*] --> None
    None --> Sync : Recv JOIN / Send JOINED
    Sync --> Ready : Recv READY

    Sync --> None : Recv EXIT / Send OK
    Sync --> Exiting : going to shutdown
    Active --> Exiting : going to shutdown
    Exiting --> None : Recv EXIT / Send OK
    Active --> None : Recv EXIT / Send OK

    state Active {
        note right of Ready : hold response until cycle and dependency met
        Ready --> Running : cycle and dependency met / Send START
        Running --> Idle : Recv DONE / Send OK
        Idle --> Ready : Recv READY

        Ready --> Skip : cycle skipped / Send SKIP
        Skip --> Ready : Recv READY

        Running --> Overrun : detected overrun
        Overrun --> Late : Recv DONE / Send OK
        Overrun --> Idle : Recv READY / Send LATE
        Idle --> Late : missed READY for next cycle
        Late --> Idle : Recv READY / Send LATE
    }
```

Note:

- None
  - Client is Disconnected.
  - Server is waiting for `JOIN`.
- Sync
  - Client is Connecting.
  - Server is waiting for `READY`.
- Ready
  - Client is Ready.
  - Server holds the response until the target cycle starts and all dependencies are met.
- Running
  - Client is Running.
  - Server is waiting for `DONE`.
- Idle
  - Client is Idle.
  - Server is waiting for `READY`.
- Overrun
  - Client is Running (or waiting for a lost `START` response).
  - Server detected an overrun and is waiting for `DONE`.
    - An overrun occurs when the previous execution has not completed by the start of the next cycle.
    - If `READY` is received while in `Overrun` (e.g., retransmitted after a lost `START` packet), the server transitions to `Idle` and responds with `LATE` so the client can immediately send a new `READY` for the next cycle.
- Skip
  - Client is Idle.
  - Server skips the run for the current cycle. The Server sends `SKIP` to the client and waits for `READY` again.
  - This happens when the client is ready, but the execution is skipped due to any of the following:
    - The client's dependencies that run in a different cycle (different offset) are not met (e.g., the preceding client is still running).
    - Other clients in the same cycle (same offset) are not ready (e.g., they are still running from the previous cycle, or haven't sent a `READY` request yet).
    - A preceding client in the same cycle is skipped, cascading the skip state to its same-cycle (same-offset, internally *floating*) descendants.
- Late
  - Client is Idle.
  - Server skips the run for the current cycle. It waits for `READY` and responds with `LATE`.
  - This happens when:
    - The server has not received `READY` by the start of the current cycle and keeps waiting for `READY`.
    - The server detected that an overrun client is complete and is waiting for `READY`.
- Exiting
  - Client is Disconnecting.
  - Server is waiting for `EXIT`.
  - **Note on Server Shutdown**: Based on the request-response model, shutdown notifications are delivered exclusively via `ERROR` responses.
    - Clients in the `Ready` state (waiting for response) receive an immediate `ERROR` and transition to `Exiting`.
    - Other connected clients transition to `Exiting` after receiving an `ERROR` in response to their next request (typically `READY`).
    - Late-arriving unjoined clients (`None`) sending `JOIN` while the server is `Exiting` also receive an immediate `ERROR` carrying the exit reason so they terminate without waiting; duplicate `JOIN` requests from already-joined clients (`Sync`, `Active`, or `Exiting`) are dropped without response.

### Server Lifecycle & Fail-Safe Transitions

In addition to per-client states, the server maintains an overall manager state (`Starting`, `Running`, `Exiting`, `Exited`) that governs startup synchronization, runtime fail-safe monitoring, and graceful shutdown.

```mermaid
stateDiagram-v2
    [*] --> Starting
    Starting --> Running : All clients Active
    Starting --> Exiting : StartupTimeout or Shutdown (clients connected)
    Starting --> Exited : StartupTimeout or Shutdown (no clients connected)

    Running --> Exiting : ClientExit, CycleLimitReached, FailSafe, or Shutdown
    Running --> Exited : Shutdown / ClientExit (no remaining clients)

    Exiting --> Exited : All clients None or ShutdownTimeout
    Exited --> [*]
```

- **Cycle-Event Driven Checks**: Startup timeout, runtime fail-safe evaluation, and shutdown timeout are all evaluated on the existing periodic cycle-start event (`cycle_time_ms` interval) with no dedicated watchdog timer.
- **Startup Timeout (`Starting`)**: When `startup_timeout_ms > 0` and elapsed time since startup reaches or exceeds the threshold, the server logs unready clients in ascending CID order, emits `ABORT (Reason: StartupTimeout)`, sets `exit_reason` to `StartupTimeout`, and enters `Exiting` (or `Exited` immediately if no clients are active).
- **Runtime Fail-Safe (`Running`)**: Evaluated **after** scheduling `on_start()`, updating statistics, and generating `START` / `SKIP` responses for the current cycle so that cycle responses and transition logs are never dropped. Each client with `max_consecutive_faults > 0` on its target cycle increments its consecutive fault counter when in `Overrun`, `Late`, or `Skip`; the counter resets to `0` only on normal `Running -> Idle` completion. Evaluation runs in ascending CID order: all clients reaching their threshold in the same cycle are logged, and the lowest CID is deterministically chosen for `ABORT (Reason: FailSafe, CID:XXX)` and `ERROR (reason=FailSafe, cid=XXX)`.
- **Shutdown Timeout (`Exiting`)**: When `shutdown_timeout_ms > 0` and elapsed time since entering `Exiting` reaches or exceeds the threshold, the server logs remaining non-`None` clients in ascending CID order, emits `ABORT (Reason: ShutdownTimeout)`, and forces transition to `Exited`.
- **Invalid-State Requests**: Across all manager states (`Starting`, `Running`, `Exiting`, `Exited`), client requests that are invalid for the current client or manager state—excluding valid retransmission cases (see [udp-packet-loss.md](./udp-packet-loss.md))—are dropped without response. `ERROR` responses are reserved for protocol version mismatches during `Starting` and shutdown notifications (`Exiting`).
- **Process Exit Code**: Controlled operational stops—including `StartupTimeout`, `FailSafe`, and `ShutdownTimeout`—terminate with `ExitCode::SUCCESS`, reserving non-zero exit codes for fatal startup or configuration failures.
