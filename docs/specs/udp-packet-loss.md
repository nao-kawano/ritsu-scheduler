# UDP Packet Loss Recovery

This document outlines the expected behavior during UDP packet loss
based on the state management and message format definitions.

> **Note:** This specification applies specifically to the **UDP** transport (`type = "udp"`). For stream-oriented transports (`tcp` and `uds`), which provide reliable ordered delivery without retransmission, see [Stream Framing](./stream-framing.md).

## Retransmission Control

### Retransmission

- The client retransmits if there is no response from the server.
- The retransmission interval and number of retries are defined as guidelines according to the message type.
- **NOTE**:
  - For cyclic operations, the client employs a request-response model.
  - It sends a request and waits for a response. If a response is not received within a timeout period, it retransmits the request.

#### Guidelines

- `JOIN`
  - Retransmission interval: `3ms` (`0.003s`)
  - Number of retries: `5`
  - On expiration: Error/Terminate
- `READY` (before cyclic operation / startup phase)
  - Retransmission interval: `5s` (`5.0s` default)
    - **Note**: A multi-second interval is used during startup to accommodate the system-wide startup sequence and minimize network load until all clients are ready.
  - Number of retries: Derived from `startup_wait_sec / 5.0` (retries until cyclic operation starts or the configured startup wait time expires)
  - On expiration: sends `EXIT`
