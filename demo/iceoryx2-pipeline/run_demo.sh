#!/usr/bin/env bash
# Copyright 2026 Naoyuki Kawano
#
# Licensed under the Apache License, Version 2.0 (the "License");
# you may not use this file except in compliance with the License.
# You may obtain a copy of the License at
#
#     http://www.apache.org/licenses/LICENSE-2.0
#
# Unless required by applicable law or agreed to in writing, software
# distributed under the License is distributed on an "AS IS" BASIS,
# WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
# See the License for the specific language governing permissions and
# limitations under the License.
# ==============================================================================

set -e

# Resolve absolute path of demo directory regardless of invocation location
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

echo "================================================================================"
echo "  Ritsu Scheduler - iceoryx2 Zero-Copy Pipeline Demo (Linux / macOS)"
echo "================================================================================"

# 1. Build ritsu-server (always ensure latest release binary)
echo "[1/3] Building ritsu-server (release)..."
cargo build --manifest-path "$REPO_ROOT/Cargo.toml" -p ritsu-server --release
SERVER_EXE="$REPO_ROOT/target/release/ritsu-server"

# 2. Build demo Rust workspace (shared_types, sensor_node, actuator_node)
echo "[2/3] Building iceoryx2-pipeline Rust nodes (release)..."
cargo build --manifest-path "$SCRIPT_DIR/Cargo.toml" --release

SENSOR_EXE="$SCRIPT_DIR/target/release/sensor_node"
if [ ! -f "$SENSOR_EXE" ] && [ -f "$SCRIPT_DIR/target/release/sensor-node" ]; then
    SENSOR_EXE="$SCRIPT_DIR/target/release/sensor-node"
fi

ACTUATOR_EXE="$SCRIPT_DIR/target/release/actuator_node"
if [ ! -f "$ACTUATOR_EXE" ] && [ -f "$SCRIPT_DIR/target/release/actuator-node" ]; then
    ACTUATOR_EXE="$SCRIPT_DIR/target/release/actuator-node"
fi

# 3. Prepare isolated Python virtual environment (.venv) before launching nodes
# Pre-building .venv here avoids consuming RitsuClient startup_wait_sec during launch.
echo "[3/3] Preparing isolated Python venv (.venv)..."
VENV_DIR="$SCRIPT_DIR/.venv"
VENV_PYTHON="$VENV_DIR/bin/python"

if [ ! -x "$VENV_PYTHON" ]; then
    PYTHON_CMD="python3"
    if ! command -v python3 >/dev/null 2>&1; then
        PYTHON_CMD="python"
    fi
    echo "  Creating virtual environment at $VENV_DIR..."
    "$PYTHON_CMD" -m venv "$VENV_DIR"
fi

if "$VENV_PYTHON" -c "import importlib.metadata as m, sys; dists = {d.metadata['Name'].lower(): d.version for d in m.distributions() if d.metadata.get('Name')}; sys.exit(0 if dists.get('iceoryx2') == '0.10.0' else 1)"; then
    echo "  iceoryx2==0.10.0 already installed in .venv (skipping pip install)."
else
    echo "  Installing requirements into isolated .venv..."
    "$VENV_PYTHON" -m pip install -r "$SCRIPT_DIR/ai_vision_node/requirements.txt"
fi

echo ""
echo "All components built and prepared successfully!"
echo "Launching server and 3 client nodes..."
echo ""

mkdir -p "$SCRIPT_DIR/logs"

