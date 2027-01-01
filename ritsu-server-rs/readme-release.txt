Ritsu Server
==================================================

Ritsu Server is the core server component of Ritsu Scheduler.

■ How to Run

This program is a console application.
Run it from a terminal so that you can see the log output and keep the window open in case of errors.

By default, the server loads "config.toml" from the current working directory.

Windows (Command Prompt / PowerShell):

    .\ritsu-server.exe
    .\ritsu-server.exe --config path\to\your_config.toml
    .\ritsu-server.exe --log-level debug --no-log-file

Linux (Terminal):

    ./ritsu-server
    ./ritsu-server --config path/to/your_config.toml
    ./ritsu-server --log-level debug --no-log-file

If "./ritsu-server" lacks execute permission after extraction, run "chmod +x ritsu-server" first.

Common command-line options:
- -c, --config <FILE>       : Path to the configuration file (default: ./config.toml).
- --log-level <LEVEL>       : Override console log level (off, error, warn, info, debug, trace).
- --log-file-dir <DIR>      : Specify log output directory to enable or override file logging.
- --log-file-level <LEVEL>  : Override file log level (default: debug).
- --no-log-file             : Disable file logging regardless of configuration.
- -h, --help                : Show help information.

■ Log Output & Rotation

When file logging is enabled (the default sample config sets log_file_dir = "./logs"), logs are written asynchronously to "ritsu-server.log" located relative to the configuration file.
On each startup, existing logs are automatically shifted into backup files (up to 5 generations: ritsu-server.1.log through ritsu-server.5.log) to prevent data loss.

■ Prerequisites

To run the server with default settings, "config.toml" must be located in the same directory as this executable.
Please copy or edit the provided sample config.toml before running.
Alternatively, you can specify any configuration file path using the options above.

■ Documentation

For detailed specifications and further details, please refer to the documents in the "docs/" directory of the GitHub repository.
Particularly useful documents include:
- docs/guides/getting-started.md : Step-by-step tutorial for integrating scripts and analyzing logs.
- docs/guides/configuration.md   : Configuration rules, transport options (UDP/TCP/UDS), and CLI overrides.
- docs/specs/logging.md          : Logging guidelines, levels, and rotation specifications.
- docs/specs/message-sequence.md : Communication sequence between server and clients.
- docs/specs/state-management.md : Client state transitions and lifecycles.
- docs/specs/udp-packet-loss.md  : Retransmission control and session protection for UDP transport.
- docs/specs/stream-framing.md   : Wire framing and connection lifecycle for TCP and UDS transports.

GitHub Repository:
https://github.com/nao-kawano/ritsu-scheduler
