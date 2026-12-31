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
"""Scenario definitions and log assertions for ritsu-server E2E tests."""

from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path
import re
from typing import Callable


# ==============================================================================
# Data Models
# ==============================================================================


@dataclass(frozen=True)
class ClientSpec:
    """Launch parameters and exit expectation for a test Python client."""

    client_id: int
    proc_time_sec: float
    proc_count: int
    interval_sec: float = 0.100
    startup_wait_sec: float = 10.0
    expect_clean_exit: bool = True


@dataclass(frozen=True)
class RunArtifacts:
    """Captured logs and exit codes produced by a single scenario execution."""

    transport: str
    uds_socket_path: Path | None
    server_log_path: Path
    server_log_lines: list[str]
    server_exit_code: int | None
    server_timed_out: bool
    client_exit_codes: dict[int, int | None]
    client_err_logs: dict[int, str]


@dataclass(frozen=True)
class CheckResult:
    """Outcome of evaluating scenario assertions against RunArtifacts."""

    passed: bool
    message: str


@dataclass(frozen=True)
class Scenario:
    """Definition pairing a scenario topology with its verification logic."""

    name: str
    config_template: str
    server_port: int
    timeout_sec: float
    clients: tuple[ClientSpec, ...]
    verify: Callable[[Scenario, RunArtifacts], CheckResult]


# ==============================================================================
# Common Verification Helpers
# ==============================================================================


def _is_stats_line(line: str) -> bool:
    """Return True if the log line is a periodic or final [STATS] summary."""
    return "[STATS]" in line


def _is_benign_windows_udp_warn(line: str) -> bool:
    """Return True for benign Windows WSAECONNRESET warnings on UDP sockets."""
    return bool(
        re.search(
            r"\[WARN\s*\].*udp - receive error \(ignored\):.*ConnectionReset",
            line,
        )
    )


def _non_stats_lines(lines: list[str]) -> list[str]:
    """Filter out [STATS] summary lines to prevent false-positive keyword hits."""
    return [line for line in lines if not _is_stats_line(line)]


def _check_server_clean_exit(artifacts: RunArtifacts) -> str | None:
    """Verify the server exited cleanly on its own and produced a non-empty log."""
    if artifacts.server_timed_out:
        return "server did not exit before test timeout"
    if artifacts.server_exit_code != 0:
        return f"server exited with non-zero code: {artifacts.server_exit_code}"
    if not artifacts.server_log_lines:
        return "server.log was empty or not generated"
    return None


def _check_expected_clients_exited(
    artifacts: RunArtifacts,
    clients: tuple[ClientSpec, ...],
) -> str | None:
    """Verify every cooperative client exited cleanly with exit code 0."""
    for spec in clients:
        if not spec.expect_clean_exit:
            continue
        exit_code = artifacts.client_exit_codes.get(spec.client_id)
        if exit_code is None:
            return f"client CID:{spec.client_id:03d} did not exit before cleanup"
        if exit_code != 0:
            return (
                f"client CID:{spec.client_id:03d} exited with non-zero code: "
                f"{exit_code}"
            )
    return None


def _find_first_match(lines: list[str], pattern: str) -> str | None:
    """Return the first line matching the given regex pattern, or None."""
    compiled = re.compile(pattern)
    for line in lines:
        if compiled.search(line):
            return line
    return None


def _find_error_line(lines: list[str]) -> str | None:
    """Return the first [ERROR] line outside [STATS] summaries, or None."""
    return _find_first_match(_non_stats_lines(lines), r"\[ERROR\s*\]")


def _find_unexpected_warn_line(lines: list[str]) -> str | None:
    """Return the first unexpected [WARN] line outside [STATS] summaries."""
    warn_pattern = re.compile(r"\[WARN\s*\]")
    for line in _non_stats_lines(lines):
        if warn_pattern.search(line) and not _is_benign_windows_udp_warn(line):
            return line
    return None


def _find_abort_lines(lines: list[str]) -> list[str]:
    """Collect all structured <STAT> ABORT lines in chronological order."""
    abort_pattern = re.compile(r"<STAT>\s+CYC:-?\d+\s+ABORT\s+\(")
    return [line for line in _non_stats_lines(lines) if abort_pattern.search(line)]