# Detect available terminal emulator; returns "none" for headless sessions
detect_terminal() {
    if [ "$(uname)" = "Darwin" ]; then
        echo "macos"
        return
    fi

    if [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
        for term in ptyxis gnome-terminal kgx xterm; do
            if command -v "$term" >/dev/null 2>&1; then
                echo "$term"
                return
            fi
        done
    fi

    echo "none"
}

# Spawn process in a new terminal window for the detected terminal emulator
launch_in_terminal() {
    local title="$1"
    local cmd="$2"

    case "$TERMINAL_MODE" in
        macos)
            osascript -e "tell application \"Terminal\" to do script \"cd \\\"$SCRIPT_DIR\\\" && echo -n -e \\\"\\\\033]0;$title\\\\007\\\" && $cmd\"" >/dev/null 2>&1
            ;;
        ptyxis)
            # Single-instance mode is implied when '--' is passed, so run in background
            ptyxis --new-window --title="$title" --working-directory="$SCRIPT_DIR" -- bash -c "cd '$SCRIPT_DIR' && $cmd; exec bash" &
            ;;
        gnome-terminal)
            gnome-terminal --title="$title" -- bash -c "cd '$SCRIPT_DIR' && $cmd; exec bash"
            ;;
        kgx)
            kgx --title "$title" --working-directory "$SCRIPT_DIR" -- bash -c "cd '$SCRIPT_DIR' && $cmd; exec bash" &
            ;;
        xterm)
            xterm -T "$title" -e bash -c "cd '$SCRIPT_DIR' && $cmd; exec bash" &
            ;;
    esac
}

BG_PIDS=()

# Wait briefly for graceful client shutdown, then terminate any remaining processes
cleanup_bg() {
    if [ "${#BG_PIDS[@]}" -eq 0 ]; then
        return
    fi

    local deadline=$((SECONDS + 3))
    local alive=1
    while [ "$alive" -eq 1 ] && [ "$SECONDS" -lt "$deadline" ]; do
        alive=0
        for pid in "${BG_PIDS[@]}"; do
            if kill -0 "$pid" 2>/dev/null; then
                alive=1
                break
            fi
        done
        if [ "$alive" -eq 1 ]; then
            sleep 0.1
        fi
    done

    for pid in "${BG_PIDS[@]}"; do
        if kill -0 "$pid" 2>/dev/null; then
            kill "$pid" 2>/dev/null || true
        fi
    done

    wait "${BG_PIDS[@]}" 2>/dev/null || true
    BG_PIDS=()
}

# Launch a client in the background with EOF stdin and redirected log output
launch_bg_client() {
    local delay="$1"
    local log_name="$2"
    shift 2
    local log_file="$SCRIPT_DIR/logs/${log_name}.log"

    echo "  Starting [${log_name}] in background (log: logs/${log_name}.log)..."
    (sleep "$delay" && exec "$@") </dev/null >"$log_file" 2>&1 &
    BG_PIDS+=("$!")
}

TERMINAL_MODE="$(detect_terminal)"

if [ "$TERMINAL_MODE" != "none" ]; then
    # Launch Server
    launch_in_terminal "[Ritsu Server]" "'$SERVER_EXE' --config '$SCRIPT_DIR/config.toml'"
    sleep 1

    # Launch 3 Client Nodes (10 -> 20 -> 30)
    launch_in_terminal "[sensor_node (Rust)]" "'$SENSOR_EXE'"
    sleep 0.2

    launch_in_terminal "[ai_vision_node (Python)]" "'$VENV_PYTHON' '$SCRIPT_DIR/ai_vision_node/ai_vision_node.py'"
    sleep 0.2

    launch_in_terminal "[actuator_node (Rust)]" "'$ACTUATOR_EXE'"

    echo "--------------------------------------------------------------------------------"
    echo "  Pipeline running! Check each node window to observe the 33-cycle sequence."
    echo "  When completed, logs will be saved to: demo/iceoryx2-pipeline/logs/ritsu-server.log"
    echo "--------------------------------------------------------------------------------"
else
    echo "No supported GUI terminal detected; starting clients in background and server in foreground."
    echo "  Client logs: demo/iceoryx2-pipeline/logs/*.log"
    echo "  Press Ctrl+C to stop the server cleanly."
    echo ""

    trap cleanup_bg EXIT

    launch_bg_client 1.0 "sensor_node" "$SENSOR_EXE"
    launch_bg_client 1.2 "ai_vision_node" "$VENV_PYTHON" "$SCRIPT_DIR/ai_vision_node/ai_vision_node.py"
    launch_bg_client 1.4 "actuator_node" "$ACTUATOR_EXE"

    echo ""
    server_status=0
    "$SERVER_EXE" --config "$SCRIPT_DIR/config.toml" || server_status=$?
    cleanup_bg
    exit "$server_status"
fi
