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
"""Lightweight Python client library for the Ritsu deterministic scheduler."""

from __future__ import annotations

from abc import ABC, abstractmethod
from dataclasses import dataclass
import datetime
from enum import Enum, IntEnum
import math
import os
import socket
import sys
import time
from typing import ClassVar

__all__ = [
    "LogLevel",
    "RequestType",
    "ResponseType",
    "UdpEndpoint",
    "TcpEndpoint",
    "UdsEndpoint",
    "RitsuEndpoint",
    "RitsuClientConfig",
    "RitsuClient",
]


# ==============================================================================
# Internal Logging
# ==============================================================================


class LogLevel(IntEnum):
    """Log level enum for controlling client library output."""

    OFF = 0
    ERROR = 1
    WARN = 2
    DEBUG = 3


class _ClientLogger:
    """Internal logger writing timestamped diagnostics to stderr."""

    def __init__(self, level: LogLevel) -> None:
        """Initialize the logger with the requested verbosity level."""
        self.level: LogLevel = level

    def _log(self, level: LogLevel, level_name: str, message: str) -> None:
        """Write a formatted log record to stderr when permitted by the level."""
        if self.level >= level:
            now = datetime.datetime.now()
            timestamp = now.strftime("%H:%M:%S.%f")[:-3]
            print(f"{timestamp} [{level_name}] {message}", file=sys.stderr)

    def error(self, message: str) -> None:
        """Log an error message to stderr."""
        self._log(LogLevel.ERROR, "ERROR", message)

    def warn(self, message: str) -> None:
        """Log a warning message to stderr."""
        self._log(LogLevel.WARN, "WARN", message)

    def debug(self, message: str) -> None:
        """Log a debug message to stderr."""
        self._log(LogLevel.DEBUG, "DEBUG", message)


# ==============================================================================
# Protocol & Framing Constants
# ==============================================================================
# NOTE: See also ritsu-message-rs/src/message.rs and ritsu-message-rs/src/framing.rs.


PROTOCOL_VERSION: str = "1"
MSG_ID_LEN: int = 1
MSG_ID_MAX: int = 9
CLIENT_ID_LEN: int = 3
CLIENT_ID_MAX: int = 999
MESSAGE_LEN_MAX: int = 512

FRAME_DELIMITER: bytes = b"\n"
FRAME_LEN_MAX: int = MESSAGE_LEN_MAX + 1

_READ_BUF_SIZE: int = 1024
_PACKET_FORMAT: str = "{}@{:d}:{:03d}"
_PACKET_ENCODING: str = "utf-8"


# ==============================================================================
# Public Enums
# ==============================================================================


class RequestType(Enum):
    """Types of requests the client can send to the server."""

    JOIN = "JOIN"  # Request to join the server.
    READY = "READY"  # Request indicating the client is ready for the next execution.
    DONE = "DONE"  # Request indicating the client has completed the current execution.
    EXIT = "EXIT"  # Request to exit the server.


class ResponseType(Enum):
    """Types of responses the server can send to the client."""

    JOINED = "JOINED"  # Response indicating successful join.
    START = "START"  # Response indicating the execution should start.
    OK = "OK"  # Response indicating success for DONE or EXIT.
    SKIP = "SKIP"  # Response indicating the execution should be skipped.
    LATE = "LATE"  # Response indicating the execution is too late.
    ERROR = "ERROR"  # Response indicating an error occurred.

    @classmethod
    def from_str(cls, string_value: str) -> ResponseType:
        """Convert a string value to a ResponseType enum member.

        Raises:
            ValueError: If the string value does not match any ResponseType.
        """
        try:
            resp_type = cls(string_value)
        except ValueError as err:
            raise ValueError(f"Invalid ResponseType: {string_value}") from err
        return resp_type


# ==============================================================================
# Endpoint & Configuration Types
# ==============================================================================


@dataclass(frozen=True)
class UdpEndpoint:
    """Datagram-based UDP server endpoint."""

    host: str
    port: int

    def __str__(self) -> str:
        """Format endpoint using the shared display convention."""
        return f"udp ({self.host}:{self.port})"


@dataclass(frozen=True)
class TcpEndpoint:
    """Stream-based TCP server endpoint."""

    host: str
    port: int

    def __str__(self) -> str:
        """Format endpoint using the shared display convention."""
        return f"tcp ({self.host}:{self.port})"


@dataclass(frozen=True)
class UdsEndpoint:
    """Stream-based Unix Domain Socket server endpoint (SOCK_STREAM, Unix only)."""

    path: str | os.PathLike[str]

    def __str__(self) -> str:
        """Format endpoint using the shared display convention."""
        return f"uds ({os.fspath(self.path)})"


RitsuEndpoint = UdpEndpoint | TcpEndpoint | UdsEndpoint


# ------------------------------------------------------------------------------


