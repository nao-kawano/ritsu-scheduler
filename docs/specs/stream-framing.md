# Stream Framing

This document defines the wire framing, timeout behavior, and connection lifecycle for stream-oriented transports (`tcp` and `uds` / `SOCK_STREAM`).

Because stream transports guarantee reliable, ordered byte delivery without preserving message boundaries, Ritsu applies a minimal LF-delimited framing layer on top of [message-format.md](./message-format.md).

> **Note:** This specification applies specifically to **stream-oriented** transports (`type = "tcp"` and `type = "uds"`). For datagram-based UDP transport (`type = "udp"`), which handles packet loss via retransmission and duplicate discard, see [UDP Packet Loss Recovery](./udp-packet-loss.md).

## Wire Format

Each message is encoded as an ASCII message string followed by a single LF (`\n`, `0x0A`) delimiter:

```
Frame:
  <Message>\n
```

- **Strict LF Termination**: Only LF (`\n`, `0x0A`) is permitted as the frame delimiter. CRLF (`\r\n`) is **not** accepted because CR (`\r`, `0x0D`) and LF (`\n`, `0x0A`) are disallowed inside message payloads (including `Extras`).
- **Example**: `JOIN@1:001,version=1\n`
- **Maximum Frame Length**: `513` bytes (`MESSAGE_LEN_MAX` = `512` bytes + `1` byte LF delimiter).
- **Empty Frames**: Bare delimiters (e.g., `\n`) are invalid.

## Decoding & Error Handling

- **Partial and Coalesced Reads**: Receivers must handle both fragmented delivery (a single frame split across multiple `read()` calls) and coalesced delivery (multiple frames, or a complete frame plus the prefix of the next frame, returned in a single `read()` call).
- **Malformed Frames**: On any of the following conditions, the receiver logs a warning and **immediately closes the stream connection** to prevent stream desynchronization:
  - Exceeding `513` bytes without encountering `\n` (`FrameTooLong`).
  - Invalid UTF-8 byte sequences (`InvalidUtf8`).
  - Empty lines, embedded `\r` (including CRLF), or message syntax violations (`Parse`).

## Timeouts & No Retransmission

Because TCP and UDS guarantee reliable, ordered delivery, clients do **not** perform packet-loss retransmission on stream transports.

- **No Automatic Retry**: `retry_count_*` defaults to `0` on stream transports. Any non-zero `retry_count_*` supplied through a custom client configuration is ignored.
- **No Connection Retry**: Connection establishment (`connect()`) is not retried automatically; the server is expected to be listening before clients start. `timeout_sec_join` applies to both connection establishment and the `JOIN` / `JOINED` exchange.

### Guidelines

- `JOIN`
  - Timeout: `1.0s` (`timeout_sec_join`, also applied to `connect()`)
  - Retries: `0`
  - On expiration: close socket and error/terminate
- `READY` (before cyclic operation / startup phase)
  - Timeout: `startup_wait_sec` (`timeout_sec_ready_startup`)
  - Retries: `0`
  - On expiration: close socket and error/terminate
- `READY` (in cyclic operation)
  - Timeout: `2.2x` the client execution interval (`interval_sec * 2.2`, `timeout_sec_ready`)
    - **Note**: Covers a skipped cycle plus the preceding client's execution time in the next active cycle.
  - Retries: `0`
  - On expiration: close socket and error/terminate
- `DONE`
  - Timeout: `1.0s` (`timeout_sec_done`)
  - Retries: `0`
  - On expiration: close socket and error/terminate
- `EXIT`
  - Timeout: `1.0s` (`timeout_sec_exit`)
  - Retries: `0`
  - On expiration: close socket and terminate

### Desynchronization Guard (Client)

Unlike UDP (which discards responses with mismatched `MessageID` as duplicates), any timeout, unexpected EOF, malformed frame, or mismatched `MessageID` / `ClientID` on a stream transport indicates stream desynchronization or peer failure. The client must **immediately close the socket** and return an error rather than attempting to send `EXIT` over a potentially desynchronized stream.

## Server Connection Lifecycle & Session Management

- **Session Binding**: The server binds a stream connection to a `ClientID` upon receiving `JOIN`. Binding occurs regardless of protocol version compatibility so that `ERROR` responses (e.g., `reason=IncompatibleVersion`) are delivered back over the same connection.
- **Session Protection & Duplicate `JOIN` Rejection**:
  - If an unbound connection sends any non-`JOIN` message (`READY`, `DONE`, `EXIT`, etc.)—regardless of whether the target `ClientID` is already bound—the server logs a warning and immediately closes/deregisters the connection without forwarding the message to `EventManager`.
  - If an unbound connection sends a duplicate `JOIN` for a `ClientID` that is already bound to an active connection, the server logs a warning and immediately closes/deregisters the **new** connection without forwarding the `JOIN` to `EventManager`, leaving the existing connection untouched.
  - If a bound connection sends a message whose `ClientID` does not match its bound `ClientID`, the server logs a warning and immediately closes/deregisters that connection without forwarding the message to `EventManager`.
- **No Mid-Run Reconnection**: The scheduler protocol does not support mid-run client reconnection. Once a client has entered `Active` / `Running` and disconnects, any subsequent `JOIN` on a new connection is dropped by `EventManager` (causing the reconnecting client to time out and fail), while the server detects the failure via `startup_timeout_ms`, `max_consecutive_faults`, or `shutdown_timeout_ms`. (New connections after closure are only meaningful when the `ClientID` is still `None`, e.g., after an `IncompatibleVersion` rejection during `Starting` or to receive `ERROR` during `Exiting`.)
- **Graceful Shutdown (`EXIT`)**: After sending `OK` in response to `EXIT`, the server does not immediately force-close the connection and waits for the client to close it.
- **Unexpected Disconnection & Slow Consumers**: On EOF, I/O error, malformed frame, or outbound write buffer overflow (slow consumer), the server deregisters and closes the connection. The `ClientID` mapping is removed only if it still points to that closed connection (preventing accidental removal of a replacement connection). Disconnection handling is isolated to the transport layer and does **not** directly notify `EventManager`; fault detection remains governed by `startup_timeout_ms`, `max_consecutive_faults`, and `shutdown_timeout_ms`.
- **Concurrent Connection Limit**: The server enforces a maximum concurrent connection guard (`MAX_CONNECTIONS = 1024`). Connections accepted beyond this limit are immediately closed with a warning log.

## Transport-Specific Behavior

### TCP (`type = "tcp"`)

- Both the server (on every accepted socket) and clients must enable `TCP_NODELAY` to avoid Nagle / Delayed ACK latency jitter.

### UDS (`type = "uds"`, Unix/Linux `SOCK_STREAM`)

- **Relative Path Resolution**: Relative socket paths in `config.toml` are resolved relative to the directory containing the configuration file (`--config`).
- **Path Length Limit**: Configuration validation enforces a cross-platform `sun_path` safe limit of `103` UTF-8 bytes. The server also verifies the resolved path length against the OS `sun_path` limit at startup.
- **Stale Socket Handling**: On startup, if the target path already exists and is a socket file, the server probes it with `connect()`.
  - Only when `connect()` returns `ConnectionRefused` (indicating a stale socket with no active listener) does the server remove the file before binding.
  - If another process is actively listening, or if the path points to a regular file or directory, startup fails without removing it.
- **Cleanup on Shutdown**: On graceful shutdown, the server removes (`unlink`) the socket file it created.
