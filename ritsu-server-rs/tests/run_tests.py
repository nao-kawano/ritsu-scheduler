#!/usr/bin/env python3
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
"""Cross-platform E2E test runner for ritsu-server."""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time
from typing import BinaryIO

from scenarios import CheckResult, ClientSpec, RunArtifacts, SCENARIOS, Scenario


# ==============================================================================
# Configuration Constants
# ==============================================================================


SERVER_STARTUP_WAIT_SEC: float = 0.5
CLIENT_EXIT_GRACE_SEC: float = 1.0
PROCESS_TERMINATE_TIMEOUT_SEC: float = 1.0
PROCESS_KILL_TIMEOUT_SEC: float = 5.0

SCRIPT_DIR: Path = Path(__file__).resolve().parent
PROJECT_ROOT: Path = SCRIPT_DIR.parent.parent
CLIENT_SCRIPT: Path = PROJECT_ROOT / "ritsu-client-py" / "ritsu_client.py"
LOG_ROOT: Path = SCRIPT_DIR / "test_logs"

ALL_TRANSPORTS: tuple[str, ...] = ("udp", "tcp", "uds")
WINDOWS_TRANSPORTS: tuple[str, ...] = ("udp", "tcp")
UDS_TEST_SOCKET_PATH: str = "./ritsu.sock"
UDS_TEST_SOCKET_FILENAME: str = "ritsu.sock"
TRANSPORT_HEADER_PATTERN: re.Pattern[str] = re.compile(
    r"^\s*\[\s*server_config\.transport\s*\]\s*(?:#.*)?$"
)
TABLE_HEADER_PATTERN: re.Pattern[str] = re.compile(
    r"^\s*\[\[?[^\[\]\r\n]+\]\]?\s*(?:#.*)?$"
)

ANSI_RESET: str = "0"
ANSI_RED: str = "31"
ANSI_GREEN: str = "32"
ANSI_YELLOW: str = "33"
ANSI_CYAN: str = "36"


# ==============================================================================
# Data Models
# ==============================================================================


@dataclass(frozen=True)
class ScenarioOutcome:
    """Summary metrics recorded for one completed scenario run."""

    name: str
    passed: bool
    duration_sec: float
    message: str
    log_dir: Path


# ==============================================================================
# Console & Platform Helpers
# ==============================================================================


def _supports_color() -> bool:
    """Return True if stdout supports ANSI color escape sequences."""
    if not sys.stdout.isatty() or os.environ.get("NO_COLOR") is not None:
        return False
    if sys.platform != "win32":
        return True

    # Attempt to enable VT100 processing on Windows consoles; fall back cleanly on failure.
    try:
        import ctypes

        kernel32 = ctypes.windll.kernel32
        std_output_handle = -11
        enable_virtual_terminal_processing = 0x0004
        handle = kernel32.GetStdHandle(std_output_handle)
        if handle in (0, -1):
            return False
        mode = ctypes.c_uint32()
        if not kernel32.GetConsoleMode(handle, ctypes.byref(mode)):
            return False
        return bool(
            kernel32.SetConsoleMode(
                handle,
                mode.value | enable_virtual_terminal_processing,
            )
        )
    except Exception:
        return False


def _colorize(text: str, ansi_code: str, enabled: bool) -> str:
    """Wrap text in ANSI escape codes when color output is enabled."""
    if not enabled:
        return text
    return f"\033[{ansi_code}m{text}\033[{ANSI_RESET}m"


def _server_binary_path(mode: str) -> Path:
    """Resolve the platform-specific ritsu-server executable path for the build mode."""
    binary_name = "ritsu-server.exe" if sys.platform == "win32" else "ritsu-server"
    return PROJECT_ROOT / "target" / mode / binary_name


# ==============================================================================
# Build & Selection Helpers
# ==============================================================================