@dataclass
class RitsuClientConfig:
    """Configuration for Ritsu client timeouts and retry counts."""

    TIMEOUT_SEC_UDP_DEFAULT: ClassVar[float] = 0.003
    TIMEOUT_SEC_STREAM_DEFAULT: ClassVar[float] = 1.0
    TIMEOUT_SEC_READY_STARTUP_DEFAULT: ClassVar[float] = 5.0

    # Timeout and retry budget for JOIN (timeout also applies to stream connect()).
    timeout_sec_join: float
    retry_count_join: int

    # Timeout and retry budget for READY during startup.
    timeout_sec_ready_startup: float
    retry_count_ready_startup: int

    # Timeout and retry budget for READY during normal execution (default: interval_sec * 2.2).
    timeout_sec_ready: float
    retry_count_ready: int

    # Timeout and retry budget for DONE.
    timeout_sec_done: float
    retry_count_done: int

    # Timeout and retry budget for EXIT.
    timeout_sec_exit: float
    retry_count_exit: int

    @classmethod
    def for_endpoint(
        cls,
        endpoint: RitsuEndpoint,
        interval_sec: float,
        startup_wait_sec: float,
    ) -> RitsuClientConfig:
        """Create default configuration tailored to the given endpoint transport.

        Args:
            endpoint: Target server endpoint.
            interval_sec: Expected execution interval of the client in seconds.
            startup_wait_sec: Total time to wait during the startup phase in seconds.

        Raises:
            TypeError: If endpoint is not a supported RitsuEndpoint instance.
        """
        match endpoint:
            case UdpEndpoint():
                startup_retries = max(
                    0,
                    int(startup_wait_sec / cls.TIMEOUT_SEC_READY_STARTUP_DEFAULT),
                )
                config = cls(
                    timeout_sec_join=cls.TIMEOUT_SEC_UDP_DEFAULT,
                    retry_count_join=5,
                    timeout_sec_ready_startup=cls.TIMEOUT_SEC_READY_STARTUP_DEFAULT,
                    retry_count_ready_startup=startup_retries,
                    timeout_sec_ready=interval_sec * 2.2,
                    retry_count_ready=3,
                    timeout_sec_done=cls.TIMEOUT_SEC_UDP_DEFAULT,
                    retry_count_done=5,
                    timeout_sec_exit=cls.TIMEOUT_SEC_UDP_DEFAULT,
                    retry_count_exit=5,
                )
            case TcpEndpoint() | UdsEndpoint():
                config = cls(
                    timeout_sec_join=cls.TIMEOUT_SEC_STREAM_DEFAULT,
                    retry_count_join=0,
                    timeout_sec_ready_startup=startup_wait_sec,
                    retry_count_ready_startup=0,
                    timeout_sec_ready=interval_sec * 2.2,
                    retry_count_ready=0,
                    timeout_sec_done=cls.TIMEOUT_SEC_STREAM_DEFAULT,
                    retry_count_done=0,
                    timeout_sec_exit=cls.TIMEOUT_SEC_STREAM_DEFAULT,
                    retry_count_exit=0,
                )
            case _:
                raise TypeError(f"Unsupported endpoint type: {type(endpoint).__name__}")
        return config


# ==============================================================================
# Message Framing
# ==============================================================================


def _contains_line_break(text: str) -> bool:
    """Return True if text contains CR or LF characters."""
    return "\r" in text or "\n" in text


@dataclass(frozen=True)
class _Request:
    """Outbound protocol request message."""

    req_type: RequestType
    mid: int
    cid: int
    extras: dict[str, str] | None = None

    def to_bytes(self) -> bytes:
        """Serialize the request into UTF-8 bytes without a frame delimiter.

        Raises:
            ValueError: If identifiers, characters, or encoded length are invalid.
        """
        if not (0 <= self.mid <= MSG_ID_MAX):
            raise ValueError(f"invalid message id: {self.mid}")
        if not (0 <= self.cid <= CLIENT_ID_MAX):
            raise ValueError(f"invalid client id: {self.cid}")

        # Format header and optional extras.
        packet_str = _PACKET_FORMAT.format(self.req_type.value, self.mid, self.cid)
        if self.extras:
            for key, value in self.extras.items():
                if _contains_line_break(key) or _contains_line_break(value):
                    raise ValueError("message contains forbidden CR or LF character")
                if value:
                    packet_str += f",{key}={value}"
                else:
                    packet_str += f",{key}"

        # Enforce maximum wire payload length.
        encoded = packet_str.encode(_PACKET_ENCODING)
        if len(encoded) > MESSAGE_LEN_MAX:
            raise ValueError("message exceeds maximum length")
        return encoded


