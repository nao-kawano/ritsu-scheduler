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
import shutil
import subprocess
import sys
import time
from typing import BinaryIO

from scenarios import CheckResult, RunArtifacts, SCENARIOS, Scenario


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


def _prepare_log_dir(scenario: Scenario) -> Path:
    """Recreate an isolated working and log directory with config.toml for the scenario."""
    log_dir = LOG_ROOT / scenario.name
    if log_dir.exists():
        shutil.rmtree(log_dir)
    log_dir.mkdir(parents=True, exist_ok=True)
    shutil.copy2(SCRIPT_DIR / scenario.config_template, log_dir / "config.toml")
    return log_dir


def _run_scenario(
    scenario: Scenario,
    server_bin: Path,
    color_enabled: bool,
) -> tuple[ScenarioOutcome, str]:
    """Execute one E2E scenario, collect logs, and run scenario verification."""
    start_time = time.monotonic()
    log_dir = _prepare_log_dir(scenario)
    server_log_path = log_dir / "server.log"
    server_stdout_path = log_dir / "server_stdout.log"

    open_handles: list[BinaryIO] = []
    client_procs: list[tuple[int, subprocess.Popen[bytes]]] = []
    server_proc: subprocess.Popen[bytes] | None = None

    server_exit_code: int | None = None
    server_timed_out = False
    client_exit_codes: dict[int, int | None] = {}

    print(f"[INFO] [{scenario.name}] Starting Ritsu Server...")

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
            print(f"[INFO] [{scenario.name}] Starting Clients ({len(scenario.clients)})...")
            client_env = {**os.environ, "PYTHONUTF8": "1"}
            for spec in scenario.clients:
                c_out = (log_dir / f"client_{spec.client_id}.log").open("wb")
                open_handles.append(c_out)
                c_err = (log_dir / f"client_{spec.client_id}_err.log").open("wb")
                open_handles.append(c_err)

                client_cmd = [
                    sys.executable,
                    "-u",
                    str(CLIENT_SCRIPT),
                    "--client-id",
                    str(spec.client_id),
                    "--interval-sec",
                    f"{spec.interval_sec:.3f}",
                    "--startup-wait-sec",
                    f"{spec.startup_wait_sec:.3f}",
                    "--port",
                    str(scenario.server_port),
                    "--proc-time-sec",
                    f"{spec.proc_time_sec:.3f}",
                    "--proc-count",
                    str(spec.proc_count),
                ]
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
                f"[INFO] [{scenario.name}] Waiting for server exit (timeout={scenario.timeout_sec:.1f}s)...")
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
        print(_colorize(f"[PASS] [{scenario.name}] {check.message}", ANSI_GREEN, color_enabled))
    else:
        print(
            _colorize(f"[FAIL] [{scenario.name}] Test failed: {check.message}", ANSI_RED, color_enabled))
        print(
            _colorize(f"[FAIL] [{scenario.name}] Log directory: {log_dir}", ANSI_YELLOW, color_enabled))

    outcome = ScenarioOutcome(
        name=scenario.name,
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
        for scenario in selected:
            print("")
            print(_colorize("==================================================", ANSI_YELLOW, color_enabled))
            print(_colorize(f"Running Test: {scenario.name}", ANSI_YELLOW, color_enabled))
            print(_colorize("==================================================", ANSI_YELLOW, color_enabled))
            outcome, log_text = _run_scenario(scenario, server_bin, color_enabled)
            if args.show_log or not outcome.passed:
                _print_server_log(scenario.name, log_text, color_enabled)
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