def _build_server(mode: str, color_enabled: bool) -> bool:
    """Build the ritsu-server binary in the requested cargo profile."""
    if shutil.which("cargo") is None:
        print(_colorize("[FAIL] 'cargo' executable was not found in PATH.", ANSI_RED, color_enabled))
        return False

    print(_colorize(f"[INFO] Building ritsu-server in {mode} mode...", ANSI_CYAN, color_enabled))
    cmd = ["cargo", "build", "-p", "ritsu-server"]
    if mode == "release":
        cmd.append("--release")

    result = subprocess.run(cmd, cwd=PROJECT_ROOT, check=False)
    if result.returncode != 0:
        print(_colorize("[FAIL] Cargo build failed. Aborting integration tests.",
              ANSI_RED, color_enabled))
        return False
    return True


def _resolve_transports(transport_arg: str) -> tuple[tuple[str, ...], str | None]:
    """Resolve the --transport CLI option into an ordered tuple of transports for this OS."""
    if transport_arg == "all":
        transports = WINDOWS_TRANSPORTS if sys.platform == "win32" else ALL_TRANSPORTS
        return transports, None
    if transport_arg == "uds" and sys.platform == "win32":
        return (), "UDS transport tests are only supported on Unix platforms."
    return (transport_arg,), None


def _select_scenarios(filters: list[str]) -> tuple[list[Scenario], list[str]]:
    """Filter registered scenarios by case-insensitive substring match."""
    if not filters:
        return list(SCENARIOS), []

    selected: list[Scenario] = []
    seen_names: set[str] = set()
    unmatched: list[str] = []

    for raw_filter in filters:
        needle = raw_filter.lower()
        matched_any = False
        for scenario in SCENARIOS:
            if needle in scenario.name.lower():
                matched_any = True
                if scenario.name not in seen_names:
                    selected.append(scenario)
                    seen_names.add(scenario.name)
        if not matched_any:
            unmatched.append(raw_filter)

    return selected, unmatched


# ==============================================================================
# Process Lifecycle & Scenario Execution
# ==============================================================================


def _terminate_process(proc: subprocess.Popen[bytes]) -> None:
    """Terminate a child process gracefully and force-kill it if it does not exit."""
    if proc.poll() is not None:
        return
    proc.terminate()
    try:
        proc.wait(timeout=PROCESS_TERMINATE_TIMEOUT_SEC)
    except subprocess.TimeoutExpired:
        proc.kill()
        try:
            proc.wait(timeout=PROCESS_KILL_TIMEOUT_SEC)
        except subprocess.TimeoutExpired:
            pass


def _render_config_for_transport(
    template_text: str,
    transport: str,
    server_port: int,
) -> str:
    """Replace the [server_config.transport] table range in a TOML template for the target transport."""
    if transport in ("udp", "tcp"):
        replacement = (
            "[server_config.transport]\n"
            f'type = "{transport}"\n'
            'addr = "127.0.0.1"\n'
            f"port = {server_port}\n"
        )
    elif transport == "uds":
        replacement = (
            "[server_config.transport]\n"
            'type = "uds"\n'
            f'path = "{UDS_TEST_SOCKET_PATH}"\n'
        )
    else:
        raise ValueError(f"Unsupported transport: {transport}")

    # Locate the unique [server_config.transport] header line.
    lines = template_text.splitlines(keepends=True)
    header_indices = [
        idx
        for idx, line in enumerate(lines)
        if TRANSPORT_HEADER_PATTERN.match(line.rstrip("\r\n"))
    ]
    if len(header_indices) != 1:
        raise ValueError(
            f"Expected exactly 1 [server_config.transport] section in template, "
            f"found {len(header_indices)}"
        )

    # Extend the replacement range to the next table header or end of file.
    start_idx = header_indices[0]
    end_idx = len(lines)
    for idx in range(start_idx + 1, len(lines)):
        if TABLE_HEADER_PATTERN.match(lines[idx].rstrip("\r\n")):
            end_idx = idx
            break

    # Keep a single blank line before a subsequent table header.
    if end_idx < len(lines):
        replacement += "\n"

    return "".join([*lines[:start_idx], replacement, *lines[end_idx:]])