@dataclass(frozen=True)
class _Response:
    """Inbound protocol response message."""

    resp_type: ResponseType
    mid: int
    cid: int
    extras: dict[str, str]

    @classmethod
    def from_bytes(cls, data: bytes | bytearray) -> _Response:
        """Decode UTF-8 bytes and parse a protocol response message.

        Raises:
            UnicodeDecodeError: If data is not valid UTF-8.
            ValueError: If data exceeds the maximum length or has invalid syntax.
        """
        if len(data) > MESSAGE_LEN_MAX:
            raise ValueError("message exceeds maximum length")
        text = bytes(data).decode(_PACKET_ENCODING)
        return cls.from_str(text)

    @classmethod
    def from_str(cls, text: str) -> _Response:
        """Parse a delimiter-free protocol response string.

        Raises:
            ValueError: If the message exceeds maximum length or has invalid syntax.
        """
        if len(text.encode(_PACKET_ENCODING)) > MESSAGE_LEN_MAX:
            raise ValueError("message exceeds maximum length")
        if _contains_line_break(text):
            raise ValueError("message contains forbidden CR or LF character")

        # Split header and payload around the first colon.
        parts = text.split(":", maxsplit=1)
        if len(parts) != 2:
            raise ValueError(f"Invalid format, separator(:) not found: {text}")

        # Parse message type and 1-digit ASCII message ID.
        headers = parts[0].split("@", maxsplit=1)
        if len(headers) != 2:
            raise ValueError(f"Invalid format, separator(@) not found: {parts[0]}")
        resp_type = ResponseType.from_str(headers[0])
        mid_str = headers[1]
        if len(mid_str) != MSG_ID_LEN or not mid_str.isascii() or not mid_str.isdigit():
            raise ValueError(f"Invalid message id {parts[0]}")
        mid = int(mid_str)

        # Parse 3-digit ASCII client ID.
        bodies = parts[1].split(",")
        cid_str = bodies[0]
        if len(cid_str) != CLIENT_ID_LEN or not cid_str.isascii() or not cid_str.isdigit():
            raise ValueError(f"Invalid client id {parts[1]}")
        cid = int(cid_str)

        # Parse optional key/value extras.
        extras: dict[str, str] = {}
        for extra_str in bodies[1:]:
            if not extra_str:
                continue
            if "=" in extra_str:
                key, value = extra_str.split("=", maxsplit=1)
                extras[key] = value
            else:
                extras[extra_str] = ""

        return cls(resp_type=resp_type, mid=mid, cid=cid, extras=extras)


# ------------------------------------------------------------------------------


def _encode_frame(request: _Request) -> bytes:
    """Encode a request message as a single LF-terminated stream frame."""
    return request.to_bytes() + FRAME_DELIMITER


class _StreamDecoder:
    """Incremental decoder for LF-delimited Ritsu response frames."""

    def __init__(self) -> None:
        """Initialize an empty stream decoder buffer."""
        self._buf: bytearray = bytearray()

    def decode_step(self, data: bytes) -> tuple[int, _Response | None]:
        """Decode at most one frame from the beginning of data.

        Returns a tuple of (consumed_bytes, response_or_none). Internal buffered
        state is cleared whenever a frame completes or fails validation.

        Raises:
            ValueError: If a frame exceeds FRAME_LEN_MAX, contains invalid UTF-8,
                or fails protocol message parsing.
        """
        if not data:
            return 0, None

        delim_pos = data.find(FRAME_DELIMITER)
        if delim_pos != -1:
            consumed = delim_pos + 1
            payload_chunk = data[:delim_pos]
            total_len = len(self._buf) + len(payload_chunk)

            # Reject frames whose payload exceeds MESSAGE_LEN_MAX before parsing.
            if total_len > MESSAGE_LEN_MAX:
                self._buf.clear()
                raise ValueError(
                    f"frame exceeds maximum length of {FRAME_LEN_MAX} bytes"
                )

            # Fast path: parse directly without copying when no partial frame is buffered.
            if not self._buf:
                msg = _Response.from_bytes(payload_chunk)
                return consumed, msg

            self._buf.extend(payload_chunk)
            try:
                msg = _Response.from_bytes(self._buf)
            finally:
                self._buf.clear()
            return consumed, msg

        # No delimiter yet: buffer bytes while enforcing the payload upper bound.
        consumed = len(data)
        total_len = len(self._buf) + consumed
        if total_len > MESSAGE_LEN_MAX:
            self._buf.clear()
            raise ValueError(f"frame exceeds maximum length of {FRAME_LEN_MAX} bytes")

        self._buf.extend(data)
        return consumed, None


# ==============================================================================
# Internal Transport Layer
# ==============================================================================


class _HighResolutionTimerGuard:
    """Context manager requesting 1ms timer resolution on Windows."""

    def __init__(self) -> None:
        """Initialize the timer guard state."""
        self._active: bool = False

    def __enter__(self) -> _HighResolutionTimerGuard:
        """Enable 1ms multimedia timers on Windows; no-op on other platforms."""
        if sys.platform == "win32":
            import ctypes

            result = ctypes.windll.winmm.timeBeginPeriod(1)
            self._active = result == 0
        return self

    def __exit__(self, exc_type: object, exc_val: object, exc_tb: object) -> None:
        """Restore the default timer resolution on Windows if previously enabled."""
        if sys.platform == "win32":
            if self._active:
                import ctypes

                ctypes.windll.winmm.timeEndPeriod(1)
                self._active = False