def _has_match(lines: list[str], pattern: str) -> bool:
    """Return True if at least one line matches the given regex pattern."""
    return _find_first_match(lines, pattern) is not None


def _check_client_err_contains(
    artifacts: RunArtifacts,
    client_id: int,
    required_substrings: tuple[str, ...],
) -> str | None:
    """Verify all required substrings appear in a client's stderr log."""
    err_text = artifacts.client_err_logs.get(client_id, "")
    for token in required_substrings:
        if token not in err_text:
            return (
                f"client CID:{client_id:03d} stderr log missing expected text: "
                f"{token!r}"
            )
    return None


def _check_transport_contract(scenario: Scenario, artifacts: RunArtifacts) -> str | None:
    """Verify server startup transport banner and post-shutdown cleanup for the transport."""
    if artifacts.transport in ("udp", "tcp"):
        pattern = (
            rf"- Transport: {re.escape(artifacts.transport)} "
            rf"\(127\.0\.0\.1:{scenario.server_port}\)"
        )
        if not _has_match(artifacts.server_log_lines, pattern):
            return (
                f"server log missing expected {artifacts.transport} transport banner "
                f"for port {scenario.server_port}"
            )
        return None

    if artifacts.transport == "uds":
        if not _has_match(artifacts.server_log_lines, r"- Transport: uds \(\./(?:\./)?ritsu\.sock\)"):
            return "server log missing expected uds transport banner for './ritsu.sock'"
        if artifacts.uds_socket_path is None:
            return "uds_socket_path was not recorded for UDS scenario"
        if artifacts.uds_socket_path.exists():
            return f"UDS socket file was not removed on shutdown: {artifacts.uds_socket_path}"
        return None

    return f"unsupported transport in RunArtifacts: {artifacts.transport!r}"


def _check_base_health(scenario: Scenario, artifacts: RunArtifacts) -> str | None:
    """Run common baseline checks for server exit, transport contract, client exits, and errors."""
    reason = _check_server_clean_exit(artifacts)
    if reason is not None:
        return reason

    reason = _check_transport_contract(scenario, artifacts)
    if reason is not None:
        return reason

    reason = _check_expected_clients_exited(artifacts, scenario.clients)
    if reason is not None:
        return reason

    error_line = _find_error_line(artifacts.server_log_lines)
    if error_line is not None:
        return f"Found error log: {error_line}"

    return None


def _check_required_patterns(
    lines: list[str],
    checks: tuple[tuple[str, str], ...],
) -> str | None:
    """Verify each (regex, failure_message) pair matches at least one line."""
    for pattern, failure_message in checks:
        if not _has_match(lines, pattern):
            return failure_message
    return None


# ==============================================================================
# Scenario 01: Normal execution
# ==============================================================================


def _verify_01_normal(scenario: Scenario, artifacts: RunArtifacts) -> CheckResult:
    """Verify normal execution without warnings, errors, skips, or aborts."""
    reason = _check_base_health(scenario, artifacts)
    if reason is not None:
        return CheckResult(False, reason)

    lines = artifacts.server_log_lines
    non_stats = _non_stats_lines(lines)

    warn_line = _find_unexpected_warn_line(lines)
    if warn_line is not None:
        return CheckResult(False, f"Found unexpected warn log: {warn_line}")

    skip_or_late = _find_first_match(non_stats, r"\bSKIP\b|\bLATE\b")
    if skip_or_late is not None:
        return CheckResult(False, f"Found unexpected SKIP/LATE state: {skip_or_late}")

    abort_lines = _find_abort_lines(lines)
    if abort_lines:
        return CheckResult(
            False,
            f"Expected 0 ABORT lines, found {len(abort_lines)}: {abort_lines[0]}",
        )

    reason = _check_required_patterns(
        lines,
        (
            (r"CID:010.*Ready -> Running", "CID:010 did not execute (Ready -> Running not found)"),
            (r"CID:011.*Ready -> Running", "CID:011 did not execute (Ready -> Running not found)"),
            (r"CID:020.*Ready -> Running", "CID:020 did not execute (Ready -> Running not found)"),
            (r"\[Manager\] Exiting -> Exited", "Manager Exiting -> Exited transition not found"),
        ),
    )
    if reason is not None:
        return CheckResult(False, reason)

    return CheckResult(True, "Successful execution without errors or warnings.")


