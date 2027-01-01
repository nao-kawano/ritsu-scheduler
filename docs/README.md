# Documentation

Documentation for Ritsu is organized into **Guides** for users integrating and operating Ritsu, and **Specifications** for internal architecture, communication protocols, and logging details.

## Guides

User-facing guides and configuration references.

- [Getting Started](./guides/getting-started.md)
  - Step-by-step tutorial to add Ritsu scheduling to existing Python scripts, inspect execution logs in `ritsu-vis`, and handle an overrun.
- [Client & Server Configuration](./guides/configuration.md)
  - Configuration for client dependencies, timing, server settings, and command-line overrides.

### Related Quickstarts & SDK Guides

- **Reference Demos**
  - [robot-pipeline](../demo/robot-pipeline/README.md) — 5 Hz Fork-Join DAG coordination (C, Python, Rust)
  - [iceoryx2-pipeline](../demo/iceoryx2-pipeline/README.md) — 10 Hz Control + Data Plane integration (Rust, Python, Eclipse iceoryx2)
- **Client Libraries**
  - [Rust Client (`ritsu-client-rs`)](../ritsu-client-rs/README.md)
  - [Python Client (`ritsu-client-py`)](../ritsu-client-py/README.md)
  - [C/C++ Client (`ritsu-client-c`)](../ritsu-client-c/README.md)

## Specifications

Internal architecture, protocol definitions, and operational specifications.

- [Architecture](./specs/architecture.md)
  - Structural relationships and ownership between components.
- [Message Format](./specs/message-format.md)
  - Message format exchanged between clients and server.
- [Message Sequence](./specs/message-sequence.md)
  - Basic message flow between clients and server.
- [Message Sequence of SKIP Scenario](./specs/message-sequence-skip.md)
  - Advanced message flow for deadline exceeded (`OVERRUN`, `SKIP`, `LATE`).
- [State Management](./specs/state-management.md)
  - State management in the client and server.
- [UDP Packet Loss Recovery](./specs/udp-packet-loss.md)
  - Retransmission control, duplicate discard, and idempotency behavior for packet loss scenarios (UDP).
- [Stream Framing](./specs/stream-framing.md)
  - LF-delimited wire framing, connection lifecycle, and timeout behavior for stream transports (TCP / UDS).
- [Logging Guidelines](./specs/logging.md)
  - Standards for server logs, visualization support, and log rotation.