@dataclass(frozen=True)
class _SendOutcome:
    """Outcome of sending a request through a client transport."""

    response: _Response | None
    close_transport: bool = False


class _ClientTransport(ABC):
    """Abstract client transport interface for sending requests and closing sockets."""

    @abstractmethod
    def send_request(
        self,
        request: _Request,
        timeout_sec: float,
        retry_count: int,
    ) -> _SendOutcome:
        """Send a request and wait for its matching response.

        Stream transports ignore retry_count because reliable delivery does not
        retransmit.
        """

    @abstractmethod
    def close(self) -> None:
        """Close the underlying socket resource."""


def _validate_timeout(timeout_sec: float) -> float | None:
    """Return timeout_sec if it is finite and strictly positive, otherwise None."""
    if not math.isfinite(timeout_sec) or timeout_sec <= 0.0:
        return None
    return timeout_sec


class _UdpTransport(_ClientTransport):
    """UDP client transport with retransmission and duplicate-discard handling."""

    @classmethod
    def connect(cls, host: str, port: int, logger: _ClientLogger) -> _UdpTransport:
        """Bind an ephemeral IPv4 UDP socket targeting (host, port)."""
        sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        try:
            sock.bind(("0.0.0.0", 0))
        except OSError as err:
            sock.close()
            raise OSError(f"failed to bind socket: {err}") from err
        return cls(sock, (host, port), logger)

    def __init__(
        self,
        sock: socket.socket,
        server_addr: tuple[str, int],
        logger: _ClientLogger,
    ) -> None:
        """Wrap a bound UDP socket targeting server_addr."""
        self._sock: socket.socket = sock
        self._server_addr: tuple[str, int] = server_addr
        self._logger: _ClientLogger = logger

    def send_request(
        self,
        request: _Request,
        timeout_sec: float,
        retry_count: int,
    ) -> _SendOutcome:
        """Send a UDP request and retransmit on timeout up to retry_count times."""
        timeout = _validate_timeout(timeout_sec)
        if timeout is None:
            self._logger.warn(
                f"invalid timeout for {request.req_type.value}: {timeout_sec}"
            )
            return _SendOutcome(None, close_transport=False)

        # Drain stale responses left over from earlier retries before sending.
        self._clear_recv_buffer()

        try:
            packet = request.to_bytes()
        except ValueError as err:
            self._logger.warn(
                f"failed to create request for {request.req_type.value}: {err}"
            )
            return _SendOutcome(None, close_transport=False)

        effective_retries = max(0, retry_count)
        with _HighResolutionTimerGuard():
            for count in range(1 + effective_retries):
                self._logger.debug(
                    f">> send {request.req_type.value} CID:{request.cid:03d} "
                    f"MID:{request.mid} ({count + 1}/{1 + effective_retries}) "
                    f"t/o={timeout_sec:.3f}s"
                )
                try:
                    self._sock.sendto(packet, self._server_addr)
                except OSError as err:
                    self._logger.warn(f"failed to send packet: {err}")
                    break

                msg = self._wait_for_matching_response(
                    timeout,
                    request.req_type,
                    request.mid,
                    request.cid,
                )
                if msg is not None:
                    return _SendOutcome(msg)

        return _SendOutcome(None, close_transport=False)

    def close(self) -> None:
        """Close the UDP socket."""
        self._sock.close()

    # -----

    def _wait_for_matching_response(
        self,
        timeout_sec: float,
        req_type: RequestType,
        expected_mid: int,
        expected_cid: int,
    ) -> _Response | None:
        """Wait for a response matching expected_mid and expected_cid before deadline."""
        wait_start = time.monotonic()
        while (response := self._recv_response(wait_start, timeout_sec, req_type)) is not None:
            if response.mid == expected_mid and response.cid == expected_cid:
                self._logger.debug(
                    f"<< recv {response.resp_type.value} for {req_type.value} "
                    f"CID:{expected_cid:03d} MID:{expected_mid}"
                )
                return response

            # Discard delayed duplicates from earlier retries and keep waiting.
            self._logger.warn(
                f"<< mid/cid mismatch, expected MID:{expected_mid} CID:{expected_cid:03d}, "
                f"actual MID:{response.mid} CID:{response.cid:03d}, discard and keep waiting"
            )
        return None

    def _recv_response(
        self,
        wait_start: float,
        timeout_sec: float,
        req_type: RequestType,
    ) -> _Response | None:
        """Receive and parse a valid UDP response datagram before deadline."""
        while True:
            # Enforce the remaining deadline before issuing the next blocking receive.
            remaining = timeout_sec - (time.monotonic() - wait_start)
            if remaining <= 0.0:
                self._logger.warn(f"timeout, retrying... {req_type.value}")
                return None

            self._sock.settimeout(remaining)
            try:
                data, _ = self._sock.recvfrom(MESSAGE_LEN_MAX)
            except (TimeoutError, BlockingIOError):
                self._logger.warn(f"timeout, retrying... {req_type.value}")
                return None
            except OSError:
                # Ignore transient socket errors (e.g. WSAECONNRESET on Windows) and retry.
                continue

            try:
                response = _Response.from_bytes(data)
            except UnicodeDecodeError as err:
                self._logger.warn(f"invalid UTF-8: {err}")
                continue
            except ValueError as err:
                self._logger.warn(f"failed to convert response: {err}")
                continue
            return response

    def _clear_recv_buffer(self) -> None:
        """Drain pending datagrams from the socket receive buffer."""
        try:
            self._sock.setblocking(False)
        except OSError as err:
            self._logger.warn(f"failed to set non-blocking mode: {err}")
            return

        try:
            while True:
                try:
                    self._sock.recvfrom(MESSAGE_LEN_MAX)
                    self._logger.debug("drop old recv msg")
                except BlockingIOError:
                    break
                except OSError as err:
                    self._logger.warn(f"recv_from error: {err}")
                    break
        finally:
            try:
                self._sock.setblocking(True)
            except OSError:
                pass


