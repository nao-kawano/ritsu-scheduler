# Ritsu Client for C/C++

## 1. Overview

`ritsu-client-c` is a lightweight C/C++ client library for the Ritsu process scheduler.

- **Single-Header Library**: The entire library is implemented within `ritsu_client.h`. Simply include it in your project.
- **Zero-Allocation**: Designed for high reliability and embedded systems, using no dynamic memory allocation (`malloc`/`free`).
- **C99/C++ Compatible**: Written in pure C (C99 compatible) and can be used seamlessly in C++ projects.
- **Cross-Platform**: Out-of-the-box support for both Linux (POSIX sockets) and Windows (Winsock2).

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

- **Windows**: You must link against the following system libraries:
  - `ws2_32` (for Winsock2 socket operations)
  - `winmm` (for high-precision multimedia timers)
- **Linux**: No additional system libraries are required.

## 3. Quick Start

Here is a minimal C++ example demonstrating how to initialize the client, join the server, wait for scheduling events in a loop, notify task completion, and exit cleanly:

```cpp
#include <iostream>
#define RITSU_CLIENT_IMPLEMENTATION
#include "ritsu_client.h"

int main() {
    RitsuClient client;

    // Initialize client config (host, port, client_id, interval_sec, startup_wait_sec)
    if (!ritsu_client_init(&client, "127.0.0.1", 7878, 1, 2.0, 60.0)) {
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
    for (int i = 0; i < 5; ++i) {
        RitsuMessage msg;
        if (!ritsu_client_wait_next(&client, &msg)) {
            std::cerr << "Failed to wait next event" << std::endl;
            break;
        }

        if (msg.mtype == RITSU_MSG_START) {
            std::cout << "Got START message, executing task..." << std::endl;
            // Execute your processing logic here
            ritsu_client_notify_done(&client, &msg);
            if (msg.mtype == RITSU_MSG_ERROR) {
                std::cerr << "Failed to notify done or got ERROR" << std::endl;
                break;
            }
        } else if (msg.mtype == RITSU_MSG_ERROR) {
            std::cerr << "Error message received" << std::endl;
            break;
        }
    }

    // Exit cleanly and cleanup socket resources
    ritsu_client_exit(&client);
    ritsu_client_cleanup(&client);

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
build\Release\example_cpp.exe
```

### On Linux (GCC/Clang)

Run the shell script to build:

```bash
chmod +x build.sh
./build.sh
```

After a successful build, run the executable:

```bash
./build/example_cpp
```

## 5. Notes & Platform-specific details

- **High-Precision Windows Timer**: Windows platforms default to a 15.6ms timer resolution. To guarantee 1ms precision for retry and timeout handling, the library dynamically invokes `timeBeginPeriod(1)` and `timeEndPeriod(1)`.
- **Internal Logging and Log Level Control**: The library outputs internal logs to the standard error output (`stderr`) with millisecond-precision timestamps (`HH:MM:SS.mmm [LEVEL]`). You can configure the log level at compile time by defining `RITSU_CLIENT_LOG_LEVEL` before including `ritsu_client.h` (or passing `-DRITSU_CLIENT_LOG_LEVEL=<level>` to your compiler).
  Available log levels:
  - `RITSU_CLIENT_LOG_LEVEL_OFF` (`0`): Completely silent (zero logging overhead).
  - `RITSU_CLIENT_LOG_LEVEL_ERROR` (`1`): Critical error logs only.
  - `RITSU_CLIENT_LOG_LEVEL_WARN` (`2`): Warnings, retries, and mismatches (**Default**).
  - `RITSU_CLIENT_LOG_LEVEL_DEBUG` (`3`): Full communication packet trace (`>> send`, `<< recv`).

  Example (to enable debug tracing):
  ```c
  #define RITSU_CLIENT_LOG_LEVEL RITSU_CLIENT_LOG_LEVEL_DEBUG
  #define RITSU_CLIENT_IMPLEMENTATION
  #include "ritsu_client.h"
  ```