def _prepare_log_dir(scenario: Scenario, transport: str) -> Path:
    """Recreate an isolated working and log directory with a transport-specific config.toml."""
    log_dir = LOG_ROOT / transport / scenario.name
    if log_dir.exists():
        shutil.rmtree(log_dir)
    log_dir.mkdir(parents=True, exist_ok=True)
    template_text = (SCRIPT_DIR / scenario.config_template).read_text(encoding="utf-8")
    rendered_config = _render_config_for_transport(template_text, transport, scenario.server_port)
    (log_dir / "config.toml").write_text(rendered_config, encoding="utf-8")
    return log_dir


def _build_client_cmd(spec: ClientSpec, scenario: Scenario, transport: str) -> list[str]:
    """Construct the Python test client command line for the target transport."""
    cmd = [
        sys.executable,
        "-u",
        str(CLIENT_SCRIPT),
        "--transport",
        transport,
        "--client-id",
        str(spec.client_id),
        "--interval-sec",
        f"{spec.interval_sec:.3f}",
        "--startup-wait-sec",
        f"{spec.startup_wait_sec:.3f}",
        "--proc-time-sec",
        f"{spec.proc_time_sec:.3f}",
        "--proc-count",
        str(spec.proc_count),
    ]
    if transport in ("udp", "tcp"):
        cmd.extend(["--port", str(scenario.server_port)])
    elif transport == "uds":
        cmd.extend(["--uds-path", UDS_TEST_SOCKET_PATH])
    else:
        raise ValueError(f"Unsupported transport: {transport}")
    return cmd