class _StreamTransport(_ClientTransport):
    """Unified LF-framed stream transport for TCP and Unix Domain Socket clients."""

    @classmethod
    def connect_tcp(
        cls,
        host: str,
        port: int,
        timeout_sec: float,
        logger: _ClientLogger,
    ) -> _StreamTransport:
        """Resolve an IPv4 TCP endpoint, connect with timeout, and enable TCP_NODELAY."""
        timeout = _validate_timeout(timeout_sec)
        if timeout is None:
            raise ValueError(f"invalid TCP connect timeout: {timeout_sec}")

        # Resolve using IPv4 only to match server transport conventions.
        try:
            addr_infos = socket.getaddrinfo(
                host,
                port,
                socket.AF_INET,
                socket.SOCK_STREAM,
            )
        except OSError as err:
            raise OSError(f"failed to resolve TCP endpoint {host}:{port}: {err}") from err
        if not addr_infos:
            raise OSError(f"no IPv4 address resolved for TCP endpoint {host}:{port}")

        family, socktype, proto, _, target_addr = addr_infos[0]
        sock = socket.socket(family, socktype, proto)
        try:
            with _HighResolutionTimerGuard():
                sock.settimeout(timeout)
                sock.connect(target_addr)
            sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        except OSError as err:
            sock.close()
            raise OSError(f"failed to connect TCP endpoint {target_addr}: {err}") from err
        return cls(sock, logger)

    @classmethod
    def connect_uds(
        cls,
        path: str | os.PathLike[str],
        logger: _ClientLogger,
    ) -> _StreamTransport:
        """Connect to a Unix Domain Socket (SOCK_STREAM) endpoint."""
        if os.name != "posix" or not hasattr(socket, "AF_UNIX"):
            raise OSError("UDS transport is only supported on Unix platforms")

        path_str = os.fspath(path)
        path_bytes = os.fsencode(path_str)
        if not path_bytes or b"\x00" in path_bytes:
            raise ValueError(f"invalid UDS path {path_str}")

        sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            sock.connect(path_bytes)
        except OSError as err:
            sock.close()
            raise OSError(f"failed to connect UDS endpoint {path_str}: {err}") from err
        return cls(sock, logger)

    # -----

    def __init__(self, sock: socket.socket, logger: _ClientLogger) -> None:
        """Wrap an already connected stream socket."""
        self._sock: socket.socket = sock
        self._logger: _ClientLogger = logger
        self._decoder: _StreamDecoder = _StreamDecoder()
        self._rx_buf: bytes = b""
        self._rx_pos: int = 0

    def send_request(
        self,
        request: _Request,
        timeout_sec: float,
        retry_count: int,
    ) -> _SendOutcome:
        """Send one LF-terminated request frame and wait for one matching response.

        Ignores retry_count because reliable streams do not retransmit. Any timeout,
        EOF, frame error, I/O error, or mid/cid mismatch requests closing the
        connection immediately to avoid stream desynchronization.
        """
        del retry_count
        timeout = _validate_timeout(timeout_sec)
        if timeout is None:
            self._logger.warn(
                f"invalid timeout for {request.req_type.value}: {timeout_sec}"
            )
            return _SendOutcome(None, close_transport=True)

        try:
            frame = _encode_frame(request)
        except ValueError as err:
            self._logger.warn(
                f"failed to encode frame for {request.req_type.value}: {err}"
            )
            return _SendOutcome(None, close_transport=True)

        with _HighResolutionTimerGuard():
            # Send the complete frame within the request timeout.
            try:
                self._sock.settimeout(timeout)
            except OSError as err:
                self._logger.warn(f"failed to set write timeout: {err}")
                return _SendOutcome(None, close_transport=True)

            self._logger.debug(
                f">> send {request.req_type.value} CID:{request.cid:03d} "
                f"MID:{request.mid} t/o={timeout_sec:.3f}s"
            )
            try:
                self._sock.sendall(frame)
            except OSError as err:
                self._logger.warn(f"failed to send stream frame: {err}")
                return _SendOutcome(None, close_transport=True)

            # Wait for the single matching response frame; any failure closes the stream.
            msg = self._wait_for_matching_response(
                timeout,
                request.req_type,
                request.mid,
                request.cid,
            )
            if msg is not None:
                return _SendOutcome(msg)

        return _SendOutcome(None, close_transport=True)

    def close(self) -> None:
        """Close the stream socket."""
        self._sock.close()

    # -----

    def _wait_for_matching_response(
        self,
        timeout_sec: float,
        req_type: RequestType,
        expected_mid: int,
        expected_cid: int,
    ) -> _Response | None:
        """Wait for a single response matching expected_mid and expected_cid."""
        wait_start = time.monotonic()
        response = self._recv_response(wait_start, timeout_sec, req_type)
        if response is None:
            return None

        if response.mid == expected_mid and response.cid == expected_cid:
            self._logger.debug(
                f"<< recv {response.resp_type.value} for {req_type.value} "
                f"CID:{expected_cid:03d} MID:{expected_mid}"
            )
            return response

        # Reliable streams enforce strict 1-to-1 ordering; mismatch means desynchronization.
        self._logger.warn(
            f"<< mid/cid mismatch on stream, expected MID:{expected_mid} CID:{expected_cid:03d}, "
            f"actual MID:{response.mid} CID:{response.cid:03d}, closing connection"
        )
        return None

    def _recv_response(
        self,
        wait_start: float,
        timeout_sec: float,
        req_type: RequestType,
    ) -> _Response | None:
        """Read and decode one LF-delimited response frame before deadline."""
        while True:
            # Read from the socket when empty; otherwise decode retained coalesced bytes.
            if self._rx_pos >= len(self._rx_buf):
                if not self._fill_rx_buf(wait_start, timeout_sec, req_type):
                    return None

            try:
                consumed, msg = self._decoder.decode_step(self._rx_buf[self._rx_pos:])
            except ValueError as err:
                self._logger.warn(
                    f"invalid stream frame received, closing connection: {err}"
                )
                return None

            self._rx_pos += consumed
            if self._rx_pos >= len(self._rx_buf):
                self._rx_buf = b""
                self._rx_pos = 0

            if msg is not None:
                return msg

    def _fill_rx_buf(
        self,
        wait_start: float,
        timeout_sec: float,
        req_type: RequestType,
    ) -> bool:
        """Fill the internal receive buffer from the stream within the deadline."""
        while True:
            # Enforce the remaining deadline before issuing the next blocking read.
            remaining = timeout_sec - (time.monotonic() - wait_start)
            if remaining <= 0.0:
                self._logger.warn(
                    f"stream timeout for {req_type.value}, closing connection"
                )
                return False

            try:
                self._sock.settimeout(remaining)
                data = self._sock.recv(_READ_BUF_SIZE)
            except InterruptedError:
                continue
            except (TimeoutError, BlockingIOError):
                self._logger.warn(
                    f"stream timeout for {req_type.value}, closing connection"
                )
                return False
            except OSError as err:
                self._logger.warn(f"stream read error for {req_type.value}: {err}")
                return False

            if not data:
                self._logger.warn(f"stream closed by peer (EOF) for {req_type.value}")
                return False

            self._rx_buf = data
            self._rx_pos = 0
            return True