- `READY` (in cyclic operation)
  - Retransmission timeout: Set to a value longer than two execution cycles with a safety margin (default: `2.2x` the client execution interval, e.g., `220ms` when `interval=2` and `cycle_time_ms=50`).
    - **Note**: This coefficient of `2.2` (or greater) is required to prevent unexpected timeouts
      during execution skips (where the client must wait for a skipped cycle plus the preceding client's execution time in the next active cycle).
  - Number of retries: `3`
  - On expiration: sends `EXIT`
- `DONE`
  - Retransmission interval: `3ms` (`0.003s`)
  - Number of retries: `5`
  - On expiration: sends `EXIT`
- `EXIT`
  - Retransmission interval: `3ms` (`0.003s`)
  - Number of retries: `5`
  - On expiration: terminate

### Duplicate Discard

- The client assigns a unique `MessageID` to each request (see [message-format.md](./message-format.md)).
  - **Important**: The same `MessageID` MUST be used for retransmissions of the same request.
  - A new `MessageID` is assigned when sending a new request (e.g., for the next cycle).
- The server includes the `MessageID` of the corresponding request in the response.
- The client checks the ID in the response:
  - Discards responses that do not match the current waiting `MessageID`.

## Packet Loss Scenarios

Refer to [state-management.md](./state-management.md) for state definitions.

### Upstream Case (Client to Server)

The server does not receive the client's request.

- `JOIN`
  - Server state: `None`
  - Action: Server ignores the lost packet.
  - Recovery: Client retransmits `JOIN`. Server receives it, sends `JOINED`, and transitions to `Sync`.
  - Duplicate: If Server receives `JOIN` while in `Sync`, it resends `JOINED`.
- `READY` (before cyclic operation)
  - Server state: `Sync`
  - Action: Server keeps waiting.
  - Recovery: Client retransmits `READY`. Server receives it, transitions to `Ready` (internal wait).
  - Duplicate: If Server receives `READY` while in `Ready`, holds response to client.
- `READY` (in cyclic operation)
  - Server state: `Idle`
  - Action: Server does not receive `READY`. At the start of the next cycle, the server transitions the client state from `Idle` to `Late`.
  - Recovery:
    - The client's request times out (after >2 execution cycles). The client retransmits `READY` with the same `MessageID`.
    - The server, now in the `Late` state for that client, receives the retransmitted `READY`.
    - The server responds with `LATE,cycle=...`, including the `MessageID` of the request.
    - The client receives `LATE`, sends a new `READY` for the next cycle, and waits again.
  - Duplicate: If Server receives `READY` while in `Ready`, holds response to client.
- `DONE`
  - Server state: `Running`
  - Action: Server keeps waiting. If the next cycle starts before `DONE` is received, the server transitions the client state to `Overrun`.
  - Recovery: Client retransmits `DONE`. Server receives it, sends `OK`, and transitions to `Idle` (or `Late` if `Overrun` occurred).
  - Duplicate: If Server receives `DONE` while in `Idle` (already processed), it resends `OK`.
- `EXIT`
  - Server state: Any
  - Action: Server keeps current state.
  - Recovery: Client retransmits `EXIT`. Server sends `OK` and transitions to `None`.
  - Duplicate: If Server receives `EXIT` while in `None`, it resends `OK` to confirm termination.

### Downstream Case (Server to Client)

The server receives the client's request, but the client does not receive the response.

- `JOIN`
  - Server state: `Sync` (Transitioned from `None`)
  - Action: Client does not receive the response.
  - Recovery: Client retransmits `JOIN`. Server receives duplicate `JOIN`.
  - Duplicate: Server keeps current state and resends `JOINED,version=...`.
- `READY` (before cyclic operation)
  - Server state: `Ready` (Transitioned from `Sync`)
  - Action: Client does not receive the response.
  - Recovery: Client retransmits `READY`. Server receives duplicate `READY`.
  - Duplicate: Server keeps current state and resends `START,cycle=...` (or holds response if trigger is not ready).
- `READY` (in cyclic operation)
  - Server state: `Running`, `Overrun`, `Skip` or `Idle` (Transitioned from `Ready`, `Running`, `Ready` or `Late`)
  - Action: Client does not receive the response (`START`, `SKIP` or `LATE`).
  - Recovery: Client retransmits `READY` after timeout. Server receives duplicate `READY`.
  - Duplicate:
    - If Server state is `Running`, keeps current state and resends `START,cycle=...`.
    - If Server state is `Overrun` (e.g., `START` was lost and the next cycle started before the client's `READY` retransmission timeout), transitions to `Idle` and responds with `LATE,cycle=...`, including the `MessageID` of the request. The client receives `LATE`, sends a new `READY` for the next cycle, and waits again.
    - If Server state is `Skip` or `Idle`, transitions to `Ready` and waits for the next cycle.
      - (Note: This simplifies server logic. The client won't be notified about the missed `SKIP`/`LATE`.)
- `DONE`
  - Server state: `Idle` (Transitioned from `Running`)
  - Action: Client does not receive the response.
  - Recovery: Client retransmits `DONE`. Server receives duplicate `DONE`.
  - Duplicate: Server keeps current state and resends `OK`.
- `EXIT`
  - Server state: `None`
  - Action: Client does not receive the response.
  - Recovery: Client retransmits `EXIT`. Server receives duplicate `EXIT`.
  - Duplicate: Server keeps current state and resends `OK`.

## Session Protection (Source Address Validation)

Because UDP is connectionless, the server protects each client session at the transport layer by pinning a `CID` to its sender `SocketAddr` (`IP:port`).

- **First `JOIN` Binding**:
  - When a `JOIN` arrives for an unbound `CID`, the UDP transport binds that `CID` to the sender's `SocketAddr` for sending responses and validating subsequent packets.
  - Non-`JOIN` messages (`READY`, `DONE`, `EXIT`, etc.) for an unbound `CID` do not create a session binding; they are logged with a warning and dropped immediately at the UDP transport layer without being forwarded to `EventManager`.
- **Same-Sender Retransmission Compatibility**:
  - For an already-bound `CID`, all client messages (`JOIN`, `READY`, `DONE`, `EXIT`) arriving from the bound `SocketAddr` are forwarded to the state manager, preserving UDP retransmission recovery.
- **Unexpected Sender Discard**:
  - Any client message (`JOIN`, `READY`, `DONE`, `EXIT`) for an already-bound `CID` arriving from a different `SocketAddr` is logged with a warning and dropped immediately at the UDP transport layer.
  - The existing session binding is not overwritten and the message is not forwarded to the state manager, preventing duplicate process launches or stray packets from hijacking or polluting an active session.
- **Trade-off on `IncompatibleVersion`**:
  - The UDP transport does not inspect outgoing response payloads (such as `ERROR,reason=IncompatibleVersion`) to clear a bound `SocketAddr`, keeping protocol reason strings out of the transport layer and avoiding per-send payload inspection.
  - Because UDP clients typically use ephemeral source ports, restarting a client after fixing a version mismatch produces a new `SocketAddr` that will be dropped while the server remains running. Recover from this by restarting the server (or allowing `startup_timeout_ms` to expire).

## Summary of Server Responsibilities

1. **Idempotency**:
   - The server handles duplicate requests based on its current state.
   - It ensures the response includes the `MessageID` from the request so the client can verify it.
2. **State Consistency**:
   - The server must ensure that retransmissions do not cause invalid state transitions (e.g., starting a new cycle prematurely).
3. **Session Protection**:
   - The UDP transport pins each `CID` to the sender `SocketAddr` of its first `JOIN`, drops non-`JOIN` packets for unbound `CID`s, and drops packets for bound sessions arriving from any other address.