def _run_scenario(
    scenario: Scenario,
    transport: str,
    server_bin: Path,
    color_enabled: bool,
) -> tuple[ScenarioOutcome, str]:
    """Execute one E2E scenario for a transport, collect logs, and run scenario verification."""
    start_time = time.monotonic()
    case_label = f"{scenario.name} ({transport})"
    log_dir = _prepare_log_dir(scenario, transport)
    server_log_path = log_dir / "server.log"
    server_stdout_path = log_dir / "server_stdout.log"
    uds_socket_path = (log_dir / UDS_TEST_SOCKET_FILENAME) if transport == "uds" else None

    open_handles: list[BinaryIO] = []
    client_procs: list[tuple[int, subprocess.Popen[bytes]]] = []
    server_proc: subprocess.Popen[bytes] | None = None

    server_exit_code: int | None = None
    server_timed_out = False
    client_exit_codes: dict[int, int | None] = {}

    print(f"[INFO] [{case_label}] Starting Ritsu Server...")

    try:
        # Open server log redirection handles and launch ritsu-server.
        server_out_handle = server_stdout_path.open("wb")
        open_handles.append(server_out_handle)
        server_err_handle = server_log_path.open("wb")
        open_handles.append(server_err_handle)

        server_proc = subprocess.Popen(
            [str(server_bin), "--log-level", "debug", "--no-log-file"],
            cwd=log_dir,
            stdout=server_out_handle,
            stderr=server_err_handle,
        )

        # Wait a fixed startup interval and check for premature server exit.
        time.sleep(SERVER_STARTUP_WAIT_SEC)
        early_code = server_proc.poll()
        if early_code is not None:
            server_exit_code = early_code
        else:
            # Launch all configured Python test clients with unbuffered UTF-8 output.
            print(f"[INFO] [{case_label}] Starting Clients ({len(scenario.clients)})...")
            client_env = {**os.environ, "PYTHONUTF8": "1"}
            for spec in scenario.clients:
                c_out = (log_dir / f"client_{spec.client_id}.log").open("wb")
                open_handles.append(c_out)
                c_err = (log_dir / f"client_{spec.client_id}_err.log").open("wb")
                open_handles.append(c_err)

                client_cmd = _build_client_cmd(spec, scenario, transport)
                proc = subprocess.Popen(
                    client_cmd,
                    cwd=log_dir,
                    env=client_env,
                    stdout=c_out,
                    stderr=c_err,
                )
                client_procs.append((spec.client_id, proc))

            # Wait for the server to finish its lifecycle and exit cleanly.
            print(
                f"[INFO] [{case_label}] Waiting for server exit (timeout={scenario.timeout_sec:.1f}s)...")
            try:
                server_exit_code = server_proc.wait(timeout=scenario.timeout_sec)
            except subprocess.TimeoutExpired:
                server_timed_out = True

            # Give cooperative clients a shared grace window to finish exiting after server shutdown.
            if not server_timed_out:
                grace_deadline = time.monotonic() + CLIENT_EXIT_GRACE_SEC
                proc_by_cid = dict(client_procs)
                for spec in scenario.clients:
                    if not spec.expect_clean_exit:
                        continue
                    proc = proc_by_cid.get(spec.client_id)
                    if proc is not None and proc.poll() is None:
                        remaining = max(0.0, grace_deadline - time.monotonic())
                        try:
                            proc.wait(timeout=remaining)
                        except subprocess.TimeoutExpired:
                            pass

            # Snapshot client exit codes before forced cleanup terminates blocked clients.
            for cid, proc in client_procs:
                client_exit_codes[cid] = proc.poll()
    finally:
        # Terminate and reap all child processes before closing log file handles (prevents Windows WinError 32).
        for _, proc in client_procs:
            _terminate_process(proc)
        if server_proc is not None:
            _terminate_process(server_proc)
        for handle in open_handles:
            handle.close()

    # Read persisted logs as UTF-8 after all processes have released file locks.
    server_log_text = ""
    if server_log_path.exists():
        server_log_text = server_log_path.read_text(encoding="utf-8", errors="replace")
    server_log_lines = server_log_text.splitlines()

    client_err_logs: dict[int, str] = {}
    for spec in scenario.clients:
        err_path = log_dir / f"client_{spec.client_id}_err.log"
        if err_path.exists():
            client_err_logs[spec.client_id] = err_path.read_text(encoding="utf-8", errors="replace")
        else:
            client_err_logs[spec.client_id] = ""

    artifacts = RunArtifacts(
        transport=transport,
        uds_socket_path=uds_socket_path,
        server_log_path=server_log_path,
        server_log_lines=server_log_lines,
        server_exit_code=server_exit_code,
        server_timed_out=server_timed_out,
        client_exit_codes=client_exit_codes,
        client_err_logs=client_err_logs,
    )

    check: CheckResult = scenario.verify(scenario, artifacts)
    duration_sec = time.monotonic() - start_time

    if check.passed:
        print(_colorize(f"[PASS] [{case_label}] {check.message}", ANSI_GREEN, color_enabled))
    else:
        print(
            _colorize(f"[FAIL] [{case_label}] Test failed: {check.message}", ANSI_RED, color_enabled))
        print(
            _colorize(f"[FAIL] [{case_label}] Log directory: {log_dir}", ANSI_YELLOW, color_enabled))

    outcome = ScenarioOutcome(
        name=case_label,
        passed=check.passed,
        duration_sec=duration_sec,
        message=check.message,
        log_dir=log_dir,
    )
    return outcome, server_log_text


# ==============================================================================
# Reporting & CLI Entrypoint
# ==============================================================================


def _print_server_log(scenario_name: str, log_text: str, color_enabled: bool) -> None:
    """Print captured server.log content for diagnostics or --show-log mode."""
    print(_colorize(f"--- Server Log ({scenario_name}) ---", ANSI_CYAN, color_enabled))
    if log_text:
        print(log_text, end="" if log_text.endswith("\n") else "\n")
    else:
        print("(empty)")
    print(_colorize("-" * (20 + len(scenario_name)), ANSI_CYAN, color_enabled))


def _print_summary(outcomes: list[ScenarioOutcome], color_enabled: bool) -> bool:
    """Print the overall summary table and return True if all scenarios passed."""
    print("")
    print(_colorize("==================================================", ANSI_CYAN, color_enabled))
    print(_colorize("INTEGRATION TEST SUMMARY", ANSI_CYAN, color_enabled))
    print(_colorize("==================================================", ANSI_CYAN, color_enabled))

    name_width = max([len("Test Name"), *(len(o.name) for o in outcomes)])
    print(f"{'Test Name':<{name_width}}  {'Result':<6}  Duration")
    print(f"{'-' * name_width}  {'------':<6}  --------")
    for outcome in outcomes:
        raw_status = "PASS" if outcome.passed else "FAIL"
        padded_status = f"{raw_status:<6}"
        colored_status = _colorize(
            padded_status,
            ANSI_GREEN if outcome.passed else ANSI_RED,
            color_enabled,
        )
        print(f"{outcome.name:<{name_width}}  {colored_status}  {outcome.duration_sec:.2f}s")

    all_passed = all(outcome.passed for outcome in outcomes)
    print("")
    if all_passed:
        print(_colorize("OVERALL RESULT: PASS", ANSI_GREEN, color_enabled))
    else:
        print(_colorize("OVERALL RESULT: FAIL", ANSI_RED, color_enabled))
    return all_passed


