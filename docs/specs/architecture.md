# Architecture

## Structural Diagram

The following diagram shows the structural relationships and ownership between the components.

```mermaid
graph TD
    %% Server Project
    subgraph "rt-server-rs (Scheduler)"
        Main[Main]
        EM[EventManager]

        CG[CycleGenerator]
        CT["&laquo;interface&raquo;<br/>CycleTrigger"]
        IT[IntervalTrigger]

        CC[ClientConnector]
        CTr["&laquo;interface&raquo;<br/>ClientTransport"]
        UT[UdpTransport]

        Main --> CC
        Main --> CG
        Main --> EM

        CG --> CT
        CT -.-> IT

        CC --> CTr
        CTr -.-> UT
    end

    %% Config Project
    subgraph "rt-config-rs (Common)"
        SC[SchedulerConfig]
    end

    %% Core Project
    subgraph "rt-core-rs (Core)"
        SCH[Scheduler]
    end

    %% Client Projects
    subgraph "rt-client-rs (Rust Client Lib)"
        RCL[Rust Client API]
    end
    subgraph "rt-client-py (Python Client)"
        PCL[Python Client API]
    end
    subgraph "rt-client-c (C/C++ Client)"
        CCL[C/C++ Client API]
    end

    %% Message Project
    subgraph "rt-message-rs (Common)"
        Msg[Message Struct / Types]
    end

    %% Visualization Project
    subgraph "rt-vis-rs (Visualizer)"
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
    UT <-.->|UDP| RCL
    UT <-.->|UDP| PCL
    UT <-.->|UDP| CCL

    %% Styling
    style CT fill:#f9f9f9,stroke:#666,stroke-dasharray: 5 5
    style CTr fill:#f9f9f9,stroke:#666,stroke-dasharray: 5 5
```