# ------------------------------------------------------------------------------


def _create_transport(
    endpoint: RitsuEndpoint,
    timeout_sec: float,
    logger: _ClientLogger,
) -> _ClientTransport:
    """Create and connect a concrete client transport for the given endpoint."""
    match endpoint:
        case UdpEndpoint(host=host, port=port):
            transport: _ClientTransport = _UdpTransport.connect(host, port, logger)
        case TcpEndpoint(host=host, port=port):
            transport = _StreamTransport.connect_tcp(host, port, timeout_sec, logger)
        case UdsEndpoint(path=path):
            transport = _StreamTransport.connect_uds(path, logger)
        case _:
            raise TypeError(f"Unsupported endpoint type: {type(endpoint).__name__}")
    return transport


# ==============================================================================
# Public Client
# ==============================================================================


class RitsuClient:
    """Client for interacting with the Ritsu server over UDP, TCP, or UDS."""

    def __init__(
        self,
        endpoint: RitsuEndpoint,
        client_id: int,
        interval_sec: float | None = None,
        startup_wait_sec: float | None = None,
        config: RitsuClientConfig | None = None,
        log_level: LogLevel = LogLevel.WARN,
    ) -> None:
        """Initialize a RitsuClient instance.

        Pass interval_sec and startup_wait_sec to build default configuration for
        endpoint, or pass a pre-configured RitsuClientConfig via config.

        Args:
            endpoint: Target server endpoint (UdpEndpoint, TcpEndpoint, or UdsEndpoint).
            client_id: Unique identifier for this client (0 to 999).
            interval_sec: Expected execution interval of the client in seconds.
            startup_wait_sec: Total time to wait during the startup phase in seconds.
            config: Optional pre-configured RitsuClientConfig instance.
            log_level: Log level for internal diagnostics. Defaults to LogLevel.WARN.

        Raises:
            TypeError: If endpoint is not a supported RitsuEndpoint instance.
            ValueError: If config is None and interval_sec or startup_wait_sec is omitted.
        """
        if not isinstance(endpoint, RitsuEndpoint):
            raise TypeError(f"Unsupported endpoint type: {type(endpoint).__name__}")

        if config is None:
            if interval_sec is None or startup_wait_sec is None:
                raise ValueError(
                    "interval_sec and startup_wait_sec are required when config is None"
                )
            resolved_config = RitsuClientConfig.for_endpoint(
                endpoint,
                interval_sec,
                startup_wait_sec,
            )
        else:
            resolved_config = config

        self.config: RitsuClientConfig = resolved_config
        self._endpoint: RitsuEndpoint = endpoint
        self._client_id: int = client_id
        self._transport: _ClientTransport | None = None
        self._connected: bool = False
        self._startup: bool = True
        self._message_id: int = 0
        self._logger: _ClientLogger = _ClientLogger(log_level)

    @property
    def log_level(self) -> LogLevel:
        """Return the current internal logging level."""
        return self._logger.level

    @log_level.setter
    def log_level(self, level: LogLevel) -> None:
        """Update the internal logging level."""
        self._logger.level = level

    def is_connected(self) -> bool:
        """Return whether the client currently holds an active connection.

        After receiving ResponseType.ERROR from wait_next() or notify_done(), this
        distinguishes a server-sent ERROR (True, where exit() sends EXIT) from a
        closed transport failure (False, where exit() safely skips sending).
        """
        return self._connected

    def join(self) -> bool:
        """Connect to the Ritsu server by opening the transport and sending JOIN.

        Returns:
            bool: True if the join succeeded, False otherwise.
        """
        if self._connected:
            self._logger.warn("already joined, skip")
            return True

        try:
            transport = _create_transport(
                self._endpoint,
                self.config.timeout_sec_join,
                self._logger,
            )
        except Exception as err:
            self._logger.error(f"failed to connect {self._endpoint}: {err}")
            return False
        self._transport = transport

        resp_type, extras = self._send_request(
            RequestType.JOIN,
            self.config.timeout_sec_join,
            self.config.retry_count_join,
            extras={"version": PROTOCOL_VERSION},
        )

        if resp_type == ResponseType.JOINED:
            self._connected = True
            self._startup = True
            version_str = extras.get("version", "unknown")
            self._logger.debug(f"joined successfully (version={version_str})")
            return True

        # Release the transport on join rejection or failure.
        self._close_transport()
        reason_str = extras.get("reason", "N/A")
        self._logger.error(f"failed to join: {resp_type.value} (reason={reason_str})")
        return False

    def exit(self) -> None:
        """Disconnect from the Ritsu server by sending an EXIT request."""
        if not self._connected:
            self._logger.debug("not connected, skip")
            return

        _ = self._send_request(
            RequestType.EXIT,
            self.config.timeout_sec_exit,
            self.config.retry_count_exit,
        )
        self._close_transport()

    def wait_next(self) -> tuple[ResponseType, dict[str, str]]:
        """Wait for the next execution cycle by sending a READY request.

        Automatically selects startup versus running timeout settings.

        Raises:
            RuntimeError: If the client is not currently connected.
        """
        if not self._connected:
            raise RuntimeError("wait_next called before connected")

        timeout_sec = (
            self.config.timeout_sec_ready_startup
            if self._startup
            else self.config.timeout_sec_ready
        )
        retry_count = (
            self.config.retry_count_ready_startup
            if self._startup
            else self.config.retry_count_ready
        )

        resp = self._send_request(RequestType.READY, timeout_sec, retry_count)
        self._startup = False
        return resp

    def notify_done(self) -> ResponseType:
        """Notify the server that the current execution cycle is complete.

        Raises:
            RuntimeError: If the client is not currently connected.
        """
        if not self._connected:
            raise RuntimeError("notify_done called before connected")

        resp_type, _ = self._send_request(
            RequestType.DONE,
            self.config.timeout_sec_done,
            self.config.retry_count_done,
        )
        return resp_type

    # -----

    def _close_transport(self) -> None:
        """Close and clear the active transport and mark the client disconnected."""
        if self._transport is not None:
            self._transport.close()
            self._transport = None
        self._connected = False

    def _send_request(
        self,
        req_type: RequestType,
        timeout_sec: float,
        retry_count: int,
        extras: dict[str, str] | None = None,
    ) -> tuple[ResponseType, dict[str, str]]:
        """Advance message_id, delegate to the transport, and close when required."""
        transport = self._transport
        if transport is None:
            self._logger.warn("invalid transport")
            return ResponseType.ERROR, {}

        # Advance message ID modulo 10 before sending the next request.
        self._message_id = (self._message_id + 1) % 10
        request = _Request(
            req_type=req_type,
            mid=self._message_id,
            cid=self._client_id,
            extras=extras,
        )

        outcome = transport.send_request(request, timeout_sec, retry_count)
        if outcome.response is not None:
            return outcome.response.resp_type, outcome.response.extras

        if outcome.close_transport:
            # Desynchronized stream sockets must be closed immediately.
            self._close_transport()
        return ResponseType.ERROR, {}


