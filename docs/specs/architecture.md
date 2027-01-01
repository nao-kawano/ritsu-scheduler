# Architecture

## Structural Diagram

The following diagram shows the structural relationships and ownership between the components.

```mermaid
graph TD
    %% Server Project
    subgraph "ritsu-server-rs (Scheduler)"
        Main[Main]
        EM[EventManager]

        CG[CycleGenerator]
        CT["&laquo;interface&raquo;<br/>CycleTrigger"]
        IT[IntervalTrigger]

        CC[ClientConnector]
        CTr["&laquo;interface&raquo;<br/>ClientTransport"]
        TCo["&laquo;interface&raquo;<br/>TransportControl"]
        UT[UdpTransport]
        TT[TcpTransport]
        UDS[UdsTransport]
        UR[UdpRuntime]
        SR[StreamRuntime]

        Main --> CC
        Main --> CG
        Main --> EM

        CG --> CT
        CT -.-> IT

        CC --> CTr
        CC --> TCo
        CTr -.-> UT
        CTr -.-> TT
        CTr -.-> UDS
        UT --> UR
        TT --> SR
        UDS --> SR
    end

    %% Config Project
    subgraph "ritsu-config-rs (Common)"
        SC[SchedulerConfig]
    end

    %% Core Project
    subgraph "ritsu-core-rs (Core)"
        SCH[Scheduler]
    end

    %% Client Projects
    subgraph "ritsu-client-rs (Rust Client Lib)"
        RCL[Rust Client API]
    end
    subgraph "ritsu-client-py (Python Client)"
        PCL[Python Client API]
    end
    subgraph "ritsu-client-c (C/C++ Client)"
        CCL[C/C++ Client API]
    end

    %% Message Project
    subgraph "ritsu-message-rs (Common)"
        Msg[Message / Framing]
    end

    %% Visualization Project
    subgraph "ritsu-vis-rs (Visualizer)"
        VIS[Visualizer]
    end

    %% Inter-project dependencies
    Main --> SC
    EM -.-> Msg
    EM --> SCH
    CTr -.-> Msg
    RCL -.-> Msg
    VIS --> SCH
    VIS --> SC
    %% for layout
    SCH ~~~ Msg
    PCL ~~~ Msg
    CCL ~~~ Msg

    %% Communication Flow
    CTr <-.->|UDP / TCP / UDS| RCL
    CTr <-.->|UDP / TCP / UDS| PCL
    CTr <-.->|UDP / TCP / UDS| CCL

    %% Styling
    style CT fill:#f9f9f9,stroke:#666,stroke-dasharray: 5 5
    style CTr fill:#f9f9f9,stroke:#666,stroke-dasharray: 5 5
    style TCo fill:#f9f9f9,stroke:#666,stroke-dasharray: 5 5
```