SCENARIO_01_NORMAL = Scenario(
    name="01-normal",
    config_template="test_01-normal.toml",
    server_port=7901,
    timeout_sec=5.0,
    clients=(
        ClientSpec(client_id=10, proc_time_sec=0.01, proc_count=5),
        ClientSpec(client_id=11, proc_time_sec=0.01, proc_count=10),
        ClientSpec(client_id=20, proc_time_sec=0.01, proc_count=10),
    ),
    verify=_verify_01_normal,
)


# ==============================================================================
# Scenario 02: Lead overrun and dependent skip
# ==============================================================================


def _verify_02_overrun_skip_lead(
    scenario: Scenario,
    artifacts: RunArtifacts,
) -> CheckResult:
    """Verify lead client Overrun/Late causes dependent follower Skip."""
    reason = _check_base_health(scenario, artifacts)
    if reason is not None:
        return CheckResult(False, reason)

    lines = artifacts.server_log_lines
    abort_lines = _find_abort_lines(lines)
    if abort_lines:
        return CheckResult(
            False,
            f"Expected 0 ABORT lines, found {len(abort_lines)}: {abort_lines[0]}",
        )

    reason = _check_required_patterns(
        lines,
        (
            (r"CID:010.*Running -> Overrun", "Expected Overrun behavior on CID:010 not detected"),
            (r"CID:011.*Ready -> Skip", "Expected SKIP behavior on CID:011 not detected"),
            (r"CID:010.*Overrun -> Late", "Expected LATE behavior on CID:010 not detected"),
            (r"\[Manager\] Exiting -> Exited", "Manager Exiting -> Exited transition not found"),
        ),
    )
    if reason is not None:
        return CheckResult(False, reason)

    return CheckResult(True, "Overrun, SKIP, and LATE behaviors verified.")


SCENARIO_02_OVERRUN_SKIP_LEAD = Scenario(
    name="02-overrun-skip-lead",
    config_template="test_02-overrun-skip-lead.toml",
    server_port=7902,
    timeout_sec=5.0,
    clients=(
        ClientSpec(client_id=10, proc_time_sec=0.11, proc_count=5),
        ClientSpec(client_id=11, proc_time_sec=0.01, proc_count=10),
        ClientSpec(client_id=20, proc_time_sec=0.01, proc_count=10),
    ),
    verify=_verify_02_overrun_skip_lead,
)


# ==============================================================================
# Scenario 03: Follower overrun and cascaded skip
# ==============================================================================


def _verify_03_overrun_skip_follow(
    scenario: Scenario,
    artifacts: RunArtifacts,
) -> CheckResult:
    """Verify follower client Overrun/Late causes cascaded Skip on lead client."""
    reason = _check_base_health(scenario, artifacts)
    if reason is not None:
        return CheckResult(False, reason)

    lines = artifacts.server_log_lines
    abort_lines = _find_abort_lines(lines)
    if abort_lines:
        return CheckResult(
            False,
            f"Expected 0 ABORT lines, found {len(abort_lines)}: {abort_lines[0]}",
        )

    reason = _check_required_patterns(
        lines,
        (
            (r"CID:011.*Running -> Overrun", "Expected Overrun behavior on CID:011 not detected"),
            (r"CID:010.*Ready -> Skip", "Expected SKIP behavior on CID:010 not detected"),
            (r"CID:011.*Overrun -> Late", "Expected LATE behavior on CID:011 not detected"),
            (r"\[Manager\] Exiting -> Exited", "Manager Exiting -> Exited transition not found"),
        ),
    )
    if reason is not None:
        return CheckResult(False, reason)

    return CheckResult(True, "Follower Overrun, cascaded SKIP, and LATE behaviors verified.")