def _parse_args() -> argparse.Namespace:
    """Parse command-line options for the E2E test runner."""
    parser = argparse.ArgumentParser(
        description="Cross-platform E2E test runner for ritsu-server",
    )
    parser.add_argument(
        "--transport",
        choices=("all", "udp", "tcp", "uds"),
        default="all",
        help="Transport protocol to test (default: all supported on this OS)",
    )
    parser.add_argument(
        "--mode",
        choices=("debug", "release"),
        default="debug",
        help="Cargo build profile for ritsu-server (default: debug)",
    )
    parser.add_argument(
        "--no-build",
        action="store_true",
        help="Skip running cargo build before executing scenarios",
    )
    parser.add_argument(
        "--list",
        action="store_true",
        help="List all registered E2E scenarios and exit",
    )
    parser.add_argument(
        "--show-log",
        action="store_true",
        help="Print server.log even when a scenario passes (always shown on failure)",
    )
    parser.add_argument(
        "filters",
        nargs="*",
        help="Optional case-insensitive substring filters on scenario names",
    )
    return parser.parse_args()


def main() -> int:
    """Run selected E2E test scenarios and return 0 if all pass, non-zero otherwise."""
    args = _parse_args()

    if args.list:
        for scenario in SCENARIOS:
            print(scenario.name)
        return 0

    color_enabled = _supports_color()

    transports, transport_error = _resolve_transports(args.transport)
    if transport_error is not None:
        print(_colorize(f"[FAIL] {transport_error}", ANSI_RED, color_enabled))
        return 1

    selected, unmatched = _select_scenarios(args.filters)
    if unmatched:
        joined = ", ".join(unmatched)
        print(_colorize(f"[FAIL] No scenario matched filter(s): {joined}", ANSI_RED, color_enabled))
        return 1
    if not selected:
        print(_colorize("[FAIL] No scenarios selected to run.", ANSI_RED, color_enabled))
        return 1

    if not CLIENT_SCRIPT.is_file():
        print(
            _colorize(f"[FAIL] Python client script not found: {CLIENT_SCRIPT}", ANSI_RED, color_enabled))
        return 1

    if not args.no_build and not _build_server(args.mode, color_enabled):
        return 1

    server_bin = _server_binary_path(args.mode)
    if not server_bin.is_file():
        print(_colorize(f"[FAIL] Server binary not found: {server_bin}", ANSI_RED, color_enabled))
        return 1

    outcomes: list[ScenarioOutcome] = []
    try:
        for transport in transports:
            for scenario in selected:
                case_label = f"{scenario.name} ({transport})"
                print("")
                print(_colorize("==================================================",
                      ANSI_YELLOW, color_enabled))
                print(_colorize(f"Running Test: {case_label}", ANSI_YELLOW, color_enabled))
                print(_colorize("==================================================",
                      ANSI_YELLOW, color_enabled))
                outcome, log_text = _run_scenario(scenario, transport, server_bin, color_enabled)
                if args.show_log or not outcome.passed:
                    _print_server_log(case_label, log_text, color_enabled)
                outcomes.append(outcome)
    except KeyboardInterrupt:
        print("")
        print(_colorize("[FAIL] Interrupted by user.", ANSI_RED, color_enabled))
        return 130

    all_passed = _print_summary(outcomes, color_enabled)
    exit_code = 0 if all_passed else 1
    return exit_code


if __name__ == "__main__":
    sys.exit(main())