# ==============================================================================
# Standalone CLI Runner
# ==============================================================================

if __name__ == "__main__":
    import argparse

    def sample_log(message: str) -> None:
        """Write a timestamped sample runner log message to stderr."""
        now = datetime.datetime.now()
        timestamp = now.strftime("%H:%M:%S.%f")[:-3]
        print(f"{timestamp} {message}", file=sys.stderr)

    # Parse CLI arguments.
    parser = argparse.ArgumentParser(description="Ritsu Python client example")
    parser.add_argument(
        "--transport",
        type=str,
        default="udp",
        choices=["udp", "tcp", "uds"],
        help="Transport protocol to use (default: udp)",
    )
    parser.add_argument(
        "--host",
        type=str,
        default="127.0.0.1",
        help="Server hostname or IP address for udp/tcp (default: 127.0.0.1)",
    )
    parser.add_argument(
        "--port",
        type=int,
        default=7878,
        help="Server port number for udp/tcp (default: 7878)",
    )
    parser.add_argument(
        "--uds-path",
        type=str,
        default="/tmp/ritsu.sock",
        help="Unix Domain Socket path for uds (default: /tmp/ritsu.sock)",
    )
    parser.add_argument(
        "--client-id",
        type=int,
        default=1,
        help="Client ID: 0~999 (default: 1)",
    )
    parser.add_argument(
        "--interval-sec",
        type=float,
        default=2.0,
        help="Execution interval in seconds (default: 2.0)",
    )
    parser.add_argument(
        "--startup-wait-sec",
        type=float,
        default=60.0,
        help="Startup wait timeout in seconds (default: 60.0)",
    )
    parser.add_argument(
        "--proc-time-sec",
        type=float,
        default=0.4,
        help="Simulated execution time in seconds (default: 0.4)",
    )
    parser.add_argument(
        "--proc-count",
        type=int,
        default=5,
        help="Maximum number of executions before exit (default: 5)",
    )
    parser.add_argument(
        "--log-level",
        type=str,
        default="warn",
        choices=["off", "error", "warn", "debug"],
        help="Log level: off, error, warn, debug (default: warn)",
    )
    args = parser.parse_args()

    # Build endpoint from transport option.
    endpoint: RitsuEndpoint
    match args.transport:
        case "udp":
            endpoint = UdpEndpoint(args.host, args.port)
        case "tcp":
            endpoint = TcpEndpoint(args.host, args.port)
        case "uds":
            endpoint = UdsEndpoint(args.uds_path)
        case _:
            raise ValueError(f"Unsupported transport: {args.transport}")

    log_level = LogLevel[args.log_level.upper()]
    client = RitsuClient(
        endpoint,
        args.client_id,
        args.interval_sec,
        args.startup_wait_sec,
        log_level=log_level,
    )

    # Connect to the scheduler server.
    if not client.join():
        sample_log("failed to join, exit")
        sys.exit(-1)

    sample_log("client joined")

    # Main deterministic execution loop.
    proc_count = 0
    while True:
        try:
            resp_type, extras = client.wait_next()
            cycle_val = extras.get("cycle", "N/A")
            sample_log(
                f"wait_next done: {resp_type.value}, cycle={cycle_val}, count={proc_count}"
            )
            if resp_type == ResponseType.START:
                sample_log(
                    f"got START, do some process with {args.proc_time_sec:.3f} sec ..."
                )
                time.sleep(args.proc_time_sec)

                done_resp = client.notify_done()
                if done_resp == ResponseType.ERROR:
                    sample_log("failed to notify done or got ERROR, exit")
                    break
            elif resp_type == ResponseType.SKIP:
                sample_log("got SKIP, retry")
            elif resp_type == ResponseType.LATE:
                sample_log("got LATE, retry")
            else:
                sample_log(
                    f"got {resp_type.value}, going to exit "
                    f"(reason={extras.get('reason', 'N/A')}, cid={extras.get('cid', 'N/A')})"
                )
                break

            proc_count += 1
            if proc_count >= args.proc_count:
                sample_log("completed, going to exit")
                break
        except KeyboardInterrupt:
            sample_log("abort, going to exit")
            break

    client.exit()