SCENARIO_03_OVERRUN_SKIP_FOLLOW = Scenario(
    name="03-overrun-skip-follow",
    config_template="test_03-overrun-skip-follow.toml",
    server_port=7903,
    timeout_sec=5.0,
    clients=(
        ClientSpec(client_id=10, proc_time_sec=0.01, proc_count=5),
        ClientSpec(client_id=11, proc_time_sec=0.11, proc_count=10),
        ClientSpec(client_id=20, proc_time_sec=0.01, proc_count=10),
    ),
    verify=_verify_03_overrun_skip_follow,
)


# ==============================================================================
# Scenario 04: Pipeline interleave
# ==============================================================================


def _verify_04_pipeline_interleave(
    scenario: Scenario,
    artifacts: RunArtifacts,
) -> CheckResult:
    """Verify staggered start_cycle pipeline interleaving without anomalies."""
    reason = _check_base_health(scenario, artifacts)
    if reason is not None:
        return CheckResult(False, reason)

    lines = artifacts.server_log_lines
    non_stats = _non_stats_lines(lines)

    warn_line = _find_unexpected_warn_line(lines)
    if warn_line is not None:
        return CheckResult(False, f"Found unexpected warn log: {warn_line}")

    skip_or_late = _find_first_match(non_stats, r"\bSKIP\b|\bLATE\b")
    if skip_or_late is not None:
        return CheckResult(False, f"Found unexpected SKIP/LATE state: {skip_or_late}")

    abort_lines = _find_abort_lines(lines)
    if abort_lines:
        return CheckResult(
            False,
            f"Expected 0 ABORT lines, found {len(abort_lines)}: {abort_lines[0]}",
        )

    if _has_match(lines, r"CYC:000000000000.*CID:020.*Ready -> Running"):
        return CheckResult(
            False,
            "CID:020 ran in Cycle 0, but start_cycle=1 requires it to stay dormant",
        )

    reason = _check_required_patterns(
        lines,
        (
            (r"CID:010.*Ready -> Running", "CID:010 did not execute"),
            (r"CID:011.*Ready -> Running", "CID:011 did not execute"),
            (r"CID:020.*Ready -> Running", "CID:020 did not execute"),
            (r"CID:021.*Ready -> Running", "CID:021 did not execute"),
            (r"CYC:000000000000.*CID:010.*Ready -> Running", "CID:010 did not run in Cycle 0"),
            (r"CYC:000000000001.*CID:020.*Ready -> Running", "CID:020 did not run in Cycle 1"),
            (r"CYC:000000000001.*CID:011.*Ready -> Running", "CID:011 did not run in Cycle 1"),
            (r"CYC:000000000002.*CID:021.*Ready -> Running", "CID:021 did not run in Cycle 2"),
            (r"\[Manager\] Exiting -> Exited", "Manager Exiting -> Exited transition not found"),
        ),
    )
    if reason is not None:
        return CheckResult(False, reason)

    return CheckResult(True, "Pipeline interleaving verified successfully.")


SCENARIO_04_PIPELINE_INTERLEAVE = Scenario(
    name="04-pipeline-interleave",
    config_template="test_04-pipeline-interleave.toml",
    server_port=7904,
    timeout_sec=5.0,
    clients=(
        ClientSpec(client_id=10, proc_time_sec=0.01, proc_count=5),
        ClientSpec(client_id=11, proc_time_sec=0.01, proc_count=10),
        ClientSpec(client_id=20, proc_time_sec=0.01, proc_count=10),
        ClientSpec(client_id=21, proc_time_sec=0.01, proc_count=10),
    ),
    verify=_verify_04_pipeline_interleave,
)


# ==============================================================================
# Scenario 05: Fail-safe startup timeout
# ==============================================================================


def _verify_05_failsafe_startup_timeout(
    scenario: Scenario,
    artifacts: RunArtifacts,
) -> CheckResult:
    """Verify StartupTimeout abort at cycle -1 when required clients stay absent."""
    reason = _check_base_health(scenario, artifacts)
    if reason is not None:
        return CheckResult(False, reason)

    reason = _check_client_err_contains(artifacts, 10, ("reason=StartupTimeout",))
    if reason is not None:
        return CheckResult(False, reason)

    lines = artifacts.server_log_lines

    if _has_match(lines, r"\[Manager\] Starting -> Running"):
        return CheckResult(False, "Manager unexpectedly transitioned Starting -> Running")
    if _has_match(lines, r"<STAT>\s+CYC:000000000000\s+START"):
        return CheckResult(False, "Unexpected cycle 0 START during startup timeout")

    abort_lines = _find_abort_lines(lines)
    if len(abort_lines) != 1:
        return CheckResult(
            False,
            f"Expected exactly 1 ABORT line, found {len(abort_lines)}",
        )
    if not re.search(
        r"<STAT> CYC:-00000000001 ABORT \(Reason: StartupTimeout\)",
        abort_lines[0],
    ):
        return CheckResult(False, f"Unexpected ABORT line: {abort_lines[0]}")

    reason = _check_required_patterns(
        lines,
        (
            (
                r"Startup timeout exceeded.*unready clients: \[CID:011\(None\), CID:020\(None\)\]",
                "Missing expected unready clients diagnostic log for CID:011 and CID:020",
            ),
            (r"\[Manager\] Starting -> Exiting", "Manager Starting -> Exiting transition not found"),
            (r"\[Manager\] Exiting -> Exited", "Manager Exiting -> Exited transition not found"),
        ),
    )
    if reason is not None:
        return CheckResult(False, reason)

    return CheckResult(True, "StartupTimeout fail-safe abort and client notification verified.")


SCENARIO_05_FAILSAFE_STARTUP_TIMEOUT = Scenario(
    name="05-failsafe-startup-timeout",
    config_template="test_05-failsafe-startup-timeout.toml",
    server_port=7905,
    timeout_sec=6.0,
    clients=(
        # Launch only CID:10 so CID:11 and CID:20 remain absent to trigger startup timeout.
        ClientSpec(client_id=10, proc_time_sec=0.01, proc_count=5),
    ),
    verify=_verify_05_failsafe_startup_timeout,
)


# ==============================================================================
# Scenario 06: Fail-safe consecutive faults
# ==============================================================================


def _verify_06_failsafe_consecutive_faults(
    scenario: Scenario,
    artifacts: RunArtifacts,
) -> CheckResult:
    """Verify runtime FailSafe abort after consecutive Overruns on CID:010."""
    reason = _check_base_health(scenario, artifacts)
    if reason is not None:
        return CheckResult(False, reason)

    for cid in (10, 11, 20):
        reason = _check_client_err_contains(artifacts, cid, ("reason=FailSafe", "cid=010"))
        if reason is not None:
            return CheckResult(False, reason)

    lines = artifacts.server_log_lines

    abort_lines = _find_abort_lines(lines)
    if len(abort_lines) != 1:
        return CheckResult(
            False,
            f"Expected exactly 1 ABORT line, found {len(abort_lines)}",
        )
    if not re.search(
        r"<STAT> CYC:\d{12} ABORT \(Reason: FailSafe, CID:010\)",
        abort_lines[0],
    ):
        return CheckResult(False, f"Unexpected ABORT line: {abort_lines[0]}")

    reason = _check_required_patterns(
        lines,
        (
            (r"CID:010.*Running -> Overrun", "Expected Overrun on CID:010 not detected"),
            (r"CID:010.*Overrun -> Late", "Expected Overrun -> Late on CID:010 not detected"),
            (
                r"CID:010 fail-safe threshold reached.*faults: 3/3",
                "Expected fail-safe threshold 3/3 log for CID:010 not found",
            ),
            (r"\[Manager\] Starting -> Running", "Manager Starting -> Running transition not found"),
            (r"\[Manager\] Running -> Exiting", "Manager Running -> Exiting transition not found"),
            (r"\[Manager\] Exiting -> Exited", "Manager Exiting -> Exited transition not found"),
        ),
    )
    if reason is not None:
        return CheckResult(False, reason)

    return CheckResult(True, "Runtime FailSafe abort and clean multi-client shutdown verified.")


SCENARIO_06_FAILSAFE_CONSECUTIVE_FAULTS = Scenario(
    name="06-failsafe-consecutive-faults",
    config_template="test_06-failsafe-consecutive-faults.toml",
    server_port=7906,
    timeout_sec=6.0,
    clients=(
        ClientSpec(client_id=10, proc_time_sec=0.13, proc_count=20),
        ClientSpec(client_id=11, proc_time_sec=0.01, proc_count=20),
        ClientSpec(client_id=20, proc_time_sec=0.01, proc_count=20),
    ),
    verify=_verify_06_failsafe_consecutive_faults,
)


# ==============================================================================
# Scenario 07: Fail-safe shutdown timeout
# ==============================================================================


def _verify_07_failsafe_shutdown_timeout(
    scenario: Scenario,
    artifacts: RunArtifacts,
) -> CheckResult:
    """Verify FailSafe followed by ShutdownTimeout when CID:010 remains blocked."""
    reason = _check_base_health(scenario, artifacts)
    if reason is not None:
        return CheckResult(False, reason)

    for cid in (11, 20):
        reason = _check_client_err_contains(artifacts, cid, ("reason=FailSafe", "cid=010"))
        if reason is not None:
            return CheckResult(False, reason)

    if artifacts.client_exit_codes.get(10) is not None:
        return CheckResult(
            False,
            "CID:010 was expected to remain blocked until server forced exit",
        )

    lines = artifacts.server_log_lines

    abort_lines = _find_abort_lines(lines)
    if len(abort_lines) != 2:
        return CheckResult(
            False,
            f"Expected exactly 2 ABORT lines, found {len(abort_lines)}",
        )
    if not re.search(
        r"<STAT> CYC:\d{12} ABORT \(Reason: FailSafe, CID:010\)",
        abort_lines[0],
    ):
        return CheckResult(False, f"Unexpected first ABORT line: {abort_lines[0]}")
    if not re.search(
        r"<STAT> CYC:\d{12} ABORT \(Reason: ShutdownTimeout\)",
        abort_lines[1],
    ):
        return CheckResult(False, f"Unexpected second ABORT line: {abort_lines[1]}")

    reason = _check_required_patterns(
        lines,
        (
            (r"CID:010.*Running -> Overrun", "Expected Overrun on CID:010 not detected"),
            (
                r"CID:010 fail-safe threshold reached.*faults: 2/2",
                "Expected fail-safe threshold 2/2 log for CID:010 not found",
            ),
            (
                r"Shutdown timeout exceeded.*remaining clients: \[CID:010\(Active\)\]",
                "Missing expected remaining client diagnostic log for CID:010(Active)",
            ),
            (r"\[Manager\] Starting -> Running", "Manager Starting -> Running transition not found"),
            (r"\[Manager\] Running -> Exiting", "Manager Running -> Exiting transition not found"),
            (r"\[Manager\] Exiting -> Exited", "Manager Exiting -> Exited transition not found"),
        ),
    )
    if reason is not None:
        return CheckResult(False, reason)

    return CheckResult(True, "Compound FailSafe -> ShutdownTimeout abort verified.")


SCENARIO_07_FAILSAFE_SHUTDOWN_TIMEOUT = Scenario(
    name="07-failsafe-shutdown-timeout",
    config_template="test_07-failsafe-shutdown-timeout.toml",
    server_port=7907,
    timeout_sec=6.0,
    clients=(
        ClientSpec(
            client_id=10,
            proc_time_sec=5.0,
            proc_count=10,
            expect_clean_exit=False,
        ),
        ClientSpec(client_id=11, proc_time_sec=0.01, proc_count=10),
        ClientSpec(client_id=20, proc_time_sec=0.01, proc_count=10),
    ),
    verify=_verify_07_failsafe_shutdown_timeout,
)


# ==============================================================================
# Scenario Registry (Execution Order)
# ==============================================================================


SCENARIOS: tuple[Scenario, ...] = (
    SCENARIO_01_NORMAL,
    SCENARIO_02_OVERRUN_SKIP_LEAD,
    SCENARIO_03_OVERRUN_SKIP_FOLLOW,
    SCENARIO_04_PIPELINE_INTERLEAVE,
    SCENARIO_05_FAILSAFE_STARTUP_TIMEOUT,
    SCENARIO_06_FAILSAFE_CONSECUTIVE_FAULTS,
    SCENARIO_07_FAILSAFE_SHUTDOWN_TIMEOUT,
)
